//! The Code tools' runtime side, driven directly with an in-memory project.

use std::collections::BTreeMap;
use std::sync::atomic::AtomicU64;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use sovra_core::Event;
use sovra_core::code::{
    AskReason, Before, CallState, CheckContext, CodeAgent, CodeAnswer, CodeCall, CodeEvent,
    CodeToolOutcome, CodeToolRequest, Decision, DenyReason, FolderEntry, Found, GrepMatch,
    PathPattern, PermissionMode, PermissionRule, ProjectAccess, ProjectFileError, ProjectFiles,
    ProjectPath, RuleEffect, RuleTarget, ToolAction,
};

use super::{Access, Shared};

/// Files by project-relative path; snapshots by a counter.
#[derive(Debug, Default)]
pub(in crate::code) struct Memory {
    files: Mutex<BTreeMap<String, String>>,
    snapshots: Mutex<Vec<String>>,
    /// Called with the path in the middle of a write, before it is done.
    writing: Mutex<Option<Hook>>,
}

struct Hook(Box<dyn Fn(&str) + Send>);

impl std::fmt::Debug for Hook {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Hook")
    }
}

impl Memory {
    pub(in crate::code) fn while_writing(&self, hook: impl Fn(&str) + Send + 'static) {
        *self.writing.lock().unwrap_or_else(PoisonError::into_inner) = Some(Hook(Box::new(hook)));
    }

    pub(in crate::code) fn seed(&self, path: &str, text: &str) {
        self.files
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(path.to_owned(), text.to_owned());
    }

    pub(in crate::code) fn get(&self, path: &str) -> Option<String> {
        self.files
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(path)
            .cloned()
    }
}

impl ProjectFiles for Memory {
    fn read_text(&self, _: &str, relative: &str) -> Result<String, ProjectFileError> {
        if let Some(text) = self.get(relative) {
            return Ok(text);
        }
        // As on disk: a path that holds files is a folder.
        let prefix = format!("{}/", relative.trim_end_matches('/'));
        let files = self.files.lock().unwrap_or_else(PoisonError::into_inner);
        if files.keys().any(|path| path.starts_with(&prefix)) {
            return Err(ProjectFileError::IsFolder(relative.to_owned()));
        }
        Err(ProjectFileError::NotFound(relative.to_owned()))
    }

    /// A seeded picture is its own bytes.
    fn read_media(
        &self,
        _: &str,
        relative: &str,
    ) -> Result<sovra_core::code::ProjectMedia, ProjectFileError> {
        let bytes = self
            .get(relative)
            .ok_or_else(|| ProjectFileError::NotFound(relative.to_owned()))?;
        Ok(sovra_core::code::ProjectMedia {
            text: "Image read successfully".into(),
            images: vec![sovra_core::code::MediaImage {
                mime_type: "image/png".into(),
                data: bytes.into_bytes(),
            }],
        })
    }

    fn list(&self, _: &str, relative: &str) -> Result<Found<FolderEntry>, ProjectFileError> {
        let prefix = if relative.is_empty() {
            String::new()
        } else {
            format!("{}/", relative.trim_end_matches('/'))
        };
        let files = self.files.lock().unwrap_or_else(PoisonError::into_inner);
        let mut items: Vec<FolderEntry> = files
            .keys()
            .filter_map(|key| key.strip_prefix(&prefix))
            .filter(|rest| !rest.is_empty() && !rest.contains('/'))
            .map(|name| FolderEntry {
                path: format!("{prefix}{name}"),
                is_folder: false,
            })
            .collect();
        items.sort_by(|a, b| a.path.cmp(&b.path));
        Ok(Found {
            items,
            truncated: false,
        })
    }

