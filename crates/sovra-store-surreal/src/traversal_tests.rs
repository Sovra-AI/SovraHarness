//! The lookups that start from a known record must return exactly what the
//! filters over whole tables returned before them.
//!
//! Each test loads a few thousand rows into the real engine, runs the statement as
//! it was written before (kept here word for word) and compares it with what the
//! store does now. The plans are read from the pinned engine too, so a later edit
//! that brings back a pass over every detail fails here.

use sovra_core::{EpisodeId, FactId, MemoryListQuery, MemorySameDetail, MemoryStore, Timestamp};
use surrealdb::types::{RecordId, ToSql, Value};

use super::{StoreConfig, SurrealStore};

/// How many details, sources and jobs each store gets. With their links this is
/// about 2,200 rows.
const ROWS: i64 = 400;

/// Every tenth detail is a newer version of the one before it, some repeat an
/// earlier one, sources come in families of versions, jobs name the details they
/// produced (the next source's detail as well), and a few rows are stopped.
const SEED: &str = "
FOR $i IN 0..400 {
    LET $e = type::record('episode', string::concat('k', <string> ($i)));
    LET $family = IF $i % 20 < 3 { type::record('episode', string::concat('k', <string> ($i - $i % 20))) } ELSE { $e };
    CREATE $e SET session_id = 'seeded', kind = 'user_message', content = string::concat('wording ', <string> $i),
        occurred_at = $i, source_family = $family, source_version = 1 + $i % 20;
    LET $f = type::record('fact', string::concat('k', <string> ($i)));
    LET $name = string::concat('subject', <string> ($i % 40));
    LET $names = IF $i % 7 = 0 { [$name, 'user', 'shared'] } ELSE IF $i % 9 = 0 { ['user'] } ELSE { [$name] };
    CREATE $f SET content = string::concat('detail ', <string> $i), entities = $names, created_at = $i, valid_at = $i;
    FOR $n IN $names {
        LET $entity = type::record('entity', $n);
        UPSERT $entity SET name = $n, name_lower = string::lowercase($n);
        RELATE $f->mentions->$entity;
    };
    IF $i % 11 != 0 { RELATE $f->derived_from->$e; };
    IF $i % 13 = 0 AND $i > 0 { RELATE $f->derived_from->(type::record('episode', string::concat('k', <string> ($i - 1)))); };
    IF $i % 10 = 5 {
        RELATE $f->supersedes->(type::record('fact', string::concat('k', <string> ($i - 1))));
        UPDATE type::record('fact', string::concat('k', <string> ($i - 1))) SET invalid_at = $i, expired_at = $i;
    };
    IF $i % 10 = 7 { RELATE $f->repeats->(type::record('fact', string::concat('k', <string> ($i - 1)))); };
    IF $i % 37 = 0 { UPDATE $f SET stopped_at = $i, invalid_at = $i, expired_at = $i; };
    IF $i % 41 = 0 { UPDATE $e SET revoked_at = $i; };
    LET $job = type::record('memory_job', string::concat('k', <string> ($i)));
    LET $next_f = type::record('fact', string::concat('k', <string> (($i + 1) % 400)));
    CREATE $job SET episode = $e, session_id = 'seeded', attempts = 0,
        state = IF $i % 5 = 0 { 'pending' } ELSE { 'complete' },
        fact_ids = IF $i % 6 = 0 { [] } ELSE { [$f, $next_f] };
    IF $i % 6 != 0 {
        RELATE $job->produced->$f;
        RELATE $job->produced->$next_f;
    };
};";

async fn seeded() -> SurrealStore {
    let store = SurrealStore::open(StoreConfig::in_memory()).await.unwrap();
    store
        .query(SEED, surrealdb::types::Object::default())
        .await
        .unwrap();
    let count = rows(
        &store,
        "RETURN count((SELECT id FROM fact));",
        surrealdb::types::Object::default(),
    )
    .await;
    assert_eq!(count, [format!("{:?}", Value::Number(ROWS.into()))]);
    store
}

