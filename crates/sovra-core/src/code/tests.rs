use super::{
    CODE_THINKING_LEVELS, CodeEvent, CodeSessionSummary, CodeState, GitStatus, PermissionMode,
    code_thinking, code_thinking_label,
};

fn session(id: &str, mode: PermissionMode) -> CodeSessionSummary {
    CodeSessionSummary {
        feature: None,
        last_active: None,
        number: None,
        thinking: crate::ai_tiers::ThinkingLevel::default(),
        engine: None,
        agent: None,
        id: id.to_owned(),
        title: format!("Session {id}"),
        folder: format!("/work/{id}"),
        mode,
        model: None,
        draft: String::new(),
        archived: false,
        device: None,
        language: None,
        worktree_root: None,
        project: None,
        surface: crate::code::Surface::Transcript,
    }
}

fn loaded(sessions: Vec<CodeSessionSummary>, sandboxed: bool) -> CodeState {
    let mut state = CodeState::default();
    state.apply(&CodeEvent::Loaded {
        sessions,
        sandboxed,
    });
    state
}

#[test]
fn old_placeholder_uses_the_current_name_without_rewriting_custom_titles() {
    let mut empty = session("1", PermissionMode::Auto);
    empty.title = "New agent".into();
    empty.draft = "Keep this".into();
    let mut named = session("2", PermissionMode::Auto);
    named.title = "New agent settings".into();
    let state = loaded(vec![empty, named], false);
    assert_eq!(state.sessions[0].title, "New session");
    assert_eq!(state.sessions[0].draft, "Keep this");
    assert_eq!(state.sessions[1].title, "New agent settings");
}

#[test]
fn a_project_thinking_level_is_kept_and_said_plainly() {
    use crate::ai_tiers::ThinkingLevel;
    let mut state = CodeState::default();
    state.apply(&CodeEvent::Loaded {
        sessions: vec![session("t", PermissionMode::Auto)],
        sandboxed: false,
    });
    state.apply(&CodeEvent::ThinkingChanged {
        session_id: "t".into(),
        level: ThinkingLevel::High,
    });
    assert_eq!(state.sessions[0].thinking, ThinkingLevel::High);
    assert_eq!(
        code_thinking(ThinkingLevel::ModelDefault),
        ThinkingLevel::Low
    );
    assert_eq!(
        code_thinking_label(ThinkingLevel::ModelDefault),
        "Think a little"
    );
    assert_eq!(code_thinking_label(ThinkingLevel::Max), "Think deeply");
    // The chip: a model that cannot reason never claims to think.
    assert_eq!(
        super::code_setup_label("google/gemini-4-argon", ThinkingLevel::ModelDefault, true),
        "google/gemini-4-argon · Think a little"
    );
    assert_eq!(
        super::code_setup_label("llama3.2:3b", ThinkingLevel::High, false),
        "llama3.2:3b · No thinking"
    );
    assert_eq!(CODE_THINKING_LEVELS.len(), 5);
}

#[test]
fn loading_activates_the_first_open_session() {
    let mut archived = session("a", PermissionMode::Manual);
    archived.archived = true;
    let state = loaded(vec![archived, session("b", PermissionMode::Manual)], true);
    assert!(state.loaded);
    assert_eq!(state.active.as_deref(), Some("b"));
}

#[test]
fn reloading_keeps_the_active_session_when_it_still_exists() {
    let mut state = loaded(
        vec![
            session("a", PermissionMode::Manual),
            session("b", PermissionMode::Manual),
        ],
        true,
    );
    state.active = Some("b".to_owned());
    state.apply(&CodeEvent::Loaded {
        sessions: vec![
            session("a", PermissionMode::Manual),
            session("b", PermissionMode::Manual),
        ],
        sandboxed: true,
    });
    assert_eq!(state.active.as_deref(), Some("b"));
}

#[test]
fn a_bypass_session_drops_to_manual_when_the_sandbox_is_gone() {
    let state = loaded(vec![session("a", PermissionMode::Bypass)], false);
    assert_eq!(state.sessions[0].mode, PermissionMode::Manual);
}

