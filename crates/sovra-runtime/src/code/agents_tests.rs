//! Two agents on one project, through the real actor, git, model adapter and tool
//! bridge: each starts in its own copy, one writes to the other, and their work is
//! brought into the project.

use super::*;
use sovra_core::code::starting_point::{self, Agreed, NoCopy, StartingPoint};
use sovra_core::code::{AgentStart, PermissionMode};

#[path = "named_skills_tests.rs"]
mod named_skills;
#[cfg(unix)]
#[path = "program_screen_tests.rs"]
mod program_screen;

/// Keep the short test prompts as names. A naming request must neither trigger
/// tool calls nor count as a turn when checking what the coding helper heard.
pub(super) fn naming_reply(request: &http::Request) -> Option<http::Reply> {
    let message = request.body["messages"].as_array()?.last()?;
    let content = &message["content"];
    let prompt = content.as_str().or_else(|| content[0]["text"].as_str())?;
    let (_, body) = prompt.split_once("<message>\n")?;
    let (title, _) = body.split_once("\n</message>")?;
    Some(reply(
        &json!({"role":"assistant","content":title}),
        "stop",
        request.body["stream"] == true,
    ))
}

/// "Write the API" answers at once; "Tell them" looks up the other agent and writes
/// to it; an agent that was written to says it has read it.
fn office() -> http::Server {
    http::Server::concurrent(move |request: &http::Request| {
        if request.path == "/v1/models" {
            return http::Reply::json(
                &json!({"data":[{"id":"goal-model","supported_parameters":["tools"]}]}),
            );
        }
        if let Some(title) = naming_reply(request) {
            return title;
        }
        let messages = request.body["messages"].to_string();
        let stream = request.body["stream"] == true;
        let says = |text: &str| reply(&json!({"role":"assistant","content":text}), "stop", stream);
        let calls = |id: &str, name: &str, arguments: &serde_json::Value| {
            reply(
                &json!({"role":"assistant","tool_calls":[{"index":0,"id":id,"type":"function","function":{"name":name,"arguments":arguments.to_string()}}]}),
                "tool_calls",
                stream,
            )
        };
        if messages.contains("Message from another agent") {
            return says("Read it.");
        }
        if !messages.contains("Tell them") {
            return says("API written.");
        }
        if messages.contains("Delivered.") || messages.contains("Held for the person") {
            return says("Told them.");
        }
        // The id comes from the list, as a real agent has to find it.
        let listed = messages
            .split("\\\"agent\\\\\\\":\\\\\\\"")
            .nth(1)
            .or_else(|| messages.split("\\\"agent\\\":\\\"").nth(1))
            .map(|rest| rest.chars().take(8).collect::<String>());
        match listed {
            Some(agent) => calls(
                "tell-1",
                "message_agent",
                &json!({"agent": agent, "message": "The port is 8080."}),
            ),
            None => calls("list-1", "list_agents", &json!({})),
        }
    })
}

async fn event(client: &crate::Client, want: impl Fn(&CodeEvent) -> bool) -> CodeEvent {
    tokio::time::timeout(Duration::from_secs(20), async {
        loop {
            if let Event::Code(event) = client.events().recv().await.unwrap() {
                if let CodeEvent::Error(message) = &event {
                    panic!("{message}");
                }
                if want(&event) {
                    return event;
                }
            }
        }
    })
    .await
    .expect("event deadline")
}

fn start(project: &Path, prompt: &str, mode: PermissionMode) -> CodeCommand {
    CodeCommand::StartAgent(AgentStart {
        name: None,
        create_folder: false,
        feature: None,
        folder: project.to_string_lossy().into_owned(),
        prompt: prompt.into(),
        engine: None,
        mode,
        own_copy: true,
        starting_point: StartingPoint::Ask,
        surface: sovra_core::code::Surface::Transcript,
        engine_model: None,
    })
}

async fn started(client: &crate::Client) -> CodeSessionSummary {
    match event(client, |event| matches!(event, CodeEvent::Opened(_))).await {
        CodeEvent::Opened(session) => session,
        other => panic!("{other:?}"),
    }
}

async fn ended(client: &crate::Client, id: &str) {
    event(
        client,
        |event| matches!(event, CodeEvent::TurnEnded { session_id, error: None, .. } if session_id == id),
    )
    .await;
}