fn fact(index: i64) -> RecordId {
    RecordId::new("fact", format!("k{index}"))
}

fn episode(index: i64) -> RecordId {
    RecordId::new("episode", format!("k{index}"))
}

/// The last statement's rows, as text, so two results compare whatever their shape.
async fn rows(store: &SurrealStore, sql: &str, bindings: impl super::IntoVariables) -> Vec<String> {
    let mut found = store.query(sql, bindings).await.unwrap();
    let last = found.num_statements() - 1;
    let rows: Vec<Value> = found.take(last).unwrap();
    rows.iter().map(|row| format!("{row:?}")).collect()
}

/// Everything a write could have touched, in a fixed order.
async fn everything(store: &SurrealStore) -> Vec<String> {
    let mut all = Vec::new();
    for sql in [
        "SELECT * FROM fact ORDER BY id;",
        "SELECT * FROM episode ORDER BY id;",
        "SELECT * FROM memory_job ORDER BY id;",
        "SELECT in, out FROM repeats ORDER BY in, out;",
        "SELECT in, out FROM derived_from ORDER BY in, out;",
        "SELECT revision FROM meta:memory_facts;",
    ] {
        all.extend(rows(store, sql, surrealdb::types::Object::default()).await);
    }
    all
}

async fn plan(store: &SurrealStore, sql: &str, bindings: impl super::IntoVariables) -> String {
    rows(
        store,
        &format!("{} EXPLAIN FULL;", sql.trim_end().trim_end_matches(';')),
        bindings,
    )
    .await
    .concat()
}

/// Stands for [`walks_edges`] in a list of what a plan must show.
const WALKS_EDGES: &str = "edges";

/// Whether a lookup went along the links from the record it was given.
///
/// `SurrealDB` 3 named this `GraphEdgeScan`. `SurrealDB` 4 has no step of that
/// name: a plan says in its counts how many links were read.
fn walks_edges(plan: &str) -> bool {
    plan.matches("\"edges_scanned\": Number(Int(").count()
        > plan.matches("\"edges_scanned\": Number(Int(0))").count()
}

const OLD_VERSIONS: &str = "SELECT VALUE id FROM fact WHERE id = $previous OR (->supersedes->fact.id) CONTAINS $anchor ORDER BY created_at DESC, id ASC LIMIT 3;";
const OLD_RELATED: &str = "SELECT VALUE id FROM fact WHERE id != $anchor AND stopped_at IS NONE AND invalid_at IS NONE AND expired_at IS NONE
     AND (($source IS NOT NONE AND id IN (SELECT VALUE in FROM derived_from WHERE out = $source))
         OR id IN (SELECT VALUE in FROM mentions WHERE out IN (SELECT VALUE id FROM entity WHERE name IN $subjects)))
     ORDER BY created_at DESC, id ASC LIMIT 25;";

