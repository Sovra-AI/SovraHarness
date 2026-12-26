//! Files of the kernel's own folders are never read, and what was stored goes for good.

use super::*;
use sovra_core::LocalZone;
use sovra_core::file_index::automatic::AutomaticIndex as _;
use sovra_core::file_index::graph::{
    DraftEndpoint, EntityDraft, EntityKind, FileKnowledge, GraphDraft, GraphOrigin, GraphQuery,
    ProposalState, RelationDraft, RelationKind,
};
use sovra_core::file_index::semantic::{EmbeddingVector, SemanticIndex};

/// A word no other text holds. Every stored form keeps this spelling.
const SECRET: &str = "zqxsecretvalue";

pub(super) fn settle(store: &LocalFileIndex) {
    for _ in 0..1_000 {
        if !store.advance(&LocalZone::utc()).unwrap() {
            return;
        }
    }
    panic!("the background work never finished");
}

pub(super) fn origin() -> GraphOrigin {
    GraphOrigin {
        session_id: "session".into(),
        invocation_id: "call".into(),
        agent: "file helper".into(),
    }
}

/// A suggestion about one passage that adds one entity.
pub(super) fn suggestion(reference: &PassageRef, label: &str) -> GraphDraft {
    GraphDraft {
        title: format!("About {label}"),
        evidence: vec![reference.clone()],
        entities: vec![EntityDraft {
            local_id: "it".into(),
            kind: EntityKind::Document,
            label: label.into(),
            evidence: vec![0],
        }],
        relations: vec![RelationDraft {
            subject: DraftEndpoint::New("it".into()),
            relation: RelationKind::GroundedIn,
            object: DraftEndpoint::Source(0),
            statement: format!("This source describes {label}."),
            evidence: vec![0],
            confidence: None,
            valid_time: None,
            replaces: None,
        }],
    }
}

/// How many pages of the database files hold a word, whether in use or free.
fn pages_with(store: &LocalFileIndex, word: &str) -> usize {
    ["files.sqlite3", "files.sqlite3-wal"]
        .iter()
        .filter_map(|name| std::fs::read(store.directory.join(name)).ok())
        .map(|bytes| {
            bytes
                .chunks(4096)
                .filter(|page| {
                    page.windows(word.len())
                        .any(|part| part.eq_ignore_ascii_case(word.as_bytes()))
                })
                .count()
        })
        .sum()
}

#[test]
fn unwanted_files_leave_nothing_behind_and_everything_a_person_saved_stays() {
    use std::fmt::Write as _;
    let fixture = Fixture::new();
    // Stands in for a kernel folder; the rows are what an earlier version stored.
    fixture.write(
        "proc/77/environ",
        &format!("Painting depends on Priming.\nTOKEN={SECRET}\n"),
    );
    let mut long = String::new();
    for line in 0..45_000 {
        writeln!(long, "{SECRET} on line {line} with {} more", line * 7_919).unwrap();
    }
    fixture.write("proc/77/long", &long);
    fixture.write("procedures/plan.txt", "Orchidplan depends on Soil.\n");
    fixture.write("notes.txt", "The orchid garden opens in spring.\n");
    let store = fixture.store();
    let root = store.add_root(&fixture.source()).unwrap();
    store.scan(&root.id, &Observer::default()).unwrap();
    store
        .search_language(
            &IndexQuery {
                text: "jardin".into(),
                roots: vec![],
                path_prefix: None,
                limit: 1,
            },
            sovra_core::knowledge_analysis::Language::French,
        )
        .unwrap();
    settle(&store);
    store.initialize_built_in("local@1").unwrap();
    let setting = store.settings().unwrap().remove(0);
    let inputs = SemanticIndex::pending(&store, &setting).unwrap();
    let vectors: Vec<_> = inputs
        .iter()
        .map(|_| EmbeddingVector::new(vec![1., 0.]).unwrap())
        .collect();
    store.commit(&setting, &inputs, &vectors).unwrap();
    let kept = search(&store, "orchid").remove(0).reference;
    let accepted = store
        .propose(&suggestion(&kept, "Garden"), &origin())
        .unwrap();
    store.decide(accepted.id, true).unwrap();
    let waiting = store
        .propose(&suggestion(&kept, "Spring"), &origin())
        .unwrap();
    let secret = search(&store, "Painting").remove(0).reference;
    let doomed = store
        .propose(&suggestion(&secret, "Painting"), &origin())
        .unwrap();
    let relations = store.query(&GraphQuery::default()).unwrap().relations.len();
    assert_eq!(relations, 3, "two automatic claims and an accepted one");
    let before = pages_with(&store, SECRET);
    assert!(before > 500, "{before}");

    let db = store.connect().unwrap();
    super::super::unwanted::queue(&db, &root.id, "proc").unwrap();
    super::super::unwanted::queue(&db, &root.id, "nothing/here").unwrap();
    assert_eq!(count(&db, "SELECT count(*) FROM index_unwanted"), 1);
    drop(db);
    // A step is small: the long file alone takes several.
    assert!(store.advance(&LocalZone::utc()).unwrap());
    assert!(
        count(
            &store.connect().unwrap(),
            "SELECT count(*) FROM index_files"
        ) > 2
    );
    settle(&store);

    let db = store.connect().unwrap();
    for (rows, sql) in [
        (2, "SELECT count(*) FROM index_files"),
        (2, "SELECT count(*) FROM index_versions"),
        (2, "SELECT count(*) FROM index_chunks"),
        (2, "SELECT count(*) FROM index_observations"),
        (
            0,
            "SELECT count(*) FROM index_files WHERE path LIKE 'proc/%'",
        ),
        (0, "SELECT count(*) FROM index_unwanted WHERE finished=0"),
        (0, "SELECT count(*) FROM index_unwanted_words"),
        // One automatic claim, one accepted, one waiting and one that lost its source.
        (4, "SELECT count(*) FROM index_knowledge_proposals"),
        (0, "SELECT count(*) FROM pragma_foreign_key_check"),
    ] {
        assert_eq!(count(&db, sql), rows, "{sql}");
    }
    db.execute_batch(
        "INSERT INTO index_fts(index_fts) VALUES('integrity-check');
         INSERT INTO index_word_forms(index_word_forms) VALUES('integrity-check');",
    )
    .unwrap();
    drop(db);
    // SQLite can leave a scrap in the unused middle of a page it moved rows out of.
    let left = pages_with(&store, SECRET);
    assert!(left < before / 50, "{left} of {before} pages still hold it");
    assert_eq!(search(&store, SECRET), [] as [IndexPassage; 0]);
    assert_eq!(search(&store, "orchid").len(), 1);
    assert_eq!(search(&store, "Orchidplan")[0].path, "procedures/plan.txt");
    assert_eq!(
        store.query(&GraphQuery::default()).unwrap().relations.len(),
        2
    );
    let pending = FileKnowledge::pending(&store).unwrap();
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].id, waiting.id);
    assert!(pending[0].sources[0].text.contains("opens in spring"));
    let state: String = store
        .connect()
        .unwrap()
        .query_row(
            "SELECT state FROM index_knowledge_proposals WHERE id=?1",
            [i64::try_from(doomed.id).unwrap()],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(
        state,
        serde_json::to_string(&ProposalState::Rejected).unwrap()
    );
}