#[tokio::test]
async fn agents_start_in_their_own_copies_and_write_to_each_other() {
    let root = tempfile::tempdir().unwrap();
    let project = super::super::super::git::tests::repository();
    let folder = project.path().canonicalize().unwrap();
    let server = office();
    let client = model_client(root.path(), &server).await;

    send(
        &client,
        start(&folder, "Write the API", PermissionMode::Manual),
    );
    let api = started(&client).await;
    assert_eq!(api.title, "Write the API");
    assert_eq!(api.project.as_deref(), folder.to_str());
    assert!(api.worktree_root.is_some());
    assert_ne!(api.folder, folder.to_string_lossy());
    ended(&client, &api.id).await;

    // The same words again get a copy of their own, not a refusal.
    send(
        &client,
        start(&folder, "Write the API", PermissionMode::Plan),
    );
    let twin = started(&client).await;
    assert_ne!(twin.folder, api.folder);
    ended(&client, &twin.id).await;
    send(
        &client,
        CodeCommand::Archive {
            session_id: twin.id.clone(),
        },
    );
    event(&client, |event| matches!(event, CodeEvent::Archived { .. })).await;

    send(
        &client,
        start(&folder, "Tell them the port", PermissionMode::Manual),
    );
    let teller = started(&client).await;
    let woken = event(
        &client,
        |event| matches!(event, CodeEvent::TurnStarted { session_id, .. } if *session_id == api.id),
    )
    .await;
    assert!(
        matches!(&woken, CodeEvent::TurnStarted { prompt, .. } if prompt == "From Tell them the port: The port is 8080."),
        "{woken:?}"
    );
    let mut waiting: std::collections::BTreeSet<String> =
        [api.id.clone(), teller.id.clone()].into();
    while !waiting.is_empty() {
        if let CodeEvent::TurnEnded {
            session_id, error, ..
        } = event(&client, |event| {
            matches!(event, CodeEvent::TurnEnded { .. })
        })
        .await
        {
            assert_eq!(error, None);
            waiting.remove(&session_id);
        }
    }
    stop(client).await;
}

#[tokio::test]
async fn a_message_to_an_agent_that_asks_less_waits_for_the_person() {
    let root = tempfile::tempdir().unwrap();
    let project = super::super::super::git::tests::repository();
    let folder = project.path().canonicalize().unwrap();
    let server = office();
    let client = model_client(root.path(), &server).await;
    send(
        &client,
        start(&folder, "Write the API", PermissionMode::Auto),
    );
    let api = started(&client).await;
    ended(&client, &api.id).await;
    send(
        &client,
        start(&folder, "Tell them the port", PermissionMode::Manual),
    );
    let teller = started(&client).await;
    let held = event(
        &client,
        |event| matches!(event, CodeEvent::Inbox { messages, .. } if !messages.is_empty()),
    )
    .await;
    let CodeEvent::Inbox {
        session_id,
        messages,
    } = held
    else {
        panic!("an inbox");
    };
    assert_eq!(session_id, api.id);
    assert_eq!(
        messages[0].delivery,
        sovra_core::code::inbox::Delivery::Held
    );
    ended(&client, &teller.id).await;
    stop(client).await;
}

#[tokio::test]
async fn a_request_that_cannot_start_stays_in_the_box() {
    let root = tempfile::tempdir().unwrap();
    let project = super::super::super::git::tests::repository();
    let client = client_without_files(&root.path().join("code"));
    send(
        &client,
        start(project.path(), "Write the API", PermissionMode::Manual),
    );
    // Nothing can read the project here, so the first request can't go out.
    let mut draft = None;
    let mut errors = Vec::new();
    tokio::time::timeout(Duration::from_secs(20), async {
        while errors.is_empty() {
            match client.events().recv().await.unwrap() {
                Event::Code(CodeEvent::DraftSaved { draft: text, .. }) => draft = Some(text),
                Event::Code(CodeEvent::AgentNotStarted { title, message }) => {
                    assert_eq!(title, "Write the API");
                    errors.push(message);
                }
                _ => {}
            }
        }
    })
    .await
    .expect("an answer");
    assert_eq!(draft.as_deref(), Some("Write the API"), "{errors:?}");
    stop(client).await;
}