#[tokio::test]
async fn the_details_around_one_detail_are_the_same_as_a_pass_over_every_detail() {
    let store = seeded().await;
    // A newer version, an older one, a repeat, one with no source, one whose only
    // subject is the person, one with several subjects, a stopped one.
    for index in [4, 5, 7, 9, 11, 37] {
        let id = FactId(fact(index).to_sql());
        let anchor = store.exact_fact(&id).await.unwrap();
        let (versions, related) = store.connected_rows(&anchor).await.unwrap();
        let ids = |rows: &[super::FactRow]| {
            rows.iter()
                .map(|row| format!("{:?}", Value::RecordId(row.id.clone())))
                .collect::<Vec<_>>()
        };
        let previous = anchor
            .replaces
            .as_ref()
            .map(|id| super::parse_id(&id.0, "fact").unwrap());
        let source = anchor
            .source
            .as_ref()
            .map(|id| super::parse_id(&id.0, "episode").unwrap());
        let subjects: Vec<String> = anchor
            .entities
            .iter()
            .filter(|name| !name.eq_ignore_ascii_case("user"))
            .cloned()
            .collect();
        assert_eq!(
            ids(&versions),
            rows(
                &store,
                OLD_VERSIONS,
                ("anchor", fact(index), "previous", previous)
            )
            .await,
            "versions of {index}"
        );
        assert_eq!(
            ids(&related),
            rows(
                &store,
                OLD_RELATED,
                (
                    "anchor",
                    fact(index),
                    "source",
                    source,
                    "subjects",
                    subjects
                )
            )
            .await,
            "details related to {index}"
        );
    }
    assert!(
        !store
            .connected_rows(&store.exact_fact(&FactId(fact(5).to_sql())).await.unwrap())
            .await
            .unwrap()
            .1
            .is_empty()
    );

    for (sql, uses) in [
        ("SELECT id FROM $anchor<-supersedes<-fact", WALKS_EDGES),
        ("SELECT id FROM $source<-derived_from<-fact", WALKS_EDGES),
        (
            "SELECT VALUE <-mentions<-fact FROM entity WHERE name IN $subjects",
            "entity_name",
        ),
        (
            "LET $related = array::distinct(array::concat($source<-derived_from<-fact ?? [],
                 array::flatten((SELECT VALUE <-mentions<-fact FROM entity WHERE name IN $subjects))));
             SELECT id FROM $related WHERE id != $anchor ORDER BY created_at DESC, id ASC LIMIT 25",
            "Values",
        ),
    ] {
        let read = plan(
            &store,
            sql,
            (
                "anchor",
                fact(4),
                "source",
                episode(4),
                "subjects",
                vec!["subject4".to_owned()],
            ),
        )
        .await;
        assert!(
            read.contains(uses) || (uses == WALKS_EDGES && walks_edges(&read)),
            "{sql}: {read}"
        );
        assert!(!read.contains("TableScan"), "{sql}: {read}");
    }
}

const OLD_PAGE_OF_DETAILS: &str = "SELECT VALUE id FROM fact WHERE \
    ($history OR (stopped_at IS NONE AND invalid_at IS NONE AND expired_at IS NONE)) \
    AND ($source IS NONE OR id IN (SELECT VALUE in FROM derived_from WHERE out = $source) \
        OR id IN array::flatten((SELECT VALUE fact_ids FROM memory_job WHERE episode = $source))) \
    AND ($before_time = NONE OR created_at < $before_time \
        OR (created_at = $before_time AND id < $before_id)) \
    ORDER BY created_at DESC, id DESC LIMIT $limit;";
const OLD_PAGE_OF_SOURCES: &str = "SELECT VALUE id FROM episode
     WHERE ($stopped OR (revoked_at IS NONE AND raw_withdrawn_at IS NONE))
     AND ($fact IS NONE OR id IN (SELECT VALUE out FROM derived_from WHERE in = $fact)
         OR id IN (SELECT VALUE episode FROM memory_job WHERE fact_ids CONTAINS $fact))
     ORDER BY occurred_at DESC, id DESC LIMIT $limit;";

