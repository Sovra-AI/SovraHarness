use super::*;
use crate::code::board::tests::{Desk, call, ended, session, started};
use crate::code::feature::Feature;
use crate::code::goal::GoalState;
use crate::code::inbox::{Delivery, QueuedMessage};
use crate::code::question::QuestionOption;
use crate::code::question::QuestionPrompt;
use crate::code::tail::LiveTail;
use crate::code::tail::{StepState, TailKind};
use crate::code::{
    CallKind, CallState, CodeAnswer, CodeCall, CodeCommand, CodeEvent, CodeSessionSummary,
    FileState, GitFile, GitStatus, SessionGit,
};

/// A saved session of project `/p` with its own number.
pub(super) fn numbered(id: &str, number: u32) -> CodeSessionSummary {
    CodeSessionSummary {
        number: Some(number),
        ..session(id, "/p")
    }
}

/// Sessions `a`, `b`, `c`… numbered from 1.
pub(super) fn desk(count: u32) -> Desk {
    let sessions: Vec<_> = (1..=count)
        .zip('a'..='z')
        .map(|(number, id)| numbered(&id.to_string(), number))
        .collect();
    Desk::with(&sessions)
}

pub(super) fn asks(desk: &mut Desk, id: &str, call_id: &str) {
    desk.see(&call(id, call_id, CallState::Asking, None));
}

pub(super) fn finishes(desk: &mut Desk, id: &str) {
    desk.see(&started(id));
    desk.see(&ended(id, None));
}

pub(super) fn fails(desk: &mut Desk, id: &str) {
    desk.see(&started(id));
    desk.see(&ended(id, Some("The model could not be reached.")));
}

pub(super) fn interrupted(id: &str) -> CodeEvent {
    use crate::code::unfinished::{History, Interrupted, RunId, Unfinished};
    CodeEvent::Unfinished {
        session_id: id.into(),
        interrupted: Some(Interrupted::Known(Box::new(Unfinished::new(
            id.into(),
            1,
            "Ship it",
            None,
            History::BeforeTurn,
            RunId::new(&"b".repeat(64)).unwrap(),
        )))),
    }
}

fn waiting(desk: &Desk, skip: &[Skip]) -> Vec<(String, Need)> {
    queue(&desk.board.by_number(), skip)
        .into_iter()
        .map(|waiting| {
            let Item::Session(id) = waiting.item;
            (id, waiting.need)
        })
        .collect()
}

fn ids(desk: &Desk, skip: &[Skip]) -> String {
    waiting(desk, skip)
        .into_iter()
        .map(|(id, _)| id)
        .collect::<String>()
}

fn skip(id: &str, call_id: Option<&str>) -> Skip {
    Skip {
        session_id: id.into(),
        call_id: call_id.map(str::to_owned),
    }
}

pub(super) fn item(id: &str) -> Item {
    Item::Session(id.into())
}

#[test]
fn queue_puts_requests_before_stuck_before_ready() {
    let mut desk = desk(3);
    finishes(&mut desk, "a");
    fails(&mut desk, "b");
    desk.see(&started("c"));
    asks(&mut desk, "c", "1");
    assert_eq!(
        waiting(&desk, &[]),
        [
            ("c".to_owned(), Need::Request),
            ("b".to_owned(), Need::Stuck),
            ("a".to_owned(), Need::Ready),
        ]
    );
    let queue = queue(&desk.board.by_number(), &[]);
    assert_eq!(queue[0].number, Some(3));
    assert_eq!(queue[0].since, desk.board.get("c").unwrap().since);
    assert_eq!(
        counts(&queue),
        [
            (Need::Request, 1),
            (Need::Stuck, 1),
            (Need::CheckFailing, 0),
            (Need::Ready, 1),
        ]
    );
    assert_eq!(
        Need::ALL.map(Need::count_label),
        ["Needs you", "Stuck", "Check failing", "Ready"]
    );
    assert_eq!(
        Need::ALL.map(Need::pill),
        ["Needs you", "Stuck", "Check failing", "Ready to review"]
    );
}

#[test]
fn queue_orders_requests_by_longest_wait_then_number() {
    let mut desk = desk(3);
    for id in ["a", "b", "c"] {
        desk.see(&started(id));
    }
    // #2 asks first, then #3 and #1 in the same moment.
    asks(&mut desk, "b", "1");
    let at = Timestamp(1_000);
    for id in ["c", "a"] {
        desk.board
            .apply(&call(id, "1", CallState::Asking, None), at);
    }
    assert_eq!(ids(&desk, &[]), "bac");
}

#[test]
fn queue_counts_an_interrupted_session_as_a_request() {
    let mut desk = desk(2);
    fails(&mut desk, "a");
    desk.see(&interrupted("b"));
    assert_eq!(
        waiting(&desk, &[]),
        [
            ("b".to_owned(), Need::Request),
            ("a".to_owned(), Need::Stuck),
        ]
    );
}

#[test]
fn queue_leaves_out_working_and_quiet() {
    let mut desk = desk(4);
    desk.see(&started("a"));
    finishes(&mut desk, "c");
    desk.see(&CodeEvent::Seen {
        session_id: "c".into(),
    });
    finishes(&mut desk, "d");
    desk.see(&CodeEvent::Archived {
        session_id: "d".into(),
    });
    assert_eq!(waiting(&desk, &[]), []);
    assert_eq!(position(&[], None), (None, 0));
}

#[test]
fn queue_leaves_out_the_session_whose_only_ask_is_skipped() {
    let mut desk = desk(2);
    for id in ["a", "b"] {
        desk.see(&started(id));
        asks(&mut desk, id, "1");
    }
    assert_eq!(ids(&desk, &[skip("a", Some("1"))]), "b");
    // Another session's ask of the same name is its own.
    assert_eq!(ids(&desk, &[skip("b", Some("1"))]), "a");
    assert_eq!(ids(&desk, &[skip("a", Some("other"))]), "ab");
}

#[test]
fn queue_keeps_a_session_with_a_second_ask() {
    let mut desk = desk(1);
    desk.see(&started("a"));
    asks(&mut desk, "a", "1");
    asks(&mut desk, "a", "2");
    assert_eq!(ids(&desk, &[skip("a", Some("1"))]), "a");
    assert_eq!(
        ids(&desk, &[skip("a", Some("1")), skip("a", Some("2"))]),
        ""
    );

    // An interruption still stands when its ask was dealt with.
    desk.see(&interrupted("a"));
    assert_eq!(
        ids(&desk, &[skip("a", Some("1")), skip("a", Some("2"))]),
        "a"
    );
}

#[test]
fn queue_leaves_out_a_session_skipped_whole() {
    let mut desk = desk(3);
    finishes(&mut desk, "a");
    fails(&mut desk, "b");
    desk.see(&interrupted("c"));
    assert_eq!(ids(&desk, &[]), "cba");
    assert_eq!(ids(&desk, &[skip("c", None), skip("a", None)]), "b");
}

#[test]
fn position_is_none_for_an_item_not_waiting() {
    let mut desk = desk(3);
    finishes(&mut desk, "a");
    fails(&mut desk, "b");
    desk.see(&started("c"));
    let queue = queue(&desk.board.by_number(), &[]);
    assert_eq!(position(&queue, Some(&item("b"))), (Some(0), 2));
    assert_eq!(position(&queue, Some(&item("a"))), (Some(1), 2));
    assert_eq!(position(&queue, Some(&item("c"))), (None, 2));
    assert_eq!(position(&queue, Some(&item("gone"))), (None, 2));
    assert_eq!(position(&queue, None), (None, 2));
}

#[test]
fn counts_are_zero_when_all_clear() {
    let mut desk = desk(2);
    desk.see(&started("a"));
    let queue = queue(&desk.board.by_number(), &[]);
    assert!(counts(&queue).iter().all(|(_, count)| *count == 0));
    assert_eq!(
        counts(&queue).map(|(need, _)| need),
        Need::ALL,
        "every count is there, in rank order"
    );
}