#[test]
fn a_version_17_index_drops_its_kernel_files_and_keeps_the_rest() {
    let fixture = Fixture::new();
    let db = older(&fixture, 17);
    older_root(&db, "everything", "/");
    older_root(&db, "kernel", "/proc");
    older_root(&db, "home", "/home/mira");
    let secret = format!("TOKEN={SECRET}");
    older_file(&db, "everything", "proc/77/environ", &secret, None);
    older_file(&db, "everything", "sys/kernel/notes", &secret, None);
    older_file(&db, "everything", "process/plan.txt", "Orchid plan", None);
    older_file(&db, "kernel", "77/environ", &secret, None);
    older_file(&db, "home", "proc/essay.txt", "Orchid essay", None);
    assert_eq!(count(&db, "PRAGMA user_version"), 17);
    drop(db);

    let store = fixture.store();
    assert_eq!(store.list().unwrap().len(), 3);
    assert_eq!(search(&store, "orchid").len(), 2);
    settle(&store);
    let db = store.connect().unwrap();
    assert_eq!(count(&db, "PRAGMA user_version"), SCHEMA_VERSION);
    let paths: Vec<String> = db
        .prepare("SELECT path FROM index_files ORDER BY path")
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap();
    if cfg!(target_os = "linux") {
        assert_eq!(paths, ["proc/essay.txt", "process/plan.txt"]);
        assert_eq!(pages_with(&store, SECRET), 0);
    } else {
        assert_eq!(paths.len(), 5, "only Linux keeps programs' data in folders");
    }
    assert_eq!(search(&store, "orchid").len(), 2);
}

#[cfg(target_os = "linux")]
#[test]
fn the_kernels_folders_cannot_be_listed_and_an_old_listing_reads_nothing() {
    let fixture = Fixture::new();
    let store = fixture.store();
    let refused = store.add_root(Path::new("/proc")).unwrap_err();
    assert!(refused.0.contains("no saved files"), "{refused}");
    assert_eq!(store.list().unwrap(), [] as [IndexedRoot; 0]);

    older_root(&store.connect().unwrap(), "kernel", "/proc");
    let scanned = store.scan("kernel", &Observer::default()).unwrap();
    assert_eq!(scanned.status, IndexStatus::Failed);
    assert_eq!(
        (scanned.progress.visited, scanned.progress.bytes_read),
        (0, 0)
    );
    assert!(scanned.issues[0].contains("Choose a folder with your own files"));
}