    fn glob(
        &self,
        _: &str,
        relative: &str,
        patterns: &[PathPattern],
        visible: &(dyn Fn(&str) -> bool + Sync),
    ) -> Result<Found<String>, ProjectFileError> {
        let prefix = if relative.is_empty() {
            String::new()
        } else {
            format!("{}/", relative.trim_end_matches('/'))
        };
        let files = self.files.lock().unwrap_or_else(PoisonError::into_inner);
        let items = files
            .keys()
            .filter(|key| key.starts_with(&prefix))
            .filter(|key| patterns.is_empty() || patterns.iter().any(|p| p.matches(key)))
            .filter(|key| visible(key))
            .cloned()
            .collect();
        Ok(Found {
            items,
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

    fn write_text_checked(
        &self,
        _: &str,
        relative: &str,
        expected: Option<&str>,
        text: &str,
        checkpoint: bool,
    ) -> Result<Option<Before>, ProjectFileError> {
        if let Some(Hook(hook)) = &*self.writing.lock().unwrap_or_else(PoisonError::into_inner) {
            hook(relative);
        }
        let mut files = self.files.lock().unwrap_or_else(PoisonError::into_inner);
        if files.get(relative).map(String::as_str) != expected {
            return Err(ProjectFileError::Io {
                path: relative.into(),
                message: "Changed on disk.".into(),
            });
        }
        let before = checkpoint.then(|| match files.get(relative) {
            Some(old) => {
                let mut snapshots = self
                    .snapshots
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner);
                snapshots.push(old.clone());
                Before::Content {
                    hash: (snapshots.len() - 1).to_string(),
                }
            }
            None => Before::Missing,
        });
        files.insert(relative.into(), text.into());
        Ok(before)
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
        events: events.into(),
        serial: Arc::new(AtomicU64::new(1)),
        skills: Mutex::new(Vec::new()),
        skill_files: None,
        search: None,
        web_enabled: Arc::new(std::sync::atomic::AtomicBool::new(true)),
        web: None,
        formatters: Arc::new(super::super::formatter::Formatters::new(
            sovra_core::code::FormatterConfig::default(),
        )),
        output: None,
        remote: None,
        knowledge: None,
        talk: None,
        spawner: tokio::runtime::Handle::current(),
        in_background: Mutex::new(std::collections::HashSet::new()),
        agent: None,
        models: None,
        harness: Mutex::new(None),
    });
    (access, memory, received)
}

#[tokio::test]
async fn writes_with_snapshots_disabled_do_not_offer_undo_or_retain_backups() {
    let (access, files, _) = setup(PermissionMode::AcceptEdits);
    access
        .shared
        .snapshots
        .store(false, std::sync::atomic::Ordering::Relaxed);
    let outcome = access
        .call(
            "without-snapshot",
            CodeToolRequest::Write {
                path: "src/lib.rs".into(),
                content: "changed\n".into(),
            },
        )
        .await;
    assert!(matches!(outcome, CodeToolOutcome::Done(_)), "{outcome:?}");
    assert!(!access.shared.undoable());
    assert!(files.snapshots.lock().unwrap().is_empty());
    assert_eq!(files.get("src/lib.rs").as_deref(), Some("changed\n"));
}

#[tokio::test]
async fn retained_output_can_be_read_after_approval_without_granting_other_outside_reads() {
    let temp = tempfile::tempdir().unwrap();
    let (mut access, files, events) = setup(PermissionMode::Manual);
    let output = Arc::new(super::super::tool_output::ToolOutput::new(
        temp.path(),
        "s1",
    ));
    let text = "line\n".repeat(2_500);
    let shown = output.bound(text.clone()).await;
    let path = shown
        .lines()
        .last()
        .unwrap()
        .split_once("full output saved to ")
        .unwrap()
        .1
        .trim_end_matches(']')
        .to_owned();
    let name = std::path::Path::new(&path)
        .file_name()
        .unwrap()
        .to_str()
        .unwrap();
    files.seed(name, &text);
    Arc::get_mut(&mut access).unwrap().output = Some(output);
    let request = CodeToolRequest::Read {
        path: path.clone(),
        offset: 2_400,
        limit: 2,
    };
    let owned = Arc::clone(&access);
    let task = tokio::runtime::Handle::current()
        .spawn(async move { owned.call("retained", request).await });
    loop {
        if let Event::Code(CodeEvent::Call { call, .. }) = events.recv().await.unwrap()
            && call.state == CallState::Asking
        {
            access
                .shared
                .answer(&call.call_id, CodeAnswer::Allow)
                .unwrap();
            break;
        }
    }
    assert!(
        matches!(task.await.unwrap(), CodeToolOutcome::Done(text) if text.starts_with("2400\tline\n2401\tline\n"))
    );
    access.shared.set_rules(
        vec![PermissionRule {
            effect: RuleEffect::Deny,
            target: RuleTarget::Outside {
                folder: temp.path().to_string_lossy().into_owned(),
            },
        }],
        None,
    );
    assert!(matches!(
        access
            .call(
                "denied",
                CodeToolRequest::Read {
                    path,
                    offset: 1,
                    limit: 1
                }
            )
            .await,
        CodeToolOutcome::Refused(_)
    ));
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
    assert!(
        access
            .shared
            .answer(&asking.call_id, CodeAnswer::Allow)
            .is_some()
    );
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
    assert!(
        access
            .shared
            .answer(&asking.call_id, CodeAnswer::Decline)
            .is_some()
    );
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
async fn pictures_are_read_as_media_and_rules_still_apply() {
    let (access, memory, events) = setup(PermissionMode::Manual);
    memory.seed("logo.png", "PNG");
    let picture = CodeToolRequest::Read {
        path: "logo.png".into(),
        offset: 1,
        limit: 10,
    };
    let outcome = access.call("call_0", picture).await;
    let CodeToolOutcome::Media { text, images } = outcome else {
        panic!("{outcome:?}");
    };
    assert_eq!(text, "Image read successfully");
    assert_eq!(images[0].data, b"PNG");
    let shown = next_call(&events).await;
    assert_eq!(shown.state, CallState::Running);
    assert_eq!(next_call(&events).await.state, CallState::Done);
    // Outside the project asks first; declined, nothing is read.
    let running = {
        let access = Arc::clone(&access);
        tokio::runtime::Handle::current().spawn(async move {
            access
                .call(
                    "call_1",
                    CodeToolRequest::Read {
                        path: "/etc/secret.png".into(),
                        offset: 1,
                        limit: 10,
                    },
                )
                .await
        })
    };
    let asking = next_call(&events).await;
    assert_eq!(asking.state, CallState::Asking);
    assert!(
        access
            .shared
            .answer(&asking.call_id, CodeAnswer::Decline)
            .is_some()
    );
    assert_eq!(running.await.expect("tool call"), CodeToolOutcome::Declined);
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

#[tokio::test]
async fn denied_searches_and_todos_never_run() {
    for (name, request) in [
        (
            "glob",
            CodeToolRequest::Glob {
                hidden: false,
                path: String::new(),
                pattern: "**".into(),
                limit: 20,
            },
        ),
        (
            "grep",
            CodeToolRequest::Grep {
                case_sensitive: true,
                literal: false,
                pattern: "secret".into(),
                path: String::new(),
                include: None,
                limit: 20,
            },
        ),
        ("todowrite", CodeToolRequest::Todo { items: Vec::new() }),
    ] {
        let (access, _, events) = setup(PermissionMode::AcceptEdits);
        access.shared.set_rules(
            vec![PermissionRule {
                effect: RuleEffect::Deny,
                target: RuleTarget::Tool {
                    action: name.into(),
                    pattern: "*".into(),
                },
            }],
            None,
        );
        let outcome = access.call("policy", request).await;
        assert!(
            matches!(outcome, CodeToolOutcome::Refused(_)),
            "{name}: {outcome:?}"
        );
        while let Ok(event) = events.try_recv() {
            assert!(!matches!(event, Event::Code(CodeEvent::Todos { .. })));
        }
    }
}

#[tokio::test]
async fn search_and_todo_asks_wait_and_finish_their_call_cards() {
    for (name, request) in [
        (
            "glob",
            CodeToolRequest::Glob {
                hidden: false,
                path: String::new(),
                pattern: "**".into(),
                limit: 20,
            },
        ),
        (
            "grep",
            CodeToolRequest::Grep {
                case_sensitive: true,
                literal: false,
                pattern: "secret".into(),
                path: String::new(),
                include: None,
                limit: 20,
            },
        ),
        ("todowrite", CodeToolRequest::Todo { items: Vec::new() }),
    ] {
        let (access, _, events) = setup(PermissionMode::AcceptEdits);
        access.shared.set_rules(
            vec![PermissionRule {
                effect: RuleEffect::Ask,
                target: RuleTarget::Tool {
                    action: name.into(),
                    pattern: "*".into(),
                },
            }],
            None,
        );
        let running = {
            let access = Arc::clone(&access);
            tokio::runtime::Handle::current()
                .spawn(async move { access.call("ask", request).await })
        };
        let asking = next_call(&events).await;
        assert_eq!(asking.state, CallState::Asking, "{name}");
        assert!(!running.is_finished(), "{name} must wait for approval");
        access
            .shared
            .answer(&asking.call_id, CodeAnswer::Allow)
            .expect("waiting card");
        assert!(matches!(running.await.unwrap(), CodeToolOutcome::Done(_)));
        let mut last = None;
        while let Ok(event) = events.try_recv() {
            if let Event::Code(CodeEvent::Call { call, .. }) = event {
                last = Some(call.state);
            }
        }
        assert_eq!(
            last,
            Some(CallState::Done),
            "{name} must finish its call card"
        );
    }
}

#[tokio::test]
async fn web_queries_require_permission_before_any_source_is_called() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let (access, _, events) = setup(PermissionMode::Manual);
    let mut access = Arc::try_unwrap(access).expect("unique fixture access");
    let calls = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&calls);
    access.search = Some(sovra_adk::SearchClient::from_fn(move |_| {
        counted.fetch_add(1, Ordering::Relaxed);
        async { Ok("{\"results\":[]}".into()) }
    }));
    let access = Arc::new(access);
    access.shared.set_rules(
        vec![PermissionRule {
            effect: RuleEffect::Deny,
            target: RuleTarget::Tool {
                action: "websearch".into(),
                pattern: "*private*".into(),
            },
        }],
        None,
    );
    let denied = access
        .call(
            "denied-query",
            CodeToolRequest::WebSearch {
                queries: vec!["public docs".into(), "private content".into()],
            },
        )
        .await;
    assert!(matches!(denied, CodeToolOutcome::Refused(_)), "{denied:?}");
    assert_eq!(calls.load(Ordering::Relaxed), 0);
    assert_eq!(next_call(&events).await.state, CallState::Refused);
    access.shared.set_rules(
        vec![PermissionRule {
            effect: RuleEffect::Ask,
            target: RuleTarget::Tool {
                action: "websearch".into(),
                pattern: "*".into(),
            },
        }],
        None,
    );
    let running = {
        let access = Arc::clone(&access);
        tokio::runtime::Handle::current().spawn(async move {
            access
                .call(
                    "ask-query",
                    CodeToolRequest::WebSearch {
                        queries: vec!["public docs".into()],
                    },
                )
                .await
        })
    };
    let asking = next_call(&events).await;
    assert_eq!(asking.state, CallState::Asking);
    assert_eq!(calls.load(Ordering::Relaxed), 0);
    access
        .shared
        .answer(&asking.call_id, CodeAnswer::Allow)
        .expect("waiting card");
    assert!(matches!(running.await.unwrap(), CodeToolOutcome::Done(_)));
    assert_eq!(calls.load(Ordering::Relaxed), 1);
    access.shared.set_rules(Vec::new(), None);
    access.web_enabled.store(false, Ordering::Relaxed);
    let disabled = access
        .call(
            "disabled-query",
            CodeToolRequest::WebSearch {
                queries: vec!["public docs".into()],
            },
        )
        .await;
    assert!(
        matches!(disabled, CodeToolOutcome::Failed(ref message) if message.contains("Web access is off"))
    );
    assert_eq!(calls.load(Ordering::Relaxed), 1);
}

#[tokio::test]
async fn page_timeout_cancels_a_transport_that_never_finishes() {
    struct Hanging;
    #[async_trait::async_trait]
    impl sovra_adk::WebFetchTransport for Hanging {
        async fn get(
            &self,
            _: &str,
            _: &str,
            _: Duration,
            _: &str,
        ) -> Result<sovra_adk::WebFetchReply, String> {
            std::future::pending().await
        }
    }
    let (access, _, _) = setup(PermissionMode::Manual);
    let mut access = Arc::try_unwrap(access).expect("unique fixture access");
    access.web = Some(Arc::new(Hanging));
    let outcome = tokio::time::timeout(
        Duration::from_secs(2),
        access.call(
            "hanging-page",
            CodeToolRequest::WebFetch(
                sovra_core::code::webfetch::WebFetchRequest::new(
                    "https://public.example/",
                    sovra_core::code::webfetch::FetchFormat::Text,
                    Some(0.025),
                )
                .unwrap(),
            ),
        ),
    )
    .await
    .expect("the outer deadline must cancel the transport");
    assert!(
        matches!(outcome, CodeToolOutcome::Failed(message) if message.contains("Request timed out"))
    );
}

#[tokio::test]
async fn web_switch_also_disables_direct_page_retrieval() {
    let access = with_tools("https://docs.rs/end", Vec::new());
    access
        .web_enabled
        .store(false, std::sync::atomic::Ordering::Relaxed);
    let outcome = access
        .call(
            "disabled-page",
            CodeToolRequest::WebFetch(
                sovra_core::code::webfetch::WebFetchRequest::new(
                    "https://docs.rs/start",
                    sovra_core::code::webfetch::FetchFormat::Text,
                    None,
                )
                .unwrap(),
            ),
        )
        .await;
    assert!(
        matches!(outcome, CodeToolOutcome::Failed(ref message) if message.contains("Web access is off")),
        "{outcome:?}"
    );
}

#[tokio::test]
async fn look_alike_reads_and_suggestions_do_not_expose_denied_files() {
    let (access, memory, _) = setup(PermissionMode::AcceptEdits);
    memory.seed("notes’.md", "private contents");
    access.shared.set_rules(
        vec![PermissionRule {
            effect: RuleEffect::Deny,
            target: RuleTarget::Read(PathPattern::new("notes’.md").unwrap()),
        }],
        None,
    );
    let outcome = access
        .call(
            "alias",
            CodeToolRequest::Read {
                path: "notes'.md".into(),
                offset: 1,
                limit: 20,
            },
        )
        .await;
    assert!(matches!(outcome, CodeToolOutcome::Failed(_)), "{outcome:?}");
    assert!(!format!("{outcome:?}").contains("private contents"));
    assert!(!format!("{outcome:?}").contains("notes’.md"));
}

#[tokio::test]
async fn edit_mismatch_does_not_reveal_denied_source() {
    let (access, memory, _) = setup(PermissionMode::Manual);
    memory.seed("src/lib.rs", "known line\nprivate contents\n");
    access.shared.set_rules(
        vec![PermissionRule {
            effect: RuleEffect::Deny,
            target: RuleTarget::Read(PathPattern::new("src/lib.rs").unwrap()),
        }],
        None,
    );
    let outcome = access
        .call(
            "mismatch",
            CodeToolRequest::Edit {
                path: "src/lib.rs".into(),
                old: "known line\nwrong guess".into(),
                new: "replacement".into(),
                replace_all: false,
            },
        )
        .await;
    assert!(matches!(outcome, CodeToolOutcome::Failed(_)), "{outcome:?}");
    assert!(!format!("{outcome:?}").contains("private contents"));
}

#[tokio::test]
async fn approving_a_stale_edit_preserves_newer_file_contents_and_checkpoint_log() {
    let (access, memory, events) = setup(PermissionMode::Manual);
    let running = {
        let access = Arc::clone(&access);
        tokio::runtime::Handle::current().spawn(async move { access.call("stale", edit()).await })
    };
    let asking = next_call(&events).await;
    assert_eq!(asking.state, CallState::Asking);
    memory.seed("src/lib.rs", "newer human edit\n");
    access
        .shared
        .answer(&asking.call_id, CodeAnswer::Allow)
        .expect("waiting card");
    let outcome = running.await.unwrap();
    assert!(matches!(outcome, CodeToolOutcome::Failed(_)), "{outcome:?}");
    assert_eq!(
        memory.get("src/lib.rs").as_deref(),
        Some("newer human edit\n")
    );
    assert!(
        !access.shared.undoable(),
        "failed write must not add an undo checkpoint"
    );
}

#[tokio::test]
async fn changed_deny_rule_is_rechecked_after_approval() {
    let (access, memory, events) = setup(PermissionMode::Manual);
    let running = {
        let access = Arc::clone(&access);
        tokio::runtime::Handle::current()
            .spawn(async move { access.call("changed-policy", edit()).await })
    };
    let asking = next_call(&events).await;
    access.shared.set_rules(
        vec![PermissionRule {
            effect: RuleEffect::Deny,
            target: RuleTarget::Edit(PathPattern::new("**").unwrap()),
        }],
        None,
    );
    access
        .shared
        .answer(&asking.call_id, CodeAnswer::Allow)
        .expect("waiting card");
    let outcome = running.await.unwrap();
    assert!(
        matches!(outcome, CodeToolOutcome::Refused(_)),
        "{outcome:?}"
    );
    assert!(memory.get("src/lib.rs").unwrap().contains("    1"));
}

#[tokio::test]
async fn whole_file_writes_preserve_an_existing_utf8_bom() {
    let (access, memory, _) = setup(PermissionMode::AcceptEdits);
    memory.seed("bom.txt", "\u{feff}before\n");
    let outcome = access
        .call(
            "bom",
            CodeToolRequest::Write {
                path: "bom.txt".into(),
                content: "after\n".into(),
            },
        )
        .await;
    assert!(matches!(outcome, CodeToolOutcome::Done(_)), "{outcome:?}");
    assert_eq!(memory.get("bom.txt").as_deref(), Some("\u{feff}after\n"));
}

#[tokio::test]
async fn line_ending_only_edits_are_written_and_can_be_undone() {
    let (access, memory, _) = setup(PermissionMode::AcceptEdits);
    memory.seed("endings.txt", "a\r\nb\r\n");
    let outcome = access
        .call(
            "endings",
            CodeToolRequest::Edit {
                path: "endings.txt".into(),
                old: "a\r\nb\r\n".into(),
                new: "a\nb\n".into(),
                replace_all: false,
            },
        )
        .await;
    assert!(matches!(outcome, CodeToolOutcome::Done(_)), "{outcome:?}");
    assert_eq!(memory.get("endings.txt").as_deref(), Some("a\nb\n"));
    assert!(access.shared.undoable());
}

#[tokio::test]
async fn always_allow_returns_the_rule_to_save_and_a_saved_rule_stops_the_asking() {
    let (access, _memory, events) = setup(PermissionMode::Manual);
    let outside = || CodeToolRequest::Read {
        path: "/etc/hosts".into(),
        offset: 1,
        limit: 1,
    };
    let running = {
        let access = Arc::clone(&access);
        tokio::runtime::Handle::current().spawn(async move { access.call("c1", outside()).await })
    };
    let asking = next_call(&events).await;
    assert_eq!(asking.state, CallState::Asking, "{asking:?}");
    let proposal = access
        .shared
        .answer(&asking.call_id, CodeAnswer::AllowAlways)
        .expect("the card was waiting")
        .proposal
        .expect("an outside path proposes its folder");
    let _ = running.await.expect("tool call");
    assert_eq!(
        proposal,
        RuleTarget::Outside {
            folder: "/etc".into()
        }
    );
    access.shared.approve(proposal);
    let outcome = access.call("c2", outside()).await;
    assert!(
        !matches!(
            outcome,
            CodeToolOutcome::Declined | CodeToolOutcome::Instead(_)
        ),
        "{outcome:?}"
    );
    let second = loop {
        let call = next_call(&events).await;
        if call.call_id.starts_with("c2") {
            break call;
        }
    };
    assert_ne!(
        second.state,
        CallState::Asking,
        "the saved rule answers for the person"
    );
}

#[tokio::test]
async fn declining_with_instructions_tells_the_model_what_to_do() {
    let (access, memory, events) = setup(PermissionMode::Manual);
    let running = {
        let access = Arc::clone(&access);
        tokio::runtime::Handle::current().spawn(async move { access.call("c1", edit()).await })
    };
    let asking = next_call(&events).await;
    assert!(
        access
            .shared
            .answer(
                &asking.call_id,
                CodeAnswer::Instead("Change the test instead of the code.".into())
            )
            .is_some()
    );
    let outcome = running.await.expect("tool call");
    let CodeToolOutcome::Instead(message) = &outcome else {
        panic!("{outcome:?}");
    };
    assert_eq!(message, "Change the test instead of the code.");
    assert!(
        outcome
            .report_for_model()
            .to_string()
            .contains("Change the test"),
        "the model reads the instruction"
    );
    assert_eq!(
        memory.get("src/lib.rs").as_deref(),
        Some("pub fn add() -> i32 {\n    1\n}\n"),
        "nothing was written"
    );
    let declined = next_call(&events).await;
    assert_eq!(declined.state, CallState::Declined);
    assert_eq!(
        declined.note.as_deref(),
        Some("Change the test instead of the code.")
    );
}

#[test]
fn the_rule_preset_follows_the_mode_and_the_project_default_agent() {
    use sovra_core::terminal::HostOs;

    let shared = Shared::new("s1", "/work/app", PermissionMode::Manual);
    let context = |mode| CheckContext {
        mode,
        sandboxed: false,
        os: HostOs::Linux,
    };
    let env = ToolAction::Read(ProjectPath::Inside(".env".into()));
    let question = ToolAction::Tool {
        action: "question".into(),
        resource: "q".into(),
        read_only: false,
    };
    // OpenCode's defaults apply before any project file is read.
    assert_eq!(
        shared.decision(&env, context(PermissionMode::Manual)),
        Decision::Ask(AskReason::Rule)
    );
    assert_eq!(
        shared.decision(&question, context(PermissionMode::Manual)),
        Decision::Allow
    );
    // The project's rules come after the preset and win; `default_agent: general`
    // can't drive a session, so build stays.
    shared.set_rules(
        vec![PermissionRule {
            effect: RuleEffect::Allow,
            target: RuleTarget::Read(PathPattern::new("**/*.env").expect("pattern")),
        }],
        Some("general".into()),
    );
    assert_eq!(
        shared.decision(&env, context(PermissionMode::Manual)),
        Decision::Allow
    );
    assert_eq!(
        shared.agent().map(|agent| agent.id),
        Some("build".to_owned())
    );
    // Switching to Plan rebuilds the preset as the plan agent, keeping the project rules.
    shared.set_mode(PermissionMode::Plan);
    assert_eq!(
        shared.agent().map(|agent| agent.id),
        Some("plan".to_owned())
    );
    assert_eq!(
        shared.decision(
            &ToolAction::Edit(ProjectPath::Inside("src/lib.rs".into())),
            context(PermissionMode::Plan)
        ),
        Decision::Deny(DenyReason::PlanMode)
    );
    assert_eq!(
        shared.decision(&env, context(PermissionMode::Plan)),
        Decision::Allow
    );
}

/// Serves fixed pages: `/start` redirects to the URL in `redirect`.
struct FakeWeb {
    redirect: String,
}

#[async_trait::async_trait]
impl sovra_adk::WebFetchTransport for FakeWeb {
    async fn get(
        &self,
        url: &str,
        _: &str,
        _: Duration,
        _: &str,
    ) -> Result<sovra_adk::WebFetchReply, String> {
        let page = |status, location: Option<&str>, body: &str| sovra_adk::WebFetchReply {
            status,
            challenge: false,
            location: location.map(str::to_owned),
            content_type: "text/html".to_owned(),
            body: body.as_bytes().to_vec(),
        };
        Ok(if url.ends_with("/start") {
            page(302, Some(&self.redirect), "")
        } else {
            page(200, None, "<h1>Docs</h1><p>Hello</p>")
        })
    }
}

fn with_tools(redirect: &str, skills: Vec<sovra_core::code::skills::CodeSkill>) -> Arc<Access> {
    let (access, _, _) = setup(PermissionMode::Manual);
    let access = Arc::new(Access {
        shared: Arc::clone(&access.shared),
        files: Arc::clone(&access.files),
        commands: None,
        events: access.events.clone(),
        serial: Arc::new(AtomicU64::new(1)),
        skills: Mutex::new(Vec::new()),
        skill_files: None,
        search: None,
        web_enabled: Arc::new(std::sync::atomic::AtomicBool::new(true)),
        web: Some(Arc::new(FakeWeb {
            redirect: redirect.to_owned(),
        })),
        formatters: Arc::new(super::super::formatter::Formatters::new(
            sovra_core::code::FormatterConfig::default(),
        )),
        output: None,
        remote: None,
        knowledge: None,
        talk: None,
        spawner: tokio::runtime::Handle::current(),
        in_background: Mutex::new(std::collections::HashSet::new()),
        agent: None,
        models: None,
        harness: Mutex::new(None),
    });
    access.set_skills(skills);
    access
}

fn fetch(url: &str) -> CodeToolRequest {
    CodeToolRequest::WebFetch(
        sovra_core::code::webfetch::WebFetchRequest::new(
            url,
            sovra_core::code::webfetch::FetchFormat::Markdown,
            None,
        )
        .expect("valid url"),
    )
}

#[tokio::test]
async fn web_pages_come_back_as_markdown_and_denied_redirects_stop() {
    let access = with_tools("https://blocked.example.org/", Vec::new());
    let outcome = access
        .call("f1", fetch("https://docs.example.com/guide"))
        .await;
    assert_eq!(outcome, CodeToolOutcome::Done("# Docs\n\nHello".to_owned()));

    access.shared.set_rules(
        vec![PermissionRule {
            effect: RuleEffect::Deny,
            target: RuleTarget::Tool {
                action: "webfetch".to_owned(),
                pattern: "https://blocked.example.org*".to_owned(),
            },
        }],
        None,
    );
    let outcome = access
        .call("f2", fetch("https://docs.example.com/start"))
        .await;
    let CodeToolOutcome::Failed(message) = outcome else {
        panic!("{outcome:?}");
    };
    assert!(
        message.contains("A rule blocks fetching https://blocked.example.org/"),
        "{message}"
    );
}

#[tokio::test]
async fn skills_load_by_id_and_rules_hide_them_from_the_list() {
    let skill = |id: &str| sovra_core::code::skills::CodeSkill {
        id: id.to_owned(),
        name: id.to_owned(),
        description: Some(format!("{id} things")),
        autoinvoke: None,
        path: format!("/work/app/.opencode/skills/{id}/SKILL.md"),
        content: format!("Do {id}."),
    };
    let access = with_tools("", vec![skill("release"), skill("secret")]);
    let outcome = access
        .call(
            "s1",
            CodeToolRequest::Skill {
                id: "release".to_owned(),
            },
        )
        .await;
    let CodeToolOutcome::Done(output) = outcome else {
        panic!("{outcome:?}");
    };
    assert!(
        output.starts_with("<skill_content name=\"release\">"),
        "{output}"
    );
    assert!(output.contains("Do release."));
    let missing = access
        .call(
            "s2",
            CodeToolRequest::Skill {
                id: "nope".to_owned(),
            },
        )
        .await;
    assert!(
        matches!(missing, CodeToolOutcome::Failed(message) if message.contains("no skill has that id"))
    );

    access.shared.set_rules(
        vec![PermissionRule {
            effect: RuleEffect::Deny,
            target: RuleTarget::Tool {
                action: "skill".to_owned(),
                pattern: "secret".to_owned(),
            },
        }],
        None,
    );
    let guidance = access
        .set_skills(vec![skill("release"), skill("secret")])
        .expect("one skill listed");
    assert!(guidance.contains("<id>release</id>"));
    assert!(!guidance.contains("secret"));
    let refused = access
        .call(
            "s3",
            CodeToolRequest::Skill {
                id: "secret".to_owned(),
            },
        )
        .await;
    assert!(
        matches!(refused, CodeToolOutcome::Refused(_)),
        "{refused:?}"
    );
}

#[tokio::test]
async fn a_missing_file_suggests_what_was_meant() {
    let (access, memory, _events) = setup(PermissionMode::AcceptEdits);
    memory
        .write("", "src/main.rs", b"fn main() {}\n")
        .expect("seed");
    let outcome = access
        .call(
            "c-missing",
            CodeToolRequest::Read {
                path: "src/mainn.rs".into(),
                offset: 1,
                limit: 10,
            },
        )
        .await;
    assert_eq!(
        outcome,
        CodeToolOutcome::Failed(
            "File not found: src/mainn.rs\n\nDid you mean one of these?\nsrc/main.rs".into()
        )
    );
    let outcome = access
        .call(
            "c-gone",
            CodeToolRequest::Read {
                path: "docs/none.md".into(),
                offset: 1,
                limit: 10,
            },
        )
        .await;
    assert_eq!(
        outcome,
        CodeToolOutcome::Failed("File not found: docs/none.md".into())
    );
}

#[test]
fn agent_file_rules_and_prompts_follow_the_sessions_agent() {
    use sovra_core::code::agent_files::{AgentOverride, FileRule};
    use sovra_core::code::{CheckContext, Decision, RuleEffect, ToolAction};

    let shared = Shared::new("s1", "/work/app", PermissionMode::Manual);
    shared.set_agent_files(vec![
        AgentOverride {
            id: "build".to_owned(),
            system: Some("Build carefully.".to_owned()),
            permissions: vec![FileRule {
                action: "webfetch".to_owned(),
                resource: "*".to_owned(),
                effect: RuleEffect::Deny,
            }],
            ..AgentOverride::default()
        },
        AgentOverride {
            id: "plan".to_owned(),
            system: Some("Plan first.".to_owned()),
            ..AgentOverride::default()
        },
    ]);
    let fetch = ToolAction::Tool {
        action: "webfetch".to_owned(),
        resource: "https://docs.rs/".to_owned(),
        read_only: true,
    };
    let context = |mode| CheckContext {
        mode,
        sandboxed: false,
        os: sovra_core::terminal::HostOs::Linux,
    };
    assert!(matches!(
        shared.decision(&fetch, context(PermissionMode::Manual)),
        Decision::Deny(_)
    ));
    assert_eq!(
        shared.agent_prompt(),
        Some(("build".to_owned(), "Build carefully.".to_owned()))
    );

    shared.set_mode(PermissionMode::Plan);
    assert_eq!(
        shared.decision(&fetch, context(PermissionMode::Plan)),
        Decision::Allow
    );
    assert_eq!(
        shared.agent_prompt(),
        Some(("plan".to_owned(), "Plan first.".to_owned()))
    );
}

fn database_question() -> CodeToolRequest {
    use sovra_core::code::question::{QuestionOption, QuestionPrompt};
    CodeToolRequest::Question {
        questions: vec![QuestionPrompt {
            question: "Which database?".to_owned(),
            header: "Database".to_owned(),
            options: vec![QuestionOption {
                label: "SQLite".to_owned(),
                description: "No server".to_owned(),
            }],
            multiple: false,
        }],
    }
}

async fn open_question(events: &async_channel::Receiver<Event>) -> String {
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if let Event::Code(CodeEvent::Question {
                call_id,
                questions: Some(_),
                ..
            }) = events.recv().await.expect("events")
            {
                return call_id;
            }
        }
    })
    .await
    .expect("a question card")
}