// Bands.

fn no_model(_: &AgentCard) -> Option<String> {
    None
}

fn told(id: &str, prompt: &str) -> CodeEvent {
    CodeEvent::TurnStarted {
        session_id: id.into(),
        prompt: prompt.into(),
    }
}

/// The focus band of `id` as the page asks for it, at time zero.
fn focused(desk: &Desk, id: &str, goal: Option<&GoalState>, tail: Option<&LiveTail>) -> Focus {
    let queue = queue(&desk.board.by_number(), &[]);
    let card = desk.board.get(id).unwrap();
    focus(card, goal, tail, None, &queue, Timestamp(0))
}

/// A tail that saw `events`.
fn tail_of(events: &[CodeEvent]) -> LiveTail {
    let mut tail = LiveTail::default();
    for event in events {
        match event {
            CodeEvent::TurnStarted { prompt, .. } => tail.message(prompt),
            CodeEvent::Call { call, .. } => tail.call(call),
            other => panic!("not a tail event: {other:?}"),
        }
    }
    tail
}

#[test]
fn goal_prefers_the_session_goal_over_the_shared_goal() {
    let mut shared = numbered("a", 1);
    shared.feature = Feature::new("Rebuild the shop");
    let mut desk = Desk::with(&[shared]);
    desk.see(&told("a", "Start with the cart"));

    let own = GoalState::new(1, "Make checkout pass its tests".into()).unwrap();
    let focus = focused(&desk, "a", Some(&own), None);
    assert_eq!(
        focus.goal,
        GoalLine::Goal("Make checkout pass its tests".into())
    );
    // A paused goal is still what it is for; a finished one is not.
    let paused = own.pause("It needs a key.");
    assert_eq!(
        focused(&desk, "a", Some(&paused), None).goal,
        GoalLine::Goal("Make checkout pass its tests".into())
    );
    let mut complete = own;
    complete.status = crate::code::goal::GoalStatus::Complete;
    for goal in [Some(&complete), None] {
        assert_eq!(
            focused(&desk, "a", goal, None).goal,
            GoalLine::Goal("Rebuild the shop".into())
        );
    }
}

#[test]
fn goal_falls_back_to_the_first_request() {
    let mut desk = desk(1);
    desk.see(&told("a", "\"Fix the   login form\""));
    desk.see(&ended("a", None));
    desk.see(&told("a", "Now the footer"));
    let focus = focused(&desk, "a", None, None);
    assert_eq!(
        focus.goal,
        GoalLine::FirstRequest("Fix the login form".into()),
        "without the marks around it"
    );
    assert_eq!(focus.goal.text(), Some("Fix the login form"));
}

#[test]
fn goal_is_none_for_a_session_with_nothing_asked() {
    let desk = desk(1);
    let focus = focused(&desk, "a", None, None);
    assert_eq!(focus.goal, GoalLine::None);
    assert_eq!(focus.goal.text(), None);
    assert_eq!(focus.context, Context::Nothing);
    // The Sessions page calls it "Earlier"; here the pill says how it stands.
    assert_eq!(focus.pill, ("Idle", None));
    assert_eq!(focus.position, (None, 0));
}

#[test]
fn context_is_you_last_said_when_it_differs_from_the_goal() {
    let mut desk = desk(1);
    desk.see(&told("a", "Fix the login form"));
    desk.see(&CodeEvent::Steered {
        session_id: "a".into(),
        prompt: "Keep the old colours".into(),
    });
    // Its steps do not take the line: what the person said comes first.
    let tail = tail_of(&[call("a", "1", CallState::Done, None)]);
    assert_eq!(
        focused(&desk, "a", None, Some(&tail)).context,
        Context::YouLastSaid("Keep the old colours".into())
    );
}

#[test]
fn context_is_last_step_when_the_owner_said_only_the_goal() {
    let mut desk = desk(1);
    // `/goal Fix the login form`, as the runtime shows the request it starts.
    let shown = crate::code::goal::set_shown("Fix the login form");
    assert_eq!(shown, "Goal: Fix the login form");
    desk.see(&told("a", &shown));
    let goal = GoalState::new(1, "Fix the login form".into()).unwrap();
    let tail = tail_of(&[
        told("a", &shown),
        call("a", "1", CallState::Done, None),
        call("a", "2", CallState::Failed, None),
    ]);
    let last = tail.entries().last().unwrap().words();
    assert!(last.starts_with("Didn't work"), "{last}");
    assert_eq!(
        focused(&desk, "a", Some(&goal), Some(&tail)).context,
        Context::LastStep(last.clone())
    );

    // The same when the goal is the first request itself, also one kept cut short.
    let long = "Tidy the stylesheet ".repeat(40);
    let mut desk = self::desk(1);
    desk.see(&told("a", &long));
    let focus = focused(&desk, "a", None, Some(&tail));
    assert!(matches!(&focus.goal, GoalLine::FirstRequest(goal) if goal.ends_with('…')));
    assert_eq!(focus.context, Context::LastStep(last));
}

#[test]
fn context_is_it_said_without_steps() {
    let mut desk = desk(1);
    desk.see(&told("a", "Fix the login form"));
    desk.see(&CodeEvent::Delta {
        session_id: "a".into(),
        thinking: false,
        text: "## **Which** form do you mean?".into(),
    });
    desk.see(&ended("a", None));
    let tail = tail_of(&[told("a", "Fix the login form")]);
    for tail in [Some(&tail), None] {
        assert_eq!(
            focused(&desk, "a", None, tail).context,
            Context::ItSaid("Which form do you mean?".into())
        );
    }
}

#[test]
fn pill_has_no_minutes_after_a_restart() {
    const MINUTE: i64 = 60_000;
    let mut desk = desk(2);
    desk.board.apply(&started("b"), Timestamp(0));
    desk.board
        .apply(&call("b", "1", CallState::Asking, None), Timestamp(MINUTE));
    let at = |minutes: i64| {
        let queue = queue(&desk.board.by_number(), &[]);
        let card = desk.board.get("b").unwrap();
        focus(card, None, None, None, &queue, Timestamp(minutes * MINUTE)).pill
    };
    assert_eq!(at(1), ("Needs you", None), "not \"waiting 0 min\"");
    assert_eq!(at(5), ("Needs you", Some(4)));
    assert_eq!(at(0), ("Needs you", None), "a clock that went back");

    // It last worked an hour and a half before Sovra was started again. What is
    // measured is only how long it has stood interrupted in this run.
    let mut restarted = numbered("a", 1);
    restarted.last_active = Some(Timestamp(-90 * MINUTE));
    let mut desk = Desk::with(&[restarted, numbered("b", 2)]);
    assert_eq!(desk.board.get("a").unwrap().waiting_since(), None);
    desk.board.apply(&interrupted("a"), Timestamp(0));
    let queue = queue(&desk.board.by_number(), &[]);
    let pill = |id: &str, minutes: i64| {
        let card = desk.board.get(id).unwrap();
        focus(card, None, None, None, &queue, Timestamp(minutes * MINUTE)).pill
    };
    assert_eq!(pill("a", 3), ("Needs you", Some(3)));
    assert_eq!(pill("b", 3), ("Idle", None));
}

#[test]
fn pill_says_ready_to_review_for_a_finished_session() {
    let mut desk = desk(3);
    finishes(&mut desk, "a");
    fails(&mut desk, "b");
    desk.see(&started("c"));
    let later = Timestamp(10 * 60_000);
    let queue = queue(&desk.board.by_number(), &[]);
    let pill = |id: &str| focus(desk.board.get(id).unwrap(), None, None, None, &queue, later).pill;
    assert_eq!(
        pill("a"),
        ("Ready to review", None),
        "finished work is not timed"
    );
    assert_eq!(pill("b"), ("Stuck", Some(9)));
    assert_eq!(pill("c"), ("Working", None));
    assert_eq!(
        focus(
            desk.board.get("a").unwrap(),
            None,
            None,
            None,
            &queue,
            later
        )
        .position,
        (Some(1), 2)
    );
    // Dealt with here, and the board has not caught up: its state, untimed.
    assert_eq!(
        focus(desk.board.get("b").unwrap(), None, None, None, &[], later).pill,
        ("Stuck", None)
    );
}

