//! A real Sovra process, without a window, in the middle of an agent's turn: what the
//! computer's own signals do to it.
//!
//! The child is this test program again, running only [`child_sovra`].

#![cfg(unix)]
#![allow(clippy::unwrap_used, reason = "process fixtures fail loudly")]

use std::collections::BTreeMap;
use std::os::unix::process::CommandExt as _;
use std::path::Path;
use std::process::{Child, Command as Process, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::json;
use sovra_core::{AgentConfig, Command, Event, code::*, models::*};
use sovra_providers::{CompatibleProvider, CredentialStore, ModelRepository, SavedModels};
use sovra_runtime::{Claim, CodeConfig, ControlRequest, ModelsConfig, RuntimeServices};

use crate::http::{Reply, Server};

const DATA: &str = "SOVRA_SIGNAL_TEST_DATA";
const MODEL: &str = "SOVRA_SIGNAL_TEST_MODEL";
/// How long the child's process goes on after it has saved, in seconds.
const SLOW: &str = "SOVRA_SIGNAL_TEST_SLOW";
const REQUEST: &str = "Tidy the fixture garden";
const WORKING: &str = "Sovra is starting. 1 session is working.\n";
const WAIT: Duration = Duration::from_secs(60);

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

/// Stops the child whatever the test concludes.
struct Running(Child);
impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

impl Running {
    fn signal(&self, name: &str) {
        Self::kill(name, &self.0.id().to_string());
    }

    /// What a closed terminal does: everything in Sovra's own group hears it.
    fn signal_group(&self, name: &str) {
        Self::kill(name, &format!("-{}", self.0.id()));
    }

    fn kill(name: &str, whom: &str) {
        let sent = Process::new("kill")
            .args([name, "--", whom])
            .status()
            .unwrap();
        assert!(sent.success());
    }
}

/// `sovra --status` for that folder.
fn status(data: &Path) -> (u8, String) {
    let mut out = Vec::new();
    let code = sovra_runtime::run_control(
        ControlRequest::Status { json: false },
        &data.join("running"),
        None,
        &mut out,
    )
    .unwrap();
    (code, String::from_utf8(out).unwrap())
}

fn saved_text(folder: &Path, text: &str) -> bool {
    std::fs::read_dir(folder).is_ok_and(|entries| {
        entries.flatten().any(|entry| {
            let path = entry.path();
            if path.is_dir() {
                saved_text(&path, text)
            } else {
                std::fs::read(&path)
                    .is_ok_and(|bytes| String::from_utf8_lossy(&bytes).contains(text))
            }
        })
    })
}

/// A model that starts to answer and never ends, so the agent stays at work.
struct Model {
    server: Server,
    _release: std::sync::mpsc::Sender<()>,
}

fn half_answer() -> Model {
    let (release, held) = std::sync::mpsc::channel();
    let held = Arc::new(Mutex::new(held));
    let server = Server::concurrent(move |request| {
        if request.path == "/v1/models" {
            return Reply::json(
                &json!({"data":[{"id":"coding-test","supported_parameters":["tools"]}]}),
            );
        }
        let chunk = json!({"id":"c","object":"chat.completion.chunk","created":1,"model":"coding-test",
            "choices":[{"index":0,"delta":{"role":"assistant","content":"Halfway"},"finish_reason":null}]});
        Reply {
            status: 200,
            content_type: "text/event-stream",
            body: format!("data: {chunk}\n\n"),
            tail: Some((Arc::clone(&held), "data: [DONE]\n\n".into())),
        }
    });
    Model {
        server,
        _release: release,
    }
}

/// Starts the child on `data` and waits until its agent works.
fn at_work(data: &Path, model: &Model) -> Running {
    at_work_and_slow(data, model, 0)
}

fn at_work_and_slow(data: &Path, model: &Model, slow: u64) -> Running {
    let mut child = Running(
        Process::new(std::env::current_exe().unwrap())
            .args(["--exact", "signals::child_sovra", "--nocapture"])
            .env(DATA, data)
            .env(MODEL, model.server.url())
            .env(SLOW, slow.to_string())
            .process_group(0)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .spawn()
            .unwrap(),
    );
    let started = Instant::now();
    while status(data) != (0, WORKING.to_owned()) {
        assert!(
            child.0.try_wait().unwrap().is_none() && started.elapsed() < WAIT,
            "the session never started: {:?}",
            status(data)
        );
        std::thread::yield_now();
    }
    child
}

#[test]
fn a_closed_terminal_keeps_the_agent_working_and_a_stop_saves_and_exits_well() {
    let model = half_answer();
    for signal in ["-TERM", "-INT"] {
        let data = tempfile::tempdir().unwrap();
        let mut child = at_work(data.path(), &model);
        let working = (0, WORKING.to_owned());

        child.signal_group("-HUP");
        // Long enough for a process that dies of it to be gone.
        let heard = Instant::now();
        while heard.elapsed() < Duration::from_secs(1) {
            assert_eq!(
                status(data.path()),
                working,
                "closing a terminal stops nothing"
            );
        }
        assert!(child.0.try_wait().unwrap().is_none());

        child.signal(signal);
        let asked = Instant::now();
        let ended = loop {
            if let Some(ended) = child.0.try_wait().unwrap() {
                break ended;
            }
            assert!(asked.elapsed() < WAIT, "{signal} did not end it");
            std::thread::yield_now();
        };
        assert_eq!(ended.code(), Some(0), "{signal} ended it out of order");
        assert!(
            saved_text(&data.path().join("sessions"), REQUEST),
            "the conversation was saved"
        );
        assert!(!data.path().join("running/endpoint.json").exists());
        assert_eq!(status(data.path()).0, 1, "nothing is left running");
    }
}

/// "Stop it and open Sovra", for a copy that hangs.
#[test]
fn a_frozen_copy_is_replaced_only_when_asked_to() {
    let model = half_answer();
    let data = tempfile::tempdir().unwrap();
    let mut child = at_work(data.path(), &model);
    let running = data.path().join("running");
    child.signal("-STOP");
    assert!(matches!(
        sovra_runtime::claim(&running).unwrap(),
        Claim::NotAnswering
    ));
    assert!(child.0.try_wait().unwrap().is_none(), "asking ends nothing");
    let ownership = sovra_runtime::stop_and_claim(&running).unwrap();
    assert!(child.0.wait().unwrap().code().is_none(), "ended by force");
    drop(ownership);
    assert_eq!(status(data.path()).0, 1);
}

/// The request to stop can fail for a healthy copy: a full disk kept it from writing
/// where it listens. It must get the time to save that every other stop gets.
#[test]
fn a_healthy_copy_that_cannot_be_asked_still_saves_before_it_is_replaced() {
    let model = half_answer();
    let data = tempfile::tempdir().unwrap();
    let mut child = at_work_and_slow(data.path(), &model, 7);
    let running = data.path().join("running");
    std::fs::remove_file(running.join("endpoint.json")).unwrap();
    let ownership = sovra_runtime::stop_and_claim(&running).unwrap();
    assert_eq!(
        child.0.wait().unwrap().code(),
        Some(0),
        "not ended by force"
    );
    assert!(saved_text(&data.path().join("sessions"), REQUEST));
    drop(ownership);
}

/// The process under test: starts as `main` does, with an agent at work and no window.
#[test]
fn child_sovra() {
    let (Some(data), Some(model)) = (std::env::var_os(DATA), std::env::var_os(MODEL)) else {
        return; // An ordinary run of the suite.
    };
    let data = std::path::PathBuf::from(data);
    let project = data.join("project");
    std::fs::create_dir_all(&project).unwrap();
    std::fs::write(
        project.join("opencode.json"),
        r#"{"model":"fixture/coding-test"}"#,
    )
    .unwrap();
    let mut connection = ModelConnection::new("fixture", ProviderKind::OpenAiCompatible);
    connection.base_url = format!("{}/v1", model.to_str().unwrap());
    connection.authentication = Authentication::None;
    let repository = ModelRepository::new(
        data.join("models"),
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
    let Claim::Owner(ownership) = sovra_runtime::claim(&data.join("running")).unwrap() else {
        panic!("a fresh folder")
    };
    let client = sovra_runtime::start_with_services(
        "test",
        AgentConfig::default(),
        RuntimeServices {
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
                directory: data.join("sessions"),
                files: Some(Arc::new(sovra_files::LocalProjectFiles::new(
                    data.join("snapshots"),
                ))),
            }),
            models: Some(ModelsConfig {
                repository,
                providers: vec![Arc::new(CompatibleProvider)],
                readiness: None,
                laya: None,
                hardware: None,
            }),
            presence: Some(ownership.config("test", None)),
            ..RuntimeServices::default()
        },
    )
    .unwrap();
    let events = client.events();
    let code = |command| client.send(Command::Code(command)).unwrap();
    while let Ok(event) = events.recv_blocking() {
        match event {
            Event::Models(ModelEvent::CatalogLoaded { cached: false, .. }) => {
                code(CodeCommand::Open {
                    folder: project.to_str().unwrap().into(),
                });
            }
            Event::Code(CodeEvent::Opened(session)) => code(CodeCommand::Send {
                session_id: session.id,
                prompt: REQUEST.into(),
            }),
            Event::Code(CodeEvent::Error(error)) => panic!("{error}"),
            Event::Stopped => break,
            _ => {}
        }
    }
    client.shutdown_blocking().unwrap();
    let slow = std::env::var_os(SLOW).unwrap();
    let slow = slow.to_str().unwrap().parse().unwrap();
    let (_held, never) = std::sync::mpsc::channel::<()>();
    let _ = never.recv_timeout(Duration::from_secs(slow));
    drop(ownership);
}