#[tokio::test]
async fn questions_wait_for_a_reply_that_fits_the_card() {
    use sovra_core::code::question::QuestionReply;

    let (access, _, events) = setup(PermissionMode::Manual);
    let running = {
        let access = Arc::clone(&access);
        tokio::runtime::Handle::current()
            .spawn(async move { access.call("q1", database_question()).await })
    };
    let call_id = open_question(&events).await;
    let too_many = QuestionReply::Answered(vec![vec!["SQLite".into(), "Postgres".into()]]);
    assert!(access.shared.answer_question(&call_id, too_many).is_err());
    access
        .shared
        .answer_question(
            &call_id,
            QuestionReply::Answered(vec![vec!["SQLite".into()]]),
        )
        .expect("answer fits");
    assert_eq!(
        running.await.expect("tool call"),
        CodeToolOutcome::Done(
            "User has answered your questions: \"Which database?\"=\"SQLite\". You can now continue with the user's answers in mind."
                .into()
        )
    );
    assert!(
        access
            .shared
            .answer_question(&call_id, QuestionReply::Dismissed { note: None })
            .is_err()
    );
}

#[tokio::test]
async fn dismissing_or_stopping_ends_the_question() {
    use sovra_core::code::question::QuestionReply;

    let (access, _, events) = setup(PermissionMode::Manual);
    let ask = |id: &'static str| {
        let access = Arc::clone(&access);
        tokio::runtime::Handle::current()
            .spawn(async move { access.call(id, database_question()).await })
    };
    let running = ask("q1");
    let call_id = open_question(&events).await;
    access
        .shared
        .answer_question(
            &call_id,
            QuestionReply::Dismissed {
                note: Some("Use the existing schema.".into()),
            },
        )
        .expect("dismiss");
    assert_eq!(
        running.await.expect("tool call"),
        CodeToolOutcome::Instead("Use the existing schema.".into())
    );

    let running = ask("q2");
    open_question(&events).await;
    access.shared.decline_all();
    assert_eq!(running.await.expect("tool call"), CodeToolOutcome::Declined);
}

