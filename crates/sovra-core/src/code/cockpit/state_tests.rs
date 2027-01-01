use super::super::tests::{asks, desk, fails, finishes, interrupted, item};
use super::super::{Card, card, instead_commands};
use super::*;
use crate::code::board::tests::{Desk, call, ended, started};
use crate::code::{CallState, CodeAnswer, CodeEvent};

/// A project's sessions and the Cockpit looking at them, with a clock.
struct Pit {
    desk: Desk,
    cockpit: Cockpit,
    now: i64,
    busy: Busy,
}

impl Pit {
    /// Sessions `a`, `b`, `c`… numbered from 1, each at work.
    fn new(count: u32) -> Self {
        let mut desk = desk(count);
        for id in ('a'..='z').take(count as usize) {
            desk.see(&started(&id.to_string()));
        }
        Self {
            desk,
            cockpit: Cockpit::default(),
            now: 60_000,
            busy: Busy::default(),
        }
    }

    /// The same, with each of `waiting` asking about its step `1`, the first
    /// of them in front and long enough ago for decisions to count.
    fn waiting(count: u32, waiting: &[&str]) -> Self {
        let mut pit = Self::new(count);
        for id in waiting {
            pit.asks(id, "1");
        }
        pit.feed(Input::Head);
        pit.later(1_000);
        pit
    }

    fn feed(&mut self, input: Input) -> Vec<Effect> {
        let cards = self.desk.board.by_number();
        self.cockpit
            .step(input, &cards, self.busy, Timestamp(self.now))
    }

    fn see(&mut self, event: &CodeEvent) {
        self.desk.see(event);
    }

    fn asks(&mut self, id: &str, call_id: &str) {
        asks(&mut self.desk, id, call_id);
    }

    /// The step `call_id` of `id` was answered somewhere else and runs.
    fn answered_elsewhere(&mut self, id: &str, call_id: &str) {
        self.see(&call(id, call_id, CallState::Running, None));
    }

    fn archive(&mut self, id: &str) {
        self.see(&CodeEvent::Archived {
            session_id: id.into(),
        });
    }

    fn later(&mut self, ms: i64) {
        self.now += ms;
    }

    fn now(&self) -> Timestamp {
        Timestamp(self.now)
    }

    fn front(&self) -> Option<&str> {
        self.cockpit
            .front
            .as_ref()
            .map(|Item::Session(id)| id.as_str())
    }

    /// The sessions that wait, in order, as one word.
    fn waits(&self) -> String {
        self.cockpit
            .queue(&self.desk.board.by_number())
            .into_iter()
            .map(|waiting| {
                let Item::Session(id) = waiting.item;
                id
            })
            .collect()
    }

    /// The decision card of `id`, as the page draws it.
    fn card(&self, id: &str) -> Card {
        let cards = self.desk.board.by_number();
        card(
            self.desk.board.get(id).unwrap(),
            None,
            self.cockpit.hold.as_ref(),
            &self.cockpit.dealt_with(&cards),
        )
    }

    /// The interruption of `id` was dealt with somewhere else.
    fn resolved_elsewhere(&mut self, id: &str) {
        self.see(&CodeEvent::Unfinished {
            session_id: id.into(),
            interrupted: None,
        });
    }

    fn arrival(&self) -> Option<(&str, &str)> {
        self.cockpit.arrival.as_ref().map(|arrival| {
            let Item::Session(id) = &arrival.item;
            (id.as_str(), arrival.words.as_str())
        })
    }
}

fn name(id: &str) -> String {
    let number = id.bytes().next().map_or(0, |letter| letter - b'a' + 1);
    format!("#{number} Sovra")
}

fn answer(id: &str, call_id: &str, answer: CodeAnswer) -> CodeCommand {
    CodeCommand::Answer {
        session_id: id.into(),
        call_id: call_id.into(),
        answer,
    }
}

/// **Allow once** on the card of `id`, for its step `call_id`.
fn allow(id: &str, call_id: &str) -> Input {
    Input::Decide {
        session_id: id.into(),
        call_id: Some(call_id.into()),
        commands: vec![answer(id, call_id, CodeAnswer::Allow)],
        label: format!("Allow once for {}", name(id)),
        draft: None,
        origin: Origin::Card,
        stay: false,
    }
}

/// Something done at once on `id`, with `commands` still to send.
fn done(id: &str, label: &str, commands: Vec<CodeCommand>, origin: Origin) -> Input {
    Input::Done {
        session_id: id.into(),
        call_id: None,
        label: format!("{label} {}", name(id)),
        commands,
        origin,
    }
}

fn seen(id: &str) -> CodeCommand {
    CodeCommand::Seen {
        session_id: id.into(),
    }
}

fn sends(effects: &[Effect]) -> Vec<CodeCommand> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Send(command) => Some(command.clone()),
            Effect::FocusCard | Effect::FocusBox | Effect::RestoreDraft { .. } | Effect::Say(_) => {
                None
            }
        })
        .collect()
}

fn say(words: &str) -> Effect {
    Effect::Say(words.into())
}

#[test]
fn decide_holds_and_shows_the_next_waiting() {
    let mut pit = Pit::waiting(3, &["a", "b"]);
    assert_eq!((pit.front(), pit.waits().as_str()), (Some("a"), "ab"));

    let effects = pit.feed(allow("a", "1"));
    assert_eq!(
        effects,
        [
            Effect::FocusCard,
            say("Allow once for #1 Sovra, sends in 5 seconds. Now showing #2 Sovra."),
        ],
        "nothing is sent yet"
    );
    assert_eq!(pit.front(), Some("b"), "the next that waits is in front");
    assert_eq!(pit.waits(), "b", "what is held does not wait");
    let hold = pit.cockpit.hold.clone().unwrap();
    assert_eq!(hold.due, Timestamp(pit.now + HOLD_MS));
    assert_eq!((hold.back, hold.stay), (item("a"), false));
    assert_eq!(pit.cockpit.seconds_left(pit.now()), Some(5));
    assert!(pit.cockpit.ticking());

    // The last one: nothing is left to show.
    pit.later(ARM_MS);
    let effects = pit.feed(allow("b", "1"));
    assert_eq!(
        effects.last(),
        Some(&say(
            "Allow once for #2 Sovra, sends in 5 seconds. Nothing else needs you."
        ))
    );
    assert_eq!(pit.front(), None);
}

#[test]
fn decide_stays_when_the_same_session_asks_again() {
    let mut pit = Pit::waiting(2, &["a", "b"]);
    pit.asks("a", "2");
    let effects = pit.feed(allow("a", "1"));
    assert_eq!(
        effects,
        [
            Effect::FocusCard,
            say("Allow once for #1 Sovra, sends in 5 seconds. #1 Sovra has another request."),
        ]
    );
    assert_eq!((pit.front(), pit.waits().as_str()), (Some("a"), "ab"));
    // Its card now shows the other request, so the guard is up here too.
    assert!(!pit.cockpit.armed(pit.now()));
    assert!(
        matches!(pit.card("a"), Card::Approve { call_id, more_after: 0, .. } if call_id == "2")
    );
}

#[test]
fn decide_for_a_session_not_in_front_does_not_move_the_front() {
    let mut pit = Pit::waiting(2, &["a", "b"]);
    let effects = pit.feed(allow("b", "1"));
    assert_eq!(
        effects,
        [
            Effect::FocusCard,
            say("Allow once for #2 Sovra, sends in 5 seconds."),
        ]
    );
    assert_eq!((pit.front(), pit.waits().as_str()), (Some("a"), "a"));
    assert!(pit.cockpit.armed(pit.now()), "nothing moved under the keys");
    assert_eq!(pit.cockpit.hold.as_ref().unwrap().session_id, "b");
}

#[test]
fn decide_that_stays_keeps_the_front() {
    let mut pit = Pit::new(2);
    finishes(&mut pit.desk, "a");
    finishes(&mut pit.desk, "b");
    pit.feed(Input::Head);
    pit.later(1_000);
    let save = CodeCommand::GitCommit {
        session_id: "a".into(),
        message: "Fix the login form".into(),
    };
    let effects = pit.feed(Input::Decide {
        session_id: "a".into(),
        call_id: None,
        commands: vec![save.clone()],
        label: "Save changes for #1 Sovra".into(),
        draft: None,
        origin: Origin::Card,
        stay: true,
    });
    assert_eq!(
        effects,
        [
            Effect::FocusCard,
            say("Save changes for #1 Sovra, sends in 5 seconds."),
        ]
    );
    // Saving answers nothing: it still waits, in front, and the keys still count.
    assert_eq!((pit.front(), pit.waits().as_str()), (Some("a"), "ab"));
    assert!(pit.cockpit.armed(pit.now()));

    pit.later(HOLD_MS);
    assert_eq!(sends(&pit.feed(Input::Tick)), [save]);
    assert_eq!((pit.front(), pit.waits().as_str()), (Some("a"), "ab"));
    assert!(!pit.cockpit.ticking(), "nothing waits for the board");
}