#[test]
fn opening_puts_the_session_first_and_activates_it() {
    let mut state = loaded(vec![session("a", PermissionMode::Manual)], true);
    state.apply(&CodeEvent::Opened(session("b", PermissionMode::Plan)));
    assert_eq!(state.sessions[0].id, "b");
    assert_eq!(state.active.as_deref(), Some("b"));
    state.apply(&CodeEvent::Opened(session("a", PermissionMode::Manual)));
    assert_eq!(state.sessions.len(), 2);
    assert_eq!(state.sessions[0].id, "a");
}

#[test]
fn mode_changes_apply_to_the_named_session_only() {
    let mut state = loaded(
        vec![
            session("a", PermissionMode::Manual),
            session("b", PermissionMode::Manual),
        ],
        false,
    );
    state.apply(&CodeEvent::ModeChanged {
        session_id: "b".to_owned(),
        mode: PermissionMode::Plan,
    });
    assert_eq!(state.sessions[0].mode, PermissionMode::Manual);
    assert_eq!(state.sessions[1].mode, PermissionMode::Plan);
    state.apply(&CodeEvent::ModeChanged {
        session_id: "b".to_owned(),
        mode: PermissionMode::Bypass,
    });
    assert_eq!(state.sessions[1].mode, PermissionMode::Manual);
}

#[test]
fn archiving_the_active_session_moves_to_the_next_open_one() {
    let mut state = loaded(
        vec![
            session("a", PermissionMode::Manual),
            session("b", PermissionMode::Manual),
        ],
        true,
    );
    assert_eq!(state.active.as_deref(), Some("a"));
    state.apply(&CodeEvent::Archived {
        session_id: "a".to_owned(),
    });
    assert!(state.sessions[0].archived);
    assert_eq!(state.active.as_deref(), Some("b"));
    state.apply(&CodeEvent::Archived {
        session_id: "b".to_owned(),
    });
    assert_eq!(state.active, None);
}

#[test]
fn errors_are_kept_until_the_next_successful_load() {
    let mut state = CodeState::default();
    state.apply(&CodeEvent::Error("Couldn't read sessions".to_owned()));
    assert_eq!(state.error.as_deref(), Some("Couldn't read sessions"));
    state.apply(&CodeEvent::Loaded {
        sessions: Vec::new(),
        sandboxed: false,
    });
    assert_eq!(state.error, None);
}

#[test]
fn draft_and_model_acknowledgements_do_not_change_another_session() {
    let mut state = loaded(
        vec![
            session("a", PermissionMode::Manual),
            session("b", PermissionMode::Plan),
        ],
        false,
    );
    let model = Some(crate::models::ModelKey {
        connection_id: "local".into(),
        model_id: "coder".into(),
    });
    state.apply(&CodeEvent::ModelChanged {
        session_id: "b".into(),
        model: model.clone(),
    });
    state.apply(&CodeEvent::DraftFailed {
        session_id: "b".into(),
        message: "Disk full".into(),
    });
    state.apply(&CodeEvent::DraftSaved {
        session_id: "a".into(),
        draft: "My draft".into(),
    });
    assert_eq!(state.active.as_deref(), Some("a"));
    assert_eq!(state.sessions[0].draft, "My draft");
    assert_eq!(state.sessions[0].model, None);
    assert_eq!(state.sessions[1].model, model);
    assert_eq!(state.sessions[1].draft, "");
    assert_eq!(state.draft_errors["b"], "Disk full");
    state.apply(&CodeEvent::DraftSaved {
        session_id: "b".into(),
        draft: "Recovered".into(),
    });
    assert!(state.draft_errors.is_empty());
    assert_eq!(state.sessions[1].draft, "Recovered");
}

#[test]
fn renaming_and_archiving_clear_errors_without_losing_other_sessions() {
    let mut state = loaded(
        vec![
            session("a", PermissionMode::Manual),
            session("b", PermissionMode::Plan),
        ],
        false,
    );
    state.apply(&CodeEvent::Error("Previous failure".into()));
    state.apply(&CodeEvent::Renamed {
        session_id: "a".into(),
        title: "Fix tests".into(),
    });
    assert_eq!(state.active_session().unwrap().title, "Fix tests");
    assert_eq!(state.sessions[1].title, "Session b");
    assert_eq!(state.error, None);
    state.apply(&CodeEvent::Error("Previous failure".into()));
    state.apply(&CodeEvent::Archived {
        session_id: "a".into(),
    });
    assert_eq!(state.active_session().unwrap().id, "b");
    assert_eq!(state.error, None);
}

