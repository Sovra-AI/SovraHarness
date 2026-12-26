//! Takes knowledge read from a file out again, together with its copied text.
//!
//! Automatic claims go completely. Records a person decided on stay, and so does any
//! automatic claim or entity such a record builds on.

use super::super::{BatchWrites as _, is_db_error};
use super::{db_error, decode, json, missing, proposal};
use rusqlite::{Connection, params};
use sovra_core::file_index::{
    IndexError,
    graph::{KnowledgeProposal, ProposalState},
};

/// Evidence of claims that no person has decided on, for one file.
const AUTOMATIC: &str = "index_knowledge_evidence e JOIN index_knowledge_proposals p
    ON p.id=e.proposal_id AND p.state='\"automatic\"'";

/// Deletes the automatic claims read from a file, spending at most `budget` records.
/// Returns whether none are left.
pub(in crate::index) fn claims(
    db: &Connection,
    file: &str,
    budget: &mut usize,
) -> Result<bool, IndexError> {
    // Relationships first, so that the entities they connect are free to go.
    let relations = named(
        db,
        &format!(
            "SELECT DISTINCT r.id FROM {AUTOMATIC} JOIN index_knowledge_relations r ON r.proposal_id=p.id
             WHERE e.file_id=?1 AND r.id NOT IN (
                SELECT json_extract(kept.details,'$.replaces') FROM index_knowledge_proposals decided
                JOIN index_knowledge_relations kept ON kept.proposal_id=decided.id
                WHERE decided.state='\"accepted\"' AND json_extract(kept.details,'$.replaces') IS NOT NULL
             ) LIMIT ?2"
        ),
        file,
        *budget,
    )?;
    for id in &relations {
        remove(
            db,
            "DELETE FROM index_knowledge_relation_sources WHERE relation_id=?1",
            id,
        )?;
        remove(db, "DELETE FROM index_knowledge_relations WHERE id=?1", id)?;
    }
    if spend(budget, relations.len()) {
        return Ok(false);
    }
    let entities = named(
        db,
        &format!(
            "SELECT DISTINCT s.entity_id FROM {AUTOMATIC}
             JOIN index_knowledge_entity_sources s ON s.evidence_id=e.id WHERE e.file_id=?1
             AND NOT EXISTS(SELECT 1 FROM index_knowledge_relations WHERE subject=s.entity_id)
             AND NOT EXISTS(SELECT 1 FROM index_knowledge_relations WHERE object=s.entity_id)
             LIMIT ?2"
        ),
        file,
        *budget,
    )?;
    for id in &entities {
        remove(
            db,
            "DELETE FROM index_knowledge_entity_sources WHERE entity_id=?1",
            id,
        )?;
        remove(db, "DELETE FROM index_knowledge_entities WHERE id=?1", id)?;
    }
    if spend(budget, entities.len()) {
        return Ok(false);
    }
    let evidence = db
        .prepare_cached(&format!(
            "SELECT e.id,p.id FROM {AUTOMATIC} WHERE e.file_id=?1
             AND NOT EXISTS(SELECT 1 FROM index_knowledge_entity_sources WHERE evidence_id=e.id)
             AND NOT EXISTS(SELECT 1 FROM index_knowledge_relation_sources WHERE evidence_id=e.id)
             LIMIT ?2"
        ))
        .and_then(|mut statement| {
            statement
                .query_map(params![file, limit(*budget)], |row| {
                    Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?))
                })?
                .collect::<rusqlite::Result<Vec<_>>>()
        })
        .map_err(|e| db_error(&e))?;
    for (id, proposal) in &evidence {
        remove(db, "DELETE FROM index_knowledge_evidence WHERE id=?1", id)?;
        remove(
            db,
            "DELETE FROM index_knowledge_proposals WHERE id=?1
             AND NOT EXISTS(SELECT 1 FROM index_knowledge_evidence WHERE proposal_id=?1)
             AND NOT EXISTS(SELECT 1 FROM index_knowledge_relations WHERE proposal_id=?1)",
            proposal,
        )?;
    }
    Ok(!spend(budget, evidence.len()))
}

/// Clears the passages copied from a file into everything a person has not accepted.
/// A suggestion still waiting for an answer counts as rejected: its source is gone.
pub(in crate::index) fn quotations(db: &Connection, file: &str) -> Result<(), IndexError> {
    let quoting = db
        .prepare_cached(
            "SELECT DISTINCT p.id FROM index_knowledge_evidence e
             JOIN index_knowledge_proposals p ON p.id=e.proposal_id
             WHERE e.file_id=?1 AND p.state<>'\"accepted\"'",
        )
        .and_then(|mut statement| {
            statement
                .query_map([file], |row| row.get::<_, i64>(0))?
                .collect::<rusqlite::Result<Vec<_>>>()
        })
        .map_err(|e| db_error(&e))?;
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

fn withdraw(db: &Connection, id: i64) -> Result<(), IndexError> {
    let (details, state): (String, String) = db
        .query_row(
            "SELECT details,state FROM index_knowledge_proposals WHERE id=?1",
            [id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .map_err(|e| db_error(&e))?;
    let mut withdrawn: KnowledgeProposal = decode(&details)?;
    withdrawn.state = match decode(&state)? {
        ProposalState::Pending => ProposalState::Rejected,
        decided => decided,
    };
    for passage in &mut withdrawn.sources {
        passage.text.clear();
        passage.note = None;
    }
    db.execute(
        "UPDATE index_knowledge_proposals SET state=?2,details=?3 WHERE id=?1",
        params![id, json(&withdrawn.state)?, json(&withdrawn)?],
    )
    .map_err(|e| db_error(&e))?;
    db.execute(
        "UPDATE index_knowledge_evidence SET snapshot=json_set(snapshot,'$.text','','$.note',NULL)
         WHERE proposal_id=?1",
        [id],
    )
    .map_err(|e| db_error(&e))?;
    Ok(())
}

fn named(db: &Connection, sql: &str, file: &str, most: usize) -> Result<Vec<String>, IndexError> {
    db.prepare_cached(sql)
        .and_then(|mut statement| {
            statement
                .query_map(params![file, limit(most)], |row| row.get(0))?
                .collect::<rusqlite::Result<_>>()
        })
        .map_err(|e| db_error(&e))
}

fn remove(db: &Connection, sql: &str, id: &dyn rusqlite::ToSql) -> Result<(), IndexError> {
    db.execute_cached(sql, [id])
        .map(|_| ())
        .map_err(|e| db_error(&e))
}

fn limit(most: usize) -> i64 {
    i64::try_from(most).unwrap_or(i64::MAX)
}

/// Returns whether the budget is used up.
fn spend(budget: &mut usize, used: usize) -> bool {
    *budget = budget.saturating_sub(used);
    *budget == 0
}
