use std::sync::{Arc, Mutex, PoisonError};

use adk_core::{FinishReason, Llm, LlmRequest, LlmResponse, LlmResponseStream, Part};
use serde_json::{Value, json};
use sovra_core::AgentConfig;
use sovra_core::code::{
    CodeToolOutcome, CodeToolRequest, PermissionMode, ProjectAccess, ProjectInstruction, TodoStatus,
};

use super::{CodeDelta, CodeTurn, Kind, instruction, parse};
use crate::AdkHarness;

/// Replies with one scripted step per call, recording every request.
struct ScriptLlm {
    steps: Vec<Step>,
    requests: Mutex<Vec<String>>,
}

#[derive(Clone)]
enum Step {
    Call(&'static str, Value),
    Say(&'static str),
    /// Three events with nothing visible (tool-call arguments on the wire), then text.
    Quiet(&'static str),
    Fail(&'static str),
    /// The service says it is busy, before replying.
    Busy,
}

#[async_trait::async_trait]
impl Llm for ScriptLlm {
    fn name(&self) -> &'static str {
        "code-test"
    }

    async fn generate_content(
        &self,
        request: LlmRequest,
        _stream: bool,
    ) -> adk_core::Result<LlmResponseStream> {
        let call = {
            let mut requests = self.requests.lock().unwrap_or_else(PoisonError::into_inner);
            requests.push(format!(
                "{:?} {:?} tools={:?}",
                request.contents,
                request.config,
                request.tools.keys().collect::<Vec<_>>()
            ));
            requests.len() - 1
        };
        let mut items = Vec::new();
        let part = match self.steps.get(call).cloned().unwrap_or(Step::Say("Done.")) {
            Step::Call(name, args) => Part::FunctionCall {
                name: name.into(),
                args,
                id: Some(format!("call-{call}")),
                thought_signature: None,
            },
            Step::Say(text) => Part::Text { text: text.into() },
            Step::Quiet(text) => {
                for _ in 0..3 {
                    items.push(Ok(LlmResponse {
                        partial: true,
                        ..LlmResponse::default()
                    }));
                }
                Part::Text { text: text.into() }
            }
            Step::Fail(message) => return Err(adk_core::AdkError::model(message)),
            Step::Busy => {
                return Err(adk_core::AdkError::new(
                    adk_core::ErrorComponent::Model,
                    adk_core::ErrorCategory::RateLimited,
                    "test.busy",
                    "slow down",
                ));
            }
        };
        let response = LlmResponse {
            content: Some(adk_core::Content {
                role: "model".into(),
                parts: vec![part],
            }),
            finish_reason: Some(FinishReason::Stop),
            partial: false,
            turn_complete: true,
            ..LlmResponse::default()
        };
        items.push(Ok(response));
        Ok(Box::pin(futures::stream::iter(items)))
    }
}

#[path = "code_goal_tests.rs"]
mod goal;

#[tokio::test]
async fn a_stream_with_nothing_to_show_says_the_step_is_being_prepared() {
    let (_, _, deltas, reply) = run(
        vec![Step::Quiet("Done.")],
        &[turn("hello", PermissionMode::Auto)],
    )
    .await;
    assert_eq!(reply, "Done.");
    // Three quiet events inside a second are one heartbeat, before the text.
    assert_eq!(
        deltas,
        vec![CodeDelta::Preparing, CodeDelta::Text("Done.".into())]
    );
}

/// A model whose stream yields its text only after a silence (tool-call arguments on
/// the wire look exactly like this to the session).
#[derive(Debug)]
struct SlowLlm(std::time::Duration);

#[async_trait::async_trait]
impl Llm for SlowLlm {
    fn name(&self) -> &'static str {
        "slow"
    }

    async fn generate_content(
        &self,
        _request: LlmRequest,
        _stream: bool,
    ) -> adk_core::Result<LlmResponseStream> {
        let silence = self.0;
        Ok(Box::pin(futures::stream::once(async move {
            tokio::time::sleep(silence).await;
            Ok(LlmResponse {
                content: Some(adk_core::Content {
                    role: "model".into(),
                    parts: vec![Part::Text {
                        text: "Done.".into(),
                    }],
                }),
                finish_reason: Some(FinishReason::Stop),
                partial: false,
                turn_complete: true,
                ..LlmResponse::default()
            })
        })))
    }
}

fn real_timer() -> crate::code_retry::RetryHooks {
    crate::code_retry::RetryHooks {
        sleep: Arc::new(|delay| Box::pin(tokio::time::sleep(delay))),
        on_retry: Arc::new(|_, _: &str| {}),
    }
}

#[tokio::test]
async fn a_silent_stream_says_the_step_is_being_prepared_once_a_second() {
    let harness = AdkHarness::with_llm_and_tools(
        &AgentConfig::default(),
        Arc::new(SlowLlm(std::time::Duration::from_millis(2300))) as Arc<dyn Llm>,
        vec![],
    )
    .expect("harness");
    let access = Arc::new(FakeAccess::default());
    let helper = harness
        .code_helper("code-slow", Arc::clone(&access) as Arc<dyn ProjectAccess>)
        .with_retries(real_timer())
        .with_stall(std::time::Duration::from_secs(30));
    let (tx, rx) = async_channel::unbounded();
    let reply = helper
        .run_turn(&turn("hello", PermissionMode::Auto), &tx)
        .await
        .expect("turn");
    drop(tx);
    let mut deltas = Vec::new();
    while let Ok(delta) = rx.recv().await {
        deltas.push(delta);
    }
    assert_eq!(reply, "Done.");
    // Two seconds of silence are two heartbeats, then the text.
    assert_eq!(
        deltas,
        vec![
            CodeDelta::Preparing,
            CodeDelta::Preparing,
            CodeDelta::Text("Done.".into())
        ]
    );
}

/// A model whose stream never yields: the request went out and nothing came back.
#[derive(Debug)]
struct SilentLlm;

#[async_trait::async_trait]
impl Llm for SilentLlm {
    fn name(&self) -> &'static str {
        "silent"
    }

    async fn generate_content(
        &self,
        _request: LlmRequest,
        _stream: bool,
    ) -> adk_core::Result<LlmResponseStream> {
        Ok(Box::pin(futures::stream::pending()))
    }
}

#[tokio::test]
async fn a_model_that_goes_quiet_is_given_up_with_a_plain_error() {
    let harness = AdkHarness::with_llm_and_tools(
        &AgentConfig::default(),
        Arc::new(SilentLlm) as Arc<dyn Llm>,
        vec![],
    )
    .expect("harness");
    let access = Arc::new(FakeAccess::default());
    // The runtime's timer stands in for the bound; tests use a real short sleep.
    let helper = harness
        .code_helper("code-quiet", Arc::clone(&access) as Arc<dyn ProjectAccess>)
        .with_retries(real_timer())
        .with_stall(std::time::Duration::from_millis(50));
    let (tx, _rx) = async_channel::unbounded();
    let error = helper
        .run_turn(&turn("hello", PermissionMode::Auto), &tx)
        .await
        .expect_err("a quiet model is an error, not a hang");
    assert_eq!(
        error,
        sovra_core::models::waiting::step_backstop_message(std::time::Duration::from_millis(50))
    );
}

#[derive(Debug, Default)]
struct FakeAccess {
    calls: Mutex<Vec<(String, CodeToolRequest)>>,
    /// Items the helper's plan still has open.
    plan_open: usize,
    /// How long every call takes (a long command, an unanswered approval card).
    takes: Option<std::time::Duration>,
    /// What the developer typed while the helper worked, handed over once.
    steering: Mutex<Vec<String>>,
}

#[async_trait::async_trait]
impl ProjectAccess for FakeAccess {
    fn root(&self) -> &'static str {
        "/work/app"
    }

