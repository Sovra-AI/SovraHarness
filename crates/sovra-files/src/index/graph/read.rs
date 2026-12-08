use super::*;
use sovra_core::file_index::graph::GraphDirection;
use std::collections::{BTreeMap, BTreeSet};

pub(super) fn relation(
    db: &Connection,
    id: &str,
    roots: &[String],
) -> Result<GraphRelation, IndexError> {
    let (details, expired): (String, Option<i64>) = db
        .query_row(
            "SELECT details,expired FROM index_knowledge_relations WHERE id=?1",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()
        .map_err(|e| db_error(&e))?
        .ok_or_else(missing)?;
    let mut relation: GraphRelation = decode(&details)?;
    relation.expired_at = expired
        .map(u64::try_from)
        .transpose()
        .map_err(|_| missing())?;
    relation.sources_current = true;
    for source in &relation.evidence {
        relation.sources_current &= evidence(db, *source, roots)?.source.current;
    }
    for endpoint in [&relation.subject, &relation.object] {
        match endpoint {
            GraphEndpoint::Entity(id) => {
                entity(db, id, roots)?;
            }
            GraphEndpoint::Source(id) => {
                evidence(db, *id, roots)?;
            }
        }
    }
    Ok(relation)
}

/// How long one traversal may read before it returns what it has.
const TRAVERSAL_BUDGET: std::time::Duration = std::time::Duration::from_secs(4);

/// What one traversal has already read. A hub entity appears in most of the
/// relationships around it; without this it and its citations were read again for
/// every one of them.
#[derive(Default)]
struct Seen {
    entities: BTreeMap<String, GraphEntity>,
    sources: BTreeMap<u64, GraphSource>,
}

impl Seen {
    fn source(
        &mut self,
        db: &Connection,
        id: u64,
        roots: &[String],
    ) -> Result<&GraphSource, IndexError> {
        Ok(match self.sources.entry(id) {
            std::collections::btree_map::Entry::Occupied(known) => known.into_mut(),
            std::collections::btree_map::Entry::Vacant(empty) => {
                empty.insert(source(db, id, roots)?)
            }
        })
    }

    /// The entity with every one of its citations checked against the grants.
    fn entity(
        &mut self,
        db: &Connection,
        id: &str,
        roots: &[String],
    ) -> Result<&GraphEntity, IndexError> {
        if !self.entities.contains_key(id) {
            let record: String = db
                .prepare_cached("SELECT details FROM index_knowledge_entities WHERE id=?1")
                .map_err(|e| db_error(&e))?
                .query_row([id], |r| r.get(0))
                .optional()
                .map_err(|e| db_error(&e))?
                .ok_or_else(missing)?;
            let entity: GraphEntity = decode(&record)?;
            for source in &entity.evidence {
                self.source(db, *source, roots)?;
            }
            self.entities.insert(id.to_owned(), entity);
        }
        Ok(&self.entities[id])
    }

    /// Same checks as [`relation`], reading each entity and citation once.
    fn relation(
        &mut self,
        db: &Connection,
        id: &str,
        roots: &[String],
    ) -> Result<GraphRelation, IndexError> {
        let (details, expired): (String, Option<i64>) = db
            .prepare_cached("SELECT details,expired FROM index_knowledge_relations WHERE id=?1")
            .map_err(|e| db_error(&e))?
            .query_row([id], |r| Ok((r.get(0)?, r.get(1)?)))
            .optional()
            .map_err(|e| db_error(&e))?
            .ok_or_else(missing)?;
        let mut relation: GraphRelation = decode(&details)?;
        relation.expired_at = expired
            .map(u64::try_from)
            .transpose()
            .map_err(|_| missing())?;
        relation.sources_current = true;
        for source in &relation.evidence {
            relation.sources_current &= self.source(db, *source, roots)?.current;
        }
        for endpoint in [&relation.subject, &relation.object] {
            match endpoint {
                GraphEndpoint::Entity(id) => {
                    self.entity(db, id, roots)?;
                }
                GraphEndpoint::Source(id) => {
                    self.source(db, *id, roots)?;
                }
            }
        }
        Ok(relation)
    }
}

/// A relationship whose own citations all point at the current version of an
/// available file. Applied in SQL so the candidate list holds rows that can be shown:
/// a rescanned file leaves its earlier relationships behind, and a thousand of those
/// used to fill the list before one current relationship was reached.
const CURRENT_RELATION: &str = "NOT EXISTS (
    SELECT 1 FROM index_knowledge_relation_sources rs
    JOIN index_knowledge_evidence e ON e.id=rs.evidence_id
    LEFT JOIN index_files f ON f.id=e.file_id
    WHERE rs.relation_id=r.id AND NOT coalesce(f.available=1 AND f.current_version=e.version_id,0)
)";

