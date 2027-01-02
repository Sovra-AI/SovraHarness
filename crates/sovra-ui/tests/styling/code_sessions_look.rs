//! The Sessions panes and a private session in the look of the chosen drawing:
//! a reply under its round mark and name, the person's own words as a bubble
//! at the far side, a run of steps as one line that opens, and the message
//! box as one glass pill. Each is checked at the smallest window, a wide one
//! and at 200% text.

use super::*;

/// A reply from the session, as it streams in.
fn writes(desk: &Desk, id: &str, text: &str, cx: &mut TestAppContext) {
    desk.deliver(
        CodeEvent::Delta {
            session_id: id.into(),
            thinking: false,
            text: text.into(),
        },
        cx,
    );
}

/// Opens the pane of `id` where the panes are folded into a list.
fn unfold(window: &mut gpui_kit::Window, id: &str, cx: &mut gpui_kit::App) {
    let row = format!("code-agent-row-{id}");
    if window.try_find(row.clone()).is_some() {
        reveal(window, "code-agents", row.clone(), cx);
        window.click(row, cx);
        window.render_frame(cx);
    }
}

/// The first of the numbered elements `{stem}-{n}{end}` that is drawn: a row of
/// a pane is named after its place in the conversation.
fn numbered_part(window: &gpui_kit::Window, stem: &str, end: &str) -> Option<String> {
    (0..8)
        .map(|n| format!("{stem}-{n}{end}"))
        .find(|id| window.try_find(id.clone()).is_some())
}

#[gpui_kit::test]
fn a_reply_stands_under_its_mark_and_name_and_a_narrow_pane_loses_no_width_to_them(
    cx: &mut TestAppContext,
) {
    for mode in [ThemeMode::Light, ThemeMode::Dark] {
        // Several side by side: the small mark stands in the line of the name.
        let desk = five(cx, SIZES[2]);
        cx.update(|cx| Theme::change(mode, None, cx));
        writes(&desk, "three", "The styles are tidy.", cx);
        desk.drain();
        desk.draw(cx, |window, cx| {
            show_panes(window, cx);
            let rem = window.rem_size();
            let tail = window.find("code-agent-tail-three").bounds();
            let name = window.find_by_label("#3 Grok · Tidy the styles").bounds();
            let indent = name.left() - tail.left();
            assert!(
                indent > rem * 1.5 && indent < rem * 2.,
                "the 20 mark and its gap stand before the name: {indent:?}"
            );
            assert!(
                name.right() <= tail.right() + px(1.),
                "the name stays in its pane: {name:?} vs {tail:?}"
            );
        });

        // One session alone: the drawing's column, with the mark hanging beside
        // the words.
        let desk = desk_with(
            cx,
            SIZES[2],
            &[numbered(1, "one", "Tidy the styles", Some("grok"))],
        );
        cx.update(|cx| Theme::change(mode, None, cx));
        writes(&desk, "one", "The styles are tidy.", cx);
        desk.drain();
        desk.draw(cx, |window, cx| {
            show_panes(window, cx);
            let rem = window.rem_size();
            let card = window.find(pane("one")).bounds();
            assert!(
                (card.size.width - rem * 53.75).abs() < px(1.5),
                "a single pane is the 860 column: {card:?}"
            );
            let tail = window.find("code-agent-tail-one").bounds();
            let name = window.find_by_label("#1 Grok · Tidy the styles").bounds();
            let indent = name.left() - tail.left();
            assert!(
                indent > rem * 2.25 && indent < rem * 2.75,
                "the 28 mark hangs before the name: {indent:?}"
            );
        });
    }
}

#[gpui_kit::test]
fn what_the_person_told_a_session_is_a_bubble_at_the_far_side_at_every_size(
    cx: &mut TestAppContext,
) {
    let told = "Please check every page of the shop on a phone and on a wide screen, \
                and tell me which of them still scroll sideways.";
    for at in SIZES {
        let desk = five(cx, at);
        desk.deliver(
            CodeEvent::ConversationRestored {
                session_id: "two".into(),
                transcript: CodeTranscript {
                    entries: vec![CodeEntry::Prompt(told.into())],
                    ..CodeTranscript::default()
                },
            },
            cx,
        );
        desk.drain();
        desk.draw(cx, |window, cx| {
            show_panes(window, cx);
            unfold(window, "two", cx);
            let rem = window.rem_size();
            let tail = window.find("code-agent-tail-two").bounds();
            let bubble = numbered_part(window, "code-agent-own-two", "-bubble")
                .unwrap_or_else(|| panic!("the message is a bubble at {at:?}"));
            let bubble = window.find(bubble).bounds();
            assert!(
                bubble.size.width <= tail.size.width * 0.85 + px(1.),
                "the bubble leaves some of a narrow pane free at {at:?}: {bubble:?} in {tail:?}"
            );
            assert!(
                bubble.size.width <= rem * 35. + px(1.),
                "and is never wider than a message is read at {at:?}: {bubble:?}"
            );
            assert!(
                bubble.left() > tail.left() && bubble.right() <= tail.right() + px(1.),
                "it stands at the far side at {at:?}: {bubble:?} in {tail:?}"
            );
            // Who it was for is said in words over it, not by its side alone.
            assert!(
                window
                    .try_find_by_label("You to #2 Write the tests")
                    .is_some(),
                "at {at:?}"
            );
        });
    }
}