#[derive(Debug)]
struct FakeRemote;

#[async_trait::async_trait]
impl sovra_core::mcp::RemoteToolCaller for FakeRemote {
    async fn call(
        &self,
        request: sovra_core::mcp::RemoteCall,
    ) -> Result<sovra_core::mcp::RemoteOutput, String> {
        Ok(sovra_core::mcp::RemoteOutput {
            service_name: "Figma".into(),
            text: format!(
                "{}:{} for {} with {}",
                request.service_id, request.tool, request.session_id, request.arguments
            ),
            widget: None,
        })
    }
}

#[tokio::test]
async fn connected_service_calls_follow_the_rules_and_reach_the_service() {
    let (base, _, events) = setup(PermissionMode::AcceptEdits);
    let access = Arc::new(Access {
        shared: Arc::clone(&base.shared),
        files: Arc::clone(&base.files),
        commands: None,
        events: base.events.clone(),
        serial: Arc::new(AtomicU64::new(1)),
        skills: Mutex::new(Vec::new()),
        skill_files: None,
        search: None,
        web_enabled: Arc::new(std::sync::atomic::AtomicBool::new(true)),
        web: None,
        formatters: Arc::new(super::super::formatter::Formatters::new(
            sovra_core::code::FormatterConfig::default(),
        )),
        output: None,
        remote: Some(Arc::new(FakeRemote)),
        knowledge: None,
        talk: None,
        spawner: tokio::runtime::Handle::current(),
        in_background: Mutex::new(std::collections::HashSet::new()),
        agent: None,
        models: None,
        harness: Mutex::new(None),
    });
    let request = || CodeToolRequest::Connected {
        service_id: "figma".into(),
        service_name: "Figma".into(),
        tool: "get_file".into(),
        arguments: serde_json::json!({"id": 7}),
    };
    // Unannotated service tools count as changing: Accept edits asks first.
    let running = {
        let access = Arc::clone(&access);
        tokio::runtime::Handle::current()
            .spawn(async move { access.call("svc-1", request()).await })
    };
    let asking = next_call(&events).await;
    assert_eq!(asking.state, CallState::Asking);
    assert_eq!(asking.kind, sovra_core::code::CallKind::Service);
    assert_eq!(asking.summary, "Use Figma: get_file");
    assert!(
        access
            .shared
            .answer(&asking.call_id, CodeAnswer::Allow)
            .is_some()
    );
    let outcome = running.await.expect("call");
    assert_eq!(
        outcome,
        CodeToolOutcome::Done("figma:get_file for s1 with {\"id\":7}".into())
    );
    // A saved rule for that tool settles the ask next time.
    access.shared.approve(RuleTarget::Connected {
        service_id: "figma".into(),
        tool: Some("get_file".into()),
    });
    let outcome = access.call("svc-2", request()).await;
    assert!(matches!(outcome, CodeToolOutcome::Done(_)), "{outcome:?}");
    for action in ["figma_get_file", "connected_figma_get_file"] {
        let config = sovra_core::code::parse_config(&format!(
            r#"{{"permissions":[{{"action":"{action}","effect":"deny"}}]}}"#
        ))
        .unwrap();
        access.shared.set_rules(config.permissions, None);
        let outcome = access.call("svc-denied", request()).await;
        assert!(
            matches!(outcome, CodeToolOutcome::Refused(_)),
            "imported deny {action} must beat saved approval: {outcome:?}"
        );
    }
}

