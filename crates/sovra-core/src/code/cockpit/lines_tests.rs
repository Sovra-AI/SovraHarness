use super::super::tests::{asks, desk, finishes};
use super::super::{Busy, EditedFile, Input, Origin, copy_line, more_words, steps_words};
use super::*;
use crate::code::board::tests::{Desk, started};
use crate::code::{CodeAnswer, CodeCommand};

/// **Allow once** for the step `1` of `id`, whose name is `name`.
fn allow(id: &str, name: &str) -> Input {
    Input::Decide {
        session_id: id.into(),
        call_id: Some("1".into()),
        commands: vec![CodeCommand::Answer {
            session_id: id.into(),
            call_id: "1".into(),
            answer: CodeAnswer::Allow,
        }],
        label: format!("Allow once for {name}"),
        draft: None,
        origin: Origin::Card,
        stay: false,
    }
}

fn feed(cockpit: &mut Cockpit, desk: &Desk, input: Input, now: i64) {
    let cards = desk.board.by_number();
    cockpit.step(input, &cards, Busy::default(), Timestamp(now));
}

/// Three sessions at work, `waiting` of them asking, the first in front.
fn pit(waiting: &[&str]) -> (Desk, Cockpit) {
    let mut desk = desk(3);
    for id in ["a", "b", "c"] {
        desk.see(&started(id));
    }
    for id in waiting {
        asks(&mut desk, id, "1");
    }
    let mut cockpit = Cockpit::default();
    feed(&mut cockpit, &desk, Input::Head, 0);
    (desk, cockpit)
}

#[test]
fn the_hold_line_counts_down_and_says_where_the_screen_went() {
    let (desk, mut cockpit) = pit(&["a", "b"]);
    assert_eq!(
        hold_line(&cockpit, &desk.board.by_number(), Timestamp(0)),
        None
    );
    feed(&mut cockpit, &desk, allow("a", "#1 Sovra"), 10_000);
    let cards = desk.board.by_number();
    assert_eq!(
        hold_line(&cockpit, &cards, Timestamp(10_000)).as_deref(),
        Some("Allow once for #1 Sovra · sends in 5 s. Now showing #2 Sovra.")
    );
    assert_eq!(
        hold_line(&cockpit, &cards, Timestamp(11_200)).as_deref(),
        Some("Allow once for #1 Sovra · sends in 4 s. Now showing #2 Sovra.")
    );
}

#[test]
fn the_hold_line_says_when_nothing_else_needs_the_person() {
    let (desk, mut cockpit) = pit(&["a"]);
    feed(&mut cockpit, &desk, allow("a", "#1 Sovra"), 10_000);
    assert_eq!(
        hold_line(&cockpit, &desk.board.by_number(), Timestamp(10_000)).as_deref(),
        Some("Allow once for #1 Sovra · sends in 5 s. Nothing else needs you.")
    );
}

#[test]
fn the_hold_line_does_not_say_nothing_waits_above_all_sessions_that_wait() {
    let (desk, mut cockpit) = pit(&["a", "b"]);
    feed(&mut cockpit, &desk, allow("a", "#1 Sovra"), 10_000);
    // All sessions, while the answer is still held and `b` still waits.
    feed(&mut cockpit, &desk, Input::Show(None), 11_000);
    let cards = desk.board.by_number();
    assert!(cockpit.hold.is_some(), "looking at the list sends nothing");
    assert_eq!(cockpit.queue(&cards).len(), 1);
    assert_eq!(
        hold_line(&cockpit, &cards, Timestamp(11_000)).as_deref(),
        Some("Allow once for #1 Sovra · sends in 4 s. Showing all sessions.")
    );
}

#[test]
fn the_hold_line_says_another_request_only_when_there_is_one() {
    // Back on the session that was answered: it asked nothing else.
    let (desk, mut cockpit) = pit(&["a", "b"]);
    feed(&mut cockpit, &desk, allow("a", "#1 Sovra"), 10_000);
    feed(
        &mut cockpit,
        &desk,
        Input::Show(Some(Item::Session("a".into()))),
        11_000,
    );
    assert_eq!(
        hold_line(&cockpit, &desk.board.by_number(), Timestamp(11_000)).as_deref(),
        Some("Allow once for #1 Sovra · sends in 4 s.")
    );

    // With a second request of its own, it is said.
    let (mut desk, mut cockpit) = pit(&["a", "b"]);
    asks(&mut desk, "a", "2");
    feed(&mut cockpit, &desk, allow("a", "#1 Sovra"), 10_000);
    assert_eq!(cockpit.front, Some(Item::Session("a".into())));
    assert_eq!(
        hold_line(&cockpit, &desk.board.by_number(), Timestamp(10_000)).as_deref(),
        Some("Allow once for #1 Sovra · sends in 5 s. #1 Sovra has another request.")
    );
}