pub(super) fn query(db: &Connection, query: &GraphQuery) -> Result<GraphPage, IndexError> {
    for root in &query.roots {
        super::super::get_root(db, root)?;
    }
    let mut frontier = Vec::new();
    let mut seen = Seen::default();
    // Entities already used as a starting point; expanding one again only fetches
    // the relationships it has already given.
    let mut expanded = BTreeSet::new();
    if let Some(id) = &query.entity_id {
        seen.entity(db, id, &query.roots)?;
        frontier.push(id.clone());
        expanded.insert(id.clone());
    }
    let mut visited = BTreeSet::new();
    let mut nodes = BTreeSet::new();
    let mut sources = BTreeSet::new();
    let mut relations = vec![];
    let mut truncated = false;
    let mut boundary = None;
    let mut inspected = 0;
    let started = std::time::Instant::now();

    let predicate = query.relation.as_ref().map(json).transpose()?;
    let predicate_filter = if predicate.is_some() {
        "AND r.kind=?8"
    } else {
        "AND ?8 IS NULL"
    };
    let current_filter = if query.include_stale {
        "1"
    } else {
        CURRENT_RELATION
    };
    // A fold that knows every alphabet; SQLite's own `lower` folds only A to Z.
    let wanted = super::super::matching::fold(query.text.as_deref().unwrap_or(""));
    let recorded = query.recorded_at.unwrap_or_else(now);
    'walk: for hop in 0..query.hops {
        let text = if hop == 0 { wanted.as_str() } else { "" };
        let adjacent = if frontier.is_empty() {
            "?3='[]'"
        } else {
            match query.direction {
                GraphDirection::Incoming => "r.object IN (SELECT value FROM json_each(?3))",
                GraphDirection::Outgoing => "r.subject IN (SELECT value FROM json_each(?3))",
                GraphDirection::Either => {
                    "(r.subject IN (SELECT value FROM json_each(?3)) OR r.object IN (SELECT value FROM json_each(?3)))"
                }
            }
        };
        let sql=format!("SELECT r.id,r.created FROM index_knowledge_relations r
            LEFT JOIN index_knowledge_entities s ON s.id=r.subject
            LEFT JOIN index_knowledge_entities o ON o.id=r.object
            WHERE r.created<=?1 AND (?2 OR r.expired IS NULL OR r.expired>?1)
            AND {adjacent} {predicate_filter}
            AND (?4='' OR instr(sovra_fold(coalesce(json_extract(r.details,'$.statement'),'')),?4)>0 OR instr(sovra_fold(coalesce(json_extract(s.details,'$.label'),'')),?4)>0 OR instr(sovra_fold(coalesce(json_extract(o.details,'$.label'),'')),?4)>0)
            AND {GRANTED_RELATION}
            AND {current_filter}
            AND (?6 IS NULL OR r.created<?6 OR (r.created=?6 AND r.id>?7))
            AND NOT EXISTS (SELECT 1 FROM index_knowledge_evidence e WHERE e.id IN (
                SELECT evidence_id FROM index_knowledge_relation_sources WHERE relation_id=r.id
                UNION SELECT evidence_id FROM index_knowledge_entity_sources WHERE entity_id=r.subject OR entity_id=r.object
            ) AND ?5!='[]' AND e.root_id NOT IN (SELECT value FROM json_each(?5)))
            ORDER BY r.created DESC,r.id LIMIT 1001");
        let ids = db
            .prepare(&sql)
            .map_err(|e| db_error(&e))?
            .query_map(
                params![
                    number(recorded)?,
                    query.include_superseded,
                    json(&frontier)?,
                    text,
                    json(&query.roots)?,
                    query
                        .before
                        .as_ref()
                        .map(|c| number(c.recorded_at))
                        .transpose()?,
                    query.before.as_ref().map(|c| c.id.as_str()),
                    predicate
                ],
                |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)),
            )
            .map_err(|e| db_error(&e))?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(|e| db_error(&e))?;
        if ids.len() > 1000 {
            truncated = true;
        }
        let mut next = BTreeSet::new();
        for (id, recorded_at) in ids.into_iter().take(1000) {
            if !visited.insert(id.clone()) {
                continue;
            }
            inspected += 1;
            if inspected > 1000 {
                truncated = true;
                break 'walk;
            }
            if started.elapsed() > TRAVERSAL_BUDGET {
                // What was gathered is still true; say there is more instead of
                // discarding it.
                truncated = true;
                break 'walk;
            }
            let record = seen.relation(db, &id, &query.roots)?;
            let cursor = sovra_core::file_index::graph::GraphCursor {
                recorded_at: u64::try_from(recorded_at).map_err(|_| missing())?,
                id,
            };
            if !query.include_stale && !record.sources_current {
                boundary = Some(cursor);
                continue;
            }
            let mut temporal = record.clone();
            if query.include_superseded {
                temporal.expired_at = None;
            }
            if !temporal.visible_at(recorded, query.valid_at, query.include_unknown_validity) {
                boundary = Some(cursor);
                continue;
            }
            if relations.len() >= query.limit {
                truncated = true;
                break 'walk;
            }
            for endpoint in [&record.subject, &record.object] {
                match endpoint {
                    GraphEndpoint::Entity(id) => {
                        let node = seen.entity(db, id, &query.roots)?;
                        sources.extend(node.evidence.iter().copied());
                        if match query.direction {
                            GraphDirection::Either => true,
                            GraphDirection::Outgoing => endpoint == &record.object,
                            GraphDirection::Incoming => endpoint == &record.subject,
                        } && !expanded.contains(id)
                        {
                            next.insert(id.clone());
                        }
                        nodes.insert(id.clone());
                    }
                    GraphEndpoint::Source(id) => {
                        sources.insert(*id);
                    }
                }
            }
            sources.extend(record.evidence.iter().copied());
            relations.push(record);
            boundary = Some(cursor);
        }
        if next.is_empty() {
            break;
        }
        expanded.extend(next.iter().cloned());
        frontier = next.into_iter().collect();
    }
    // Everything shown was read, and checked against the grants, on the way.
    let entities = nodes
        .iter()
        .filter_map(|id| seen.entities.get(id).cloned())
        .collect();
    let sources = sources
        .iter()
        .filter_map(|id| seen.sources.get(id).cloned())
        .collect();
    Ok(GraphPage {
        entities,
        relations,
        sources,
        truncated,
        next: if truncated && query.hops == 1 {
            boundary
        } else {
            None
        },
    })
}
