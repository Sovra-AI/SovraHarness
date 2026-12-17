//! Stdio MCP tools over a new, Sovra-owned local database.

mod mysql;

use std::{
    path::{Path, PathBuf},
    time::Duration,
};

use rmcp::{
    ErrorData, RoleServer, ServerHandler,
    model::{
        CallToolRequestParams, CallToolResponse, CallToolResult, ContentBlock, Implementation,
        ListToolsResult, PaginatedRequestParams, ServerCapabilities, ServerConfig, Tool,
        ToolAnnotations,
    },
    service::RequestContext,
};
use serde_json::{Value, json};
use sovra_core::storage::local::LocalDatabase;

const PAGE_SIZE: i64 = 10;
const MAX_RECORD_BYTES: usize = 2048;
const DB_ERROR: &str = "Sovra couldn't use the local database. Check its connection and try again.";

enum Operation {
    Add {
        collection: String,
        record: String,
    },
    Update {
        collection: String,
        id: i64,
        record: String,
    },
    List {
        collection: String,
        after: i64,
        archived: bool,
    },
    Lists {
        after: String,
    },
    Archive {
        collection: String,
        id: i64,
    },
    Restore {
        collection: String,
        id: i64,
    },
}

impl Operation {
    fn parse(tool: &str, arguments: &Value) -> Result<Self, &'static str> {
        if tool == "list_collections" {
            let after = arguments
                .get("after_collection")
                .map_or_else(|| Ok(String::new()), |value| collection_name(value))?;
            return Ok(Self::Lists { after });
        }
        let collection = collection_name(&arguments["collection"])?;
        let id = || {
            arguments["id"]
                .as_i64()
                .filter(|id| *id > 0)
                .ok_or("Use the saved record number from the list.")
        };
        match tool {
            "add_record" => Ok(Self::Add {
                collection,
                record: record_text(arguments)?,
            }),
            "update_record" => Ok(Self::Update {
                collection,
                id: id()?,
                record: record_text(arguments)?,
            }),
            "list_records" => {
                let after = arguments.get("after_id").map_or(Ok(0), |after| {
                    after
                        .as_i64()
                        .filter(|id| *id >= 0)
                        .ok_or("Use the next record number from the previous result.")
                })?;
                let archived = arguments.get("archived").map_or(Ok(false), |archived| {
                    archived
                        .as_bool()
                        .ok_or("Choose whether to show archived records.")
                })?;
                Ok(Self::List {
                    collection,
                    after,
                    archived,
                })
            }
            "archive_record" => Ok(Self::Archive {
                collection,
                id: id()?,
            }),
            "restore_record" => Ok(Self::Restore {
                collection,
                id: id()?,
            }),
            _ => Err("This database doesn't have that tool."),
        }
    }
}

fn collection_name(value: &Value) -> Result<String, &'static str> {
    let name = value.as_str().unwrap_or_default().trim();
    if name.is_empty() || name.len() > 80 || name.chars().any(char::is_control) {
        return Err("Give the list a short name, such as Recipes.");
    }
    Ok(name.to_owned())
}

fn record_text(arguments: &Value) -> Result<String, &'static str> {
    let record = &arguments["record"];
    if !record.is_object() {
        return Err("Give the record as named fields, such as title and ingredients.");
    }
    let record = record.to_string();
    if record.len() > MAX_RECORD_BYTES {
        return Err("This record is too long. Keep it under 2 KB.");
    }
    Ok(record)
}

#[derive(Clone)]
enum Backend {
    Sqlite(PathBuf),
    MySql(mysql::Client),
}

#[derive(Clone)]
struct DatabaseServer {
    database: LocalDatabase,
    backend: Backend,
}