#[test]
fn the_sent_line_says_sent_only_for_what_was_held() {
    let (desk, mut cockpit) = pit(&["a", "b"]);
    assert_eq!(cockpit.sent_words(), None);
    feed(&mut cockpit, &desk, allow("a", "#1 Sovra"), 10_000);
    feed(&mut cockpit, &desk, Input::SendNow, 11_000);
    let cards = desk.board.by_number();
    assert_eq!(
        cockpit.sent_words().as_deref(),
        Some("Sent: Allow once for #1 Sovra.")
    );
    assert_eq!(back_label(&cockpit, &cards).as_deref(), Some("Back to #1"));

    // Something done at once is said as itself.
    feed(
        &mut cockpit,
        &desk,
        Input::Done {
            session_id: "b".into(),
            call_id: None,
            label: "Left #2 Sovra for now".into(),
            commands: vec![CodeCommand::Seen {
                session_id: "b".into(),
            }],
            origin: Origin::Card,
        },
        20_000,
    );
    assert_eq!(
        cockpit.sent_words().as_deref(),
        Some("Left #2 Sovra for now.")
    );
    assert_eq!(back_label(&cockpit, &cards).as_deref(), Some("Back to #2"));

    // With its session in front again there is nowhere to go back to.
    feed(
        &mut cockpit,
        &desk,
        Input::Show(Some(Item::Session("b".into()))),
        30_000,
    );
    assert_eq!(back_label(&cockpit, &cards), None);
    cockpit.dismiss_sent();
    assert_eq!(cockpit.sent_words(), None);
}

#[test]
fn the_arrival_line_says_its_place_in_line() {
    let (mut desk, mut cockpit) = pit(&["a", "b"]);
    finishes(&mut desk, "c");
    feed(&mut cockpit, &desk, Input::Changed, 5_000);
    assert_eq!(
        arrival_line(&cockpit, &desk.board.by_number()).as_deref(),
        Some("#3 Sovra finished. Nothing here moves. It is 3 of 3 in line.")
    );
    feed(&mut cockpit, &desk, Input::DismissArrival, 6_000);
    assert_eq!(arrival_line(&cockpit, &desk.board.by_number()), None);
}

#[test]
fn calm_says_all_clear_all_sessions_or_no_sessions() {
    let none = calm(&[], &[]);
    assert_eq!(
        (none.kind, none.heading),
        (CalmKind::NoSessions, "No sessions yet")
    );
    // The box under the line is how the first session starts.
    assert_eq!(none.line, "Say what you want done below.");

    let (mut desk, cockpit) = pit(&[]);
    finishes(&mut desk, "c");
    desk.see(&crate::code::CodeEvent::Seen {
        session_id: "c".into(),
    });
    let cards = desk.board.by_number();
    let clear = calm(&cards, &cockpit.queue(&cards));
    assert_eq!(clear.kind, CalmKind::AllClear);
    assert_eq!(clear.heading, "Nothing needs you");
    assert_eq!(
        clear.line,
        "2 working, 1 idle. This screen changes the moment one of them asks."
    );

    let (desk, cockpit) = pit(&["a", "b"]);
    let cards = desk.board.by_number();
    let all = calm(&cards, &cockpit.queue(&cards));
    assert_eq!(
        (all.kind, all.heading, all.line.as_str()),
        (CalmKind::AllSessions, "All sessions", "2 waiting on you.")
    );
}

#[test]
fn a_file_is_read_as_its_folders_and_its_name() {
    let file = |path: &str, counts: Option<(usize, usize)>| EditedFile {
        path: path.into(),
        added: counts.map(|counts| counts.0),
        removed: counts.map(|counts| counts.1),
        pending: counts.is_some(),
        why: counts.map(|_| "This step changes it"),
    };
    let counted = file("src/shop/cart.ts", Some((12, 3)));
    assert_eq!(counted.parts(), ("src/shop/", "cart.ts"));
    assert_eq!(counted.counts().as_deref(), Some("+12 −3"));
    assert_eq!(
        counted.says(),
        "src/shop/cart.ts: 12 added, 3 removed. This step changes it"
    );
    let plain = file("README.md", None);
    assert_eq!(plain.parts(), ("", "README.md"));
    assert_eq!(plain.counts(), None);
    assert_eq!(plain.says(), "README.md");
    assert_eq!(more_words(0), None);
    assert_eq!(more_words(12).as_deref(), Some("and 12 more"));
}

