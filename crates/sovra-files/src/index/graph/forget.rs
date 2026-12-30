//! Takes knowledge read from a file out again, together with its copied text.
//!
//! Automatic claims go completely. Records a person decided on stay, and so does any
//! automatic claim or entity such a record builds on.

use std::collections::BTreeSet;

use super::super::{BatchWrites as _, is_db_error};
use super::{NO_DETAILS, db_error, decode, json, missing, proposal};
use rusqlite::{Connection, OptionalExtension as _, params};
use sovra_core::file_index::{
    IndexError,
    graph::{KnowledgeProposal, ProposalState},
};

/// Deletes the automatic claims read from a file, spending at most `budget` records.
/// Returns whether none are left.
pub(in crate::index) fn claims(
    db: &Connection,
    file: &str,
    budget: &mut usize,
) -> Result<bool, IndexError> {
    let replaced = replaced(db)?;
    let mut after = 0_i64;
    loop {
        let found: Option<(i64, i64)> = db
            .prepare_cached(
                "SELECT e.id,e.proposal_id FROM index_knowledge_evidence e
                 JOIN index_knowledge_proposals p ON p.id=e.proposal_id
                 WHERE e.file_id=?1 AND e.id>?2 AND p.state='\"automatic\"' ORDER BY e.id LIMIT 1",
            )
            .and_then(|mut statement| {
                statement
                    .query_row(params![file, after], |row| Ok((row.get(0)?, row.get(1)?)))
                    .optional()
            })
            .map_err(|e| db_error(&e))?;
        let Some((evidence, id)) = found else {
            return Ok(true);
        };
        after = evidence;
        *budget = budget.saturating_sub(claim(db, id, &replaced)?);
        if *budget == 0 {
            return Ok(false);
        }
    }
}

/// What still has to be done with one saved claim.
struct Leftover {
    id: i64,
    state: ProposalState,
    /// A file it was read from is gone from the index.
    lost: bool,
}

/// Goes through the claims after `position` and spends at most `budget` records.
///
/// Automatic claims and unanswered suggestions lose what they hold of files that are
/// gone. Automatic claims of earlier versions of Sovra held two copies of each passage
/// they cite; those become a reference. Returns the new position, or nothing at the end.
pub(in crate::index) fn sweep(
    db: &Connection,
    position: i64,
    looked_at: i64,
    mut budget: usize,
) -> Result<Option<i64>, IndexError> {
    let end: Option<i64> = db
        .query_row(
            "SELECT max(id) FROM (SELECT id FROM index_knowledge_proposals WHERE id>?1 ORDER BY id LIMIT ?2)",
            [position, looked_at],
            |row| row.get(0),
        )
        .map_err(|e| db_error(&e))?;
    let Some(end) = end else {
        withdraw_unsupported(db)?;
        return Ok(None);
    };
    // Asking for the length does not load the copies.
    let leftovers = db
        .prepare_cached(
            "SELECT id,state,lost FROM (
                SELECT p.id,p.state,octet_length(p.details)>?3 AS copied,EXISTS(
                    SELECT 1 FROM index_knowledge_evidence e WHERE e.proposal_id=p.id
                    AND (e.root_id IS NULL OR e.file_id IS NULL OR e.version_id IS NULL)
                ) AS lost FROM index_knowledge_proposals p WHERE p.id>?1 AND p.id<=?2
             ) WHERE (lost AND state<>'\"accepted\"') OR (copied AND state='\"automatic\"')
             ORDER BY id LIMIT ?4",
        )
        .and_then(|mut statement| {
            statement
                .query_map(
                    params![
                        position,
                        end,
                        i64::try_from(NO_DETAILS.len()).unwrap_or(i64::MAX),
                        i64::try_from(budget).unwrap_or(i64::MAX)
                    ],
                    |row| Ok((row.get(0)?, row.get::<_, String>(1)?, row.get(2)?)),
                )?
                .collect::<rusqlite::Result<Vec<_>>>()
        })
        .map_err(|e| db_error(&e))?
        .into_iter()
        .map(|(id, state, lost)| {
            Ok(Leftover {
                id,
                state: decode(&state)?,
                lost,
            })
        })
        .collect::<Result<Vec<_>, IndexError>>()?;
    let full = leftovers.len() == budget;
    let last = leftovers.last().map_or(end, |leftover| leftover.id);
    let replaced = replaced(db)?;
    for Leftover { id, state, lost } in leftovers {
        let spent = match (state, lost) {
            (ProposalState::Automatic, true) => claim(db, id, &replaced)?,
            (ProposalState::Automatic, false) => {
                unquote(db, id)?;
                2
            }
            (ProposalState::Pending | ProposalState::Rejected, _) => {
                withdraw(db, id)?;
                2
            }
            (ProposalState::Accepted, _) => 0,
        };
        budget = budget.saturating_sub(spent);
        if budget == 0 {
            return Ok(Some(id));
        }
    }
    Ok(Some(if full { last } else { end }))
}

