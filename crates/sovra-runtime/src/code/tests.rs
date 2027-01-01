mod project_links;

use std::{path::Path, time::Duration};

use sovra_core::{
    AgentConfig, Command, Event,
    code::{CodeCommand, CodeEvent, CodeSessionSummary, PermissionMode},
};

use super::CodeConfig;

fn client(root: &Path) -> crate::Client {
    client_with_globals(root, Vec::new())
}

fn client_with_globals(root: &Path, global_instructions: Vec<std::path::PathBuf>) -> crate::Client {
    client_full(
        root,
        global_instructions,
        Some(std::sync::Arc::new(super::turn::tests::Memory::default())),
    )
}

/// Sessions open, but the helper can't work: the "no file access" error path.
fn client_without_files(root: &Path) -> crate::Client {
    client_full(root, Vec::new(), None)
}

fn client_full(
    root: &Path,
    global_instructions: Vec<std::path::PathBuf>,
    files: Option<std::sync::Arc<dyn sovra_core::code::ProjectFiles>>,
) -> crate::Client {
    crate::start_with_services(
        "test",
        AgentConfig::default(),
        crate::RuntimeServices {
            code: Some(CodeConfig {
                directory: root.to_owned(),
                files,
                global_instructions,
                global_commands: None,
                global_config: None,
                variables: std::sync::Arc::default(),
                projects: Some(root.join("projects")),
                skill_files: None,
                home: None,
                skill_library: None,
                agent_files: None,
            }),
            ..crate::RuntimeServices::default()
        },
    )
    .unwrap()
}

/// Git status reports and command lists arrive beside the session events; tests of
/// session behaviour skip them, and the git and slash tests read them with
/// [`next_git`] and [`next_slash`].
fn is_git(event: &CodeEvent) -> bool {
    matches!(
        event,
        CodeEvent::Git { .. }
            | CodeEvent::Committed { .. }
            | CodeEvent::GitFailed { .. }
            // The count that follows a save or a turn; `changes_tests.rs` reads it.
            | CodeEvent::Changes { .. }
            | CodeEvent::ChangesUnread { .. }
            // The steps of a plan and the pull requests; `ship_tests.rs` reads them.
            | CodeEvent::Shipping { .. }
            | CodeEvent::PullRequests { .. }
            | CodeEvent::SlashCommandsLoaded { .. }
            | CodeEvent::AgentsListed { .. }
            | CodeEvent::SuggestedServices { .. }
            | CodeEvent::EnginesFound { .. }
            | CodeEvent::EngineInstall { .. }
            // What Run would start; `live_output/tests.rs` reads it.
            | CodeEvent::LiveOutput { .. }
    )
}

async fn next_matching(client: &crate::Client, want: fn(&CodeEvent) -> bool) -> CodeEvent {
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            if let Event::Code(event) = client.events().recv().await.unwrap()
                && want(&event)
            {
                return event;
            }
        }
    })
    .await
    .expect("Code event deadline")
}

/// The next event about the agents; the saved project choice that follows an
/// opened agent is looked at on its own (`projects_tests`).
async fn next(client: &crate::Client) -> CodeEvent {
    next_matching(client, |event| {
        !is_git(event) && !matches!(event, CodeEvent::Projects(_) | CodeEvent::ModelInUse { .. })
    })
    .await
}

/// A new agent takes its name from the first request, even if setup then fails.
async fn first_title(client: &crate::Client, session: &CodeSessionSummary, prompt: &str) {
    assert_eq!(
        next(client).await,
        CodeEvent::Renamed {
            session_id: session.id.clone(),
            title: sovra_core::code::board::title_for(prompt),
        }
    );
}

async fn next_git(client: &crate::Client) -> CodeEvent {
    next_matching(client, |event| {
        matches!(
            event,
            CodeEvent::Git { .. } | CodeEvent::Committed { .. } | CodeEvent::GitFailed { .. }
        )
    })
    .await
}

async fn next_slash(client: &crate::Client) -> Vec<sovra_core::code::SlashCommand> {
    match next_matching(client, |event| {
        matches!(event, CodeEvent::SlashCommandsLoaded { .. })
    })
    .await
    {
        CodeEvent::SlashCommandsLoaded { commands, .. } => commands,
        other => panic!("{other:?}"),
    }
}

fn send(client: &crate::Client, command: CodeCommand) {
    client.send(Command::Code(command)).unwrap();
}

async fn stop(client: crate::Client) {
    tokio::task::spawn_blocking(move || client.shutdown_blocking().unwrap())
        .await
        .unwrap();
}

pub(super) async fn open(client: &crate::Client, project: &Path) -> CodeSessionSummary {
    send(
        client,
        CodeCommand::Open {
            folder: project.to_str().unwrap().to_owned(),
        },
    );
    let CodeEvent::Opened(session) = next(client).await else {
        panic!("Expected a saved session");
    };
    assert!(
        matches!(next(client).await, CodeEvent::InstructionsLoaded { session_id, .. } if session_id == session.id)
    );
    session
}

async fn load(client: &crate::Client) -> Vec<CodeSessionSummary> {
    send(client, CodeCommand::Load);
    let CodeEvent::Loaded {
        sessions,
        sandboxed,
    } = next(client).await
    else {
        panic!("Expected session list");
    };
    assert!(!sandboxed);
    sessions
}

#[tokio::test]
async fn a_new_project_is_offered_a_free_folder_and_nothing_is_made_until_it_is_accepted() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("code");
    let client = client(&root);
    let projects = root.join("projects");
    let suggested = async |name: &str| {
        send(&client, CodeCommand::SuggestFolder { name: name.into() });
        match next(&client).await {
            CodeEvent::FolderSuggested {
                name: answered,
                folder,
            } => {
                assert_eq!(answered, name);
                std::path::PathBuf::from(folder)
            }
            other => panic!("{other:?}"),
        }
    };
    assert_eq!(suggested("garden-club").await, projects.join("garden-club"));
    assert!(!projects.exists(), "asking where to save makes no folder");
    // A folder that is already there holds someone's files: it is never offered.
    std::fs::create_dir_all(projects.join("garden-club")).unwrap();
    std::fs::write(projects.join("garden-club-2"), "a file, not a folder").unwrap();
    assert_eq!(
        suggested("garden-club").await,
        projects.join("garden-club-3")
    );
    assert!(!projects.join("garden-club-3").exists());
    // Accepting the suggestion is what makes the folder and opens the project.
    let session = open(&client, &projects.join("garden-club-3")).await;
    assert!(projects.join("garden-club-3").is_dir());
    assert_eq!(
        Path::new(&session.folder).file_name(),
        Some(std::ffi::OsStr::new("garden-club-3"))
    );
    // A name that is not one plain folder name is not answered at all.
    for name in ["../outside", "/etc", "a/b", ""] {
        send(&client, CodeCommand::SuggestFolder { name: name.into() });
    }
    assert_eq!(load(&client).await.len(), 1);
    assert!(!temp.path().join("outside").exists());
    stop(client).await;
}

#[tokio::test]
async fn invalid_policy_is_visible_and_blocks_opening_or_sending_until_repaired() {
    let temp = tempfile::tempdir().unwrap();
    let client = client(&temp.path().join("code"));
    let config = temp.path().join("opencode.json");
    std::fs::write(&config, r#"{"policies":[{"effect":"deny"}]}"#).unwrap();
    send(
        &client,
        CodeCommand::Open {
            folder: temp.path().to_str().unwrap().into(),
        },
    );
    assert!(
        matches!(next(&client).await, CodeEvent::Error(message) if message.contains("policies") && message.contains("opencode.json"))
    );
    std::fs::write(&config, "{}").unwrap();
    let session = open(&client, temp.path()).await;
    std::fs::write(&config, "{ broken").unwrap();
    send(
        &client,
        CodeCommand::Send {
            session_id: session.id.clone(),
            prompt: "Do nothing".into(),
        },
    );
    first_title(&client, &session, "Do nothing").await;
    assert!(
        matches!(next(&client).await, CodeEvent::Error(message) if message.contains("opencode.json"))
    );
    std::fs::write(&config, "{}").unwrap();
    send(
        &client,
        CodeCommand::Send {
            session_id: session.id,
            prompt: "Do nothing".into(),
        },
    );
    assert!(matches!(next(&client).await, CodeEvent::TurnStarted { .. }));
    assert!(matches!(next(&client).await, CodeEvent::TurnEnded { .. }));
    stop(client).await;
}

#[tokio::test]
async fn sessions_survive_restart_and_archive_is_reversible() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("code");
    let first = client(&root);
    let a = open(&first, temp.path()).await;
    let b = open(&first, temp.path()).await;
    assert_ne!(
        a.id, b.id,
        "Parallel sessions in the same folder keep separate identities"
    );
    send(
        &first,
        CodeCommand::Rename {
            session_id: a.id.clone(),
            title: "  Fix the parser  ".into(),
        },
    );
    assert_eq!(
        next(&first).await,
        CodeEvent::Renamed {
            session_id: a.id.clone(),
            title: "Fix the parser".into()
        }
    );
    send(
        &first,
        CodeCommand::SetMode {
            session_id: a.id.clone(),
            mode: PermissionMode::Plan,
        },
    );
    assert_eq!(
        next(&first).await,
        CodeEvent::ModeChanged {
            session_id: a.id.clone(),
            mode: PermissionMode::Plan
        }
    );
    send(
        &first,
        CodeCommand::Archive {
            session_id: a.id.clone(),
        },
    );
    assert_eq!(
        next(&first).await,
        CodeEvent::Archived {
            session_id: a.id.clone()
        }
    );
    stop(first).await;

    let second = client(&root);
    let saved = load(&second).await;
    assert_eq!(saved[0].id, b.id);
    assert!(saved[1].archived);
    assert_eq!(saved[1].title, "Fix the parser");
    assert_eq!(saved[1].mode, PermissionMode::Plan);
    std::fs::write(temp.path().join("AGENTS.md"), "Use the new project rules").unwrap();
    send(
        &second,
        CodeCommand::Resume {
            session_id: a.id.clone(),
        },
    );
    let CodeEvent::Opened(resumed) = next(&second).await else {
        panic!("Expected resumed session");
    };
    assert!(!resumed.archived);
    assert_eq!(resumed.id, a.id);
    let CodeEvent::InstructionsLoaded { files, .. } = next(&second).await else {
        panic!("Expected fresh instructions");
    };
    assert_eq!(files[0].text, "Use the new project rules");
    assert_eq!(load(&second).await[0].id, a.id);
    stop(second).await;
}

#[tokio::test]
async fn accepted_edits_are_drained_on_shutdown() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("code");
    let first = client(&root);
    let session = open(&first, temp.path()).await;
    for title in ["First", "Second", "Last accepted title"] {
        send(
            &first,
            CodeCommand::Rename {
                session_id: session.id.clone(),
                title: title.into(),
            },
        );
    }
    stop(first).await;
    let second = client(&root);
    assert_eq!(load(&second).await[0].title, "Last accepted title");
    stop(second).await;
}

