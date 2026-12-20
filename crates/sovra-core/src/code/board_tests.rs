use super::*;
use crate::code::goal::GoalState;
use crate::code::inbox::QueuedMessage;
use crate::code::{CallKind, FileChange, PermissionMode};

pub(crate) fn session(id: &str, folder: &str) -> CodeSessionSummary {
    CodeSessionSummary {
        last_active: None,
        number: None,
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
            request: None,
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
        number: None,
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

fn numbered(id: &str, number: Option<u32>) -> CodeSessionSummary {
    CodeSessionSummary {
        number,
        ..session(id, "/p")
    }
}

fn numbers(sessions: &[CodeSessionSummary]) -> Vec<(&str, Option<u32>)> {
    sessions
        .iter()
        .map(|session| (session.id.as_str(), session.number))
        .collect()
}

#[test]
fn a_new_agent_gets_the_lowest_free_number_and_nobody_elses_changes() {
    // Newest first, as the session book keeps them. A list from before numbers
    // reads 1, 2, 3 in the order the agents were started.
    let mut sessions = vec![
        numbered("c", None),
        numbered("b", None),
        numbered("a", None),
    ];
    assert!(number_sessions(&mut sessions));
    assert_eq!(
        numbers(&sessions),
        [("c", Some(3)), ("b", Some(2)), ("a", Some(1))]
    );
    assert!(!number_sessions(&mut sessions), "already numbered");

    // Archiving 2 frees it; the others keep theirs however the list is ordered.
    sessions[1].archived = true;
    sessions.swap(0, 2);
    assert!(number_sessions(&mut sessions));
    assert_eq!(
        numbers(&sessions),
        [("a", Some(1)), ("b", None), ("c", Some(3))]
    );

    // The next agent takes the free 2, the one after it 4.
    sessions.insert(0, numbered("d", None));
    sessions.insert(0, numbered("e", None));
    assert!(number_sessions(&mut sessions));
    assert_eq!(
        numbers(&sessions),
        [
            ("e", Some(4)),
            ("d", Some(2)),
            ("a", Some(1)),
            ("b", None),
            ("c", Some(3))
        ]
    );
}

#[test]
fn a_number_held_twice_or_a_zero_is_put_right() {
    let mut sessions = vec![
        numbered("newer", Some(1)),
        numbered("zero", Some(0)),
        numbered("older", Some(1)),
    ];
    assert!(number_sessions(&mut sessions));
    assert_eq!(
        numbers(&sessions),
        [("newer", Some(3)), ("zero", Some(2)), ("older", Some(1))]
    );
}

#[test]
fn the_first_agents_always_have_a_pane_and_later_ones_join_when_something_happens() {
    let ids = ["a", "b", "c", "d", "e"];
    let sessions: Vec<_> = ids
        .iter()
        .zip(1..)
        .map(|(id, number)| numbered(id, Some(number)))
        .collect();
    let mut desk = Desk::with(&sessions);
    let paned = |desk: &Desk, attended: Option<&str>| -> Vec<String> {
        desk.board
            .paned(attended, 3)
            .iter()
            .map(|card| card.id.clone())
            .collect()
    };
    assert_eq!(paned(&desk, None), ["a", "b", "c"]);

    // One of the first three starts working: nobody else gets or loses a pane.
    desk.see(&started("b"));
    assert_eq!(paned(&desk, None), ["a", "b", "c"]);

    // A later one joins while something is happening to it, in number order.
    desk.see(&started("e"));
    assert_eq!(paned(&desk, None), ["a", "b", "c", "e"]);
    // And so does the one being attended to, quiet as it is.
    assert_eq!(paned(&desk, Some("d")), ["a", "b", "c", "d", "e"]);
    assert_eq!(paned(&desk, Some("nobody")), ["a", "b", "c", "e"]);

    // An archived agent has none, and the next by number takes its place.
    desk.see(&CodeEvent::Archived {
        session_id: "a".into(),
    });
    assert_eq!(paned(&desk, None), ["b", "c", "d", "e"]);
    assert!(desk.board.paned(None, 0).iter().all(|card| card.id != "c"));
}

#[test]
fn the_page_orders_by_number_while_the_list_orders_by_what_needs_you() {
    let mut desk = Desk::with(&[
        numbered("c", Some(3)),
        numbered("b", Some(2)),
        numbered("a", Some(1)),
    ]);
    let by_number = |desk: &Desk| -> Vec<String> {
        desk.board
            .by_number()
            .iter()
            .map(|card| card.id.clone())
            .collect()
    };
    assert_eq!(by_number(&desk), ["a", "b", "c"]);

    // The third agent asks: it goes first in the list, and nowhere on the page.
    desk.see(&started("c"));
    desk.see(&call("c", "1", CallState::Asking, None));
    desk.see(&started("b"));
    assert_eq!(desk.board.cards()[0].id, "c");
    assert_eq!(by_number(&desk), ["a", "b", "c"]);
    assert_eq!(desk.board.get("c").unwrap().number, Some(3));
    assert_eq!(desk.board.numbered(2).unwrap().id, "b");
    assert!(desk.board.numbered(9).is_none());

    // Next and previous go round; the next one needing you is found from anywhere.
    assert_eq!(desk.board.neighbour(Some("c"), true).unwrap().id, "a");
    assert_eq!(desk.board.neighbour(Some("a"), false).unwrap().id, "c");
    assert_eq!(desk.board.neighbour(None, true).unwrap().id, "a");
    assert_eq!(desk.board.neighbour(None, false).unwrap().id, "c");
    assert_eq!(desk.board.next_needing_you(Some("a")).unwrap().id, "c");
    assert_eq!(desk.board.next_needing_you(Some("c")).unwrap().id, "c");
    assert_eq!(desk.board.next_needing_you(None).unwrap().id, "c");
    desk.see(&call("c", "1", CallState::Done, None));
    assert!(desk.board.next_needing_you(None).is_none());

    // An archived agent gives its number up and leaves the page.
    desk.see(&CodeEvent::Archived {
        session_id: "b".into(),
    });
    assert_eq!(by_number(&desk), ["a", "c"]);
    assert!(desk.board.numbered(2).is_none());
    assert_eq!(desk.board.get("b").unwrap().number, None);
    let empty = AgentBoard::default();
    assert!(empty.neighbour(None, true).is_none());
    assert!(empty.neighbour(None, false).is_none());
    assert!(empty.next_needing_you(None).is_none());
}

#[test]
fn the_whole_waiting_request_is_kept_however_long_it_is() {
    let mut desk = one();
    desk.see(&started("a"));
    let command = format!(
        "Run: git push origin {}\nand a second line",
        "x".repeat(900)
    );
    desk.see(&CodeEvent::Call {
        session_id: "a".into(),
        call: CodeCall {
            request: None,
            call_id: "1".into(),
            kind: CallKind::Command,
            summary: command.clone(),
            state: CallState::Asking,
            note: Some("It sends your work to the internet.".into()),
            output: String::new(),
            change: None,
            more_changes: Vec::new(),
        },
    });
    let ask = &desk.board.get("a").unwrap().asks[0];
    assert!(ask.line().chars().count() <= MAX_LINE + 1);
    assert_eq!(ask.whole(), command);
    assert_eq!(ask.why(), Some("It sends your work to the internet."));

    let long = "Why? ".repeat(300);
    let question = |text: &str| QuestionPrompt {
        question: text.into(),
        header: String::new(),
        options: Vec::new(),
        multiple: false,
    };
    desk.see(&CodeEvent::Question {
        session_id: "a".into(),
        call_id: "q".into(),
        questions: Some(vec![question(&long), question("And this?")]),
    });
    let ask = &desk.board.get("a").unwrap().asks[1];
    assert_eq!(ask.whole(), format!("{}\n\nAnd this?", long.trim()));
}

/// Seen live: agents last active hours before a restart said "just now".
#[test]
fn an_agent_from_before_a_restart_is_never_said_to_have_just_worked() {
    let desk = one();
    let shown = crate::remote_control::data::agents(&desk.board, None);
    assert_eq!(
        shown["agents"][0].get("last_active_ms"),
        Some(&serde_json::Value::Null),
        "nothing says when it last worked, so nothing is claimed"
    );
}

#[test]
fn only_the_agents_own_work_moves_when_it_was_last_active() {
    let mut old = session("old", "/work/shop");
    old.last_active = Some(Timestamp(-50));
    let mut older = session("older", "/work/shop");
    older.last_active = Some(Timestamp(-90));
    let mut desk = Desk::with(&[session("unknown", "/work/shop"), older, old]);
    let at = |desk: &Desk, id: &str| desk.board.get(id).expect("card").last_active;
    let order = |desk: &Desk| -> Vec<String> {
        desk.board
            .cards()
            .iter()
            .map(|card| card.id.clone())
            .collect()
    };
    // Latest work first; the one nothing is known about comes last.
    assert_eq!(order(&desk), ["old", "older", "unknown"]);
    assert_eq!(desk.board.get("old").expect("card").since, Timestamp(-50));

    desk.see(&CodeEvent::Renamed {
        session_id: "old".into(),
        title: "Shop".into(),
    });
    desk.see(&CodeEvent::Opened(session("old", "/work/shop")));
    assert_eq!(at(&desk, "old"), Some(Timestamp(-50)));
    assert_eq!(at(&desk, "unknown"), None);

    desk.see(&started("unknown"));
    let began = at(&desk, "unknown").expect("it works now");
    desk.see(&ended("unknown", None));
    assert!(at(&desk, "unknown").expect("it worked") > began);
}

#[test]
fn a_list_only_gets_a_request_it_can_show_whole() {
    let ask = |request: &str, why: Option<&str>| AgentAsk::Step {
        call_id: "1".into(),
        summary: "Run".into(),
        request: Request::new(request),
        changes: Vec::new(),
        why: why.map(Into::into),
    };
    assert_eq!(
        ask("Run cargo test", Some("It runs a program.")).brief(),
        Some("Run cargo test".to_owned())
    );
    assert_eq!(ask(&"x".repeat(201), None).brief(), None);
    assert_eq!(ask("a\nb\nc\nd\ne", None).brief(), None);
}

/// Closing Sovra over an agent that waits is not the agent doing something.
#[test]
fn stopping_or_answering_an_agent_is_not_its_own_work() {
    let at = |desk: &Desk| desk.board.get("a").expect("card").last_active;
    for error in [
        STOPPED.to_owned(),
        STOPPED_BY_CLOSING.to_owned(),
        format!("{STOPPED_BY_CLOSING}\nCould not save the conversation."),
    ] {
        let mut desk = one();
        desk.see(&started("a"));
        desk.see(&call("a", "1", CallState::Asking, None));
        let asked = at(&desk);
        // The same question, told again, is not a new one.
        desk.see(&call("a", "1", CallState::Asking, None));
        desk.see(&call("a", "1", CallState::Declined, None));
        desk.see(&call("a", "2", CallState::Failed, None));
        desk.see(&ended("a", Some(&error)));
        assert_eq!(at(&desk), asked, "{error}");
    }
    let mut desk = one();
    desk.see(&started("a"));
    let began = at(&desk);
    desk.see(&ended("a", Some("The model service is down.")));
    assert!(at(&desk) > began, "failing is its own");
}

#[test]
fn an_interrupted_agent_stays_in_sight_until_it_works_again_or_is_left() {
    use crate::code::unfinished::{History, Interrupted, RunId, Unfinished};
    let unfinished = |interrupted| CodeEvent::Unfinished {
        session_id: "a".into(),
        interrupted,
    };
    let known = || {
        Some(Interrupted::Known(Box::new(Unfinished::new(
            "a".into(),
            1,
            "Ship it",
            None,
            History::BeforeTurn,
            RunId::new(&"b".repeat(64)).unwrap(),
        ))))
    };
    let seen = CodeEvent::Seen {
        session_id: "a".into(),
    };
    let mut desk = one();
    assert_eq!(desk.see(&unfinished(known())), AgentState::Stuck);
    // The mark beside Code counts it, so it is seen from any page after a crash,
    // and going to the next one that needs you finds it.
    assert_eq!(desk.board.wants_a_look(), 1);
    assert_eq!(desk.board.next_needing_you(None).unwrap().id, "a");
    assert!(desk.board.get("a").unwrap().doing.contains("Sovra stopped"));
    assert_eq!(
        desk.see(&seen),
        AgentState::Stuck,
        "looking settles nothing"
    );

    // A command the person runs themselves is not the agent carrying on.
    desk.see(&started("a"));
    assert_eq!(desk.see(&ended("a", None)), AgentState::Stuck);

    // Left: quiet, and the same again for one that works on.
    assert_eq!(desk.see(&unfinished(None)), AgentState::Quiet);
    assert_eq!(desk.board.wants_a_look(), 0);
    assert!(desk.board.next_needing_you(None).is_none());
    desk.see(&unfinished(known()));
    desk.see(&unfinished(None));
    assert_eq!(desk.see(&started("a")), AgentState::Working);
    assert_eq!(desk.see(&ended("a", None)), AgentState::Finished);
    assert!(desk.board.get("a").unwrap().unfinished.is_none());
}

#[test]
fn carry_on_all_takes_only_agents_with_nothing_unfinished_or_left_going() {
    use crate::code::unfinished::{
        EarlierProgram, History, Interrupted, Leftovers, RunId, Step, Unfinished,
    };
    let record = |id: &str| {
        Unfinished::new(
            id.into(),
            1,
            "Ship it",
            None,
            History::WithEngine,
            RunId::new(&"b".repeat(64)).unwrap(),
        )
    };
    let offer = |id: &str, unfinished: Unfinished| CodeEvent::Unfinished {
        session_id: id.into(),
        interrupted: Some(Interrupted::Known(Box::new(unfinished))),
    };
    let mut desk = Desk::with(&[
        session("a", "/p"),
        session("b", "/p"),
        session("c", "/p"),
        session("d", "/p"),
        session("e", "/p"),
    ]);
    desk.see(&offer("a", record("a")));
    let mut pushing = record("b");
    pushing.steps = serde_json::from_value::<Vec<Step>>(serde_json::json!([{
        "call_id": "1", "kind": "Command", "summary": "Run git push", "state": "Running"
    }]))
    .unwrap();
    desk.see(&offer("b", pushing));
    desk.see(&offer("c", record("c")));
    desk.see(&CodeEvent::Leftovers {
        session_id: "c".into(),
        leftovers: Leftovers::Found(vec![EarlierProgram {
            pid: 7,
            started: 9,
            name: "npm run dev".into(),
        }]),
    });
    desk.see(&offer("d", record("d")));
    desk.see(&CodeEvent::Leftovers {
        session_id: "d".into(),
        leftovers: Leftovers::CannotTell,
    });
    desk.see(&CodeEvent::Unfinished {
        session_id: "e".into(),
        interrupted: Some(Interrupted::Unreadable("Damaged.".into())),
    });

    let mut interrupted: Vec<&str> = desk
        .board
        .interrupted()
        .iter()
        .map(|card| card.id.as_str())
        .collect();
    interrupted.sort_unstable();
    assert_eq!(interrupted, ["a", "b", "c", "d", "e"]);
    let mut together: Vec<&str> = desk
        .board
        .carry_on_together()
        .iter()
        .map(|card| card.id.as_str())
        .collect();
    together.sort_unstable();
    assert_eq!(
        together,
        ["a", "d"],
        "a step under way, a program still going and an unreadable note are each looked at alone"
    );

    // Left, or working again: no longer offered.
    desk.see(&CodeEvent::Unfinished {
        session_id: "a".into(),
        interrupted: None,
    });
    desk.see(&started("d"));
    assert_eq!(desk.board.carry_on_together().len(), 0);
}