#[tokio::test]
async fn details_of_one_source_and_sources_of_one_detail_are_the_same_as_before() {
    let store = seeded().await;
    for history in [false, true] {
        for index in [0, 5, 6, 11, 12, 13, 37, 41, 104, 399] {
            let page = store
                .memory_page(MemoryListQuery {
                    source: Some(EpisodeId(episode(index).to_sql())),
                    include_history: history,
                    with_overview: false,
                    limit: 1,
                    ..MemoryListQuery::default()
                })
                .await
                .unwrap();
            let mut now: Vec<String> = page.facts.iter().map(|fact| fact.id.0.clone()).collect();
            // The second page is asked for from where the first one stopped.
            if let Some(next) = page.next {
                let rest = store
                    .memory_page(MemoryListQuery {
                        source: Some(EpisodeId(episode(index).to_sql())),
                        include_history: history,
                        with_overview: false,
                        before: Some(next),
                        limit: 10,
                        ..MemoryListQuery::default()
                    })
                    .await
                    .unwrap();
                now.extend(rest.facts.iter().map(|fact| fact.id.0.clone()));
            }
            let before: Vec<Value> = store
                .query(
                    OLD_PAGE_OF_DETAILS,
                    (
                        "source",
                        episode(index),
                        "history",
                        history,
                        "before_time",
                        Option::<i64>::None,
                        "before_id",
                        Option::<RecordId>::None,
                        "limit",
                        50,
                    ),
                )
                .await
                .unwrap()
                .take(0)
                .unwrap();
            let before: Vec<String> = before.iter().map(ToSql::to_sql).collect();
            assert_eq!(now, before, "details of source {index}");
        }
        for index in [0, 1, 5, 6, 11, 13, 41, 42, 104, 399] {
            let page = store
                .source_page(sovra_core::MemorySourceQuery {
                    fact: Some(FactId(fact(index).to_sql())),
                    include_stopped: history,
                    limit: 20,
                    ..sovra_core::MemorySourceQuery::default()
                })
                .await
                .unwrap();
            let now: Vec<String> = page
                .sources
                .iter()
                .map(|source| source.id.0.clone())
                .collect();
            let before: Vec<Value> = store
                .query(
                    OLD_PAGE_OF_SOURCES,
                    ("fact", fact(index), "stopped", history, "limit", 21),
                )
                .await
                .unwrap()
                .take(0)
                .unwrap();
            let before: Vec<String> = before.iter().map(ToSql::to_sql).collect();
            assert_eq!(now, before, "sources of detail {index}");
        }
    }
    // A detail made from two sources really has both, so the comparison is not of
    // two empty lists.
    let page = store
        .source_page(sovra_core::MemorySourceQuery {
            fact: Some(FactId(fact(13).to_sql())),
            limit: 20,
            ..sovra_core::MemorySourceQuery::default()
        })
        .await
        .unwrap();
    assert_eq!(page.sources.len(), 2);

    let read = plan(
        &store,
        "LET $details = array::union($source<-derived_from<-fact, array::flatten((SELECT VALUE fact_ids FROM memory_job WHERE episode = $source)));
         SELECT id FROM $details ORDER BY created_at DESC, id DESC LIMIT 5",
        ("source", episode(13)),
    )
    .await;
    assert!(!read.contains("TableScan"), "{read}");
    let read = plan(
        &store,
        "SELECT id FROM $fact->derived_from->episode",
        ("fact", fact(13)),
    )
    .await;
    assert!(walks_edges(&read), "{read}");
    assert!(!read.contains("TableScan"), "{read}");
    let jobs = plan(
        &store,
        "SELECT VALUE fact_ids FROM memory_job WHERE episode = $source",
        ("source", episode(13)),
    )
    .await;
    assert!(jobs.contains("memory_job_episode"), "{jobs}");
    let produced = plan(
        &store,
        "SELECT VALUE episode FROM $fact<-produced<-memory_job",
        ("fact", fact(104)),
    )
    .await;
    assert!(walks_edges(&produced), "{produced}");
    assert!(!produced.contains("TableScan"), "{produced}");
}

/// `SurrealDB` 3 picked an index on the listed details of a job when one existed, and
/// then found nothing. `SurrealDB` 4 finds the right jobs. It reads the job table for
/// them, with an index or without one, so an index would only cost writes.
#[tokio::test]
async fn an_index_on_the_details_a_job_produced_changes_no_answer_on_this_engine() {
    let store = seeded().await;
    let lookup = "SELECT VALUE episode FROM memory_job WHERE fact_ids CONTAINS $fact";
    let mut right = rows(&store, lookup, ("fact", fact(104))).await;
    right.sort();
    assert_eq!(right.len(), 2);
    for fields in ["fact_ids.*", "fact_ids"] {
        store
            .query(
                &format!("DEFINE INDEX OVERWRITE probe ON memory_job FIELDS {fields};"),
                surrealdb::types::Object::default(),
            )
            .await
            .unwrap();
        let mut indexed = rows(&store, lookup, ("fact", fact(104))).await;
        indexed.sort();
        assert_eq!(indexed, right, "{fields}");
        let read = plan(&store, lookup, ("fact", fact(104))).await;
        assert!(read.contains("TableScan"), "{fields}: {read}");
    }
}

