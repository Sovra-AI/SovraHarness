use super::{CodeEvent, CodeSessionSummary, CodeState, PermissionMode};

fn session(id: &str, mode: PermissionMode) -> CodeSessionSummary {
    CodeSessionSummary {
        id: id.to_owned(),
        title: format!("Session {id}"),
        folder: format!("/work/{id}"),
        mode,
        archived: false,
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