#[test]
fn decide_sends_an_older_hold_first() {
    let mut pit = Pit::waiting(2, &["a", "b"]);
    pit.feed(allow("a", "1"));
    pit.later(1_000);
    let effects = pit.feed(allow("b", "1"));
    assert_eq!(
        effects,
        [
            Effect::Send(answer("a", "1", CodeAnswer::Allow)),
            say("Sent: Allow once for #1 Sovra."),
            Effect::FocusCard,
            say("Allow once for #2 Sovra, sends in 5 seconds. Nothing else needs you."),
        ]
    );
    assert_eq!(pit.cockpit.hold.as_ref().unwrap().session_id, "b");
    assert_eq!(
        pit.cockpit.sent,
        Some(("Allow once for #1 Sovra".into(), item("a")))
    );
    assert_eq!(
        pit.cockpit.seconds_left(pit.now()),
        Some(5),
        "its own 5 seconds"
    );
}

/// **Tell it what to do instead**, typed in the box for the step `1` of `id`.
fn instead(pit: &Pit, id: &str, words: &str) -> Input {
    Input::Decide {
        session_id: id.into(),
        call_id: Some("1".into()),
        commands: instead_commands(pit.desk.board.get(id).unwrap(), "1", words),
        label: format!("Your words for {}", name(id)),
        draft: Some(words.into()),
        origin: Origin::Box,
        stay: false,
    }
}

#[test]
fn decide_from_the_box_keeps_the_keyboard_in_the_box() {
    let mut pit = Pit::waiting(2, &["a", "b"]);
    pit.feed(allow("a", "1"));
    assert!(!pit.cockpit.armed(pit.now()));
    // Words are typed on purpose: the guard against a stray key is not for them.
    let typed = instead(&pit, "b", "Use the test database");
    let effects = pit.feed(typed);
    assert!(effects.contains(&Effect::FocusBox));
    assert!(!effects.contains(&Effect::FocusCard));
    let hold = pit.cockpit.hold.as_ref().unwrap();
    assert_eq!(
        (hold.session_id.as_str(), hold.origin, hold.draft.as_deref()),
        ("b", Origin::Box, Some("Use the test database"))
    );
    assert_eq!(
        hold.commands,
        [answer(
            "b",
            "1",
            CodeAnswer::Instead("Use the test database".into())
        )]
    );
}

#[test]
fn tick_sends_when_the_hold_is_due_and_not_before() {
    let mut pit = Pit::waiting(2, &["a", "b"]);
    pit.feed(allow("a", "1"));
    pit.later(1);
    assert_eq!(pit.cockpit.seconds_left(pit.now()), Some(5), "rounded up");
    pit.later(HOLD_MS - 2);
    assert_eq!(pit.feed(Input::Tick), []);
    assert_eq!(pit.cockpit.seconds_left(pit.now()), Some(1));
    assert!(pit.cockpit.hold.is_some());

    pit.later(1);
    assert_eq!(
        pit.feed(Input::Tick),
        [
            Effect::Send(answer("a", "1", CodeAnswer::Allow)),
            say("Sent: Allow once for #1 Sovra."),
        ]
    );
    assert_eq!(pit.cockpit.hold, None);
    assert_eq!(pit.cockpit.seconds_left(pit.now()), None);
    assert_eq!(
        pit.cockpit.sent,
        Some(("Allow once for #1 Sovra".into(), item("a")))
    );
    assert_eq!(pit.front(), Some("b"), "sending moves nothing");

    // Once.
    pit.later(HOLD_MS);
    assert_eq!(pit.feed(Input::Tick), []);
    assert_eq!(pit.feed(Input::SendNow), []);

    // Send now does not wait for the time.
    pit.later(1_000);
    pit.feed(allow("b", "1"));
    assert_eq!(
        sends(&pit.feed(Input::SendNow)),
        [answer("b", "1", CodeAnswer::Allow)]
    );
}

#[test]
fn cancel_sends_nothing_and_goes_back() {
    let mut pit = Pit::waiting(3, &["a", "b"]);
    pit.feed(allow("a", "1"));
    assert_eq!(pit.front(), Some("b"));
    pit.later(2_000);
    assert_eq!(pit.feed(Input::Changed), []);

    let effects = pit.feed(Input::Cancel);
    assert_eq!(
        effects,
        [
            Effect::FocusCard,
            say("Cancelled. Nothing was sent. Now showing #1 Sovra."),
        ]
    );
    assert_eq!((pit.front(), pit.waits().as_str()), (Some("a"), "ab"));
    assert_eq!(pit.cockpit.hold, None);
    assert!(!pit.cockpit.ticking());

    // Nothing of it is left to go out later, and it is no news that it waits.
    pit.later(60_000);
    assert_eq!(pit.feed(Input::Tick), []);
    assert_eq!(pit.feed(Input::Leave), []);
    pit.feed(Input::Show(Some(item("b"))));
    assert_eq!(pit.feed(Input::Changed), []);
    assert_eq!(pit.arrival(), None);
}

#[test]
fn cancel_restores_the_draft() {
    let mut pit = Pit::waiting(2, &["a", "b"]);
    let typed = instead(&pit, "a", "Use the test database");
    pit.feed(typed);
    assert_eq!(pit.front(), Some("b"));
    let effects = pit.feed(Input::Cancel);
    assert_eq!(
        effects,
        [
            Effect::RestoreDraft {
                session_id: "a".into(),
                text: "Use the test database".into(),
            },
            Effect::FocusBox,
            say("Cancelled. Nothing was sent. Now showing #1 Sovra."),
        ]
    );
    assert_eq!(pit.front(), Some("a"));
}

#[test]
fn cancel_without_a_hold_goes_back_to_what_was_last_done() {
    let mut pit = Pit::waiting(2, &["a", "b"]);
    pit.feed(allow("a", "1"));
    pit.feed(Input::SendNow);
    assert_eq!(pit.front(), Some("b"));
    // It is sent: this only goes back. The line that was pressed goes away,
    // so the keyboard is put on the card.
    assert_eq!(
        pit.feed(Input::Cancel),
        [Effect::FocusCard, say("Now showing #1 Sovra.")]
    );
    assert_eq!(pit.front(), Some("a"));
    assert_eq!(pit.cockpit.sent, None);
    assert!(!pit.cockpit.armed(pit.now()));
    assert!(pit.cockpit.armed(Timestamp(pit.now + ARM_SHOWN_MS)));
    // With neither a hold nor anything done, it does nothing.
    assert_eq!(pit.feed(Input::Cancel), []);
    assert_eq!(pit.front(), Some("a"));
}

#[test]
fn leave_sends_the_hold() {
    let mut pit = Pit::waiting(2, &["a", "b"]);
    pit.feed(allow("a", "1"));
    assert_eq!(
        sends(&pit.feed(Input::Leave)),
        [answer("a", "1", CodeAnswer::Allow)]
    );
    assert_eq!(pit.cockpit.hold, None);
    assert_eq!(pit.front(), Some("b"), "where it was when they come back");
    assert_eq!(pit.feed(Input::Leave), []);
}

#[test]
fn an_answered_ask_does_not_come_back_before_the_board_catches_up() {
    let mut pit = Pit::waiting(2, &["a", "b"]);
    pit.feed(allow("a", "1"));
    pit.feed(Input::SendNow);
    // The board still shows the request: the answer is on its way.
    assert_eq!(pit.desk.board.get("a").unwrap().asks.len(), 1);
    assert_eq!(pit.waits(), "b");
    pit.later(1_000);
    assert_eq!(pit.feed(Input::Changed), []);
    assert_eq!((pit.front(), pit.arrival()), (Some("b"), None));

    // The board catches up: it works. Then it asks something else, and that is new.
    pit.answered_elsewhere("a", "1");
    assert_eq!(pit.feed(Input::Changed), []);
    assert_eq!(pit.waits(), "b");
    assert!(!pit.cockpit.ticking(), "nothing is waited for any more");
    pit.asks("a", "2");
    assert_eq!(pit.waits(), "ba");
    assert_eq!(pit.feed(Input::Changed), [say("#1 Sovra needs you.")]);
    assert_eq!(pit.arrival(), Some(("a", "#1 Sovra needs you.")));
}

#[test]
fn an_answered_item_returns_after_the_settle_time_if_nothing_changed() {
    let mut pit = Pit::waiting(2, &["a"]);
    pit.feed(allow("a", "1"));
    pit.feed(Input::SendNow);
    assert_eq!((pit.front(), pit.waits().as_str()), (None, ""));
    assert!(pit.cockpit.ticking(), "the page keeps the time going");

    pit.later(SETTLE_MS - 1);
    assert_eq!(pit.feed(Input::Tick), []);
    assert_eq!(pit.waits(), "");

    // The answer never arrived, as far as the board shows: it needs them again.
    pit.later(1);
    assert_eq!(
        pit.feed(Input::Tick),
        [
            Effect::FocusCard,
            say("#1 Sovra needs you. Now showing it."),
        ]
    );
    assert_eq!((pit.front(), pit.waits().as_str()), (Some("a"), "a"));
    assert!(!pit.cockpit.ticking());
}