/// A folder of the person's own with two files and no history.
fn plain_project(root: &Path) -> std::path::PathBuf {
    let folder = root.canonicalize().unwrap().join("garden");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("index.html"), "<h1>Garden</h1>\n").unwrap();
    std::fs::write(folder.join("plants.txt"), "roses\n").unwrap();
    // A password file: never part of what is saved.
    std::fs::write(folder.join(".env"), "KEY=secret\n").unwrap();
    folder
}

fn start_with(project: &Path, starting_point: StartingPoint) -> CodeCommand {
    CodeCommand::StartAgent(AgentStart {
        name: None,
        create_folder: false,
        feature: None,
        folder: project.to_string_lossy().into_owned(),
        prompt: "Plant the beds".into(),
        engine: None,
        mode: PermissionMode::Manual,
        own_copy: true,
        starting_point,
        surface: sovra_core::code::Surface::Transcript,
        engine_model: None,
    })
}

#[tokio::test]
async fn a_folder_with_no_history_is_asked_about_once_then_each_agent_gets_a_copy() {
    let root = tempfile::tempdir().unwrap();
    let folder = plain_project(root.path());
    let client = client_without_files(&root.path().join("code"));

    send(&client, start_with(&folder, StartingPoint::Ask));
    let asked = event(&client, |event| {
        matches!(
            event,
            CodeEvent::StartingPointNeeded { .. }
                | CodeEvent::Opened(_)
                | CodeEvent::AgentNotStarted { .. }
        )
    })
    .await;
    let CodeEvent::StartingPointNeeded {
        start,
        files,
        private,
        secret,
    } = asked
    else {
        panic!("the person is asked first: {asked:?}");
    };
    assert_eq!((files, private), (2, 1), "the .env is left out and counted");
    assert_eq!(secret, Vec::<String>::new());
    assert_eq!(
        starting_point::question(files),
        "To give each session its own copy, Sovra needs to save a starting point of this folder (2 files). Save it?"
    );
    assert!(
        !folder.join(".git").exists(),
        "nothing is saved before a yes"
    );

    // Yes: the same start again, now allowed to save.
    send(
        &client,
        CodeCommand::StartAgent(AgentStart {
            starting_point: StartingPoint::Save(Agreed::default()),
            ..start
        }),
    );
    let saved = event(&client, |event| {
        matches!(event, CodeEvent::StartingPointSaved { .. })
    })
    .await;
    assert_eq!(
        saved,
        CodeEvent::StartingPointSaved {
            folder: folder.to_string_lossy().into_owned(),
            files: 2
        }
    );
    let first = started(&client).await;
    assert!(first.worktree_root.is_some(), "it works in its own copy");
    assert_eq!(first.project.as_deref(), folder.to_str());

    // The second agent is not asked again.
    send(&client, start_with(&folder, StartingPoint::Ask));
    let second = event(&client, |event| {
        matches!(
            event,
            CodeEvent::StartingPointNeeded { .. } | CodeEvent::Opened(_)
        )
    })
    .await;
    let CodeEvent::Opened(second) = second else {
        panic!("asked twice: {second:?}");
    };
    assert_ne!(second.folder, first.folder);
    assert!(second.worktree_root.is_some());
    stop(client).await;
}

/// A made-up key, in two parts so that no credential check takes this file for a leak.
fn settings_with_a_key() -> String {
    format!("const key = \"{}{}\";\n", "AKIA", "MADEUPKEY0000000")
}

