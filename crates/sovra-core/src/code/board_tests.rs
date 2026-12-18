use super::*;
use crate::code::goal::GoalState;
use crate::code::inbox::QueuedMessage;
use crate::code::{CallKind, FileChange, PermissionMode};

pub(crate) fn session(id: &str, folder: &str) -> CodeSessionSummary {
    CodeSessionSummary {
        id: id.into(),
        title: format!("Agent {id}"),
        folder: folder.into(),
        mode: PermissionMode::Manual,
        model: None,
        draft: String::new(),
        archived: false,
        device: None,
        language: None,
        worktree_root: None,
        project: None,
        thinking: crate::ai_tiers::ThinkingLevel::default(),
        engine: None,
        agent: None,
    }
}

pub(crate) struct Desk {
    pub(crate) board: AgentBoard,
    now: i64,
}

impl Desk {
    pub(crate) fn with(sessions: &[CodeSessionSummary]) -> Self {
        let mut desk = Self {
            board: AgentBoard::default(),
            now: 0,
        };
        desk.see(&CodeEvent::Loaded {
            sessions: sessions.to_vec(),
            sandboxed: false,
        });
        desk
    }

    pub(crate) fn see(&mut self, event: &CodeEvent) -> AgentState {
        self.now += 1;
        let id = self
            .board
            .apply(event, Timestamp(self.now))
            .map(str::to_owned);
        id.and_then(|id| self.board.get(&id).map(|card| card.state))
            .unwrap_or_default()
    }
}

pub(crate) fn started(id: &str) -> CodeEvent {
    CodeEvent::TurnStarted {
        session_id: id.into(),
        prompt: "Go".into(),
    }
}

pub(crate) fn ended(id: &str, error: Option<&str>) -> CodeEvent {
    CodeEvent::TurnEnded {
        session_id: id.into(),
        error: error.map(str::to_owned),
        undoable: false,
    }
}

pub(crate) fn call(id: &str, call_id: &str, state: CallState, file: Option<&str>) -> CodeEvent {
    CodeEvent::Call {
        session_id: id.into(),
        call: CodeCall {
            call_id: call_id.into(),
            kind: CallKind::Command,
            summary: format!("Run {call_id}"),
            state,
            note: None,
            output: String::new(),
            change: file.map(|path| FileChange::between(path, None, "x")),
            more_changes: Vec::new(),
        },
    }
}

fn one() -> Desk {
    Desk::with(&[session("a", "/p")])
}

#[test]
fn an_agent_goes_from_working_to_needs_you_to_finished_to_quiet() {
    let mut desk = one();
    assert_eq!(desk.see(&started("a")), AgentState::Working);
    assert_eq!(
        desk.see(&call("a", "1", CallState::Asking, None)),
        AgentState::NeedsYou
    );
    assert_eq!(desk.board.get("a").unwrap().doing, "Run 1");
    assert_eq!(
        desk.see(&call("a", "1", CallState::Running, None)),
        AgentState::Working
    );
    desk.see(&call("a", "1", CallState::Done, None));
    desk.see(&CodeEvent::Delta {
        session_id: "a".into(),
        thinking: false,
        text: "## **All** done".into(),
    });
    assert_eq!(desk.see(&ended("a", None)), AgentState::Finished);
    let card = desk.board.get("a").unwrap();
    assert_eq!((card.doing.as_str(), card.steps), ("All done", 1));
    assert_eq!(card.said_last(), "All done");
    let seen = CodeEvent::Seen {
        session_id: "a".into(),
    };
    assert_eq!(desk.see(&seen), AgentState::Quiet);
}

#[test]
fn several_open_asks_are_all_needed_before_it_works_again() {
    let mut desk = one();
    desk.see(&started("a"));
    desk.see(&call("a", "1", CallState::Asking, None));
    desk.see(&call("a", "2", CallState::Asking, None));
    assert_eq!(
        desk.see(&call("a", "1", CallState::Declined, None)),
        AgentState::NeedsYou
    );
    assert_eq!(
        desk.see(&call("a", "2", CallState::Running, None)),
        AgentState::Working
    );
}

#[test]
fn a_question_waits_for_the_person_and_its_own_row_does_not_clear_it() {
    let mut desk = one();
    desk.see(&started("a"));
    let ask = |questions| CodeEvent::Question {
        session_id: "a".into(),
        call_id: "q".into(),
        questions,
    };
    desk.see(&ask(Some(vec![QuestionPrompt {
        question: "Which colour?".into(),
        header: "Colour".into(),
        options: Vec::new(),
        multiple: false,
    }])));
    assert_eq!(
        desk.see(&call("a", "q", CallState::Running, None)),
        AgentState::NeedsYou
    );
    assert_eq!(desk.board.get("a").unwrap().doing, "Which colour?");
    assert_eq!(desk.see(&ask(None)), AgentState::Working);
}