#[test]
fn pill_of_an_interrupted_session_stays_needs_you_once_dealt_with() {
    const MINUTE: i64 = 60_000;
    let mut desk = desk(2);
    desk.board.apply(&interrupted("a"), Timestamp(0));
    let card = desk.board.get("a").unwrap();
    assert_eq!(card.state, AgentState::Stuck, "how the board stands it");
    let cards = desk.board.by_number();
    let later = Timestamp(3 * MINUTE);

    let waits = queue(&cards, &[]);
    assert_eq!(
        focus(card, None, None, None, &waits, later).pill,
        ("Needs you", Some(3))
    );
    // Carry on was pressed here and the board has not caught up: the same
    // words, not the worse-sounding "Stuck", and no time.
    let dealt = queue(&cards, &[skip("a", None)]);
    assert_eq!(dealt, []);
    assert_eq!(
        focus(card, None, None, None, &dealt, later).pill,
        ("Needs you", None)
    );
    // Its seat reads the same both times.
    for queue in [&waits, &dealt] {
        let seats = seats(&cards, queue, &no_model, None);
        assert_eq!(seats[0].pill, "Needs you");
        assert_eq!(seats[1].pill, "Idle");
    }
    assert_eq!(pill_words(card), "Needs you");
}

#[test]
fn context_repeats_nothing_when_words_were_added_to_the_goal() {
    use crate::code::goal;
    let mut desk = desk(1);
    desk.see(&told("a", &goal::set_shown("Fix the login form")));
    let added = GoalState::new(1, "Fix the login form".into())
        .unwrap()
        .add("make it blue")
        .unwrap();
    desk.see(&CodeEvent::Steered {
        session_id: "a".into(),
        prompt: goal::added_feedback("make it blue"),
    });
    assert_eq!(
        focused(&desk, "a", Some(&added), None).context,
        Context::YouLastSaid("make it blue".into()),
        "their words, not Sovra's around them"
    );
}

#[test]
fn waited_turns_to_hours_and_days() {
    let words = |minutes| waited(minutes);
    assert_eq!(words(1), "1 min");
    assert_eq!(words(59), "59 min");
    assert_eq!(words(60), "1 hour");
    assert_eq!(words(119), "1 hour");
    assert_eq!(words(600), "10 hours");
    assert_eq!(words(24 * 60 - 1), "23 hours");
    assert_eq!(words(24 * 60), "1 day");
    assert_eq!(words(3 * 24 * 60 + 5), "3 days");
    assert_eq!(words(u32::MAX), "2982616 days");
}

#[test]
fn seats_keep_number_order_when_one_starts_needing_you() {
    let mut desk = desk(3);
    desk.see(&started("a"));
    desk.see(&started("c"));
    desk.see(&CodeEvent::Question {
        session_id: "c".into(),
        call_id: "q".into(),
        questions: Some(vec![QuestionPrompt {
            question: "Which colour?".into(),
            header: "Colour".into(),
            options: Vec::new(),
            multiple: false,
        }]),
    });
    let cards = desk.board.by_number();
    let queue = queue(&cards, &[]);
    let seats = seats(&cards, &queue, &no_model, Some(&item("c")));
    assert_eq!(
        seats
            .iter()
            .map(|seat| (seat.id.as_str(), seat.number, seat.need, seat.front))
            .collect::<Vec<_>>(),
        [
            ("a", Some(1), None, false),
            ("b", Some(2), None, false),
            ("c", Some(3), Some(Need::Request), true),
        ]
    );
    assert_eq!(seats[2].doing, "Asks: Which colour?");
    assert_eq!(seats[2].state, AgentState::NeedsYou);
    assert_eq!(seats[0].doing, "Thinking…");
    assert_eq!(seats[0].place, PROJECT_FOLDER);
}

/// The round mark of a session is told by its program, from the engine the
/// session runs on and never from the words of its name.
#[test]
fn a_seat_carries_its_engine_and_every_program_has_its_letters() {
    let mut other = numbered("b", 2);
    other.engine = Some("codex".into());
    let desk = Desk::with(&[numbered("a", 1), other]);
    let cards = desk.board.by_number();
    let engines: Vec<_> = seats(&cards, &[], &no_model, None)
        .into_iter()
        .map(|seat| seat.engine)
        .collect();
    assert_eq!(engines, [None, Some("codex".to_owned())]);
    let letters = |engine: Option<&str>| monogram(engine);
    assert_eq!(letters(None), "S");
    assert_eq!(letters(Some("claude")), "Cl");
    assert_eq!(letters(Some("codex")), "Cx");
    assert_eq!(letters(Some("grok")), "Gk");
    assert_eq!(letters(Some("opencode")), "Oc");
    assert_eq!(letters(Some("antigravity")), "Ag");
    // A program Sovra has no letters for: its own first two, never another's.
    assert_eq!(letters(Some("aider")), "Ai");
    assert_eq!(letters(Some("q")), "Q");
    assert_eq!(letters(Some("-")), "?");
    // Every program Sovra can start has letters of its own.
    let mut known: Vec<_> = crate::code::engine::ENGINES
        .iter()
        .map(|engine| monogram(Some(engine.id)))
        .collect();
    known.sort();
    known.dedup();
    assert_eq!(known.len(), crate::code::engine::ENGINES.len());
}

#[test]
fn seat_who_has_no_model_when_none_is_known() {
    let mut other = numbered("b", 2);
    other.engine = Some("codex".into());
    let mut unnumbered = session("c", "/p");
    unnumbered.archived = false;
    let desk = Desk::with(&[numbered("a", 1), other, unnumbered]);
    let cards = desk.board.by_number();
    let who = |model: &dyn Fn(&AgentCard) -> Option<String>| {
        seats(&cards, &[], model, None)
            .into_iter()
            .map(|seat| seat.who)
            .collect::<Vec<_>>()
    };
    assert_eq!(who(&no_model), ["#1 Sovra", "#2 Codex", "Sovra"]);
    assert_eq!(
        who(&|card| (card.id == "b").then(|| "GPT-5.5".to_owned())),
        ["#1 Sovra", "#2 Codex · GPT-5.5", "Sovra"]
    );
    assert_eq!(
        who(&|_| Some("  ".to_owned())),
        ["#1 Sovra", "#2 Codex", "Sovra"]
    );
    // A line about a session never names the model: "Allow once for #2 Codex".
    assert_eq!(name(cards[1]), "#2 Codex");
    let focus = focus(cards[1], None, None, Some("GPT-5.5"), &[], Timestamp(0));
    assert_eq!(focus.who, "#2 Codex · GPT-5.5");
    assert_eq!(focus.place.name, PROJECT_FOLDER);
}

/// The pill of the Cockpit says how a session stands, in the drawing's words:
/// one that does nothing and needs nothing is "Idle", never "Earlier".
#[test]
fn a_quiet_session_is_idle_and_a_working_one_is_working() {
    let mut desk = desk(2);
    desk.see(&started("b"));
    let cards = desk.board.by_number();
    assert_eq!(cards[0].state, AgentState::Quiet);
    assert_eq!(pill_words(cards[0]), "Idle");
    assert_eq!(pill_words(cards[0]), IDLE);
    assert_eq!(pill_words(cards[1]), "Working");
    // The Sessions page keeps its own word.
    assert_eq!(AgentState::Quiet.label(), "Earlier");
}