#[test]
fn a_session_in_the_project_folder_has_no_line_about_a_copy() {
    let (desk, _) = pit(&[]);
    let card = desk.board.get("a").unwrap();
    assert_eq!(copy_line(card), None);
}

#[test]
fn a_copy_is_said_in_the_words_of_the_sessions_page() {
    use super::super::files::{COPY_AT_WORK, COPY_IN, COPY_WAITS};
    let (mut desk, _) = pit(&[]);
    finishes(&mut desk, "c");
    let copy = |id: &str| {
        let mut card = desk.board.get(id).unwrap().clone();
        card.own_copy = true;
        card.to_bring_in = true;
        card.files.insert("menu.html".into());
        card
    };
    // Still at work: nothing can be brought in yet, whatever the flag says.
    let at_work = copy("a");
    assert!(!at_work.waits_to_be_brought_in());
    assert_eq!(copy_line(&at_work), Some(COPY_AT_WORK));
    // Finished: the sentence the Sessions page says beside Bring into project.
    let mut done = copy("c");
    assert!(done.waits_to_be_brought_in());
    assert_eq!(copy_line(&done), Some(COPY_WAITS));
    done.to_bring_in = false;
    assert_eq!(copy_line(&done), Some(COPY_IN));
}

#[test]
fn steps_are_said_in_one_line() {
    assert_eq!(
        steps_words(11, "Done: Ran npm test", 0),
        "Took 11 steps · last: Ran npm test"
    );
    assert_eq!(
        steps_words(3, "Didn't work: npm test (exit 1)", 2),
        "Took 3 steps · last: Didn't work: npm test (exit 1) · 2 failed"
    );
    // One step reads in the same shape as several.
    assert_eq!(
        steps_words(1, "Done: Ran a command (exit 0)", 0),
        "Took 1 step · last: Ran a command (exit 0)"
    );
    assert_eq!(
        super::super::steps_so_far(1, "Done: Ran a command (exit 0)", 0),
        "1 step so far · last: Ran a command (exit 0)"
    );
}

#[test]
fn the_hold_line_has_the_decision_first_and_the_rest_after() {
    let (desk, mut cockpit) = pit(&["a", "b"]);
    feed(&mut cockpit, &desk, allow("a", "#1 Sovra"), 10_000);
    let cards = desk.board.by_number();
    let parts = hold_parts(&cockpit, &cards, Timestamp(11_200)).unwrap();
    assert_eq!(parts.lead, "Allow once for #1 Sovra");
    assert_eq!(parts.rest, "· sends in 4 s. Now showing #2 Sovra.");
    // The same words as the one line, which is what is read aloud.
    assert_eq!(
        Some(parts.joined()),
        hold_line(&cockpit, &cards, Timestamp(11_200))
    );
    assert_eq!(sent_parts(&cockpit), None);

    // Sent: all of it is what was done.
    feed(&mut cockpit, &desk, Input::Tick, 15_000);
    let sent = sent_parts(&cockpit).unwrap();
    assert_eq!(sent.lead, "Sent: Allow once for #1 Sovra.");
    assert_eq!(sent.rest, "");
    assert_eq!(Some(sent.joined()), cockpit.sent_words());
    assert_eq!(hold_parts(&cockpit, &cards, Timestamp(15_000)), None);
}

#[test]
fn the_arrival_line_has_what_arrived_first() {
    let (mut desk, mut cockpit) = pit(&["a", "b"]);
    finishes(&mut desk, "c");
    feed(&mut cockpit, &desk, Input::Changed, 5_000);
    let cards = desk.board.by_number();
    let parts = arrival_parts(&cockpit, &cards).unwrap();
    assert_eq!(parts.lead, "#3 Sovra finished.");
    assert_eq!(parts.rest, "Nothing here moves. It is 3 of 3 in line.");
    assert_eq!(Some(parts.joined()), arrival_line(&cockpit, &cards));
}