/// Relationships that one a person accepted has replaced. They stay as its history.
fn replaced(db: &Connection) -> Result<BTreeSet<String>, IndexError> {
    db.prepare_cached(
        "SELECT json_extract(r.details,'$.replaces') FROM index_knowledge_proposals p
         JOIN index_knowledge_relations r ON r.proposal_id=p.id
         WHERE p.state='\"accepted\"' AND json_extract(r.details,'$.replaces') IS NOT NULL",
    )
    .and_then(|mut statement| {
        statement
            .query_map([], |row| row.get(0))?
            .collect::<rusqlite::Result<_>>()
    })
    .map_err(|e| db_error(&e))
}

/// Deletes one automatic claim and the entities only it mentions. Returns how many
/// records went. What accepted knowledge builds on stays, without its copied text.
fn claim(db: &Connection, id: i64, replaced: &BTreeSet<String>) -> Result<usize, IndexError> {
    let relations: Vec<(String, Option<String>, Option<String>)> = db
        .prepare_cached(
            "SELECT id,subject,object FROM index_knowledge_relations WHERE proposal_id=?1",
        )
        .and_then(|mut statement| {
            statement
                .query_map([id], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?
                .collect::<rusqlite::Result<_>>()
        })
        .map_err(|e| db_error(&e))?;
    let mut entities: BTreeSet<String> = named(
        db,
        "SELECT s.entity_id FROM index_knowledge_evidence e
         JOIN index_knowledge_entity_sources s ON s.evidence_id=e.id WHERE e.proposal_id=?1",
        &id,
    )?
    .into_iter()
    .collect();
    let mut gone = 0;
    for (relation, subject, object) in relations {
        entities.extend(subject);
        entities.extend(object);
        if replaced.contains(&relation) {
            continue;
        }
        remove(
            db,
            "DELETE FROM index_knowledge_relation_sources WHERE relation_id=?1",
            &relation,
        )?;
        gone += remove(
            db,
            "DELETE FROM index_knowledge_relations WHERE id=?1",
            &relation,
        )?;
    }
    // Claims share their entities. The citations of an entity belong to the claim that
    // mentioned it first, and wait until the last claim about it is gone.
    let mut claims = BTreeSet::from([id]);
    for entity in entities {
        let used: bool = db
            .prepare_cached(
                "SELECT EXISTS(SELECT 1 FROM index_knowledge_relations WHERE subject=?1)
                 OR EXISTS(SELECT 1 FROM index_knowledge_relations WHERE object=?1)",
            )
            .and_then(|mut statement| statement.query_row([&entity], |row| row.get(0)))
            .map_err(|e| db_error(&e))?;
        if used {
            continue;
        }
        claims.extend(
            named(
                db,
                "SELECT e.proposal_id FROM index_knowledge_entity_sources s
                 JOIN index_knowledge_evidence e ON e.id=s.evidence_id WHERE s.entity_id=?1",
                &entity,
            )?
            .into_iter()
            .collect::<BTreeSet<i64>>(),
        );
        remove(
            db,
            "DELETE FROM index_knowledge_entity_sources WHERE entity_id=?1",
            &entity,
        )?;
        gone += remove(
            db,
            "DELETE FROM index_knowledge_entities WHERE id=?1",
            &entity,
        )?;
    }
    for claim in claims {
        gone += remove(
            db,
            "DELETE FROM index_knowledge_evidence WHERE proposal_id=?1
             AND NOT EXISTS(SELECT 1 FROM index_knowledge_entity_sources WHERE evidence_id=index_knowledge_evidence.id)
             AND NOT EXISTS(SELECT 1 FROM index_knowledge_relation_sources WHERE evidence_id=index_knowledge_evidence.id)",
            &claim,
        )?;
        let deleted = remove(
            db,
            "DELETE FROM index_knowledge_proposals WHERE id=?1
             AND NOT EXISTS(SELECT 1 FROM index_knowledge_evidence WHERE proposal_id=?1)
             AND NOT EXISTS(SELECT 1 FROM index_knowledge_relations WHERE proposal_id=?1)",
            &claim,
        )?;
        if deleted == 0 {
            unquote(db, claim)?;
        }
        gone += deleted;
    }
    Ok(gone)
}

/// Clears the passages copied from a file into everything a person has not accepted.
/// A suggestion still waiting for an answer counts as rejected: its source is gone.
pub(in crate::index) fn quotations(db: &Connection, file: &str) -> Result<(), IndexError> {
    let quoting: Vec<i64> = named(
        db,
        "SELECT DISTINCT p.id FROM index_knowledge_evidence e
         JOIN index_knowledge_proposals p ON p.id=e.proposal_id
         WHERE e.file_id=?1 AND p.state IN ('\"pending\"','\"rejected\"')",
        &file,
    )?;
    quoting.into_iter().try_for_each(|id| withdraw(db, id))
}

/// Rejects waiting suggestions that build on knowledge which has been deleted. One
/// that cannot be read any more would otherwise hide every other suggestion.
pub(in crate::index) fn withdraw_unsupported(db: &Connection) -> Result<(), IndexError> {
    let waiting = db
        .prepare_cached("SELECT id FROM index_knowledge_proposals WHERE state='\"pending\"'")
        .and_then(|mut statement| {
            statement
                .query_map([], |row| row.get::<_, i64>(0))?
                .collect::<rusqlite::Result<Vec<_>>>()
        })
        .map_err(|e| db_error(&e))?;
    for id in waiting {
        match proposal(db, u64::try_from(id).map_err(|_| missing())?) {
            Err(error) if is_db_error(&error) => return Err(error),
            Err(_) => withdraw(db, id)?,
            Ok(_) => {}
        }
    }
    Ok(())
}

/// Rejects a suggestion that is still waiting and clears the passages it copied.
fn withdraw(db: &Connection, id: i64) -> Result<(), IndexError> {
    let (details, state): (String, String) = db
        .query_row(
            "SELECT details,state FROM index_knowledge_proposals WHERE id=?1",
            [id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .map_err(|e| db_error(&e))?;
    let state = match decode(&state)? {
        ProposalState::Pending => ProposalState::Rejected,
        decided => decided,
    };
    // One that cannot be read can hold copied text as well, and nobody can open it.
    let details = match decode::<KnowledgeProposal>(&details) {
        Ok(mut withdrawn) => {
            withdrawn.state = state;
            for passage in &mut withdrawn.sources {
                passage.text.clear();
                passage.note = None;
            }
            json(&withdrawn)?
        }
        Err(_) => NO_DETAILS.to_owned(),
    };
    db.execute(
        "UPDATE index_knowledge_proposals SET state=?2,details=?3 WHERE id=?1",
        params![id, json(&state)?, details],
    )
    .map_err(|e| db_error(&e))?;
    clear_snapshots(db, id)
}

/// Turns the copies an automatic claim holds into references.
fn unquote(db: &Connection, id: i64) -> Result<(), IndexError> {
    db.execute_cached(
        "UPDATE index_knowledge_proposals SET details=?2 WHERE id=?1 AND state='\"automatic\"'",
        params![id, NO_DETAILS],
    )
    .map_err(|e| db_error(&e))?;
    clear_snapshots(db, id)
}

fn clear_snapshots(db: &Connection, proposal: i64) -> Result<(), IndexError> {
    remove(
        db,
        "UPDATE index_knowledge_evidence SET snapshot=json_set(snapshot,'$.text','','$.note',NULL)
         WHERE proposal_id=?1",
        &proposal,
    )?;
    Ok(())
}

fn named<T: rusqlite::types::FromSql>(
    db: &Connection,
    sql: &str,
    id: &dyn rusqlite::ToSql,
) -> Result<Vec<T>, IndexError> {
    db.prepare_cached(sql)
        .and_then(|mut statement| {
            statement
                .query_map([id], |row| row.get(0))?
                .collect::<rusqlite::Result<_>>()
        })
        .map_err(|e| db_error(&e))
}

fn remove(db: &Connection, sql: &str, id: &dyn rusqlite::ToSql) -> Result<usize, IndexError> {
    db.execute_cached(sql, [id]).map_err(|e| db_error(&e))
}
