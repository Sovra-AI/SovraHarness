//! How much an index grows for a folder, and what looking at it again costs.

use super::*;
use serde_json::json;
use sovra_core::LocalZone;
use sovra_core::file_index::automatic::AutomaticIndex as _;
use sovra_core::file_index::semantic::SemanticIndex as _;
use std::time::Instant;

/// Rows of the tables that grow with a folder's contents.
const COUNTED: &[&str] = &[
    "index_files",
    "index_versions",
    "index_observations",
    "index_chunks",
    "index_scan_notices",
    "index_auto_findings",
    "index_knowledge_proposals",
];

fn millis(started: Instant) -> u64 {
    u64::try_from(started.elapsed().as_millis()).unwrap()
}

/// Rows per table, bytes per table and its indexes, and the file as a whole.
fn stored(store: &LocalFileIndex) -> serde_json::Value {
    let db = store.connect().unwrap();
    let number = |sql: &str| -> i64 { db.query_row(sql, [], |row| row.get(0)).unwrap() };
    let rows: serde_json::Map<_, _> = COUNTED
        .iter()
        .map(|table| {
            let count = number(&format!("SELECT count(*) FROM {table}"));
            ((*table).to_owned(), json!(count))
        })
        .collect();
    let mut sizes = db
        .prepare(
            "SELECT m.tbl_name,sum(s.pgsize) n FROM dbstat s JOIN sqlite_master m ON m.name=s.name
             GROUP BY m.tbl_name ORDER BY n DESC LIMIT 14",
        )
        .unwrap();
    let bytes: serde_json::Map<_, _> = sizes
        .query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
        })
        .unwrap()
        .map(|row| row.map(|(name, n)| (name, json!(n))).unwrap())
        .collect();
    let used = number("SELECT page_count FROM pragma_page_count")
        - number("SELECT freelist_count FROM pragma_freelist_count");
    json!({"rows": rows, "table_bytes": bytes,
        "bytes": used * number("SELECT page_size FROM pragma_page_size")})
}

/// Set `SOVRA_GROWTH_DIR` to a folder of test data. Never point it at a person's
/// own folder: everything readable in it is copied into a temporary index.
#[test]
#[ignore = "measures the index of one folder named by SOVRA_GROWTH_DIR"]
fn index_growth_measurements() {
    let folder = std::env::var_os("SOVRA_GROWTH_DIR").expect("a folder of test data");
    let fixture = Fixture::new();
    let store = fixture.store();
    let root = store.add_root(Path::new(&folder)).unwrap();
    let started = Instant::now();
    let first = store.scan(&root.id, &Observer::default()).unwrap();
    let first_ms = millis(started);
    let started = Instant::now();
    while store.advance(&LocalZone::utc()).unwrap() {}
    let analysis_ms = millis(started);
    let after_first = stored(&store);

    // A held read keeps the write-ahead log from being reused, so its length is
    // everything the second look wrote.
    let wal = || {
        std::fs::metadata(store.directory.join("files.sqlite3-wal")).map_or(0, |meta| meta.len())
    };
    let held = store.connect().unwrap();
    held.execute_batch("PRAGMA wal_checkpoint(TRUNCATE); BEGIN;")
        .unwrap();
    let _: i64 = held
        .query_row("SELECT count(*) FROM index_roots", [], |row| row.get(0))
        .unwrap();
    let before = wal();
    let started = Instant::now();
    let second = store.scan(&root.id, &Observer::default()).unwrap();
    let second_ms = millis(started);
    let written = wal() - before;
    drop(held);

    store.initialize_built_in("local@1").unwrap();
    let setting = store.settings().unwrap().remove(0);
    let started = Instant::now();
    let status = store.status(&setting).unwrap();
    let status_us = u64::try_from(started.elapsed().as_micros()).unwrap();
    let started = Instant::now();
    store.remove(&root.id).unwrap();
    let remove_ms = millis(started);
    let started = Instant::now();
    while store.advance(&LocalZone::utc()).unwrap() {}
    let forget_ms = millis(started);
    println!(
        "GROWTH {}",
        json!({"first_ms": first_ms, "first": first.progress, "first_status": first.status,
            "analysis_ms": analysis_ms, "after_first": after_first,
            "second_ms": second_ms, "second": second.progress, "second_written": written,
            "status_us": status_us, "passages": status.total,
            "remove_ms": remove_ms, "forget_ms": forget_ms, "after_remove": stored(&store)})
    );
}