#[test]
fn a_hint_to_a_stuck_session_advances_past_it() {
    let mut pit = Pit::new(2);
    fails(&mut pit.desk, "a");
    pit.asks("b", "1");
    assert_eq!(pit.waits(), "ba");
    pit.feed(Input::Show(Some(item("a"))));

    // The page sent the message itself; this only says so.
    let effects = pit.feed(done("a", "Sent to", Vec::new(), Origin::Box));
    assert_eq!(
        effects,
        [
            Effect::FocusBox,
            say("Sent to #1 Sovra. Now showing #2 Sovra."),
        ]
    );
    assert_eq!((pit.front(), pit.waits().as_str()), (Some("b"), "b"));
    assert_eq!(
        pit.cockpit.sent,
        Some(("Sent to #1 Sovra".into(), item("a")))
    );
    assert!(!pit.cockpit.armed(pit.now()));

    // It starts on the hint, and fails again: that is news.
    pit.see(&started("a"));
    assert_eq!(pit.feed(Input::Changed), []);
    pit.see(&ended("a", Some("The model could not be reached.")));
    assert_eq!(pit.feed(Input::Changed), [say("#1 Sovra is stuck.")]);
    assert_eq!(pit.front(), Some("b"));
}

#[test]
fn a_message_to_a_working_session_stays_put() {
    let mut pit = Pit::new(2);
    pit.asks("b", "1");
    pit.feed(Input::Show(Some(item("a"))));
    let effects = pit.feed(done("a", "Sent to", Vec::new(), Origin::Box));
    assert_eq!(effects, [Effect::FocusBox, say("Sent to #1 Sovra.")]);
    assert_eq!((pit.front(), pit.waits().as_str()), (Some("a"), "b"));

    // Nor does a message to a session that is not the one in front.
    pit.feed(Input::Show(Some(item("b"))));
    fails(&mut pit.desk, "a");
    pit.feed(Input::Changed);
    pit.feed(done("a", "Sent to", Vec::new(), Origin::Box));
    assert_eq!(pit.front(), Some("b"));
}

#[test]
fn a_message_beside_a_request_that_waits_stays_put() {
    let mut pit = Pit::waiting(2, &["a", "b"]);
    let effects = pit.feed(done("a", "Sent to", Vec::new(), Origin::Box));
    assert_eq!(effects, [Effect::FocusBox, say("Sent to #1 Sovra.")]);
    // The request is not answered by a note: it stays in front and still waits.
    assert_eq!((pit.front(), pit.waits().as_str()), (Some("a"), "ab"));
    assert!(pit.cockpit.armed(pit.now()));
    assert!(!pit.cockpit.ticking());
}

#[test]
fn leave_it_for_now_sends_seen_and_advances() {
    let mut pit = Pit::new(2);
    finishes(&mut pit.desk, "a");
    finishes(&mut pit.desk, "b");
    pit.feed(Input::Head);
    pit.later(1_000);
    let effects = pit.feed(done("a", "Left", vec![seen("a")], Origin::Card));
    assert_eq!(
        effects,
        [
            Effect::Send(seen("a")),
            Effect::FocusCard,
            say("Left #1 Sovra. Now showing #2 Sovra."),
        ]
    );
    assert_eq!((pit.front(), pit.waits().as_str()), (Some("b"), "b"));

    // The board takes it off what needs them, and it stays off.
    pit.see(&CodeEvent::Seen {
        session_id: "a".into(),
    });
    pit.later(SETTLE_MS);
    assert_eq!(pit.feed(Input::Tick), []);
    assert_eq!((pit.waits().as_str(), pit.arrival()), ("b", None));
}

#[test]
fn work_brought_into_the_project_stays_dealt_with() {
    let mut pit = Pit::new(3);
    finishes(&mut pit.desk, "a");
    finishes(&mut pit.desk, "b");
    pit.feed(Input::Head);
    // The page sent Seen itself, as it does for Stop: the moment after the
    // screen moved is no reason to lose what was already done.
    assert!(!pit.cockpit.armed(pit.now()));
    let effects = pit.feed(done("a", "Brought in", Vec::new(), Origin::Card));
    assert_eq!(
        effects,
        [
            Effect::FocusCard,
            say("Brought in #1 Sovra. Now showing #2 Sovra."),
        ]
    );
    assert_eq!((pit.front(), pit.waits().as_str()), (Some("b"), "b"));
    pit.see(&CodeEvent::Seen {
        session_id: "a".into(),
    });
    pit.later(SETTLE_MS + 1);
    assert_eq!(pit.feed(Input::Tick), []);
    assert_eq!((pit.waits().as_str(), pit.arrival()), ("b", None));
}

#[test]
fn what_the_board_still_shows_finished_waits_again_after_a_while() {
    // Why the page sends Seen with it: dealt with here alone lasts a moment.
    let mut pit = Pit::new(3);
    finishes(&mut pit.desk, "a");
    finishes(&mut pit.desk, "b");
    pit.feed(Input::Head);
    pit.feed(done("a", "Brought in", Vec::new(), Origin::Card));
    pit.later(SETTLE_MS + 1);
    pit.feed(Input::Tick);
    assert_eq!(pit.waits().as_str(), "ab");
}

#[test]
fn arming_counts_down_the_moment_decisions_do_not_count() {
    let mut pit = Pit::new(2);
    pit.asks("a", "1");
    pit.asks("b", "1");
    pit.feed(Input::Head);
    pit.later(1_000);
    assert_eq!(pit.cockpit.arming(pit.now()), None);
    // An answer moved the screen on by itself: the whole moment is ahead.
    pit.feed(allow("a", "1"));
    assert_eq!(pit.cockpit.arming(pit.now()), Some(100));
    pit.later(ARM_MS / 2);
    assert_eq!(pit.cockpit.arming(pit.now()), Some(50));
    pit.later(ARM_MS / 2);
    assert_eq!(pit.cockpit.arming(pit.now()), None);
    assert!(pit.cockpit.armed(pit.now()));
    // A seat they picked themselves starts part of the way there.
    pit.feed(Input::Show(Some(item("b"))));
    let share = pit.cockpit.arming(pit.now());
    assert_eq!(share, u8::try_from(ARM_SHOWN_MS * 100 / ARM_MS).ok());
}

#[test]
fn stop_on_a_stuck_session_shows_the_next() {
    let mut pit = Pit::new(3);
    fails(&mut pit.desk, "a");
    finishes(&mut pit.desk, "b");
    pit.feed(Input::Head);
    pit.later(1_000);
    assert_eq!((pit.front(), pit.waits().as_str()), (Some("a"), "ab"));
    let stop = CodeCommand::Stop {
        session_id: "a".into(),
    };
    let effects = pit.feed(done("a", "Stopped", vec![stop.clone()], Origin::Card));
    assert_eq!(
        effects,
        [
            Effect::Send(stop),
            Effect::FocusCard,
            say("Stopped #1 Sovra. Now showing #2 Sovra."),
        ]
    );
    assert_eq!(pit.front(), Some("b"));

    // Leave it, on an interrupted one, the same way; nothing is left after it.
    pit.see(&interrupted("c"));
    pit.feed(Input::Show(Some(item("c"))));
    pit.later(1_000);
    let leave = CodeCommand::LeaveIt {
        session_id: "c".into(),
    };
    pit.feed(done("b", "Left", vec![seen("b")], Origin::Card));
    let effects = pit.feed(done("c", "Left", vec![leave.clone()], Origin::Card));
    assert_eq!(sends(&effects), [leave]);
    assert_eq!(
        effects.last(),
        Some(&say("Left #3 Sovra. Nothing else needs you."))
    );
    assert_eq!(pit.front(), None);
}

#[test]
fn stepping_past_a_ready_session_keeps_it_waiting() {
    let mut pit = Pit::new(3);
    finishes(&mut pit.desk, "a");
    fails(&mut pit.desk, "b");
    pit.feed(Input::Head);
    assert_eq!((pit.front(), pit.waits().as_str()), (Some("b"), "ba"));
    assert_eq!(
        pit.feed(Input::Step { forward: true }),
        [say("Now showing #1 Sovra.")]
    );
    assert_eq!(
        pit.feed(Input::Step { forward: true }),
        [say("Now showing #2 Sovra.")]
    );
    assert_eq!(
        pit.feed(Input::Show(Some(item("c")))),
        [say("Now showing #3 Sovra.")]
    );
    assert_eq!(pit.feed(Input::Show(Some(item("c")))), [], "it is there");
    assert_eq!(pit.feed(Input::Show(None)), [say("Showing all sessions.")]);
    assert_eq!(pit.feed(Input::Head), [say("Now showing #2 Sovra.")]);
    // Looking and moving on marks nothing read and sends nothing, ever.
    pit.later(60_000);
    assert_eq!(pit.feed(Input::Tick), []);
    assert_eq!(pit.feed(Input::Leave), []);
    assert_eq!(pit.waits(), "ba");
    assert!(!pit.cockpit.ticking());
}