    fn plan_open(&self) -> usize {
        self.plan_open
    }

    fn take_steering(&self) -> Vec<String> {
        std::mem::take(&mut *self.steering.lock().unwrap_or_else(PoisonError::into_inner))
    }

    async fn call(&self, call_id: &str, request: CodeToolRequest) -> CodeToolOutcome {
        if let Some(takes) = self.takes {
            tokio::time::sleep(takes).await;
        }
        let outcome = match &request {
            CodeToolRequest::Read { .. } => CodeToolOutcome::Done("1\tpub fn add() {}".into()),
            CodeToolRequest::Command { .. } => CodeToolOutcome::Declined,
            _ => CodeToolOutcome::Done("ok".into()),
        };
        self.calls
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push((call_id.to_owned(), request));
        outcome
    }
}

fn turn(prompt: &str, mode: PermissionMode) -> CodeTurn {
    CodeTurn {
        goal: None,
        remote_tools: Vec::new(),
        agents: None,
        max_steps: None,
        tools_off: false,
        images: Vec::new(),
        prompt: prompt.to_owned(),
        mode,
        instructions: vec![ProjectInstruction {
            path: "AGENTS.md".into(),
            text: "Run `just test` before finishing.".into(),
        }],
        search: None,
        device: None,
        language: None,
        skills: None,
    }
}

async fn run(
    steps: Vec<Step>,
    turns: &[CodeTurn],
) -> (Arc<ScriptLlm>, Arc<FakeAccess>, Vec<CodeDelta>, String) {
    run_with(steps, turns, FakeAccess::default()).await
}

async fn run_with(
    steps: Vec<Step>,
    turns: &[CodeTurn],
    access: FakeAccess,
) -> (Arc<ScriptLlm>, Arc<FakeAccess>, Vec<CodeDelta>, String) {
    let llm = Arc::new(ScriptLlm {
        steps,
        requests: Mutex::new(Vec::new()),
    });
    let harness = AdkHarness::with_llm_and_tools(
        &AgentConfig::default(),
        Arc::clone(&llm) as Arc<dyn Llm>,
        vec![],
    )
    .expect("harness");
    let access = Arc::new(access);
    let helper = harness.code_helper("code-1", Arc::clone(&access) as Arc<dyn ProjectAccess>);
    let (tx, rx) = async_channel::unbounded();
    let mut reply = String::new();
    for turn in turns {
        reply = helper.run_turn(turn, &tx).await.expect("turn");
    }
    drop(tx);
    let mut deltas = Vec::new();
    while let Ok(delta) = rx.recv().await {
        deltas.push(delta);
    }
    (llm, access, deltas, reply)
}

#[tokio::test]
async fn a_turn_reads_edits_and_reports_through_project_access() {
    let steps = vec![
        Step::Call("read_file", json!({ "path": "src/lib.rs" })),
        Step::Call(
            "edit_file",
            json!({ "path": "src/lib.rs", "old_string": "pub fn add() {}", "new_string": "pub fn add(a: i32) -> i32 { a }" }),
        ),
        Step::Call(
            "run_command",
            json!({ "command": "cargo test", "description": "Run the tests" }),
        ),
        Step::Say("Changed `add` in src/lib.rs:1; the test run was declined."),
    ];
    let (llm, access, deltas, reply) = run(
        steps,
        &[turn("Make add take a number", PermissionMode::Manual)],
    )
    .await;

    let calls = access.calls.lock().unwrap_or_else(PoisonError::into_inner);
    let requests: Vec<&CodeToolRequest> = calls.iter().map(|(_, request)| request).collect();
    assert!(
        matches!(requests[0], CodeToolRequest::Read { path, offset: 1, .. } if path == "src/lib.rs")
    );
    assert!(
        matches!(requests[1], CodeToolRequest::Edit { old, replace_all: false, .. } if old == "pub fn add() {}")
    );
    assert!(matches!(
        requests[2],
        CodeToolRequest::Command {
            timeout_secs: 120,
            ..
        }
    ));
    assert_eq!(calls[0].0, "call-0");

    // The model saw the declined result and was told not to retry.
    let requests = llm.requests.lock().unwrap_or_else(PoisonError::into_inner);
    assert!(requests[3].contains("declined"));
    assert_eq!(
        reply,
        "Changed `add` in src/lib.rs:1; the test run was declined."
    );
    assert!(deltas.contains(&CodeDelta::Text(reply)));
}

