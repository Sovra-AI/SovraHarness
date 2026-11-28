//! The Code tools' runtime side, driven directly with an in-memory project.

use std::collections::BTreeMap;
use std::sync::atomic::AtomicU64;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use sovra_core::Event;
use sovra_core::code::{
    Before, CallState, CodeAnswer, CodeCall, CodeEvent, CodeToolOutcome, CodeToolRequest,
    FolderEntry, Found, GrepMatch, PathPattern, PermissionMode, ProjectAccess, ProjectFileError,
    ProjectFiles,
};

use super::{Access, Shared};

/// Files by project-relative path; snapshots by a counter.
#[derive(Debug, Default)]
struct Memory {
    files: Mutex<BTreeMap<String, String>>,
    snapshots: Mutex<Vec<String>>,
}

impl Memory {
    fn get(&self, path: &str) -> Option<String> {
        self.files
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(path)
            .cloned()
    }
}

impl ProjectFiles for Memory {
    fn read_text(&self, _: &str, relative: &str) -> Result<String, ProjectFileError> {
        self.get(relative)
            .ok_or_else(|| ProjectFileError::NotFound(relative.to_owned()))
    }

    fn list(&self, _: &str, _: &str) -> Result<Found<FolderEntry>, ProjectFileError> {
        Ok(Found {
            items: Vec::new(),
            truncated: false,
        })
    }

    fn glob(
        &self,
        _: &str,
        _: &str,
        _: &[PathPattern],
        _: &(dyn Fn(&str) -> bool + Sync),
    ) -> Result<Found<String>, ProjectFileError> {
        Ok(Found {
            items: Vec::new(),
            truncated: false,
        })
    }

    fn grep(
        &self,
        _: &str,
        _: &str,
        _: &str,
        _: &[PathPattern],
        _: &(dyn Fn(&str) -> bool + Sync),
    ) -> Result<Found<GrepMatch>, ProjectFileError> {
        Ok(Found {
            items: Vec::new(),
            truncated: false,
        })
    }

    fn write(&self, _: &str, relative: &str, content: &[u8]) -> Result<(), ProjectFileError> {
        self.files
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(
                relative.to_owned(),
                String::from_utf8(content.to_vec()).expect("tests write text"),
            );
        Ok(())
    }

    fn snapshot(&self, _: &str, relative: &str) -> Result<Before, ProjectFileError> {
        let Some(text) = self.get(relative) else {
            return Ok(Before::Missing);
        };
        let mut snapshots = self
            .snapshots
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        snapshots.push(text);
        Ok(Before::Content {
            hash: (snapshots.len() - 1).to_string(),
        })
    }

    fn restore(&self, _: &str, relative: &str, before: &Before) -> Result<(), ProjectFileError> {
        let mut files = self.files.lock().unwrap_or_else(PoisonError::into_inner);
        match before {
            Before::Missing => {
                files.remove(relative);
            }
            Before::Content { hash } => {
                let index: usize = hash.parse().expect("test snapshot id");
                let text = self
                    .snapshots
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)[index]
                    .clone();
                files.insert(relative.to_owned(), text);
            }
        }
        Ok(())
    }
}

fn setup(mode: PermissionMode) -> (Arc<Access>, Arc<Memory>, async_channel::Receiver<Event>) {
    let memory = Arc::new(Memory::default());
    memory
        .write("", "src/lib.rs", b"pub fn add() -> i32 {\n    1\n}\n")
        .expect("seed file");
    let (events, received) = async_channel::unbounded();
    let shared = Arc::new(Shared::new("s1", "/work/app", mode));
    shared.begin_turn();
    let access = Arc::new(Access {
        shared,
        files: Arc::clone(&memory) as Arc<dyn ProjectFiles>,
        commands: None,
        events,
        serial: Arc::new(AtomicU64::new(1)),
    });
    (access, memory, received)
}

async fn next_call(events: &async_channel::Receiver<Event>) -> CodeCall {
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if let Event::Code(CodeEvent::Call { call, .. }) = events.recv().await.expect("events")
            {
                return call;
            }
        }
    })
    .await
    .expect("call event deadline")
}

fn edit() -> CodeToolRequest {
    CodeToolRequest::Edit {
        path: "src/lib.rs".into(),
        old: "    1".into(),
        new: "    2".into(),
        replace_all: false,
    }
}