#[tokio::test]
async fn a_password_that_appears_after_the_question_is_asked_about_before_the_save() {
    let root = tempfile::tempdir().unwrap();
    let folder = plain_project(root.path());
    std::fs::write(folder.join("config.js"), settings_with_a_key()).unwrap();
    let client = client_without_files(&root.path().join("code"));
    let question = async || {
        let asked = event(&client, |event| {
            matches!(
                event,
                CodeEvent::StartingPointNeeded { .. }
                    | CodeEvent::StartingPointSaved { .. }
                    | CodeEvent::AgentNotStarted { .. }
            )
        })
        .await;
        match asked {
            CodeEvent::StartingPointNeeded {
                start,
                files,
                secret,
                ..
            } => (start, files, secret),
            other => panic!("the person is asked: {other:?}"),
        }
    };
    send(&client, start_with(&folder, StartingPoint::Ask));
    let (start, files, secret) = question().await;
    assert_eq!((files, secret), (2, vec!["config.js".to_owned()]));

    // While the question is open, a second file gets a key.
    std::fs::write(folder.join("late.js"), settings_with_a_key()).unwrap();
    let agreed = Agreed {
        left_out: vec!["config.js".into()],
        included: Vec::new(),
    };
    send(
        &client,
        CodeCommand::StartAgent(AgentStart {
            starting_point: StartingPoint::Save(agreed.clone()),
            ..start
        }),
    );
    let (again, files, secret) = question().await;
    assert_eq!(again.starting_point, StartingPoint::Save(agreed));
    assert_eq!(files, 2);
    assert_eq!(secret, ["config.js", "late.js"]);
    assert!(!folder.join(".git").exists(), "nothing is saved yet");

    send(
        &client,
        CodeCommand::StartAgent(AgentStart {
            starting_point: StartingPoint::Save(Agreed {
                left_out: vec!["config.js".into()],
                included: vec!["late.js".into()],
            }),
            ..again
        }),
    );
    let session = started(&client).await;
    let copy = Path::new(&session.folder);
    assert!(copy.join("late.js").exists(), "the one the person ticked");
    assert!(!copy.join("config.js").exists());
    stop(client).await;
}

#[tokio::test]
async fn work_with_a_password_in_it_is_brought_in_only_after_a_yes_that_names_it() {
    use sovra_core::code::bring_in::{self, Blocked};
    let root = tempfile::tempdir().unwrap();
    let project = super::super::super::git::tests::repository();
    let folder = project.path().canonicalize().unwrap();
    let server = office();
    let client = model_client(root.path(), &server).await;
    send(
        &client,
        start(&folder, "Write the header", PermissionMode::Manual),
    );
    let agent = started(&client).await;
    ended(&client, &agent.id).await;
    let config = Path::new(&agent.folder).join("config.js");
    std::fs::write(&config, settings_with_a_key()).unwrap();
    let bring = |include: &[&str]| CodeCommand::BringIn {
        session_id: agent.id.clone(),
        include: include.iter().map(|&path| path.to_owned()).collect(),
    };
    let outcome = async || {
        event(&client, |event| {
            matches!(
                event,
                CodeEvent::NotBroughtIn { .. }
                    | CodeEvent::BroughtIn { .. }
                    | CodeEvent::ProjectChangesSaved { .. }
                    | CodeEvent::GitFailed { .. }
            )
        })
        .await
    };
    send(&client, bring(&[]));
    assert_eq!(
        outcome().await,
        CodeEvent::NotBroughtIn {
            session_id: agent.id.clone(),
            blocked: Blocked::Secret {
                files: vec!["config.js".into()],
            },
        }
    );
    assert!(!folder.join("config.js").exists());

    // The project's own unsaved change to that file holds a key too. Saving it
    // without having been told about the key is refused.
    std::fs::write(folder.join("config.js"), settings_with_a_key()).unwrap();
    let save = |secret: &[&str]| CodeCommand::SaveProjectChanges {
        session_id: agent.id.clone(),
        files: vec!["config.js".into()],
        secret: secret.iter().map(|&path| path.to_owned()).collect(),
    };
    send(&client, save(&[]));
    assert_eq!(
        outcome().await,
        CodeEvent::GitFailed {
            session_id: agent.id.clone(),
            message: bring_in::CHANGED.into(),
        }
    );
    std::fs::remove_file(folder.join("config.js")).unwrap();

    send(&client, bring(&["config.js"]));
    let brought = outcome().await;
    assert!(
        matches!(brought, CodeEvent::BroughtIn { .. }),
        "{brought:?}"
    );
    assert!(folder.join("config.js").exists());
    stop(client).await;
}