#[tokio::test]
async fn a_message_typed_during_a_tool_call_reaches_the_next_model_call() {
    let access = FakeAccess {
        steering: Mutex::new(vec!["Use tabs, not spaces.".into()]),
        ..FakeAccess::default()
    };
    let (llm, _, _, reply) = run_with(
        vec![
            Step::Call("read_file", json!({ "path": "src/lib.rs" })),
            Step::Say("Switched to tabs."),
        ],
        &[turn("Tidy src/lib.rs", PermissionMode::Manual)],
        access,
    )
    .await;
    let requests = llm.requests.lock().unwrap_or_else(PoisonError::into_inner);
    // It rode on the read's result: no extra model call, and it stays in history.
    assert_eq!(requests.len(), 2, "{requests:?}");
    assert!(requests[1].contains("developer_message"));
    assert!(requests[1].contains("Use tabs, not spaces."));
    assert_eq!(reply, "Switched to tabs.");
}

#[tokio::test]
async fn a_message_typed_during_the_last_step_continues_the_turn() {
    let access = FakeAccess {
        steering: Mutex::new(vec!["Also add a README.".into()]),
        ..FakeAccess::default()
    };
    let (llm, _, _, reply) = run_with(
        vec![Step::Say("Tidied it."), Step::Say("Added the README.")],
        &[turn("Tidy src/lib.rs", PermissionMode::Manual)],
        access,
    )
    .await;
    let requests = llm.requests.lock().unwrap_or_else(PoisonError::into_inner);
    assert_eq!(requests.len(), 2, "{requests:?}");
    assert!(!requests[0].contains("Also add a README."));
    assert!(requests[1].contains("Also add a README."));
    assert_eq!(reply, "Added the README.");
}

#[tokio::test]
async fn every_web_alias_reaches_project_access_instead_of_calling_network_directly() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let network_calls = Arc::new(AtomicUsize::new(0));
    let searches = Arc::clone(&network_calls);
    let pages = Arc::clone(&network_calls);
    let search = crate::SearchClient::from_fn(move |_| {
        searches.fetch_add(1, Ordering::Relaxed);
        async { Ok("{\"results\":[]}".into()) }
    })
    .with_page_reader(move |_| {
        pages.fetch_add(1, Ordering::Relaxed);
        async { Err("network must be reached through project access".into()) }
    });
    let request = CodeTurn {
        search: Some(search),
        ..turn("Look up Rust documentation", PermissionMode::Manual)
    };
    let (_, access, _, _) = run(
        vec![
            Step::Call("web_search", json!({"queries":["Rust documentation"]})),
            Step::Call("read_web_page", json!({"url":"https://docs.rs/"})),
            Step::Call("webfetch", json!({"url":"https://docs.rs/"})),
            Step::Say("Done."),
        ],
        &[request],
    )
    .await;
    assert_eq!(
        network_calls.load(Ordering::Relaxed),
        0,
        "the runtime permission boundary must own every network call"
    );
    assert_eq!(
        access.calls.lock().unwrap().len(),
        3,
        "all aliases must be authorized and recorded"
    );
}

#[tokio::test]
async fn serialized_history_restores_messages_and_tool_results_in_a_new_helper() {
    let first = Arc::new(ScriptLlm {
        steps: vec![
            Step::Call("read_file", json!({"path":"src/lib.rs"})),
            Step::Say("Saved first response."),
        ],
        requests: Mutex::new(Vec::new()),
    });
    let harness =
        AdkHarness::with_llm_and_tools(&AgentConfig::default(), first, Vec::new()).unwrap();
    let helper = harness.code_helper("old-session", Arc::new(FakeAccess::default()));
    let (deltas, _) = async_channel::unbounded();
    helper
        .run_turn(
            &turn("Keep this first request", PermissionMode::Manual),
            &deltas,
        )
        .await
        .unwrap();
    let bytes = serde_json::to_vec(&helper.history().await.unwrap()).unwrap();
    drop(helper);
    let second = Arc::new(ScriptLlm {
        steps: vec![Step::Say("Restored.")],
        requests: Mutex::new(Vec::new()),
    });
    let harness =
        AdkHarness::with_llm_and_tools(&AgentConfig::default(), second.clone(), Vec::new())
            .unwrap();
    let restored = harness
        .code_helper("new-session", Arc::new(FakeAccess::default()))
        .with_history(serde_json::from_slice(&bytes).unwrap())
        .await
        .unwrap();
    restored
        .run_turn(
            &turn("Continue after restart", PermissionMode::Manual),
            &deltas,
        )
        .await
        .unwrap();
    let requests = second.requests.lock().unwrap();
    assert!(requests[0].contains("Keep this first request"));
    assert!(requests[0].contains("Saved first response."));
    assert!(requests[0].contains("pub fn add() {}"));
    assert!(requests[0].contains("Continue after restart"));
}