#[tokio::test]
async fn manual_mode_shows_the_diff_and_waits_for_approval_before_writing() {
    let (access, memory, events) = setup(PermissionMode::Manual);
    let running = {
        let access = Arc::clone(&access);
        tokio::runtime::Handle::current().spawn(async move { access.call("call_0", edit()).await })
    };
    let asking = next_call(&events).await;
    assert_eq!(asking.state, CallState::Asking);
    let change = asking.change.as_ref().expect("the card shows the change");
    assert_eq!((change.added, change.removed), (1, 1));
    assert_eq!(
        memory.get("src/lib.rs").as_deref(),
        Some("pub fn add() -> i32 {\n    1\n}\n"),
        "nothing is written before approval"
    );
    assert!(access.shared.answer(&asking.call_id, CodeAnswer::Allow));
    let outcome = running.await.expect("tool call");
    assert!(matches!(outcome, CodeToolOutcome::Done(_)), "{outcome:?}");
    assert_eq!(
        memory.get("src/lib.rs").as_deref(),
        Some("pub fn add() -> i32 {\n    2\n}\n")
    );
    assert!(access.shared.undoable());
}

#[tokio::test]
async fn declining_leaves_the_file_alone() {
    let (access, memory, events) = setup(PermissionMode::Manual);
    let running = {
        let access = Arc::clone(&access);
        tokio::runtime::Handle::current().spawn(async move { access.call("call_0", edit()).await })
    };
    let asking = next_call(&events).await;
    assert!(access.shared.answer(&asking.call_id, CodeAnswer::Decline));
    assert_eq!(running.await.expect("tool call"), CodeToolOutcome::Declined);
    assert!(memory.get("src/lib.rs").expect("file").contains("    1"));
    assert!(!access.shared.undoable());
}

#[tokio::test]
async fn plan_mode_refuses_edits_without_asking() {
    let (access, memory, events) = setup(PermissionMode::Plan);
    let outcome = access.call("call_0", edit()).await;
    assert!(
        matches!(outcome, CodeToolOutcome::Refused(_)),
        "{outcome:?}"
    );
    assert_eq!(next_call(&events).await.state, CallState::Refused);
    assert!(memory.get("src/lib.rs").expect("file").contains("    1"));
}

#[tokio::test]
async fn accept_edits_writes_new_files_and_the_checkpoint_restores_them() {
    let (access, memory, _events) = setup(PermissionMode::AcceptEdits);
    let outcome = access
        .call(
            "call_0",
            CodeToolRequest::Write {
                path: "README.md".into(),
                content: "# App\n".into(),
            },
        )
        .await;
    assert!(matches!(outcome, CodeToolOutcome::Done(_)), "{outcome:?}");
    access.call("call_1", edit()).await;
    assert!(access.shared.undoable());
    let turn = *access
        .shared
        .turn
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    let plan = access
        .shared
        .checkpoints
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .rewind_to(turn);
    for (path, before) in &plan {
        memory.restore("", path, before).expect("restore");
    }
    assert_eq!(memory.get("README.md"), None);
    assert!(memory.get("src/lib.rs").expect("file").contains("    1"));
}

#[tokio::test]
async fn reads_are_numbered_and_never_ask() {
    let (access, _memory, events) = setup(PermissionMode::Manual);
    let outcome = access
        .call(
            "call_0",
            CodeToolRequest::Read {
                path: "src/lib.rs".into(),
                offset: 1,
                limit: 10,
            },
        )
        .await;
    let CodeToolOutcome::Done(text) = outcome else {
        panic!("read failed: {outcome:?}");
    };
    assert!(text.contains("2\t    1"), "{text}");
    assert_eq!(next_call(&events).await.state, CallState::Running);
}

#[tokio::test]
async fn an_edit_that_doesnt_match_fails_before_asking() {
    let (access, _memory, events) = setup(PermissionMode::Manual);
    let outcome = access
        .call(
            "call_0",
            CodeToolRequest::Edit {
                path: "src/lib.rs".into(),
                old: "missing".into(),
                new: "x".into(),
                replace_all: false,
            },
        )
        .await;
    assert!(matches!(outcome, CodeToolOutcome::Failed(_)), "{outcome:?}");
    assert_eq!(next_call(&events).await.state, CallState::Failed);
}

#[tokio::test]
async fn todos_are_published_to_the_transcript() {
    let (access, _memory, events) = setup(PermissionMode::Manual);
    let outcome = access
        .call(
            "call_0",
            CodeToolRequest::Todo {
                items: vec![sovra_core::code::TodoItem {
                    content: "Write tests".into(),
                    status: sovra_core::code::TodoStatus::InProgress,
                }],
            },
        )
        .await;
    assert!(matches!(outcome, CodeToolOutcome::Done(_)));
    assert!(matches!(
        events.recv().await.expect("event"),
        Event::Code(CodeEvent::Todos { items, .. }) if items.len() == 1
    ));
}