/// A seat is titled with the name of the work: the copy's folder, else the
/// session's own name, and "project folder" only with nothing better. Where
/// it works is kept beside it.
#[test]
fn a_seat_is_titled_with_the_name_of_the_work() {
    let mut copy = numbered("a", 1);
    copy.folder = "/trees/checkout-validation".into();
    copy.worktree_root = Some("/trees/checkout-validation".into());
    copy.project = Some("/p".into());
    let mut named = numbered("b", 2);
    named.title = "Fix the flaky cart test".into();
    let mut unnamed = numbered("c", 3);
    unnamed.title = crate::code::NEW_AGENT_TITLE.into();
    let mut blank = numbered("d", 4);
    blank.title = "  ".into();
    let desk = Desk::with(&[copy, named, unnamed, blank]);
    let cards = desk.board.by_number();
    assert!(cards[0].own_copy);
    let seats = seats(&cards, &[], &no_model, None);
    let shown: Vec<_> = seats
        .iter()
        .map(|seat| (seat.title.as_str(), seat.place.as_str()))
        .collect();
    assert_eq!(
        shown,
        [
            ("checkout-validation", "checkout-validation"),
            ("Fix the flaky cart test", PROJECT_FOLDER),
            (PROJECT_FOLDER, PROJECT_FOLDER),
            (PROJECT_FOLDER, PROJECT_FOLDER),
        ]
    );
    assert_eq!(title(cards[1]), "Fix the flaky cart test");
    // What a line about it calls it: its number and the name of its work, or
    // its program when the work has no name.
    let tags: Vec<_> = seats.iter().map(Seat::tag).collect();
    assert_eq!(
        tags,
        [
            "#1 checkout-validation",
            "#2 Fix the flaky cart test",
            "#3 Sovra",
            "#4 Sovra"
        ]
    );
    let focus = focus(cards[1], None, None, None, &[], Timestamp(0));
    assert_eq!(focus.title, "Fix the flaky cart test");
    assert_eq!(focus.place.name, PROJECT_FOLDER);
}

/// The line of a seat says which kind of line it is, as the drawing words it.
#[test]
fn the_doing_line_says_asks_stuck_or_finished() {
    let mut desk = desk(6);
    for id in ["a", "b", "c", "d", "e"] {
        desk.see(&started(id));
    }
    // a: a step Sovra worded. b: a step in another program's own words.
    desk.see(&step("a", "1", "Run the tests: npm test", None));
    desk.see(&step("b", "1", "bash: npm test", None));
    desk.see(&CodeEvent::Question {
        session_id: "c".into(),
        call_id: "q".into(),
        questions: Some(vec![prompt(
            "Freeze the clock, or fix the cause?",
            2,
            false,
        )]),
    });
    desk.see(&ended("d", Some("The model could not be reached.")));
    // e works; f was never told anything.
    let cards = desk.board.by_number();
    let queue = queue(&cards, &[]);
    let lines: Vec<_> = seats(&cards, &queue, &no_model, None)
        .into_iter()
        .map(|seat| seat.doing)
        .collect();
    assert_eq!(lines[0], "Asks to run the tests: npm test");
    assert_eq!(lines[1], "Asks: bash: npm test");
    assert_eq!(lines[2], "Asks: Freeze the clock, or fix the cause?");
    assert!(lines[3].starts_with("Stuck: "), "{}", lines[3]);
    assert_eq!(lines[3], format!("Stuck: {}", cards[3].doing));
    // At work: what it does, with nothing before it.
    assert_eq!(lines[4], cards[4].doing);
    assert_eq!(lines[5], READY_FOR_A_TASK);
    assert_eq!(lines[5], "Ready for a task");
    // A word that only starts like a verb is not bent into a sentence.
    desk.see(&step("e", "1", "Runner.cleanup()", None));
    let cards = desk.board.by_number();
    assert_eq!(
        doing(cards[4], Some(Need::Request)),
        "Asks: Runner.cleanup()"
    );
    // Every step Sovra words with a verb first reads as a sentence.
    for (summary, line) in [
        (
            "Fetch https://example.com",
            "Asks to fetch https://example.com",
        ),
        ("Load the review skill", "Asks to load the review skill"),
        ("Update todos (3)", "Asks to update todos (3)"),
        ("Patch 2 files", "Asks to patch 2 files"),
    ] {
        desk.see(&step("e", "1", summary, None));
        let cards = desk.board.by_number();
        assert_eq!(doing(cards[4], Some(Need::Request)), line);
    }
}

/// Finished work says how much it changed; whether tests pass is not known
/// and is never said.
#[test]
fn a_finished_line_counts_its_files_when_there_are_any() {
    let mut desk = desk(3);
    desk.see(&started("a"));
    desk.see(&call("a", "1", CallState::Done, Some("src/a.rs")));
    desk.see(&call("a", "2", CallState::Done, Some("src/b.rs")));
    desk.see(&ended("a", None));
    desk.see(&started("b"));
    desk.see(&call("b", "1", CallState::Done, Some("src/c.rs")));
    desk.see(&ended("b", None));
    finishes(&mut desk, "c");
    let cards = desk.board.by_number();
    let queue = queue(&cards, &[]);
    let seats = seats(&cards, &queue, &no_model, None);
    assert_eq!(seats[0].doing, "Finished: 2 files changed");
    assert_eq!(seats[0].files, 2);
    assert_eq!(seats[1].doing, "Finished: 1 file changed");
    // Nothing changed and nothing said: the one word, not "Finished: Finished".
    assert_eq!(cards[2].doing, "Finished");
    assert_eq!(seats[2].doing, "Finished");
    assert_eq!(seats[2].files, 0);
}

/// An interrupted session asks nothing yet: its line is Sovra's sentence on
/// where it stopped, with no "Asks" before it.
#[test]
fn an_interrupted_line_stays_a_sentence() {
    let mut desk = desk(1);
    desk.see(&interrupted("a"));
    let cards = desk.board.by_number();
    let queue = queue(&cards, &[]);
    let seats = seats(&cards, &queue, &no_model, None);
    assert_eq!(seats[0].need, Some(Need::Request));
    assert_eq!(seats[0].doing, cards[0].doing);
    assert!(
        seats[0].doing.starts_with("Sovra stopped"),
        "{}",
        seats[0].doing
    );
}

/// The name and the model are apart, so the model can be drawn quieter, and
/// the session in front carries its program for its round mark.
#[test]
fn name_and_model_are_separate_and_the_focus_carries_its_engine() {
    let mut other = numbered("b", 2);
    other.engine = Some("codex".into());
    let desk = Desk::with(&[numbered("a", 1), other]);
    let cards = desk.board.by_number();
    let model = |card: &AgentCard| (card.id == "b").then(|| " GPT-5.5 ".to_owned());
    let seats = seats(&cards, &[], &model, None);
    assert_eq!(
        (seats[0].name.as_str(), seats[0].model.as_deref()),
        ("#1 Sovra", None)
    );
    assert_eq!(
        (seats[1].name.as_str(), seats[1].model.as_deref()),
        ("#2 Codex", Some("GPT-5.5"))
    );
    assert_eq!(seats[1].who, "#2 Codex · GPT-5.5");
    let front = focus(cards[1], None, None, Some("GPT-5.5"), &[], Timestamp(0));
    assert_eq!(front.name, "#2 Codex");
    assert_eq!(front.model.as_deref(), Some("GPT-5.5"));
    assert_eq!(front.who, "#2 Codex · GPT-5.5");
    assert_eq!(front.engine.as_deref(), Some("codex"));
    assert_eq!(monogram(front.engine.as_deref()), "Cx");
    let sovra = focus(cards[0], None, None, Some("  "), &[], Timestamp(0));
    assert_eq!((sovra.model, sovra.engine), (None, None));
    assert_eq!(sovra.who, "#1 Sovra");
}