#[test]
fn instructions_follow_their_session_and_stale_notifications_are_ignored() {
    let mut state = loaded(vec![session("a", PermissionMode::Manual)], false);
    let event = CodeEvent::InstructionsLoaded {
        session_id: "a".into(),
        files: vec![super::ProjectInstruction {
            path: "AGENTS.md".into(),
            text: "Project instructions".into(),
        }],
    };
    state.apply(&event);
    assert_eq!(state.instructions["a"][0].text, "Project instructions");
    state.apply(&CodeEvent::Archived {
        session_id: "a".into(),
    });
    state.apply(&event);
    assert!(state.instructions.is_empty());
    state.apply(&CodeEvent::Opened(session("a", PermissionMode::Manual)));
    state.apply(&event);
    state.apply(&CodeEvent::Loaded {
        sessions: Vec::new(),
        sandboxed: false,
    });
    assert!(state.instructions.is_empty());
}

#[test]
fn session_names_accept_unicode_and_reject_empty_multiline_and_oversized_names() {
    use super::normalize_session_title;
    assert_eq!(
        normalize_session_title("  تحسين الموقع  ").as_deref(),
        Some("تحسين الموقع")
    );
    assert!(normalize_session_title(&"🌱".repeat(200)).is_some());
    for invalid in [
        String::new(),
        "\t\n".to_owned(),
        "two\nlines".to_owned(),
        "nul\0byte".to_owned(),
        "x".repeat(201),
    ] {
        assert!(normalize_session_title(&invalid).is_none());
    }
}

#[test]
fn generated_titles_handle_unusual_folder_names_without_changing_the_folder() {
    use super::default_session_title;
    assert_eq!(default_session_title("  garden app  "), "garden app");
    assert_eq!(default_session_title("project\nname"), "project name");
    assert_eq!(default_session_title("\n\t"), "Project");
    assert_eq!(default_session_title(&"🌱".repeat(250)), "🌱".repeat(200));
}

#[test]
fn git_status_commits_and_failures_are_kept_per_session_and_dropped_on_archive() {
    let mut state = loaded(
        vec![
            session("a", PermissionMode::Manual),
            session("b", PermissionMode::Manual),
        ],
        false,
    );
    let status = GitStatus::parse("# branch.oid abc\0# branch.head main\0? new.rs\0");
    state.apply(&CodeEvent::Git {
        session_id: "a".into(),
        status: Some(status.clone()),
    });
    state.apply(&CodeEvent::Git {
        session_id: "b".into(),
        status: None,
    });
    assert_eq!(state.git["a"].status.as_ref(), Some(&status));
    assert!(state.git["b"].checked && state.git["b"].status.is_none());

    state.apply(&CodeEvent::GitFailed {
        session_id: "a".into(),
        message: "Nothing to commit.".into(),
    });
    assert_eq!(state.git["a"].error.as_deref(), Some("Nothing to commit."));
    assert_eq!(state.git["b"].error, None);
    state.apply(&CodeEvent::Committed {
        session_id: "a".into(),
        commit: "def".into(),
    });
    assert_eq!(state.git["a"].last_commit.as_deref(), Some("def"));
    assert_eq!(
        state.git["a"].error, None,
        "a commit clears the old failure"
    );

    state.apply(&CodeEvent::Archived {
        session_id: "a".into(),
    });
    assert!(!state.git.contains_key("a"));
    assert!(state.git.contains_key("b"));
}

#[test]
fn saved_approvals_are_listed_once_per_session() {
    let mut state = loaded(vec![session("a", PermissionMode::Manual)], false);
    let rule = super::PermissionRule {
        effect: super::RuleEffect::Allow,
        target: super::RuleTarget::Tool {
            action: "webfetch".into(),
            pattern: "https://docs.rs/*".into(),
        },
    };
    for _ in 0..2 {
        state.apply(&CodeEvent::ApprovalSaved {
            session_id: "a".into(),
            rule: rule.clone(),
        });
    }
    assert_eq!(state.approvals["a"], vec![rule]);
    assert!(!state.approvals.contains_key("b"));
    state.apply(&CodeEvent::ApprovalsCleared {
        session_id: "a".into(),
    });
    assert!(!state.approvals.contains_key("a"));
}