#[tokio::test]
async fn a_start_nobody_can_be_asked_about_says_why_and_saves_nothing() {
    let root = tempfile::tempdir().unwrap();
    let folder = plain_project(root.path());
    let client = client_without_files(&root.path().join("code"));
    // From a phone: nobody is there to answer the question.
    send(&client, start_with(&folder, StartingPoint::Never));
    let refused = event(&client, |event| {
        matches!(
            event,
            CodeEvent::AgentNotStarted { .. }
                | CodeEvent::StartingPointNeeded { .. }
                | CodeEvent::Opened(_)
        )
    })
    .await;
    assert_eq!(
        refused,
        CodeEvent::AgentNotStarted {
            title: "Plant the beds".into(),
            message: NoCopy::NothingSaved.words(),
        }
    );
    assert!(!folder.join(".git").exists());

    // A folder that cannot be copied at all says so with the start that was asked,
    // so the page can offer to start it without a copy.
    let inner = folder.join("beds");
    std::fs::create_dir_all(&inner).unwrap();
    let init = std::process::Command::new("git")
        .arg("-C")
        .arg(&folder)
        .args(["init", "--quiet"])
        .status()
        .unwrap();
    assert!(init.success());
    send(&client, start_with(&inner, StartingPoint::Ask));
    let refused = event(&client, |event| {
        matches!(
            event,
            CodeEvent::CopyNotPossible { .. }
                | CodeEvent::StartingPointNeeded { .. }
                | CodeEvent::Opened(_)
        )
    })
    .await;
    let CodeEvent::CopyNotPossible { start, reason } = refused else {
        panic!("{refused:?}");
    };
    assert!(start.own_copy);
    assert_eq!(start.folder, inner.to_string_lossy());
    assert_eq!(
        reason,
        NoCopy::InsideAnotherProject {
            project: "garden".into()
        }
        .words()
    );
    assert!(!inner.join(".git").exists());
    stop(client).await;
}

#[tokio::test]
async fn work_that_clashes_is_named_and_its_agent_is_asked_to_fit_it() {
    use sovra_core::code::bring_in::{self, Blocked};
    let root = tempfile::tempdir().unwrap();
    let project = super::super::super::git::tests::repository();
    let folder = project.path().canonicalize().unwrap();
    let server = office();
    let client = model_client(root.path(), &server).await;
    let mut agents = Vec::new();
    for title in ["Write the header", "Write the footer"] {
        send(&client, start(&folder, title, PermissionMode::Manual));
        let agent = started(&client).await;
        ended(&client, &agent.id).await;
        agents.push(agent);
    }
    let (header, footer) = (&agents[0], &agents[1]);
    // Each changed the same line of the same file in its own copy.
    std::fs::write(Path::new(&header.folder).join("README.md"), "header\n").unwrap();
    std::fs::write(Path::new(&footer.folder).join("README.md"), "footer\n").unwrap();

    send(
        &client,
        CodeCommand::BringIn {
            session_id: header.id.clone(),
            include: Vec::new(),
        },
    );
    event(&client, |event| {
        matches!(event, CodeEvent::BroughtIn { session_id, .. } if *session_id == header.id)
    })
    .await;
    // The project has moved on from the other copy, and its card is told.
    event(&client, |event| {
        matches!(event, CodeEvent::CopyBehind { session_id, behind: true } if *session_id == footer.id)
    })
    .await;

    send(
        &client,
        CodeCommand::BringIn {
            session_id: footer.id.clone(),
            include: Vec::new(),
        },
    );
    // The card forgets how the last try went as soon as this one starts.
    event(&client, |event| {
        matches!(event, CodeEvent::CopyWorkStarted { session_id } if *session_id == footer.id)
    })
    .await;
    let blocked = event(&client, |event| {
        matches!(event, CodeEvent::NotBroughtIn { session_id, .. } if *session_id == footer.id)
            || matches!(event, CodeEvent::GitFailed { session_id, .. } if *session_id == footer.id)
    })
    .await;
    assert_eq!(
        blocked,
        CodeEvent::NotBroughtIn {
            session_id: footer.id.clone(),
            blocked: Blocked::Clash {
                files: vec!["README.md".into()],
                agents: vec!["Write the header".into()],
            },
        }
    );
    assert_eq!(
        std::fs::read_to_string(folder.join("README.md")).unwrap(),
        "header\n",
        "the project is as it was"
    );

    // Saving the project's own changes: only what is unsaved there, and only once
    // the person has seen it.
    send(
        &client,
        CodeCommand::SaveProjectChanges {
            session_id: footer.id.clone(),
            files: vec!["nothing.txt".into()],
            secret: Vec::new(),
        },
    );
    let refused = event(&client, |event| {
        matches!(event, CodeEvent::GitFailed { session_id, .. } if *session_id == footer.id)
    })
    .await;
    assert!(
        matches!(&refused, CodeEvent::GitFailed { message, .. } if message.contains("different now")),
        "{refused:?}"
    );
    std::fs::write(folder.join("notes.txt"), "mine\n").unwrap();
    send(
        &client,
        CodeCommand::SaveProjectChanges {
            session_id: footer.id.clone(),
            files: vec!["notes.txt".into()],
            secret: Vec::new(),
        },
    );
    event(&client, |event| {
        matches!(event, CodeEvent::ProjectChangesSaved { session_id, files: 1 } if *session_id == footer.id)
    })
    .await;

    // The button: Sovra's own request, shown as one plain line.
    send(
        &client,
        CodeCommand::FitToProject {
            session_id: footer.id.clone(),
        },
    );
    let asked = event(&client, |event| {
        matches!(event, CodeEvent::TurnStarted { session_id, .. } if *session_id == footer.id)
    })
    .await;
    assert!(
        matches!(&asked, CodeEvent::TurnStarted { prompt, .. } if prompt == bring_in::FIT_SHOWN || prompt.contains("README.md")),
        "{asked:?}"
    );
    ended(&client, &footer.id).await;
    stop(client).await;
}