pub fn run_local_database_mcp_server(
    database: LocalDatabase,
    root: &Path,
) -> Result<(), crate::Error> {
    use crate::Error::{BuiltinMcp, Start};
    if !database.available() {
        return Err(BuiltinMcp(
            "This database is unavailable on this computer.".into(),
        ));
    }
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(Start)?;
    runtime.block_on(async {
        let dir = root.join(database.slug());
        prepare_directory(root, &dir).map_err(|_| {
            BuiltinMcp("Sovra couldn't create a private database folder. Check the disk and try again.".into())
        })?;
        match database {
            LocalDatabase::Sqlite => {
                let path = dir.join("records.sqlite3");
                initialize_sqlite(&path).map_err(|_| BuiltinMcp(DB_ERROR.into()))?;
                super::builtin::serve(DatabaseServer { database, backend: Backend::Sqlite(path) }).await
            }
            LocalDatabase::MySql => {
                let mut instance = mysql::start(&dir).await.map_err(BuiltinMcp)?;
                let server = DatabaseServer { database, backend: Backend::MySql(instance.client.clone()) };
                tokio::select! {
                    result = super::builtin::serve(server) => result,
                    _ = instance.process.wait() => Err(BuiltinMcp("MySQL stopped. Try connecting it again.".into())),
                }
            }
        }
    })
}

fn prepare_directory(root: &Path, database: &Path) -> std::io::Result<()> {
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::{DirBuilderExt as _, PermissionsExt as _};
        builder.mode(0o700);
        builder.create(root)?;
        std::fs::set_permissions(root, std::fs::Permissions::from_mode(0o700))?;
    }
    builder.create(database)
}

fn initialize_sqlite(path: &Path) -> rusqlite::Result<()> {
    open_sqlite(path)?.execute_batch(
        "CREATE TABLE IF NOT EXISTS records (
            id INTEGER PRIMARY KEY, collection TEXT NOT NULL, payload TEXT NOT NULL
        );
        CREATE INDEX IF NOT EXISTS records_collection ON records(collection, id);
        CREATE TABLE IF NOT EXISTS archived_records (id INTEGER PRIMARY KEY REFERENCES records(id));",
    )
}

fn open_sqlite(path: &Path) -> rusqlite::Result<rusqlite::Connection> {
    let db = rusqlite::Connection::open(path)?;
    db.set_db_config(
        rusqlite::config::DbConfig::SQLITE_DBCONFIG_TRUSTED_SCHEMA,
        false,
    )?;
    db.busy_timeout(Duration::from_secs(3))?;
    Ok(db)
}

fn sqlite_call(path: &Path, operation: Operation) -> Result<Value, &'static str> {
    let db = open_sqlite(path).map_err(|_| DB_ERROR)?;
    match operation {
        Operation::Add { collection, record } => {
            db.execute(
                "INSERT INTO records (collection, payload) VALUES (?1, ?2)",
                (collection, record),
            )
            .map_err(|_| DB_ERROR)?;
            Ok(json!({"saved_id": db.last_insert_rowid()}))
        }
        Operation::Update {
            collection,
            id,
            record,
        } => {
            let count = db.execute(
                "UPDATE records SET payload = ?1 WHERE collection = ?2 AND id = ?3 AND payload != ?1",
                (record, collection, id),
            ).map_err(|_| DB_ERROR)?;
            Ok(json!({"updated": count != 0}))
        }
        Operation::Lists { after } => {
            let mut statement = db.prepare(
                "SELECT DISTINCT collection FROM records WHERE collection > ?1 ORDER BY collection LIMIT ?2",
            ).map_err(|_| DB_ERROR)?;
            let names = statement
                .query_map((after, PAGE_SIZE + 1), |row| row.get(0))
                .map_err(|_| DB_ERROR)?
                .collect::<rusqlite::Result<Vec<_>>>()
                .map_err(|_| DB_ERROR)?;
            Ok(collection_page(names))
        }
        Operation::Archive { collection, id } => {
            let count = db.execute(
                "INSERT OR IGNORE INTO archived_records (id) SELECT id FROM records WHERE collection = ?1 AND id = ?2",
                (collection, id),
            ).map_err(|_| DB_ERROR)?;
            Ok(json!({"archived": count != 0}))
        }
        Operation::Restore { collection, id } => {
            let count = db.execute(
                "DELETE FROM archived_records WHERE id IN (SELECT id FROM records WHERE collection = ?1 AND id = ?2)",
                (collection, id),
            ).map_err(|_| DB_ERROR)?;
            Ok(json!({"restored": count != 0}))
        }
        Operation::List {
            collection,
            after,
            archived,
        } => {
            let mut statement = db.prepare(
                "SELECT records.id, payload FROM records LEFT JOIN archived_records USING (id)
                 WHERE collection = ?1 AND records.id > ?2 AND (archived_records.id IS NOT NULL) = ?3
                 ORDER BY records.id LIMIT ?4",

            ).map_err(|_| DB_ERROR)?;
            let records = statement
                .query_map((collection, after, archived, PAGE_SIZE + 1), |row| {
                    Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
                })
                .map_err(|_| DB_ERROR)?
                .collect::<rusqlite::Result<Vec<_>>>()
                .map_err(|_| DB_ERROR)?;
            page(records)
        }
    }
}