#[test]
fn a_question_card_opens_closes_and_never_outlives_its_turn() {
    use crate::code::question::{QuestionOption, QuestionPrompt};

    let prompt = QuestionPrompt {
        question: "Which database?".to_owned(),
        header: "Database".to_owned(),
        options: vec![QuestionOption {
            label: "SQLite".to_owned(),
            description: "No server".to_owned(),
        }],
        multiple: false,
    };
    let open = |call: &str| CodeEvent::Question {
        session_id: "s1".to_owned(),
        call_id: call.to_owned(),
        questions: Some(vec![prompt.clone()]),
    };
    let close = |call: &str| CodeEvent::Question {
        session_id: "s1".to_owned(),
        call_id: call.to_owned(),
        questions: None,
    };
    let mut state = CodeState::default();
    state.apply(&open("q1"));
    assert_eq!(
        state.questions.get("s1").map(|(id, _)| id.as_str()),
        Some("q1")
    );
    // Closing a different card leaves the open one alone.
    state.apply(&close("q0"));
    assert!(state.questions.contains_key("s1"));
    state.apply(&close("q1"));
    assert!(!state.questions.contains_key("s1"));

    state.apply(&open("q2"));
    state.apply(&CodeEvent::TurnEnded {
        session_id: "s1".to_owned(),
        error: None,
        undoable: false,
    });
    assert!(!state.questions.contains_key("s1"));
}

#[test]
fn a_steered_message_joins_the_running_turn_and_the_inbox_clears() {
    use crate::code::inbox::{Delivery, QueuedMessage};
    let mut state = CodeState::default();
    state.apply(&CodeEvent::TurnStarted {
        session_id: "s1".into(),
        prompt: "Tidy the project".into(),
    });
    state.apply(&CodeEvent::Inbox {
        session_id: "s1".into(),
        messages: vec![QueuedMessage {
            id: 1,
            text: "Use tabs".into(),
            delivery: Delivery::Steer,
        }],
    });
    assert_eq!(state.inbox["s1"].len(), 1);
    state.apply(&CodeEvent::Steered {
        session_id: "s1".into(),
        prompt: "Use tabs".into(),
    });
    state.apply(&CodeEvent::Inbox {
        session_id: "s1".into(),
        messages: Vec::new(),
    });
    assert!(!state.inbox.contains_key("s1"));
    let transcript = &state.transcripts["s1"];
    assert!(transcript.running);
    assert_eq!(
        transcript.entries.last(),
        Some(&crate::code::CodeEntry::Prompt("Use tabs".into()))
    );
}

#[test]
fn only_requests_to_the_helper_can_be_gone_back_to() {
    let mut state = CodeState::default();
    for prompt in ["Make it blue", "!ls", "Now add tests"] {
        state.apply(&CodeEvent::TurnStarted {
            session_id: "s1".into(),
            prompt: prompt.into(),
        });
        state.apply(&CodeEvent::Steered {
            session_id: "s1".into(),
            prompt: "and quickly".into(),
        });
        state.apply(&CodeEvent::TurnEnded {
            session_id: "s1".into(),
            error: None,
            undoable: false,
        });
    }
    let transcript = &state.transcripts["s1"];
    // Each round is a prompt, a steer and the turn's end; of the three prompts
    // (0, 3 for `!ls`, 6) only the two requests count.
    assert_eq!(transcript.request_starts, [0, 6]);
    let rewound = transcript.rewound(6, Vec::new()).unwrap();
    assert_eq!(rewound.request_starts, [0]);
}

#[test]
fn manual_compaction_marks_busy_without_inventing_a_user_turn() {
    let mut state = CodeState::default();
    state.apply(&CodeEvent::TurnStarted {
        session_id: "s1".into(),
        prompt: "Original request".into(),
    });
    state.apply(&CodeEvent::TurnEnded {
        session_id: "s1".into(),
        error: None,
        undoable: true,
    });
    state.apply(&CodeEvent::CompactionStarted {
        session_id: "s1".into(),
    });
    let transcript = &state.transcripts["s1"];
    assert!(transcript.running);
    assert!(transcript.undoable);
    assert_eq!(
        transcript
            .entries
            .iter()
            .filter(|entry| matches!(entry, crate::code::CodeEntry::Prompt(_)))
            .count(),
        1
    );
    state.apply(&CodeEvent::TurnEnded {
        session_id: "s1".into(),
        error: Some("Stopped.".into()),
        undoable: true,
    });
    assert!(!state.transcripts["s1"].running);
}