#[test]
fn step_goes_round_the_queue() {
    let mut pit = Pit::waiting(3, &["a", "b", "c"]);
    let mut fronts = Vec::new();
    for forward in [true, true, true, false, false] {
        pit.later(1_000);
        pit.feed(Input::Step { forward });
        fronts.push(pit.front().unwrap().to_owned());
        assert!(!pit.cockpit.armed(pit.now()));
        assert!(pit.cockpit.armed(Timestamp(pit.now + ARM_SHOWN_MS)));
    }
    assert_eq!(fronts, ["b", "c", "a", "c", "b"]);

    // What is held is not among what waits, so it is stepped past.
    pit.later(1_000);
    pit.feed(allow("b", "1"));
    assert_eq!(pit.front(), Some("a"));
    pit.feed(Input::Step { forward: true });
    assert_eq!(pit.front(), Some("c"));
    pit.feed(Input::Step { forward: true });
    assert_eq!(pit.front(), Some("a"));
    assert!(pit.cockpit.hold.is_some(), "stepping leaves the hold alone");
}

#[test]
fn step_from_a_session_not_waiting_goes_to_the_first() {
    let mut pit = Pit::waiting(3, &["a", "b"]);
    for forward in [true, false] {
        pit.feed(Input::Show(Some(item("c"))));
        pit.feed(Input::Step { forward });
        assert_eq!(pit.front(), Some("a"));
    }
    // From the calm view too.
    pit.feed(Input::Show(None));
    pit.feed(Input::Step { forward: false });
    assert_eq!(pit.front(), Some("a"));

    // With nothing waiting there is nowhere to step to.
    let mut pit = Pit::new(3);
    pit.feed(Input::Show(Some(item("c"))));
    pit.later(1_000);
    assert_eq!(pit.feed(Input::Step { forward: true }), []);
    assert_eq!(pit.front(), Some("c"));
    assert!(pit.cockpit.armed(pit.now()));
}

#[test]
fn show_ignores_a_session_that_is_not_there() {
    let mut pit = Pit::waiting(2, &["a"]);
    pit.feed(Input::Show(Some(item("gone"))));
    assert_eq!(pit.front(), Some("a"));
    pit.feed(Input::Show(None));
    assert_eq!(pit.front(), None);
    pit.feed(Input::Head);
    assert_eq!(pit.front(), Some("a"));
    pit.answered_elsewhere("a", "1");
    pit.feed(Input::Head);
    assert_eq!(pit.front(), None, "nothing waits: the calm view");
}

#[test]
fn a_new_request_takes_a_clear_screen_and_arms_the_guard() {
    let mut pit = Pit::new(3);
    pit.feed(Input::Head);
    pit.later(1_000);
    assert_eq!(pit.feed(Input::Changed), []);
    assert_eq!(pit.front(), None);

    pit.asks("c", "1");
    assert_eq!(
        pit.feed(Input::Changed),
        [
            Effect::FocusCard,
            say("#3 Sovra needs you. Now showing it."),
        ]
    );
    assert_eq!((pit.front(), pit.arrival()), (Some("c"), None));
    assert_eq!(pit.cockpit.armed_at, Timestamp(pit.now + ARM_MS));

    // A key that was on its way down when the screen changed answers nothing.
    assert_eq!(pit.feed(allow("c", "1")), []);
    assert_eq!(pit.cockpit.hold, None);
    pit.later(ARM_MS);
    assert_eq!(pit.feed(allow("c", "1")).first(), Some(&Effect::FocusCard));
    assert!(pit.cockpit.hold.is_some());
}

#[test]
fn a_new_request_waits_as_an_arrival_while_typing() {
    for busy in [
        Busy {
            typing: true,
            ..Busy::default()
        },
        Busy {
            sheet_open: true,
            ..Busy::default()
        },
        Busy {
            reading: true,
            ..Busy::default()
        },
    ] {
        let mut pit = Pit::new(3);
        pit.feed(Input::Head);
        pit.later(1_000);
        pit.busy = busy;
        pit.asks("c", "1");
        assert_eq!(pit.feed(Input::Changed), [say("#3 Sovra needs you.")]);
        assert_eq!(pit.front(), None, "the screen is theirs: {busy:?}");
        assert_eq!(pit.arrival(), Some(("c", "#3 Sovra needs you.")));
        assert!(pit.cockpit.armed(pit.now()));

        // Said once, and it does not come in front when they stop typing either:
        // only they bring it.
        pit.busy = Busy::default();
        assert_eq!(pit.feed(Input::Changed), []);
        assert_eq!(pit.feed(Input::Tick), []);
        assert_eq!(pit.front(), None);
        // The line they pressed goes away: the keyboard goes to the card.
        assert_eq!(
            pit.feed(Input::ShowArrival),
            [Effect::FocusCard, say("Now showing #3 Sovra.")]
        );
        assert_eq!((pit.front(), pit.arrival()), (Some("c"), None));
        assert!(!pit.cockpit.armed(pit.now()));
        assert!(pit.cockpit.armed(Timestamp(pit.now + ARM_SHOWN_MS)));
    }
}

#[test]
fn a_new_request_waits_while_another_is_in_front() {
    let mut pit = Pit::waiting(3, &["a"]);
    assert_eq!(pit.feed(Input::Changed), [], "what was there is no news");
    pit.asks("c", "1");
    assert_eq!(pit.feed(Input::Changed), [say("#3 Sovra needs you.")]);
    assert_eq!(pit.front(), Some("a"), "never replaced");
    assert_eq!(pit.arrival(), Some(("c", "#3 Sovra needs you.")));
    assert!(pit.cockpit.armed(pit.now()), "nothing moved under the keys");

    // Dismissed, it is not said again; it still waits.
    pit.feed(Input::DismissArrival);
    assert_eq!(pit.feed(Input::Changed), []);
    assert_eq!((pit.arrival(), pit.waits().as_str()), (None, "ac"));

    // The line goes when what it names stops waiting.
    finishes(&mut pit.desk, "b");
    pit.feed(Input::Changed);
    assert_eq!(pit.arrival(), Some(("b", "#2 Sovra finished.")));
    pit.see(&CodeEvent::Seen {
        session_id: "b".into(),
    });
    pit.feed(Input::Changed);
    assert_eq!(pit.arrival(), None);

    // Even a session in front that stopped needing them is not replaced.
    pit.answered_elsewhere("a", "1");
    pit.asks("b", "1");
    pit.feed(Input::Changed);
    assert_eq!(pit.front(), Some("a"));
    assert_eq!(pit.arrival(), Some(("b", "#2 Sovra needs you.")));
}

#[test]
fn a_new_request_takes_the_all_sessions_view() {
    let mut pit = Pit::new(3);
    pit.feed(Input::Show(None));
    pit.later(1_000);
    pit.asks("c", "1");
    assert_eq!(
        pit.feed(Input::Changed),
        [
            Effect::FocusCard,
            say("#3 Sovra needs you. Now showing it."),
        ]
    );
    assert_eq!(pit.front(), Some("c"));

    // Chosen while something waits, it stays until something new waits. Then
    // the longest wait comes in front and the new one is one line.
    pit.feed(Input::Show(None));
    pit.later(1_000);
    assert_eq!(pit.feed(Input::Changed), []);
    assert_eq!(pit.feed(Input::Tick), []);
    assert_eq!(pit.front(), None);
    pit.asks("a", "1");
    assert_eq!(
        pit.feed(Input::Changed),
        [
            Effect::FocusCard,
            say("#3 Sovra needs you. Now showing it."),
            say("#1 Sovra needs you."),
        ]
    );
    assert_eq!(pit.front(), Some("c"));
    assert_eq!(pit.arrival(), Some(("a", "#1 Sovra needs you.")));
}

#[test]
fn archiving_the_front_shows_the_next_waiting() {
    let mut pit = Pit::waiting(3, &["a", "b"]);
    pit.archive("a");
    assert_eq!(
        pit.feed(Input::Changed),
        [
            Effect::FocusCard,
            say("#2 Sovra needs you. Now showing it."),
        ]
    );
    assert_eq!(pit.front(), Some("b"));
    assert!(!pit.cockpit.armed(pit.now()), "the screen moved by itself");

    // While they type, the screen only clears and says what waits.
    let mut pit = Pit::waiting(3, &["a", "b"]);
    pit.busy.typing = true;
    pit.archive("a");
    assert_eq!(pit.feed(Input::Changed), [say("#2 Sovra needs you.")]);
    assert_eq!(
        (pit.front(), pit.arrival().map(|(id, _)| id)),
        (None, Some("b"))
    );

    // With nothing else waiting it is the calm view.
    let mut pit = Pit::waiting(3, &["a"]);
    pit.archive("a");
    assert_eq!(pit.feed(Input::Changed), []);
    assert_eq!(pit.front(), None);
}