#[tokio::test]
async fn model_and_drafts_are_separate_per_session_and_survive_shutdown() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("code");
    let first = client(&root);
    let a = open(&first, temp.path()).await;
    let b = open(&first, temp.path()).await;
    let model = Some(sovra_core::models::ModelKey {
        connection_id: "local".into(),
        model_id: "org/coder:latest".into(),
    });
    send(
        &first,
        CodeCommand::SetModel {
            session_id: a.id.clone(),
            model: model.clone(),
        },
    );
    assert_eq!(
        next(&first).await,
        CodeEvent::ModelChanged {
            session_id: a.id.clone(),
            model: model.clone()
        }
    );
    for (id, draft) in [
        (&a.id, "first"),
        (&b.id, "別の下書き"),
        (&a.id, "final\nline"),
    ] {
        send(
            &first,
            CodeCommand::SaveDraft {
                session_id: id.clone(),
                draft: draft.into(),
            },
        );
    }
    stop(first).await;
    let second = client(&root);
    let saved = load(&second).await;
    assert_eq!(saved[0].id, b.id);
    assert_eq!(saved[0].draft, "別の下書き");
    assert_eq!(saved[0].model, None);
    assert_eq!(saved[1].id, a.id);
    assert_eq!(saved[1].draft, "final\nline");
    assert_eq!(saved[1].model, model);
    stop(second).await;
}

#[tokio::test]
async fn failed_and_oversized_drafts_preserve_the_last_save_and_can_retry() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("code");
    let client = client(&root);
    let session = open(&client, temp.path()).await;
    let save = |draft: String| CodeCommand::SaveDraft {
        session_id: session.id.clone(),
        draft,
    };
    send(&client, save("Saved".into()));
    assert!(matches!(next(&client).await, CodeEvent::DraftSaved { draft, .. } if draft == "Saved"));
    send(
        &client,
        save("x".repeat(sovra_core::code::MAX_DRAFT_BYTES + 1)),
    );
    assert!(
        matches!(next(&client).await, CodeEvent::DraftFailed { session_id, .. } if session_id == session.id)
    );
    let path = root.join("sessions.json");
    let backup = root.join("preserved.json");
    std::fs::rename(&path, &backup).unwrap();
    std::fs::create_dir(&path).unwrap();
    send(&client, save("Retry me".into()));
    assert!(
        matches!(next(&client).await, CodeEvent::DraftFailed { session_id, message } if session_id == session.id && message.contains("save"))
    );
    assert_eq!(load(&client).await[0].draft, "Saved");
    std::fs::remove_dir(&path).unwrap();
    std::fs::rename(&backup, &path).unwrap();
    send(&client, save("Retry me".into()));
    assert!(
        matches!(next(&client).await, CodeEvent::DraftSaved { draft, .. } if draft == "Retry me")
    );
    stop(client).await;
}

#[tokio::test]
async fn older_metadata_without_model_or_draft_loads_without_rewriting() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("code");
    let first = client(&root);
    let session = open(&first, temp.path()).await;
    stop(first).await;
    let path = root.join("sessions.json");
    let mut saved: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    let entry = saved["sessions"][0].as_object_mut().unwrap();
    entry.remove("model");
    entry.remove("draft");
    let bytes = serde_json::to_vec(&saved).unwrap();
    std::fs::write(&path, &bytes).unwrap();
    let second = client(&root);
    assert_eq!(load(&second).await, [session]);
    assert_eq!(std::fs::read(&path).unwrap(), bytes);
    stop(second).await;
}

#[tokio::test]
async fn bypass_is_rejected_and_saved_elevation_is_not_restored() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("code");
    let first = client(&root);
    let session = open(&first, temp.path()).await;
    send(
        &first,
        CodeCommand::SetMode {
            session_id: session.id,
            mode: PermissionMode::Bypass,
        },
    );
    assert!(matches!(next(&first).await, CodeEvent::Error(text) if text.contains("sandbox")));
    assert_eq!(load(&first).await[0].mode, PermissionMode::Manual);
    stop(first).await;
    let path = root.join("sessions.json");
    let mut saved: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    saved["sessions"][0]["mode"] = "Bypass".into();
    std::fs::write(&path, serde_json::to_vec(&saved).unwrap()).unwrap();
    let second = client(&root);
    assert_eq!(load(&second).await[0].mode, PermissionMode::Manual);
    stop(second).await;
}

#[tokio::test]
async fn invalid_requests_preserve_the_last_acknowledged_state() {
    let temp = tempfile::tempdir().unwrap();
    let client = client(&temp.path().join("code"));
    let session = open(&client, temp.path()).await;
    for title in ["", "\n ", "bad\nname", &"x".repeat(201)] {
        send(
            &client,
            CodeCommand::Rename {
                session_id: session.id.clone(),
                title: title.into(),
            },
        );
        assert!(matches!(next(&client).await, CodeEvent::Error(_)));
    }
    // A missing folder is created on purpose; only a non-absolute path is refused.
    send(
        &client,
        CodeCommand::Open {
            folder: "relative".into(),
        },
    );
    assert!(matches!(next(&client).await, CodeEvent::Error(_)));
    send(
        &client,
        CodeCommand::Resume {
            session_id: "unknown".into(),
        },
    );
    assert!(matches!(next(&client).await, CodeEvent::Error(_)));
    assert_eq!(load(&client).await, [session]);
    stop(client).await;
}

#[tokio::test]
async fn failed_save_never_reports_success_or_mutates_the_session() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("code");
    let client = client(&root);
    let session = open(&client, temp.path()).await;
    let saved = root.join("sessions.json");
    let backup = root.join("preserved.json");
    std::fs::rename(&saved, &backup).unwrap();
    std::fs::create_dir(&saved).unwrap();
    send(
        &client,
        CodeCommand::Rename {
            session_id: session.id.clone(),
            title: "Must not be acknowledged".into(),
        },
    );
    assert!(matches!(next(&client).await, CodeEvent::Error(text) if text.contains("save")));
    assert_eq!(load(&client).await, [session]);
    std::fs::remove_dir(&saved).unwrap();
    std::fs::rename(&backup, &saved).unwrap();
    stop(client).await;
}

#[tokio::test]
async fn corruption_and_future_versions_are_preserved_and_can_be_retried() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("code");
    let first = client(&root);
    open(&first, temp.path()).await;
    stop(first).await;
    let path = root.join("sessions.json");
    let original = std::fs::read(&path).unwrap();
    for invalid in [
        b"not json".to_vec(),
        br#"{"version":999,"sessions":[]}"#.to_vec(),
    ] {
        std::fs::write(&path, &invalid).unwrap();
        let second = client(&root);
        send(
            &second,
            CodeCommand::Open {
                folder: temp.path().to_str().unwrap().into(),
            },
        );
        assert!(matches!(next(&second).await, CodeEvent::Error(_)));
        assert_eq!(std::fs::read(&path).unwrap(), invalid);
        std::fs::write(&path, &original).unwrap();
        assert_eq!(load(&second).await.len(), 1);
        stop(second).await;
    }
}

#[tokio::test]
async fn a_second_runtime_cannot_overwrite_the_first_and_can_retry_after_it_closes() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("code");
    let first = client(&root);
    let saved = open(&first, temp.path()).await;
    let second = client(&root);
    send(&second, CodeCommand::Load);
    assert!(
        matches!(next(&second).await, CodeEvent::Error(text) if text.contains("Another Sovra has your coding work open"))
    );
    stop(first).await;
    assert_eq!(load(&second).await, [saved]);
    stop(second).await;
}

#[tokio::test]
async fn missing_project_does_not_destroy_a_saved_session() {
    let temp = tempfile::tempdir().unwrap();
    let project = temp.path().join("project");
    std::fs::create_dir(&project).unwrap();
    let client = client(&temp.path().join("code"));
    let saved = open(&client, &project).await;
    std::fs::remove_dir(project).unwrap();
    send(
        &client,
        CodeCommand::Resume {
            session_id: saved.id.clone(),
        },
    );
    assert!(matches!(next(&client).await, CodeEvent::Error(text) if text.contains("unavailable")));
    assert_eq!(load(&client).await, [saved]);
    stop(client).await;
}

#[tokio::test]
async fn terminal_permissions_stay_in_the_terminal_without_a_hook() {
    let temp = tempfile::tempdir().unwrap();
    let client = client(&temp.path().join("code"));
    for enable in [true, false] {
        send(
            &client,
            CodeCommand::TerminalSetup {
                provider: sovra_core::code::terminal_agents::Provider::Claude,
                enable,
            },
        );
        assert!(
            matches!(next(&client).await, CodeEvent::Error(message) if message.contains("own terminal"))
        );
    }
    stop(client).await;
}

#[cfg(unix)]
#[tokio::test]
async fn persisted_sessions_are_owner_private() {
    use std::os::unix::fs::PermissionsExt as _;
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("code");
    let client = client(&root);
    open(&client, temp.path()).await;
    for path in [
        &root,
        &root.join("sessions.json"),
        &root.join("sessions.lock"),
    ] {
        assert_eq!(
            std::fs::metadata(path).unwrap().permissions().mode() & 0o077,
            0
        );
    }
    stop(client).await;
}

#[tokio::test]
async fn configured_worktrees_survive_restart_and_remove_only_the_owned_tree() {
    let repo = super::git::tests::repository();
    let temp = tempfile::tempdir().unwrap();
    let data = temp.path().join("code");
    let custom = temp.path().join("custom-worktrees");
    std::fs::write(
        repo.path().join("opencode.json"),
        serde_json::to_vec(&serde_json::json!({"worktree":{"directory":custom}})).unwrap(),
    )
    .unwrap();
    let first = client(&data);
    let source = open(&first, repo.path()).await;
    send(
        &first,
        CodeCommand::NewWorktree {
            session_id: source.id,
            branch: "feat/custom".into(),
        },
    );
    let CodeEvent::Opened(created) = next_matching(&first, |event| {
        matches!(
            event,
            CodeEvent::Opened(_) | CodeEvent::Error(_) | CodeEvent::GitFailed { .. }
        )
    })
    .await
    else {
        panic!("configured worktree should open");
    };
    assert_eq!(
        std::fs::canonicalize(&created.folder).unwrap(),
        std::fs::canonicalize(custom.join("feat-custom")).unwrap()
    );
    stop(first).await;
    let second = client(&data);
    send(
        &second,
        CodeCommand::Resume {
            session_id: created.id.clone(),
        },
    );
    next_matching(&second, |event| matches!(event, CodeEvent::Opened(_))).await;
    let uncommitted = Path::new(&created.folder).join("uncommitted.txt");
    std::fs::write(&uncommitted, "Keep this work").unwrap();
    send(
        &second,
        CodeCommand::RemoveWorktree {
            session_id: created.id.clone(),
        },
    );
    let refusal = next_matching(&second, |event| {
        matches!(
            event,
            CodeEvent::Archived { .. } | CodeEvent::GitFailed { .. } | CodeEvent::Error(_)
        )
    })
    .await;
    assert!(
        matches!(refusal, CodeEvent::GitFailed { .. }),
        "{refusal:?}"
    );
    assert!(uncommitted.exists());
    std::fs::remove_file(uncommitted).unwrap();
    send(
        &second,
        CodeCommand::RemoveWorktree {
            session_id: created.id.clone(),
        },
    );
    let event = next_matching(&second, |event| {
        matches!(
            event,
            CodeEvent::Archived { .. } | CodeEvent::GitFailed { .. } | CodeEvent::Error(_)
        )
    })
    .await;
    assert!(matches!(event, CodeEvent::Archived { .. }), "{event:?}");
    assert!(!Path::new(&created.folder).exists());
    assert!(repo.path().join("README.md").exists());
    stop(second).await;
}