#[test]
fn background_continuation_keeps_the_original_request_and_undo_boundary() {
    let mut state = CodeState::default();
    state.apply(&CodeEvent::TurnStarted {
        session_id: "s1".into(),
        prompt: "Run the tests".into(),
    });
    state.apply(&CodeEvent::TurnEnded {
        session_id: "s1".into(),
        error: None,
        undoable: true,
    });
    state.apply(&CodeEvent::ContinuationStarted {
        session_id: "s1".into(),
    });
    let transcript = &state.transcripts["s1"];
    assert!(transcript.running);
    assert!(transcript.undoable);
    assert_eq!(
        transcript
            .entries
            .iter()
            .filter(|entry| matches!(entry, crate::code::CodeEntry::Prompt(_)))
            .count(),
        1
    );
}

#[test]
fn the_unused_settings_note_is_in_the_conversation_once() {
    let mut transcript = super::CodeTranscript::default();
    let note = super::unused_settings_note("opencode.json", false, &["share".into()]);
    for text in [note.as_str(), "Trying again.", &note, "Trying again."] {
        transcript.notice(text);
    }
    let changed = super::unused_settings_note("opencode.json", false, &["theme".into()]);
    transcript.notice(&changed);
    let said: Vec<&str> = transcript
        .entries
        .iter()
        .filter_map(|entry| match entry {
            super::CodeEntry::Notice { text, .. } => Some(text.as_str()),
            _ => None,
        })
        .collect();
    // Other notes may repeat, and different settings are a different note.
    assert_eq!(
        said,
        [note.as_str(), "Trying again.", "Trying again.", &changed]
    );
}

#[test]
fn notices_join_the_conversation_and_print_as_retry_or_notice_lines() {
    use crate::code::headless::headless_line;
    use crate::code::turns::CodeEntry;

    let notice = |text: &str| CodeEvent::Notice {
        session_id: "s1".to_owned(),
        text: text.to_owned(),
    };
    let mut state = CodeState::default();
    state.apply(&notice("Attempt 2 – retrying in 4s"));
    let entries = &state.transcripts["s1"].entries;
    assert!(matches!(
        entries.last(),
        Some(CodeEntry::Notice { text, error: false }) if text == "Attempt 2 – retrying in 4s"
    ));

    let retry = headless_line(&notice("Attempt 2 – retrying in 4s"), 7).expect("line");
    assert!(retry.contains("\"type\":\"retry\""), "{retry}");
    let other = headless_line(&notice("Older messages were summarised."), 7).expect("line");
    assert!(other.contains("\"type\":\"notice\""), "{other}");
}

#[test]
fn file_tabs_open_close_and_stay_bounded() {
    use super::{FolderEntry, MAX_OPEN_FILES};
    let mut state = loaded(vec![session("a", PermissionMode::Manual)], false);
    state.apply(&CodeEvent::Folder {
        session_id: "a".into(),
        path: String::new(),
        entries: vec![
            FolderEntry {
                path: "src".into(),
                is_folder: true,
            },
            FolderEntry {
                path: "README.md".into(),
                is_folder: false,
            },
        ],
        truncated: false,
    });
    for n in 0..=MAX_OPEN_FILES {
        state.apply(&CodeEvent::FileOpened {
            session_id: "a".into(),
            path: format!("src/{n}.rs"),
            text: format!("// {n}"),
        });
    }
    let files = &state.files["a"];
    assert_eq!(files.folders[""].items.len(), 2);
    assert_eq!(
        files.open.len(),
        MAX_OPEN_FILES,
        "the oldest tab closes first"
    );
    assert_eq!(files.open[0].path, "src/1.rs");
    assert_eq!(files.active_file().map(|f| f.text.as_str()), Some("// 8"));

    // Reopening a tab moves it to the front without a duplicate.
    state.apply(&CodeEvent::FileOpened {
        session_id: "a".into(),
        path: "src/3.rs".into(),
        text: "// 3 again".into(),
    });
    let files = &state.files["a"];
    assert_eq!(files.open.len(), MAX_OPEN_FILES);
    assert_eq!(files.active.as_deref(), Some("src/3.rs"));

    // Closing the active tab shows its left neighbour; closing the rest empties the pane.
    state.apply(&CodeEvent::FileClosed {
        session_id: "a".into(),
        path: "src/3.rs".into(),
    });
    assert_eq!(state.files["a"].active.as_deref(), Some("src/8.rs"));
    state.apply(&CodeEvent::FileClosed {
        session_id: "a".into(),
        path: "src/1.rs".into(),
    });
    assert_eq!(state.files["a"].active.as_deref(), Some("src/8.rs"));
    for path in state.files["a"]
        .open
        .iter()
        .map(|f| f.path.clone())
        .collect::<Vec<_>>()
    {
        state.apply(&CodeEvent::FileClosed {
            session_id: "a".into(),
            path,
        });
    }
    assert_eq!(state.files["a"].active, None);
    assert_eq!(state.files["a"].open.len(), 0);

    // A failure is kept beside the listing until the next success; archiving forgets all.
    state.apply(&CodeEvent::FileFailed {
        session_id: "a".into(),
        path: "secret.bin".into(),
        message: "secret.bin isn't UTF-8 text.".into(),
    });
    assert_eq!(
        state.files["a"].error.as_ref().map(|(p, _)| p.as_str()),
        Some("secret.bin")
    );
    state.apply(&CodeEvent::FilesFound {
        session_id: "a".into(),
        query: "read".into(),
        paths: vec!["README.md".into()],
        truncated: false,
    });
    assert_eq!(
        state.files["a"].found.as_ref().unwrap().paths,
        ["README.md"]
    );
    state.apply(&CodeEvent::Archived {
        session_id: "a".into(),
    });
    assert!(!state.files.contains_key("a"));
}

