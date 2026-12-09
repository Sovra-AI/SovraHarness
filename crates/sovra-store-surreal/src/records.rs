//! One table for every kind of company record and its settings row. Core writes
//! both JSON columns; this adapter orders pages and refuses stale writes atomically.

use sovra_core::MemoryError;
use sovra_core::records::RecordRow;
use surrealdb::types::SurrealValue;

use crate::{SurrealStore, backend};

#[derive(SurrealValue)]
struct StoredRecord {
    /// Kind and ID together: two kinds may use the same ID.
    record_key: String,
    kind: String,
    record_id: String,
    revision: i64,
    sort: String,
    summary_json: String,
    record_json: String,
}

/// The ordering columns travel with the page so the engine sorts on selected fields.
#[derive(SurrealValue)]
struct SummaryRow {
    summary_json: String,
    sort: String,
    record_id: String,
}

fn invalid(message: &str) -> MemoryError {
    MemoryError::InvalidInput(message.into())
}

fn key(kind: &str, id: &str) -> Result<String, MemoryError> {
    if kind.is_empty() || kind.len() > 32 || id.is_empty() || id.len() > 128 {
        return Err(invalid("A record needs a kind and an ID."));
    }
    Ok(format!("{kind}:{id}"))
}

impl SurrealStore {
    pub(crate) async fn record_list(
        &self,
        kind: &str,
        offset: usize,
        limit: usize,
    ) -> Result<Vec<String>, MemoryError> {
        let page = |value: usize| i64::try_from(value).map_err(|_| invalid("Page is too large."));
        let rows: Vec<SummaryRow> = self
            .query(
                "SELECT summary_json, sort, record_id FROM company_record WHERE kind = $kind ORDER BY sort, record_id LIMIT $limit START $offset;",
                ("kind", kind.to_owned(), "limit", page(limit)?, "offset", page(offset)?),
            )
            .await?
            .take(0)
            .map_err(|error| backend(&error))?;
        Ok(rows.into_iter().map(|row| row.summary_json).collect())
    }

    pub(crate) async fn record_get(
        &self,
        kind: &str,
        id: &str,
    ) -> Result<Option<String>, MemoryError> {
        let record = self
            .record_key("company_record", "record_key", &key(kind, id)?)
            .await?;
        self.query(
            "SELECT VALUE record_json FROM ONLY $record;",
            ("record", record),
        )
        .await?
        .take(0)
        .map_err(|error| backend(&error))
    }

    pub(crate) async fn record_save(
        &self,
        row: &RecordRow,
        expected: u64,
    ) -> Result<(), MemoryError> {
        if expected.checked_add(1) != Some(row.revision) {
            return Err(invalid("Record revision is invalid."));
        }
        let number =
            |value: u64| i64::try_from(value).map_err(|_| invalid("Record revision is too large."));
        let record_key = key(&row.kind, &row.id)?;
        let record = self
            .record_key("company_record", "record_key", &record_key)
            .await?;
        let data = StoredRecord {
            record_key,
            kind: row.kind.clone(),
            record_id: row.id.clone(),
            revision: number(row.revision)?,
            sort: row.sort.clone(),
            summary_json: row.summary_json.clone(),
            record_json: row.record_json.clone(),
        };
        self.query(
            "BEGIN TRANSACTION;
             LET $current = (SELECT VALUE revision FROM ONLY $record);
             IF ($expected = 0 AND $current != NONE) OR ($expected > 0 AND $current != $expected) { THROW 'This record changed. Reopen it before trying again.'; };
             UPSERT $record CONTENT $data;
             COMMIT TRANSACTION;",
            ("record", record, "expected", number(expected)?, "data", data),
        )
        .await?;
        Ok(())
    }
}
