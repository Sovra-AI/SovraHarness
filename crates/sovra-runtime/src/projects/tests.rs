//! The folder reader of each kind of chat, over an index that returns
//! everything it is asked for (and everything when asked for nothing).

use super::*;
use sovra_core::file_index::{
    CatalogPage, CatalogQuery, FileHistory, FileHistoryQuery, HistoricalPassage, HistoryPassageRef,
    IndexError, IndexPassage, IndexQuery, IndexStatus, IndexedFiles, IndexedRoot, PassageRef,
};

const NOW: sovra_core::Timestamp = sovra_core::Timestamp(1);

#[derive(Debug, Default)]
struct Index {
    asked: std::sync::Mutex<Vec<Vec<String>>>,
}

/// Documents is connected for everything and contains Kitchen, which is also
/// connected on its own for the project.
const FILES: [(&str, &str, &str); 4] = [
    ("documents", "/d", "letter.txt"),
    ("documents", "/d", "Kitchen/plan.txt"),
    ("kitchen", "/d/Kitchen", "plan.txt"),
    ("home", "/data/kitchen", "quote.pdf"),
];

fn passage(root: &str, path: &str) -> IndexPassage {
    IndexPassage {
        reference: PassageRef {
            root_id: root.into(),
            file_id: path.into(),
            version_id: "v".into(),
            ordinal: 0,
        },
        path: path.into(),
        text: format!("words in {path}"),
        start_line: 1,
        end_line: 1,
        mime_type: "text/plain".into(),
        note: None,
        observed_at: 1,
        modified_at: None,
    }
}

#[async_trait::async_trait]
impl IndexedFiles for Index {
    async fn history(&self, _: FileHistoryQuery) -> Result<FileHistory, IndexError> {
        Err(IndexError("reached the index".into()))
    }
    async fn read_history(&self, _: HistoryPassageRef) -> Result<HistoricalPassage, IndexError> {
        Err(IndexError("reached the index".into()))
    }
    async fn folders(&self) -> Result<Vec<IndexedRoot>, IndexError> {
        Ok([
            ("documents", "/d"),
            ("kitchen", "/d/Kitchen"),
            ("home", "/data/kitchen"),
        ]
        .into_iter()
        .map(|(id, path)| IndexedRoot {
            id: id.into(),
            path: path.into(),
            status: IndexStatus::Ready,
            progress: sovra_core::file_index::IndexProgress::default(),
            issues: Vec::new(),
            completed_at: None,
            auto_refresh: false,
            scan_options: sovra_core::file_index::ScanOptions::default(),
            train_ok: false,
        })
        .collect())
    }
    async fn catalogue(&self, _: CatalogQuery) -> Result<CatalogPage, IndexError> {
        Err(IndexError("reached the index".into()))
    }
    async fn search(&self, query: IndexQuery) -> Result<Vec<IndexPassage>, IndexError> {
        self.asked.lock().unwrap().push(query.roots.clone());
        Ok(FILES
            .iter()
            .filter(|(root, ..)| query.roots.is_empty() || query.roots.iter().any(|r| r == root))
            .map(|(root, _, path)| passage(root, path))
            .collect())
    }
    async fn read(&self, reference: PassageRef) -> Result<IndexPassage, IndexError> {
        Ok(passage(&reference.root_id, &reference.file_id))
    }
}

fn book() -> ProjectBook {
    let mut book = ProjectBook::default();
    book.create("kitchen", "Kitchen", NOW).unwrap();
    book.create("empty", "Empty", NOW).unwrap();
    book.add_chat("kitchen", "k", NOW).unwrap();
    book.add_chat("empty", "e", NOW).unwrap();
    book.add_sources(
        "kitchen",
        Some(Path::new("/data/kitchen")),
        vec![
            ProjectSource {
                path: "/d/Kitchen".into(),
                kind: SourceKind::Folder,
                on: true,
                shared: false,
            },
            own("/data/kitchen/quote.pdf".into(), SourceKind::File),
        ],
        NOW,
    )
    .unwrap();
    book
}

fn readers(session: Option<&str>) -> (Arc<Index>, Arc<dyn IndexedFiles>) {
    let index = Arc::new(Index::default());
    let gate = ProjectGate::default();
    gate.set(book());
    let dynamic = index.clone() as Arc<dyn IndexedFiles>;
    let scoped = gate.scoped(Some(&dynamic), session).unwrap();
    (index, scoped)
}

