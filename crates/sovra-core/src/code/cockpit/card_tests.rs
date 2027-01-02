//! How the card of a step that waits leads into it, and that the seat and the
//! card say one verb once.

use super::super::tests::desk;
use super::super::{Busy, Cockpit, Input, Need, Origin, doing, queue};
use super::*;
use crate::Timestamp;
use crate::code::board::tests::{Desk, call, started};
use crate::code::question::QuestionPrompt;
use crate::code::{CallKind, CallState, CodeCall, CodeEvent, Request};

/// The room a chip has, as the page gives it.
const CHIP: usize = 80;

fn step(id: &str, summary: &str, request: Option<&str>) -> CodeEvent {
    CodeEvent::Call {
        session_id: id.into(),
        call: CodeCall {
            request: request.map(Request::new),
            call_id: "1".into(),
            kind: CallKind::Command,
            summary: summary.into(),
            state: CallState::Asking,
            note: None,
            output: String::new(),
            change: None,
            more_changes: Vec::new(),
        },
    }
}

/// The card's lead and the seat's line for a session that asks `summary`.
fn asked(summary: &str, request: Option<&str>) -> (Wants, String) {
    let mut desk = desk(1);
    desk.see(&started("a"));
    desk.see(&step("a", summary, request));
    let card = desk.board.get("a").expect("the session is on the board");
    let ask = card.asks.first().expect("it asks");
    (wants(ask, CHIP), doing(card, Some(Need::Request)))
}

fn lead(label: &str, chip: Option<&str>) -> Wants {
    Wants {
        label: label.to_owned(),
        chip: chip.map(str::to_owned),
    }
}

#[test]
fn the_verb_is_said_once_on_the_card_and_once_on_the_seat() {
    let (card, seat) = asked("Run touch look-claude.txt", None);
    assert_eq!(card, lead("Wants to run", Some("touch look-claude.txt")));
    assert_eq!(seat, "Asks to run touch look-claude.txt");
    assert!(!seat.contains("run Run"), "{seat}");
}

#[test]
fn every_verb_sovra_writes_leads_its_own_chip() {
    for (summary, label, chip) in [
        ("Read src/cart.ts", "Wants to read", "src/cart.ts"),
        ("Edit src/cart.ts", "Wants to edit", "src/cart.ts"),
        ("Write notes.md", "Wants to write", "notes.md"),
        ("Patch 2 files", "Wants to patch", "2 files"),
        ("List src", "Wants to list", "src"),
        ("Find *.rs", "Wants to find", "*.rs"),
        (
            "Search the web for rust",
            "Wants to search",
            "the web for rust",
        ),
        (
            "Fetch https://example.com",
            "Wants to fetch",
            "https://example.com",
        ),
        ("Load the review skill", "Wants to load", "the review skill"),
        ("Update todos (3)", "Wants to update", "todos (3)"),
    ] {
        let (card, seat) = asked(summary, None);
        assert_eq!(card, lead(label, Some(chip)), "{summary}");
        // The seat says the same verb, once, before the same words.
        let verb = label.trim_start_matches("Wants to ");
        assert_eq!(seat, format!("Asks to {verb} {chip}"), "{summary}");
    }
}

#[test]
fn a_request_in_another_wording_is_kept_whole() {
    // Another program's own words are never bent into Sovra's sentence.
    let (card, seat) = asked("bash: npm test", None);
    assert_eq!(card, lead(WANTS_TO_RUN, Some("bash: npm test")));
    assert_eq!(seat, "Asks: bash: npm test");
    // A word that only starts like a verb is not a verb, and a verb alone
    // names nothing to leave bare.
    for whole in ["Runner.cleanup()", "Run"] {
        assert_eq!(asked(whole, None).0, lead(WANTS_TO_RUN, Some(whole)));
    }
}

#[test]
fn a_request_that_needs_room_is_shown_whole_with_no_chip() {
    // Several lines: where it runs is part of what is allowed.
    let whole = "In the folder api.\n\nRun npm test";
    assert_eq!(
        asked("Run npm test", Some(whole)).0,
        lead(WANTS_TO_RUN, None)
    );
    // Longer than a chip.
    let long = format!("Run {}", "x".repeat(CHIP));
    assert_eq!(asked(&long, None).0, lead(WANTS_TO_RUN, None));
    // One that just fits is a chip, counted with its verb.
    let fits = format!("Run {}", "x".repeat(CHIP - 4));
    assert_eq!(
        asked(&fits, None).0,
        lead("Wants to run", Some(&"x".repeat(CHIP - 4)))
    );
}

#[test]
fn a_step_that_changes_files_wants_to_change() {
    let mut desk = desk(1);
    desk.see(&started("a"));
    desk.see(&call("a", "1", CallState::Asking, Some("src/a.rs")));
    let card = desk.board.get("a").expect("the session is on the board");
    let ask = card.asks.first().expect("it asks");
    assert_eq!(wants(ask, CHIP), lead(WANTS_TO_CHANGE, None));
}

#[test]
fn a_question_has_no_chip() {
    let ask = AgentAsk::Question {
        call_id: "q".into(),
        questions: vec![QuestionPrompt {
            question: "Run the slow tests too?".into(),
            header: "Pick".into(),
            options: Vec::new(),
            multiple: false,
        }],
    };
    // Its first word is not a verb of a step: nothing is cut from it.
    assert_eq!(wants(&ask, CHIP), lead(ASKS, None));
}

/// While an answer is held the session is out of what waits, and its seat
/// still says what it asked as something asked.
#[test]
fn a_seat_keeps_its_lead_while_its_answer_is_held() {
    let mut desk: Desk = desk(2);
    desk.see(&started("a"));
    desk.see(&step("a", "Run touch look-claude.txt", None));
    let mut cockpit = Cockpit::default();
    let feed = |cockpit: &mut Cockpit, desk: &Desk, input: Input, now: i64| {
        cockpit.step(
            input,
            &desk.board.by_number(),
            Busy::default(),
            Timestamp(now),
        );
    };
    feed(&mut cockpit, &desk, Input::Head, 0);
    feed(
        &mut cockpit,
        &desk,
        Input::Decide {
            session_id: "a".into(),
            call_id: Some("1".into()),
            commands: Vec::new(),
            label: "Allow once for #1 Sovra".into(),
            draft: None,
            origin: Origin::Card,
            stay: false,
        },
        1_000,
    );
    let cards = desk.board.by_number();
    assert!(cockpit.hold.is_some(), "the answer is held");
    assert_eq!(cockpit.queue(&cards), [], "it is out of what waits");
    let card = desk.board.get("a").expect("the session is on the board");
    assert!(
        queue(&cards, &[])
            .iter()
            .any(|waiting| waiting.need == Need::Request)
    );
    assert_eq!(doing(card, None), "Asks to run touch look-claude.txt");
}