/// One sentence says when a session at work reads a message, and the line
/// about waiting messages promises only what holds for all of them.
#[test]
fn waiting_messages_say_when_they_are_read() {
    let message = |id: u64, delivery: Delivery| QueuedMessage {
        id,
        text: "also add a test".into(),
        delivery,
    };
    assert_eq!(waiting_words(&[], "Claude"), None);
    assert_eq!(
        waiting_words(&[message(1, Delivery::Steer)], "Claude").as_deref(),
        Some("1 message waiting: Claude reads it when its current step ends")
    );
    assert_eq!(
        waiting_words(
            &[message(1, Delivery::Queue), message(2, Delivery::Queue)],
            "Codex"
        )
        .as_deref(),
        Some("2 messages waiting: Codex reads them when it finishes")
    );
    // Kept from a turn that stopped: never sent by itself, so nothing is
    // promised. Mixed ones: nothing that is untrue for one of them.
    assert_eq!(
        waiting_words(&[message(1, Delivery::Held)], "Grok").as_deref(),
        Some("1 message waiting for Grok")
    );
    assert_eq!(
        waiting_words(
            &[message(1, Delivery::Steer), message(2, Delivery::Queue)],
            "Grok"
        )
        .as_deref(),
        Some("2 messages waiting for Grok")
    );
    assert!(WORKING_NOTE.ends_with(READS_MESSAGE));
    assert_eq!(
        WORKING_NOTE,
        "It does not need you. If you send it a message, it reads it when its current step ends."
    );
}

// Card.

/// A step of `id` that waits, said as `summary`, with why it asks.
fn step(id: &str, call_id: &str, summary: &str, why: Option<&str>) -> CodeEvent {
    CodeEvent::Call {
        session_id: id.into(),
        call: CodeCall {
            request: None,
            call_id: call_id.into(),
            kind: CallKind::Command,
            summary: summary.into(),
            state: CallState::Asking,
            note: why.map(str::to_owned),
            output: String::new(),
            change: None,
            more_changes: Vec::new(),
        },
    }
}

fn prompt(question: &str, options: usize, multiple: bool) -> QuestionPrompt {
    QuestionPrompt {
        question: question.into(),
        header: "Pick".into(),
        options: (1..=options)
            .map(|option| QuestionOption {
                label: format!("Option {option}"),
                description: String::new(),
            })
            .collect(),
        multiple,
    }
}

fn question(id: &str, call_id: &str, questions: Vec<QuestionPrompt>) -> CodeEvent {
    CodeEvent::Question {
        session_id: id.into(),
        call_id: call_id.into(),
        questions: Some(questions),
    }
}

/// A decision on `id` that waits to be sent.
fn held(id: &str, call_id: Option<&str>, stay: bool) -> Hold {
    Hold {
        session_id: id.into(),
        commands: Vec::new(),
        call_id: call_id.map(str::to_owned),
        label: "Allow once for #1 Sovra".into(),
        due: Timestamp(5_000),
        back: item(id),
        draft: None,
        origin: Origin::Card,
        stay,
        was: AgentState::default(),
        interrupted: false,
    }
}

fn shown(desk: &Desk, id: &str, hold: Option<&Hold>) -> Card {
    card(desk.board.get(id).unwrap(), None, hold, &[])
}

#[test]
fn card_is_approve_with_headline_and_reason() {
    let mut desk = desk(1);
    desk.see(&started("a"));
    desk.see(&step(
        "a",
        "1",
        "npm run migrate",
        Some("  You chose Ask first, so it checks with you.  "),
    ));
    let headline = desk.board.get("a").unwrap().asks[0].headline();
    assert_ne!(headline, "");
    assert_eq!(
        shown(&desk, "a", None),
        Card::Approve {
            call_id: "1".into(),
            headline,
            why: Some("You chose Ask first, so it checks with you.".into()),
            more_after: 0,
        }
    );
    // A step with no note has no reason to show.
    desk.see(&step("a", "1", "npm run migrate", None));
    assert!(matches!(
        shown(&desk, "a", None),
        Card::Approve { why: None, .. }
    ));
}

#[test]
fn card_counts_the_asks_after_this_one() {
    let mut desk = desk(1);
    desk.see(&started("a"));
    for call_id in ["1", "2", "3"] {
        asks(&mut desk, "a", call_id);
    }
    assert!(matches!(
        shown(&desk, "a", None),
        Card::Approve { call_id, more_after: 2, .. } if call_id == "1"
    ));
}

#[test]
fn card_skips_the_ask_that_is_held() {
    let mut desk = desk(2);
    desk.see(&started("a"));
    for call_id in ["1", "2", "3"] {
        asks(&mut desk, "a", call_id);
    }
    assert!(matches!(
        shown(&desk, "a", Some(&held("a", Some("1"), false))),
        Card::Approve { call_id, more_after: 1, .. } if call_id == "2"
    ));
    // One held in the middle is not counted among those after either.
    assert!(matches!(
        shown(&desk, "a", Some(&held("a", Some("2"), false))),
        Card::Approve { call_id, more_after: 1, .. } if call_id == "1"
    ));
    // Another session's hold is nothing to this one.
    assert!(matches!(
        shown(&desk, "a", Some(&held("b", Some("1"), false))),
        Card::Approve { call_id, more_after: 2, .. } if call_id == "1"
    ));
}

#[test]
fn card_is_sending_when_the_only_ask_is_held() {
    let mut desk = desk(1);
    desk.see(&started("a"));
    asks(&mut desk, "a", "1");
    let sending = Card::Sending {
        label: "Allow once for #1 Sovra".into(),
    };
    assert_eq!(
        shown(&desk, "a", Some(&held("a", Some("1"), false))),
        sending
    );

    // An answer to the whole session (Carry on) is on its way whatever else it says.
    desk.see(&interrupted("a"));
    assert_eq!(shown(&desk, "a", Some(&held("a", None, false))), sending);
}

#[test]
fn card_is_not_sending_for_a_hold_that_stays() {
    let mut desk = desk(1);
    finishes(&mut desk, "a");
    let ready = shown(&desk, "a", None);
    assert!(matches!(ready, Card::Ready { .. }));
    // Save changes is held, and the card still offers everything else.
    assert_eq!(shown(&desk, "a", Some(&held("a", None, true))), ready);
}

#[test]
fn card_does_not_offer_again_what_was_sent_from_here() {
    let mut desk = desk(2);
    desk.see(&started("a"));
    asks(&mut desk, "a", "1");
    asks(&mut desk, "a", "2");
    let sent = |desk: &Desk, id: &str, skips: &[Skip]| {
        card(desk.board.get(id).unwrap(), None, None, skips)
    };
    // The first was answered and the board does not show it yet: the second
    // is the one to decide, and stays so.
    assert!(matches!(
        sent(&desk, "a", &[skip("a", Some("1"))]),
        Card::Approve { call_id, more_after: 0, .. } if call_id == "2"
    ));
    // With both answered there is nothing to offer until it carries on.
    let both = [skip("a", Some("1")), skip("a", Some("2"))];
    assert_eq!(sent(&desk, "a", &both), Card::Sent);
    // One held and one sent: the hold is what can still be cancelled.
    assert!(matches!(
        card(
            desk.board.get("a").unwrap(),
            None,
            Some(&held("a", Some("2"), false)),
            &[skip("a", Some("1"))],
        ),
        Card::Sending { .. }
    ));
    // Another session's answers are nothing to this one.
    assert!(matches!(
        sent(&desk, "a", &[skip("b", Some("1")), skip("b", None)]),
        Card::Approve { call_id, more_after: 1, .. } if call_id == "1"
    ));

    // A session dealt with whole (Leave it, a hint, Carry on) offers none of
    // that again while it still stands as it did.
    let whole = [skip("a", None)];
    assert_eq!(sent(&desk, "a", &whole), Card::Sent);
    desk.see(&interrupted("b"));
    assert_eq!(sent(&desk, "b", &[skip("b", None)]), Card::Sent);
    let mut desk = self::desk(2);
    finishes(&mut desk, "a");
    fails(&mut desk, "b");
    assert_eq!(sent(&desk, "a", &whole), Card::Sent);
    assert_eq!(sent(&desk, "b", &[skip("b", None)]), Card::Sent);
    // One that works keeps its Stop: a message to it took nothing away.
    desk.see(&started("a"));
    assert!(matches!(sent(&desk, "a", &whole), Card::Working { .. }));
}

