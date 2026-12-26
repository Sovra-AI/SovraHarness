//! One folder search a message, and never a passage that may no longer be read.

use super::*;
use crate::document_references::References;
use adk_core::{Content, LlmResponse};
use sovra_core::file_index::{
    CatalogPage, CatalogQuery, FileHistory, FileHistoryQuery, HistoricalPassage, HistoryPassageRef,
    IndexedRoot,
};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

#[derive(Debug, Default)]
struct Folders {
    searches: AtomicUsize,
    taken_away: AtomicBool,
    broken: AtomicBool,
    none: AtomicBool,
}

fn passage() -> IndexPassage {
    IndexPassage {
        reference: PassageRef {
            root_id: "root".into(),
            file_id: "garden".into(),
            version_id: "v1".into(),
            ordinal: 0,
        },
        path: "garden.md".into(),
        text: "The orchid needs water on Fridays.".into(),
        start_line: 1,
        end_line: 1,
        mime_type: "text/markdown".into(),
        note: None,
        observed_at: 1,
        modified_at: None,
    }
}

fn unused<T>() -> Result<T, IndexError> {
    Err(IndexError("unused".into()))
}

#[async_trait::async_trait]
impl IndexedFiles for Folders {
    async fn history(&self, _: FileHistoryQuery) -> Result<FileHistory, IndexError> {
        unused()
    }
    async fn read_history(&self, _: HistoryPassageRef) -> Result<HistoricalPassage, IndexError> {
        unused()
    }
    async fn folders(&self) -> Result<Vec<IndexedRoot>, IndexError> {
        if self.none.load(Ordering::SeqCst) {
            return Ok(vec![]);
        }
        unused()
    }
    async fn catalogue(&self, _: CatalogQuery) -> Result<CatalogPage, IndexError> {
        unused()
    }
    async fn search(&self, _: IndexQuery) -> Result<Vec<IndexPassage>, IndexError> {
        self.searches.fetch_add(1, Ordering::SeqCst);
        if self.broken.load(Ordering::SeqCst) {
            return Err(IndexError("the disk is asleep".into()));
        }
        Ok(if self.taken_away.load(Ordering::SeqCst) {
            vec![]
        } else {
            vec![passage()]
        })
    }
    async fn read(&self, reference: PassageRef) -> Result<IndexPassage, IndexError> {
        if self.taken_away.load(Ordering::SeqCst) || reference != passage().reference {
            return unused();
        }
        Ok(passage())
    }
}

#[derive(Default)]
struct Asked(Mutex<Vec<String>>);

#[async_trait::async_trait]
impl Llm for Asked {
    fn name(&self) -> &'static str {
        "asked"
    }
    async fn generate_content(
        &self,
        request: LlmRequest,
        _: bool,
    ) -> adk_core::Result<LlmResponseStream> {
        self.0
            .lock()
            .unwrap()
            .push(serde_json::to_string(&request.contents).unwrap());
        Ok(Box::pin(futures::stream::once(async {
            Ok(LlmResponse::new(Content::new("model").with_text("ok")))
        })))
    }
}

async fn ask(model: &Arc<dyn Llm>, question: &str) {
    let request = LlmRequest::new("asked", vec![Content::new("user").with_text(question)]);
    drop(model.generate_content(request, false).await.unwrap());
}

/// Regression: a message in which the helper used three tools searched every connected
/// folder four times for the same question.
#[tokio::test]
async fn the_steps_of_one_message_share_one_search() {
    let folders = Arc::new(Folders::default());
    let asked = Arc::new(Asked::default());
    let model = model(asked.clone(), folders.clone(), true, References::default());
    for _ in 0..4 {
        ask(&model, "When does the orchid need water?").await;
    }
    assert_eq!(folders.searches.load(Ordering::SeqCst), 1);
    let requests = asked.0.lock().unwrap().clone();
    assert_eq!(requests.len(), 4);
    assert!(requests.iter().all(|request| *request == requests[0]));
    assert!(requests[0].contains("water on Fridays"));

    ask(&model, "And the fern?").await;
    assert_eq!(
        folders.searches.load(Ordering::SeqCst),
        2,
        "another question is another search"
    );
}

#[tokio::test]
async fn a_folder_taken_away_between_two_steps_is_gone_from_the_next() {
    let folders = Arc::new(Folders::default());
    let asked = Arc::new(Asked::default());
    let model = model(asked.clone(), folders.clone(), true, References::default());
    ask(&model, "When does the orchid need water?").await;
    folders.taken_away.store(true, Ordering::SeqCst);
    ask(&model, "When does the orchid need water?").await;
    assert_eq!(folders.searches.load(Ordering::SeqCst), 2);
    let requests = asked.0.lock().unwrap().clone();
    assert!(requests[0].contains("water on Fridays"));
    assert!(!requests[1].contains("water on Fridays"));
}

#[tokio::test]
async fn folders_that_could_not_be_read_are_tried_again() {
    let folders = Arc::new(Folders::default());
    folders.broken.store(true, Ordering::SeqCst);
    let asked = Arc::new(Asked::default());
    let model = model(asked.clone(), folders.clone(), true, References::default());
    ask(&model, "When does the orchid need water?").await;
    folders.broken.store(false, Ordering::SeqCst);
    ask(&model, "When does the orchid need water?").await;
    let requests = asked.0.lock().unwrap().clone();
    assert!(requests[0].contains("the disk is asleep"));
    assert!(requests[1].contains("water on Fridays"));
}

/// Keeps the names of the tools each request offered, and what it said.
#[derive(Default)]
struct Offered(Mutex<Vec<(Vec<String>, String)>>);

#[async_trait::async_trait]
impl Llm for Offered {
    fn name(&self) -> &'static str {
        "offered"
    }
    async fn generate_content(
        &self,
        request: LlmRequest,
        _: bool,
    ) -> adk_core::Result<LlmResponseStream> {
        self.0.lock().unwrap().push((
            request.tools.keys().cloned().collect(),
            serde_json::to_string(&request.contents).unwrap(),
        ));
        Ok(Box::pin(futures::stream::empty()))
    }
}

/// Regression, seen live: with no folder connected a 7B model was offered eleven tools
/// for searching files, told that nothing matched, and answered a question about Rome
/// with "I couldn't find any indexed passage".
#[tokio::test]
async fn without_a_folder_a_message_carries_no_search_and_no_tools_for_one() {
    let folders = Arc::new(Folders::default());
    let offered = Arc::new(Offered::default());
    let model = model(
        offered.clone(),
        folders.clone(),
        true,
        References::default(),
    );
    // None connected, then a list that cannot be read, which is not the same.
    for none in [true, false] {
        folders.none.store(none, Ordering::SeqCst);
        let mut request = LlmRequest::new(
            "offered",
            vec![Content::new("user").with_text("What is the capital of Italy?")],
        );
        for name in super::super::TOOL_NAMES.iter().chain(&["web_search"]) {
            request.tools.insert((*name).into(), serde_json::json!({}));
        }
        drop(model.generate_content(request, false).await.unwrap());
    }
    let requests = offered.0.lock().unwrap();
    assert_eq!(requests[0].0, ["list_indexed_folders", "web_search"]);
    assert!(!requests[0].1.contains("passage"), "{}", requests[0].1);
    assert_eq!(requests[1].0.len(), super::super::TOOL_NAMES.len() + 1);
    assert!(requests[1].1.contains("water on Fridays"));
    assert_eq!(folders.searches.load(Ordering::SeqCst), 1);
}