#[tokio::test]
async fn snapshots_false_does_not_capture_the_project_before_a_request() {
    let temp = tempfile::tempdir().unwrap();
    let project = temp.path().join("project");
    let data = temp.path().join("code");
    std::fs::create_dir(&project).unwrap();
    std::fs::write(project.join("opencode.json"), r#"{"snapshots":false}"#).unwrap();
    std::fs::write(project.join("private-work.txt"), "Do not keep a backup").unwrap();
    let client = client(&data);
    let session = open(&client, &project).await;
    send(
        &client,
        CodeCommand::Send {
            session_id: session.id,
            prompt: "Explain the project".into(),
        },
    );
    next_matching(&client, |event| {
        matches!(event, CodeEvent::TurnEnded { .. })
    })
    .await;
    assert!(
        !data.join("snapshot").exists(),
        "snapshots:false must take effect before model preparation"
    );
    stop(client).await;
}

#[tokio::test]
async fn sending_without_file_access_explains_the_problem() {
    let temp = tempfile::tempdir().unwrap();
    let client = client_without_files(&temp.path().join("code"));
    let session = open(&client, temp.path()).await;
    send(
        &client,
        CodeCommand::Send {
            session_id: session.id.clone(),
            prompt: "Explain this project".into(),
        },
    );
    first_title(&client, &session, "Explain this project").await;
    // Without project file access the helper can't start; the reason is shown.
    let event = next(&client).await;
    assert!(
        matches!(&event, CodeEvent::Error(message) if message.contains("Project file access")),
        "{event:?}"
    );
    stop(client).await;
}

#[tokio::test]
async fn one_click_board_projects_open_with_the_board_chosen() {
    let temp = tempfile::tempdir().unwrap();
    let client = client(&temp.path().join("code"));
    send(
        &client,
        CodeCommand::NewBoardProject {
            model: "raspberry-pi".into(),
            address: None,
            exact: None,
        },
    );
    let CodeEvent::Opened(first) = next(&client).await else {
        panic!("Expected a new session");
    };
    assert!(
        first.folder.ends_with("Raspberry Pi project"),
        "{}",
        first.folder
    );
    let device = first.device.clone().expect("board chosen");
    assert_eq!(device.model, "raspberry-pi");
    assert_eq!(device.address, "pi@raspberrypi.local");
    assert!(matches!(
        next(&client).await,
        CodeEvent::InstructionsLoaded { .. }
    ));
    send(
        &client,
        CodeCommand::NewBoardProject {
            model: "raspberry-pi".into(),
            address: None,
            exact: None,
        },
    );
    let CodeEvent::Opened(second) = next(&client).await else {
        panic!("Expected a second session");
    };
    assert!(
        second.folder.ends_with("Raspberry Pi project 2"),
        "{}",
        second.folder
    );
    stop(client).await;
}

#[tokio::test]
async fn sessions_report_git_status_commit_and_open_new_worktrees() {
    let temp = tempfile::tempdir().unwrap();
    let repo = super::git::tests::repository();
    let client = client(&temp.path().join("code"));

    let session = open(&client, repo.path()).await;
    let CodeEvent::Git { session_id, status } = next_git(&client).await else {
        panic!("Expected the opening status");
    };
    assert_eq!(session_id, session.id);
    let status = status.expect("a repository");
    assert_eq!(status.branch.as_deref(), Some("main"));
    assert!(!status.dirty());

    std::fs::write(repo.path().join("change.rs"), "\n").unwrap();
    send(
        &client,
        CodeCommand::GitCommit {
            session_id: session.id.clone(),
            message: "Add change".into(),
        },
    );
    let CodeEvent::Git { status, .. } = next_git(&client).await else {
        panic!("Expected the status after committing");
    };
    let clean = status.expect("a repository");
    assert!(!clean.dirty());
    assert!(
        matches!(next_git(&client).await, CodeEvent::Committed { commit, .. } if clean.commit.as_deref() == Some(commit.as_str()))
    );

    send(
        &client,
        CodeCommand::GitCommit {
            session_id: session.id.clone(),
            message: "Nothing".into(),
        },
    );
    assert!(matches!(next_git(&client).await, CodeEvent::Git { .. }));
    assert!(matches!(
        next_git(&client).await,
        CodeEvent::GitFailed { .. }
    ));

    send(
        &client,
        CodeCommand::SetMode {
            session_id: session.id.clone(),
            mode: PermissionMode::AcceptEdits,
        },
    );
    assert!(matches!(next(&client).await, CodeEvent::ModeChanged { .. }));
    send(
        &client,
        CodeCommand::NewWorktree {
            session_id: session.id.clone(),
            branch: "feat/side".into(),
        },
    );
    let CodeEvent::Opened(side) = next(&client).await else {
        panic!("Expected the worktree session");
    };
    assert_eq!(side.title, format!("{} · feat/side", session.title));
    assert_eq!(side.mode, PermissionMode::AcceptEdits);
    assert!(
        side.folder.contains(".sovra/worktrees/feat-side"),
        "{}",
        side.folder
    );
    assert!(matches!(
        next(&client).await,
        CodeEvent::InstructionsLoaded { .. }
    ));
    let CodeEvent::Git { session_id, status } = next_git(&client).await else {
        panic!("Expected the worktree status");
    };
    assert_eq!(session_id, side.id);
    assert_eq!(status.unwrap().branch.as_deref(), Some("feat/side"));
    stop(client).await;
}

#[tokio::test]
async fn removing_a_worktree_session_archives_it() {
    let temp = tempfile::tempdir().unwrap();
    let repo = super::git::tests::repository();
    let client = client(&temp.path().join("code"));
    let session = open(&client, repo.path()).await;
    send(
        &client,
        CodeCommand::NewWorktree {
            session_id: session.id.clone(),
            branch: "feat/temp".into(),
        },
    );
    let CodeEvent::Opened(side) = next(&client).await else {
        panic!("Expected the worktree session");
    };
    assert!(matches!(
        next(&client).await,
        CodeEvent::InstructionsLoaded { .. }
    ));
    send(
        &client,
        CodeCommand::RemoveWorktree {
            session_id: session.id.clone(),
        },
    );
    loop {
        if let CodeEvent::GitFailed { session_id, .. } = next_git(&client).await
            && session_id == session.id
        {
            break;
        }
    }
    send(
        &client,
        CodeCommand::RemoveWorktree {
            session_id: side.id.clone(),
        },
    );
    assert!(
        matches!(next(&client).await, CodeEvent::Archived { session_id } if session_id == side.id)
    );
    assert!(!Path::new(&side.folder).exists());
    stop(client).await;
}

#[tokio::test]
async fn instructions_prefer_agents_md_per_folder_and_the_first_global_file() {
    let temp = tempfile::tempdir().unwrap();
    let project = temp.path().join("project");
    std::fs::create_dir_all(project.join("app")).unwrap();
    // A project boundary, so the root file is inside the project.
    std::fs::create_dir_all(project.join(".git")).unwrap();
    std::fs::write(project.join("AGENTS.md"), "root agents").unwrap();
    std::fs::write(project.join("CLAUDE.md"), "root claude (ignored)").unwrap();
    std::fs::write(project.join("app/CLAUDE.md"), "app claude").unwrap();
    let home = temp.path().join("home");
    std::fs::create_dir_all(home.join(".claude")).unwrap();
    std::fs::write(home.join(".claude/CLAUDE.md"), "my standing rules").unwrap();
    let client = client_with_globals(
        &temp.path().join("code"),
        vec![
            home.join(".config/opencode/AGENTS.md"),
            home.join(".claude/CLAUDE.md"),
        ],
    );
    send(
        &client,
        CodeCommand::Open {
            folder: project.join("app").to_str().unwrap().to_owned(),
        },
    );
    assert!(matches!(next(&client).await, CodeEvent::Opened(_)));
    let CodeEvent::InstructionsLoaded { files, .. } = next(&client).await else {
        panic!("Expected instructions");
    };
    let texts: Vec<&str> = files.iter().map(|f| f.text.as_str()).collect();
    assert_eq!(texts, ["my standing rules", "root agents", "app claude"]);
    assert!(
        files[0].path.ends_with(".claude/CLAUDE.md"),
        "{}",
        files[0].path
    );
    stop(client).await;
}

#[tokio::test]
async fn config_changes_revoke_commands_in_an_already_live_session() {
    let temp = tempfile::tempdir().unwrap();
    let project = temp.path().join("project");
    std::fs::create_dir_all(project.join(".opencode/commands")).unwrap();
    std::fs::write(
        project.join(".opencode/commands/check.md"),
        "Result: !`echo allowed`.",
    )
    .unwrap();
    let config = project.join("opencode.json");
    std::fs::write(
        &config,
        r#"{"permissions":[{"action":"shell","effect":"allow"}]}"#,
    )
    .unwrap();
    let client = client(&temp.path().join("code"));
    let session = open(&client, &project).await;
    assert_eq!(next_slash(&client).await.len(), 1);
    for (index, (effect, expected)) in [
        ("allow", "Result: allowed."),
        (
            "deny",
            "Result: `echo allowed` (not run: this session asks before such commands).",
        ),
        ("allow", "Result: allowed."),
    ]
    .into_iter()
    .enumerate()
    {
        std::fs::write(
            &config,
            format!(r#"{{"permissions":[{{"action":"shell","effect":"{effect}"}}]}}"#),
        )
        .unwrap();
        send(
            &client,
            CodeCommand::RunSlash {
                session_id: session.id.clone(),
                name: "check".into(),
                arguments: String::new(),
            },
        );
        if index == 0 {
            first_title(&client, &session, expected).await;
        }
        let CodeEvent::TurnStarted { prompt, .. } = next(&client).await else {
            panic!("Expected expanded prompt");
        };
        assert_eq!(prompt, expected);
        assert!(matches!(next(&client).await, CodeEvent::TurnEnded { .. }));
    }
    stop(client).await;
}

#[tokio::test]
async fn unsupported_non_security_settings_are_visible_without_disclosing_values() {
    let temp = tempfile::tempdir().unwrap();
    std::fs::write(
        temp.path().join("opencode.json"),
        r#"{"warming":"private-value"}"#,
    )
    .unwrap();
    let client = client(&temp.path().join("code"));
    let session = open(&client, temp.path()).await;
    assert!(
        matches!(next(&client).await, CodeEvent::Notice { session_id, text } if session_id == session.id && text.contains("warming") && !text.contains("private-value"))
    );
    stop(client).await;
}

#[tokio::test]
async fn slash_commands_are_listed_expanded_and_sent_with_safe_blocks_run() {
    let temp = tempfile::tempdir().unwrap();
    let project = temp.path().join("project");
    std::fs::create_dir_all(project.join(".opencode/commands")).unwrap();
    std::fs::write(
        project.join(".opencode/commands/review.md"),
        "---\ndescription: Review a file\n---\nReview $1. Listing: !`echo hi`. Change: !`touch made.txt`.",
    )
    .unwrap();
    let client = client(&temp.path().join("code"));
    let session = open(&client, &project).await;
    let commands = next_slash(&client).await;
    assert_eq!(commands.len(), 1);
    assert_eq!(commands[0].name, "review");
    assert_eq!(commands[0].description, "Review a file");
    send(
        &client,
        CodeCommand::RunSlash {
            session_id: session.id.clone(),
            name: "review".into(),
            arguments: "src/lib.rs now".into(),
        },
    );
    first_title(&client, &session, "Review src/lib.rs now").await;
    let CodeEvent::TurnStarted { prompt, .. } = next(&client).await else {
        panic!("Expected the expanded request to start a turn");
    };
    assert_eq!(
        prompt,
        "Review src/lib.rs now. Listing: hi. Change: `touch made.txt` (not run: this session asks before such commands)."
    );
    assert!(
        !project.join("made.txt").exists(),
        "a changing block never runs unasked"
    );
    send(
        &client,
        CodeCommand::RunSlash {
            session_id: session.id.clone(),
            name: "missing".into(),
            arguments: String::new(),
        },
    );
    loop {
        if let CodeEvent::Error(message) = next(&client).await {
            assert!(message.contains("/missing"), "{message}");
            break;
        }
    }
    stop(client).await;
}

#[tokio::test]
async fn a_failed_turn_cannot_revert_unrelated_editor_changes() {
    let temp = tempfile::tempdir().unwrap();
    let project = temp.path().join("project");
    std::fs::create_dir_all(&project).unwrap();
    std::fs::write(project.join("a.txt"), "before\n").unwrap();
    let client = client(&temp.path().join("code"));
    let session = open(&client, &project).await;
    // No model is set up, so the turn starts and ends at once; the snapshot was
    // taken just before it.
    send(
        &client,
        CodeCommand::Send {
            session_id: session.id.clone(),
            prompt: "Change a.txt".into(),
        },
    );
    first_title(&client, &session, "Change a.txt").await;
    assert!(matches!(next(&client).await, CodeEvent::TurnStarted { .. }));
    assert!(matches!(next(&client).await, CodeEvent::TurnEnded { .. }));
    // These changes happen after a failed request and do not belong to it.
    std::fs::write(project.join("a.txt"), "after\n").unwrap();
    std::fs::write(project.join("b.txt"), "new\n").unwrap();
    send(
        &client,
        CodeCommand::RevertTo {
            session_id: session.id.clone(),
            turn: 1,
        },
    );
    assert!(matches!(next(&client).await, CodeEvent::Error(_)));
    assert_eq!(
        std::fs::read_to_string(project.join("a.txt")).unwrap(),
        "after\n"
    );
    assert!(project.join("b.txt").exists());
    send(
        &client,
        CodeCommand::RevertTo {
            session_id: session.id.clone(),
            turn: 7,
        },
    );
    assert!(matches!(next(&client).await, CodeEvent::Error(_)));
    stop(client).await;
}

#[tokio::test]
async fn revert_restores_the_saved_boundary_and_preserves_later_editor_work() {
    use sovra_core::code::{Before, CodeEntry, CodeTranscript};
    let temp = tempfile::tempdir().unwrap();
    let project = temp.path().join("project");
    let data = temp.path().join("code");
    std::fs::create_dir_all(&project).unwrap();
    std::fs::write(project.join("owned.txt"), "before\n").unwrap();
    let initial = client(&data);
    let session = open(&initial, &project).await;
    stop(initial).await;
    let shadow = super::shadow::Shadow::new(&data, Path::new(&session.folder));
    let before = shadow.snapshot().await.unwrap();
    std::fs::write(project.join("owned.txt"), "helper\n").unwrap();
    let after = shadow.snapshot().await.unwrap();
    let history: sovra_adk::CodeHistory = serde_json::from_value(serde_json::json!({
        "version": 1, "current": {"generation": 0, "summary": null, "used": 0}, "conversations": {}
    }))
    .unwrap();
    let shared = super::turn::Shared::new(&session.id, &session.folder, session.mode);
    shared.record_tree(before);
    shared.begin_turn();
    shared.remember_rewind(history.mark(), &CodeTranscript::default());
    shared.record_completed_tree(Some(after));
    shared
        .checkpoints
        .lock()
        .unwrap()
        .record(1, "owned.txt", Before::Missing);
    let transcript = CodeTranscript {
        entries: vec![
            CodeEntry::Prompt("reverted request".into()),
            CodeEntry::Reply {
                text: "reverted reply".into(),
                thinking: String::new(),
            },
        ],
        undoable: true,
        todos: vec![sovra_core::code::TodoItem {
            content: "reverted todo".into(),
            status: sovra_core::code::TodoStatus::Completed,
        }],
        ..CodeTranscript::default()
    };
    let (store, _) = super::store::Store::open(data.clone()).unwrap();
    store
        .save_conversation(session.clone(), shared.saved(Some(history), transcript))
        .await
        .unwrap();
    drop(store);
    std::fs::write(project.join("external.txt"), "editor\n").unwrap();
    std::fs::write(project.join("owned.txt"), "newer editor save\n").unwrap();
    let resumed = client(&data);
    send(
        &resumed,
        CodeCommand::Resume {
            session_id: session.id.clone(),
        },
    );
    next_matching(&resumed, |e| {
        matches!(e, CodeEvent::ConversationRestored { .. })
    })
    .await;
    send(
        &resumed,
        CodeCommand::RevertTo {
            session_id: session.id.clone(),
            turn: 1,
        },
    );
    assert!(
        matches!(next_matching(&resumed, |e| matches!(e, CodeEvent::Error(_))).await, CodeEvent::Error(message) if message.contains("owned.txt"))
    );
    assert_eq!(
        std::fs::read_to_string(project.join("owned.txt")).unwrap(),
        "newer editor save\n"
    );
    std::fs::write(project.join("owned.txt"), "helper\n").unwrap();
    // Make the atomic destination unwritable without weakening storage checks.
    // A failed save must roll files back before any success acknowledgement.
    let conversation = data.join(format!("conversation-{}.json", session.id));
    let backup = data.join("fixture-original.json");
    std::fs::rename(&conversation, &backup).unwrap();
    std::fs::create_dir(&conversation).unwrap();
    send(
        &resumed,
        CodeCommand::RevertTo {
            session_id: session.id.clone(),
            turn: 1,
        },
    );
    let failed = next_matching(&resumed, |e| {
        matches!(e, CodeEvent::Error(_) | CodeEvent::Undone { .. })
    })
    .await;
    assert!(matches!(failed, CodeEvent::Error(message) if message.contains("could not be saved")));
    assert_eq!(
        std::fs::read_to_string(project.join("owned.txt")).unwrap(),
        "helper\n"
    );
    std::fs::remove_dir(&conversation).unwrap();
    std::fs::rename(&backup, &conversation).unwrap();
    send(
        &resumed,
        CodeCommand::RevertTo {
            session_id: session.id.clone(),
            turn: 1,
        },
    );
    let CodeEvent::ConversationRestored { transcript, .. } = next_matching(&resumed, |e| {
        matches!(e, CodeEvent::ConversationRestored { .. })
    })
    .await
    else {
        unreachable!()
    };
    assert!(transcript.entries.is_empty() && transcript.todos.is_empty() && !transcript.undoable);
    next_matching(&resumed, |e| matches!(e, CodeEvent::Undone { .. })).await;
    stop(resumed).await;
    assert_eq!(
        std::fs::read_to_string(project.join("owned.txt")).unwrap(),
        "before\n"
    );
    assert_eq!(
        std::fs::read_to_string(project.join("external.txt")).unwrap(),
        "editor\n"
    );
    let (store, _) = super::store::Store::open(data).unwrap();
    let saved = store.conversation(&session).await.unwrap().unwrap();
    assert_eq!(saved.turn, 0);
    assert!(
        saved.checkpoints.turns().next().is_none()
            && saved.trees.is_empty()
            && saved.rewind_points.is_empty()
    );
    assert!(
        !saved
            .transcript
            .entries
            .iter()
            .any(|entry| matches!(entry, CodeEntry::Prompt(_) | CodeEntry::Reply { .. }))
    );
}

#[tokio::test]
async fn the_files_pane_lists_folders_opens_files_and_finds_paths() {
    let temp = tempfile::tempdir().unwrap();
    let memory = std::sync::Arc::new(super::turn::tests::Memory::default());
    memory.seed("README.md", "# Garden\n");
    memory.seed("src/main.rs", "fn main() {}\n");
    let client = client_full(&temp.path().join("code"), Vec::new(), Some(memory));
    let project = temp.path().join("garden");
    std::fs::create_dir_all(&project).unwrap();
    let session = open(&client, &project).await;
    let id = session.id.clone();

    send(
        &client,
        CodeCommand::ListFolder {
            session_id: id.clone(),
            path: String::new(),
        },
    );
    match next(&client).await {
        CodeEvent::Folder {
            path,
            entries,
            truncated,
            ..
        } => {
            assert_eq!(path, "");
            let names: Vec<&str> = entries.iter().map(|entry| entry.path.as_str()).collect();
            assert_eq!(names, ["README.md"]);
            assert!(!truncated);
        }
        other => panic!("{other:?}"),
    }
    // Listing two folders and reading a file at once never cancels any of them: the
    // tree refresh after a turn asks for every open folder together.
    send(
        &client,
        CodeCommand::ListFolder {
            session_id: id.clone(),
            path: String::new(),
        },
    );
    send(
        &client,
        CodeCommand::ListFolder {
            session_id: id.clone(),
            path: "src".into(),
        },
    );
    send(
        &client,
        CodeCommand::OpenFile {
            session_id: id.clone(),
            path: "src/main.rs".into(),
        },
    );
    let mut got = Vec::new();
    for _ in 0..3 {
        match next(&client).await {
            CodeEvent::Folder { path, .. } => got.push(format!("folder {path}")),
            CodeEvent::FileOpened { path, text, .. } => {
                assert_eq!(text, "fn main() {}\n");
                got.push(format!("file {path}"));
            }
            other => panic!("{other:?}"),
        }
    }
    got.sort();
    assert_eq!(got, ["file src/main.rs", "folder ", "folder src"]);
    send(
        &client,
        CodeCommand::OpenFile {
            session_id: id.clone(),
            path: "missing.rs".into(),
        },
    );
    assert!(matches!(
        next(&client).await,
        CodeEvent::FileFailed { path, message, .. }
            if path == "missing.rs" && message == "missing.rs doesn't exist."
    ));
    send(
        &client,
        CodeCommand::SaveFile {
            session_id: id.clone(),
            path: "src/main.rs".into(),
            expected: "fn main() {}\n".into(),
            text: "fn main() { /* saved */ }\n".into(),
        },
    );
    assert!(
        matches!(next(&client).await, CodeEvent::FileSaved { text, .. } if text.contains("saved"))
    );
    send(
        &client,
        CodeCommand::SaveFile {
            session_id: id.clone(),
            path: "src/main.rs".into(),
            expected: "fn main() {}\n".into(),
            text: "stale editor overwrite".into(),
        },
    );
    assert!(
        matches!(next(&client).await, CodeEvent::FileFailed { message, .. } if message.contains("Changed on disk"))
    );
    send(
        &client,
        CodeCommand::OpenFile {
            session_id: id.clone(),
            path: "src/main.rs".into(),
        },
    );
    assert!(
        matches!(next(&client).await, CodeEvent::FileOpened { text, .. } if text == "fn main() { /* saved */ }\n")
    );
    // Finding ignores case and ranks fuzzy matches; a blank query finds nothing.
    send(
        &client,
        CodeCommand::FindFiles {
            session_id: id.clone(),
            query: "MAIN".into(),
        },
    );
    assert!(matches!(
        next(&client).await,
        CodeEvent::FilesFound { paths, .. } if paths == ["src/main.rs"]
    ));
    send(
        &client,
        CodeCommand::FindFiles {
            session_id: id.clone(),
            query: "smr".into(),
        },
    );
    assert!(matches!(
        next(&client).await,
        CodeEvent::FilesFound { paths, .. } if paths == ["src/main.rs"]
    ));
    send(
        &client,
        CodeCommand::FindFiles {
            session_id: id.clone(),
            query: "  ".into(),
        },
    );
    assert!(matches!(
        next(&client).await,
        CodeEvent::FilesFound { paths, .. } if paths.is_empty()
    ));
    send(
        &client,
        CodeCommand::CloseFile {
            session_id: id.clone(),
            path: "src/main.rs".into(),
        },
    );
    assert!(matches!(
        next(&client).await,
        CodeEvent::FileClosed { path, .. } if path == "src/main.rs"
    ));
    // /export writes a new Markdown file and opens it; a second export never
    // replaces the first.
    let mut exported = Vec::new();
    for _ in 0..2 {
        send(
            &client,
            CodeCommand::ExportConversation {
                session_id: id.clone(),
            },
        );
        match next(&client).await {
            CodeEvent::FileOpened { path, text, .. } => {
                assert!(text.starts_with(&format!("# {}\n", session.title)));
                assert_ne!(text, "");
                exported.push(path);
            }
            other => panic!("{other:?}"),
        }
    }
    assert_eq!(
        exported,
        [
            "new-session-conversation.md",
            "new-session-conversation-2.md"
        ]
    );
    // The export is a real project file: it opens like any other.
    send(
        &client,
        CodeCommand::OpenFile {
            session_id: id.clone(),
            path: exported[0].clone(),
        },
    );
    assert!(matches!(
        next(&client).await,
        CodeEvent::FileOpened { text, .. } if text.starts_with("# New session\n")
    ));
    send(
        &client,
        CodeCommand::ListFolder {
            session_id: "nope".into(),
            path: String::new(),
        },
    );
    assert!(matches!(next(&client).await, CodeEvent::Error(_)));
    stop(client).await;
}

#[tokio::test]
async fn a_bang_command_runs_without_the_model_and_shows_its_output() {
    let temp = tempfile::tempdir().unwrap();
    let client = client(&temp.path().join("code"));
    let project = temp.path().join("garden");
    std::fs::create_dir_all(&project).unwrap();
    let session = open(&client, &project).await;
    send(
        &client,
        CodeCommand::Shell {
            session_id: session.id.clone(),
            command: "echo planted".into(),
        },
    );
    assert!(matches!(
        next(&client).await,
        CodeEvent::TurnStarted { prompt, .. } if prompt == "!echo planted"
    ));
    assert!(matches!(
        next(&client).await,
        CodeEvent::Call { call, .. } if call.state == sovra_core::code::CallState::Running
    ));
    match next(&client).await {
        CodeEvent::Call { call, .. } => {
            assert_eq!(call.state, sovra_core::code::CallState::Done);
            assert!(call.output.contains("planted"), "{}", call.output);
        }
        other => panic!("{other:?}"),
    }
    assert!(matches!(
        next(&client).await,
        CodeEvent::TurnEnded { error: None, .. }
    ));
    stop(client).await;
}

#[tokio::test]
async fn deploy_shows_as_one_line_in_the_conversation() {
    let temp = tempfile::tempdir().unwrap();
    let client = client(&temp.path().join("code"));
    send(
        &client,
        CodeCommand::NewBoardProject {
            model: "raspberry-pi".into(),
            address: Some("pi@garden.local".into()),
            exact: Some("pi-4-b".into()),
        },
    );
    let CodeEvent::Opened(session) = next(&client).await else {
        panic!("Expected a new session");
    };
    // The exact model chosen on Plugins is kept, so the helper gets its own pins.
    assert_eq!(
        session
            .device
            .as_ref()
            .and_then(|device| device.board.as_deref()),
        Some("pi-4-b")
    );
    assert!(matches!(
        next(&client).await,
        CodeEvent::InstructionsLoaded { .. }
    ));
    send(
        &client,
        CodeCommand::Deploy {
            session_id: session.id.clone(),
        },
    );
    // Without a model the turn ends at once, but what the conversation shows is the
    // short line naming the exact model chosen, not the built-in request.
    match next(&client).await {
        CodeEvent::TurnStarted { prompt, .. } => {
            assert_eq!(prompt, "Deploy to Raspberry Pi 4 Model B");
        }
        other => panic!("{other:?}"),
    }
    assert!(matches!(
        next(&client).await,
        CodeEvent::TurnEnded { error: Some(_), .. }
    ));
    stop(client).await;
}

#[tokio::test]
async fn the_language_choice_is_saved_with_the_session() {
    let temp = tempfile::tempdir().unwrap();
    let client = client(&temp.path().join("code"));
    let project = temp.path().join("garden");
    std::fs::create_dir_all(&project).unwrap();
    let session = open(&client, &project).await;
    send(
        &client,
        CodeCommand::SetLanguage {
            session_id: session.id.clone(),
            language: Some(" Python ".into()),
        },
    );
    assert!(matches!(
        next(&client).await,
        CodeEvent::LanguageChanged { language: Some(language), .. } if language == "Python"
    ));
    send(
        &client,
        CodeCommand::SetLanguage {
            session_id: session.id.clone(),
            language: Some("x".repeat(41)),
        },
    );
    assert!(matches!(next(&client).await, CodeEvent::Error(_)));
    let saved = load(&client).await;
    assert_eq!(saved[0].language.as_deref(), Some("Python"));
    stop(client).await;
}

#[tokio::test]
async fn a_project_remembers_how_much_the_helper_thinks() {
    use sovra_core::ai_tiers::ThinkingLevel;
    let temp = tempfile::tempdir().unwrap();
    let client = client(&temp.path().join("code"));
    let project = temp.path().join("think");
    std::fs::create_dir_all(&project).unwrap();
    let session = open(&client, &project).await;
    send(
        &client,
        CodeCommand::SetThinking {
            session_id: session.id.clone(),
            level: ThinkingLevel::High,
        },
    );
    assert!(matches!(
        next(&client).await,
        CodeEvent::ThinkingChanged {
            level: ThinkingLevel::High,
            ..
        }
    ));
    let saved = load(&client).await;
    assert_eq!(saved[0].thinking, ThinkingLevel::High);
    stop(client).await;
}

#[tokio::test]
async fn opening_a_folder_that_does_not_exist_yet_creates_it() {
    let temp = tempfile::tempdir().unwrap();
    let client = client(&temp.path().join("code"));
    let project = temp.path().join("brand-new").join("stock-tracker");
    assert!(!project.exists());
    let session = open(&client, &project).await;
    assert!(project.is_dir(), "the folder was created");
    assert_eq!(session.title, "New session");
    assert_eq!(Path::new(&session.folder), project.canonicalize().unwrap());
    stop(client).await;
}

#[tokio::test]
async fn run_reads_the_manifest_and_shows_as_one_line() {
    let temp = tempfile::tempdir().unwrap();
    let memory = std::sync::Arc::new(super::turn::tests::Memory::default());
    memory.seed("Cargo.toml", "[package]\nname = \"lights\"\n");
    let client = client_full(&temp.path().join("code"), Vec::new(), Some(memory));
    let project = temp.path().join("lights");
    std::fs::create_dir_all(&project).unwrap();
    let session = open(&client, &project).await;
    send(
        &client,
        CodeCommand::Run {
            session_id: session.id.clone(),
        },
    );
    match next(&client).await {
        CodeEvent::TurnStarted { prompt, .. } => assert_eq!(prompt, "Build & run"),
        other => panic!("{other:?}"),
    }
    assert!(matches!(
        next(&client).await,
        CodeEvent::TurnEnded { error: Some(_), .. }
    ));
    stop(client).await;
}

#[path = "goal_tests.rs"]
mod goal;

/// The next event for `session` that `want` accepts; errors fail the test.
async fn next_for(client: &crate::Client, want: impl Fn(&CodeEvent) -> bool) -> CodeEvent {
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            if let Event::Code(event) = client.events().recv().await.unwrap() {
                if let CodeEvent::Error(message) = &event {
                    return CodeEvent::Error(message.clone());
                }
                if want(&event) {
                    return event;
                }
            }
        }
    })
    .await
    .expect("Code event deadline")
}

