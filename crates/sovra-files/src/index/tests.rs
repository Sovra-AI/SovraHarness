use super::*;
mod automatic;
mod catalogue;
mod claims;
mod documents;
mod graph;
mod growth;
mod history;
mod legacy_text;
mod live;
mod notes;
mod performance;
#[cfg(unix)]
mod recovery;
mod report;
mod retrieval;
mod semantic;
mod structured;
mod summary;
mod training;
mod unchanged;
mod unwanted;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

static SEQUENCE: AtomicU64 = AtomicU64::new(0);

struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!(
            "sovra-index-{}-{}-{}",
            std::process::id(),
            now(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(root.join("source")).unwrap();
        Self(root)
    }
    fn store(&self) -> LocalFileIndex {
        LocalFileIndex::new(self.0.join("index"))
    }
    fn source(&self) -> PathBuf {
        self.0.join("source")
    }
    fn write(&self, path: &str, text: &str) {
        let path = self.source().join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The database exactly as an older version made it, to be filled with plain SQL.
fn older(fixture: &Fixture, version: i64) -> Connection {
    let store = fixture.store();
    crate::private_directory(&store.directory).unwrap();
    let db = Connection::open(store.directory.join("files.sqlite3")).unwrap();
    matching::register(&db).unwrap();
    db.execute_batch("PRAGMA journal_mode=WAL; PRAGMA foreign_keys=ON;")
        .unwrap();
    migrate(&db, 0, version).unwrap();
    db
}

pub(super) fn plain_root(id: &str, path: &str) -> IndexedRoot {
    IndexedRoot {
        id: id.into(),
        path: path.into(),
        status: IndexStatus::Ready,
        progress: IndexProgress::default(),
        issues: vec![],
        completed_at: Some(1),
        auto_refresh: true,
        scan_options: sovra_core::file_index::ScanOptions::default(),
        train_ok: false,
    }
}

/// A listed folder as version 17 saved it. Nothing is read from the path.
fn older_root(db: &Connection, id: &str, path: &str) {
    db.execute(
        "INSERT INTO index_roots(id,path,identity,generation,details) VALUES(?1,?2,'1:2:None',3,?3)",
        params![id, path, encode(&plain_root(id, path)).unwrap()],
    )
    .unwrap();
}

/// One read file as version 17 saved it.
fn older_file(db: &Connection, root: &str, path: &str, text: &str, note: Option<&str>) -> String {
    let id = format!("file:{root}:{path}");
    let version = format!("version:{root}:{path}");
    let chunk = digest(text.as_bytes());
    let (name, directory, extension) = super::catalogue::path_parts(path);
    db.execute("INSERT INTO index_files(id,root_id,path,identity,current_version,generation,available,filename,directory,extension,byte_size,observed,modified,extraction,detail)
        VALUES(?1,?2,?3,'1:9:None',?4,3,1,?5,?6,?7,?8,100,50,'text',?9)",
        params![id, root, path, version, name, directory, extension, i64::try_from(text.len()).unwrap(), note]).unwrap();
    db.execute("INSERT INTO index_versions(id,file_id,digest,mime,note,observed,modified,extractor_revision) VALUES(?1,?2,?3,'text/plain',?4,100,50,'extract-v10')",
        params![version, id, chunk, note]).unwrap();
    db.execute(
        "INSERT INTO index_chunks(id,body) VALUES(?1,?2) ON CONFLICT DO NOTHING",
        params![chunk, text],
    )
    .unwrap();
    db.execute(
        "INSERT INTO index_version_chunks VALUES(?1,0,?2,1,1)",
        params![version, chunk],
    )
    .unwrap();
    db.execute("INSERT INTO index_observations(file_id,version_id,path,identity,present,byte_size,modified,extraction,note,recorded,observed,origin)
        VALUES(?1,?2,?3,'1:9:None',1,?4,50,'text',?5,100,100,'scan')",
        params![id, version, path, i64::try_from(text.len()).unwrap(), note]).unwrap();
    id
}

fn count(db: &Connection, sql: &str) -> i64 {
    db.query_row(sql, [], |row| row.get(0)).unwrap()
}

#[derive(Default)]
struct Observer {
    cancel: AtomicBool,
    cancel_at: Option<u64>,
    interrupted: bool,
}
impl ScanObserver for Observer {
    fn cancellation(&self) -> Option<ScanCancellation> {
        if self.interrupted {
            Some(ScanCancellation::Interrupted)
        } else {
            self.cancel
                .load(Ordering::Relaxed)
                .then_some(ScanCancellation::Requested)
        }
    }
    fn progress(&self, root: &IndexedRoot) {
        if self.cancel_at.is_some_and(|n| root.progress.visited >= n) {
            self.cancel.store(true, Ordering::Relaxed);
        }
    }
}

#[test]
fn presentations_over_one_hundred_parts_are_searchable_through_the_last_slide() {
    let fixture = Fixture::new();
    std::fs::write(
        fixture.source().join("slides.pptx"),
        crate::format_tests::packages::presentation(),
    )
    .unwrap();
    let store = fixture.store();
    let root = store.add_root(&fixture.source()).unwrap();
    let scanned = store.scan(&root.id, &Observer::default()).unwrap();
    assert_eq!(scanned.progress.failed, 0);
    assert_eq!(scanned.progress.indexed, 1);
    let last = search(&store, "marker120needle");
    assert_eq!(last.len(), 1);
    assert!(last[0].text.contains("marker120needle"));
    let reopened = fixture.store();
    assert_eq!(search(&reopened, "marker120needle").len(), 1);
    let refreshed = reopened.scan(&root.id, &Observer::default()).unwrap();
    assert_eq!(refreshed.progress.reused, 1);
}

#[test]
fn index_storage_does_not_reinstate_the_former_one_gib_page_cap() {
    let fixture = Fixture::new();
    let store = fixture.store();
    for _ in 0..2 {
        let db = store.connect().unwrap();
        let max_pages: i64 = db
            .query_row("PRAGMA max_page_count", [], |row| row.get(0))
            .unwrap();
        assert!(max_pages > 262_144);
    }
}

#[test]
fn former_scan_budget_thresholds_do_not_prevent_the_next_file() {
    let fixture = Fixture::new();
    fixture.write("next.txt", "Nextneedle is included.");
    let store = fixture.store();
    let mut root = store.add_root(&fixture.source()).unwrap();
    root.progress.visited = 100_000;
    root.progress.bytes_read = 1024 * 1024 * 1024;
    let mut db = store.connect().unwrap();
    let activity = super::history::begin(&db, &root.id).unwrap();
    let mut report = super::report::Report::begin(&db, &root.id, activity).unwrap();
    scan::run(
        &mut db,
        &mut root,
        &store.directory,
        &Observer::default(),
        scan::Start {
            activity,
            report: &mut report,
            expected: None,
            readings: &readings::Readings::default(),
        },
    )
    .unwrap();
    assert_eq!(root.progress.indexed, 1);
    assert!(root.progress.bytes_read > 1024 * 1024 * 1024);
}

#[test]
fn cancelling_a_large_source_transaction_preserves_its_previous_snapshot() {
    struct DuringWrite(AtomicBool, u64);
    impl ScanObserver for DuringWrite {
        fn cancellation(&self) -> Option<ScanCancellation> {
            self.0
                .load(Ordering::Relaxed)
                .then_some(ScanCancellation::Requested)
        }
        fn progress(&self, root: &IndexedRoot) {
            if root.progress.bytes_read > self.1 {
                self.0.store(true, Ordering::Relaxed);
            }
        }
    }
    for wide in [false, true] {
        let fixture = Fixture::new();
        fixture.write(
            "notes.txt",
            "Originalneedle stays available until a complete replacement.",
        );
        let store = fixture.store();
        let root = store.add_root(&fixture.source()).unwrap();
        store.scan(&root.id, &Observer::default()).unwrap();
        let text = format!(
            "{}\nReplacementneedle is new.",
            "Large source 京都.\n".repeat(400_000)
        );
        let bytes = if wide {
            format!("\u{feff}{text}")
                .encode_utf16()
                .flat_map(u16::to_le_bytes)
                .collect::<Vec<_>>()
        } else {
            text.into_bytes()
        };
        std::fs::write(fixture.source().join("notes.txt"), &bytes).unwrap();
        let cancelled = store
            .scan(
                &root.id,
                &DuringWrite(AtomicBool::new(false), bytes.len() as u64),
            )
            .unwrap();
        assert_eq!(cancelled.status, IndexStatus::Cancelled);
        assert_eq!(search(&store, "Originalneedle").len(), 1);
        assert_eq!(search(&store, "Replacementneedle"), [] as [IndexPassage; 0]);
        let db = store.connect().unwrap();
        let versions: i64 = db
            .query_row("SELECT count(*) FROM index_versions", [], |row| row.get(0))
            .unwrap();
        assert_eq!(versions, 1, "cancelled chunks and versions must roll back");
        drop(db);
        store.scan(&root.id, &Observer::default()).unwrap();
        assert_eq!(search(&store, "Replacementneedle").len(), 1);
        assert_eq!(search(&store, "Originalneedle"), [] as [IndexPassage; 0]);
    }
}

#[test]
fn deep_folder_sources_do_not_require_manual_subfolder_grants() {
    let fixture = Fixture::new();
    let path = format!("{}deep.txt", "folder/".repeat(70));
    fixture.write(&path, "Deepneedle stays searchable.");
    let store = fixture.store();
    let root = store.add_root(&fixture.source()).unwrap();
    let scanned = store.scan(&root.id, &Observer::default()).unwrap();
    assert_eq!(scanned.status, IndexStatus::Ready);
    assert_eq!(scanned.progress.indexed, 1);
}

#[test]
fn large_unicode_sources_keep_the_last_passage_and_reuse_saved_versions() {
    use std::io::Write as _;
    for (width, little, bom) in [
        (2, true, true),
        (2, false, true),
        (4, true, true),
        (4, false, true),
        (2, true, false),
        (2, false, false),
    ] {
        let fixture = Fixture::new();
        let encode = |text: &str| -> Vec<u8> {
            if width == 2 {
                text.encode_utf16()
                    .flat_map(|unit| {
                        if little {
                            unit.to_le_bytes()
                        } else {
                            unit.to_be_bytes()
                        }
                    })
                    .collect()
            } else {
                text.chars()
                    .flat_map(|ch| {
                        if little {
                            u32::from(ch).to_le_bytes()
                        } else {
                            u32::from(ch).to_be_bytes()
                        }
                    })
                    .collect()
            }
        };
        let path = fixture.source().join("wide-source.unknown");
        let mut file = std::fs::File::create(path).unwrap();
        if bom {
            file.write_all(&encode("\u{feff}")).unwrap();
        }
        let block = encode(&"ordinary source line 京都 🌍\n".repeat(1024));
        let mut written = 0_u64;
        while written <= sovra_core::files::MAX_FILE_BYTES {
            file.write_all(&block).unwrap();
            written += block.len() as u64;
        }
        file.write_all(&encode("\nwideendingmarker café 🦀\n"))
            .unwrap();
        drop(file);
        let store = fixture.store();
        let root = store.add_root(&fixture.source()).unwrap();
        let scanned = store.scan(&root.id, &Observer::default()).unwrap();
        assert_eq!(
            scanned.progress.indexed, 1,
            "width={width}, little={little}, bom={bom}: {:?}",
            scanned.issues
        );
        let hits = search(&store, "wideendingmarker");
        assert_eq!(hits.len(), 1);
        assert!(hits[0].text.contains("café 🦀"));
        assert!(hits[0].note.as_deref().unwrap().contains(if width == 2 {
            "UTF-16"
        } else {
            "UTF-32"
        }));
        let reference = hits[0].reference.clone();
        drop(store);
        let reopened = fixture.store();
        assert!(
            reopened
                .read(&reference)
                .unwrap()
                .text
                .contains("wideendingmarker")
        );
        assert_eq!(
            reopened
                .scan(&root.id, &Observer::default())
                .unwrap()
                .progress
                .reused,
            1
        );
    }
}

#[test]
fn unicode_expansion_streams_before_reaching_the_attachment_output_budget() {
    let fixture = Fixture::new();
    let text = format!(
        "\u{feff}{}\nexpansionendingmarker",
        "京".repeat(sovra_core::files::MAX_DOCUMENT_BYTES * 3 / 8)
    );
    let bytes: Vec<u8> = text.encode_utf16().flat_map(u16::to_be_bytes).collect();
    assert!(bytes.len() < sovra_core::files::MAX_DOCUMENT_BYTES);
    assert!(text.len() > sovra_core::files::MAX_DOCUMENT_BYTES);
    std::fs::write(fixture.source().join("expanded.txt"), bytes).unwrap();
    let store = fixture.store();
    let root = store.add_root(&fixture.source()).unwrap();
    let scanned = store.scan(&root.id, &Observer::default()).unwrap();
    assert_eq!(scanned.progress.indexed, 1, "{:?}", scanned.issues);
    assert_eq!(search(&store, "expansionendingmarker").len(), 1);
}

#[test]
fn large_utf8_files_keep_searchable_content_beyond_attachment_limits() {
    use std::io::Write as _;
    let fixture = Fixture::new();
    let path = fixture.source().join("large.unfamiliar");
    let mut file = std::fs::File::create(&path).unwrap();
    let block = "A plain source line with Unicode 京都.\n".repeat(2048);
    while file.metadata().unwrap().len() <= sovra_core::files::MAX_FILE_BYTES {
        file.write_all(block.as_bytes()).unwrap();
    }
    file.write_all("Laterneedle: the complete source remains searchable.\n".as_bytes())
        .unwrap();
    drop(file);
    let store = fixture.store();
    let root = store.add_root(&fixture.source()).unwrap();
    let scan = store.scan(&root.id, &Observer::default()).unwrap();
    assert_eq!(scan.status, IndexStatus::Ready);
    assert_eq!(scan.progress.indexed, 1);
    let hits = store
        .search(&IndexQuery {
            text: "Laterneedle".into(),
            roots: vec![root.id.clone()],
            path_prefix: None,
            limit: 10,
        })
        .unwrap();
    assert_eq!(hits.len(), 1);
    assert!(
        store
            .read(&hits[0].reference)
            .unwrap()
            .text
            .contains("Laterneedle")
    );
    let refreshed = store.scan(&root.id, &Observer::default()).unwrap();
    assert_eq!(refreshed.progress.reused, 1);
    drop(store);
    assert_eq!(
        fixture
            .store()
            .search(&IndexQuery {
                text: "Laterneedle".into(),
                roots: vec![],
                path_prefix: None,
                limit: 10
            })
            .unwrap()
            .len(),
        1
    );
}

#[test]
fn adding_folders_does_not_require_removing_an_existing_grant_at_sixteen() {
    let fixture = Fixture::new();
    let store = fixture.store();
    for n in 0..18 {
        let path = fixture.source().join(format!("folder-{n}"));
        std::fs::create_dir(&path).unwrap();
        store.add_root(&path).unwrap();
    }
    assert_eq!(store.list().unwrap().len(), 18);
}

#[test]
fn shutting_down_during_a_scan_preserves_automatic_updates_for_reopening() {
    let fixture = Fixture::new();
    fixture.write("notes.txt", "source retained across restarts");
    let store = fixture.store();
    let root = store.add_root(&fixture.source()).unwrap();
    store.scan(&root.id, &Observer::default()).unwrap();
    let interrupted = store
        .scan(
            &root.id,
            &Observer {
                interrupted: true,
                ..Observer::default()
            },
        )
        .unwrap();
    assert_eq!(interrupted.status, IndexStatus::Interrupted);
    assert!(fixture.store().list().unwrap()[0].auto_refresh);
    assert_eq!(search(&store, "retained").len(), 1);
}

#[test]
fn removing_one_folder_keeps_the_other_and_bumps_the_catalogue_once() {
    let fixture = Fixture::new();
    let drop_dir = fixture.0.join("drop");
    let keep_dir = fixture.0.join("keep");
    std::fs::create_dir_all(&drop_dir).unwrap();
    std::fs::create_dir_all(&keep_dir).unwrap();
    std::fs::write(drop_dir.join("gone.txt"), "sunflower must leave\n").unwrap();
    std::fs::write(drop_dir.join("also.txt"), "tulip must leave\n").unwrap();
    std::fs::write(drop_dir.join("third.txt"), "daisy must leave\n").unwrap();
    std::fs::write(keep_dir.join("stay.txt"), "marigold stays searchable\n").unwrap();
    let store = fixture.store();
    let drop_root = store.add_root(&drop_dir).unwrap();
    let keep_root = store.add_root(&keep_dir).unwrap();
    store.scan(&drop_root.id, &Observer::default()).unwrap();
    store.scan(&keep_root.id, &Observer::default()).unwrap();
    let db = store.connect().unwrap();
    db.execute(
        "INSERT INTO index_saved_answers(root_id,file_id,version_id,ordinal,snapshot) VALUES(?1,'file','version',0,'kept quotation')",
        [&drop_root.id],
    )
    .unwrap();
    db.execute(
        "INSERT INTO index_knowledge_proposals(fingerprint,state,created,details) VALUES('fp','\"pending\"',1,?1)",
        [format!(r#"{{"required_roots":["{}"]}}"#, drop_root.id)],
    )
    .unwrap();
    drop(db);
    let revision = catalogue_revision(&store);
    store.remove(&drop_root.id).unwrap();
    assert_eq!(
        catalogue_revision(&store),
        revision + 1,
        "removal bumps the catalogue once, not once per file"
    );
    assert_eq!(store.list().unwrap().len(), 1);
    assert_eq!(store.list().unwrap()[0].id, keep_root.id);
    assert_eq!(search(&store, "sunflower"), [] as [IndexPassage; 0]);
    assert_eq!(search(&store, "marigold").len(), 1);
    assert!(drop_dir.join("gone.txt").exists());
    let db = store.connect().unwrap();
    let answers: i64 = db
        .query_row(
            "SELECT COUNT(*) FROM index_saved_answers WHERE root_id=?1",
            [&drop_root.id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(answers, 0, "saved quotations leave with the folder");
    let state: String = db
        .query_row(
            "SELECT state FROM index_knowledge_proposals WHERE fingerprint='fp'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(state, "\"rejected\"");
    for name in [
        "catalogue_delete",
        "summary_deleted_source",
        "index_chunks_delete",
        "word_forms_delete",
        "catalogue_root_delete",
        "knowledge_revoke_pending",
    ] {
        let present: i64 = db
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type='trigger' AND name=?1",
                [name],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(present, 1, "{name} must still exist after removal");
    }
}

fn catalogue_revision(store: &LocalFileIndex) -> i64 {
    store
        .connect()
        .unwrap()
        .query_row(
            "SELECT revision FROM index_state WHERE singleton=1",
            [],
            |row| row.get(0),
        )
        .unwrap()
}

fn search(store: &LocalFileIndex, text: &str) -> Vec<IndexPassage> {
    store
        .search(&IndexQuery {
            text: text.into(),
            roots: vec![],
            path_prefix: None,
            limit: 40,
        })
        .unwrap()
}

#[test]
fn index_survives_reopen_reuses_versions_and_retires_changed_or_removed_passages() {
    let fixture = Fixture::new();
    fixture.write(
        "notes/report.txt",
        "The orchid budget is 420 dollars.\nThe delivery is Monday.\n",
    );
    fixture.write("target/generated.txt", "generated orchid secret");
    fixture.write(".env", "orchid private token");
    let store = fixture.store();
    let root = store.add_root(&fixture.source()).unwrap();
    assert_eq!(store.add_root(&fixture.source()).unwrap().id, root.id);
    let first = store.scan(&root.id, &Observer::default()).unwrap();
    assert!(first.auto_refresh);
    assert_eq!(first.status, IndexStatus::Ready, "{:?}", first.issues);
    assert_eq!(first.progress.indexed, 1, "{:?}", first.issues);
    let found = search(&store, "orchid");
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].path, "notes/report.txt");
    assert_eq!((found[0].start_line, found[0].end_line), (1, 2));
    assert_eq!(store.read(&found[0].reference).unwrap(), found[0]);
    let reopened = fixture.store();
    reopened.set_auto_refresh(&root.id, false).unwrap();
    assert!(!fixture.store().list().unwrap()[0].auto_refresh);
    assert_eq!(reopened.list().unwrap()[0].status, IndexStatus::Ready);
    let again = reopened.scan(&root.id, &Observer::default()).unwrap();
    assert_eq!((again.progress.indexed, again.progress.reused), (0, 1));
    fixture.write("notes/report.txt", "The tulip budget is 800 dollars.\n");
    reopened.scan(&root.id, &Observer::default()).unwrap();
    assert_eq!(search(&reopened, "orchid"), [] as [IndexPassage; 0]);
    assert_eq!(search(&reopened, "tulip").len(), 1);
    assert!(reopened.read(&found[0].reference).is_err());
    std::fs::remove_file(fixture.source().join("notes/report.txt")).unwrap();
    assert_eq!(
        reopened
            .scan(&root.id, &Observer::default())
            .unwrap()
            .progress
            .removed,
        1
    );
    assert_eq!(search(&reopened, "tulip"), [] as [IndexPassage; 0]);
}

#[test]
fn native_watch_reports_nested_changes_and_releases_its_guard() {
    use sovra_core::file_index::IndexChanges;
    use std::sync::{Arc, mpsc};
    struct Changes(mpsc::SyncSender<Result<(), String>>);
    impl IndexChanges for Changes {
        fn changed(&self) {
            let _ = self.0.try_send(Ok(()));
        }
        fn failed(&self, message: String) {
            let _ = self.0.try_send(Err(message));
        }
    }
    let fixture = Fixture::new();
    fixture.write("notes/deep/report.txt", "old source");
    let store = fixture.store();
    let root = store.add_root(&fixture.source()).unwrap();
    store.scan(&root.id, &Observer::default()).unwrap();
    let (sender, receiver) = mpsc::sync_channel(1);
    let watch = store.watch(&root, Arc::new(Changes(sender))).unwrap();
    fixture.write("notes/deep/report.txt", "new orchid source");
    receiver
        .recv_timeout(Duration::from_secs(10))
        .unwrap()
        .unwrap();
    store.scan(&root.id, &Observer::default()).unwrap();
    assert_eq!(search(&store, "orchid").len(), 1);
    drop(watch);
}

#[test]
fn cancelled_and_interrupted_scans_never_delete_unvisited_records() {
    let fixture = Fixture::new();
    for n in 0..40 {
        fixture.write(&format!("{n}.txt"), &format!("sharedneedle document {n}"));
    }
    let store = fixture.store();
    let root = store.add_root(&fixture.source()).unwrap();
    store.scan(&root.id, &Observer::default()).unwrap();
    assert_eq!(search(&store, "sharedneedle").len(), 40);
    std::fs::remove_file(fixture.source().join("39.txt")).unwrap();
    let cancelled = store
        .scan(
            &root.id,
            &Observer {
                cancel_at: Some(32),
                ..Observer::default()
            },
        )
        .unwrap();
    assert_eq!(cancelled.status, IndexStatus::Cancelled);
    assert!(!fixture.store().list().unwrap()[0].auto_refresh);
    assert_eq!(search(&store, "sharedneedle").len(), 40);
    let mut interrupted = cancelled;
    interrupted.status = IndexStatus::Scanning;
    save_root(&store.connect().unwrap(), &interrupted).unwrap();
    fixture.store().recover().unwrap();
    assert_eq!(store.list().unwrap()[0].status, IndexStatus::Interrupted);
    let completed = store.scan(&root.id, &Observer::default()).unwrap();
    assert_eq!(completed.progress.removed, 1);
    assert_eq!(search(&store, "sharedneedle").len(), 39);
}

#[test]
fn searches_bind_literal_text_and_scope_filters_and_removal_preserves_sources() {
    let fixture = Fixture::new();
    fixture.write("100%/notes.txt", "sunflower budget information");
    fixture.write("100x/notes.txt", "sunflower budget information");
    let store = fixture.store();
    let root = store.add_root(&fixture.source()).unwrap();
    store.scan(&root.id, &Observer::default()).unwrap();
    let query = IndexQuery {
        text: "sunflower".into(),
        roots: vec![root.id.clone()],
        path_prefix: Some("100%".into()),
        limit: 10,
    };
    let found = store.search(&query).unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].path, "100%/notes.txt");
    assert_eq!(
        search(&store, "sunflower OR absent"),
        [] as [IndexPassage; 0]
    );
    assert_eq!(
        search(&store, "\"; DROP TABLE index_roots;--"),
        [] as [IndexPassage; 0]
    );
    store.remove(&root.id).unwrap();
    assert_eq!(store.list().unwrap(), [] as [IndexedRoot; 0]);
    assert!(store.read(&found[0].reference).is_err());
    assert!(fixture.source().join("100%/notes.txt").exists());
}

#[cfg(unix)]
#[test]
fn symlinks_cannot_expand_scope_and_renames_keep_the_file_identity() {
    use std::os::unix::fs::{PermissionsExt as _, symlink};
    let fixture = Fixture::new();
    fixture.write("original.txt", "zinnia identity remains");
    std::fs::write(fixture.0.join("outside.txt"), "forbiddenneedle").unwrap();
    symlink(
        fixture.0.join("outside.txt"),
        fixture.source().join("linked.txt"),
    )
    .unwrap();
    symlink(&fixture.0, fixture.source().join("escape")).unwrap();
    let store = fixture.store();
    let root = store.add_root(&fixture.source()).unwrap();
    let result = store.scan(&root.id, &Observer::default()).unwrap();
    assert_eq!(result.progress.skipped, 2);
    assert_eq!(search(&store, "forbiddenneedle"), [] as [IndexPassage; 0]);
    let before = search(&store, "zinnia").remove(0);
    std::fs::rename(
        fixture.source().join("original.txt"),
        fixture.source().join("renamed.txt"),
    )
    .unwrap();
    let next = store.scan(&root.id, &Observer::default()).unwrap();
    assert_eq!(next.progress.reused, 1);
    let after = search(&store, "zinnia").remove(0);
    assert_eq!(before.reference, after.reference);
    assert_eq!(after.path, "renamed.txt");
    assert_eq!(
        std::fs::metadata(&store.directory)
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o700
    );
    assert_eq!(
        std::fs::metadata(store.directory.join("files.sqlite3"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o600
    );
}

#[test]
fn inclusion_options_persist_and_excluded_files_leave_current_search_before_rescan() {
    use sovra_core::file_index::ScanOptions;
    let fixture = Fixture::new();
    fixture.write(".notes/hidden.txt", "Hiddenneedle is explicitly included.");
    fixture.write("target/generated.txt", "Generatedneedle can be useful too.");
    fixture.write("normal.txt", "Normalneedle is always included.");
    fixture.write(
        "dev-credentials/key",
        "Protectedneedle must not be collected.",
    );
    let store = fixture.store();
    let root = store.add_root(&fixture.source()).unwrap();
    store.scan(&root.id, &Observer::default()).unwrap();
    assert_eq!(search(&store, "Hiddenneedle"), [] as [IndexPassage; 0]);
    let all = ScanOptions {
        include_hidden: true,
        include_generated: true,
        ..ScanOptions::default()
    };
    store.set_scan_options(&root.id, all).unwrap();
    store.scan(&root.id, &Observer::default()).unwrap();
    let old = search(&store, "Hiddenneedle").remove(0);
    assert_eq!(search(&store, "Generatedneedle").len(), 1);
    assert_eq!(search(&store, "Protectedneedle"), [] as [IndexPassage; 0]);
    drop(store);
    let store = fixture.store();
    assert_eq!(store.list().unwrap()[0].scan_options, all);
    store
        .set_scan_options(&root.id, ScanOptions::default())
        .unwrap();
    assert_eq!(search(&store, "Hiddenneedle"), [] as [IndexPassage; 0]);
    assert_eq!(search(&store, "Generatedneedle"), [] as [IndexPassage; 0]);
    assert!(store.read(&old.reference).is_err());
    assert_eq!(search(&store, "Normalneedle").len(), 1);
    store.scan(&root.id, &Observer::default()).unwrap();
    assert_eq!(search(&store, "Hiddenneedle"), [] as [IndexPassage; 0]);
}

/// Regression: one removed note made its project say that some files could not be read.
#[test]
fn what_was_removed_from_a_project_is_no_gap_in_what_was_read() {
    let fixture = Fixture::new();
    fixture.write("kept.md", "Keptneedle is still in the project.");
    fixture.write(".removed/old.md", "Goneneedle was taken out.");
    let store = fixture.store();
    let root = store.add_root(&fixture.source()).unwrap();
    let scanned = store.scan(&root.id, &Observer::default()).unwrap();
    assert_eq!(
        (scanned.progress.skipped, scanned.progress.failed),
        (0, 0),
        "{:?}",
        scanned.issues
    );
    assert_eq!(scanned.issues, Vec::<String>::new());
    assert_eq!(search(&store, "Keptneedle").len(), 1);
    assert_eq!(search(&store, "Goneneedle"), [] as [IndexPassage; 0]);

    // Any other hidden folder is named, also one of this name further down.
    fixture.write(".notes/a.md", "Hidden.");
    fixture.write("deeper/.removed/b.md", "Hidden.");
    let scanned = store.scan(&root.id, &Observer::default()).unwrap();
    assert_eq!(scanned.progress.skipped, 2, "{:?}", scanned.issues);
}

/// Saving a scan's rows starts with a read. A folder added while another was
/// being saved failed with "database is locked" instead of waiting.
#[test]
fn a_save_that_reads_first_waits_for_another_writer() {
    let path = std::env::temp_dir().join(format!(
        "sovra-turns-{}-{}.db",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    ));
    let open = || {
        let db = Connection::open(&path).unwrap();
        db.busy_timeout(Duration::from_secs(5)).unwrap();
        db
    };
    let mut first = open();
    first
        .execute_batch("PRAGMA journal_mode=WAL; CREATE TABLE t(n INTEGER);")
        .unwrap();
    let mut second = open();
    let busy = writing(&mut first).unwrap();
    busy.execute("INSERT INTO t VALUES(1)", []).unwrap();
    let (started, waiting) = std::sync::mpsc::channel();
    let other = std::thread::spawn(move || {
        started.send(()).unwrap();
        let tx = writing(&mut second).unwrap();
        let seen: i64 = tx
            .query_row("SELECT COUNT(*) FROM t", [], |row| row.get(0))
            .unwrap();
        tx.execute("INSERT INTO t VALUES(2)", []).unwrap();
        tx.commit().unwrap();
        seen
    });
    waiting.recv().unwrap();
    busy.commit().unwrap();
    assert_eq!(other.join().unwrap(), 1);
    let _ = std::fs::remove_file(path);
}

#[test]
fn corrupt_database_is_quarantined_and_recreated_cleanly() {
    let fixture = Fixture::new();
    let index_dir = fixture.0.join("index");
    std::fs::create_dir_all(&index_dir).unwrap();
    let db_path = index_dir.join("files.sqlite3");
    std::fs::write(&db_path, b"not a valid sqlite database file at all!").unwrap();

    let store = fixture.store();
    assert_eq!(store.list().unwrap(), vec![]);
    let quarantined: Vec<_> = std::fs::read_dir(&index_dir)
        .unwrap()
        .filter_map(Result::ok)
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|name| name.starts_with("files.sqlite3.corrupt-"))
        .collect();
    assert_eq!(quarantined.len(), 1, "{quarantined:?}");

    // The recreated index works normally for scanning and searching.
    fixture.write("hello.txt", "lavender recovery works");
    let root = store.add_root(&fixture.source()).unwrap();
    store.scan(&root.id, &Observer::default()).unwrap();
    assert_eq!(search(&store, "lavender").len(), 1);
}

#[test]
fn trailing_sentence_punctuation_keeps_stemming_while_identifiers_stay_literal() {
    assert!(!query_needs_literal("Find running costs."));
    assert!(!query_needs_literal(
        "Where are the invoices, receipts; or taxes?!"
    ));
    assert!(query_needs_literal("config.toml"));
    assert!(query_needs_literal("Check config.toml."));
    assert!(query_needs_literal("v1.2"));
    assert!(query_needs_literal("foo_bar"));
    assert!(query_needs_literal("src/main.rs"));
    assert!(query_needs_literal(".env"));

    let fixture = Fixture::new();
    fixture.write(
        "finance.txt",
        "Quarterly expenses run higher when shipping cost climbs.",
    );
    fixture.write("cfg.txt", "Edit config.toml before deployment.");
    let store = fixture.store();
    let root = store.add_root(&fixture.source()).unwrap();
    store.scan(&root.id, &Observer::default()).unwrap();

    // Trailing period must NOT disable Porter stemming ("running" -> "run", "costs." -> "cost").
    let stemmed = search(&store, "running costs.");
    assert_eq!(stemmed.len(), 1, "{stemmed:?}");
    assert_eq!(stemmed[0].path, "finance.txt");

    // Real dotted identifier stays literal and still matches.
    let literal = search(&store, "config.toml");
    assert_eq!(literal.len(), 1, "{literal:?}");
    assert_eq!(literal[0].path, "cfg.txt");
}

#[test]
fn secrets_in_text_files_are_redacted_before_indexing() {
    let fixture = Fixture::new();
    let fake_aws = "AKIAIOSFODNN7EXAMPLE";
    let fake_gh = "ghp_1234567890abcdefghijklmnop";
    let pem =
        "-----BEGIN RSA PRIVATE KEY-----\nMIIEowIBAAKCAQEA12345\n-----END RSA PRIVATE KEY-----";
    fixture.write(
        "notes.txt",
        &format!(
            "Deployment checklist for sunflower service.\nAWS: {fake_aws}\nToken: {fake_gh}\n{pem}\nEnd of orchid note.\n"
        ),
    );
    let store = fixture.store();
    let root = store.add_root(&fixture.source()).unwrap();
    store.scan(&root.id, &Observer::default()).unwrap();

    // Surrounding prose stays searchable.
    let found = search(&store, "sunflower");
    assert_eq!(found.len(), 1);
    assert!(found[0].text.contains("orchid note"));
    assert!(
        found[0]
            .text
            .contains(sovra_core::secrets_scan::REDACTED_SECRET)
    );

    // None of the secret values enter chunks or FTS5.
    for secret in [fake_aws, fake_gh, "MIIEowIBAAKCAQEA12345"] {
        assert!(
            !found[0].text.contains(secret),
            "secret leaked into chunk: {secret}"
        );
        assert!(
            search(&store, secret).is_empty(),
            "secret leaked into FTS5: {secret}"
        );
    }
}

#[test]
fn bulk_remove_suspends_all_row_triggers_cleans_counts_and_restores_triggers() {
    let fixture = Fixture::new();
    let first = fixture.source().join("first");
    let second = fixture.source().join("second");
    std::fs::create_dir_all(&first).unwrap();
    std::fs::create_dir_all(&second).unwrap();
    for i in 0..5 {
        std::fs::write(first.join(format!("a{i}.txt")), format!("orchid bulk {i}")).unwrap();
    }
    std::fs::write(second.join("keep.txt"), "tulip survivor").unwrap();

    let store = fixture.store();
    let r1 = store.add_root(&first).unwrap();
    let r2 = store.add_root(&second).unwrap();
    store.scan(&r1.id, &Observer::default()).unwrap();
    store.scan(&r2.id, &Observer::default()).unwrap();

    let trigger_names = |db: &Connection| -> Vec<String> {
        let mut stmt = db
            .prepare("SELECT name FROM sqlite_master WHERE type='trigger' ORDER BY name")
            .unwrap();
        stmt.query_map([], |r| r.get(0))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap()
    };
    let before = trigger_names(&store.connect().unwrap());
    // First root holds 5/6 of chunks -> triggers rebuild & dynamic trigger suspension.
    store.remove(&r1.id).unwrap();
    let after = trigger_names(&store.connect().unwrap());
    assert_eq!(before, after, "every suspended trigger must be restored");

    let db = store.connect().unwrap();
    let zeros: i64 = db
        .query_row(
            "SELECT count(*) FROM index_auto_counts WHERE n<=0",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(zeros, 0, "no zero/negative auto counts after bulk remove");
    assert_eq!(search(&store, "orchid"), vec![]);
    assert_eq!(search(&store, "tulip").len(), 1);
}