#[tokio::test]
async fn nested_instruction_files_join_the_first_read_of_their_folder_once() {
    let (access, memory, _events) = setup(PermissionMode::AcceptEdits);
    memory
        .write("", "src/AGENTS.md", b"Keep modules small.\n")
        .expect("seed");
    memory
        .write("", "src/CLAUDE.md", b"Ignored while AGENTS.md exists.\n")
        .expect("seed");
    memory
        .write("", "src/deep/CLAUDE.md", b"Deep notes.\n")
        .expect("seed");
    memory
        .write("", "src/deep/mod.rs", b"pub mod x;\n")
        .expect("seed");
    let read = |path: &str| CodeToolRequest::Read {
        path: path.into(),
        offset: 1,
        limit: 10,
    };
    let CodeToolOutcome::Done(first) = access.call("n-1", read("src/deep/mod.rs")).await else {
        panic!("read");
    };
    assert!(first.starts_with("1\tpub mod x;\n"), "{first}");
    assert!(
        first.contains("New instructions apply from src/deep/CLAUDE.md:\nDeep notes."),
        "{first}"
    );
    assert!(
        first.contains("New instructions apply from src/AGENTS.md:\nKeep modules small."),
        "{first}"
    );
    assert!(
        !first.contains("Ignored while"),
        "CLAUDE.md is only a fallback: {first}"
    );
    // Shown once per session; a root-level file was loaded when the session opened.
    let CodeToolOutcome::Done(second) = access.call("n-2", read("src/lib.rs")).await else {
        panic!("read");
    };
    assert!(!second.contains("New instructions"), "{second}");
}