#[test]
fn next_up_is_the_first_that_waits_and_is_not_in_front() {
    let (desk, mut cockpit) = pit(&["a", "b"]);
    let minute = 60_000;
    let cards = desk.board.by_number();
    // Two minutes after b began to wait, the line says so.
    let since = desk
        .board
        .get("b")
        .unwrap()
        .waiting_since()
        .unwrap()
        .millis();
    let next = next_up(&cockpit, &cards, &|_| None, Timestamp(since + 2 * minute)).unwrap();
    assert_eq!(
        next,
        NextUp::Session {
            item: super::super::tests::item("b"),
            name: "#2 Sovra".into(),
            model: None,
            doing: "Asks to run 1".into(),
            minutes: Some(2),
        }
    );
    assert_eq!(next.words(), "Asks to run 1 · waiting 2 min");
    // Under a minute no waiting time is said.
    let soon = next_up(
        &cockpit,
        &cards,
        &|_| Some(" Sonnet ".to_owned()),
        Timestamp(since + 1_000),
    )
    .unwrap();
    assert_eq!(soon.words(), "Asks to run 1");
    // What it runs on follows its name when that is known, and only then.
    assert_eq!(soon.who().as_deref(), Some("#2 Sovra · Sonnet"));
    assert_eq!(next.who().as_deref(), Some("#2 Sovra"));

    // With b in front, the next is a: the one in front is never its own next.
    feed(
        &mut cockpit,
        &desk,
        Input::Show(Some(super::super::tests::item("b"))),
        1_000,
    );
    let cards = desk.board.by_number();
    assert!(matches!(
        next_up(&cockpit, &cards, &|_| None, Timestamp(1_000)),
        Some(NextUp::Session { name, .. }) if name == "#1 Sovra"
    ));

    // Finished work is next too once nothing else waits, and is never timed:
    // it is kept from nothing.
    let (mut desk, mut cockpit) = pit(&["a"]);
    finishes(&mut desk, "c");
    feed(&mut cockpit, &desk, Input::Changed, 2_000);
    let cards = desk.board.by_number();
    assert_eq!(
        next_up(&cockpit, &cards, &|_| None, Timestamp(90 * minute)),
        Some(NextUp::Session {
            item: super::super::tests::item("c"),
            name: "#3 Sovra".into(),
            model: None,
            doing: "Finished".into(),
            minutes: None,
        })
    );
}

#[test]
fn next_up_says_when_nothing_else_needs_the_person() {
    let (desk, cockpit) = pit(&["a"]);
    let cards = desk.board.by_number();
    let next = next_up(&cockpit, &cards, &|_| None, Timestamp(0)).unwrap();
    assert_eq!(next, NextUp::Nothing);
    assert_eq!(next.who(), None);
    assert_eq!(next.words(), "After this, nothing else needs you.");
    // With no session in front the screen lists them all: no line.
    let mut calm = cockpit;
    feed(&mut calm, &desk, Input::Show(None), 1_000);
    assert_eq!(next_up(&calm, &cards, &|_| None, Timestamp(1_000)), None);
}

/// "After this" is only true of a session that itself waits.
#[test]
fn nothing_is_next_in_front_of_a_session_that_does_not_wait() {
    // Nobody waits, and the person looks at a session that asks nothing.
    let (desk, mut cockpit) = pit(&[]);
    feed(
        &mut cockpit,
        &desk,
        Input::Show(Some(super::super::tests::item("a"))),
        1_000,
    );
    let cards = desk.board.by_number();
    assert_eq!(cockpit.front, Some(super::super::tests::item("a")));
    assert_eq!(cockpit.queue(&cards), []);
    assert_eq!(next_up(&cockpit, &cards, &|_| None, Timestamp(1_000)), None);

    // With someone else waiting, that one is still named from there.
    let (desk, mut cockpit) = pit(&["b"]);
    feed(
        &mut cockpit,
        &desk,
        Input::Show(Some(super::super::tests::item("a"))),
        1_000,
    );
    let cards = desk.board.by_number();
    assert!(matches!(
        next_up(&cockpit, &cards, &|_| None, Timestamp(1_000)),
        Some(NextUp::Session { name, .. }) if name == "#2 Sovra"
    ));
}

#[test]
fn the_idle_note_names_the_program_and_where_it_works() {
    assert_eq!(
        idle_note("Claude", "checkout-validation"),
        "Write below to give Claude something to do in checkout-validation."
    );
    assert_eq!(
        idle_note("Sovra", PROJECT_FOLDER),
        "Write below to give Sovra something to do in the project folder."
    );
}
