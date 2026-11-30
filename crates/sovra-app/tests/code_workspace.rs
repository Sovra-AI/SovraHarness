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
                assert!(!matches!(event, CodeEvent::Error(_)), "{event:?}");
                if accept(&event) {
                    return event;
                }
            }
        }
    })
    .await
    .expect("Code event deadline")
}

#[tokio::test]
async fn configured_code_workspace_edits_after_approval_and_undo_restores_the_file() {
    let step = AtomicUsize::new(0);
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
    let client = sovra_runtime::start_with_services(
        "test",
        AgentConfig::default(),
        RuntimeServices {
            code: Some(CodeConfig {
                global_instructions: Vec::new(),
                global_commands: None,
                global_config: None,
                projects: None,
                skill_files: None,
                home: None,
                agent_files: None,
                directory: root.0.join("sessions"),
                files: Some(Arc::new(sovra_files::LocalProjectFiles::new(
                    root.0.join("snapshots"),
                ))),
            }),
            models: Some(ModelsConfig {
                repository,
                readiness: None,
                laya: None,
                providers: vec![Arc::new(CompatibleProvider)],
            }),
            ..RuntimeServices::default()
        },
    )
    .unwrap();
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
    client
        .send(Command::Code(CodeCommand::Rename {
            session_id: session.id.clone(),
            title: "Editor integration".into(),
        }))
        .unwrap();
    code_event(&client, |e| matches!(e, CodeEvent::Renamed { .. })).await;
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
    client
        .send(Command::Code(CodeCommand::Undo {
            session_id: session.id,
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
    tokio::task::spawn_blocking(move || client.shutdown_blocking().unwrap())
        .await
        .unwrap();
}