#[gpui_kit::test]
fn a_run_of_steps_is_one_line_that_opens_where_the_reader_is(cx: &mut TestAppContext) {
    let desk = five(cx, SIZES[1]);
    let mut done = step("c1", "Run the tests: cargo test");
    done.state = CallState::Done;
    let mut entries = vec![
        CodeEntry::Prompt("request first".into()),
        CodeEntry::Call(done),
    ];
    entries.extend((0..30).map(|n| CodeEntry::Prompt(format!("request {n}"))));
    desk.deliver(
        CodeEvent::ConversationRestored {
            session_id: "two".into(),
            transcript: CodeTranscript {
                entries,
                ..CodeTranscript::default()
            },
        },
        cx,
    );
    desk.drain();
    // The reader goes up to the start, where the steps are.
    let (fold, before) = desk.draw(cx, |window, cx| {
        show_panes(window, cx);
        window.scroll(
            "code-agent-tail-two",
            gpui_kit::ScrollDelta::Pixels(point(px(0.), px(20_000.))),
            cx,
        );
        window.render_frame(cx);
        let fold = numbered_part(window, "code-agent-steps-two", "")
            .expect("the finished step is one line that opens");
        let says = window
            .find(fold.clone())
            .label()
            .unwrap_or_default()
            .to_owned();
        assert!(
            says.starts_with("Took 1 step") && says.ends_with("Show the steps"),
            "the line says what it folds and what a press does: {says}"
        );
        assert!(
            numbered_part(window, "code-agent-steps-open-two", "").is_none(),
            "a finished run is folded"
        );
        let top = window.find(fold.clone()).bounds().top();
        (fold, top)
    });
    desk.draw(cx, |window, cx| {
        window.click(fold.clone(), cx);
        window.render_frame(cx);
        window.render_frame(cx);
        assert!(
            numbered_part(window, "code-agent-steps-open-two", "").is_some(),
            "the steps are shown under their line"
        );
        let says = window
            .find(fold.clone())
            .label()
            .unwrap_or_default()
            .to_owned();
        assert!(says.ends_with("Hide the steps"), "{says}");
        let after = window.find(fold.clone()).bounds().top();
        assert!(
            (after - before).abs() < px(1.),
            "opening it does not move the reader: {before:?} then {after:?}"
        );
    });
}

#[gpui_kit::test]
fn a_panes_message_box_is_the_pill_with_room_to_type_at_every_size(cx: &mut TestAppContext) {
    for at in SIZES {
        for mode in [ThemeMode::Light, ThemeMode::Dark] {
            let desk = five(cx, at);
            cx.update(|cx| Theme::change(mode, None, cx));
            desk.draw(cx, |window, cx| {
                show_panes(window, cx);
                unfold(window, "one", cx);
                reveal(window, "code-agents", "code-agent-send-one", cx);
                let rem = window.rem_size();
                let card = window.find(pane("one")).bounds();
                let pill = window.find("code-agent-box-one").bounds();
                let chip = window.find("code-agent-to-one").bounds();
                let field = window.find("code-agent-draft-one").bounds();
                let send = window.find("code-agent-send-one").bounds();
                assert!(
                    pill.left() >= card.left() && pill.right() <= card.right() + px(1.),
                    "the pill is in its pane at {at:?}: {pill:?} in {card:?}"
                );
                for (name, part) in [("chip", chip), ("field", field), ("arrow", send)] {
                    assert!(
                        part.left() >= pill.left() - px(1.)
                            && part.right() <= pill.right() + px(1.)
                            && part.top() >= pill.top() - px(1.)
                            && part.bottom() <= pill.bottom() + px(1.),
                        "the {name} is inside the pill at {at:?}: {part:?} in {pill:?}"
                    );
                }
                assert!(
                    field.size.width >= rem * 5.,
                    "there is room to type beside or under the chip at {at:?}: {field:?}"
                );
                assert!(
                    (send.size.width - send.size.height).abs() < px(1.),
                    "the arrow is round at {at:?}: {send:?}"
                );
                // Among several panes the chip says the number alone.
                if window.try_find(pane("two")).is_some() {
                    assert_eq!(
                        window.find("code-agent-to-one").label(),
                        Some("To #1"),
                        "at {at:?}"
                    );
                } else {
                    assert_eq!(
                        window.find("code-agent-to-one").label(),
                        Some("To #1 Fix the login page"),
                        "at {at:?}"
                    );
                }
            });
        }
    }
}