fn words(roots: &[&str]) -> IndexQuery {
    IndexQuery {
        text: "words".into(),
        roots: roots.iter().map(|&root| root.to_owned()).collect(),
        path_prefix: None,
        limit: 6,
    }
}

async fn found(reader: &Arc<dyn IndexedFiles>) -> Vec<String> {
    let passages = reader.search(words(&[])).await.unwrap();
    passages
        .into_iter()
        .map(|p| format!("{}/{}", p.reference.root_id, p.path))
        .collect()
}

#[tokio::test]
async fn each_chat_finds_only_what_it_may_read() {
    let (_, project) = readers(Some("k"));
    assert_eq!(
        found(&project).await,
        ["kitchen/plan.txt", "home/quote.pdf"]
    );
    for session in [None, Some("ordinary")] {
        let (_, other) = readers(session);
        assert_eq!(found(&other).await, ["documents/letter.txt"]);
        assert_eq!(other.folders().await.unwrap().len(), 1);
    }
}

#[tokio::test]
async fn reference_labels_use_the_linked_folder_or_copy_name_and_refuse_outside_paths() {
    let (_, reader) = readers(Some("k"));
    for (root, path, name) in [
        ("kitchen", "plan.txt", "Kitchen/plan.txt"),
        ("home", "quote.pdf", "quote.pdf"),
    ] {
        assert_eq!(
            reader.citation_path(&passage(root, path)).await.unwrap(),
            name
        );
    }
    assert!(
        reader
            .citation_path(&passage("documents", "letter.txt"))
            .await
            .is_err()
    );
}

#[tokio::test]
async fn an_empty_project_never_searches_every_folder() {
    let (index, empty) = readers(Some("e"));
    let report = empty.search_report(words(&[])).await.unwrap();
    assert_eq!(report.passages.len(), 0);
    assert!(report.notices[0].contains("Empty") && report.notices[0].contains("Add"));
    assert!(
        index.asked.lock().unwrap().is_empty(),
        "an empty list of folders means all of them to the index"
    );
    assert!(empty.catalogue(CatalogQuery::default()).await.is_err());
}

#[tokio::test]
async fn naming_a_hidden_file_does_not_open_it() {
    let (index, other) = readers(Some("ordinary"));
    assert!(other.search(words(&["kitchen"])).await.is_err());
    assert!(index.asked.lock().unwrap().is_empty());
    for (root, path) in [("kitchen", "plan.txt"), ("documents", "Kitchen/plan.txt")] {
        let reference = passage(root, path).reference;
        assert!(other.read(reference).await.is_err(), "{root}/{path}");
    }
    let history = FileHistoryQuery {
        root_id: "kitchen".into(),
        ..FileHistoryQuery::default()
    };
    let refused = other.history(history).await.unwrap_err();
    assert!(!refused.0.contains("reached the index"));
    assert!(
        other
            .read(passage("documents", "letter.txt").reference)
            .await
            .is_ok()
    );
}

#[tokio::test(start_paused = true)]
async fn nothing_is_read_until_projects_are_known() {
    let gate = ProjectGate::default();
    gate.publish(None);
    let dynamic = Arc::new(Index::default()) as Arc<dyn IndexedFiles>;
    let reader = gate.scoped(Some(&dynamic), None).unwrap();
    assert!(reader.search(words(&[])).await.is_err());
    gate.publish(Some(ProjectBook::default()));
    assert_eq!(reader.search(words(&[])).await.unwrap().len(), FILES.len());
}

#[test]
fn a_second_file_with_the_same_name_keeps_the_first() {
    let folder = std::env::temp_dir().join(format!("sovra-free-path-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("quote.pdf"), "one").unwrap();
    let next = free_path(&folder, "quote.pdf").unwrap();
    assert_eq!(next, folder.join("quote (2).pdf"));
    // The name is taken at once, so a second add at the same moment gets another.
    assert!(next.exists());
    assert_eq!(
        free_path(&folder, "quote.pdf").unwrap(),
        folder.join("quote (3).pdf")
    );
    let _ = std::fs::remove_dir_all(&folder);
}