#[test]
fn a_hold_is_dropped_when_its_ask_was_answered_elsewhere() {
    let words = "#1 Sovra was already answered. Nothing was sent.";
    let mut pit = Pit::waiting(2, &["a", "b"]);
    pit.feed(allow("a", "1"));
    pit.answered_elsewhere("a", "1");
    assert_eq!(pit.feed(Input::Changed), [say(words)]);
    assert_eq!(pit.cockpit.hold, None);
    assert_eq!(pit.cockpit.note.as_deref(), Some(words));
    assert_eq!(pit.front(), Some("b"), "the screen stays where it is");
    pit.later(HOLD_MS);
    assert_eq!(pit.feed(Input::Tick), []);
    assert_eq!(pit.cockpit.sent, None);
    // The next thing they do takes the line away.
    pit.feed(Input::Show(Some(item("b"))));
    assert_eq!(pit.cockpit.note, None);

    // Also when the time runs out, or they leave, before the board was looked at.
    for end in [Input::Tick, Input::SendNow, Input::Leave] {
        let mut pit = Pit::waiting(2, &["a", "b"]);
        pit.feed(allow("a", "1"));
        pit.answered_elsewhere("a", "1");
        pit.later(HOLD_MS);
        assert_eq!(pit.feed(end), [say(words)]);
        assert_eq!(pit.cockpit.hold, None);
    }

    // And when the next decision would have sent it first.
    let mut pit = Pit::waiting(2, &["a", "b"]);
    pit.feed(allow("a", "1"));
    pit.answered_elsewhere("a", "1");
    pit.later(1_000);
    let effects = pit.feed(allow("b", "1"));
    assert_eq!(sends(&effects), []);
    assert_eq!(effects.first(), Some(&say(words)));
    assert_eq!(pit.cockpit.hold.as_ref().unwrap().session_id, "b");
}

#[test]
fn a_hold_is_dropped_when_its_session_is_archived() {
    let words = "Allow once for #1 Sovra: that session is gone. Nothing was sent.";
    let mut pit = Pit::waiting(2, &["a", "b"]);
    pit.feed(allow("a", "1"));
    pit.archive("a");
    assert_eq!(pit.feed(Input::Changed), [say(words)]);
    assert_eq!(pit.cockpit.hold, None);
    assert_eq!(pit.cockpit.note.as_deref(), Some(words));
    assert_eq!(pit.front(), Some("b"));
    pit.later(HOLD_MS);
    assert_eq!(sends(&pit.feed(Input::Tick)), []);

    // Cancel on a session that is gone has nowhere to go back to.
    let mut pit = Pit::waiting(2, &["a", "b"]);
    pit.feed(allow("a", "1"));
    pit.archive("a");
    pit.feed(Input::Cancel);
    assert_eq!((pit.front(), pit.cockpit.hold.as_ref()), (Some("b"), None));
}

#[test]
fn keys_are_not_armed_straight_after_an_advance() {
    let mut pit = Pit::waiting(3, &["a", "b", "c"]);
    pit.feed(allow("a", "1"));
    assert_eq!(pit.front(), Some("b"));
    assert_eq!(pit.cockpit.armed_at, Timestamp(pit.now + ARM_MS));

    // The second press of a key held a moment too long: it answers nothing.
    for wait in [0, ARM_MS - 1] {
        pit.later(wait);
        assert!(!pit.cockpit.armed(pit.now()));
        assert_eq!(pit.feed(allow("b", "1")), []);
        assert_eq!(
            pit.feed(done("b", "Left", vec![seen("b")], Origin::Card)),
            []
        );
        assert_eq!(pit.cockpit.hold.as_ref().unwrap().session_id, "a");
        assert_eq!(pit.front(), Some("b"));
    }
    pit.later(1);
    assert!(pit.cockpit.armed(pit.now()));
    assert_eq!(
        sends(&pit.feed(allow("b", "1"))),
        [answer("a", "1", CodeAnswer::Allow)]
    );
    assert_eq!(pit.cockpit.hold.as_ref().unwrap().session_id, "b");

    // After they picked a seat themselves the wait is shorter.
    pit.feed(Input::Show(Some(item("c"))));
    assert_eq!(pit.cockpit.armed_at, Timestamp(pit.now + ARM_SHOWN_MS));
    assert_eq!(pit.feed(allow("c", "1")), []);
    pit.later(ARM_SHOWN_MS);
    pit.feed(allow("c", "1"));
    assert_eq!(pit.cockpit.hold.as_ref().unwrap().session_id, "c");
}

#[test]
fn the_same_decision_twice_is_held_once() {
    let mut pit = Pit::waiting(2, &["a", "b"]);
    pit.feed(allow("a", "1"));
    pit.later(1_000);
    assert_eq!(pit.feed(allow("a", "1")), [], "it is already held");
    pit.feed(Input::SendNow);
    assert_eq!(pit.feed(allow("a", "1")), [], "it is already sent");
    assert_eq!(pit.cockpit.hold, None);
    pit.later(HOLD_MS);
    assert_eq!(pit.feed(Input::Tick), []);

    // A request that is not there, or a session that is not, is not decided.
    // It is said, so a press that did nothing is not a riddle.
    assert_eq!(
        pit.feed(allow("a", "9")),
        [say("#1 Sovra was already answered. Nothing was sent.")]
    );
    assert_eq!(
        pit.feed(allow("z", "1")),
        [say(
            "Allow once for #26 Sovra: that session is gone. Nothing was sent."
        )]
    );
    assert_eq!(
        pit.feed(done("z", "Left", vec![seen("z")], Origin::Card)),
        []
    );
    assert_eq!(pit.cockpit.hold, None);
}

/// An answer to the request `call_id` of `id`, sent at once from the box.
fn answered_at_once(id: &str, call_id: &str) -> Input {
    Input::Done {
        session_id: id.into(),
        call_id: Some(call_id.into()),
        label: format!("Answered {}", name(id)),
        commands: vec![answer(id, call_id, CodeAnswer::Allow)],
        origin: Origin::Box,
    }
}

#[test]
fn done_sends_nothing_for_a_request_that_is_gone_and_nothing_twice() {
    let words = "#1 Sovra was already answered. Nothing was sent.";
    let mut pit = Pit::waiting(2, &["a", "b"]);
    pit.answered_elsewhere("a", "1");
    assert_eq!(pit.feed(answered_at_once("a", "1")), [say(words)]);
    assert_eq!(pit.cockpit.note.as_deref(), Some(words));
    assert_eq!(pit.cockpit.sent, None);
    assert!(!pit.cockpit.ticking(), "nothing was dealt with");

    // One that stands is answered once, however often it is fed.
    let effects = pit.feed(answered_at_once("b", "1"));
    assert_eq!(sends(&effects), [answer("b", "1", CodeAnswer::Allow)]);
    assert_eq!(pit.feed(answered_at_once("b", "1")), []);

    // Nor beside the same answer that waits in the hold.
    let mut pit = Pit::waiting(2, &["a", "b"]);
    pit.feed(allow("a", "1"));
    assert_eq!(pit.feed(answered_at_once("a", "1")), []);
    assert_eq!(
        sends(&pit.feed(Input::SendNow)),
        [answer("a", "1", CodeAnswer::Allow)]
    );
}

#[test]
fn instead_words_survive_a_request_answered_elsewhere() {
    let back = |id: &str| {
        [
            Effect::RestoreDraft {
                session_id: id.into(),
                text: "Use the test database".into(),
            },
            Effect::FocusBox,
        ]
    };
    // It was answered from the phone while they typed.
    let mut pit = Pit::waiting(2, &["a", "b"]);
    let typed = instead(&pit, "a", "Use the test database");
    pit.answered_elsewhere("a", "1");
    let words = "#1 Sovra was already answered. Nothing was sent.";
    let effects = pit.feed(typed.clone());
    assert_eq!(effects[..2], back("a"));
    assert_eq!(effects[2..], [say(words)]);
    assert_eq!(pit.cockpit.note.as_deref(), Some(words));
    assert_eq!((pit.cockpit.hold.as_ref(), pit.front()), (None, Some("a")));

    // Its session was archived while they typed.
    pit.archive("a");
    let words = "Your words for #1 Sovra: that session is gone. Nothing was sent.";
    let effects = pit.feed(typed);
    assert_eq!(effects[..2], back("a"));
    assert_eq!(effects[2..], [say(words)]);

    // Entered twice: the words of the second are given back, with the reason.
    let mut pit = Pit::waiting(2, &["a", "b"]);
    let typed = instead(&pit, "a", "Use the test database");
    pit.feed(typed.clone());
    let effects = pit.feed(typed.clone());
    assert_eq!(effects[..2], back("a"));
    assert_eq!(
        effects[2..],
        [say("#1 Sovra already has an answer waiting to be sent.")]
    );
    pit.feed(Input::SendNow);
    let effects = pit.feed(typed);
    assert_eq!(effects[..2], back("a"));
    assert_eq!(
        effects[2..],
        [say("#1 Sovra was already answered. Nothing was sent.")]
    );
}