#[test]
fn the_persons_own_stop_is_quiet_but_a_failure_is_not() {
    let mut desk = one();
    for error in [STOPPED, STOPPED_BY_CLOSING] {
        desk.see(&started("a"));
        assert_eq!(desk.see(&ended("a", Some(error))), AgentState::Quiet);
    }
    desk.see(&started("a"));
    assert_eq!(
        desk.see(&ended("a", Some("No connection.\nretry"))),
        AgentState::Stuck
    );
    assert_eq!(desk.board.get("a").unwrap().doing, "No connection.");
}

#[test]
fn a_turn_with_more_to_follow_is_not_finished() {
    let mut desk = one();
    let inbox = |messages| CodeEvent::Inbox {
        session_id: "a".into(),
        messages,
    };
    desk.see(&started("a"));
    desk.see(&inbox(vec![QueuedMessage {
        id: 1,
        text: "And then".into(),
        delivery: Delivery::Queue,
    }]));
    assert_eq!(desk.see(&ended("a", None)), AgentState::Working);
    desk.see(&inbox(Vec::new()));
    desk.see(&started("a"));
    assert_eq!(desk.see(&ended("a", None)), AgentState::Finished);

    let goal = GoalState::new(1, "Ship it".into()).unwrap();
    let changed = |goal| CodeEvent::GoalChanged {
        session_id: "a".into(),
        goal,
    };
    desk.see(&changed(Some(goal.clone())));
    desk.see(&started("a"));
    assert_eq!(desk.see(&ended("a", None)), AgentState::Working);
    assert_eq!(
        desk.see(&changed(Some(goal.pause("It needs a key.")))),
        AgentState::Stuck
    );
    assert_eq!(desk.board.get("a").unwrap().doing, "It needs a key.");
}

#[test]
fn the_board_puts_who_waited_longest_first_and_leaves_out_archived_ones() {
    let mut desk = Desk::with(&["a", "b", "c", "d"].map(|id| session(id, "/p")));
    for id in ["a", "b", "c", "d"] {
        desk.see(&started(id));
    }
    desk.see(&call("c", "1", CallState::Asking, None));
    desk.see(&call("b", "1", CallState::Asking, None));
    desk.see(&CodeEvent::Archived {
        session_id: "d".into(),
    });
    let order: Vec<&str> = desk
        .board
        .cards()
        .iter()
        .map(|card| card.id.as_str())
        .collect();
    assert_eq!(order, ["c", "b", "a"]);
    assert_eq!(desk.board.count(AgentState::NeedsYou), 2);
}

#[test]
fn copies_belong_to_their_project_and_overlaps_are_named() {
    let copy = |id: &str| CodeSessionSummary {
        project: Some("/p".into()),
        worktree_root: Some(format!("/trees/{id}")),
        ..session(id, &format!("/trees/{id}"))
    };
    let mut desk = Desk::with(&[
        copy("a"),
        copy("b"),
        session("main", "/p"),
        session("other", "/q"),
    ]);
    assert_eq!(desk.board.others_in_project("a").count(), 2);
    assert!(desk.board.get("a").unwrap().own_copy);
    assert!(!desk.board.get("main").unwrap().own_copy);
    for id in ["a", "b", "other"] {
        desk.see(&started(id));
        desk.see(&call(id, "1", CallState::Done, Some("src/lib.rs")));
    }
    assert_eq!(
        desk.board.overlaps("a"),
        [("src/lib.rs".to_owned(), "Agent b".to_owned())]
    );
    assert!(desk.board.get("b").unwrap().to_bring_in);
    assert!(!desk.board.get("main").unwrap().to_bring_in);
    desk.see(&CodeEvent::BroughtIn {
        session_id: "b".into(),
        into: "main".into(),
    });
    assert!(!desk.board.get("b").unwrap().to_bring_in);
    assert_eq!(desk.board.overlaps("a"), []);
    // More work, even by commands that name no files, can be brought in again.
    desk.see(&started("b"));
    assert!(desk.board.get("b").unwrap().to_bring_in);
}

#[test]
fn names_come_from_the_request() {
    assert_eq!(
        title_for("# Fix the login page\nmore"),
        "Fix the login page"
    );
    let long = title_for(&"word ".repeat(40));
    assert!(long.chars().count() <= MAX_TITLE + 1 && long.ends_with('…'));
    assert_eq!(title_for("  \n "), "New agent");
    assert_eq!(
        branch_for("Fix the login page!"),
        "sovra/fix-the-login-page"
    );
    assert_eq!(branch_for("修复登录"), "sovra/agent");
    for prompt in ["--force", "a..b", "@{x}", &"very-long-word".repeat(9)] {
        let branch = branch_for(prompt);
        assert_eq!(
            crate::code::valid_branch_name(&branch).as_deref(),
            Some(branch.as_str())
        );
    }
}
