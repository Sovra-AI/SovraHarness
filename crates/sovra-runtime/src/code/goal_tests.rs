//! Goals through the real actor, persistent book, model adapter and tool bridge.

use super::*;
use serde_json::json;
use sovra_core::code::goal::{GoalState, GoalStatus};
use sovra_core::models::{
    Authentication, ModelCommand, ModelConnection, ModelEvent, ModelKey, ModelSecret, ProviderKind,
};
use sovra_providers::{CompatibleProvider, CredentialStore, ModelRepository, SavedModels};
use std::collections::BTreeMap;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicUsize, Ordering},
};

#[path = "../../../../tests/support/model_http.rs"]
mod http;

#[path = "agents_tests.rs"]
mod agents;
#[path = "feature_tests.rs"]
mod feature;
#[path = "inbox_tests.rs"]
mod inbox;
#[path = "live_agents_tests.rs"]
mod live_agents;
#[path = "neighbours_tests.rs"]
mod neighbours;
#[path = "unfinished_tests.rs"]
mod unfinished;
#[path = "written_call_tests.rs"]
mod written_call;

#[derive(Default)]
struct Credentials;
impl CredentialStore for Credentials {
    fn get(&self, _: &str) -> Result<ModelSecret, sovra_core::models::ModelError> {
        Ok(ModelSecret::default())
    }
    fn set(&self, _: &str, _: &ModelSecret) -> Result<(), sovra_core::models::ModelError> {
        Ok(())
    }
    fn delete(&self, _: &str) -> Result<(), sovra_core::models::ModelError> {
        Ok(())
    }
}

fn reply(message: &serde_json::Value, finish: &str, stream: bool) -> http::Reply {
    if stream {
        http::Reply {
            status: 200,
            content_type: "text/event-stream",
            tail: None,
            body: format!(
                "data: {}\n\ndata: {}\n\ndata: [DONE]\n\n",
                json!({"id":"g","object":"chat.completion.chunk","created":1,"model":"goal-model","choices":[{"index":0,"delta":message,"finish_reason":null}]}),
                json!({"id":"g","object":"chat.completion.chunk","created":1,"model":"goal-model","choices":[{"index":0,"delta":{},"finish_reason":finish}]})
            ),
        }
    } else {
        http::Reply::json(
            &json!({"id":"g","object":"chat.completion","created":1,"model":"goal-model","choices":[{"index":0,"message":message,"finish_reason":finish}]}),
        )
    }
}

fn server(gate: Option<Arc<Mutex<std::sync::mpsc::Receiver<()>>>>) -> http::Server {
    let workers = AtomicUsize::new(0);
    let reviews = AtomicUsize::new(0);
    let concurrent = gate.is_some();
    let handler = move |request: &http::Request| {
        assert!(request.headers.contains("127.0.0.1"));
        if request.path == "/v1/models" {
            return http::Reply::json(
                &json!({"data":[{"id":"goal-model","supported_parameters":["tools"]}]}),
            );
        }
        let messages = request.body["messages"].to_string();
        let stream = request.body["stream"] == true;
        if messages.contains("independent reviewer") {
            assert!(request.body["tools"].as_array().is_none_or(Vec::is_empty));
            assert!(
                messages.contains("verified fixture"),
                "tool evidence missing: {messages}"
            );
            let round = reviews.fetch_add(1, Ordering::SeqCst);
            let verdict = if round == 0 && gate.is_none() {
                json!({"verdict":"continue","reason":"Re-read to verify the complete objective","next_step":"Read evidence.txt again"})
            } else {
                json!({"verdict":"done","reason":"Both reads returned the verified fixture"})
            };
            let mut response = reply(
                &json!({"role":"assistant","content":verdict.to_string()}),
                "stop",
                stream,
            );
            if let Some(gate) = &gate {
                response.tail = Some((gate.clone(), std::mem::take(&mut response.body)));
            }
            return response;
        }
        let step = workers.fetch_add(1, Ordering::SeqCst);
        if step.is_multiple_of(2) {
            assert!(messages.contains("A coding goal remains active"));
            reply(
                &json!({"role":"assistant","tool_calls":[{"index":0,"id":format!("read-{step}"),"type":"function","function":{"name":"read_file","arguments":"{\"path\":\"evidence.txt\"}"}}]}),
                "tool_calls",
                stream,
            )
        } else {
            reply(
                &json!({"role":"assistant","content":"Read completed."}),
                "stop",
                stream,
            )
        }
    };
    if concurrent {
        http::Server::concurrent(handler)
    } else {
        http::Server::new(handler)
    }
}