#[tokio::test]
async fn serialized_history_rejects_future_versions_without_replacing_the_helper() {
    let llm = Arc::new(ScriptLlm {
        steps: Vec::new(),
        requests: Mutex::new(Vec::new()),
    });
    let harness = AdkHarness::with_llm_and_tools(&AgentConfig::default(), llm, Vec::new()).unwrap();
    let helper = harness.code_helper("history-version", Arc::new(FakeAccess::default()));
    let mut value = serde_json::to_value(helper.history().await.unwrap()).unwrap();
    value["version"] = json!(999);
    assert!(
        helper
            .with_history(serde_json::from_value(value).unwrap())
            .await
            .is_err()
    );
}

#[tokio::test]
async fn rewind_restores_the_original_generation_and_drops_later_tool_results() {
    let llm = Arc::new(ScriptLlm {
        steps: vec![
            Step::Say("Keep this reply"),
            Step::Call("read_file", json!({"path":"src/lib.rs"})),
            Step::Say("Discard this reply"),
            Step::Say(
                "## Objective\n- Discard this compaction summary\n\n## Next Move\n1. Continue",
            ),
            Step::Say("Fresh continuation"),
        ],
        requests: Mutex::new(Vec::new()),
    });
    let harness =
        AdkHarness::with_llm_and_tools(&AgentConfig::default(), llm.clone(), Vec::new()).unwrap();
    let helper = harness.code_helper("rewind", Arc::new(FakeAccess::default()));
    let (deltas, _) = async_channel::unbounded();
    helper
        .run_turn(&turn("Keep this request", PermissionMode::Manual), &deltas)
        .await
        .unwrap();
    let mark = helper.history().await.unwrap().mark();
    helper
        .run_turn(
            &turn("Discard this request", PermissionMode::Manual),
            &deltas,
        )
        .await
        .unwrap();
    helper.compact().await.unwrap();
    let original = helper.history().await.unwrap();
    let mark = serde_json::from_slice(&serde_json::to_vec(&mark).unwrap()).unwrap();
    let rewound = original.rewound(&mark).unwrap();
    let helper = helper.with_history(rewound).await.unwrap();
    helper
        .run_turn(
            &turn("Continue after rewind", PermissionMode::Manual),
            &deltas,
        )
        .await
        .unwrap();
    let requests = llm.requests.lock().unwrap();
    let last = requests.last().unwrap();
    assert!(
        last.contains("Keep this request") && last.contains("Keep this reply"),
        "{last}"
    );
    assert!(
        !last.contains("Discard") && !last.contains("pub fn add"),
        "{last}"
    );
    assert!(last.contains("Continue after rewind"));
    assert!(
        serde_json::to_string(&original)
            .unwrap()
            .contains("Discard this reply")
    );
}

#[tokio::test]
async fn changing_models_keeps_prior_messages_and_tool_results() {
    let first = Arc::new(ScriptLlm {
        steps: vec![
            Step::Call("read_file", json!({"path":"src/lib.rs"})),
            Step::Say("First model response."),
        ],
        requests: Mutex::new(Vec::new()),
    });
    let second = Arc::new(ScriptLlm {
        steps: vec![Step::Say("Second model response.")],
        requests: Mutex::new(Vec::new()),
    });
    let access = Arc::new(FakeAccess::default());
    let harness =
        AdkHarness::with_llm_and_tools(&AgentConfig::default(), first, Vec::new()).unwrap();
    let helper = harness.code_helper("switch-model", access);
    let (deltas, _) = async_channel::unbounded();
    helper
        .run_turn(
            &turn("Remember the first request", PermissionMode::Manual),
            &deltas,
        )
        .await
        .unwrap();
    let switched = helper.with_harness(
        AdkHarness::with_llm_and_tools(&AgentConfig::default(), second.clone(), Vec::new())
            .unwrap(),
    );
    switched
        .run_turn(
            &turn("Use a different model now", PermissionMode::Manual),
            &deltas,
        )
        .await
        .unwrap();
    let requests = second.requests.lock().unwrap();
    assert!(requests[0].contains("Remember the first request"));
    assert!(requests[0].contains("First model response."));
    assert!(requests[0].contains("pub fn add() {}"));
    assert!(requests[0].contains("Use a different model now"));
}

#[tokio::test]
async fn follow_up_turns_remember_the_conversation() {
    let steps = vec![Step::Say("Added it."), Step::Say("Tests added.")];
    let (llm, _, _, reply) = run(
        steps,
        &[
            turn("Add a parser", PermissionMode::AcceptEdits),
            turn("Now add tests", PermissionMode::AcceptEdits),
        ],
    )
    .await;
    assert_eq!(reply, "Tests added.");
    let requests = llm.requests.lock().unwrap_or_else(PoisonError::into_inner);
    assert!(requests[1].contains("Add a parser"));
    assert!(requests[1].contains("Added it."));
}

#[test]
fn the_instruction_carries_the_guide_mode_and_project_rules() {
    let text = instruction("/work/app", &turn("x", PermissionMode::Plan));
    assert!(text.contains("Project folder: /work/app"));
    assert!(text.contains("Permission mode: Plan"));
    assert!(text.contains("git init"));
    assert!(text.contains("## AGENTS.md\n\nRun `just test` before finishing."));
    assert!(text.contains("can't grant permissions"));
    let bare = CodeTurn {
        instructions: Vec::new(),
        ..turn("x", PermissionMode::Manual)
    };
    assert!(!instruction("/work/app", &bare).contains("Project instructions"));
}

#[test]
fn oversized_project_instructions_are_cut() {
    let huge = CodeTurn {
        instructions: vec![
            ProjectInstruction {
                path: "AGENTS.md".into(),
                text: "a".repeat(super::MAX_INSTRUCTION_CHARS + 10),
            },
            ProjectInstruction {
                path: "sub/CLAUDE.md".into(),
                text: "never shown".into(),
            },
        ],
        search: None,
        device: None,
        language: None,
        ..turn("x", PermissionMode::Manual)
    };
    let text = instruction("/work/app", &huge);
    assert!(text.contains("were cut here"));
    assert!(!text.contains("never shown"));
}