const OLD_REVOKE: &str = "UPDATE $version_sources SET revoked_at = revoked_at ?? $at;
    LET $facts = array::flatten((SELECT VALUE fact_ids FROM memory_job WHERE episode IN $version_sources));
    UPDATE fact SET stopped_at = stopped_at ?? $at, invalid_at = invalid_at ?? $at, expired_at = expired_at ?? $at
        WHERE id IN $facts OR id IN (SELECT VALUE in FROM derived_from WHERE out IN $version_sources);
    UPDATE memory_job SET state = 'cancelled', token = NONE
        WHERE episode IN $version_sources AND state IN ['pending', 'processing', 'failed'];
    COMMIT TRANSACTION;";

#[tokio::test]
async fn stopping_a_source_changes_the_same_rows_as_before() {
    let (before, now) = (seeded().await, seeded().await);
    // A job that never listed its details must not stop the whole change.
    for store in [&before, &now] {
        store
            .query(
                "CREATE memory_job:unlisted SET episode = episode:k21, state = 'failed', attempts = 1;",
                surrealdb::types::Object::default(),
            )
            .await
            .unwrap();
    }
    let untouched = everything(&now).await;
    // One of a family of versions, one alone, one that two details came from.
    for index in [21, 104, 12] {
        let statement = [
            "BEGIN TRANSACTION;
             IF !record::exists($source) { THROW 'Original source not found'; };
             UPDATE meta:memory_facts SET revision += 1;
             UPDATE meta:remembering SET revision += 1;
             LET $sources = [$source];",
            super::sources::SOURCE_VERSION_FAMILY,
            OLD_REVOKE,
        ]
        .concat();
        before
            .query(&statement, ("source", episode(index), "at", 9_000_i64))
            .await
            .unwrap();
        now.revoke_evidence(&EpisodeId(episode(index).to_sql()), Timestamp(9_000))
            .await
            .unwrap();
    }
    let after = everything(&now).await;
    assert_ne!(after, untouched);
    assert_eq!(after, everything(&before).await);
}

const OLD_REMOVAL: &str = "
    UPDATE $family SET stopped_at = stopped_at ?? $at,
        invalid_at = invalid_at ?? $at, expired_at = expired_at ?? $at;
    UPDATE $version_sources SET raw_withdrawn_at = raw_withdrawn_at ?? $at;
    UPDATE memory_job SET state = 'cancelled', token = NONE
        WHERE episode IN $version_sources AND state IN ['pending', 'processing', 'failed'];
    COMMIT TRANSACTION;";

#[tokio::test]
async fn removing_a_detail_with_its_history_changes_the_same_rows_as_before() {
    let (before, now) = (seeded().await, seeded().await);
    let untouched = everything(&now).await;
    for (round, family) in [
        vec![fact(5), fact(4)],
        vec![fact(13)],
        vec![fact(21), fact(104), fact(11)],
    ]
    .into_iter()
    .enumerate()
    {
        let revision = u64::try_from(round).unwrap();
        let statement = [
            "BEGIN TRANSACTION;
             IF meta:memory_facts.revision != $revision { THROW 'memory_removal_revision_changed'; };
             UPDATE meta:memory_facts SET revision += 1;
             UPDATE meta:remembering SET revision += 1;
             LET $sources = array::union(
                 (SELECT VALUE out FROM derived_from WHERE in IN $family),
                 (SELECT VALUE episode FROM memory_job WHERE fact_ids CONTAINSANY $family));
             ",
            super::sources::SOURCE_VERSION_FAMILY,
            OLD_REMOVAL,
        ]
        .concat();
        before
            .query(
                &statement,
                (
                    "family",
                    family.clone(),
                    "revision",
                    revision,
                    "at",
                    9_000_i64,
                ),
            )
            .await
            .unwrap();
        now.commit_removal(family, revision, Timestamp(9_000))
            .await
            .unwrap();
    }
    let after = everything(&now).await;
    assert_ne!(after, untouched);
    assert_eq!(after, everything(&before).await);
}