async fn model_client(root: &Path, server: &http::Server) -> crate::Client {
    let files = Arc::new(super::super::turn::tests::Memory::default());
    files.seed("evidence.txt", "verified fixture");
    model_client_on(root, server, files).await
}

async fn model_client_on(
    root: &Path,
    server: &http::Server,
    files: Arc<super::super::turn::tests::Memory>,
) -> crate::Client {
    let mut connection = ModelConnection::new("goal", ProviderKind::OpenAiCompatible);
    connection.base_url = format!("{}/v1", server.url());
    connection.authentication = Authentication::None;
    let repository =
        ModelRepository::new(root.join("models"), Arc::new(Credentials), BTreeMap::new());
    repository
        .save(&SavedModels {
            version: 1,
            connections: vec![connection],
            preferences: sovra_core::models::ModelPreferences::default(),
        })
        .unwrap();
    let client = crate::start_with_services(
        "goal-test",
        AgentConfig::default(),
        crate::RuntimeServices {
            code: Some(CodeConfig {
                directory: root.join("code"),
                files: Some(files),
                global_instructions: vec![],
                global_commands: None,
                global_config: None,
                projects: None,
                skill_files: None,
                home: None,
                skill_library: None,
                agent_files: None,
                variables: Arc::default(),
            }),
            models: Some(crate::ModelsConfig {
                repository,
                readiness: None,
                providers: vec![Arc::new(CompatibleProvider)],
                laya: None,
            }),
            ..crate::RuntimeServices::default()
        },
    )
    .unwrap();
    model_event(&client, |event| {
        matches!(event, ModelEvent::CatalogLoaded { cached: false, .. })
    })
    .await;
    client
        .send(Command::Models(ModelCommand::Activate {
            key: ModelKey {
                connection_id: "goal".into(),
                model_id: "goal-model".into(),
            },
        }))
        .unwrap();
    model_event(&client, |event| {
        matches!(event, ModelEvent::PreferencesChanged(_))
    })
    .await;
    client
}

async fn model_event(client: &crate::Client, want: impl Fn(&ModelEvent) -> bool) {
    tokio::time::timeout(Duration::from_secs(20), async {
        loop {
            if let Event::Models(event) = client.events().recv().await.unwrap()
                && want(&event)
            {
                return;
            }
        }
    })
    .await
    .unwrap();
}

async fn goal_event(client: &crate::Client) -> Option<GoalState> {
    match next_matching(client, |event| {
        matches!(event, CodeEvent::GoalChanged { .. } | CodeEvent::Error(_))
    })
    .await
    {
        CodeEvent::GoalChanged { goal, .. } => goal,
        other => panic!("{other:?}"),
    }
}

fn goal_command(client: &crate::Client, session: &CodeSessionSummary, input: &str) {
    send(
        client,
        CodeCommand::Goal {
            session_id: session.id.clone(),
            input: input.into(),
        },
    );
}

#[tokio::test]
async fn goal_runs_multiple_evidence_checked_turns_and_persists_completion() {
    let root = tempfile::tempdir().unwrap();
    let server = server(None);
    let client = model_client(root.path(), &server).await;
    let session = open(&client, root.path()).await;
    send(
        &client,
        CodeCommand::Send {
            session_id: session.id.clone(),
            prompt: "/goal Read evidence.txt twice".into(),
        },
    );
    let initial = goal_event(&client).await.unwrap();
    assert_eq!(initial.status, GoalStatus::Active);
    let continued = goal_event(&client).await.unwrap();
    assert_eq!(continued.rounds, 1);
    let complete = goal_event(&client).await.unwrap();
    assert_eq!(complete.status, GoalStatus::Complete);
    assert_eq!(complete.id, initial.id);
    goal_command(&client, &session, "continue");
    assert!(matches!(
        next_matching(&client, |e| matches!(
            e,
            CodeEvent::Error(_) | CodeEvent::GoalChanged { .. }
        ))
        .await,
        CodeEvent::Error(_)
    ));
    let other = open(&client, root.path()).await;
    for control in ["resume", "continue"] {
        goal_command(&client, &other, control);
        assert!(matches!(
            next_matching(&client, |e| matches!(
                e,
                CodeEvent::Error(_) | CodeEvent::GoalChanged { .. }
            ))
            .await,
            CodeEvent::Error(_)
        ));
    }
    stop(client).await;
    let (store, book) = super::super::store::Store::open(root.path().join("code")).unwrap();
    assert_eq!(book.goals.get(&session.id), Some(&complete));
    assert!(!book.goals.contains_key(&other.id));
    drop(store);
    assert_eq!(
        server
            .requests
            .lock()
            .unwrap()
            .iter()
            .filter(|r| r.body["messages"]
                .to_string()
                .contains("independent reviewer"))
            .count(),
        2
    );
}

