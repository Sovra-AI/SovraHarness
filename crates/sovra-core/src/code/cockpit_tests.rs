use super::*;
use crate::code::board::tests::{Desk, call, ended, session, started};
use crate::code::feature::Feature;
use crate::code::goal::GoalState;
use crate::code::question::QuestionPrompt;
use crate::code::tail::LiveTail;
use crate::code::{CallState, CodeEvent, CodeSessionSummary};

/// A saved session of project `/p` with its own number.
fn numbered(id: &str, number: u32) -> CodeSessionSummary {
    CodeSessionSummary {
        number: Some(number),
        ..session(id, "/p")
    }
}

/// Sessions `a`, `b`, `c`… numbered from 1.
fn desk(count: u32) -> Desk {
    let sessions: Vec<_> = (1..=count)
        .zip('a'..='z')
        .map(|(number, id)| numbered(&id.to_string(), number))
        .collect();
    Desk::with(&sessions)
}

fn asks(desk: &mut Desk, id: &str, call_id: &str) {
    desk.see(&call(id, call_id, CallState::Asking, None));
}

fn finishes(desk: &mut Desk, id: &str) {
    desk.see(&started(id));
    desk.see(&ended(id, None));
}

fn fails(desk: &mut Desk, id: &str) {
    desk.see(&started(id));
    desk.see(&ended(id, Some("The model could not be reached.")));
}

fn interrupted(id: &str) -> CodeEvent {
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

fn item(id: &str) -> Item {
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
    assert_eq!(focus.pill, ("Earlier", None), "the board's own word");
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
    assert_eq!(pill("b", 3), ("Earlier", None));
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
        assert_eq!(seats[1].pill, "Earlier");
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
    assert_eq!(seats[2].doing, "Which colour?");
    assert_eq!(seats[2].state, AgentState::NeedsYou);
    assert_eq!(seats[0].doing, "Thinking…");
    assert_eq!(seats[0].place, PROJECT_FOLDER);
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
    let focus = focus(cards[1], None, None, Some("GPT-5.5"), &[], Timestamp(0));
    assert_eq!(focus.who, "#2 Codex · GPT-5.5");
    assert_eq!(focus.place.name, PROJECT_FOLDER);
}