#[test]
fn search_and_find_options_parse_like_opencode() {
    assert_eq!(
        parse(
            Kind::Search,
            &json!({ "pattern": "a.b", "path": "src/lib.rs", "literal": true, "caseSensitive": false })
        ),
        Ok(CodeToolRequest::Grep {
            pattern: "a.b".into(),
            path: "src/lib.rs".into(),
            include: None,
            literal: true,
            case_sensitive: false,
            limit: sovra_core::code::DEFAULT_SEARCH_LIMIT,
        })
    );
    assert!(matches!(
        parse(Kind::Search, &json!({ "pattern": "x" })),
        Ok(CodeToolRequest::Grep {
            literal: false,
            case_sensitive: true,
            ..
        })
    ));
    assert!(matches!(
        parse(Kind::Find, &json!({ "pattern": "*.yml", "path": ".github", "hidden": true })),
        Ok(CodeToolRequest::Glob { path, hidden: true, .. }) if path == ".github"
    ));
}

#[test]
fn a_picture_is_described_to_a_model_that_cannot_see_pictures() {
    use sovra_core::code::MediaImage;
    let picture = CodeToolOutcome::Media {
        text: "Image read successfully".into(),
        images: vec![MediaImage {
            mime_type: "image/png".into(),
            data: vec![0x89, b'P', b'N', b'G'],
        }],
    };
    assert_eq!(super::without_pictures(picture.clone(), true), picture);
    let CodeToolOutcome::Done(told) = super::without_pictures(picture.clone(), false) else {
        panic!("described instead");
    };
    assert!(told.contains("can't see pictures"));
    // What the model receives: the picture rides as inline data the harness lifts out.
    let report = picture.report_for_model();
    assert_eq!(report["inline_data"][0]["mime_type"], "image/png");
    let lifted = adk_core::FunctionResponseData::from_tool_result("read_file", report);
    assert_eq!(lifted.inline_data[0].data, vec![0x89, b'P', b'N', b'G']);
}

#[test]
fn patch_arguments_parse_like_opencode() {
    let request = parse(
        Kind::Patch,
        &json!({ "patchText": "*** Begin Patch\n*** Delete File: a.txt\n*** End Patch" }),
    )
    .expect("patch");
    assert_eq!(
        request,
        CodeToolRequest::Patch {
            hunks: vec![sovra_core::code::patch::Hunk::Delete {
                path: "a.txt".into()
            }]
        }
    );
    assert_eq!(
        parse(Kind::Patch, &json!({})),
        Err("patchText is required".into())
    );
    assert_eq!(
        parse(
            Kind::Patch,
            &json!({ "patchText": "*** Begin Patch\n*** End Patch" })
        ),
        Err("patch rejected: empty patch".into())
    );
    assert!(
        parse(Kind::Patch, &json!({ "patchText": "nonsense" }))
            .unwrap_err()
            .starts_with("patch verification failed: The first line")
    );
}

#[test]
fn arguments_parse_with_defaults_and_bounds() {
    let read = parse(Kind::Read, &json!({ "path": "a.rs", "limit": 999_999 })).expect("read");
    assert_eq!(
        read,
        CodeToolRequest::Read {
            path: "a.rs".into(),
            offset: 1,
            limit: sovra_core::code::DEFAULT_READ_LINES
        }
    );
    assert_eq!(
        parse(Kind::List, &json!({})),
        Ok(CodeToolRequest::List {
            path: String::new()
        })
    );
    assert!(parse(Kind::Read, &json!({ "path": "  " })).is_err());
    assert!(parse(Kind::Edit, &json!({ "path": "a", "new_string": "b" })).is_err());
    let edit = parse(
        Kind::Edit,
        &json!({ "path": "a", "old_string": "  x\n", "new_string": "  y\n" }),
    )
    .expect("edit");
    assert!(matches!(edit, CodeToolRequest::Edit { old, .. } if old == "  x\n"));
    let run = parse(
        Kind::Run,
        &json!({ "command": "sleep 1", "description": "", "timeout_seconds": 99_999 }),
    )
    .expect("run");
    assert!(
        matches!(run, CodeToolRequest::Command { timeout_secs, .. } if timeout_secs == sovra_core::terminal::MAX_TIMEOUT_SECS)
    );
    let background = parse(
        Kind::Run,
        &json!({ "command": "npm run dev", "description": "Dev server", "background": true }),
    )
    .expect("run");
    assert!(matches!(
        background,
        CodeToolRequest::Command {
            background: true,
            ..
        }
    ));
    let in_folder = parse(
        Kind::Run,
        &json!({ "command": "npm test", "description": "Tests", "workdir": " apps/web " }),
    )
    .expect("run");
    assert!(matches!(
        in_folder,
        CodeToolRequest::Command { ref workdir, .. } if workdir == "apps/web"
    ));
    let grep = parse(Kind::Search, &json!({ "pattern": "fn", "include": " " })).expect("grep");
    assert!(matches!(grep, CodeToolRequest::Grep { include: None, .. }));
    let todos = parse(
        Kind::Todos,
        &json!({ "todos": [{ "content": "Write tests", "status": "in_progress" }] }),
    )
    .expect("todos");
    assert!(
        matches!(todos, CodeToolRequest::Todo { items } if items[0].status == TodoStatus::InProgress)
    );
    assert!(
        parse(
            Kind::Todos,
            &json!({ "todos": [{ "content": "x", "status": "done" }] })
        )
        .is_err()
    );
}

#[test]
fn the_guide_covers_boards_and_web_lookups() {
    let text = instruction("/work/app", &turn("x", PermissionMode::Manual));
    assert!(text.contains("BeagleBone Black"));
    assert!(text.contains("/proc/device-tree/model"));
    assert!(text.contains("web_search"));
}