#[test]
fn ask_is_simple_for_one_question_with_up_to_nine_options() {
    let mut desk = desk(1);
    desk.see(&started("a"));
    desk.see(&question("a", "q", vec![prompt("Which colour?", 9, false)]));
    let Card::Ask {
        call_id,
        questions,
        simple,
        more_after,
    } = shown(&desk, "a", None)
    else {
        panic!("not a question");
    };
    assert_eq!((call_id.as_str(), simple, more_after), ("q", true, 0));
    assert_eq!(questions, [prompt("Which colour?", 9, false)]);

    // The question card the runtime waits on is the one shown.
    let waiting = (
        "q".to_owned(),
        vec![prompt("Which colour, then?", 2, false)],
    );
    let from_state = card(desk.board.get("a").unwrap(), Some(&waiting), None, &[]);
    assert!(matches!(
        from_state,
        Card::Ask { questions, simple: true, .. } if questions == waiting.1
    ));
    // One that belongs to another request is not.
    let other = ("old".to_owned(), vec![prompt("Earlier?", 2, false)]);
    assert!(matches!(
        card(desk.board.get("a").unwrap(), Some(&other), None, &[]),
        Card::Ask { questions, .. } if questions[0].question == "Which colour?"
    ));
}

#[test]
fn ask_is_not_simple_for_two_questions_or_multiple_choice() {
    let simple_of = |questions: Vec<QuestionPrompt>| {
        let mut desk = desk(1);
        desk.see(&started("a"));
        desk.see(&question("a", "q", questions));
        match shown(&desk, "a", None) {
            Card::Ask { simple, .. } => simple,
            other => panic!("not a question: {other:?}"),
        }
    };
    assert!(simple_of(vec![prompt("Which?", 2, false)]));
    assert!(
        simple_of(vec![prompt("Which?", 0, false)]),
        "a typed answer"
    );
    assert!(!simple_of(vec![
        prompt("Which?", 2, false),
        prompt("And?", 2, false)
    ]));
    assert!(!simple_of(vec![prompt("Which ones?", 3, true)]));
    assert!(
        !simple_of(vec![prompt("Which?", 10, false)]),
        "no key for the tenth"
    );
}

#[test]
fn card_is_interrupted_before_anything_else() {
    let mut desk = desk(1);
    desk.see(&started("a"));
    asks(&mut desk, "a", "1");
    desk.see(&interrupted("a"));
    let line = desk.board.get("a").unwrap().doing.clone();
    assert_eq!(shown(&desk, "a", None), Card::Interrupted { line });
    // A held answer to one request does not hide the interruption.
    assert!(matches!(
        shown(&desk, "a", Some(&held("a", Some("nothing"), false))),
        Card::Interrupted { .. }
    ));
}

#[test]
fn card_is_ready_with_copy_state() {
    let mut copy = numbered("b", 2);
    copy.worktree_root = Some("/p".into());
    copy.folder = "/copies/b".into();
    let mut desk = Desk::with(&[numbered("a", 1), copy, numbered("c", 3), numbered("d", 4)]);
    for id in ["a", "b"] {
        desk.see(&started(id));
        desk.see(&call(id, "1", CallState::Done, Some("src/app.rs")));
        desk.see(&CodeEvent::Delta {
            session_id: id.into(),
            thinking: false,
            text: "**Done.** The form checks the postcode now.\n".into(),
        });
        desk.see(&ended(id, None));
    }
    let ready = |copy| Card::Ready {
        said: "Done. The form checks the postcode now.".into(),
        files: 1,
        copy,
    };
    assert_eq!(shown(&desk, "a", None), ready(CopyState::ProjectFolder));
    assert_eq!(shown(&desk, "b", None), ready(CopyState::ToBringIn));
    desk.see(&CodeEvent::BroughtIn {
        session_id: "b".into(),
        into: "main".into(),
    });
    assert!(matches!(
        shown(&desk, "b", None),
        Card::Ready {
            copy: CopyState::BroughtIn,
            ..
        }
    ));

    // The states that need nothing, and the one that is stuck.
    desk.see(&started("c"));
    let doing = |id: &str| desk.board.get(id).unwrap().doing.clone();
    assert_eq!(shown(&desk, "c", None), Card::Working { doing: doing("c") });
    assert_eq!(shown(&desk, "d", None), Card::Idle { doing: doing("d") });
    fails(&mut desk, "c");
    let line = desk.board.get("c").unwrap().doing.clone();
    assert_eq!(shown(&desk, "c", None), Card::Stuck { line });
}

#[test]
fn instead_is_one_answer_for_sovra() {
    let desk = desk(1);
    assert_eq!(
        instead_commands(desk.board.get("a").unwrap(), "1", "Use the test database"),
        [CodeCommand::Answer {
            session_id: "a".into(),
            call_id: "1".into(),
            answer: CodeAnswer::Instead("Use the test database".into()),
        }]
    );
}

#[test]
fn instead_is_decline_then_send_for_another_program() {
    let mut other = numbered("a", 1);
    other.engine = Some("codex".into());
    let desk = Desk::with(&[other]);
    assert_eq!(
        instead_commands(desk.board.get("a").unwrap(), "1", "Use the test database"),
        [
            CodeCommand::Answer {
                session_id: "a".into(),
                call_id: "1".into(),
                answer: CodeAnswer::Decline,
            },
            CodeCommand::Send {
                session_id: "a".into(),
                prompt: "Use the test database".into(),
            },
        ]
    );
}

#[test]
fn save_message_is_the_goal_cut_to_72_characters() {
    let short = GoalLine::Goal("Fix the   login\nform".into());
    assert_eq!(save_message(&short, Some(1)), "Fix the login form");

    let long =
        "Add postcode validation to the checkout address form and show each error beside its field";
    let message = save_message(&GoalLine::FirstRequest(long.into()), Some(1));
    assert_eq!(
        message,
        "Add postcode validation to the checkout address form and show each error"
    );
    assert_eq!(message.chars().count(), 72);
    // Cut at a word, also when the next word would only just not fit.
    let message = save_message(
        &GoalLine::Goal(format!("{} tail", "word ".repeat(14))),
        None,
    );
    assert_eq!(message, "word ".repeat(14).trim_end());
    // One word with no place to cut is cut where the line ends; the mark of a
    // goal that was kept short is not part of the message.
    assert_eq!(
        save_message(&GoalLine::Goal("é".repeat(80)), None),
        "é".repeat(72)
    );
    assert_eq!(
        save_message(&GoalLine::Goal("Tidy the stylesheet…".into()), None),
        "Tidy the stylesheet"
    );
}

#[test]
fn save_message_without_a_goal_names_the_session() {
    assert_eq!(
        save_message(&GoalLine::None, Some(4)),
        "Changes from session #4"
    );
    assert_eq!(
        save_message(&GoalLine::None, None),
        "Changes from this session"
    );
    assert_eq!(
        save_message(&GoalLine::Goal("  ".into()), Some(2)),
        "Changes from session #2"
    );
}

// Files.

/// Session `a` after it changed `paths`, in a turn that still runs.
fn edited_desk(paths: &[&str]) -> Desk {
    let mut desk = desk(1);
    desk.see(&started("a"));
    for (index, path) in paths.iter().enumerate() {
        desk.see(&call(
            "a",
            &format!("done-{index}"),
            CallState::Done,
            Some(path),
        ));
    }
    desk
}