#[tokio::test]
async fn the_agent_picker_lists_config_agents_and_the_pick_is_saved() {
    let temp = tempfile::tempdir().unwrap();
    std::fs::write(
        temp.path().join("opencode.json"),
        r#"{"default_agent":"reviewer","agents":{
            "reviewer":{"description":"Reviews carefully","mode":"primary"},
            "docs":{"description":"Writes docs","mode":"subagent"},
            "plan":{"disabled":true}}}"#,
    )
    .unwrap();
    let root = temp.path().join("code");
    let client = client(&root);
    let session = open(&client, temp.path()).await;
    send(
        &client,
        CodeCommand::ListAgents {
            session_id: session.id.clone(),
        },
    );
    let CodeEvent::AgentsListed { agents, .. } =
        next_for(&client, |e| matches!(e, CodeEvent::AgentsListed { .. })).await
    else {
        panic!("agents");
    };
    let ids: Vec<&str> = agents.iter().map(|agent| agent.id.as_str()).collect();
    assert_eq!(
        ids,
        ["reviewer", "build"],
        "default first; subagents and disabled left out"
    );
    assert_eq!(agents[0].description, "Reviews carefully");

    send(
        &client,
        CodeCommand::SetAgent {
            session_id: session.id.clone(),
            agent: Some("two words".into()),
        },
    );
    assert!(matches!(
        next_for(&client, |e| matches!(e, CodeEvent::AgentChanged { .. })).await,
        CodeEvent::Error(_)
    ));
    send(
        &client,
        CodeCommand::SetAgent {
            session_id: session.id.clone(),
            agent: Some("build".into()),
        },
    );
    assert!(matches!(
        next_for(&client, |e| matches!(e, CodeEvent::AgentChanged { .. })).await,
        CodeEvent::AgentChanged { agent: Some(agent), .. } if agent == "build"
    ));
    send(
        &client,
        CodeCommand::ChooseNext {
            session_id: session.id.clone(),
            agent: None,
            model: Some("anthropic/claude#turbo".into()),
        },
    );
    assert!(
        matches!(next_for(&client, |_| false).await, CodeEvent::Error(message) if message.contains("turbo"))
    );
    stop(client).await;

    let client = self::client(&root);
    let saved = load(&client).await;
    assert_eq!(saved[0].agent.as_deref(), Some("build"));
    stop(client).await;
}