#[test]
fn the_target_device_reaches_every_turn() {
    let with_board = CodeTurn {
        device: Some("This project runs on a BeagleBone Black.".into()),
        ..turn("x", PermissionMode::Manual)
    };
    assert!(
        instruction("/work/app", &with_board)
            .contains("Target device: This project runs on a BeagleBone Black.")
    );
}

#[test]
fn fetch_and_skill_arguments_parse_like_opencode() {
    let fetch = parse(
        Kind::Fetch,
        &json!({ "url": "https://docs.rs/serde#derive", "format": "text", "timeout": 120 }),
    )
    .expect("fetch");
    let CodeToolRequest::WebFetch(request) = fetch else {
        panic!("{fetch:?}");
    };
    assert_eq!(request.url, "https://docs.rs/serde");
    assert_eq!(
        request.format,
        sovra_core::code::webfetch::FetchFormat::Text
    );
    assert_eq!(
        request.timeout,
        std::time::Duration::from_secs(sovra_core::code::webfetch::MAX_FETCH_TIMEOUT_SECS)
    );
    assert!(parse(Kind::Fetch, &json!({ "url": "file:///etc/passwd" })).is_err());
    assert!(
        parse(
            Kind::Fetch,
            &json!({ "url": "https://a.b", "format": "pdf" })
        )
        .is_err()
    );
    assert_eq!(
        parse(Kind::Skill, &json!({ "id": " release " })),
        Ok(CodeToolRequest::Skill {
            id: "release".to_owned()
        })
    );
    assert!(parse(Kind::Skill, &json!({})).is_err());
}

#[test]
fn listed_skills_reach_the_instruction() {
    let with_skills = CodeTurn {
        skills: Some("Skills provide specialized instructions\n<available_skills>…".to_owned()),
        ..turn("x", PermissionMode::Manual)
    };
    assert!(instruction("/work/app", &with_skills).contains("<available_skills>"));
    assert!(
        !instruction("/work/app", &turn("x", PermissionMode::Manual)).contains("available_skills")
    );
}

#[test]
fn question_arguments_parse_like_opencode() {
    let parsed = parse(
        Kind::Question,
        &json!({ "questions": [{
            "question": "Which database?",
            "header": "Database",
            "options": [{ "label": "SQLite (Recommended)", "description": "No server" }],
            "multiple": true
        }] }),
    )
    .expect("question");
    let CodeToolRequest::Question { questions } = parsed else {
        panic!("{parsed:?}");
    };
    assert_eq!(questions[0].header, "Database");
    assert!(questions[0].multiple);
    assert_eq!(questions[0].options[0].label, "SQLite (Recommended)");
    assert!(
        parse(
            Kind::Question,
            &json!({ "questions": [{ "question": "x" }] })
        )
        .is_err()
    );
    assert!(parse(Kind::Question, &json!({})).is_err());
}

#[test]
fn page_timeouts_accept_fractions_and_reject_invalid_values() {
    for timeout in [json!(0), json!(-1), json!(121), json!("1")] {
        assert!(
            parse(
                Kind::Fetch,
                &json!({"url":"https://example.com/","timeout":timeout})
            )
            .is_err()
        );
    }
    let request = parse(
        Kind::Fetch,
        &json!({"url":"https://example.com/","timeout":0.125}),
    )
    .unwrap();
    assert!(
        matches!(request, CodeToolRequest::WebFetch(fetch) if fetch.timeout == std::time::Duration::from_millis(125))
    );
}

#[test]
fn subagent_arguments_parse_and_only_the_top_helper_gets_the_tool() {
    let task = parse(
        Kind::Subagent,
        &json!({ "agent": "explore", "description": "Find the router", "prompt": "Find where routes are defined." }),
    )
    .expect("task");
    assert!(matches!(task, CodeToolRequest::Subagent(request) if request.agent == "explore"));
    assert!(
        parse(
            Kind::Subagent,
            &json!({ "agent": "build", "description": "x", "prompt": "y" })
        )
        .is_err()
    );

    // FakeAccess keeps the default: no subagents, so the tool isn't offered.
    let access: Arc<dyn ProjectAccess> = Arc::new(FakeAccess::default());
    assert!(
        !super::tools(&access, true)
            .iter()
            .any(|tool| tool.name() == "subagent")
    );
}

#[tokio::test]
async fn a_session_is_named_from_its_first_request() {
    let llm = Arc::new(ScriptLlm {
        steps: vec![Step::Say("  Title: \"Garden site opening hours.\"")],
        requests: Mutex::new(Vec::new()),
    });
    let harness = AdkHarness::with_llm_and_tools(
        &AgentConfig::default(),
        Arc::clone(&llm) as Arc<dyn Llm>,
        vec![],
    )
    .expect("harness");
    let helper = harness.code_helper(
        "code-9",
        Arc::new(FakeAccess::default()) as Arc<dyn ProjectAccess>,
    );
    assert_eq!(
        helper
            .name_session("make the opening hours easier to read")
            .await,
        Some("Garden site opening hours".to_owned())
    );
    let requests = llm.requests.lock().unwrap_or_else(PoisonError::into_inner);
    assert!(
        requests[0].contains("<message>\\nmake the opening hours easier to read\\n</message>"),
        "{}",
        requests[0]
    );
}