const OLD_STOP: &str = "BEGIN TRANSACTION; UPDATE meta:memory_facts SET revision += 1; UPDATE $fact SET stopped_at = stopped_at ?? $at, invalid_at = invalid_at ?? $at, expired_at = expired_at ?? $at RETURN VALUE id;
     UPDATE episode SET raw_withdrawn_at = raw_withdrawn_at ?? $at WHERE id IN (SELECT VALUE episode FROM memory_job WHERE fact_ids CONTAINS $fact);
     UPDATE memory_job SET state = 'cancelled', token = NONE
         WHERE state IN ['pending', 'processing'] AND (episode.revoked_at IS NOT NONE OR episode.raw_withdrawn_at IS NOT NONE);
     COMMIT TRANSACTION;";

#[tokio::test]
async fn stopping_a_detail_changes_the_same_rows_as_before() {
    let (before, now) = (seeded().await, seeded().await);
    let untouched = everything(&now).await;
    // One listed by two jobs, one listed by none, one already stopped.
    for index in [104, 6, 37, 1] {
        before
            .query(OLD_STOP, ("fact", fact(index), "at", 9_000_i64))
            .await
            .unwrap();
        now.stop_memory(&FactId(fact(index).to_sql()), Timestamp(9_000))
            .await
            .unwrap();
    }
    let after = everything(&now).await;
    assert_ne!(after, untouched);
    assert_eq!(after, everything(&before).await);
}

const OLD_LINKS: &str = "BEGIN TRANSACTION;
     FOR $link IN $links {
         IF !record::exists($link.newer) OR !record::exists($link.older) {
             THROW 'saved detail no longer exists';
         };
         LET $forward = (SELECT VALUE id FROM repeats WHERE in = $link.newer AND out = $link.older LIMIT 1);
         LET $reverse = (SELECT VALUE id FROM repeats WHERE in = $link.older AND out = $link.newer LIMIT 1);
         IF array::len($forward) = 0 AND array::len($reverse) = 0 {
             RELATE ($link.newer)->repeats->($link.older);
         };
     };
     COMMIT TRANSACTION;";

#[tokio::test]
async fn linking_repeated_details_adds_the_same_links_as_before() {
    let (before, now) = (seeded().await, seeded().await);
    let untouched = everything(&now).await;
    // Already linked, linked the other way round, new, and the new one again.
    let pairs = [(7, 6), (16, 17), (30, 31), (31, 30), (200, 3), (200, 4)];
    let old_links: Vec<Value> = pairs
        .iter()
        .map(|(newer, older)| {
            Value::Object(surrealdb::types::Object::from(
                std::collections::BTreeMap::from([
                    ("newer".to_owned(), Value::RecordId(fact(*newer))),
                    ("older".to_owned(), Value::RecordId(fact(*older))),
                ]),
            ))
        })
        .collect();
    before.query(OLD_LINKS, ("links", old_links)).await.unwrap();
    let links: Vec<MemorySameDetail> = pairs
        .iter()
        .map(|(newer, older)| MemorySameDetail {
            newer: FactId(fact(*newer).to_sql()),
            older: FactId(fact(*older).to_sql()),
        })
        .collect();
    now.link_repeated_details(&links).await.unwrap();
    let after = everything(&now).await;
    assert_ne!(after, untouched);
    assert_eq!(after, everything(&before).await);
}