#[tokio::test]
async fn a_conversation_is_forked_exported_and_imported_as_new_sessions() {
    let temp = tempfile::tempdir().unwrap();
    let client = client(&temp.path().join("code"));
    let session = open(&client, temp.path()).await;

    send(
        &client,
        CodeCommand::Fork {
            session_id: session.id.clone(),
            entry: None,
        },
    );
    let CodeEvent::Opened(fork) = next_for(&client, |e| matches!(e, CodeEvent::Opened(_))).await
    else {
        panic!("fork");
    };
    assert_ne!(fork.id, session.id);
    assert_eq!(fork.folder, session.folder);
    assert!(fork.title.ends_with(" (fork)"), "{}", fork.title);
    assert!(matches!(
        next_for(&client, |e| matches!(e, CodeEvent::ConversationRestored { .. })).await,
        CodeEvent::ConversationRestored { session_id, .. } if session_id == fork.id
    ));

    send(
        &client,
        CodeCommand::ExportJson {
            session_id: session.id.clone(),
        },
    );
    let CodeEvent::FileOpened { path, text, .. } = next_for(&client, |e| {
        matches!(
            e,
            CodeEvent::FileOpened { .. } | CodeEvent::FileFailed { .. }
        )
    })
    .await
    else {
        panic!("export");
    };
    assert!(path.ends_with("-conversation.json"), "{path}");
    assert!(text.contains("\"format\": \"sovra-code-session\""));

    send(
        &client,
        CodeCommand::Import {
            session_id: session.id.clone(),
            path: path.clone(),
        },
    );
    let CodeEvent::Opened(imported) =
        next_for(&client, |e| matches!(e, CodeEvent::Opened(_))).await
    else {
        panic!("import");
    };
    assert!(
        imported.title.ends_with(" (imported)"),
        "{}",
        imported.title
    );

    send(
        &client,
        CodeCommand::Import {
            session_id: session.id.clone(),
            path: "missing.json".into(),
        },
    );
    assert!(matches!(
        next_for(&client, |e| matches!(e, CodeEvent::Opened(_))).await,
        CodeEvent::Error(_)
    ));
    send(
        &client,
        CodeCommand::Redo {
            session_id: session.id.clone(),
        },
    );
    assert!(
        matches!(next_for(&client, |e| matches!(e, CodeEvent::Redone { .. })).await, CodeEvent::Error(message) if message.contains("redo"))
    );
    stop(client).await;
}