#[test]
fn language_choices_are_one_short_line_and_follow_the_session() {
    use super::{LANGUAGES, normalize_language};
    assert!(LANGUAGES.contains(&"Python") && LANGUAGES.contains(&"Rust"));
    assert_eq!(normalize_language("  "), Ok(None));
    assert_eq!(normalize_language(" Go "), Ok(Some("Go".into())));
    assert!(normalize_language(&"x".repeat(41)).is_err());
    assert!(normalize_language("a\nb").is_err());
    let mut state = loaded(vec![session("a", PermissionMode::Manual)], false);
    state.apply(&CodeEvent::LanguageChanged {
        session_id: "a".into(),
        language: Some("Python".into()),
    });
    assert_eq!(state.sessions[0].language.as_deref(), Some("Python"));
}

#[test]
fn a_save_acknowledgement_updates_only_its_tab_without_switching_the_active_file() {
    let mut state = loaded(vec![session("a", PermissionMode::Manual)], false);
    for path in ["first.txt", "second.txt"] {
        state.apply(&CodeEvent::FileOpened {
            session_id: "a".into(),
            path: path.into(),
            text: "original".into(),
        });
    }
    state.apply(&CodeEvent::FileSaved {
        session_id: "a".into(),
        path: "first.txt".into(),
        text: "saved edit".into(),
    });
    assert_eq!(state.files["a"].active.as_deref(), Some("second.txt"));
    assert_eq!(
        state.files["a"]
            .open
            .iter()
            .find(|f| f.path == "first.txt")
            .unwrap()
            .text,
        "saved edit"
    );
    state.apply(&CodeEvent::FileClosed {
        session_id: "a".into(),
        path: "first.txt".into(),
    });
    state.apply(&CodeEvent::FileSaved {
        session_id: "a".into(),
        path: "first.txt".into(),
        text: "late save".into(),
    });
    assert_eq!(
        state.files["a"].open.len(),
        1,
        "a late save never reopens a closed tab"
    );
}

#[test]
fn board_access_is_kept_by_address() {
    use crate::code::board_access::BoardAccess;

    let mut state = CodeState::default();
    state.apply(&CodeEvent::BoardAccess {
        address: " pi@raspberrypi.local ".into(),
        access: BoardAccess::Checking,
    });
    state.apply(&CodeEvent::BoardAccess {
        address: "pi@raspberrypi.local".into(),
        access: BoardAccess::Ready,
    });
    assert_eq!(state.board_access.len(), 1);
    assert_eq!(
        state.board_access["pi@raspberrypi.local"],
        BoardAccess::Ready
    );
}