#[tokio::test]
async fn compacting_summarises_and_the_next_turn_starts_from_the_summary() {
    let llm = Arc::new(ScriptLlm {
        steps: vec![
            Step::Say("Fixed the build in src/lib.rs."),
            Step::Say("## Objective\n- Keep the build green\n\n## Next Move\n1. Add tests"),
            Step::Say("Tests added."),
        ],
        requests: Mutex::new(Vec::new()),
    });
    let harness = AdkHarness::with_llm_and_tools(
        &AgentConfig::default(),
        Arc::clone(&llm) as Arc<dyn Llm>,
        vec![],
    )
    .expect("harness");
    let helper = harness.code_helper(
        "code-5",
        Arc::new(FakeAccess::default()) as Arc<dyn ProjectAccess>,
    );
    let (tx, _rx) = async_channel::unbounded();
    helper
        .run_turn(
            &turn("First request: fix the build", PermissionMode::Manual),
            &tx,
        )
        .await
        .expect("turn");
    assert!(!helper.take_compacted_notice());
    helper.compact().await.expect("compacted");
    assert!(helper.take_compacted_notice());
    assert!(!helper.take_compacted_notice(), "the notice is taken once");
    // A completed summary advances the generation before the next conversation
    // is created. That in-between state must survive a restart too.
    let saved = helper.history().await.expect("save completed compaction");
    let bytes = serde_json::to_vec(&saved).expect("encode compaction");
    drop(helper);
    let helper = harness
        .code_helper("restored-summary", Arc::new(FakeAccess::default()))
        .with_history(serde_json::from_slice(&bytes).expect("decode compaction"))
        .await
        .expect("restore completed compaction");
    let reply = helper
        .run_turn(&turn("Now add tests", PermissionMode::Manual), &tx)
        .await
        .expect("turn");
    assert_eq!(reply, "Tests added.");

    let requests = llm.requests.lock().unwrap_or_else(PoisonError::into_inner);
    // The summary call read the conversation and OpenCode's instruction.
    assert!(
        requests[1].contains("User: First request: fix the build"),
        "{}",
        requests[1]
    );
    assert!(requests[1].contains("You MUST summarize the conversation above"));
    // The next turn is a fresh conversation that starts from the summary.
    assert!(requests[2].contains("summarised to save space"));
    assert!(requests[2].contains("Keep the build green"));
    assert!(!requests[2].contains("Fixed the build in src/lib.rs."));
}

#[tokio::test]
async fn a_summary_without_the_template_changes_nothing() {
    let llm = Arc::new(ScriptLlm {
        steps: vec![Step::Say("Done."), Step::Say("Sure! Here's what happened.")],
        requests: Mutex::new(Vec::new()),
    });
    let harness = AdkHarness::with_llm_and_tools(
        &AgentConfig::default(),
        Arc::clone(&llm) as Arc<dyn Llm>,
        vec![],
    )
    .expect("harness");
    let helper = harness.code_helper(
        "code-6",
        Arc::new(FakeAccess::default()) as Arc<dyn ProjectAccess>,
    );
    let (tx, _rx) = async_channel::unbounded();
    helper
        .run_turn(&turn("Do a thing", PermissionMode::Manual), &tx)
        .await
        .expect("turn");
    assert!(helper.compact().await.is_err());
    assert!(!helper.take_compacted_notice());
    assert!(
        !helper.needs_compaction(),
        "no usage reported, so nothing to compact"
    );
}

#[test]
fn an_empty_reply_is_nudged_a_bounded_number_of_times() {
    use super::{CONTINUE_NUDGES, should_nudge};
    assert!(should_nudge("", 0, 0));
    assert!(should_nudge("  \n", 0, CONTINUE_NUDGES - 1));
    assert!(!should_nudge("", 0, CONTINUE_NUDGES));
    assert!(!should_nudge("Done: wrote App.tsx.", 0, 0));
    // Narrating the next step and stopping, with plan items open, is a stall too.
    assert!(should_nudge("I'm going to write styles.css now.", 4, 0));
    assert!(!should_nudge("All done.", 0, 0));
}

/// Runs one turn with a 60 ms stall bound, the given access, and waits capped at
/// 250 ms (so a retry pause outlasts the bound without slowing the test).
async fn run_with_short_stall(
    steps: Vec<Step>,
    access: FakeAccess,
    mode: PermissionMode,
) -> (Result<String, String>, Vec<CodeDelta>) {
    let llm = Arc::new(ScriptLlm {
        steps,
        requests: Mutex::new(Vec::new()),
    });
    let harness =
        AdkHarness::with_llm_and_tools(&AgentConfig::default(), llm as Arc<dyn Llm>, vec![])
            .expect("harness");
    let hooks = crate::code_retry::RetryHooks {
        sleep: Arc::new(|delay| {
            Box::pin(tokio::time::sleep(
                delay.min(std::time::Duration::from_millis(250)),
            ))
        }),
        on_retry: Arc::new(|_, _: &str| {}),
    };
    let helper = harness
        .code_helper("code-waits", Arc::new(access) as Arc<dyn ProjectAccess>)
        .with_retries(hooks)
        .with_stall(std::time::Duration::from_millis(60));
    let (tx, rx) = async_channel::unbounded();
    let outcome = helper.run_turn(&turn("go", mode), &tx).await;
    drop(tx);
    let mut deltas = Vec::new();
    while let Ok(delta) = rx.recv().await {
        deltas.push(delta);
    }
    (outcome, deltas)
}

/// Regression: the stall bound counted any silence, so a command, approval card,
/// question or subagent that took longer than the bound ended the turn with "The
/// model stopped answering".
#[tokio::test]
async fn a_tool_that_outlasts_the_stall_bound_does_not_end_the_turn() {
    let access = FakeAccess {
        takes: Some(std::time::Duration::from_millis(400)),
        ..FakeAccess::default()
    };
    let (outcome, deltas) = run_with_short_stall(
        vec![
            Step::Call(
                "run_command",
                json!({ "command": "cargo build", "description": "Build" }),
            ),
            Step::Say("Built."),
        ],
        access,
        PermissionMode::Auto,
    )
    .await;
    assert_eq!(outcome.as_deref(), Ok("Built."));
    // One heartbeat follows the tool's result (the model is then preparing its
    // next step); none tick while the tool itself runs.
    let preparing = deltas
        .iter()
        .filter(|delta| **delta == CodeDelta::Preparing)
        .count();
    assert!(
        preparing <= 1,
        "a running tool is not the model preparing a step: {deltas:?}"
    );
}

