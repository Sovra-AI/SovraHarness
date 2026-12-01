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
}

impl Memory {
    pub(in crate::code) fn seed(&self, path: &str, text: &str) {
        self.files
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(path.to_owned(), text.to_owned());
    }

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
        skills: Mutex::new(Vec::new()),
        skill_files: None,
        web: None,
        formatters: Arc::new(super::super::formatter::Formatters::new(
            sovra_core::code::FormatterConfig::default(),
        )),
        output: None,
        remote: None,
        memory: None,
        spawner: tokio::runtime::Handle::current(),
        in_background: Mutex::new(std::collections::HashSet::new()),
        agent: None,
        harness: Mutex::new(None),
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
    assert_eq!(shared.agent(), CodeAgent::Build);
    // Switching to Plan rebuilds the preset as the plan agent, keeping the project rules.
    shared.set_mode(PermissionMode::Plan);
    assert_eq!(shared.agent(), CodeAgent::Plan);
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
    ) -> Result<sovra_adk::WebFetchReply, String> {
        let page = |status, location: Option<&str>, body: &str| sovra_adk::WebFetchReply {
            status,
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
        web: Some(Arc::new(FakeWeb {
            redirect: redirect.to_owned(),
        })),
        formatters: Arc::new(super::super::formatter::Formatters::new(
            sovra_core::code::FormatterConfig::default(),
        )),
        output: None,
        remote: None,
        memory: None,
        spawner: tokio::runtime::Handle::current(),
        in_background: Mutex::new(std::collections::HashSet::new()),
        agent: None,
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
        Some(("build", "Build carefully.".to_owned()))
    );

    shared.set_mode(PermissionMode::Plan);
    assert_eq!(
        shared.decision(&fetch, context(PermissionMode::Plan)),
        Decision::Allow
    );
    assert_eq!(
        shared.agent_prompt(),
        Some(("plan", "Plan first.".to_owned()))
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
        web: None,
        formatters: Arc::new(super::super::formatter::Formatters::new(
            sovra_core::code::FormatterConfig::default(),
        )),
        output: None,
        remote: Some(Arc::new(FakeRemote)),
        memory: None,
        spawner: tokio::runtime::Handle::current(),
        in_background: Mutex::new(std::collections::HashSet::new()),
        agent: None,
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

fn child_of(access: &Access, agent: CodeAgent) -> Arc<Access> {
    Arc::new(Access {
        shared: Arc::clone(&access.shared),
        files: Arc::clone(&access.files),
        commands: None,
        events: access.events.clone(),
        serial: Arc::clone(&access.serial),
        skills: Mutex::new(Vec::new()),
        skill_files: None,
        web: None,
        formatters: Arc::clone(&access.formatters),
        output: None,
        remote: None,
        memory: None,
        agent: Some(agent),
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