#[test]
fn a_held_draft_is_given_back_when_the_hold_is_dropped() {
    let draft = Effect::RestoreDraft {
        session_id: "a".into(),
        text: "Use the test database".into(),
    };
    // Answered elsewhere: at the next look at the board, or when the time is up.
    for end in [Input::Changed, Input::Tick, Input::SendNow, Input::Leave] {
        let mut pit = Pit::waiting(2, &["a", "b"]);
        let typed = instead(&pit, "a", "Use the test database");
        pit.feed(typed);
        pit.answered_elsewhere("a", "1");
        pit.later(HOLD_MS);
        assert_eq!(
            pit.feed(end),
            [
                draft.clone(),
                Effect::FocusBox,
                say("#1 Sovra was already answered. Nothing was sent."),
            ]
        );
        assert_eq!(pit.cockpit.hold, None);
    }

    // Its session is gone: the words are still theirs.
    let mut pit = Pit::waiting(2, &["a", "b"]);
    let typed = instead(&pit, "a", "Use the test database");
    pit.feed(typed);
    pit.archive("a");
    assert_eq!(
        pit.feed(Input::Changed),
        [
            draft,
            Effect::FocusBox,
            say("Your words for #1 Sovra: that session is gone. Nothing was sent."),
        ]
    );
}

/// **Save changes** on `id` with `message`.
fn save(id: &str, message: &str) -> (CodeCommand, Input) {
    let command = CodeCommand::GitCommit {
        session_id: id.into(),
        message: message.into(),
    };
    let input = Input::Decide {
        session_id: id.into(),
        call_id: None,
        commands: vec![command.clone()],
        label: format!("Save changes for {}", name(id)),
        draft: None,
        origin: Origin::Card,
        stay: true,
    };
    (command, input)
}

#[test]
fn two_different_decisions_on_one_session_are_not_one() {
    let mut pit = Pit::new(2);
    finishes(&mut pit.desk, "a");
    pit.feed(Input::Head);
    pit.later(1_000);
    let (_, first) = save("a", "Fix the login form");
    let (second_save, second) = save("a", "Fix the login form and its test");
    pit.feed(first);
    pit.later(1_000);
    // They changed the message and saved again: that is the one to save, once.
    let effects = pit.feed(second.clone());
    assert_eq!(
        effects,
        [
            Effect::FocusCard,
            say("Save changes for #1 Sovra, sends in 5 seconds."),
        ]
    );
    assert_eq!(pit.cockpit.seconds_left(pit.now()), Some(5));
    // The very same again is the same decision.
    assert_eq!(pit.feed(second), []);

    // Cancelled where nothing moved, only that is said.
    let mut other = pit.cockpit.clone();
    let cards = pit.desk.board.by_number();
    assert_eq!(
        other.step(Input::Cancel, &cards, pit.busy, pit.now()),
        [Effect::FocusCard, say("Cancelled. Nothing was sent.")]
    );

    // Another thing on the same session does not swallow the save: it is sent
    // first, as an older hold always is.
    let leave = Input::Decide {
        session_id: "a".into(),
        call_id: None,
        commands: vec![seen("a")],
        label: "Left #1 Sovra".into(),
        draft: None,
        origin: Origin::Card,
        stay: true,
    };
    let effects = pit.feed(leave);
    assert_eq!(sends(&effects), [second_save]);
    assert_eq!(sends(&pit.feed(Input::SendNow)), [seen("a")]);
}

/// **Carry on** for the interrupted session `id`.
fn carry_on(id: &str) -> (CodeCommand, Input) {
    let command = CodeCommand::CarryOn {
        session_id: id.into(),
    };
    let input = Input::Decide {
        session_id: id.into(),
        call_id: None,
        commands: vec![command.clone()],
        label: format!("Carry on for {}", name(id)),
        draft: None,
        origin: Origin::Card,
        stay: false,
    };
    (command, input)
}

#[test]
fn a_held_carry_on_is_dropped_when_the_interruption_was_dealt_with_elsewhere() {
    let words = "#1 Sovra was already dealt with. Nothing was sent.";
    for end in [Input::Changed, Input::Tick, Input::SendNow, Input::Leave] {
        let mut pit = Pit::new(2);
        pit.see(&interrupted("a"));
        pit.feed(Input::Head);
        pit.later(1_000);
        let (_, input) = carry_on("a");
        pit.feed(input);
        assert!(pit.cockpit.hold.is_some());
        assert_eq!(
            pit.card("a"),
            Card::Sending {
                label: "Carry on for #1 Sovra".into()
            }
        );
        // Left, or carried on, from the phone or the Sessions list.
        pit.resolved_elsewhere("a");
        pit.later(HOLD_MS);
        assert_eq!(pit.feed(end), [say(words)]);
        assert_eq!(pit.cockpit.hold, None);
        assert_eq!(pit.cockpit.note.as_deref(), Some(words));
    }

    // Left alone it is sent, once: while the board still shows the
    // interruption, its card offers nothing and a second press does nothing.
    let mut pit = Pit::new(2);
    pit.see(&interrupted("a"));
    pit.feed(Input::Head);
    pit.later(1_000);
    let (command, input) = carry_on("a");
    pit.feed(input.clone());
    assert_eq!(sends(&pit.feed(Input::SendNow)), [command]);
    assert_eq!(pit.card("a"), Card::Sent);
    pit.feed(Input::Show(Some(item("a"))));
    pit.later(1_000);
    assert_eq!(pit.feed(input), []);
    assert_eq!(pit.cockpit.hold, None);
}

#[test]
fn what_was_just_sent_is_not_offered_again() {
    let mut pit = Pit::waiting(2, &["a"]);
    pit.asks("a", "2");
    pit.feed(allow("a", "1"));
    pit.later(ARM_MS);
    assert!(matches!(pit.card("a"), Card::Approve { call_id, .. } if call_id == "2"));
    // Sent, and the board still shows it: the card stays on the other request.
    pit.feed(Input::SendNow);
    assert_eq!(pit.desk.board.get("a").unwrap().asks.len(), 2);
    assert!(
        matches!(pit.card("a"), Card::Approve { call_id, more_after: 0, .. } if call_id == "2")
    );
    assert!(pit.cockpit.armed(pit.now()), "nothing moved under the keys");

    pit.feed(allow("a", "2"));
    assert!(matches!(pit.card("a"), Card::Sending { .. }));
    pit.feed(Input::SendNow);
    // They go back to it: nothing is left to press until it carries on.
    pit.feed(Input::Cancel);
    assert_eq!(pit.front(), Some("a"));
    assert_eq!(pit.card("a"), Card::Sent);

    pit.answered_elsewhere("a", "1");
    pit.answered_elsewhere("a", "2");
    pit.feed(Input::Changed);
    assert!(matches!(pit.card("a"), Card::Working { .. }));
}

#[test]
fn going_back_to_a_session_that_is_gone_says_so() {
    let mut pit = Pit::waiting(2, &["a", "b"]);
    pit.feed(allow("a", "1"));
    pit.feed(Input::SendNow);
    pit.archive("a");
    let words = "Allow once for #1 Sovra: that session is gone.";
    assert_eq!(pit.feed(Input::Cancel), [say(words)]);
    assert_eq!(pit.cockpit.note.as_deref(), Some(words));
    assert_eq!((pit.front(), &pit.cockpit.sent), (Some("b"), &None));

    // Once the board was looked at there is no "Back to #1" to press.
    let mut pit = Pit::waiting(2, &["a", "b"]);
    pit.feed(allow("a", "1"));
    pit.feed(Input::SendNow);
    assert!(pit.cockpit.sent.is_some());
    pit.archive("a");
    pit.feed(Input::Changed);
    assert_eq!(pit.cockpit.sent, None);
    assert_eq!(pit.feed(Input::Cancel), []);
}

#[test]
fn opening_on_what_waits_raises_no_arrival() {
    let mut pit = Pit::waiting(3, &["a", "b"]);
    assert_eq!(pit.feed(Input::Changed), []);
    assert_eq!((pit.front(), pit.arrival()), (Some("a"), None));
    // A board nobody has looked at yet brings its first in front by itself.
    let mut pit = Pit::new(3);
    pit.asks("b", "1");
    pit.asks("a", "1");
    assert_eq!(
        pit.feed(Input::Changed),
        [
            Effect::FocusCard,
            say("#2 Sovra needs you. Now showing it."),
            say("#1 Sovra needs you."),
        ]
    );
    assert_eq!(pit.front(), Some("b"));
}