fn page(mut records: Vec<(i64, String)>) -> Result<Value, &'static str> {
    let next_after_id = if i64::try_from(records.len()).unwrap_or(i64::MAX) > PAGE_SIZE {
        records.pop();
        records.last().map(|(id, _)| *id)
    } else {
        None
    };
    let records = records
        .into_iter()
        .map(|(id, record)| {
            let value = serde_json::from_str::<Value>(&record).map_err(|_| DB_ERROR)?;
            Ok(json!({"id": id, "record": value}))
        })
        .collect::<Result<Vec<_>, &'static str>>()?;
    Ok(json!({"records": records, "next_after_id": next_after_id}))
}

fn collection_page(mut names: Vec<String>) -> Value {
    let next = if i64::try_from(names.len()).unwrap_or(i64::MAX) > PAGE_SIZE {
        names.pop();
        names.last().cloned()
    } else {
        None
    };
    json!({"collections": names, "next_after_collection": next})
}

fn tools(database: LocalDatabase) -> Vec<Tool> {
    let collection =
        json!({"type":"string","description":"Exact name of the list, for example Recipes"});
    let record =
        json!({"type":"object","description":"Named fields, for example title and ingredients"});
    let id = json!({"type":"integer","minimum":1,"description":"The saved record number from list_records"});
    [
        ("list_collections", "Find the named lists saved in this local database.",
            json!({"after_collection":{"type":"string","description":"Use next_after_collection to read another page"}}), vec![], true),
        ("list_records", "Read a page of saved records from one local list. Set archived to true to find records you can restore.",
            json!({"collection":collection, "after_id":{"type":"integer","minimum":0}, "archived":{"type":"boolean"}}),
            vec!["collection"], true),
        ("add_record", "Save a new record to a named list. Call only when the user asks to save information.",
            json!({"collection":collection, "record":record}), vec!["collection","record"], false),
        ("update_record", "Replace the fields of one saved record. Read it first and keep the fields the user did not ask to change.",
            json!({"collection":collection, "id":id, "record":record}), vec!["collection","id","record"], false),
        ("archive_record", "Hide one record from the normal list at the user's request. It can be restored later.",
            json!({"collection":collection, "id":id}), vec!["collection","id"], false),
        ("restore_record", "Move an archived record back into its list at the user's request.",
            json!({"collection":collection, "id":id}), vec!["collection","id"], false),
    ].into_iter().map(|(name, description, properties, required, read_only)| {
        let schema = json!({"type":"object", "properties":properties, "required":required});
        Tool::new(name, format!("{} on this computer. {description}", database.name()),
            schema.as_object().expect("schema literal is an object").clone())
            .with_annotations(ToolAnnotations::new().read_only(read_only).destructive(false).open_world(false))
    }).collect()
}

