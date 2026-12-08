//! A configured Code session runs the real helper against a loopback model,
//! changes a real project file only after approval, and restores it with Undo.

#![allow(clippy::unwrap_used, reason = "integration fixtures fail loudly")]

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::json;
use sovra_core::{AgentConfig, Command, Event, code::*, models::*};
use sovra_providers::{CompatibleProvider, CredentialStore, ModelRepository, SavedModels};
use sovra_runtime::{Client, CodeConfig, ModelsConfig, RuntimeServices};

#[path = "../../../tests/support/model_http.rs"]
mod http;
use http::{Reply, Server};

struct NoCredentials;
impl CredentialStore for NoCredentials {
    fn get(&self, _: &str) -> Result<ModelSecret, ModelError> {
        Ok(ModelSecret::default())
    }
    fn set(&self, _: &str, _: &ModelSecret) -> Result<(), ModelError> {
        panic!("no credentials in this test")
    }
    fn delete(&self, _: &str) -> Result<(), ModelError> {
        panic!("no credentials in this test")
    }
}

struct Directory(PathBuf);
impl Drop for Directory {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

async fn code_event(client: &Client, accept: impl Fn(&CodeEvent) -> bool) -> CodeEvent {
    tokio::time::timeout(Duration::from_secs(20), async {
        loop {
            if let Event::Code(event) = client.events().recv().await.unwrap() {
                if accept(&event) {
                    return event;
                }
                assert!(!matches!(event, CodeEvent::Error(_)), "{event:?}");
            }
        }
    })
    .await
    .expect("Code event deadline")
}

#[tokio::test]
async fn configured_code_workspace_edits_after_approval_and_undo_restores_the_file() {
    let step = AtomicUsize::new(0);
    let (release, held) = std::sync::mpsc::channel();
    let held = Arc::new(std::sync::Mutex::new(held));
    let server = Server::new(move |request| {
        assert!(!request.headers.to_lowercase().contains("authorization:"));
        if request.path == "/v1/models" {
            return Reply::json(
                &json!({"data":[{"id":"coding-test","supported_parameters":["tools"]}]}),
            );
        }
        assert_eq!(request.path, "/v1/chat/completions");
        assert_eq!(request.body["model"], "coding-test");
        let turn = step.fetch_add(1, Ordering::SeqCst);
        if turn == 3 {
            assert!(
                request.body["messages"]
                    .to_string()
                    .contains("You MUST summarize")
            );
            return Reply {
                status: 200,
                content_type: "text/event-stream",
                body: String::new(),
                tail: Some((Arc::clone(&held), "data: [DONE]\n\n".into())),
            };
        }
        assert!(
            request.body["messages"]
                .to_string()
                .contains("fixture-configured-instruction"),
            "configured instructions must reach the actual model request"
        );
        let (message, finish) = match turn {
            0 | 1 => {
                let (tool, args) = if turn == 0 {
                    ("read_file", json!({"path":"answer.txt"}))
                } else {
                    (
                        "edit_file",
                        json!({"path":"answer.txt","old_string":"before","new_string":"after"}),
                    )
                };
                assert!(
                    request.body["tools"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .any(|t| t["function"]["name"] == tool)
                );
                (
                    json!({"role":"assistant","tool_calls":[{"index":0,"id":format!("call-{turn}"),"type":"function","function":{"name":tool,"arguments":args.to_string()}}]}),
                    "tool_calls",
                )
            }
            2 => (
                json!({"role":"assistant","content":"Updated answer.txt."}),
                "stop",
            ),
            4 => {
                assert!(
                    request.body["messages"]
                        .to_string()
                        .contains("Updated answer.txt."),
                    "cancelled compaction must preserve prior conversation"
                );
                (
                    json!({"role":"assistant","content":"Continued after cancelled summary."}),
                    "stop",
                )
            }
            5 | 8 => {
                let marker = if turn == 5 { "automatic" } else { "paused" };
                let args = json!({
                    "command": format!("while [ ! -f {marker}.release ]; do sleep 0.02; done; printf '{marker}-result\\n'"),
                    "description": "Wait for the test fixture",
                    "background": true,
                    "timeout_seconds": 30
                });
                (
                    json!({"role":"assistant","tool_calls":[{"index":0,"id":format!("call-{turn}"),"type":"function","function":{"name":"run_command","arguments":args.to_string()}}]}),
                    "tool_calls",
                )
            }
            6 | 9 => (
                json!({"role":"assistant","content":"Waiting for the background command."}),
                "stop",
            ),
            7 | 10 => {
                let messages = request.body["messages"].to_string();
                let marker = if turn == 7 { "automatic" } else { "paused" };
                assert!(messages.contains("<background-result "), "{messages}");
                assert!(messages.contains(&format!("{marker}-result")), "{messages}");
                if turn == 10 {
                    assert!(
                        messages.contains("Explicitly resume the paused result"),
                        "Stop must prevent automatic continuation"
                    );
                }
                (
                    json!({"role":"assistant","content":format!("Processed {marker} result.")}),
                    "stop",
                )
            }
            11 | 12 => {
                let (tool, args) = if turn == 11 {
                    (
                        "run_command",
                        json!({"command":"i=1; while [ $i -le 2500 ]; do printf 'v%s\\n' \"$i\"; i=$((i + 1)); done", "description":"Produce a long report", "timeout_seconds":30}),
                    )
                } else {
                    let report = request.body["messages"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .filter_map(|message| message["content"].as_str())
                        .find(|text| text.contains("full output saved to "))
                        .unwrap();
                    let report: serde_json::Value = serde_json::from_str(report).unwrap();
                    let path = report["output"]
                        .as_str()
                        .unwrap()
                        .lines()
                        .last()
                        .unwrap()
                        .split_once("full output saved to ")
                        .unwrap()
                        .1
                        .trim_end_matches(']');
                    ("read_file", json!({"path":path, "offset":2400, "limit":2}))
                };
                (
                    json!({"role":"assistant","tool_calls":[{"index":0,"id":format!("call-{turn}"),"type":"function","function":{"name":tool,"arguments":args.to_string()}}]}),
                    "tool_calls",
                )
            }
            13 => {
                let message = request.body["messages"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .rev()
                    .find(|message| message["role"] == "tool")
                    .unwrap();
                let report: serde_json::Value =
                    serde_json::from_str(message["content"].as_str().unwrap()).unwrap();
                assert!(
                    report["output"]
                        .as_str()
                        .unwrap()
                        .starts_with("2400\tv2399\n2401\tv2400\n"),
                    "{report}"
                );
                (
                    json!({"role":"assistant","content":"Read the retained report."}),
                    "stop",
                )
            }
            _ => panic!("unexpected model request"),
        };
        if request.body["stream"] == true {
            Reply {
                status: 200,
                content_type: "text/event-stream",
                tail: None,
                body: format!(
                    "data: {}\n\ndata: {}\n\ndata: [DONE]\n\n",
                    json!({"id":"c","object":"chat.completion.chunk","created":1,"model":"coding-test","choices":[{"index":0,"delta":message,"finish_reason":null}]}),
                    json!({"id":"c","object":"chat.completion.chunk","created":1,"model":"coding-test","choices":[{"index":0,"delta":{},"finish_reason":finish}]})
                ),
            }
        } else {
            Reply::json(
                &json!({"id":"c","object":"chat.completion","created":1,"model":"coding-test","choices":[{"index":0,"message":message,"finish_reason":finish}]}),
            )
        }
    });
    let root = Directory(std::env::temp_dir().join(format!(
            "sovra-code-loop-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        )));
    let project = root.0.join("project");
    std::fs::create_dir_all(&project).unwrap();
    std::fs::write(project.join("answer.txt"), "before\n").unwrap();
    std::fs::write(
        project.join("opencode.json"),
        r#"{"instructions":["team-rules.md"],"model":"fixture/coding-test"}"#,
    )
    .unwrap();
    std::fs::write(
        project.join("team-rules.md"),
        "fixture-configured-instruction",
    )
    .unwrap();
    let mut connection = ModelConnection::new("fixture", ProviderKind::OpenAiCompatible);
    connection.base_url = format!("{}/v1", server.url());
    connection.authentication = Authentication::None;
    let repository = ModelRepository::new(
        root.0.join("models"),
        Arc::new(NoCredentials),
        BTreeMap::new(),
    );
    repository
        .save(&SavedModels {
            version: 1,
            connections: vec![connection],
            preferences: ModelPreferences::default(),
        })
        .unwrap();
    let start = || {
        sovra_runtime::start_with_services(
            "test",
            AgentConfig::default(),
            RuntimeServices {
                terminal: cfg!(unix).then(|| sovra_runtime::TerminalConfig {
                    settings_path: root.0.join("terminal.json"),
                    working_dir: project.clone(),
                    login_shell: Some("/bin/sh".into()),
                    search_path: None,
                    use_login_env: false,
                }),
                code: Some(CodeConfig {
                    global_instructions: Vec::new(),
                    global_commands: None,
                    global_config: None,
                    variables: Arc::default(),
                    projects: None,
                    skill_files: None,
                    home: None,
                    skill_library: None,
                    agent_files: None,
                    directory: root.0.join("sessions"),
                    files: Some(Arc::new(sovra_files::LocalProjectFiles::new(
                        root.0.join("snapshots"),
                    ))),
                }),
                models: Some(ModelsConfig {
                    repository: repository.clone(),
                    providers: vec![Arc::new(CompatibleProvider)],
                    readiness: None,
                    laya: None,
                }),
                ..RuntimeServices::default()
            },
        )
        .unwrap()
    };
    let client = start();
    tokio::time::timeout(Duration::from_secs(20), async {
        while !matches!(
            client.events().recv().await.unwrap(),
            Event::Models(ModelEvent::CatalogLoaded { cached: false, .. })
        ) {}
    })
    .await
    .unwrap();
    client
        .send(Command::Code(CodeCommand::Open {
            folder: project.to_str().unwrap().into(),
        }))
        .unwrap();
    let CodeEvent::Opened(session) =
        code_event(&client, |e| matches!(e, CodeEvent::Opened(_))).await
    else {
        unreachable!()
    };
    assert_eq!(
        session.model, None,
        "the project model is a default, not a saved session override"
    );
    // This fixture scripts tool execution. Give it a name so the independent
    // title-generation conversation does not consume a scripted model response.
    client
        .send(Command::Code(CodeCommand::Rename {
            session_id: session.id.clone(),
            title: "Fixture edits".into(),
        }))
        .unwrap();
    code_event(&client, |e| matches!(e, CodeEvent::Renamed { .. })).await;
    client
        .send(Command::Code(CodeCommand::Send {
            session_id: session.id.clone(),
            prompt: "Change before to after in answer.txt".into(),
        }))
        .unwrap();
    let CodeEvent::Call { call, .. } = code_event(
        &client,
        |e| matches!(e, CodeEvent::Call { call, .. } if call.state == CallState::Asking),
    )
    .await
    else {
        unreachable!()
    };
    assert!(
        call.change.is_some(),
        "the approval shows the proposed edit"
    );
    assert_eq!(
        std::fs::read_to_string(project.join("answer.txt")).unwrap(),
        "before\n"
    );
    client
        .send(Command::Code(CodeCommand::Answer {
            session_id: session.id.clone(),
            call_id: call.call_id,
            answer: CodeAnswer::Allow,
        }))
        .unwrap();
    let ended = code_event(&client, |e| matches!(e, CodeEvent::TurnEnded { .. })).await;
    assert!(
        matches!(
            ended,
            CodeEvent::TurnEnded {
                error: None,
                undoable: true,
                ..
            }
        ),
        "{ended:?}"
    );
    assert_eq!(
        std::fs::read_to_string(project.join("answer.txt")).unwrap(),
        "after\n"
    );
    let saved_path = root
        .0
        .join("sessions")
        .join(format!("conversation-{}.json", session.id));
    let saved: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&saved_path).unwrap()).unwrap();
    assert!(
        saved["history"].is_object(),
        "completion is acknowledged after the save"
    );
    tokio::task::spawn_blocking(move || client.shutdown_blocking().unwrap())
        .await
        .unwrap();
    let client = start();
    client
        .send(Command::Code(CodeCommand::Resume {
            session_id: session.id.clone(),
        }))
        .unwrap();
    let CodeEvent::ConversationRestored { transcript, .. } = code_event(&client, |e| {
        matches!(e, CodeEvent::ConversationRestored { .. })
    })
    .await
    else {
        unreachable!()
    };
    assert!(!transcript.running);
    assert!(transcript.undoable);
    assert!(transcript.entries.iter().any(
        |e| matches!(e, CodeEntry::Reply { text, .. } if text.contains("Updated answer.txt."))
    ));
    client
        .send(Command::Code(CodeCommand::Undo {
            session_id: session.id.clone(),
        }))
        .unwrap();
    code_event(&client, |e| matches!(e, CodeEvent::Undone { .. })).await;
    assert_eq!(
        std::fs::read_to_string(project.join("answer.txt")).unwrap(),
        "before\n"
    );
    assert_eq!(
        server
            .requests
            .lock()
            .unwrap()
            .iter()
            .filter(|r| r.path.ends_with("chat/completions"))
            .count(),
        3
    );
    client
        .send(Command::Code(CodeCommand::Compact {
            session_id: session.id.clone(),
        }))
        .unwrap();
    code_event(&client, |e| {
        matches!(e, CodeEvent::CompactionStarted { .. })
    })
    .await;
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let requests = server
                .requests
                .lock()
                .unwrap()
                .iter()
                .filter(|r| r.path.ends_with("chat/completions"))
                .count();
            if requests == 4 {
                break;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("summary request starts");
    client
        .send(Command::Code(CodeCommand::Compact {
            session_id: session.id.clone(),
        }))
        .unwrap();
    assert!(matches!(
        code_event(&client, |e| matches!(e, CodeEvent::Error(_))).await,
        CodeEvent::Error(_)
    ));
    // A message sent during the summary waits for it, as `OpenCode` steers one in.
    client
        .send(Command::Code(CodeCommand::Send {
            session_id: session.id.clone(),
            prompt: "Must wait for summary".into(),
        }))
        .unwrap();
    assert!(matches!(
        code_event(&client, |e| matches!(e, CodeEvent::Inbox { .. })).await,
        CodeEvent::Inbox { messages, .. } if messages.len() == 1
    ));
    client
        .send(Command::Code(CodeCommand::Stop {
            session_id: session.id.clone(),
        }))
        .unwrap();
    assert!(
        matches!(code_event(&client, |e| matches!(e, CodeEvent::TurnEnded { .. })).await, CodeEvent::TurnEnded { error: Some(message), .. } if message == "Stopped.")
    );
    // Stopping holds it: it never goes out on its own.
    assert!(matches!(
        code_event(&client, |e| matches!(e, CodeEvent::Inbox { .. })).await,
        CodeEvent::Inbox { messages, .. }
            if messages[0].delivery == inbox::Delivery::Held
    ));
    release.send(()).unwrap();
    client
        .send(Command::Code(CodeCommand::Send {
            session_id: session.id.clone(),
            prompt: "Continue after cancellation".into(),
        }))
        .unwrap();
    assert!(matches!(
        code_event(&client, |e| matches!(e, CodeEvent::TurnEnded { .. })).await,
        CodeEvent::TurnEnded { error: None, .. }
    ));
    if cfg!(unix) {
        for marker in ["automatic", "paused"] {
            client
                .send(Command::Code(CodeCommand::Send {
                    session_id: session.id.clone(),
                    prompt: format!("Run the {marker} background fixture"),
                }))
                .unwrap();
            let CodeEvent::Call { call, .. } = code_event(
                &client,
                |e| matches!(e, CodeEvent::Call { call, .. } if call.state == CallState::Asking),
            )
            .await
            else {
                unreachable!()
            };
            client
                .send(Command::Code(CodeCommand::Answer {
                    session_id: session.id.clone(),
                    call_id: call.call_id,
                    answer: CodeAnswer::Allow,
                }))
                .unwrap();
            assert!(matches!(
                code_event(&client, |e| matches!(e, CodeEvent::TurnEnded { .. })).await,
                CodeEvent::TurnEnded { error: None, .. }
            ));
            let before: serde_json::Value =
                serde_json::from_slice(&std::fs::read(&saved_path).unwrap()).unwrap();
            if marker == "paused" {
                client
                    .send(Command::Code(CodeCommand::Stop {
                        session_id: session.id.clone(),
                    }))
                    .unwrap();
                // Acknowledgement from the same actor proves Stop was handled before release.
                client
                    .send(Command::Code(CodeCommand::SaveDraft {
                        session_id: session.id.clone(),
                        draft: "Keep this draft".into(),
                    }))
                    .unwrap();
                code_event(&client, |e| matches!(e, CodeEvent::DraftSaved { .. })).await;
            }
            std::fs::write(project.join(format!("{marker}.release")), "ready").unwrap();
            if marker == "paused" {
                // The completion is durably queued even while automatic work is paused.
                tokio::time::timeout(Duration::from_secs(10), async {
                    loop {
                        let saved: serde_json::Value =
                            serde_json::from_slice(&std::fs::read(&saved_path).unwrap()).unwrap();
                        if saved["notices"].to_string().contains("paused-result") {
                            break;
                        }
                        tokio::time::sleep(Duration::from_millis(20)).await;
                    }
                })
                .await
                .expect("paused background result is saved");
                assert_eq!(
                    server
                        .requests
                        .lock()
                        .unwrap()
                        .iter()
                        .filter(|r| r.path.ends_with("chat/completions"))
                        .count(),
                    10
                );
                client
                    .send(Command::Code(CodeCommand::Send {
                        session_id: session.id.clone(),
                        prompt: "Explicitly resume the paused result".into(),
                    }))
                    .unwrap();
            } else {
                code_event(&client, |e| {
                    assert!(
                        !matches!(e, CodeEvent::SessionIdle { .. }),
                        "background work must be delivered before idle"
                    );
                    matches!(e, CodeEvent::ContinuationStarted { .. })
                })
                .await;
            }
            assert!(matches!(
                code_event(&client, |e| matches!(e, CodeEvent::TurnEnded { .. })).await,
                CodeEvent::TurnEnded { error: None, .. }
            ));
            code_event(&client, |e| matches!(e, CodeEvent::SessionIdle { .. })).await;
            let after: serde_json::Value =
                serde_json::from_slice(&std::fs::read(&saved_path).unwrap()).unwrap();
            if marker == "automatic" {
                assert_eq!(after["turn"], before["turn"]);
                let prompts = |saved: &serde_json::Value| {
                    saved["transcript"]["entries"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .filter(|entry| entry.get("Prompt").is_some())
                        .count()
                };
                assert_eq!(prompts(&after), prompts(&before));
            }
            assert_eq!(after["notices"], json!([]));
        }
        // An explicit session choice takes precedence over the project default.
        std::fs::write(
            project.join("opencode.json"),
            r#"{"instructions":["team-rules.md"],"model":"unconfigured/model"}"#,
        )
        .unwrap();
        client
            .send(Command::Code(CodeCommand::SetModel {
                session_id: session.id.clone(),
                model: Some(ModelKey {
                    connection_id: "fixture".into(),
                    model_id: "coding-test".into(),
                }),
            }))
            .unwrap();
        code_event(&client, |e| matches!(e, CodeEvent::ModelChanged { .. })).await;
        client
            .send(Command::Code(CodeCommand::Send {
                session_id: session.id.clone(),
                prompt: "Produce a long report and read its later lines".into(),
            }))
            .unwrap();
        for _ in 0..2 {
            let CodeEvent::Call { call, .. } = code_event(
                &client,
                |e| matches!(e, CodeEvent::Call { call, .. } if call.state == CallState::Asking),
            )
            .await
            else {
                unreachable!()
            };
            client
                .send(Command::Code(CodeCommand::Answer {
                    session_id: session.id.clone(),
                    call_id: call.call_id,
                    answer: CodeAnswer::Allow,
                }))
                .unwrap();
        }
        assert!(matches!(
            code_event(&client, |e| matches!(e, CodeEvent::TurnEnded { .. })).await,
            CodeEvent::TurnEnded { error: None, .. }
        ));
        code_event(&client, |e| matches!(e, CodeEvent::SessionIdle { .. })).await;
    }
    tokio::task::spawn_blocking(move || client.shutdown_blocking().unwrap())
        .await
        .unwrap();
}