#[tokio::test]
async fn pictures_and_files_are_attached_listed_and_taken_off() {
    let temp = tempfile::tempdir().unwrap();
    let notes = temp.path().join("notes.txt");
    std::fs::write(&notes, "Opening times: 9 to 5").unwrap();
    let binary = temp.path().join("tool.bin");
    std::fs::write(&binary, [0xff, 0xfe, 0x00]).unwrap();
    let client = client(&temp.path().join("code"));
    let session = open(&client, temp.path()).await;
    let attached = |client: &crate::Client| {
        let client = client.clone();
        async move {
            match next_for(&client, |e| matches!(e, CodeEvent::Attached { .. })).await {
                CodeEvent::Attached { items, .. } => Ok(items),
                CodeEvent::Error(message) => Err(message),
                other => panic!("{other:?}"),
            }
        }
    };
    send(
        &client,
        CodeCommand::Attach {
            session_id: session.id.clone(),
            attachment: sovra_core::code::attach::CodeAttachment::File {
                path: notes.to_str().unwrap().into(),
            },
        },
    );
    let items = attached(&client).await.unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].name, "notes.txt");
    assert!(!items[0].picture);
    send(
        &client,
        CodeCommand::Attach {
            session_id: session.id.clone(),
            attachment: sovra_core::code::attach::CodeAttachment::Image {
                name: "Pasted picture 1.png".into(),
                mime_type: "image/png".into(),
                data: vec![0x89, b'P', b'N', b'G'],
            },
        },
    );
    let items = attached(&client).await.unwrap();
    assert!(items[1].picture);
    send(
        &client,
        CodeCommand::Attach {
            session_id: session.id.clone(),
            attachment: sovra_core::code::attach::CodeAttachment::File {
                path: binary.to_str().unwrap().into(),
            },
        },
    );
    assert!(
        attached(&client)
            .await
            .is_err_and(|message| message.contains("isn't a picture or a text file"))
    );
    send(
        &client,
        CodeCommand::Unattach {
            session_id: session.id.clone(),
            id: items[0].id,
        },
    );
    let items = attached(&client).await.unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].name, "Pasted picture 1.png");
    stop(client).await;
}

/// Another helper is not sent pictures or files yet. The message is refused
/// before anything is sent or queued (no program is started here), and nothing
/// the person gave is dropped: the picture stays attached and the words stay the
/// draft, even though the box empties itself after Send.
#[tokio::test]
async fn a_picture_for_another_helper_is_refused_and_kept_with_the_message() {
    let temp = tempfile::tempdir().unwrap();
    let client = client(&temp.path().join("code"));
    let session = open(&client, temp.path()).await;
    send(
        &client,
        CodeCommand::SetEngine {
            session_id: session.id.clone(),
            engine: Some("claude".into()),
        },
    );
    assert!(matches!(
        next_for(&client, |e| matches!(e, CodeEvent::EngineChanged { .. })).await,
        CodeEvent::EngineChanged { engine: Some(engine), .. } if engine == "claude"
    ));
    send(
        &client,
        CodeCommand::Attach {
            session_id: session.id.clone(),
            attachment: sovra_core::code::attach::CodeAttachment::Image {
                name: "Pasted picture 1.png".into(),
                mime_type: "image/png".into(),
                data: vec![0x89, b'P', b'N', b'G'],
            },
        },
    );
    assert!(matches!(
        next_for(&client, |e| matches!(e, CodeEvent::Attached { .. })).await,
        CodeEvent::Attached { items, .. } if items.len() == 1
    ));

    let refused = |event: CodeEvent| match event {
        CodeEvent::Error(message) => message,
        other => panic!("the message should have been refused, got {other:?}"),
    };
    let started = |e: &CodeEvent| {
        matches!(
            e,
            CodeEvent::TurnStarted { .. } | CodeEvent::Inbox { .. } | CodeEvent::TurnEnded { .. }
        )
    };
    send(
        &client,
        CodeCommand::Send {
            session_id: session.id.clone(),
            prompt: "Fix what this shows".into(),
        },
    );
    assert_eq!(
        refused(next_for(&client, started).await),
        "Claude can't be sent a picture from Sovra yet, so your message was not sent. Take the picture off and send again, or use a session whose helper is Sovra."
    );
    // The box saves its now empty draft right after Send: the words are kept.
    send(
        &client,
        CodeCommand::SaveDraft {
            session_id: session.id.clone(),
            draft: String::new(),
        },
    );
    assert!(matches!(
        next_for(&client, |e| matches!(e, CodeEvent::DraftSaved { .. })).await,
        CodeEvent::DraftSaved { draft, .. } if draft == "Fix what this shows"
    ));
    // "Send after this step" is refused the same way.
    send(
        &client,
        CodeCommand::Queue {
            session_id: session.id.clone(),
            prompt: "Fix what this shows".into(),
        },
    );
    assert!(refused(next_for(&client, started).await).contains("was not sent"));
    // A typed `/name words` reaches the helper as a message too, so it is refused
    // before the command is looked up or anything in it runs, and its words kept.
    send(
        &client,
        CodeCommand::RunSlash {
            session_id: session.id.clone(),
            name: "review".into(),
            arguments: "what this shows".into(),
        },
    );
    assert!(refused(next_for(&client, started).await).contains("Claude can't be sent a picture"));
    send(
        &client,
        CodeCommand::SaveDraft {
            session_id: session.id.clone(),
            draft: String::new(),
        },
    );
    assert!(matches!(
        next_for(&client, |e| matches!(e, CodeEvent::DraftSaved { .. })).await,
        CodeEvent::DraftSaved { draft, .. } if draft == "/review what this shows"
    ));
    // So are the buttons that send a request of Sovra's own.
    for button in [
        CodeCommand::Run {
            session_id: session.id.clone(),
        },
        CodeCommand::Deploy {
            session_id: session.id.clone(),
        },
    ] {
        send(&client, button);
        assert!(
            refused(next_for(&client, started).await).contains("Claude can't be sent a picture")
        );
    }

    // The picture is still attached (taking off one that is not there lists them).
    send(
        &client,
        CodeCommand::Unattach {
            session_id: session.id.clone(),
            id: u64::MAX,
        },
    );
    assert!(matches!(
        next_for(&client, |e| matches!(e, CodeEvent::Attached { .. })).await,
        CodeEvent::Attached { items, .. }
            if items.len() == 1 && items[0].name == "Pasted picture 1.png"
    ));
    stop(client).await;
}

#[tokio::test]
async fn a_project_terminal_rejects_unknown_and_missing_folders_instead_of_opening_home() {
    let temp = tempfile::tempdir().unwrap();
    let client = client(&temp.path().join("code"));
    let folder = temp.path().join("moving");
    std::fs::create_dir(&folder).unwrap();
    let path = folder.display().to_string();
    let open_terminal = || CodeCommand::ConsoleOpen {
        session_id: sovra_core::code::console::project_key(&path),
        console: 1,
        cols: 80,
        rows: 24,
    };
    let answer = |e: &CodeEvent| matches!(e, CodeEvent::Console { .. });
    send(&client, open_terminal());
    assert!(matches!(
        next_for(&client, answer).await,
        CodeEvent::Error(message) if message.contains("Choose a project")
    ));
    send(
        &client,
        CodeCommand::ChooseProject {
            folder: path.clone(),
        },
    );
    assert!(matches!(
        next_for(&client, |e| matches!(e, CodeEvent::Projects(_))).await,
        CodeEvent::Projects(choice) if choice.chosen.as_ref() == Some(&path)
    ));
    std::fs::remove_dir(&folder).unwrap();
    send(&client, open_terminal());
    assert!(matches!(
        next_for(&client, answer).await,
        CodeEvent::Error(message) if message.contains("folder")
    ));
    stop(client).await;
}