/// Random sequences of what a person does and what the sessions do.
mod random {
    use std::collections::{BTreeMap, BTreeSet};

    use proptest::prelude::*;

    use super::*;

    const IDS: [&str; 3] = ["a", "b", "c"];
    const CALLS: [&str; 2] = ["1", "2"];

    #[derive(Debug, Clone)]
    enum Op {
        // What the sessions do.
        Start(usize),
        Ask(usize, usize),
        AnsweredElsewhere(usize, usize),
        Finish(usize),
        Fail(usize),
        Archive(usize),
        Seen(usize),
        Interrupt(usize),
        /// Its interruption was dealt with from somewhere else.
        Resolved(usize),
        // What the person does.
        Head,
        Show(Option<usize>),
        Step(bool),
        /// The answer the card in front offers, from the card or the box.
        Decide {
            from_box: bool,
        },
        /// An answer to any request, whether or not it is there.
        DecideAny(usize, usize),
        /// The request decided last, decided once more: a second press.
        DecideAgain,
        /// An answer sent at once, to any request, whether or not it is there.
        AnswerAtOnce(usize, usize),
        /// **Carry on** for an interrupted session, from the card or the box.
        CarryOn(usize, bool),
        Save,
        LeaveForNow,
        Message(usize),
        Cancel,
        ShowArrival,
        SendNow,
        Dismiss,
        Leave,
        // What happens by itself.
        Tick,
        Changed,
        Wait(i64),
        Busy {
            typing: bool,
            reading: bool,
            sheet_open: bool,
        },
    }

    fn op() -> impl Strategy<Value = Op> {
        let (session, call) = (0..IDS.len(), 0..CALLS.len());
        prop_oneof![
            2 => session.clone().prop_map(Op::Start),
            6 => (session.clone(), call.clone()).prop_map(|(session, call)| Op::Ask(session, call)),
            3 => (session.clone(), call.clone())
                .prop_map(|(session, call)| Op::AnsweredElsewhere(session, call)),
            2 => session.clone().prop_map(Op::Finish),
            2 => session.clone().prop_map(Op::Fail),
            1 => session.clone().prop_map(Op::Archive),
            1 => session.clone().prop_map(Op::Seen),
            3 => session.clone().prop_map(Op::Interrupt),
            2 => session.clone().prop_map(Op::Resolved),
            2 => Just(Op::Head),
            3 => proptest::option::of(session.clone()).prop_map(Op::Show),
            3 => any::<bool>().prop_map(Op::Step),
            8 => any::<bool>().prop_map(|from_box| Op::Decide { from_box }),
            3 => (session.clone(), call.clone())
                .prop_map(|(session, call)| Op::DecideAny(session, call)),
            4 => Just(Op::DecideAgain),
            4 => (session.clone(), call).prop_map(|(session, call)| Op::AnswerAtOnce(session, call)),
            5 => (session.clone(), any::<bool>())
                .prop_map(|(session, from_box)| Op::CarryOn(session, from_box)),
            2 => Just(Op::Save),
            2 => Just(Op::LeaveForNow),
            2 => session.prop_map(Op::Message),
            4 => Just(Op::Cancel),
            1 => Just(Op::ShowArrival),
            2 => Just(Op::SendNow),
            1 => Just(Op::Dismiss),
            1 => Just(Op::Leave),
            6 => Just(Op::Tick),
            6 => Just(Op::Changed),
            6 => (0..12_000i64).prop_map(Op::Wait),
            2 => (any::<bool>(), any::<bool>(), any::<bool>()).prop_map(
                |(typing, reading, sheet_open)| Op::Busy { typing, reading, sheet_open }
            ),
        ]
    }

    fn ops() -> impl Strategy<Value = Vec<Op>> {
        proptest::collection::vec(op(), 0..80)
    }