#[tokio::test]
async fn starting_an_agent_never_creates_a_missing_project_without_consent() {
    let root = tempfile::tempdir().unwrap();
    let client = client_without_files(&root.path().join("code"));
    let folder = root.path().join("garden");
    send(
        &client,
        start(&folder, "Add flowers", PermissionMode::Manual),
    );
    let answer = event(&client, |event| {
        matches!(
            event,
            CodeEvent::AgentFolderMissing { .. }
                | CodeEvent::AgentNotStarted { .. }
                | CodeEvent::Opened(_)
        )
    })
    .await;
    let CodeEvent::AgentFolderMissing { start } = answer else {
        panic!("{answer:?}")
    };
    assert_eq!(start.prompt, "Add flowers");
    assert!(!folder.exists());
    send(
        &client,
        CodeCommand::StartAgent(AgentStart {
            create_folder: true,
            ..start
        }),
    );
    event(&client, |event| {
        matches!(
            event,
            CodeEvent::StartingPointNeeded { .. }
                | CodeEvent::CopyNotPossible { .. }
                | CodeEvent::AgentNotStarted { .. }
        )
    })
    .await;
    assert!(folder.is_dir());
    stop(client).await;
}

#[tokio::test]
async fn git_refresh_clears_stale_bring_in_after_copy_changes_are_merged() {
    let root = tempfile::tempdir().unwrap();
    let project = super::super::super::git::tests::repository();
    let folder = project.path().canonicalize().unwrap();
    let server = office();
    let client = model_client(root.path(), &server).await;
    send(&client, start(&folder, "TaskBoard", PermissionMode::Manual));
    let worker = started(&client).await;
    ended(&client, &worker.id).await;
    std::fs::write(
        Path::new(&worker.folder).join("TaskBoard.jsx"),
        "export default () => null;\n",
    )
    .unwrap();

    send(
        &client,
        CodeCommand::BringIn {
            session_id: worker.id.clone(),
            include: Vec::new(),
        },
    );
    event(&client, |event| {
        matches!(event, CodeEvent::BroughtIn { session_id, .. } if *session_id == worker.id)
    })
    .await;

    // Simulate a follow-up turn that changes no files; GitRefresh reconciles the copy.
    send(
        &client,
        CodeCommand::GitRefresh {
            session_id: worker.id.clone(),
        },
    );
    let refreshed = event(&client, |event| {
        matches!(event, CodeEvent::CopyChanges { session_id, .. } if *session_id == worker.id)
    })
    .await;
    assert_eq!(
        refreshed,
        CodeEvent::CopyChanges {
            session_id: worker.id.clone(),
            files: Vec::new(),
        }
    );
    stop(client).await;
}