#[gpui_kit::test]
fn a_message_that_waits_is_a_dashed_bubble_that_says_so(cx: &mut TestAppContext) {
    let desk = five(cx, SIZES[2]);
    desk.starts("two", cx);
    desk.deliver(
        CodeEvent::Inbox {
            session_id: "two".into(),
            messages: vec![QueuedMessage {
                id: 7,
                text: "Use the staging server".into(),
                delivery: Delivery::Steer,
            }],
        },
        cx,
    );
    desk.drain();
    desk.draw(cx, |window, cx| {
        show_panes(window, cx);
        let tail = window.find("code-agent-tail-two").bounds();
        let bubble = window.find("code-agent-queued-two-7-bubble").bounds();
        assert!(
            bubble.right() <= tail.right() + px(1.) && bubble.left() > tail.left(),
            "it stands at the far side: {bubble:?} in {tail:?}"
        );
        assert_eq!(
            window.find("code-agent-queued-two-7-caption").label(),
            Some("Waiting: it reads this when it finishes"),
            "the words say it waits, not the edge alone"
        );
        // The count under the box is still there.
        assert_eq!(
            window.find("code-agent-waiting-two").label(),
            Some("1 message is waiting for it.")
        );
    });
}

#[gpui_kit::test]
fn a_private_session_reads_as_a_chat_in_the_860_column(cx: &mut TestAppContext) {
    use sovra_core::code::terminal_agents::{Agent, Conversation, Entry, Provider, Snapshot};
    use std::sync::Arc;
    let desk = desk(cx, SIZES[2]);
    let entry = |role: &str, text: &str| Entry {
        role: role.into(),
        text: text.into(),
    };
    let conversation = Conversation {
        entries: vec![
            entry("You", "Check the wind"),
            entry("Activity", "Read forecast.json"),
            entry("Codex", "Your forecast is ready"),
        ],
        help: "It goes to this session.".into(),
        send_label: Some("Queue message".into()),
        ..Conversation::default()
    };
    let main = Agent {
        provider: Provider::Codex,
        id: "main".into(),
        session_id: Some("thread".into()),
        project: PROJECT.into(),
        folder: PROJECT.into(),
        title: Some("Weather app".into()),
        // It waits, so the list's "Needs you" choice shows it.
        activity: Some("Waiting for input".into()),
        conversation: Some(Arc::new(conversation)),
        ..Agent::default()
    };
    desk.deliver(
        CodeEvent::TerminalAgents(Arc::new(Snapshot {
            agents: vec![main],
            ..Snapshot::default()
        })),
        cx,
    );
    desk.drain();
    desk.draw(cx, |window, cx| {
        show_overview(window, cx);
        window.click("code-overview-filter-Needs you", cx);
        window.render_frame(cx);
        window.click("code-terminal-row-main", cx);
        // The pane is measured on the first frame and drawn to fit on the next.
        for _ in 0..3 {
            window.render_frame(cx);
        }
        let rem = window.rem_size();
        // Every row keeps its id and what it says.
        for (index, says) in [
            "You. Check the wind",
            "Activity. Read forecast.json",
            "Codex. Your forecast is ready",
        ]
        .into_iter()
        .enumerate()
        {
            assert_eq!(
                window
                    .find(format!("code-private-session-message-{index}"))
                    .label(),
                Some(says)
            );
        }
        let column = window.find("code-private-session-message-2").bounds();
        assert!(
            column.size.width <= rem * 53.75 + px(1.),
            "the conversation is no wider than the 860 column: {column:?}"
        );
        // The person's words are a bubble at the far side.
        let bubble = window.find("code-private-session-own-0-bubble").bounds();
        assert!(
            bubble.right() > column.right() - rem && bubble.left() > column.center().x,
            "{bubble:?} in {column:?}"
        );
        // The program's reply stands under its name, past its round mark.
        let name = window.find("code-private-session-said-2-caption");
        assert_eq!(name.label(), Some("Codex"));
        let indent = name.bounds().left() - column.left();
        assert!(
            indent > rem * 2.25 && indent < rem * 2.75,
            "the 28 mark hangs before the name: {indent:?}"
        );
        // The box is the pill; what the arrow does is still said, and shown.
        let pill = window.find("code-private-session-box").bounds();
        assert!(
            pill.size.width <= rem * 53.75 + px(1.),
            "the box is in the same column: {pill:?}"
        );
        assert!(
            pill.size.height >= rem * 3.25 - px(1.) && pill.size.height <= rem * 4.,
            "with one line it is the pill's 52 high: {pill:?}"
        );
        assert_eq!(
            window.find("code-private-session-to").label(),
            Some("To Codex · Queue message")
        );
        assert_eq!(
            window.find("code-private-session-send").label(),
            Some("Queue message")
        );
        assert_eq!(
            window.find("code-private-session-send").disabled(),
            Some(true),
            "nothing is written yet"
        );
    });
}