impl ServerHandler for DatabaseServer {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build()).with_server_info(
            Implementation::new(self.database.name(), env!("CARGO_PKG_VERSION")),
        )
    }

    fn list_tools(
        &self,
        _: Option<PaginatedRequestParams>,
        _: RequestContext<RoleServer>,
    ) -> impl Future<Output = Result<ListToolsResult, ErrorData>> {
        std::future::ready(Ok(ListToolsResult::with_all_items(tools(self.database))))
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        _: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        let arguments = request.arguments.map_or(Value::Null, Value::Object);
        let result = match Operation::parse(&request.name, &arguments) {
            Ok(operation) => match &self.backend {
                Backend::Sqlite(path) => {
                    let path = path.clone();
                    tokio::task::spawn_blocking(move || sqlite_call(&path, operation))
                        .await
                        .unwrap_or(Err(DB_ERROR))
                }
                Backend::MySql(client) => client.call(operation).await,
            },
            Err(problem) => Err(problem),
        };
        Ok(match result {
            Ok(answer) => CallToolResult::success(vec![ContentBlock::text(answer.to_string())]),
            Err(problem) => CallToolResult::error(vec![ContentBlock::text(problem)]),
        }
        .into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn archive_and_restore_keep_the_latest_record_in_its_original_list() {
        let temporary = tempfile::tempdir().unwrap();
        let path = temporary.path().join("records.sqlite3");
        initialize_sqlite(&path).unwrap();
        let run =
            |tool, args: Value| sqlite_call(&path, Operation::parse(tool, &args).unwrap()).unwrap();
        run(
            "add_record",
            json!({"collection":"Recipes", "record":{"title":"Tea"}}),
        );
        assert_eq!(
            run("list_collections", json!({}))["collections"],
            json!(["Recipes"])
        );
        assert_eq!(
            run(
                "update_record",
                json!({"collection":"Recipes", "id":1, "record":{"title":"Mint tea"}})
            )["updated"],
            true
        );
        assert_eq!(
            run("archive_record", json!({"collection":"Other", "id":1}))["archived"],
            false
        );
        assert_eq!(
            run("archive_record", json!({"collection":"Recipes", "id":1}))["archived"],
            true
        );
        assert_eq!(
            run("list_records", json!({"collection":"Recipes"}))["records"],
            json!([])
        );
        assert_eq!(
            run(
                "list_records",
                json!({"collection":"Recipes", "archived":true})
            )["records"][0]["record"]["title"],
            "Mint tea"
        );
        assert_eq!(
            run("restore_record", json!({"collection":"Recipes", "id":1}))["restored"],
            true
        );
        assert_eq!(
            run("list_records", json!({"collection":"Recipes"}))["records"][0]["record"]["title"],
            "Mint tea"
        );
    }

    #[test]
    fn sqlite_records_remain_after_reopen_and_are_scoped_to_the_list() {
        let temporary = tempfile::tempdir().unwrap();
        let path = temporary.path().join("records.sqlite3");
        initialize_sqlite(&path).unwrap();
        let record = json!({"title": "Dad's recipe"});
        let request = json!({"collection": "Recipes", "record": record});
        assert_eq!(
            sqlite_call(&path, Operation::parse("add_record", &request).unwrap()).unwrap(),
            json!({"saved_id":1})
        );
        let read = |collection| {
            sqlite_call(
                &path,
                Operation::parse("list_records", &json!({"collection":collection})).unwrap(),
            )
            .unwrap()
        };
        assert_eq!(read("Recipes")["records"][0]["record"], record);
        assert_eq!(read("Other")["records"], json!([]));
        assert!(
            Operation::parse(
                "add_record",
                &json!({"collection":"Recipes","record":"text"})
            )
            .is_err()
        );
        assert!(
            Operation::parse(
                "list_records",
                &json!({"collection":"Recipes","after_id":-1})
            )
            .is_err()
        );
    }
}