#[cfg(unix)]
#[tokio::test]
async fn a_project_terminal_runs_in_the_chosen_folder_without_creating_a_session() {
    let temp = tempfile::tempdir().unwrap();
    let client = client(&temp.path().join("code"));
    let folder = temp.path().join("My project & notes");
    std::fs::create_dir(&folder).unwrap();
    std::fs::write(folder.join("marker.txt"), "here").unwrap();
    let path = folder.display().to_string();
    let key = sovra_core::code::console::project_key(&path);
    send(&client, CodeCommand::ChooseProject { folder: path });
    send(
        &client,
        CodeCommand::ConsoleOpen {
            session_id: key.clone(),
            console: 1,
            cols: 80,
            rows: 24,
        },
    );
    assert!(matches!(
        next_for(&client, |e| matches!(e, CodeEvent::Console { .. })).await,
        CodeEvent::Console { session_id, screen: Some(screen), .. }
            if session_id == key && !screen.shell.is_empty() && !screen.shell.contains('/')
    ));
    send(
        &client,
        CodeCommand::ConsoleInput {
            session_id: key.clone(),
            console: 1,
            data: "ls\r".into(),
        },
    );
    let marker = |e: &CodeEvent| {
        matches!(e, CodeEvent::Console { screen: Some(screen), .. }
            if screen.rows.iter().any(|row| row.contains("marker.txt")))
    };
    assert!(marker(&next_for(&client, marker).await));
    send(&client, CodeCommand::Load);
    assert!(matches!(
        next_for(&client, |e| matches!(e, CodeEvent::Loaded { .. })).await,
        CodeEvent::Loaded { sessions, .. } if sessions.is_empty()
    ));
    // Closing the terminal streams does not imply the shell exited
    // successfully. The last picture must carry its actual result.
    send(
        &client,
        CodeCommand::ConsoleInput {
            session_id: key.clone(),
            console: 1,
            data: "exec sh -c 'exec </dev/null >/dev/null 2>&1; sleep 0.2; exit 3'\r".into(),
        },
    );
    let ended = |e: &CodeEvent| matches!(e, CodeEvent::Console { screen: Some(screen), .. } if screen.ended.is_some());
    assert!(matches!(
        next_for(&client, ended).await,
        CodeEvent::Console { session_id, screen: Some(screen), .. }
            if session_id == key && screen.ended.as_deref() == Some("The shell ended with code 3.")
    ));
    send(
        &client,
        CodeCommand::ConsoleClose {
            session_id: key.clone(),
            console: 1,
        },
    );
    assert!(matches!(
        next_for(&client, |e| matches!(e, CodeEvent::Console { screen: None, .. })).await,
        CodeEvent::Console { session_id, .. } if session_id == key
    ));
    stop(client).await;
}

#[cfg(unix)]
#[tokio::test]
async fn the_terminal_runs_a_shell_in_the_project_folder_and_ends_with_it() {
    let temp = tempfile::tempdir().unwrap();
    std::fs::write(temp.path().join("marker.txt"), "here").unwrap();
    let client = client(&temp.path().join("code"));
    let session = open(&client, temp.path()).await;
    send(
        &client,
        CodeCommand::ConsoleOpen {
            session_id: session.id.clone(),
            console: 1,
            cols: 80,
            rows: 24,
        },
    );
    assert!(matches!(
        next_for(&client, |e| matches!(e, CodeEvent::Console { .. })).await,
        CodeEvent::Console {
            screen: Some(_),
            ..
        }
    ));
    send(
        &client,
        CodeCommand::ConsoleInput {
            session_id: session.id.clone(),
            console: 1,
            data: "ls; echo sovra-$((40+2))\r".into(),
        },
    );
    let shows = |e: &CodeEvent| {
        matches!(e, CodeEvent::Console { screen: Some(screen), .. }
            if screen.rows.iter().any(|row| row.contains("sovra-42"))
                && screen.rows.iter().any(|row| row.contains("marker.txt")))
    };
    let mut seen = false;
    for _ in 0..5 {
        if shows(&next_for(&client, shows).await) {
            seen = true;
            break;
        }
    }
    assert!(seen, "the shell's output reaches the screen");
    send(
        &client,
        CodeCommand::ConsoleResize {
            session_id: session.id.clone(),
            console: 1,
            cols: 100,
            rows: 30,
        },
    );
    let resized = next_for(&client, |e| {
        matches!(e,
            CodeEvent::Console { screen: Some(s), .. } if s.cols == 100 && s.rows.len() == 30
        )
    })
    .await;
    assert!(
        shows(&resized),
        "an idle shell keeps its output after resize"
    );
    send(
        &client,
        CodeCommand::ConsoleClose {
            session_id: session.id.clone(),
            console: 1,
        },
    );
    assert!(matches!(
        next_for(&client, |e| matches!(
            e,
            CodeEvent::Console { screen: None, .. }
        ))
        .await,
        CodeEvent::Console { screen: None, .. }
    ));
    send(
        &client,
        CodeCommand::ConsoleInput {
            session_id: session.id.clone(),
            console: 1,
            data: "ls\r".into(),
        },
    );
    assert!(
        matches!(next_for(&client, |_| false).await, CodeEvent::Error(message) if message.contains("Open the terminal"))
    );
    stop(client).await;
}

#[cfg(unix)]
#[tokio::test]
async fn an_agent_has_several_terminals_and_every_end_is_told_once() {
    let temp = tempfile::tempdir().unwrap();
    let client = client(&temp.path().join("code"));
    let session = open(&client, temp.path()).await;
    let id = || session.id.clone();
    let open_one = |console| {
        send(
            &client,
            CodeCommand::ConsoleOpen {
                session_id: id(),
                console,
                cols: 80,
                rows: 10,
            },
        );
    };
    let shown = |number: u32| move |e: &CodeEvent| matches!(e, CodeEvent::Console { console, screen: Some(_), .. } if *console == number);
    for console in 1..=4 {
        open_one(console);
        assert!(shown(console)(&next_for(&client, shown(console)).await));
    }
    // What is typed into one terminal shows in that one only.
    send(
        &client,
        CodeCommand::ConsoleInput {
            session_id: id(),
            console: 2,
            data: "echo two-$((1+1))\r".into(),
        },
    );
    let said = |e: &CodeEvent| {
        matches!(e, CodeEvent::Console { screen: Some(screen), .. }
            if screen.rows.iter().any(|row| row == "two-2"))
    };
    assert!(matches!(
        next_for(&client, said).await,
        CodeEvent::Console { console: 2, .. }
    ));
    // A fifth is refused, with what to do.
    open_one(5);
    assert!(
        matches!(next_for(&client, |_| false).await, CodeEvent::Error(message) if message.contains("End one"))
    );
    let ended = |number: u32| {
        move |e: &CodeEvent| {
            matches!(e, CodeEvent::Console { console, screen, .. }
                if *console == number
                    && screen.as_ref().is_none_or(|screen| screen.ended.is_some()))
        }
    };
    // Closed by the person: told closed.
    send(
        &client,
        CodeCommand::ConsoleClose {
            session_id: id(),
            console: 2,
        },
    );
    assert!(matches!(
        next_for(&client, ended(2)).await,
        CodeEvent::Console { screen: None, .. }
    ));
    // A shell that exits by itself: its last screen says it ended.
    send(
        &client,
        CodeCommand::ConsoleInput {
            session_id: id(),
            console: 3,
            data: "exit\r".into(),
        },
    );
    assert!(matches!(
        next_for(&client, ended(3)).await,
        CodeEvent::Console {
            screen: Some(_),
            ..
        }
    ));
    // The closed number is free again and there is room for it.
    open_one(2);
    assert!(shown(2)(&next_for(&client, shown(2)).await));
    // Archiving the agent closes every terminal it still has, each told once.
    send(&client, CodeCommand::Archive { session_id: id() });
    let mut closed = Vec::new();
    while closed.len() < 4 {
        if let CodeEvent::Console {
            console,
            screen: None,
            ..
        } = next_for(&client, |e| {
            matches!(e, CodeEvent::Console { screen: None, .. })
        })
        .await
        {
            closed.push(console);
        }
    }
    assert_eq!(closed, [1, 2, 3, 4]);
    stop(client).await;
}

#[cfg(unix)]
#[tokio::test]
async fn stopping_sovra_ends_every_terminal_and_says_so() {
    let temp = tempfile::tempdir().unwrap();
    let client = client(&temp.path().join("code"));
    let session = open(&client, temp.path()).await;
    for console in [1, 2] {
        send(
            &client,
            CodeCommand::ConsoleOpen {
                session_id: session.id.clone(),
                console,
                cols: 80,
                rows: 10,
            },
        );
        let opened = move |e: &CodeEvent| matches!(e, CodeEvent::Console { console: number, screen: Some(_), .. } if *number == console);
        assert!(opened(&next_for(&client, opened).await));
    }
    let events = client.events().clone();
    stop(client).await;
    let mut closed = Vec::new();
    while let Ok(event) = events.try_recv() {
        if let Event::Code(CodeEvent::Console {
            console,
            screen: None,
            ..
        }) = event
        {
            closed.push(console);
        }
    }
    assert_eq!(closed, [1, 2]);
}

#[cfg(unix)]
#[tokio::test]
async fn the_terminal_shows_colours_and_earlier_output_can_be_looked_back_at() {
    let temp = tempfile::tempdir().unwrap();
    let client = client(&temp.path().join("code"));
    let session = open(&client, temp.path()).await;
    let command = |command: CodeCommand| send(&client, command);
    let id = || session.id.clone();
    command(CodeCommand::ConsoleOpen {
        session_id: id(),
        console: 1,
        cols: 80,
        rows: 10,
    });
    // More lines than the screen holds, then a word in green.
    command(CodeCommand::ConsoleInput {
        session_id: id(),
        console: 1,
        data: "seq 1 60; printf '\\033[32mgreen-%s\\033[0m\\n' done\r".into(),
    });
    let green = |e: &CodeEvent| {
        matches!(e, CodeEvent::Console { screen: Some(screen), .. }
        if screen.rows.iter().zip(&screen.styles).any(|(row, runs)| {
            row.starts_with("green-done")
                && runs.first().is_some_and(|run| {
                    run.chars == 10
                        && run.style.fg == sovra_core::code::console::ConsoleColor::Indexed(2)
                })
        }))
    };
    let CodeEvent::Console {
        screen: Some(newest),
        ..
    } = next_for(&client, green).await
    else {
        panic!("a screen");
    };
    assert!(newest.history >= 50, "the lines above the screen are kept");
    assert_eq!(newest.scrolled, 0);
    command(CodeCommand::ConsoleScroll {
        session_id: id(),
        console: 1,
        lines: 1_000,
    });
    let back = |e: &CodeEvent| matches!(e, CodeEvent::Console { screen: Some(screen), .. } if screen.scrolled > 0);
    let CodeEvent::Console {
        screen: Some(earliest),
        ..
    } = next_for(&client, back).await
    else {
        panic!("a screen");
    };
    assert_eq!(earliest.scrolled, earliest.history, "it stops at the top");
    assert_eq!(earliest.cursor, None);
    assert!(
        earliest.rows.iter().any(|row| row == "1"),
        "the first line printed is back in view: {:?}",
        earliest.rows
    );
    // Typing returns to the newest output.
    command(CodeCommand::ConsoleInput {
        session_id: id(),
        console: 1,
        data: "echo back-$((1+1))\r".into(),
    });
    let returned = |e: &CodeEvent| {
        matches!(e, CodeEvent::Console { screen: Some(screen), .. }
            if screen.scrolled == 0 && screen.rows.iter().any(|row| row == "back-2"))
    };
    assert!(returned(&next_for(&client, returned).await));
    stop(client).await;
}