#[test]
fn goals_belong_to_known_sessions_and_reload_discards_stale_state() {
    let mut state = loaded(
        vec![
            session("a", PermissionMode::Manual),
            session("b", PermissionMode::Manual),
        ],
        false,
    );
    let goal = super::goal::GoalState::new(1, "Check the parser".into()).unwrap();
    for id in ["a", "unknown"] {
        state.apply(&CodeEvent::GoalChanged {
            session_id: id.into(),
            goal: Some(goal.clone()),
        });
    }
    assert_eq!(state.goals.len(), 1);
    state.apply(&CodeEvent::Opened(session("b", PermissionMode::Plan)));
    assert!(!state.goals.contains_key("b"));
    assert_eq!(state.goals.get("a"), Some(&goal));
    state.apply(&CodeEvent::GoalChanged {
        session_id: "a".into(),
        goal: None,
    });
    assert!(state.goals.is_empty());
    state.apply(&CodeEvent::GoalChanged {
        session_id: "a".into(),
        goal: Some(goal),
    });
    state.apply(&CodeEvent::Loaded {
        sessions: vec![session("a", PermissionMode::Manual)],
        sandboxed: false,
    });
    assert!(state.goals.is_empty());
}

#[test]
fn unused_settings_are_said_in_plain_words_naming_the_file() {
    let keys = ["autoupdate".to_owned(), "share".to_owned()];
    let own = super::unused_settings_note("~/.config/opencode/opencode.jsonc", true, &keys);
    assert_eq!(
        own,
        "Some settings in your OpenCode file (~/.config/opencode/opencode.jsonc) don't apply in Sovra: autoupdate, share."
    );
    assert!(super::is_unused_settings_note(&own));
    assert!(super::is_unused_settings_note(
        &super::unused_settings_note("opencode.json", false, &keys)
    ));
    assert!(!super::is_unused_settings_note("Trying again."));
}

#[test]
fn a_session_saved_before_terminals_is_a_conversation_and_saves_the_same() {
    use super::Surface;
    let saved = serde_json::to_string(&session("a", PermissionMode::Manual)).expect("a session");
    assert!(!saved.contains("surface"), "{saved}");
    let read: CodeSessionSummary = serde_json::from_str(&saved).expect("an older session");
    assert_eq!(read.surface, Surface::Transcript);
    assert_eq!(Surface::default(), Surface::Transcript);

    let mut own_screen = session("b", PermissionMode::Manual);
    own_screen.surface = Surface::Terminal;
    let saved = serde_json::to_string(&own_screen).expect("a session");
    assert!(saved.contains(r#""surface":"Terminal""#), "{saved}");
    let read: CodeSessionSummary = serde_json::from_str(&saved).expect("a terminal session");
    assert_eq!(read, own_screen);
}

#[test]
fn the_latest_terminal_state_is_kept_per_session_until_it_is_archived() {
    use super::terminal_state::TerminalState;
    let tells = |id: &str, state, working_on: &str| CodeEvent::TerminalAgent {
        session_id: id.into(),
        state,
        working_on: working_on.into(),
    };
    let mut state = loaded(
        vec![
            session("a", PermissionMode::Manual),
            session("b", PermissionMode::Manual),
        ],
        false,
    );
    assert!(state.terminal_states.is_empty());
    state.apply(&tells("a", TerminalState::Starting, ""));
    state.apply(&tells("a", TerminalState::Working, "Fix the gate"));
    state.apply(&tells("b", TerminalState::Waiting { rang: true }, "Paint"));
    assert_eq!(
        state.terminal_states.get("a"),
        Some(&(TerminalState::Working, "Fix the gate".to_owned()))
    );
    assert_eq!(
        state.terminal_states.get("b"),
        Some(&(TerminalState::Waiting { rang: true }, "Paint".to_owned()))
    );
    assert_eq!(state.board.wants_a_look(), 1, "the board hears it too");

    state.apply(&tells("gone", TerminalState::Working, ""));
    assert!(!state.terminal_states.contains_key("gone"));

    state.apply(&CodeEvent::Archived {
        session_id: "b".into(),
    });
    assert!(!state.terminal_states.contains_key("b"));
    state.apply(&tells("b", TerminalState::Ended { ok: true }, ""));
    assert!(!state.terminal_states.contains_key("b"), "a late word");

    state.apply(&CodeEvent::Loaded {
        sessions: vec![session("b", PermissionMode::Manual)],
        sandboxed: false,
    });
    assert!(state.terminal_states.is_empty());
}
