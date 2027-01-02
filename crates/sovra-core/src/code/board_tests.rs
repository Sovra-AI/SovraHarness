use super::*;
use crate::code::goal::GoalState;
use crate::code::inbox::QueuedMessage;
use crate::code::{CallKind, FileChange, PermissionMode, RanOn};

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
        feature: None,
        surface: crate::code::Surface::Transcript,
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

#[test]
fn project_rows_keep_the_current_placeholder_after_reopening_an_old_session() {
    let mut saved = session("old", "/garden");
    saved.title = "New agent".into();
    let mut desk = Desk::with(std::slice::from_ref(&saved));
    assert_eq!(desk.board.get("old").unwrap().title, "New session");
    desk.see(&CodeEvent::Opened(saved));
    assert_eq!(desk.board.get("old").unwrap().title, "New session");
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
    assert!(long.chars().count() <= MAX_TITLE && !long.ends_with('…'));
    assert_eq!(title_for("  \n "), "New session");
    // Short and whole: no politeness, no word cut in half, no dangling "the".
    assert_eq!(
        title_for(
            "Could you please change the colour of the h1 heading to dark green and save a picture?"
        ),
        "Change the colour of the h1"
    );
    assert_eq!(
        title_for("hey, add a count command to notes.py. Then test it."),
        "Add a count command to notes.py"
    );
    assert_eq!(title_for("fix the footer"), "Fix the footer");
    assert_eq!(
        title_for("I would like you to make the sign-up page work on phones"),
        "Make the sign-up page work"
    );
    let unbroken = title_for(&"x".repeat(90));
    assert!(unbroken.chars().count() <= MAX_TITLE + 1);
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
    // It leads with one plain sentence that says where, never the whole of it.
    let headline = ask.headline();
    assert!(headline.starts_with("Run a command in "), "{headline}");
    assert!(headline.ends_with('…'), "{headline}");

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
        headline: "Run a command in app: Run".into(),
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

fn copy(id: &str) -> CodeSessionSummary {
    CodeSessionSummary {
        project: Some("/p".into()),
        worktree_root: Some(format!("/trees/{id}")),
        ..session(id, &format!("/trees/{id}"))
    }
}

fn changing(desk: &Desk, id: &str) -> Vec<String> {
    desk.board
        .get(id)
        .expect("card")
        .changing()
        .into_iter()
        .map(str::to_owned)
        .collect()
}

#[test]
fn a_card_says_which_files_its_running_turn_is_changing_and_forgets_them_when_it_ends() {
    let mut desk = Desk::with(&[session("a", "/p")]);
    desk.see(&started("a"));
    desk.see(&call("a", "1", CallState::Asking, Some("src/app.rs")));
    assert_eq!(changing(&desk, "a"), ["src/app.rs"]);
    desk.see(&call("a", "1", CallState::Running, Some("src/app.rs")));
    desk.see(&call("a", "2", CallState::Running, Some("./src/lib.rs")));
    desk.see(&call("a", "1", CallState::Done, Some("/p/src/app.rs")));
    // A finished step keeps its file while the turn runs: the agent is still on it.
    assert_eq!(changing(&desk, "a"), ["src/app.rs", "src/lib.rs"]);
    // A step that came to nothing gives its file up.
    desk.see(&call("a", "2", CallState::Declined, Some("src/lib.rs")));
    assert_eq!(changing(&desk, "a"), ["src/app.rs"]);
    desk.see(&ended("a", None));
    assert_eq!(changing(&desk, "a"), Vec::<String>::new());
    assert!(
        desk.board
            .get("a")
            .expect("card")
            .files
            .contains("src/app.rs")
    );
    // A stopped turn clears them too, and so does a new one.
    desk.see(&started("a"));
    desk.see(&call("a", "3", CallState::Running, Some("x.rs")));
    desk.see(&ended("a", Some(STOPPED)));
    assert_eq!(changing(&desk, "a"), Vec::<String>::new());
}

#[test]
fn a_file_another_agent_is_changing_in_the_same_folder_is_held_and_says_who_has_it() {
    let mut first = session("a", "/p");
    first.number = Some(2);
    first.title = "Add \"upload\"".into();
    first.engine = Some("claude".into());
    let mut desk = Desk::with(&[first, session("b", "/p/"), copy("c")]);
    desk.see(&started("a"));
    desk.see(&call("a", "1", CallState::Asking, Some("src/app.rs")));
    let held = desk
        .board
        .held_by_another("b", ["README.md", "./src/app.rs"])
        .expect("held");
    assert_eq!(held.path, "src/app.rs");
    assert_eq!(
        held.note(),
        "Not changed: src/app.rs is being changed in another session right now. Session 2 \"Add 'upload'\" (Claude) has it."
    );
    assert!(held.told().starts_with(
        "Sovra did not make this change: agent 2 \"Add 'upload'\" (Claude) is changing src/app.rs right now"
    ));
    // Its own file is not held from itself, and a free file is nobody's.
    assert_eq!(desk.board.held_by_another("a", ["src/app.rs"]), None);
    assert_eq!(desk.board.held_by_another("b", ["src/other.rs"]), None);
    // An agent in its own copy cannot overwrite it, so it is not refused.
    assert_eq!(desk.board.held_by_another("c", ["src/app.rs"]), None);
    // Once the turn ends the file is free.
    desk.see(&ended("a", None));
    assert_eq!(desk.board.held_by_another("b", ["src/app.rs"]), None);
}

#[test]
fn paths_are_compared_relative_to_the_agents_folder() {
    assert_eq!(claim_path("/p", "/p/src/app.rs"), "src/app.rs");
    assert_eq!(claim_path("/p/", "./src/app.rs"), "src/app.rs");
    assert_eq!(claim_path("C:\\p", "C:\\p\\src\\app.rs"), "src/app.rs");
    assert_eq!(claim_path("/p", "/pother/app.rs"), "/pother/app.rs");
    assert_eq!(claim_path("/p", " src/app.rs "), "src/app.rs");
}

#[test]
fn every_spelling_of_one_file_is_the_same_file() {
    for spelled in [
        "src/./app.rs",
        "src//app.rs",
        "lib/../src/app.rs",
        "./src/../src/app.rs",
        "/p/lib/../src/app.rs",
        "src\\app.rs",
    ] {
        assert_eq!(claim_path("/p", spelled), "src/app.rs", "{spelled}");
    }
    // A drive letter in either case is one drive.
    assert_eq!(claim_path("C:\\p", "c:\\p\\src\\app.rs"), "src/app.rs");
    assert_eq!(claim_path("c:/p", "C:/p/src/./app.rs"), "src/app.rs");
    // Out of the folder is out of it, in one spelling.
    assert_eq!(claim_path("/p", "../q/./app.rs"), "/q/app.rs");
    assert_eq!(claim_path("/p", "/q//app.rs"), "/q/app.rs");
    // A folder that is no full path still gets one spelling per file.
    assert_eq!(claim_path("p", "src/./app.rs"), "src/app.rs");
    assert_eq!(claim_path("p", "/q/../app.rs"), "/app.rs");
}

#[test]
fn a_held_file_is_held_however_the_second_agent_spells_it() {
    let mut desk = Desk::with(&[session("a", "/p"), session("b", "/p")]);
    desk.see(&started("a"));
    desk.see(&call("a", "1", CallState::Running, Some("src/app.rs")));
    for spelled in [
        "src/./app.rs",
        "src//app.rs",
        "lib/../src/app.rs",
        "/p/src/app.rs",
    ] {
        assert_eq!(
            desk.board
                .held_by_another("b", [spelled])
                .map(|held| held.path),
            Some("src/app.rs".to_owned()),
            "{spelled}"
        );
    }
    // The first agent's own odd spelling claims the same file.
    desk.see(&call(
        "a",
        "2",
        CallState::Running,
        Some("./docs//guide.md"),
    ));
    assert!(desk.board.held_by_another("b", ["docs/guide.md"]).is_some());
}

#[test]
fn where_disks_ignore_case_two_spellings_are_one_file() {
    assert!(same_file("src/app.rs", "src/app.rs", false));
    assert!(!same_file("Src/App.rs", "src/app.rs", false));
    assert!(same_file("Src/App.rs", "src/app.rs", true));
    assert!(!same_file("src/app.rs", "src/other.rs", true));
}

fn status(files: &[&str]) -> CodeEvent {
    CodeEvent::Git {
        session_id: "c".into(),
        status: Some(crate::code::GitStatus {
            commit: Some("abc".into()),
            files: files
                .iter()
                .map(|path| crate::code::GitFile {
                    path: (*path).to_owned(),
                    original: None,
                    staged: crate::code::FileState::Unchanged,
                    unstaged: crate::code::FileState::Modified,
                })
                .collect(),
            ..crate::code::GitStatus::default()
        }),
    }
}

#[test]
fn what_is_changed_in_an_agents_own_copy_counts_as_its_files_and_a_shared_folders_does_not() {
    let mut desk = Desk::with(&[session("a", "/p"), copy("c")]);
    desk.see(&status(&["src/app.rs"]));
    assert!(
        desk.board
            .get("c")
            .expect("card")
            .files
            .contains("src/app.rs")
    );
    let mut shared = status(&["src/app.rs"]);
    if let CodeEvent::Git { session_id, .. } = &mut shared {
        "a".clone_into(session_id);
    }
    desk.see(&shared);
    assert!(desk.board.get("a").expect("card").files.is_empty());
}

#[test]
fn after_a_restart_work_not_yet_brought_in_is_still_known_and_still_warned_about() {
    // Nothing has happened since Sovra started: both cards are quiet.
    let mut desk = Desk::with(&[copy("b"), copy("c"), session("a", "/p")]);
    assert_eq!(desk.board.overlaps("b"), []);
    assert!(!desk.board.get("c").expect("card").waits_to_be_brought_in());
    for id in ["b", "c"] {
        desk.see(&CodeEvent::CopyChanges {
            session_id: id.into(),
            files: vec!["src/app.rs".into(), format!("src/{id}.rs")],
        });
    }
    let card = desk.board.get("c").expect("card");
    assert!(card.waits_to_be_brought_in());
    assert!(card.to_bring_in);
    assert_eq!(
        desk.board.overlaps("b"),
        [("src/app.rs".to_owned(), "Agent c".to_owned())]
    );
    // A copy that holds nothing the project lacks is no longer offered.
    desk.see(&CodeEvent::CopyChanges {
        session_id: "c".into(),
        files: Vec::new(),
    });
    let card = desk.board.get("c").expect("card");
    assert!(!card.to_bring_in && !card.waits_to_be_brought_in());
    assert_eq!(desk.board.overlaps("b"), []);
    // Brought in: nothing waits any more.
    desk.see(&CodeEvent::BroughtIn {
        session_id: "b".into(),
        into: "main".into(),
    });
    assert!(!desk.board.get("b").expect("card").waits_to_be_brought_in());
}

#[test]
fn two_agents_in_one_copy_do_not_overlap_with_each_other() {
    // A fork of an agent works in the same copy as the agent it came from.
    let mut fork = copy("b");
    fork.id = "f".into();
    fork.title = "Agent f".into();
    let mut desk = Desk::with(&[copy("b"), fork, copy("c")]);
    for id in ["b", "f"] {
        desk.see(&CodeEvent::CopyChanges {
            session_id: id.into(),
            files: vec!["a.rs".into(), "b.rs".into()],
        });
    }
    assert_eq!(desk.board.overlaps("b"), []);
    assert_eq!(desk.board.overlaps("f"), []);
    // The same holds for what a status reports while Sovra runs.
    for id in ["b", "f"] {
        let mut seen = status(&["c.rs"]);
        if let CodeEvent::Git { session_id, .. } = &mut seen {
            id.clone_into(session_id);
        }
        desk.see(&seen);
    }
    assert_eq!(desk.board.overlaps("b"), []);
    // Another copy that changed the file still overlaps with both.
    desk.see(&CodeEvent::CopyChanges {
        session_id: "c".into(),
        files: vec!["a.rs".into()],
    });
    assert_eq!(
        desk.board.overlaps("c"),
        [
            ("a.rs".to_owned(), "Agent b".to_owned()),
            ("a.rs".to_owned(), "Agent f".to_owned())
        ]
    );
    // A phone is only told how many there are.
    for (id, shared) in [("b", 1), ("f", 1), ("c", 2)] {
        let card = desk.board.get(id).expect("card");
        assert_eq!(desk.board.overlap_count(card), shared);
        assert_eq!(desk.board.overlaps(id).len(), shared);
    }
}

#[test]
fn a_copy_of_one_folder_of_a_repository_names_files_from_that_folder() {
    // The project is `repo/web`: the agent's folder is `web` inside its copy.
    let inner = CodeSessionSummary {
        project: Some("/repo/web".into()),
        worktree_root: Some("/trees/c".into()),
        ..session("c", "/trees/c/web")
    };
    let mut desk = Desk::with(&[inner]);
    desk.see(&started("c"));
    desk.see(&call("c", "1", CallState::Done, Some("src/app.rs")));
    desk.see(&ended("c", None));
    // The status names files from the top of the copy.
    desk.see(&status(&[
        "web/src/app.rs",
        "web/new.rs",
        "docs/other.md",
        "webby/x.rs",
    ]));
    let files: Vec<&str> = desk
        .board
        .get("c")
        .expect("card")
        .files
        .iter()
        .map(String::as_str)
        .collect();
    assert_eq!(files, ["new.rs", "src/app.rs"]);
}

#[test]
fn a_card_carries_the_feature_its_agent_was_started_under() {
    let mut with = session("a", "/p");
    with.feature = Some(Feature {
        id: "f1".into(),
        goal: "Photo page".into(),
    });
    let desk = Desk::with(&[with, session("b", "/p")]);
    assert_eq!(
        desk.board
            .get("a")
            .and_then(|card| card.feature.as_ref())
            .map(|feature| feature.goal.as_str()),
        Some("Photo page")
    );
    assert_eq!(desk.board.get("b").expect("card").feature, None);
}

fn model(id: &str) -> crate::models::ModelKey {
    crate::models::ModelKey {
        connection_id: "or".into(),
        model_id: id.into(),
    }
}

fn runs_on(desk: &Desk) -> Option<RanOn> {
    desk.board.get("a").and_then(AgentCard::runs_on)
}

#[test]
fn an_agent_names_the_model_its_requests_really_run_on() {
    let mut desk = one();
    // Following the project or the app, nothing is known until a request starts.
    assert_eq!(runs_on(&desk), None);
    desk.see(&CodeEvent::ModelInUse {
        session_id: "a".into(),
        on: RanOn::Model(model("x-ai/grok-4")),
    });
    desk.see(&started("a"));
    assert_eq!(runs_on(&desk), Some(RanOn::Model(model("x-ai/grok-4"))));
    desk.see(&ended("a", None));
    // It still follows the project, which ran on that model.
    assert_eq!(runs_on(&desk), Some(RanOn::Model(model("x-ai/grok-4"))));
    // Another helper is named by its own choices, never by Sovra's.
    let mut other = session("a", "/p");
    other.engine = Some("claude".into());
    let desk = Desk::with(&[other]);
    assert_eq!(runs_on(&desk), None);
}

#[test]
fn a_model_chosen_while_it_works_shows_once_it_takes_hold() {
    let mut desk = one();
    desk.see(&CodeEvent::ModelInUse {
        session_id: "a".into(),
        on: RanOn::ChatModel,
    });
    desk.see(&started("a"));
    desk.see(&CodeEvent::ModelChanged {
        session_id: "a".into(),
        model: Some(model("anthropic/claude-haiku-5.5")),
    });
    // Held "from its next step": the running request still uses the chat model.
    assert_eq!(runs_on(&desk), Some(RanOn::ChatModel));
    desk.see(&ended("a", None));
    assert_eq!(
        runs_on(&desk),
        Some(RanOn::Model(model("anthropic/claude-haiku-5.5")))
    );
    // Chosen back to follow the project: what that is is said once it runs.
    desk.see(&CodeEvent::ModelChanged {
        session_id: "a".into(),
        model: None,
    });
    assert_eq!(runs_on(&desk), None);
    desk.see(&CodeEvent::ModelInUse {
        session_id: "a".into(),
        on: RanOn::ChatModel,
    });
    assert_eq!(runs_on(&desk), Some(RanOn::ChatModel));
}

#[test]
fn a_chosen_model_is_named_before_it_has_run() {
    let mut chosen = session("a", "/p");
    chosen.model = Some(model("google/gemini-3-flash"));
    let desk = Desk::with(&[chosen]);
    assert_eq!(
        runs_on(&desk),
        Some(RanOn::Model(model("google/gemini-3-flash")))
    );
    let card = desk.board.get("a").expect("card");
    assert_eq!(
        card.place_with("Sovra · Gemini 3 Flash"),
        "p · Sovra · Gemini 3 Flash"
    );
}

#[test]
fn refreshing_git_updates_matching_session_labels_and_ignores_older_results() {
    use crate::code::{
        CodeState, GitStatus,
        git_map::{Report, Repository},
    };
    let mut state = CodeState::default();
    state.apply(&CodeEvent::Loaded {
        sessions: vec![
            session("a", "/p"),
            session("b", "/p/"),
            session("c", "/other"),
        ],
        sandboxed: false,
    });
    let report = |request, changes: &str| {
        let id = "a".repeat(40);
        let mut repo = Repository::parse(
            "/p",
            &format!("worktree /p\0HEAD {id}\0branch refs/heads/main\0\0"),
            &format!("main\0{id}\0\0\0\0\0Start\n"),
        )
        .unwrap();
        repo.rows[0].set_status(GitStatus::parse(&format!(
            "# branch.head main\0# branch.oid {id}\0{changes}"
        )));
        CodeEvent::GitMap(std::sync::Arc::new(Report {
            project: "/p".to_owned(),
            request,
            result: Ok(Some(repo)),
        }))
    };
    state.apply(&report(1, "? notes.md\0"));
    assert_eq!(
        state.board.get("a").unwrap().workspace_label(),
        "Project · main · 1 unsaved file"
    );
    state.apply(&report(3, ""));
    state.apply(&report(2, "? older.md\0"));
    assert_eq!(
        state.board.get("b").unwrap().workspace_label(),
        "Project · main"
    );
    assert_eq!(
        state.board.get("c").unwrap().workspace_label(),
        "Project folder"
    );
    assert!(
        state.board.get("a").unwrap().files.is_empty(),
        "a project preview cannot attribute changes"
    );
}

#[test]
fn a_branch_change_follows_the_folder_including_the_other_agents_using_it() {
    let mut desk = Desk::with(&[
        session("a", "/p"),
        session("b", "/p/"),
        CodeSessionSummary {
            worktree_root: Some("/copies/test".into()),
            project: Some("/p".into()),
            ..session("c", "/copies/test")
        },
    ]);
    desk.see(&CodeEvent::Git {
        session_id: "a".into(),
        status: Some(crate::code::GitStatus::parse(
            "# branch.head feature/maps\0? map.rs\0",
        )),
    });
    let b = desk.board.get("b").unwrap();
    assert_eq!(b.branch.as_deref(), Some("feature/maps"));
    assert_eq!(
        b.workspace_label(),
        "Project · feature/maps · 1 unsaved file"
    );
    assert!(
        b.files.is_empty(),
        "a shared folder says nothing about who wrote a file"
    );
    assert_eq!(desk.board.get("c").unwrap().workspace_label(), "Own copy");
    desk.see(&CodeEvent::Git {
        session_id: "c".into(),
        status: Some(crate::code::GitStatus::parse(
            "# branch.head (detached)\0# branch.oid abc12345678\0",
        )),
    });
    let copy = desk.board.get("c").unwrap();
    assert_eq!(copy.workspace_label(), "Own copy · Detached at abc12345");
    assert!(copy.workspace_details().contains("/copies/test"));
    desk.see(&CodeEvent::Git {
        session_id: "b".into(),
        status: None,
    });
    assert_eq!(
        desk.board.get("a").unwrap().workspace_label(),
        "Project folder"
    );
    assert_eq!(
        desk.board.get("c").unwrap().workspace_label(),
        "Own copy · Detached at abc12345"
    );
}

#[test]
fn checkpoints_use_the_full_request_only_when_the_title_came_from_it() {
    assert_eq!(
        checkpoint_name("Build a…", Some("Build a map\nthen test it")),
        "Build a map"
    );
    assert_eq!(checkpoint_name("Build a…", Some("Hidden words")), "Build a");
    assert_eq!(checkpoint_name("Custom", Some("Custom request")), "Custom");
}

#[test]
fn a_linked_checkout_is_visible_without_claiming_it_as_a_managed_copy() {
    let root = if cfg!(windows) {
        "C:/links/garden"
    } else {
        "/links/garden"
    };
    let folder = format!("{root}/web");
    let mut state = crate::code::CodeState::default();
    state.apply(&CodeEvent::Loaded {
        sessions: vec![session("a", &folder), session("b", &folder)],
        sandboxed: false,
    });
    state.apply(&CodeEvent::Git {
        session_id: "b".into(),
        status: None,
    });
    let mut status = crate::code::GitStatus::parse("# branch.head garden/map\0");
    status.identify_worktree(&format!(
        "{root}\n/root/.git/worktrees/garden\n/root/.git\n"
    ));
    state.apply(&CodeEvent::Git {
        session_id: "a".into(),
        status: Some(status.clone()),
    });
    assert_eq!(state.git["b"].status, Some(status.clone()));
    let card = state.board.get("b").unwrap();
    assert!(!card.own_copy);
    assert_eq!(card.linked_root(), Some(root));
    assert_eq!(card.workspace_label(), "Worktree · garden/map");
    assert_eq!(
        card.workspace_details(),
        format!("Worktree · garden/map\nWorktree · {root}\nFolder · {folder}")
    );

    // A session moving to a new folder forgets the old checkout, even if
    // delayed status data later names a directory belonging to someone else.
    state.apply(&CodeEvent::Opened(session("b", "/elsewhere")));
    let moved = state.board.get("b").unwrap();
    assert_eq!(moved.branch, None);
    assert_eq!(moved.linked_root(), None);
    state.apply(&CodeEvent::Git {
        session_id: "b".into(),
        status: Some(status),
    });
    let moved = state.board.get("b").unwrap();
    assert_eq!(moved.linked_root(), None);
    assert!(!moved.workspace_details().contains(root));
}

fn told(id: &str, prompt: &str) -> CodeEvent {
    CodeEvent::TurnStarted {
        session_id: id.into(),
        prompt: prompt.into(),
    }
}

fn last_said(desk: &Desk, id: &str) -> Option<String> {
    desk.board.get(id).unwrap().last_said.clone()
}

#[test]
fn last_said_follows_the_latest_request_and_steered_message() {
    let mut desk = one();
    assert_eq!(last_said(&desk, "a"), None);
    desk.see(&told("a", "Build the  sign-up\npage"));
    assert_eq!(
        last_said(&desk, "a").as_deref(),
        Some("Build the sign-up page"),
        "kept on one line"
    );
    desk.see(&CodeEvent::Steered {
        session_id: "a".into(),
        prompt: "Use the blue button".into(),
    });
    assert_eq!(
        last_said(&desk, "a").as_deref(),
        Some("Use the blue button")
    );
    // Sovra's own request about the copy is not the person's words, and a turn
    // that carries on by itself says nothing new.
    desk.see(&ended("a", None));
    desk.see(&told("a", bring_in::UPDATE_SHOWN));
    desk.see(&CodeEvent::ContinuationStarted {
        session_id: "a".into(),
    });
    assert_eq!(
        last_said(&desk, "a").as_deref(),
        Some("Use the blue button")
    );

    desk.see(&told("a", &"long ".repeat(100)));
    let said = last_said(&desk, "a").unwrap();
    assert_eq!(said.chars().count(), 280, "{said}");
    assert!(said.ends_with("long…"), "{said}");
}

#[test]
fn last_said_skips_a_message_from_another_agent() {
    let mut desk = Desk::with(&[session("a", "/p"), session("b", "/p")]);
    desk.see(&told("a", "Fix the login form"));
    // As the conversation shows another agent's message (`agent_talk::shown`).
    desk.see(&CodeEvent::Steered {
        session_id: "a".into(),
        prompt: "From Agent b: I renamed the route".into(),
    });
    desk.see(&ended("a", None));
    desk.see(&told("a", "From Agent b: the tests pass now"));
    assert_eq!(last_said(&desk, "a").as_deref(), Some("Fix the login form"));

    // Only a session's name makes it a message from an agent.
    desk.see(&ended("a", None));
    desk.see(&told("a", "From now on: use tabs"));
    assert_eq!(
        last_said(&desk, "a").as_deref(),
        Some("From now on: use tabs")
    );
}

#[test]
fn last_said_is_restored_by_a_peek() {
    let mut desk = Desk::with(&[session("a", "/p"), session("b", "/p")]);
    let saved = CodeTranscript {
        entries: vec![
            crate::code::CodeEntry::Prompt("Add a dark theme".into()),
            crate::code::CodeEntry::Reply {
                text: "Done.".into(),
                thinking: String::new(),
            },
            crate::code::CodeEntry::Prompt("Make the header darker".into()),
            crate::code::CodeEntry::Prompt("From Agent b: I touched the header".into()),
            crate::code::CodeEntry::Prompt("  ".into()),
        ],
        ..CodeTranscript::default()
    };
    let peeked = |transcript| CodeEvent::Peeked {
        session_id: "a".into(),
        transcript,
        error: None,
    };
    desk.see(&peeked(None));
    assert_eq!(last_said(&desk, "a"), None);
    desk.see(&peeked(Some(saved.clone())));
    assert_eq!(
        last_said(&desk, "a").as_deref(),
        Some("Make the header darker")
    );

    // What was said in this run is later than anything saved.
    desk.see(&told("a", "Now the footer"));
    desk.see(&CodeEvent::ConversationRestored {
        session_id: "a".into(),
        transcript: saved,
    });
    assert_eq!(last_said(&desk, "a").as_deref(), Some("Now the footer"));
}

/// A saved conversation that ends with `prompts`.
fn saved_prompts(prompts: &[&str]) -> CodeTranscript {
    CodeTranscript {
        entries: prompts
            .iter()
            .map(|prompt| crate::code::CodeEntry::Prompt((*prompt).to_owned()))
            .collect(),
        ..CodeTranscript::default()
    }
}

fn peeked(id: &str, transcript: CodeTranscript) -> CodeEvent {
    CodeEvent::Peeked {
        session_id: id.into(),
        transcript: Some(transcript),
        error: None,
    }
}

#[test]
fn last_said_skips_a_letter_from_a_renamed_session() {
    let mut desk = Desk::with(&[session("a", "/p"), session("b", "/p")]);
    desk.see(&CodeEvent::Renamed {
        session_id: "b".into(),
        title: "Photo \"page\"".into(),
    });
    // A letter "Agent b" wrote before it was renamed, in a saved conversation.
    desk.see(&peeked(
        "a",
        saved_prompts(&[
            "Make the header darker",
            "From Agent b: I touched the header",
        ]),
    ));
    assert_eq!(
        last_said(&desk, "a").as_deref(),
        Some("Make the header darker")
    );

    // One that waited for the turn to end arrives under the old name, and a
    // later one under the new name, written as a letter writes it.
    desk.see(&told("a", "From Agent b: the tests pass now"));
    desk.see(&ended("a", None));
    desk.see(&told("a", "From Photo 'page': and the build"));
    assert_eq!(
        last_said(&desk, "a").as_deref(),
        Some("Make the header darker")
    );
}

#[test]
fn last_said_skips_a_letter_from_a_removed_session() {
    let mut desk = Desk::with(&[session("a", "/p"), session("b", "/p")]);
    desk.see(&CodeEvent::Loaded {
        sessions: vec![session("a", "/p")],
        sandboxed: false,
    });
    assert!(desk.board.get("b").is_none());
    desk.see(&told("a", "Fix the login form"));
    desk.see(&ended("a", None));
    desk.see(&told("a", "From Agent b: I renamed the route"));
    assert_eq!(last_said(&desk, "a").as_deref(), Some("Fix the login form"));
}

#[test]
fn last_said_in_a_saved_conversation_passes_over_anything_shaped_like_a_letter() {
    // "Old name" is what a session was called before Sovra was last started:
    // nothing here knows it, and the conversation does not say who wrote.
    let mut desk = Desk::with(&[session("a", "/p"), session("b", "/p")]);
    desk.see(&peeked(
        "a",
        saved_prompts(&["Add a dark theme", "From Old name: I touched the header"]),
    ));
    assert_eq!(last_said(&desk, "a").as_deref(), Some("Add a dark theme"));

    // Only that shape: the word alone, or no name before the colon, is theirs.
    let mut desk = Desk::with(&[session("a", "/p")]);
    desk.see(&peeked(
        "a",
        saved_prompts(&["Add a dark theme", "From here it looks fine\nship: yes"]),
    ));
    assert_eq!(
        last_said(&desk, "a").as_deref(),
        Some("From here it looks fine ship: yes")
    );
    assert!(letter_shaped("  From Agent b: hello"));
    assert!(!letter_shaped("From : hello"));
    assert!(!letter_shaped("Fromage: hello"));
}

#[test]
fn last_said_keeps_only_the_persons_words_about_a_goal() {
    use crate::code::goal;
    let mut desk = one();
    // `/goal Fix the login form`, as the runtime shows the request it starts.
    desk.see(&told("a", &goal::set_shown("Fix the login form")));
    assert_eq!(last_said(&desk, "a").as_deref(), Some("Fix the login form"));

    // Added while it works: steered in Sovra's wording.
    desk.see(&CodeEvent::Steered {
        session_id: "a".into(),
        prompt: goal::added_feedback(" make it blue "),
    });
    assert_eq!(last_said(&desk, "a").as_deref(), Some("make it blue"));

    // Added while it is idle: the request that carries on.
    desk.see(&ended("a", None));
    desk.see(&told("a", &goal::added_shown("and the footer")));
    assert_eq!(last_said(&desk, "a").as_deref(), Some("and the footer"));

    // The same from a saved conversation.
    let mut desk = one();
    desk.see(&peeked(
        "a",
        saved_prompts(&[
            "Goal: Fix the login form",
            "Added to the goal: make it blue",
        ]),
    ));
    assert_eq!(last_said(&desk, "a").as_deref(), Some("make it blue"));
}

#[test]
fn last_said_is_not_a_button_the_person_pressed() {
    let mut desk = one();
    desk.see(&told("a", "Fix the login form"));
    desk.see(&ended("a", None));
    desk.see(&told("a", crate::code::unfinished::CARRY_ON_SHOWN));
    assert_eq!(last_said(&desk, "a").as_deref(), Some("Fix the login form"));
}

#[test]
fn waiting_since_is_none_for_a_card_built_at_start_up() {
    let mut saved = session("a", "/p");
    saved.last_active = Some(Timestamp(5));
    let mut desk = Desk::with(&[saved]);
    let card = desk.board.get("a").unwrap();
    assert_eq!(card.since, Timestamp(5));
    assert_eq!(
        card.waiting_since(),
        None,
        "when Sovra first saw it is not how long it has waited"
    );
    desk.see(&started("a"));
    let card = desk.board.get("a").unwrap();
    assert_eq!(card.waiting_since(), Some(card.since));
}

#[test]
fn waiting_since_keeps_the_first_ask_time_while_needing_you() {
    let mut desk = one();
    desk.see(&started("a"));
    desk.see(&call("a", "1", CallState::Asking, None));
    let first = desk.board.get("a").unwrap().waiting_since();
    assert!(first.is_some());
    desk.see(&call("a", "2", CallState::Asking, None));
    // One of the two is answered: the session has still waited since the first.
    desk.see(&call("a", "1", CallState::Declined, None));
    let card = desk.board.get("a").unwrap();
    assert_eq!(card.state, AgentState::NeedsYou);
    assert_eq!(card.waiting_since(), first);
}

#[test]
fn seat_place_names_the_copy_folder_and_branch() {
    let mut desk = Desk::with(&[copy("login"), {
        // A project that is one folder of a larger repository.
        CodeSessionSummary {
            project: Some("/repo/web".into()),
            worktree_root: Some("/trees/cart".into()),
            ..session("cart", "/trees/cart/web/")
        }
    }]);
    desk.see(&CodeEvent::Git {
        session_id: "login".into(),
        status: Some(crate::code::GitStatus {
            branch: Some("feat/login".into()),
            ..crate::code::GitStatus::default()
        }),
    });
    let place = desk.board.get("login").unwrap().seat_place();
    assert_eq!(
        (place.name.as_str(), place.branch.as_deref(), place.own_copy),
        ("login", Some("feat/login"), true)
    );
    let place = desk.board.get("cart").unwrap().seat_place();
    assert_eq!(
        (place.name.as_str(), place.branch, place.own_copy),
        ("cart", None, true)
    );
}

#[test]
fn seat_place_of_a_project_folder_session_is_project_folder() {
    let desk = Desk::with(&[session("a", "/work/garden/"), {
        // Another folder of the same project, not a copy of its own.
        CodeSessionSummary {
            project: Some("/work/garden".into()),
            ..session("b", "/work/garden-review")
        }
    }]);
    let place = desk.board.get("a").unwrap().seat_place();
    assert_eq!(
        (place.name.as_str(), place.own_copy),
        ("project folder", false)
    );
    let place = desk.board.get("b").unwrap().seat_place();
    assert_eq!(
        (place.name.as_str(), place.own_copy),
        ("garden-review", false)
    );
}

#[test]
fn a_reply_that_is_only_a_block_of_code_is_told_by_what_is_in_it() {
    let mut desk = one();
    desk.see(&started("a"));
    desk.see(&CodeEvent::Delta {
        session_id: "a".into(),
        thinking: false,
        text: "```text\n24a12d9 first commit\n```".into(),
    });
    desk.see(&ended("a", None));
    let card = desk.board.get("a").unwrap();
    assert_eq!(card.doing, "24a12d9 first commit");
    assert_eq!(card.said_last(), "24a12d9 first commit");
}

fn terminal(id: &str, state: TerminalState, working_on: &str) -> CodeEvent {
    CodeEvent::TerminalAgent {
        session_id: id.into(),
        state,
        working_on: working_on.into(),
    }
}

#[test]
fn a_program_in_its_own_terminal_stands_as_working_then_needs_you() {
    let mut desk = Desk::with(&[session("a", "/garden"), session("b", "/garden")]);
    assert_eq!(
        desk.see(&terminal("a", TerminalState::Starting, "")),
        AgentState::Working
    );
    let card = desk.board.get("a").unwrap();
    assert_eq!(card.doing, "Starting…");
    assert_eq!(card.last_active, Some(Timestamp(2)));
    assert!(card.active, "other agents are told about it");

    assert_eq!(
        desk.see(&terminal("a", TerminalState::Working, "Fix the gate")),
        AgentState::Working
    );
    let card = desk.board.get("a").unwrap();
    assert_eq!(card.doing, "Fix the gate");
    assert_eq!(card.since, Timestamp(2), "still the same stretch of work");
    assert_eq!(desk.board.wants_a_look(), 0);

    // Quiet long enough: the same state a question puts an agent in, so the count
    // and "next that needs you" include it without knowing it is a terminal.
    assert_eq!(
        desk.see(&terminal(
            "a",
            TerminalState::Waiting { rang: false },
            "Fix the gate"
        )),
        AgentState::NeedsYou
    );
    let card = desk.board.get("a").unwrap();
    assert_eq!(card.doing, "Fix the gate");
    assert_eq!(card.since, Timestamp(4));
    assert!(card.changing().is_empty());
    assert_eq!(desk.board.wants_a_look(), 1);
    assert_eq!(desk.board.count(AgentState::NeedsYou), 1);
    assert_eq!(
        desk.board
            .next_needing_you(Some("b"))
            .map(|c| c.id.as_str()),
        Some("a")
    );

    // The bell changes its words only when the program gave none.
    desk.see(&terminal("a", TerminalState::Waiting { rang: true }, ""));
    let card = desk.board.get("a").unwrap();
    assert_eq!(
        (card.state, card.doing.as_str()),
        (AgentState::NeedsYou, "Asked for you")
    );
    assert_eq!(
        card.since,
        Timestamp(4),
        "it has waited since it went quiet"
    );
    assert_eq!(
        card.last_active,
        Some(Timestamp(4)),
        "waiting is not activity"
    );
    desk.see(&terminal("a", TerminalState::Waiting { rang: false }, ""));
    assert_eq!(desk.board.get("a").unwrap().doing, "Waiting for you");

    // Looking at it does not answer it; only the program working again does.
    let seen = CodeEvent::Seen {
        session_id: "a".into(),
    };
    assert_eq!(desk.see(&seen), AgentState::NeedsYou);
    assert_eq!(
        desk.see(&terminal("a", TerminalState::Working, "")),
        AgentState::Working
    );
    assert_eq!(desk.board.get("a").unwrap().doing, "Working…");
    assert_eq!(desk.board.wants_a_look(), 0);
    assert_eq!(desk.board.get("b").unwrap().state, AgentState::Quiet);
}

#[test]
fn a_program_that_ended_is_finished_or_could_not_finish() {
    let mut desk = Desk::with(&[session("a", "/garden"), session("b", "/garden")]);
    desk.see(&terminal("a", TerminalState::Working, "Fix the gate"));
    assert_eq!(
        desk.see(&terminal(
            "a",
            TerminalState::Ended { ok: true },
            "Fix the gate"
        )),
        AgentState::Finished
    );
    assert_eq!(desk.board.get("a").unwrap().doing, "Fix the gate");
    let seen = CodeEvent::Seen {
        session_id: "a".into(),
    };
    assert_eq!(desk.see(&seen), AgentState::Quiet, "read, like any agent");

    desk.see(&terminal("b", TerminalState::Starting, ""));
    assert_eq!(
        desk.see(&terminal("b", TerminalState::Ended { ok: false }, "")),
        AgentState::Stuck
    );
    assert_eq!(desk.board.get("b").unwrap().doing, "Ended with a problem");
    assert_eq!(
        desk.see(&terminal("a", TerminalState::Ended { ok: true }, "")),
        AgentState::Finished
    );
    assert_eq!(desk.board.get("a").unwrap().doing, "Finished");
}

#[test]
fn a_terminal_card_keeps_one_short_line_and_ignores_strangers_and_archived_sessions() {
    let mut desk = Desk::with(&[session("a", "/garden")]);
    let long = format!("{}\nsecond line", "é".repeat(300));
    desk.see(&terminal("a", TerminalState::Working, &long));
    let doing = &desk.board.get("a").unwrap().doing;
    assert_eq!(doing.chars().count(), 201);
    assert!(doing.ends_with('…'));

    assert_eq!(
        desk.see(&terminal(
            "nobody",
            TerminalState::Waiting { rang: true },
            ""
        )),
        AgentState::Quiet
    );
    assert!(desk.board.get("nobody").is_none());

    desk.see(&CodeEvent::Archived {
        session_id: "a".into(),
    });
    desk.see(&terminal("a", TerminalState::Waiting { rang: true }, ""));
    assert_eq!(desk.board.get("a").unwrap().state, AgentState::Quiet);
    assert_eq!(desk.board.wants_a_look(), 0);
}