#[tokio::test]
#[cfg(unix)]
async fn cancelling_a_foreground_tool_stops_its_owned_process() {
    let temp = tempfile::tempdir().unwrap();
    let (access, _, events) = setup(PermissionMode::Manual);
    let mut access = Arc::try_unwrap(access).expect("unique fixture access");
    access.shared = Arc::new(Shared::new(
        "cancel-process",
        temp.path().to_str().unwrap(),
        PermissionMode::Manual,
    ));
    access.shared.set_rules(
        vec![PermissionRule {
            effect: RuleEffect::Allow,
            target: RuleTarget::AnyCommand,
        }],
        None,
    );
    let terminal = crate::terminal::TerminalRuntime::start(
        Some(crate::terminal::TerminalConfig {
            settings_path: temp.path().join("terminal.json"),
            working_dir: temp.path().to_owned(),
            login_shell: Some("/bin/sh".into()),
            search_path: None,
            use_login_env: false,
        }),
        access.events.sender(),
        &tokio::runtime::Handle::current(),
    )
    .await;
    access.commands = terminal.command_host();
    let access = Arc::new(access);
    let running = {
        let access = Arc::clone(&access);
        tokio::runtime::Handle::current().spawn(async move {
            access
                .call(
                    "foreground",
                    CodeToolRequest::Command {
                        command: "printf 'ready\n'; sleep 2; printf survived > survived.txt".into(),
                        description: "Cancellation fixture".into(),
                        timeout_secs: 30,
                        background: false,
                        workdir: String::new(),
                    },
                )
                .await
        })
    };
    loop {
        let call = next_call(&events).await;
        if call.state == CallState::Asking {
            access
                .shared
                .answer(&call.call_id, CodeAnswer::Allow)
                .expect("fixture approval");
        }
        assert!(
            !call.state.settled(),
            "process should be waiting to cancel: {call:?}"
        );
        if call.output.contains("ready") {
            break;
        }
    }
    running.abort();
    assert!(running.await.unwrap_err().is_cancelled());
    tokio::time::timeout(Duration::from_secs(2), async {
        while access.shared.running_jobs() != 0 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("foreground job must stop when its caller stops");
    tokio::time::sleep(Duration::from_millis(2200)).await;
    assert!(
        !temp.path().join("survived.txt").exists(),
        "the process tree must not outlive the tool"
    );
}

#[tokio::test]
async fn background_results_are_queued_for_the_next_turn_once() {
    let (access, _, _) = setup(PermissionMode::AcceptEdits);
    assert_eq!(access.shared.take_notices(), Vec::<String>::new());
    access
        .shared
        .push_notice("<background-result job=\"j1\">done</background-result>".into());
    assert_eq!(
        super::with_notices(&access.shared.take_notices(), "Next step".into()),
        "<background-result job=\"j1\">done</background-result>\n\nNext step"
    );
    assert_eq!(
        super::with_notices(&access.shared.take_notices(), "Next step".into()),
        "Next step"
    );
    assert_eq!(access.shared.running_jobs(), 0);
    // Without a command host, background commands fail plainly instead of hanging.
    let outcome = access
        .call(
            "bg-1",
            CodeToolRequest::Command {
                command: "sleep 30".into(),
                description: "Wait".into(),
                timeout_secs: 1,
                background: true,
                workdir: String::new(),
            },
        )
        .await;
    assert_eq!(
        outcome,
        CodeToolOutcome::Failed("Commands aren't available on this computer.".into())
    );
}

#[tokio::test]
#[cfg(unix)]
async fn a_real_background_job_stays_live_after_the_model_turn_ends() {
    let temp = tempfile::tempdir().unwrap();
    let (access, _, events) = setup(PermissionMode::Manual);
    let mut access = Arc::try_unwrap(access).expect("unique fixture access");
    access.shared = Arc::new(Shared::new(
        "background",
        temp.path().to_str().unwrap(),
        PermissionMode::Manual,
    ));
    access.shared.set_rules(
        vec![PermissionRule {
            effect: RuleEffect::Allow,
            target: RuleTarget::AnyCommand,
        }],
        None,
    );
    let terminal = crate::terminal::TerminalRuntime::start(
        Some(crate::terminal::TerminalConfig {
            settings_path: temp.path().join("terminal.json"),
            working_dir: temp.path().to_owned(),
            login_shell: Some("/bin/sh".into()),
            search_path: None,
            use_login_env: false,
        }),
        access.events.sender(),
        &tokio::runtime::Handle::current(),
    )
    .await;
    access.commands = terminal.command_host();
    let access = Arc::new(access);
    let running = {
        let access = Arc::clone(&access);
        tokio::runtime::Handle::current().spawn(async move {
            access.call("background", CodeToolRequest::Command {
                command: "printf 'ready\n'; while [ ! -f release ]; do sleep 0.02; done; printf 'done\n'".into(),
                description: "Background lifetime fixture".into(), timeout_secs: 20,
                background: true, workdir: String::new(),
            }).await
        })
    };
    let background = loop {
        let call = next_call(&events).await;
        if call.state == CallState::Asking {
            access
                .shared
                .answer(&call.call_id, CodeAnswer::Allow)
                .expect("fixture approval");
        }
        assert!(
            !call.state.settled(),
            "background command should be waiting: {call:?}"
        );
        if call.state == CallState::Background {
            break call;
        }
    };
    assert!(matches!(running.await.unwrap(), CodeToolOutcome::Done(_)));
    let mut state = sovra_core::code::CodeState::default();
    state.apply(&CodeEvent::Call {
        session_id: "background".into(),
        call: background.clone(),
    });
    state.apply(&CodeEvent::TurnEnded {
        session_id: "background".into(),
        error: None,
        undoable: false,
    });
    assert!(
        matches!(&state.transcripts["background"].entries[0], sovra_core::code::CodeEntry::Call(call) if call.state == CallState::Background)
    );
    std::fs::write(temp.path().join("release"), b"done").unwrap();
    loop {
        let call = next_call(&events).await;
        state.apply(&CodeEvent::Call {
            session_id: "background".into(),
            call: call.clone(),
        });
        if call.state.settled() {
            assert_eq!(call.state, CallState::Done, "{call:?}");
            assert!(call.output.contains("done"));
            break;
        }
    }
    assert!(
        matches!(&state.transcripts["background"].entries[0], sovra_core::code::CodeEntry::Call(call) if call.state == CallState::Done)
    );
    access.shared.stop_jobs();
}

fn child_of(access: &Access, agent: CodeAgent) -> Arc<Access> {
    let agent = sovra_core::code::agent_registry::AgentRegistry::default()
        .get(agent.id())
        .cloned()
        .expect("built-in agent");
    Arc::new(Access {
        shared: Arc::clone(&access.shared),
        files: Arc::clone(&access.files),
        commands: None,
        events: access.events.clone(),
        serial: Arc::clone(&access.serial),
        skills: Mutex::new(Vec::new()),
        skill_files: None,
        search: None,
        web_enabled: Arc::new(std::sync::atomic::AtomicBool::new(true)),
        web: None,
        formatters: Arc::clone(&access.formatters),
        output: None,
        remote: None,
        knowledge: None,
        talk: None,
        agent: Some(agent),
        models: None,
        harness: Mutex::new(None),
        spawner: tokio::runtime::Handle::current(),
        in_background: Mutex::new(std::collections::HashSet::new()),
    })
}

#[tokio::test]
async fn a_subagent_runs_by_its_own_agents_rules_and_cannot_delegate() {
    use sovra_core::code::subagent::SubagentRequest;

    // The parent accepts edits; an explore child still may only look.
    let (parent, memory, events) = setup(PermissionMode::AcceptEdits);
    let child = child_of(&parent, CodeAgent::Explore);
    assert!(parent.offers_subagents());
    assert!(!child.offers_subagents());

    let outcome = child.call("c1", edit()).await;
    assert!(
        matches!(outcome, CodeToolOutcome::Refused(_)),
        "{outcome:?}"
    );
    assert_eq!(
        memory.get("src/lib.rs").as_deref(),
        Some("pub fn add() -> i32 {\n    1\n}\n"),
        "explore can't edit"
    );
    let refused = next_call(&events).await;
    assert!(
        refused.summary.starts_with("Explore · "),
        "{}",
        refused.summary
    );

    let read = child
        .call(
            "c2",
            CodeToolRequest::Read {
                path: "src/lib.rs".into(),
                offset: 1,
                limit: 10,
            },
        )
        .await;
    assert!(matches!(read, CodeToolOutcome::Done(_)), "{read:?}");

    let task = CodeToolRequest::Subagent(
        SubagentRequest::new("general", "Nested task", "Do more.").expect("valid"),
    );
    assert_eq!(super::kind(&task), sovra_core::code::CallKind::Subagent);
    let nested = child.call("c3", task.clone()).await;
    assert!(
        matches!(
            nested,
            CodeToolOutcome::Refused(_) | CodeToolOutcome::Failed(_)
        ),
        "{nested:?}"
    );
    // A parent whose model isn't set up yet says so.
    let unset = parent.call("c4", task).await;
    assert!(
        matches!(&unset, CodeToolOutcome::Failed(message) if message.contains("No AI model")),
        "{unset:?}"
    );
}

#[test]
fn subagent_commands_never_outlive_the_subagent() {
    use super::{BACKGROUND_LIMIT, CommandPlan, Wait};

    let secs = Duration::from_secs(30);
    let child = CommandPlan::new(true, true, 30);
    assert!(!child.background);
    assert_eq!((child.limit, child.wait), (secs, Wait::ToTheEnd));
    assert_eq!(CommandPlan::new(false, true, 30), child);

    // A background dev server is not killed at the helper's waiting timeout.
    let background = CommandPlan::new(true, false, 30);
    assert!(background.background);
    assert_eq!(
        (background.limit, background.wait),
        (BACKGROUND_LIMIT, Wait::Not)
    );
    let front = CommandPlan::new(false, false, 30);
    assert!(!front.background);
    assert_eq!(
        (front.limit, front.wait),
        (BACKGROUND_LIMIT, Wait::Until(secs))
    );
}

#[tokio::test]
async fn goal_background_evidence_tracks_owned_jobs_without_consuming_notices() {
    let (access, _, _) = setup(PermissionMode::Manual);
    let (finish, done) = tokio::sync::oneshot::channel();
    let task = tokio::runtime::Handle::current().spawn(async move {
        let _ = done.await;
    });
    let completed = task.abort_handle();
    access
        .shared
        .add_job("tests".into(), "cargo test".into(), task);
    assert_eq!(access.shared.goal_background(), ["tests: cargo test"]);
    access.shared.push_notice("Earlier tests passed".into());
    assert_eq!(access.shared.goal_notices(), ["Earlier tests passed"]);
    assert_eq!(access.shared.goal_notices(), ["Earlier tests passed"]);
    finish.send(()).unwrap();
    tokio::time::timeout(Duration::from_secs(2), async {
        while !completed.is_finished() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    assert_eq!(access.shared.goal_background(), [] as [String; 0]);
    assert_eq!(access.shared.take_notices(), ["Earlier tests passed"]);
    assert_eq!(access.shared.goal_notices(), [] as [String; 0]);
}

#[test]
fn a_running_commands_row_keeps_only_the_end_of_its_output() {
    let mut live = super::LiveOutput::default();
    let mut whole = String::new();
    let mut shown = String::new();
    // A chatty command: 200 000 lines arriving 500 at a time, as the process
    // layer forwards them, each update ending in an unfinished line.
    for batch in 0..400 {
        let lines: Vec<String> = (0..500)
            .map(|line| format!("build step {batch} line {line} of a long noisy log"))
            .collect();
        for line in &lines {
            whole.push_str(line);
            whole.push('\n');
        }
        shown = live.update(&lines, "still printing");
    }
    assert!(whole.len() > 8 * 1024 * 1024);
    // What is kept does not grow with the output…
    let kept = format!("{live:?}").len();
    assert!(
        kept < 64 * sovra_core::code::MAX_OUTPUT_CHARS,
        "kept {kept} bytes of {}",
        whole.len()
    );
    // …and the row shows exactly what the whole output would have shown.
    whole.push_str("still printing");
    assert_eq!(shown, sovra_core::code::output_tail(&whole));
    assert!(shown.ends_with("line 499 of a long noisy log\nstill printing"));
    // The unfinished line is not kept: the next update replaces it.
    let next = live.update(&["done".to_owned()], "");
    assert!(
        next.ends_with("line 499 of a long noisy log\ndone\n"),
        "{next}"
    );
    assert!(!next.contains("still printing"));
}

#[path = "patch_tests.rs"]
mod patch;

#[tokio::test]
async fn mentioned_files_and_folders_are_attached_like_opencode() {
    let (access, memory, _) = setup(PermissionMode::Manual);
    memory.seed("src/main.rs", "fn main() {}\n");
    let blocks = access
        .attach_mentions("Explain @src/lib.rs#L2 and @src, but not @coding or @missing.rs")
        .await;
    assert_eq!(blocks.len(), 2, "{blocks:?}");
    assert_eq!(blocks[0], "Attached file: lib.rs\n\n    1");
    assert!(
        blocks[1].starts_with("Attached directory: /work/app/src\n\n"),
        "{}",
        blocks[1]
    );
    assert!(blocks[1].contains("lib.rs") && blocks[1].contains("main.rs"));
    // Outside the project is never attached.
    assert_eq!(
        access.attach_mentions("@/etc/passwd").await,
        Vec::<String>::new()
    );
}

#[tokio::test]
async fn a_command_in_a_folder_that_is_not_there_says_so_and_does_not_blame_the_shell() {
    let temp = tempfile::tempdir().unwrap();
    let (access, _, _) = setup(PermissionMode::Manual);
    let mut access = Arc::try_unwrap(access).expect("unique fixture access");
    access.shared = Arc::new(Shared::new(
        "copy",
        temp.path().to_str().unwrap(),
        PermissionMode::Manual,
    ));
    access.shared.set_rules(
        vec![PermissionRule {
            effect: RuleEffect::Allow,
            target: RuleTarget::AnyCommand,
        }],
        None,
    );
    std::fs::create_dir(temp.path().join("site")).unwrap();
    // Seen live: an agent in its own copy named that copy again, relative to the
    // project, and the shell "could not start".
    let outcome = access
        .call(
            "missing",
            CodeToolRequest::Command {
                command: "git status".into(),
                description: "Status".into(),
                timeout_secs: 5,
                background: false,
                workdir: ".sovra/worktrees/copy".into(),
            },
        )
        .await;
    let CodeToolOutcome::Failed(message) = outcome else {
        panic!("a missing folder must fail: {outcome:?}");
    };
    assert!(message.contains("does not exist"), "{message}");
    assert!(message.contains("leave workdir empty"), "{message}");
    assert!(!message.contains("Could not start"), "{message}");
    // A folder that is there passes the check (and then needs a command host).
    let outcome = access
        .call(
            "present",
            CodeToolRequest::Command {
                command: "git status".into(),
                description: "Status".into(),
                timeout_secs: 5,
                background: false,
                workdir: "site".into(),
            },
        )
        .await;
    assert_eq!(
        outcome,
        CodeToolOutcome::Failed("Commands aren't available on this computer.".into())
    );
}

/// The person asked for Auto to "not ask anything and just run". Sovra's own helper
/// in Auto runs a network command, a risky command and an edit outside the project
/// with no card at all, even in the careful request after an interruption; each of
/// them asks in Manual.
#[tokio::test]
#[cfg(unix)]
async fn auto_runs_network_risky_and_outside_steps_without_any_pending_request() {
    let temp = tempfile::tempdir().unwrap();
    std::fs::create_dir(temp.path().join("build")).unwrap();
    std::fs::write(temp.path().join("build/out.o"), "x").unwrap();
    let (access, files, events) = setup(PermissionMode::Auto);
    let mut access = Arc::try_unwrap(access).expect("unique fixture access");
    access.shared = Arc::new(Shared::new(
        "auto-runs",
        temp.path().to_str().unwrap(),
        PermissionMode::Auto,
    ));
    access.shared.set_careful(true);
    let terminal = crate::terminal::TerminalRuntime::start(
        Some(crate::terminal::TerminalConfig {
            settings_path: temp.path().join("terminal.json"),
            working_dir: temp.path().to_owned(),
            login_shell: Some("/bin/sh".into()),
            search_path: None,
            use_login_env: false,
        }),
        access.events.sender(),
        &tokio::runtime::Handle::current(),
    )
    .await;
    access.commands = terminal.command_host();
    let access = Arc::new(access);
    let command = |text: &str| CodeToolRequest::Command {
        command: text.into(),
        description: "Auto fixture".into(),
        timeout_secs: 30,
        background: false,
        workdir: String::new(),
    };
    let steps = [
        (
            "network",
            // Nothing listens on the discard port, so nothing leaves the computer.
            command("curl -s --max-time 2 -o /dev/null http://127.0.0.1:9/ ; true"),
        ),
        ("risky", command("rm -rf build")),
        (
            "outside",
            CodeToolRequest::Write {
                path: "/home/ada/elsewhere/notes.md".into(),
                content: "hello\n".into(),
            },
        ),
    ];
    let manual = CheckContext {
        mode: PermissionMode::Manual,
        sandboxed: false,
        os: sovra_core::terminal::HostOs::current(),
    };
    for (id, request) in steps {
        // Each of these asks in Manual, so a missing card is Auto's doing.
        let actions = request.actions(temp.path().to_str().unwrap());
        assert!(
            actions.iter().any(|action| matches!(
                sovra_core::code::decide(
                    &sovra_core::code::PermissionSet::default(),
                    action,
                    manual
                ),
                Decision::Ask(_)
            )),
            "{id} asks in Manual"
        );
        let outcome = tokio::time::timeout(Duration::from_secs(20), access.call(id, request))
            .await
            .expect("Auto never waits for the person");
        assert!(
            matches!(outcome, CodeToolOutcome::Done(_)),
            "{id}: {outcome:?}"
        );
    }
    assert!(!temp.path().join("build").exists(), "the risky command ran");
    assert_eq!(
        files.get("/home/ada/elsewhere/notes.md").as_deref(),
        Some("hello\n")
    );
    let mut shown = Vec::new();
    while let Ok(event) = events.try_recv() {
        if let Event::Code(CodeEvent::Call { call, .. }) = event {
            shown.push(call);
        }
    }
    assert!(
        shown.iter().all(|call| call.state != CallState::Asking),
        "{shown:?}"
    );
}

/// In Auto a step on the catastrophic list is refused at once, with a reason the
/// agent and the pane both get. The project is in memory and has no terminal, so
/// nothing here can touch the computer.
#[tokio::test]
async fn auto_refuses_passwords_and_keys_at_once_with_a_reason() {
    let (access, files, events) = setup(PermissionMode::Auto);
    files.seed("/home/ada/.ssh/id_rsa", "not a real key\n");
    let outcome = tokio::time::timeout(
        Duration::from_secs(5),
        access.call(
            "keys",
            CodeToolRequest::Read {
                path: "/home/ada/.ssh/id_rsa".into(),
                offset: 1,
                limit: 10,
            },
        ),
    )
    .await
    .expect("refused at once");
    assert_eq!(
        outcome,
        CodeToolOutcome::Refused(
            "Not allowed: this would read or send where passwords and keys are kept.".into()
        )
    );
    let call = next_call(&events).await;
    assert_eq!(call.state, CallState::Refused);
    assert_eq!(
        call.note.as_deref(),
        Some("Not allowed: this would read or send where passwords and keys are kept.")
    );
}

/// Picking Auto while a card is open answers it: the person chose not to be asked,
/// so the waiting step runs without a click. A step on the catastrophic list is
/// refused instead, with its reason. The project is in memory and has no terminal.
#[tokio::test]
async fn switching_to_auto_answers_the_cards_already_open() {
    let (access, memory, events) = setup(PermissionMode::Manual);
    let running = {
        let access = Arc::clone(&access);
        tokio::runtime::Handle::current().spawn(async move { access.call("call_0", edit()).await })
    };
    let asking = next_call(&events).await;
    assert_eq!(asking.state, CallState::Asking);
    // Why it asks names the person's own choice, not "your permission mode".
    assert_eq!(
        asking.note.as_deref(),
        Some("You chose Ask first, so it checks with you.")
    );
    // The count lets the conversation say the card was answered by the switch.
    assert_eq!(access.shared.set_mode(PermissionMode::Auto), 1);
    let outcome = tokio::time::timeout(Duration::from_secs(5), running)
        .await
        .expect("runs without an answer from the person")
        .expect("tool call");
    assert!(matches!(outcome, CodeToolOutcome::Done(_)), "{outcome:?}");
    assert_eq!(
        memory.get("src/lib.rs").as_deref(),
        Some("pub fn add() -> i32 {\n    2\n}\n")
    );

    let (access, _, events) = setup(PermissionMode::Manual);
    let running = {
        let access = Arc::clone(&access);
        tokio::runtime::Handle::current().spawn(async move {
            access
                .call(
                    "wipe",
                    CodeToolRequest::Command {
                        command: "rm -rf ~".into(),
                        description: "fixture".into(),
                        timeout_secs: 5,
                        background: false,
                        workdir: String::new(),
                    },
                )
                .await
        })
    };
    let asking = next_call(&events).await;
    assert_eq!(asking.state, CallState::Asking);
    access.shared.set_mode(PermissionMode::Auto);
    let outcome = tokio::time::timeout(Duration::from_secs(5), running)
        .await
        .expect("settled without an answer from the person")
        .expect("tool call");
    assert!(
        matches!(&outcome, CodeToolOutcome::Refused(reason) if reason.starts_with("Not allowed:")),
        "{outcome:?}"
    );
}

/// A card Sovra cannot judge keeps waiting when another ask-first mode is picked,
/// because that mode would still ask. Auto never asks, so picking it answers the
/// card Allow; the step is checked once more before it runs.
#[test]
fn switching_to_auto_answers_a_card_sovra_cannot_judge() {
    let shared = Shared::new("s1", "/work/app", PermissionMode::Manual);
    let mut answer = shared.wait_for("unseen", None, None);
    assert_eq!(shared.set_mode(PermissionMode::AcceptEdits), 0);
    assert!(answer.try_recv().is_err(), "still waits for the person");
    assert_eq!(shared.set_mode(PermissionMode::Auto), 1);
    assert_eq!(answer.try_recv(), Ok(CodeAnswer::Allow));
}

#[tokio::test]
async fn read_file_loads_skill_body_and_subfiles_under_skill_permissions() {
    let (access, memory, _events) = setup(PermissionMode::Manual);
    memory.seed("scripts/check.sh", "echo ok\n");
    *access.skills.lock().unwrap_or_else(PoisonError::into_inner) =
        vec![sovra_core::code::skills::CodeSkill {
            id: "deploy".to_owned(),
            name: "Deploy".to_owned(),
            description: Some("Deploy the app".to_owned()),
            autoinvoke: None,
            path: "/skills/deploy/SKILL.md".to_owned(),
            content: "Step one\nStep two\n".to_owned(),
        }];
    let body = access
        .call(
            "skill-body",
            CodeToolRequest::Read {
                path: "skill://deploy".to_owned(),
                offset: 1,
                limit: 10,
            },
        )
        .await;
    assert!(
        matches!(&body, CodeToolOutcome::Done(text) if text.contains("1\tStep one") && text.contains("2\tStep two")),
        "{body:?}"
    );
    let subfile = access
        .call(
            "skill-subfile",
            CodeToolRequest::Read {
                path: "skill://deploy/scripts/check.sh".to_owned(),
                offset: 1,
                limit: 10,
            },
        )
        .await;
    assert!(
        matches!(&subfile, CodeToolOutcome::Done(text) if text.contains("echo ok")),
        "{subfile:?}"
    );
    let missing = access
        .call(
            "skill-missing",
            CodeToolRequest::Read {
                path: "skill://unknown".to_owned(),
                offset: 1,
                limit: 10,
            },
        )
        .await;
    assert!(matches!(missing, CodeToolOutcome::Failed(_)), "{missing:?}");

    access.shared.set_rules(
        vec![PermissionRule {
            effect: RuleEffect::Deny,
            target: RuleTarget::Tool {
                action: "skill".to_owned(),
                pattern: "deploy".to_owned(),
            },
        }],
        None,
    );
    let denied = access
        .call(
            "skill-denied",
            CodeToolRequest::Read {
                path: "skill://deploy".to_owned(),
                offset: 1,
                limit: 10,
            },
        )
        .await;
    assert!(matches!(denied, CodeToolOutcome::Refused(_)), "{denied:?}");
}