#[test]
fn edited_lists_the_pending_step_first_with_its_counts() {
    let mut desk = edited_desk(&["src/a.rs", "src/b.rs"]);
    desk.see(&call("a", "ask", CallState::Asking, Some("src/b.rs")));
    let card = desk.board.get("a").unwrap();
    let (files, more) = edited(card, card.asks.first(), 50);
    assert_eq!(more, 0);
    assert_eq!(
        files,
        [
            EditedFile {
                path: "src/b.rs".into(),
                added: Some(1),
                removed: Some(0),
                pending: true,
                why: Some("This step changes it"),
            },
            EditedFile {
                path: "src/a.rs".into(),
                added: None,
                removed: None,
                pending: false,
                why: None,
            },
        ],
        "the file being decided is listed once, first"
    );
    // With nothing waiting every file is only a file it edited.
    let (files, _) = edited(card, None, 50);
    assert!(files.iter().all(|file| !file.pending && file.why.is_none()));
    assert_eq!(files.len(), 2);
}

#[test]
fn edited_marks_a_file_the_command_names() {
    let mut desk = edited_desk(&["src/a.rs", "src/cart.test.ts", "src/old-cart.test.ts"]);
    desk.see(&step("a", "ask", "npm test -- cart.test.ts", None));
    let card = desk.board.get("a").unwrap();
    let (files, _) = edited(card, card.asks.first(), 50);
    assert_eq!(
        files
            .iter()
            .map(|file| (file.path.as_str(), file.pending, file.why))
            .collect::<Vec<_>>(),
        [
            ("src/cart.test.ts", true, Some("The command names it")),
            ("src/a.rs", false, None),
            ("src/old-cart.test.ts", false, None),
        ]
    );
    assert!(files.iter().all(|file| file.added.is_none()));

    // A question names no file.
    let mut desk = edited_desk(&["src/a.rs"]);
    desk.see(&question(
        "a",
        "q",
        vec![prompt("Change src/a.rs?", 2, false)],
    ));
    let card = desk.board.get("a").unwrap();
    let (files, _) = edited(card, card.asks.first(), 50);
    assert!(!files[0].pending);
}

#[test]
fn edited_caps_the_list_and_counts_the_rest() {
    let paths: Vec<String> = (0..12)
        .map(|index| format!("src/file{index:02}.rs"))
        .collect();
    let paths: Vec<&str> = paths.iter().map(String::as_str).collect();
    let mut desk = edited_desk(&paths);
    desk.see(&step("a", "ask", "cargo fmt -- src/file11.rs", None));
    let card = desk.board.get("a").unwrap();
    let (files, more) = edited(card, card.asks.first(), 5);
    assert_eq!((files.len(), more), (5, 7));
    assert_eq!(
        files[0].path, "src/file11.rs",
        "what is being decided is never among the rest"
    );
    assert_eq!(files[1].path, "src/file00.rs");
    assert_eq!(edited(card, None, 12).1, 0);
    assert_eq!(edited(card, None, 0), (Vec::new(), 12));
}

#[test]
fn touches_matches_a_path_or_file_name_as_a_whole_word() {
    let path = "src/cart.test.ts";
    for request in [
        "npm test -- src/cart.test.ts",
        "npm test -- cart.test.ts",
        "cat ./src/cart.test.ts | wc -l",
        "vitest 'cart.test.ts'",
        "Run web/cart.test.ts",
        "It will delete src/cart.test.ts.",
        "cart.test.ts",
    ] {
        assert!(touches(request, path), "{request}");
    }
    for request in [
        "npm test",
        "npm test -- old-cart.test.ts",
        "npm test -- src/cart.test.tsx",
        "npm test -- cart.test.ts.snap",
        "npm test -- mycart.test.ts",
        "ls cart.test.ts/",
        "npm test -- src/cart.test",
        "",
    ] {
        assert!(!touches(request, path), "{request}");
    }
    // A file at the top of the folder is its own name.
    assert!(touches("make -f Makefile", "Makefile"));
    assert!(!touches("make", "Makefile"));
    assert!(!touches("anything", ""));
}

#[test]
fn changes_line_says_not_looked_not_saved_or_saved() {
    let file = |path: &str| GitFile {
        path: path.into(),
        original: None,
        staged: FileState::Unchanged,
        unstaged: FileState::Modified,
    };
    let status = |files: usize, truncated| GitStatus {
        files: (0..files).map(|index| file(&format!("f{index}"))).collect(),
        truncated,
        ..GitStatus::default()
    };
    let checked = |status: Option<GitStatus>| SessionGit {
        status,
        checked: true,
        ..SessionGit::default()
    };
    // Plain words, with no name of a tool, for someone who never heard of one.
    let checking = "Checking whether its changes are saved…";
    assert_eq!(changes_line(None), checking);
    assert_eq!(changes_line(Some(&SessionGit::default())), checking);
    assert_eq!(
        changes_line(Some(&checked(None))),
        "This folder doesn't keep checkpoints, so there is nothing to save here."
    );
    assert_eq!(
        changes_line(Some(&checked(Some(status(6, false))))),
        "Not saved yet: 6 files changed"
    );
    assert_eq!(
        changes_line(Some(&checked(Some(status(1, false))))),
        "Not saved yet: 1 file changed"
    );
    assert_eq!(
        changes_line(Some(&checked(Some(status(200, true))))),
        "Not saved yet: 200 or more files changed"
    );
    let mut saved = checked(Some(status(0, false)));
    assert_eq!(changes_line(Some(&saved)), "All changes saved");
    saved.last_commit = Some("3f9c2ab Fix the login form".into());
    assert_eq!(
        changes_line(Some(&saved)),
        "All changes saved · last save 3f9c2ab Fix the login form"
    );
    // After Save changes the runtime gives git's long name for the save.
    saved.last_commit = Some("5f4a2384971eaa50e14afbfa63f8931ec5debfbd".into());
    assert_eq!(
        changes_line(Some(&saved)),
        "All changes saved · last save 5f4a238"
    );
}

#[test]
fn a_card_knows_when_it_holds_only_the_start_of_what_was_said() {
    let mut desk = desk(1);
    let says = |desk: &mut Desk, text: &str| {
        desk.see(&started("a"));
        desk.see(&CodeEvent::Delta {
            session_id: "a".into(),
            thinking: false,
            text: text.into(),
        });
        desk.see(&ended("a", None));
    };
    says(&mut desk, "The soup page is done.");
    let card = desk.board.get("a").expect("the session");
    assert_eq!(card.said_last(), "The soup page is done.");
    assert!(!card.said_is_cut());
    says(&mut desk, &"I looked at the menu again. ".repeat(40));
    let card = desk.board.get("a").expect("the session");
    assert!(card.said_is_cut(), "{}", card.said_last().len());
}

#[test]
fn save_says_whether_it_can_be_pressed_and_why_not() {
    let file = |staged| GitFile {
        path: "menu.html".into(),
        original: None,
        staged,
        unstaged: FileState::Modified,
    };
    let checked = |status: Option<GitStatus>| SessionGit {
        status,
        checked: true,
        ..SessionGit::default()
    };
    let with = |staged| {
        checked(Some(GitStatus {
            files: vec![file(staged)],
            ..GitStatus::default()
        }))
    };
    // Not looked yet: the button waits, and says so itself.
    assert_eq!(save(None), Save::Checking);
    assert_eq!(save(Some(&SessionGit::default())), Save::Checking);
    assert!(
        Save::Checking
            .why_not()
            .is_some_and(|why| why.contains("checking"))
    );
    assert_eq!(Save::Checking.caption(), None, "the first line says it");
    assert_eq!(save(Some(&checked(None))), Save::NoCheckpoints);
    assert_eq!(
        save(Some(&checked(Some(GitStatus::default())))),
        Save::Nothing
    );
    let ready = with(FileState::Unchanged);
    assert_eq!(save(Some(&ready)), Save::Ready);
    assert_eq!((Save::Ready.why_not(), Save::Ready.caption()), (None, None));
    // Clashing changes: unsaved work beside a button that cannot be pressed
    // says why in sight, with the way on.
    let clashing = with(FileState::Conflicted);
    assert_eq!(save(Some(&clashing)), Save::Clashing);
    assert_eq!(Save::Clashing.caption(), Some(files::CLASHING));
    assert_eq!(Save::Clashing.why_not(), Some(files::CLASHING));
    assert!(files::CLASHING.contains("full conversation"));
}