/// Deletes everything stored from `SOVRA_GROWTH_DIR` the way kernel files are deleted,
/// and shows how long the database is held at most.
#[test]
#[ignore = "measures deleting the files of one folder named by SOVRA_GROWTH_DIR"]
fn unwanted_deletion_measurements() {
    let folder = std::env::var_os("SOVRA_GROWTH_DIR").expect("a folder of test data");
    let fixture = Fixture::new();
    let store = fixture.store();
    let root = store.add_root(Path::new(&folder)).unwrap();
    store.scan(&root.id, &Observer::default()).unwrap();
    while store.advance(&LocalZone::utc()).unwrap() {}
    let before = stored(&store);
    super::super::unwanted::queue(&store.connect().unwrap(), &root.id, "").unwrap();
    let (mut steps, mut total, mut longest) = (0_u64, 0, 0);
    loop {
        let started = Instant::now();
        if !store.advance(&LocalZone::utc()).unwrap() {
            break;
        }
        let took = u64::try_from(started.elapsed().as_micros()).unwrap();
        steps += 1;
        total += took;
        longest = longest.max(took);
    }
    println!(
        "GROWTH {}",
        json!({"steps": steps, "total_us": total, "longest_us": longest,
            "before": before, "after": stored(&store)})
    );
}

/// One round of the background worker for search by meaning, without the model.
fn meaning_round(store: &LocalFileIndex) -> usize {
    use sovra_core::file_index::semantic::EmbeddingVector;
    store.initialize_built_in("local@1").unwrap();
    let setting = store.settings().unwrap().remove(0);
    store.status(&setting).unwrap();
    let mut place = None;
    let mut offered = 0;
    for _ in 0..32 {
        let (inputs, next) = store.pending_after(&setting, place.as_ref()).unwrap();
        if !inputs.is_empty() {
            let vectors = vec![EmbeddingVector::new(vec![1.; 8]).unwrap(); inputs.len()];
            store.commit(&setting, &inputs, &vectors).unwrap();
            offered += inputs.len();
        }
        place = next;
        if place.is_none() {
            break;
        }
    }
    store.status(&setting).unwrap();
    offered
}

/// What an idle round costs in a folder where every passage has its vector.
#[test]
#[ignore = "fills an index with SOVRA_MEANING_FILES made-up files of four passages"]
fn meaning_measurements() {
    let files: i64 = std::env::var_os("SOVRA_MEANING_FILES")
        .and_then(|n| n.to_str()?.parse().ok())
        .unwrap_or(60_000);
    let fixture = Fixture::new();
    fixture.write("real.txt", "The only real file.");
    let store = fixture.store();
    let root = store.add_root(&fixture.source()).unwrap();
    store.scan(&root.id, &Observer::default()).unwrap();
    store.initialize_built_in("local@1").unwrap();
    let db = store.connect().unwrap();
    db.execute_batch(&format!(
        "BEGIN;
         CREATE TEMP TABLE n AS WITH RECURSIVE c(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM c WHERE i<{files}) SELECT i FROM c;
         INSERT INTO index_files(id,root_id,path,identity,generation,available,extraction)
            SELECT 'file'||i,'{root}',printf('made/%08d.txt',i),'x'||i,1,1,'text' FROM n;
         INSERT INTO index_versions(id,file_id,digest,mime,observed,modified,extractor_revision)
            SELECT 'version'||i,'file'||i,'d'||i,'text/plain',1,1,'extract-v10' FROM n;
         INSERT INTO index_chunks(id,body) SELECT printf('%064d',i*4+p),'made up passage '||i||' '||p
            FROM n,(SELECT 0 AS p UNION SELECT 1 UNION SELECT 2 UNION SELECT 3);
         INSERT INTO index_version_chunks SELECT 'version'||i,p,printf('%064d',i*4+p),1,1
            FROM n,(SELECT 0 AS p UNION SELECT 1 UNION SELECT 2 UNION SELECT 3);
         UPDATE index_files SET current_version='version'||substr(id,5) WHERE id LIKE 'file%';
         INSERT OR IGNORE INTO index_embeddings SELECT s.id,vc.chunk_id,zeroblob(32)
            FROM index_semantic_settings s,index_version_chunks vc WHERE vc.version_id LIKE 'version%';
         COMMIT;",
        root = root.id
    ))
    .unwrap();
    drop(db);
    let mut rounds = Vec::new();
    for round in 0..12 {
        if round == 8 {
            // One changed file, among all the others.
            fixture.write("real.txt", "The only real file, rewritten.");
            let db = store.connect().unwrap();
            let version: String = db
                .query_row(
                    "SELECT current_version FROM index_files WHERE path='real.txt'",
                    [],
                    |row| row.get(0),
                )
                .unwrap();
            db.execute("DELETE FROM index_embeddings WHERE chunk_id IN (SELECT chunk_id FROM index_version_chunks WHERE version_id=?1)", [&version]).unwrap();
            db.execute_batch("UPDATE index_files SET available=0 WHERE path='real.txt'; UPDATE index_files SET available=1 WHERE path='real.txt';").unwrap();
        }
        let started = Instant::now();
        let offered = meaning_round(&store);
        rounds.push(json!({"ms": millis(started), "offered": offered}));
    }
    println!(
        "GROWTH {}",
        json!({"passages": files * 4 + 1, "rounds": rounds})
    );
}