/// Regression: the wait before a retry was counted as a silent model too.
#[tokio::test]
async fn a_retry_wait_that_outlasts_the_stall_bound_does_not_end_the_turn() {
    let (outcome, _) = run_with_short_stall(
        vec![Step::Busy, Step::Busy, Step::Say("Here.")],
        FakeAccess::default(),
        PermissionMode::Auto,
    )
    .await;
    assert_eq!(outcome.as_deref(), Ok("Here."));
}

fn nudges(deltas: &[CodeDelta]) -> usize {
    deltas
        .iter()
        .filter(|delta| matches!(delta, CodeDelta::Nudged { .. }))
        .count()
}

async fn run_with_open_plan(steps: Vec<Step>, mode: PermissionMode) -> Vec<CodeDelta> {
    let llm = Arc::new(ScriptLlm {
        steps,
        requests: Mutex::new(Vec::new()),
    });
    let harness =
        AdkHarness::with_llm_and_tools(&AgentConfig::default(), llm as Arc<dyn Llm>, vec![])
            .expect("harness");
    let access = FakeAccess {
        plan_open: 2,
        ..FakeAccess::default()
    };
    let helper = harness.code_helper("code-plan", Arc::new(access) as Arc<dyn ProjectAccess>);
    let (tx, rx) = async_channel::unbounded();
    helper
        .run_turn(&turn("a quick question", mode), &tx)
        .await
        .expect("turn");
    drop(tx);
    let mut deltas = Vec::new();
    while let Ok(delta) = rx.recv().await {
        deltas.push(delta);
    }
    deltas
}

fn todos_call() -> Step {
    Step::Call(
        "update_todos",
        json!({ "todos": [
            { "content": "Write the page", "status": "in_progress" },
            { "content": "Write the styles", "status": "pending" },
        ] }),
    )
}

/// Regression: todos left open by an earlier turn made every later turn "carry
/// on" unasked, up to three times, even after an unrelated quick answer.
#[tokio::test]
async fn open_todos_from_an_earlier_turn_do_not_make_this_turn_carry_on() {
    let deltas = run_with_open_plan(
        vec![Step::Say("It is in src/lib.rs.")],
        PermissionMode::Auto,
    )
    .await;
    assert_eq!(nudges(&deltas), 0, "{deltas:?}");
}

#[tokio::test]
async fn a_plan_written_this_turn_and_left_open_is_still_nudged() {
    let deltas = run_with_open_plan(
        vec![todos_call(), Step::Say("I'm going to write the page now.")],
        PermissionMode::Auto,
    )
    .await;
    assert_eq!(nudges(&deltas), super::CONTINUE_NUDGES, "{deltas:?}");
}

#[tokio::test]
async fn plan_mode_is_never_told_to_carry_on_with_open_todos() {
    let deltas = run_with_open_plan(
        vec![todos_call(), Step::Say("Here is the plan. Shall I start?")],
        PermissionMode::Plan,
    )
    .await;
    assert_eq!(nudges(&deltas), 0, "{deltas:?}");
}

#[tokio::test]
async fn a_declined_step_or_a_question_leaves_the_next_move_with_the_developer() {
    // `FakeAccess` declines every command.
    let declined = run_with_open_plan(
        vec![
            todos_call(),
            Step::Call(
                "run_command",
                json!({ "command": "rm -rf build", "description": "Clean" }),
            ),
            Step::Say("You declined that. What would you like instead?"),
        ],
        PermissionMode::Manual,
    )
    .await;
    assert_eq!(nudges(&declined), 0, "{declined:?}");
    let asked = run_with_open_plan(
        vec![
            todos_call(),
            Step::Call(
                "question",
                json!({ "questions": [{
                    "question": "Which framework?",
                    "header": "Framework",
                    "options": [
                        { "label": "React", "description": "Use React" },
                        { "label": "Vue", "description": "Use Vue" },
                    ],
                }] }),
            ),
            Step::Say("Thanks. Which should I start with?"),
        ],
        PermissionMode::Manual,
    )
    .await;
    assert_eq!(nudges(&asked), 0, "{asked:?}");
}

/// Seen live with qwen3-coder:30b on Ollama: nothing ran, and the agent said it had
/// finished.
const WRITTEN_CALL: &str = "I'll help you add a function `average(prices)` to shop.py and test it. First, let me locate the shop.py file in the project.\n\n<function=find_files>\n<parameter=pattern>\nshop.py\n</parameter>\n</function>\n</tool_call>";

#[tokio::test]
async fn a_tool_call_written_as_text_runs_as_that_call() {
    let (_, access, deltas, reply) = run(
        vec![Step::Say(WRITTEN_CALL), Step::Say("Found it.")],
        &[turn("Add average(prices)", PermissionMode::Manual)],
    )
    .await;
    let calls = access.calls.lock().unwrap_or_else(PoisonError::into_inner);
    assert!(
        matches!(
            calls.as_slice(),
            [(_, CodeToolRequest::Glob { pattern, .. })] if pattern == "shop.py"
        ),
        "{calls:?}"
    );
    assert!(reply.ends_with("Found it."), "{reply}");
    // The person reads the sentence before it, never the call's own marks.
    assert!(reply.contains("let me locate the shop.py file"), "{reply}");
    assert!(
        !deltas
            .iter()
            .any(|delta| matches!(delta, CodeDelta::Text(text) if text.contains("<function"))),
        "{deltas:?}"
    );
}

#[path = "code_stall_tests.rs"]
mod stall_tests;