#[test]
fn trouble_says_what_failed_and_the_way_on() {
    let dirty = GitStatus {
        files: vec![GitFile {
            path: "menu.html".into(),
            original: None,
            staged: FileState::Unchanged,
            unstaged: FileState::Modified,
        }],
        ..GitStatus::default()
    };
    let mut git = SessionGit {
        status: Some(dirty),
        checked: true,
        ..SessionGit::default()
    };
    assert_eq!(trouble(None), None);
    assert_eq!(trouble(Some(&git)), None);
    git.error = Some("  ".into());
    assert_eq!(trouble(Some(&git)), None);
    git.error = Some("Your name is not set for saving".into());
    assert_eq!(
        trouble(Some(&git)).as_deref(),
        Some(
            "That did not work: Your name is not set for saving. Nothing is lost, and the \
             message is kept: press Save changes to try again."
        )
    );
    // Where saving is not on offer, the way on is the full conversation.
    git.status = None;
    git.error = Some("The folder could not be read.".into());
    assert_eq!(
        trouble(Some(&git)).as_deref(),
        Some(
            "That did not work: The folder could not be read. Nothing is lost. Open the full \
             conversation, under More, to look into it."
        )
    );
}

// Conversation rows.

/// What each row is, in a few words.
fn rows(tail: &LiveTail) -> Vec<String> {
    fold(tail)
        .into_iter()
        .map(|row| match row {
            TalkRow::Entry(entry) => format!("entry: {}", entry.words()),
            TalkRow::Steps {
                first,
                count,
                last,
                failed,
            } => format!("steps from {first}: {count}, {failed} failed, last {last}"),
            TalkRow::WaitingAbove(entry) => format!("above: {}", entry.words()),
        })
        .collect()
}

#[test]
fn consecutive_finished_steps_fold_into_one_row() {
    let tail = tail_of(&[
        told("a", "Fix the login form"),
        call("a", "1", CallState::Done, None),
        call("a", "2", CallState::Done, None),
        call("a", "3", CallState::Declined, None),
    ]);
    let last = tail.entries().last().unwrap().words();
    assert!(last.starts_with("Not run"), "{last}");
    assert_eq!(
        rows(&tail),
        [
            "entry: Fix the login form".to_owned(),
            format!("steps from 1: 3, 0 failed, last {last}"),
        ]
    );

    // A step that still runs is not over: it ends the run and stands alone.
    let tail = tail_of(&[
        call("a", "1", CallState::Done, None),
        call("a", "2", CallState::Done, None),
        call("a", "3", CallState::Running, None),
        call("a", "4", CallState::Done, None),
        call("a", "5", CallState::Done, None),
    ]);
    let rows = fold(&tail);
    assert!(matches!(
        rows.as_slice(),
        [
            TalkRow::Steps { first: 0, count: 2, .. },
            TalkRow::Entry(running),
            TalkRow::Steps { first: 3, count: 2, .. },
        ] if running.kind == TailKind::Step(StepState::Running)
    ));
}

/// One finished step reads in the same shape as a run of them: "Took 1 step ·
/// last: …". It is still a row of its own, between what was said around it.
#[test]
fn a_single_step_is_a_run_of_one() {
    let tail = tail_of(&[
        told("a", "Fix the login form"),
        call("a", "1", CallState::Done, None),
        told("a", "And the footer"),
        call("a", "2", CallState::Failed, None),
    ]);
    let rows = fold(&tail);
    assert!(
        matches!(
            rows.as_slice(),
            [
                TalkRow::Entry(_),
                TalkRow::Steps {
                    first: 1,
                    count: 1,
                    failed: 0,
                    ..
                },
                TalkRow::Entry(_),
                TalkRow::Steps {
                    first: 3,
                    count: 1,
                    failed: 1,
                    ..
                },
            ]
        ),
        "{rows:?}"
    );
    // A step that did not work still says so in the one line.
    let TalkRow::Steps { last, failed, .. } = &rows[3] else {
        panic!("the last row is the failed step: {rows:?}");
    };
    assert_eq!(
        steps_words(1, last, *failed),
        "Took 1 step · last: Didn't work: Run 2 (didn't work) · 1 failed"
    );
    assert_eq!(fold(&LiveTail::default()), []);
}

#[test]
fn a_failed_step_is_counted_in_the_fold() {
    let tail = tail_of(&[
        call("a", "1", CallState::Failed, None),
        call("a", "2", CallState::Done, None),
        call("a", "3", CallState::Failed, None),
        call("a", "4", CallState::Refused, None),
    ]);
    assert!(matches!(
        fold(&tail).as_slice(),
        [TalkRow::Steps {
            first: 0,
            count: 4,
            failed: 2,
            ..
        }]
    ));
}

#[test]
fn the_waiting_step_is_marked_as_shown_above() {
    let mut tail = tail_of(&[
        call("a", "1", CallState::Done, None),
        call("a", "2", CallState::Done, None),
        call("a", "3", CallState::Asking, None),
    ]);
    assert!(matches!(
        fold(&tail).as_slice(),
        [TalkRow::Steps { count: 2, .. }, TalkRow::WaitingAbove(step)]
            if step.call_id() == Some("3")
    ));
    // A question that waits is answered in the card too; once answered it is a row.
    tail.question("q", Some(&[prompt("Which colour?", 2, false)]));
    assert!(matches!(
        fold(&tail).last(),
        Some(TalkRow::WaitingAbove(question)) if question.call_id() == Some("q")
    ));
    tail.ended(None);
    assert!(
        fold(&tail)
            .iter()
            .all(|row| !matches!(row, TalkRow::WaitingAbove(_)))
    );
}

#[test]
fn messages_and_replies_keep_their_order() {
    let mut tail = tail_of(&[told("a", "Fix the login form")]);
    tail.said("On it.");
    for call_id in ["1", "2"] {
        tail.call(&match call("a", call_id, CallState::Done, None) {
            CodeEvent::Call { call, .. } => call,
            other => panic!("not a step: {other:?}"),
        });
    }
    tail.said("Done, and the tests pass.");
    tail.message("Thanks. Now the footer");
    tail.note("Sovra tried again.", false);
    let last = tail.entries().nth(3).unwrap().words();
    assert_eq!(
        rows(&tail),
        [
            "entry: Fix the login form".to_owned(),
            "entry: On it.".to_owned(),
            format!("steps from 2: 2, 0 failed, last {last}"),
            "entry: Done, and the tests pass.".to_owned(),
            "entry: Thanks. Now the footer".to_owned(),
            "entry: Sovra tried again.".to_owned(),
        ]
    );
}

#[test]
fn a_fold_keeps_its_number_when_older_entries_leave_the_tail() {
    use crate::code::tail::MAX_TAIL_ENTRIES;
    let mut tail = tail_of(&[
        call("a", "1", CallState::Done, None),
        call("a", "2", CallState::Done, None),
    ]);
    for index in 0..MAX_TAIL_ENTRIES - 1 {
        tail.message(&format!("Message {index}"));
    }
    assert_eq!(tail.dropped(), 1, "the first step is gone");
    tail.message("One more");
    for call_id in ["3", "4"] {
        asks_done(&mut tail, call_id);
    }
    let rows = fold(&tail);
    assert!(matches!(
        rows.last(),
        Some(TalkRow::Steps { first, count: 2, .. }) if *first == tail.dropped() + tail.len() - 2
    ));
}

fn asks_done(tail: &mut LiveTail, call_id: &str) {
    if let CodeEvent::Call { call, .. } = call("a", call_id, CallState::Done, None) {
        tail.call(&call);
    }
}