const OLD_RELATED_ENTITY_RECALL: &str = "SELECT VALUE id FROM fact
    WHERE stopped_at IS NONE AND invalid_at IS NONE AND expired_at IS NONE
    AND $entity IN entities ORDER BY created_at DESC LIMIT $limit;";

const OLD_RECENT_BACKGROUND: &str = "SELECT VALUE id FROM fact
    WHERE stopped_at IS NONE AND invalid_at IS NONE AND expired_at IS NONE
    AND (valid_at IS NONE OR valid_at <= $valid)
    ORDER BY created_at DESC LIMIT $limit;";

const OLD_PROFILE_FACTS: &str = "SELECT VALUE id FROM fact
    WHERE stopped_at IS NONE AND invalid_at IS NONE AND expired_at IS NONE
    AND (extractor IS NONE OR entities CONTAINSANY ['user', 'User', 'USER', 'you', 'You'])
    ORDER BY created_at DESC LIMIT $limit;";

#[tokio::test]
async fn related_entity_profile_and_recent_recall_match_full_scans_and_use_indexes() {
    let store = seeded().await;
    // Active entities, superseded-only entity, missing entity, and a case-sensitive
    // collision share one lowercase node without changing recall's exact match.
    for entity in ["subject3", "subject4", "subject9", "user", "missing"] {
        let mut query = sovra_core::RecallQuery::recent(8);
        query.entity = Some(entity.to_owned());
        let now: Vec<String> = store
            .recall(query)
            .await
            .unwrap()
            .into_iter()
            .map(|hit| hit.fact.id.0)
            .collect();
        let before: Vec<Value> = store
            .query(
                OLD_RELATED_ENTITY_RECALL,
                ("entity", entity, "limit", 8_i64),
            )
            .await
            .unwrap()
            .take(0)
            .unwrap();
        let before: Vec<String> = before.iter().map(ToSql::to_sql).collect();
        assert_eq!(now, before, "related entity {entity}");
    }
    // Non-empty check so the test doesn't compare only empty slices.
    let mut subject3 = sovra_core::RecallQuery::recent(8);
    subject3.entity = Some("subject3".into());
    assert_ne!(
        store.recall(subject3).await.unwrap(),
        [] as [sovra_core::RecalledFact; 0]
    );

    // Exact case sensitivity: lowercase lookup must not return mixed-case rows.
    store
        .save_fact(sovra_core::NewFact {
            content: "Mixed case note".into(),
            entities: vec!["Alice".into()],
            source: None,
            embedding: None,
            valid_at: None,
            replaces: None,
        })
        .await
        .unwrap();
    let alice_lower = store
        .save_fact(sovra_core::NewFact {
            content: "Lowercase note".into(),
            entities: vec!["alice".into()],
            source: None,
            embedding: None,
            valid_at: None,
            replaces: None,
        })
        .await
        .unwrap();
    let mut q_lower = sovra_core::RecallQuery::recent(8);
    q_lower.entity = Some("alice".into());
    assert_eq!(
        store
            .recall(q_lower)
            .await
            .unwrap()
            .into_iter()
            .map(|hit| hit.fact.id)
            .collect::<Vec<_>>(),
        vec![alice_lower]
    );

    // Recent background equivalence (with valid_at cutoff and without).
    let mut bg = sovra_core::RecallQuery::recent(8);
    bg.valid_at = Some(Timestamp(120));
    let now_bg: Vec<String> = store
        .recall(bg)
        .await
        .unwrap()
        .into_iter()
        .map(|hit| hit.fact.id.0)
        .collect();
    let before_bg: Vec<Value> = store
        .query(OLD_RECENT_BACKGROUND, ("valid", 120_i64, "limit", 8_i64))
        .await
        .unwrap()
        .take(0)
        .unwrap();
    let before_bg: Vec<String> = before_bg.iter().map(ToSql::to_sql).collect();
    assert_eq!(now_bg, before_bg);
    assert_eq!(now_bg.len(), 8);

    // Profile facts equivalence (mix of extracted facts and typed notes).
    store
        .query(
            "UPDATE fact:k10 SET extractor = 'model';
             UPDATE fact:k11 SET extractor = 'model', entities = ['other'];
             UPDATE fact:k12 SET extractor = 'model', entities = ['User'];
             UPDATE fact:k13 SET extractor = 'model', entities = ['You'];",
            surrealdb::types::Object::default(),
        )
        .await
        .unwrap();
    let now_profile: Vec<String> = store
        .profile_facts(64)
        .await
        .unwrap()
        .into_iter()
        .map(|fact| fact.id.0)
        .collect();
    let before_profile: Vec<Value> = store
        .query(OLD_PROFILE_FACTS, ("limit", 64_i64))
        .await
        .unwrap()
        .take(0)
        .unwrap();
    let before_profile: Vec<String> = before_profile.iter().map(ToSql::to_sql).collect();
    assert_eq!(now_profile, before_profile);
    assert_eq!(now_profile.len(), 64);

    // Plan invariants on the pinned engine.
    let entity_plan = plan(
        &store,
        "SELECT VALUE <-mentions<-fact FROM entity WHERE name_lower = $entity_lower",
        ("entity_lower", "subject3"),
    )
    .await;
    assert!(entity_plan.contains("entity_name_lower"), "{entity_plan}");
    assert!(walks_edges(&entity_plan), "{entity_plan}");
    assert!(!entity_plan.contains("TableScan"), "{entity_plan}");

    let related_plan = plan(
        &store,
        "LET $candidates = array::distinct(array::flatten((SELECT VALUE <-mentions<-fact FROM entity WHERE name_lower = $entity_lower)));
         SELECT id FROM $candidates WHERE stopped_at IS NONE AND invalid_at IS NONE AND expired_at IS NONE AND $entity IN entities ORDER BY created_at DESC LIMIT 8",
        ("entity_lower", "subject3", "entity", "subject3"),
    )
    .await;
    assert!(related_plan.contains("Values"), "{related_plan}");
    assert!(!related_plan.contains("TableScan"), "{related_plan}");

    // `fact_active_created` (stopped_at, invalid_at, expired_at, created_at) was
    // tried and dropped after on-disk SurrealKV measurements showed backward index
    // scans doing random point fetches when `valid_at <= $valid` rejects rows
    // (623 ms vs 49.5 ms on `recent_background`) and `BitmapAnd` slowing FTS queries
    // (~1.7–1.8×). Keep full-text index coverage checked without forcing it.
    let text_plan = plan(
        &store,
        &format!(
            "SELECT {}, search::score(1) AS text_score FROM fact \
             WHERE content @1@ $text AND stopped_at IS NONE AND invalid_at IS NONE \
             AND expired_at IS NONE AND (valid_at IS NONE OR valid_at <= $valid) \
             ORDER BY text_score DESC LIMIT 24",
            super::facts::FIELDS
        ),
        ("text", "detail", "valid", 1_000_i64),
    )
    .await;
    assert!(text_plan.contains("fact_text"), "{text_plan}");
    assert!(!text_plan.contains("TableScan"), "{text_plan}");

    let facts_entity_plan = plan(
        &store,
        "SELECT VALUE id FROM entity WHERE name_lower = $entity_lower LIMIT 1",
        ("entity_lower", "subject3"),
    )
    .await;
    assert!(
        facts_entity_plan.contains("entity_name_lower"),
        "{facts_entity_plan}"
    );
    assert!(
        !facts_entity_plan.contains("TableScan"),
        "{facts_entity_plan}"
    );

    let source_plan = plan(
        &store,
        "SELECT id FROM episode WITH INDEX episode_text WHERE $enabled AND content @0@ $term0 LIMIT 12",
        ("enabled", true, "term0", "wording"),
    )
    .await;
    assert!(source_plan.contains("episode_text"), "{source_plan}");
    assert!(!source_plan.contains("RecordIdScan"), "{source_plan}");
}
