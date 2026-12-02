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
            | CodeEvent::SlashCommandsLoaded { .. }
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

async fn next(client: &crate::Client) -> CodeEvent {
    next_matching(client, |event| !is_git(event)).await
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

async fn open(client: &crate::Client, project: &Path) -> CodeSessionSummary {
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
        matches!(next(&second).await, CodeEvent::Error(text) if text.contains("another Sovra process"))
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
async fn revert_to_a_request_restores_files_changed_by_anything() {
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
    assert!(matches!(next(&client).await, CodeEvent::TurnStarted { .. }));
    assert!(matches!(next(&client).await, CodeEvent::TurnEnded { .. }));
    // What a command or an editor might do while the helper works.
    std::fs::write(project.join("a.txt"), "after\n").unwrap();
    std::fs::write(project.join("b.txt"), "new\n").unwrap();
    send(
        &client,
        CodeCommand::RevertTo {
            session_id: session.id.clone(),
            turn: 1,
        },
    );
    assert!(matches!(
        next(&client).await,
        CodeEvent::Undone { files: 2, .. }
    ));
    assert_eq!(
        std::fs::read_to_string(project.join("a.txt")).unwrap(),
        "before\n"
    );
    assert!(!project.join("b.txt").exists());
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
    // Finding ignores case and matches anywhere in the path; a blank query finds nothing.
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
    assert_eq!(session.title, "stock-tracker");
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