#[tokio::test]
async fn goal_continue_preserves_an_active_review_and_resumes_the_same_paused_objective() {
    let root = tempfile::tempdir().unwrap();
    let (release, gate) = std::sync::mpsc::channel();
    let server = server(Some(Arc::new(Mutex::new(gate))));
    let client = model_client(root.path(), &server).await;
    let session = open(&client, root.path()).await;
    goal_command(&client, &session, "Read evidence.txt and verify the parser");
    let initial = goal_event(&client).await.unwrap();
    tokio::time::timeout(Duration::from_secs(10), async {
        while !server.requests.lock().unwrap().iter().any(|request| {
            request.body["messages"]
                .to_string()
                .contains("independent reviewer")
        }) {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    for control in ["continue", "resume"] {
        send(
            &client,
            CodeCommand::Send {
                session_id: session.id.clone(),
                prompt: format!("/goal {control}"),
            },
        );
        let accepted = next_matching(&client, |event| match event {
            CodeEvent::GoalAccepted { input, .. } => {
                matches!(input.as_str(), "continue" | "resume")
            }
            CodeEvent::GoalChanged { .. } | CodeEvent::Error(_) => true,
            _ => false,
        })
        .await;
        assert!(
            matches!(&accepted, CodeEvent::GoalAccepted { input, .. } if input == control),
            "{accepted:?}"
        );
    }
    // The first review is still held: neither control may restart the worker.
    assert_eq!(
        server
            .requests
            .lock()
            .unwrap()
            .iter()
            .filter(|request| {
                request.path.ends_with("/chat/completions")
                    && !request.body["messages"]
                        .to_string()
                        .contains("independent reviewer")
            })
            .count(),
        2
    );
    goal_command(&client, &session, "pause");
    let paused = goal_event(&client).await.unwrap();
    assert_eq!(paused.objective, initial.objective);
    assert_eq!(paused.id, initial.id);
    assert_eq!(paused.revision, initial.revision + 1);
    goal_command(&client, &session, "continue");
    let resumed = goal_event(&client).await.unwrap();
    assert_eq!(resumed, paused.resume().unwrap());
    goal_command(&client, &session, "clear");
    assert!(goal_event(&client).await.is_none());
    release.send(()).unwrap();
    release.send(()).unwrap();
    stop(client).await;
    let (_, book) = super::super::store::Store::open(root.path().join("code")).unwrap();
    assert_eq!(book.goal_serial, initial.id);
    assert!(!book.goals.contains_key(&session.id));
}

#[tokio::test]
async fn goal_pause_clear_and_replacement_cancel_pending_reviews() {
    for control in ["pause", "clear", "Read evidence.txt for another goal"] {
        let root = tempfile::tempdir().unwrap();
        let (release, gate) = std::sync::mpsc::channel();
        let server = server(Some(Arc::new(Mutex::new(gate))));
        let client = model_client(root.path(), &server).await;
        let session = open(&client, root.path()).await;
        goal_command(&client, &session, "Read evidence.txt");
        let initial = goal_event(&client).await.unwrap();
        tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                if server.requests.lock().unwrap().iter().any(|r| {
                    r.body["messages"]
                        .to_string()
                        .contains("independent reviewer")
                }) {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap();
        goal_command(&client, &session, control);
        let changed = goal_event(&client).await;
        match control {
            "pause" => assert_eq!(changed.as_ref().unwrap().status, GoalStatus::Paused),
            "clear" => assert!(changed.is_none()),
            _ => assert!(changed.as_ref().unwrap().id > initial.id),
        }
        release.send(()).unwrap();
        // A command acknowledgement fences actor processing without a timing-only assertion.
        goal_command(&client, &session, "pause");
        next_matching(&client, |e| {
            matches!(e, CodeEvent::GoalAccepted { .. } | CodeEvent::Error(_))
        })
        .await;
        stop(client).await;
        let (_, book) = super::super::store::Store::open(root.path().join("code")).unwrap();
        assert!(
            !book
                .goals
                .get(&session.id)
                .is_some_and(|g| g.status == GoalStatus::Complete)
        );
    }
}

#[tokio::test]
async fn goal_restart_pauses_active_state_and_invalid_metadata_is_preserved() {
    let root = tempfile::tempdir().unwrap();
    let first = client(&root.path().join("code"));
    let session = open(&first, root.path()).await;
    stop(first).await;
    let path = root.path().join("code/sessions.json");
    let mut book: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    book["goal_serial"] = json!(1);
    book["goals"] =
        json!({session.id.clone(): GoalState::new(1, "Finish the parser".into()).unwrap()});
    std::fs::write(&path, serde_json::to_vec(&book).unwrap()).unwrap();
    let restarted = client(&root.path().join("code"));
    send(&restarted, CodeCommand::Load);
    let recovered = goal_event(&restarted).await.unwrap();
    assert_eq!(recovered.status, GoalStatus::Paused);
    assert!(recovered.reason.unwrap().contains("restart"));
    stop(restarted).await;
    book["goals"][&session.id]["id"] = json!(2);
    let invalid = serde_json::to_vec(&book).unwrap();
    std::fs::write(&path, &invalid).unwrap();
    let broken = client(&root.path().join("code"));
    send(&broken, CodeCommand::Load);
    assert!(
        matches!(next_matching(&broken, |e| matches!(e, CodeEvent::Error(_))).await, CodeEvent::Error(message) if message.contains("preserved"))
    );
    stop(broken).await;
    assert_eq!(std::fs::read(path).unwrap(), invalid);
}

#[tokio::test]
async fn goal_missing_model_and_failed_save_preserve_user_control() {
    let root = tempfile::tempdir().unwrap();
    let client = client(&root.path().join("code"));
    let session = open(&client, root.path()).await;
    goal_command(&client, &session, "Fix the parser");
    assert_eq!(
        goal_event(&client).await.unwrap().status,
        GoalStatus::Active
    );
    let paused = goal_event(&client).await.unwrap();
    assert_eq!(paused.status, GoalStatus::Paused);
    let path = root.path().join("code/sessions.json");
    // The list is now saved away from the actor, so a save that was on its way may
    // still write the file: put a folder in its place once it stays away.
    let kept = root.path().join("saved.json");
    loop {
        let _ = std::fs::rename(&path, &kept);
        if std::fs::create_dir(&path).is_ok() {
            break;
        }
        tokio::task::yield_now().await;
    }
    let saved = std::fs::read(&kept).unwrap();
    goal_command(&client, &session, "Replace the goal");
    assert!(
        matches!(next_matching(&client, |e| matches!(e, CodeEvent::Error(_))).await, CodeEvent::Error(message) if message.contains("save"))
    );
    std::fs::remove_dir(&path).unwrap();
    std::fs::rename(&kept, &path).unwrap();
    send(&client, CodeCommand::Load);
    assert_eq!(goal_event(&client).await.unwrap(), paused);
    stop(client).await;
    assert_eq!(std::fs::read(path).unwrap(), saved);
}

/// The next turn start or end for one session, whatever else arrives meanwhile.
async fn turn_event(client: &crate::Client, session: &CodeSessionSummary) -> CodeEvent {
    tokio::time::timeout(Duration::from_secs(20), async {
        loop {
            if let Event::Code(event) = client.events().recv().await.unwrap()
                && matches!(&event,
                    CodeEvent::TurnStarted { session_id, .. }
                    | CodeEvent::TurnEnded { session_id, .. } if *session_id == session.id)
            {
                return event;
            }
        }
    })
    .await
    .expect("turn event deadline")
}

fn ended_with(event: &CodeEvent, wanted: Option<&str>) -> bool {
    matches!(event, CodeEvent::TurnEnded { error, .. } if error.as_deref() == wanted)
}

#[tokio::test]
async fn a_held_snapshot_does_not_stall_stop_or_other_sessions() {
    use super::super::shadow::hold;
    let root = tempfile::tempdir().unwrap();
    let server = http::Server::new(|request: &http::Request| {
        if request.path == "/v1/models" {
            return http::Reply::json(
                &json!({"data":[{"id":"goal-model","supported_parameters":["tools"]}]}),
            );
        }
        reply(
            &json!({"role":"assistant","content":"Done."}),
            "stop",
            request.body["stream"] == true,
        )
    });
    let client = model_client(root.path(), &server).await;
    for name in ["slow", "other"] {
        std::fs::create_dir(root.path().join(name)).unwrap();
        std::fs::write(root.path().join(name).join("notes.txt"), "notes\n").unwrap();
    }
    let slow = open(&client, &root.path().join("slow")).await;
    let other = open(&client, &root.path().join("other")).await;
    let ask = |session: &CodeSessionSummary| {
        send(
            &client,
            CodeCommand::Send {
                session_id: session.id.clone(),
                prompt: "Read the notes".into(),
            },
        );
    };
    let halt = |session: &CodeSessionSummary| {
        send(
            &client,
            CodeCommand::Stop {
                session_id: session.id.clone(),
            },
        );
    };
    // Both folders stand in for ones so big that git takes minutes over them.
    hold::hold(Path::new(&slow.folder));
    hold::hold(Path::new(&other.folder));
    ask(&slow);
    // The turn shows as started at once; its snapshot is taken behind it.
    assert!(matches!(
        turn_event(&client, &slow).await,
        CodeEvent::TurnStarted { .. }
    ));
    ask(&other);
    assert!(matches!(
        turn_event(&client, &other).await,
        CodeEvent::TurnStarted { .. }
    ));
    // Stop for one session is served while the other's snapshot is still held.
    halt(&other);
    let stopped = turn_event(&client, &other).await;
    assert!(ended_with(&stopped, Some("Stopped.")), "{stopped:?}");
    // And so is a whole new turn there.
    hold::release(Path::new(&other.folder));
    ask(&other);
    assert!(matches!(
        turn_event(&client, &other).await,
        CodeEvent::TurnStarted { .. }
    ));
    let done = turn_event(&client, &other).await;
    assert!(ended_with(&done, None), "{done:?}");
    // The held session itself stops too, and takes the next request in order
    // even when it is sent before the stop has finished.
    halt(&slow);
    ask(&slow);
    let stopped = turn_event(&client, &slow).await;
    assert!(ended_with(&stopped, Some("Stopped.")), "{stopped:?}");
    assert!(matches!(
        turn_event(&client, &slow).await,
        CodeEvent::TurnStarted { .. }
    ));
    hold::release(Path::new(&slow.folder));
    let done = turn_event(&client, &slow).await;
    assert!(ended_with(&done, None), "{done:?}");
    stop(client).await;
}

/// Stopping has a limit. One folder too big to picture in that time must not cost any
/// agent its conversation.
#[tokio::test]
async fn closing_saves_every_conversation_before_it_takes_the_last_snapshots() {
    use super::super::shadow::hold;
    const AGENTS: usize = 4;
    let root = tempfile::tempdir().unwrap();
    let (_never, held) = std::sync::mpsc::channel();
    let held = Arc::new(Mutex::new(held));
    let server = http::Server::concurrent(move |request: &http::Request| {
        if request.path == "/v1/models" {
            return http::Reply::json(
                &json!({"data":[{"id":"goal-model","supported_parameters":["tools"]}]}),
            );
        }
        let chunk = json!({"id":"g","object":"chat.completion.chunk","created":1,"model":"goal-model","choices":[{"index":0,"delta":{"role":"assistant","content":"Halfway"},"finish_reason":null}]});
        http::Reply {
            status: 200,
            content_type: "text/event-stream",
            body: format!("data: {chunk}\n\n"),
            tail: Some((held.clone(), "data: [DONE]\n\n".into())),
        }
    });
    let client = model_client(root.path(), &server).await;
    let mut sessions = Vec::new();
    for number in 0..AGENTS {
        let folder = root.path().join(format!("project{number}"));
        std::fs::create_dir(&folder).unwrap();
        std::fs::write(folder.join("notes.txt"), "notes\n").unwrap();
        let session = open(&client, &folder).await;
        send(
            &client,
            CodeCommand::Send {
                session_id: session.id.clone(),
                prompt: format!("Water bed {number}"),
            },
        );
        next_matching(&client, |event| matches!(event, CodeEvent::Delta { .. })).await;
        sessions.push(session);
    }
    // From here on a snapshot of any of these folders never ends.
    for session in &sessions {
        hold::hold(Path::new(&session.folder));
    }
    stop(client).await;
    for session in &sessions {
        hold::release(Path::new(&session.folder));
    }
    let reopened = super::client(&root.path().join("code"));
    for (number, session) in sessions.iter().enumerate() {
        send(
            &reopened,
            CodeCommand::Resume {
                session_id: session.id.clone(),
            },
        );
        let restored = next_matching(&reopened, |event| {
            matches!(event, CodeEvent::ConversationRestored { .. })
        })
        .await;
        let CodeEvent::ConversationRestored { transcript, .. } = restored else {
            unreachable!()
        };
        assert!(!transcript.running);
        assert!(
            format!("{transcript:?}").contains(&format!("Water bed {number}")),
            "agent {number} lost its turn"
        );
    }
    stop(reopened).await;
}

#[tokio::test]
async fn finished_code_request_keeps_the_approved_website_with_its_session() {
    use sovra_core::artifacts::{ArtifactEvent, ArtifactKind};
    const PAGE: &str = "<title>Counter</title><button onclick='this.textContent=1'>Count</button>";
    let writes = AtomicUsize::new(0);
    let server = http::Server::new(move |request: &http::Request| {
        if request.path == "/v1/models" {
            return http::Reply::json(
                &json!({"data":[{"id":"goal-model","supported_parameters":["tools"]}]}),
            );
        }
        let stream = request.body["stream"] == true;
        if request
            .body
            .get("tools")
            .and_then(|tools| tools.as_array())
            .is_none_or(Vec::is_empty)
        {
            return reply(
                &json!({"role":"assistant", "content":"Counter"}),
                "stop",
                stream,
            );
        }
        if writes.fetch_add(1, Ordering::SeqCst) == 0 {
            let arguments = json!({"path":"index.html","content":PAGE}).to_string();
            reply(
                &json!({"role":"assistant","tool_calls":[{"index":0,"id":"write-page","type":"function","function":{"name":"write_file","arguments":arguments}}]}),
                "tool_calls",
                stream,
            )
        } else {
            reply(
                &json!({"role":"assistant","content":"Your counter is ready."}),
                "stop",
                stream,
            )
        }
    });
    let root = tempfile::tempdir().unwrap();
    let client = model_client(root.path(), &server).await;
    let session = open(&client, root.path()).await;
    send(
        &client,
        CodeCommand::Send {
            session_id: session.id.clone(),
            prompt: "Build a one-button counter website".into(),
        },
    );
    let saved = tokio::time::timeout(Duration::from_secs(30), async {
        loop {
            match client.events().recv().await.unwrap() {
                Event::Code(CodeEvent::Call { session_id, call })
                    if call.state == sovra_core::code::CallState::Asking =>
                {
                    send(
                        &client,
                        CodeCommand::Answer {
                            session_id,
                            call_id: call.call_id,
                            answer: sovra_core::code::CodeAnswer::Allow,
                        },
                    );
                }
                Event::Artifacts(ArtifactEvent::Saved(item)) => break item,
                Event::Code(CodeEvent::TurnEnded { error, .. }) => {
                    panic!("Turn ended before its result was saved: {error:?}")
                }
                _ => {}
            }
        }
    })
    .await
    .expect("completed website");
    assert_eq!(saved.source.session_id, session.id);
    assert_eq!(saved.kind, ArtifactKind::Webpage);
    assert_eq!(saved.content, PAGE);
    stop(client).await;
}