    /// Who moved the Cockpit.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum By {
        /// The person, in a way that may change what is in front.
        Person,
        /// Time, the board, or an act of theirs that only sends or dismisses.
        Itself,
    }

    /// What one input to the Cockpit did.
    #[derive(Debug)]
    struct Fed {
        by: By,
        busy: Busy,
        now: i64,
        before: Option<Item>,
        after: Option<Item>,
        /// The session in front before was still one of the project's.
        before_exists: bool,
        sent: Vec<CodeCommand>,
        /// Every request that stood when the input was taken.
        standing: BTreeSet<(String, String)>,
        /// Every session that was interrupted when the input was taken.
        interrupted: BTreeSet<String>,
        /// For a decision on the session in front that was held: what **Cancel**
        /// straight after it gives, as (the front, what it sent, the hold left).
        cancelled: Option<(Option<Item>, Vec<CodeCommand>, bool)>,
    }

    /// One thing that happened: an input, or a session doing something.
    #[derive(Debug)]
    enum Happened {
        Fed(Fed),
        Session(String),
    }

    fn marker(number: usize) -> String {
        format!("decision {number}")
    }

    fn run(ops: &[Op]) -> Vec<Happened> {
        let mut pit = Pit::new(3);
        let mut log = Vec::new();
        // The request a decision was last made on.
        let mut last: Option<(String, String)> = None;
        for (number, op) in ops.iter().enumerate() {
            let front = pit.front().map(str::to_owned);
            let decide = |id: &str, call_id: &str, from_box: bool| Input::Decide {
                session_id: id.into(),
                call_id: Some(call_id.into()),
                commands: vec![answer(id, call_id, CodeAnswer::Instead(marker(number)))],
                label: marker(number),
                draft: from_box.then(|| "words".to_owned()),
                origin: if from_box { Origin::Box } else { Origin::Card },
                stay: false,
            };
            let event = |event: CodeEvent, session: usize| (Some(event), IDS[session]);
            let (event, session) = match op {
                Op::Start(session) => event(started(IDS[*session]), *session),
                Op::Ask(session, call_id) => event(
                    call(IDS[*session], CALLS[*call_id], CallState::Asking, None),
                    *session,
                ),
                Op::AnsweredElsewhere(session, call_id) => event(
                    call(IDS[*session], CALLS[*call_id], CallState::Running, None),
                    *session,
                ),
                Op::Finish(session) => event(ended(IDS[*session], None), *session),
                Op::Fail(session) => event(ended(IDS[*session], Some("No.")), *session),
                Op::Archive(session) => event(
                    CodeEvent::Archived {
                        session_id: IDS[*session].into(),
                    },
                    *session,
                ),
                Op::Seen(session) => event(
                    CodeEvent::Seen {
                        session_id: IDS[*session].into(),
                    },
                    *session,
                ),
                Op::Interrupt(session) => event(interrupted(IDS[*session]), *session),
                Op::Resolved(session) => event(
                    CodeEvent::Unfinished {
                        session_id: IDS[*session].into(),
                        interrupted: None,
                    },
                    *session,
                ),
                Op::Head
                | Op::Show(_)
                | Op::Step(_)
                | Op::Decide { .. }
                | Op::DecideAny(..)
                | Op::DecideAgain
                | Op::AnswerAtOnce(..)
                | Op::CarryOn(..)
                | Op::Save
                | Op::LeaveForNow
                | Op::Message(_)
                | Op::Cancel
                | Op::ShowArrival
                | Op::SendNow
                | Op::Dismiss
                | Op::Leave
                | Op::Tick
                | Op::Changed
                | Op::Wait(_)
                | Op::Busy { .. } => (None, ""),
            };
            if let Some(event) = event {
                pit.see(&event);
                log.push(Happened::Session(session.to_owned()));
                continue;
            }
            let (by, input) = match op {
                Op::Wait(ms) => {
                    pit.later(*ms);
                    continue;
                }
                Op::Busy {
                    typing,
                    reading,
                    sheet_open,
                } => {
                    pit.busy = Busy {
                        typing: *typing,
                        reading: *reading,
                        sheet_open: *sheet_open,
                    };
                    continue;
                }
                Op::Head => (By::Person, Input::Head),
                Op::Show(session) => (
                    By::Person,
                    Input::Show(session.map(|session| item(IDS[session]))),
                ),
                Op::Step(forward) => (By::Person, Input::Step { forward: *forward }),
                Op::Decide { from_box } => {
                    let shown = front.as_deref().and_then(|id| {
                        pit.desk.board.get(id)?;
                        match pit.card(id) {
                            Card::Approve { call_id, .. } => Some(decide(id, &call_id, *from_box)),
                            Card::Ask { .. }
                            | Card::Interrupted { .. }
                            | Card::Stuck { .. }
                            | Card::Ready { .. }
                            | Card::Working { .. }
                            | Card::Idle { .. }
                            | Card::Sending { .. }
                            | Card::Sent => None,
                        }
                    });
                    match shown {
                        Some(input) => (By::Person, input),
                        None => continue,
                    }
                }
                Op::DecideAny(session, call_id) => {
                    (By::Person, decide(IDS[*session], CALLS[*call_id], false))
                }
                // From the box, so the guard against a stray key is not what
                // keeps it from being sent twice.
                Op::DecideAgain => match &last {
                    Some((id, call_id)) => (By::Person, decide(id, call_id, true)),
                    None => continue,
                },
                // From the box, as a typed answer is: the guard is not for it.
                Op::AnswerAtOnce(session, call_id) => (
                    By::Person,
                    Input::Done {
                        session_id: IDS[*session].into(),
                        call_id: Some(CALLS[*call_id].into()),
                        label: marker(number),
                        commands: vec![answer(
                            IDS[*session],
                            CALLS[*call_id],
                            CodeAnswer::Instead(marker(number)),
                        )],
                        origin: Origin::Box,
                    },
                ),
                Op::CarryOn(session, from_box) => {
                    let id = IDS[*session];
                    let offered = pit
                        .desk
                        .board
                        .get(id)
                        .is_some_and(|card| card.unfinished.is_some());
                    if !offered {
                        continue;
                    }
                    (
                        By::Person,
                        Input::Decide {
                            session_id: id.into(),
                            call_id: None,
                            commands: vec![CodeCommand::CarryOn {
                                session_id: id.into(),
                            }],
                            label: marker(number),
                            draft: from_box.then(|| "words".to_owned()),
                            origin: if *from_box { Origin::Box } else { Origin::Card },
                            stay: false,
                        },
                    )
                }
                Op::Save => match &front {
                    Some(id) => (
                        By::Person,
                        Input::Decide {
                            session_id: id.clone(),
                            call_id: None,
                            commands: vec![CodeCommand::GitCommit {
                                session_id: id.clone(),
                                message: marker(number),
                            }],
                            label: marker(number),
                            draft: None,
                            origin: Origin::Card,
                            stay: true,
                        },
                    ),
                    None => continue,
                },
                Op::LeaveForNow => match &front {
                    Some(id) => (By::Person, done(id, "Left", vec![seen(id)], Origin::Card)),
                    None => continue,
                },
                Op::Message(session) => (
                    By::Person,
                    done(IDS[*session], "Sent to", Vec::new(), Origin::Box),
                ),
                Op::Cancel => (By::Person, Input::Cancel),
                Op::ShowArrival => (By::Person, Input::ShowArrival),
                Op::SendNow => (By::Itself, Input::SendNow),
                Op::Dismiss => (By::Itself, Input::DismissArrival),
                Op::Leave => (By::Itself, Input::Leave),
                Op::Tick => (By::Itself, Input::Tick),
                Op::Changed => (By::Itself, Input::Changed),
                Op::Start(_)
                | Op::Ask(..)
                | Op::AnsweredElsewhere(..)
                | Op::Finish(_)
                | Op::Fail(_)
                | Op::Archive(_)
                | Op::Seen(_)
                | Op::Interrupt(_)
                | Op::Resolved(_) => continue,
            };
            let cards = pit.desk.board.by_number();
            let before = pit.cockpit.front.clone();
            let before_exists = front
                .as_deref()
                .is_some_and(|id| cards.iter().any(|card| card.id == id));
            let standing = cards
                .iter()
                .flat_map(|card| {
                    card.asks
                        .iter()
                        .map(|ask| (card.id.clone(), ask.call_id().to_owned()))
                })
                .collect();
            let interrupted_now = cards
                .iter()
                .filter(|card| card.unfinished.is_some())
                .map(|card| card.id.clone())
                .collect();
            if let Input::Decide {
                session_id,
                call_id: Some(call_id),
                ..
            } = &input
            {
                last = Some((session_id.clone(), call_id.clone()));
            }
            let decided_in_front = matches!(
                &input,
                Input::Decide { session_id, .. } if Some(session_id) == front.as_ref()
            );
            let effects = pit.feed(input);
            let held = pit
                .cockpit
                .hold
                .as_ref()
                .is_some_and(|hold| hold.label == marker(number));
            let cancelled = (decided_in_front && held).then(|| {
                let mut after = pit.cockpit.clone();
                let effects = after.step(
                    Input::Cancel,
                    &pit.desk.board.by_number(),
                    pit.busy,
                    pit.now(),
                );
                (after.front, sends(&effects), after.hold.is_some())
            });
            log.push(Happened::Fed(Fed {
                by,
                busy: pit.busy,
                now: pit.now,
                before,
                after: pit.cockpit.front.clone(),
                before_exists,
                sent: sends(&effects),
                standing,
                interrupted: interrupted_now,
                cancelled,
            }));
        }
        log
    }

    fn fed(log: &[Happened]) -> impl Iterator<Item = &Fed> {
        log.iter().filter_map(|happened| match happened {
            Happened::Fed(fed) => Some(fed),
            Happened::Session(_) => None,
        })
    }

    proptest! {
        #![proptest_config(ProptestConfig {
            // A failure is written in the test's own output, never in a file
            // beside the source.
            failure_persistence: None,
            ..ProptestConfig::default()
        })]

        #[test]
        fn never_two_sends_for_one_decision(ops in ops()) {
            let log = run(&ops);
            // Each decision made carries its own words: they go out once at most.
            let mut decisions = BTreeSet::new();
            // When each standing request was last answered from here.
            let mut answered: BTreeMap<(String, String), i64> = BTreeMap::new();
            for happened in &log {
                let fed = match happened {
                    Happened::Fed(fed) => fed,
                    // Whatever the session did, its requests may be new ones.
                    Happened::Session(id) => {
                        answered.retain(|(session, _), _| session != id);
                        continue;
                    }
                };
                for command in &fed.sent {
                    match command {
                        CodeCommand::Answer {
                            session_id,
                            call_id,
                            answer: CodeAnswer::Instead(words),
                        } => {
                            prop_assert!(decisions.insert(words.clone()), "{words} was sent twice");
                            let request = (session_id.clone(), call_id.clone());
                            if let Some(at) = answered.insert(request, fed.now) {
                                prop_assert!(
                                    fed.now - at >= SETTLE_MS,
                                    "{session_id} {call_id} was answered twice, {} ms apart",
                                    fed.now - at
                                );
                            }
                        }
                        CodeCommand::GitCommit { message, .. } => {
                            prop_assert!(decisions.insert(message.clone()), "{message} was sent twice");
                        }
                        // It carries no words of its own: one interruption
                        // is carried on once.
                        CodeCommand::CarryOn { session_id } => {
                            let request = (session_id.clone(), "carry on".to_owned());
                            if let Some(at) = answered.insert(request, fed.now) {
                                prop_assert!(
                                    fed.now - at >= SETTLE_MS,
                                    "{session_id} was carried on twice, {} ms apart",
                                    fed.now - at
                                );
                            }
                        }
                        other => prop_assert!(
                            matches!(other, CodeCommand::Seen { .. }),
                            "nothing else is ever sent: {other:?}"
                        ),
                    }
                }
            }
        }

        #[test]
        fn front_changes_only_on_an_owner_input_or_from_clear(ops in ops()) {
            let log = run(&ops);
            for fed in fed(&log) {
                if fed.before == fed.after || fed.by == By::Person {
                    continue;
                }
                // It moved by itself: only from a clear screen, or from a
                // session that is gone, and never under someone who is busy.
                prop_assert!(
                    fed.before.is_none() || !fed.before_exists,
                    "{:?} was replaced by {:?}",
                    fed.before,
                    fed.after
                );
                if fed.after.is_some() {
                    prop_assert!(!fed.busy.any(), "{fed:?}");
                }
            }
        }

        #[test]
        fn cancel_after_decide_restores_front(ops in ops()) {
            let log = run(&ops);
            for fed in fed(&log) {
                if let Some((front, sent, held)) = &fed.cancelled {
                    prop_assert_eq!(front, &fed.before, "back where the decision was made");
                    prop_assert!(sent.is_empty(), "cancel sent {sent:?}");
                    prop_assert!(!held, "the hold is gone");
                }
            }
        }

        #[test]
        fn nothing_is_sent_for_an_ask_that_is_gone(ops in ops()) {
            let log = run(&ops);
            for fed in fed(&log) {
                for command in &fed.sent {
                    if let CodeCommand::Answer { session_id, call_id, .. } = command {
                        prop_assert!(
                            fed.standing.contains(&(session_id.clone(), call_id.clone())),
                            "{session_id} {call_id} was answered, and no such request stood"
                        );
                    }
                    if let CodeCommand::CarryOn { session_id } = command {
                        prop_assert!(
                            fed.interrupted.contains(session_id),
                            "{session_id} was carried on, and it was not interrupted"
                        );
                    }
                }
            }
        }
    }
}