/// The next saved project choice the runtime says.
async fn next_projects(client: &crate::Client) -> sovra_core::code::projects::ProjectChoice {
    match next_matching(client, |event| matches!(event, CodeEvent::Projects(_))).await {
        CodeEvent::Projects(choice) => choice,
        other => panic!("{other:?}"),
    }
}

#[tokio::test]
async fn saved_subagent_counts_survive_a_restart_and_an_unrelated_save() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("code");
    let garden = temp.path().join("garden");
    let recipes = temp.path().join("recipes");
    std::fs::create_dir_all(&garden).unwrap();
    std::fs::create_dir_all(&recipes).unwrap();
    let first = client(&root);
    load(&first).await;
    let id = open(&first, &garden).await.id;
    stop(first).await;

    let (store, mut book) = super::store::Store::open(root.clone()).unwrap();
    book.subagents.insert(id.clone(), 3);
    store.save(&book).await.unwrap();
    drop(store);

    let second = client(&root);
    load(&second).await;
    assert!(
        matches!(next(&second).await, CodeEvent::SubagentCounts(counts) if counts == book.subagents)
    );
    open(&second, &recipes).await;
    stop(second).await;
    let (_, saved) = super::store::Store::open(root).unwrap();
    assert_eq!(saved.subagents.get(&id), Some(&3));
}

#[tokio::test]
async fn the_project_in_front_is_saved_and_comes_back_after_a_restart() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("code");
    let garden = temp.path().join("garden");
    let recipes = temp.path().join("recipes");
    std::fs::create_dir_all(&garden).unwrap();
    std::fs::create_dir_all(&recipes).unwrap();
    let first = client(&root);
    load(&first).await;
    let garden_folder = open(&first, &garden).await.folder;
    let recipes_folder = open(&first, &recipes).await.folder;
    stop(first).await;

    // Opening an agent brought its project to the front, and that was saved.
    let second = client(&root);
    send(&second, CodeCommand::Load);
    // Said before the agents, so the one reopened is of this project.
    let choice = next_projects(&second).await;
    assert_eq!(choice.chosen.as_deref(), Some(recipes_folder.as_str()));
    send(
        &second,
        CodeCommand::ChooseProject {
            folder: garden_folder.clone(),
        },
    );
    assert_eq!(
        next_projects(&second).await.chosen.as_deref(),
        Some(garden_folder.as_str())
    );
    stop(second).await;

    let third = client(&root);
    send(&third, CodeCommand::Load);
    assert_eq!(
        next_projects(&third).await.chosen.as_deref(),
        Some(garden_folder.as_str())
    );
    stop(third).await;
}

#[tokio::test]
async fn a_typed_folder_is_never_made_without_asking_and_a_bad_path_is_refused() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("code");
    let client = client(&root);
    load(&client).await;
    let missing = temp.path().join("not-yet");
    send(
        &client,
        CodeCommand::OpenTyped {
            folder: missing.to_str().unwrap().to_owned(),
        },
    );
    let asked = next_matching(&client, |event| {
        matches!(
            event,
            CodeEvent::FolderMissing { .. } | CodeEvent::Opened(_)
        )
    })
    .await;
    assert_eq!(
        asked,
        CodeEvent::FolderMissing {
            folder: missing.to_str().unwrap().to_owned()
        }
    );
    assert!(
        !missing.exists(),
        "nothing is made before the person agrees"
    );
    for bad in ["my-app", "/a//b/c"] {
        send(
            &client,
            CodeCommand::OpenTyped {
                folder: bad.to_owned(),
            },
        );
        let refused = next_matching(&client, |event| {
            matches!(
                event,
                CodeEvent::Error(_) | CodeEvent::FolderMissing { .. } | CodeEvent::Opened(_)
            )
        })
        .await;
        assert!(matches!(refused, CodeEvent::Error(_)), "{bad}: {refused:?}");
    }
    assert!(!root.join("my-app").exists());
    // An existing folder opens as before.
    let garden = temp.path().join("garden");
    std::fs::create_dir_all(&garden).unwrap();
    send(
        &client,
        CodeCommand::OpenTyped {
            folder: garden.to_str().unwrap().to_owned(),
        },
    );
    let opened = next_matching(&client, |event| matches!(event, CodeEvent::Opened(_))).await;
    assert!(matches!(opened, CodeEvent::Opened(_)));
    send(&client, CodeCommand::ShowAllProjects);
    let choice = next_matching(
        &client,
        |event| matches!(event, CodeEvent::Projects(choice) if choice.everything),
    )
    .await;
    let CodeEvent::Projects(choice) = choice else {
        panic!("{choice:?}");
    };
    assert!(choice.known.iter().any(|known| known.ends_with("garden")));
    stop(client).await;
}

#[tokio::test]
async fn restored_agents_report_their_branch_without_reopening_a_conversation() {
    let temp = tempfile::tempdir().unwrap();
    let repo = super::git::tests::repository();
    let code = temp.path().join("code");
    let first = client(&code);
    let agent = open(&first, repo.path()).await;
    stop(first).await;

    let restored = client(&code);
    send(&restored, CodeCommand::Load);
    let CodeEvent::Git { session_id, status } = next_git(&restored).await else {
        panic!("expected a restored branch");
    };
    assert_eq!(session_id, agent.id);
    assert_eq!(status.unwrap().branch.as_deref(), Some("main"));
    stop(restored).await;
}

#[tokio::test]
async fn git_map_reads_local_records_and_only_checks_open_folders() {
    let temp = tempfile::tempdir().unwrap();
    let repo = super::git::tests::repository();
    let other = temp.path().join("another worktree");
    for args in [
        vec!["branch", "unused"],
        vec![
            "worktree",
            "add",
            "--quiet",
            "-b",
            "try/page",
            other.to_str().unwrap(),
        ],
    ] {
        assert!(
            std::process::Command::new("git")
                .arg("-C")
                .arg(repo.path())
                .args(args)
                .status()
                .unwrap()
                .success()
        );
    }
    let client = client(&temp.path().join("code"));
    let session = open(&client, repo.path()).await;
    std::fs::write(repo.path().join("README.md"), "changed\n").unwrap();
    for (request, project) in [
        (1, session.folder),
        (2, other.to_string_lossy().into_owned()),
    ] {
        send(
            &client,
            CodeCommand::GitMap {
                project: project.clone(),
                request,
            },
        );
        let CodeEvent::GitMap(report) =
            next_matching(&client, |event| matches!(event, CodeEvent::GitMap(_))).await
        else {
            panic!("expected the Git overview")
        };
        assert_eq!(report.project, project);
        assert_eq!(report.request, request);
        if request == 2 {
            assert!(
                report.result.is_err(),
                "an unopened folder cannot be queried directly"
            );
            continue;
        }
        let map = report.result.as_ref().unwrap().as_ref().unwrap();
        assert_eq!((map.worktrees, map.branches, map.rows.len()), (2, 3, 3));
        assert_eq!(map.rows[0].branch.as_deref(), Some("main"));
        assert_eq!(map.rows[0].subject, "First");
        assert_eq!(map.rows[0].changes.as_deref(), Some("1 changed file"));
        assert_eq!(map.rows[1].branch.as_deref(), Some("try/page"));
        assert!(
            map.rows[1].changes.is_none(),
            "listing a path does not grant access"
        );
        assert_eq!(map.rows[2].branch.as_deref(), Some("unused"));
        assert!(map.rows[2].worktree.is_none());
    }
    stop(client).await;
}

#[tokio::test]
async fn git_integration_only_applies_the_reviewed_work_and_reports_progress() {
    use sovra_core::code::integration::{Phase, Request};
    let data = tempfile::tempdir().unwrap();
    let repo = super::git::tests::repository();
    let run = |args: &[&str]| {
        let result = std::process::Command::new("git")
            .arg("-C")
            .arg(repo.path())
            .args(args)
            .output()
            .unwrap();
        assert!(result.status.success(), "git {args:?}");
    };
    run(&["switch", "-c", "feature/cards"]);
    let path = repo.path().join("cards.txt");
    std::fs::write(&path, "ready").unwrap();
    run(&["add", "cards.txt"]);
    run(&["commit", "-qm", "Add cards"]);
    run(&["switch", "main"]);
    let client = client(&data.path().join("code"));
    let session = open(&client, repo.path()).await;
    let review = Request::read(&session.folder, "review".into(), Some("feature/cards"));
    send(&client, CodeCommand::Integrate(Box::new(review)));
    let CodeEvent::Integration(report) = next_matching(
        &client,
        |e| matches!(e,CodeEvent::Integration(r) if r.phase!=Phase::Checking),
    )
    .await
    else {
        unreachable!()
    };
    assert_eq!(report.phase, Phase::Ready, "{report:?}");
    assert_eq!(report.commits, 1);
    assert_eq!(report.files, ["cards.txt"]);
    assert!(!path.exists());
    let approve = report.confirmed("approved".into(), "Check the cards".into());
    send(&client, CodeCommand::Integrate(Box::new(approve.clone())));
    let mut progress = 0;
    loop {
        let CodeEvent::Integration(status) =
            next_matching(&client, |e| matches!(e, CodeEvent::Integration(_))).await
        else {
            unreachable!()
        };
        if status.phase == Phase::Merging {
            progress += 1;
            continue;
        }
        assert_eq!(status.phase, Phase::Done, "{status:?}");
        assert!(status.steps.len() >= 2);
        break;
    }
    assert!(progress >= 2);
    assert_eq!(std::fs::read_to_string(path).unwrap(), "ready");
    send(&client, CodeCommand::Integrate(Box::new(approve)));
    let _ = next_matching(
        &client,
        |e| matches!(e,CodeEvent::Integration(r) if r.phase==Phase::Blocked),
    )
    .await;
    stop(client).await;
}

#[path = "names_tests.rs"]
mod names;

#[path = "changes_tests.rs"]
mod changes;
#[path = "ship_tests.rs"]
mod ship_tests;
