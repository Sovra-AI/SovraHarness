//! The open session's conversation in the chosen drawing's shape: an 860 column
//! between 28 gutters, a reply under its round mark and caption once per
//! request, the person's own bubble at the far side, steps on one rail, and a
//! message box that rests as one pill. At the smallest window, a wide one and at
//! 200% text, in both themes.

use super::*;

const AT: [(f32, f32, u16); 3] = [(640., 420., 100), (2560., 1440., 100), (640., 420., 200)];
/// A pixel of rounding, and a little more at large text.
const SLACK: f32 = 1.5;

/// The id of a step's row, as the conversation makes it from the call's id.
fn step_id(call_id: &str) -> (&'static str, usize) {
    (
        "code-call",
        call_id
            .bytes()
            .fold(5381usize, |h, b| h.wrapping_mul(33) ^ usize::from(b)),
    )
}

fn looked(session_id: &str, n: usize) -> CodeEvent {
    CodeEvent::Call {
        session_id: session_id.into(),
        call: CodeCall {
            request: None,
            more_changes: Vec::new(),
            call_id: format!("look-{n}"),
            kind: CallKind::Look,
            summary: format!("Read src/file{n}.ts"),
            state: CallState::Done,
            note: None,
            output: String::new(),
            change: None,
        },
    }
}

fn open(
    s: &CodeSessionSummary,
    width: f32,
    height: f32,
    scale: u16,
    mode: ThemeMode,
    cx: &mut TestAppContext,
) -> (
    gpui_kit::AnyWindowHandle,
    async_channel::Receiver<Command>,
    async_channel::Sender<Event>,
) {
    let (client, commands, events) = Client::loopback();
    cx.update(|cx| {
        sovra_ui::init(client, cx);
        design::set_interface_scale(InterfaceScale::from_percent(scale), cx);
        Theme::change(mode, None, cx);
    });
    let window = cx.open_window(size(px(width), px(height)), |window, cx| {
        let shell = cx.new(|cx| {
            let mut shell = Shell::new(0, window, cx);
            shell.select_tab(NavTab::Code, cx);
            shell
        });
        Root::new(shell, window, cx)
    });
    assert_eq!(take(&commands), CodeCommand::Load);
    deliver(
        &events,
        CodeEvent::Loaded {
            sessions: vec![s.clone()],
            sandboxed: false,
        },
        cx,
    );
    assert!(matches!(take(&commands), CodeCommand::Resume { .. }));
    deliver(&events, CodeEvent::Opened(s.clone()), cx);
    (window.into(), commands, events)
}

#[gpui_kit::test]
fn the_conversation_is_the_drawings_column_with_one_caption_a_request(cx: &mut TestAppContext) {
    for mode in [ThemeMode::Light, ThemeMode::Dark] {
        for (width, height, scale) in AT {
            let mut s = session("look");
            s.title = "Garden site".into();
            s.folder = "/projects/garden".into();
            s.number = Some(1);
            let (window, _commands, events) = open(&s, width, height, scale, mode, cx);
            deliver(
                &events,
                CodeEvent::TurnStarted {
                    session_id: s.id.clone(),
                    prompt: "Explain how this project is organized, please. ".repeat(12),
                },
                cx,
            );
            deliver(
                &events,
                CodeEvent::Delta {
                    session_id: s.id.clone(),
                    thinking: false,
                    text: "I will read the files first. ".repeat(40),
                },
                cx,
            );
            deliver(&events, looked(&s.id, 1), cx);
            deliver(&events, looked(&s.id, 2), cx);
            deliver(
                &events,
                CodeEvent::Delta {
                    session_id: s.id.clone(),
                    thinking: false,
                    text: "It is a small static site.".into(),
                },
                cx,
            );
            deliver(
                &events,
                CodeEvent::TurnEnded {
                    session_id: s.id.clone(),
                    error: None,
                    undoable: false,
                },
                cx,
            );
            let at = format!("{width}x{height}, {scale}%, {mode:?}");
            let rem = f32::from(scale) / 100.;
            cx.update_window(window, |_, window, cx| {
                window.render_frame(cx);
                window.render_frame(cx);
                let pane = window.find("code-workspace-scroll").bounds();
                let column = window.find("code-transcript").bounds();
                // The frame: at most 860 wide, with 28 at both sides.
                assert!(
                    column.size.width <= px(860. * rem + SLACK),
                    "the column is at most 860 at {at}: {column:?}"
                );
                assert!(
                    column.left() - pane.left() >= px(28. * rem - SLACK)
                        && pane.right() - column.right() >= px(28. * rem - SLACK),
                    "28 at both sides at {at}: {column:?} in {pane:?}"
                );
                // One mark and one caption for the request, over its first reply.
                // The list draws only the rows near what is in view, so the
                // whole conversation is read from its start to its end.
                let mut seen = std::collections::BTreeSet::new();
                window.scroll(
                    "code-workspace-scroll",
                    ScrollDelta::Pixels(point(px(0.), px(100_000.))),
                    cx,
                );
                for _ in 0..80 {
                    window.render_frame(cx);
                    for index in 0..8usize {
                        for id in ["code-reply-caption", "code-reply-text"] {
                            if window.try_find((id, index)).is_some() {
                                seen.insert((id, index));
                            }
                        }
                    }
                    window.scroll(
                        "code-workspace-scroll",
                        ScrollDelta::Pixels(point(px(0.), -pane.size.height / 2.)),
                        cx,
                    );
                }
                window.render_frame(cx);
                let count = |id: &str| seen.iter().filter(|(seen, _)| *seen == id).count();
                let captions = count("code-reply-caption");
                let replies = count("code-reply-text");
                assert_eq!(
                    (replies, captions),
                    (2, 1),
                    "two replies under one caption at {at}"
                );
                window.scroll(
                    "code-workspace-scroll",
                    ScrollDelta::Pixels(point(px(0.), px(100_000.))),
                    cx,
                );
                reveal(
                    window,
                    "code-workspace-scroll",
                    ("code-reply-caption", 1usize),
                    cx,
                );
                assert!(
                    window
                        .find(("code-reply-caption", 1usize))
                        .label()
                        .is_some_and(
                            |says| says.starts_with("#1 Sovra") && says.ends_with("· garden")
                        ),
                    "who answered and where at {at}"
                );
                assert_eq!(
                    window.find(("code-reply-avatar", 1usize)).label(),
                    Some("Sovra logo"),
                    "Sovra's own helper keeps the logo at {at}"
                );
                // A reply's words keep the reading measure and start past the mark.
                window.scroll(
                    "code-workspace-scroll",
                    ScrollDelta::Pixels(point(px(0.), px(100_000.))),
                    cx,
                );
                reveal(
                    window,
                    "code-workspace-scroll",
                    ("code-reply-text", 1usize),
                    cx,
                );
                let words = window.find(("code-reply-text", 1usize)).bounds();
                assert!(
                    words.size.width <= px(736. * rem + SLACK),
                    "paragraphs are at most 736 wide at {at}: {words:?}"
                );
                assert!(
                    words.left() - column.left() >= px(40. * rem - SLACK),
                    "the words start past the mark at {at}: {words:?} in {column:?}"
                );
                reveal(
                    window,
                    "code-workspace-scroll",
                    ("code-reply-text", 4usize),
                    cx,
                );
                let later = window.find(("code-reply-text", 4usize)).bounds();
                assert!(
                    (later.left() - words.left()).abs() <= px(SLACK),
                    "a later part starts at the same edge at {at}: {later:?} vs {words:?}"
                );
                // The person's own words: a bubble at the far side, at most 560.
                // They are the first row, above what was just read, and the
                // list draws only the rows near what is in view.
                window.scroll(
                    "code-workspace-scroll",
                    ScrollDelta::Pixels(point(px(0.), px(100_000.))),
                    cx,
                );
                reveal(
                    window,
                    "code-workspace-scroll",
                    ("code-prompt-caption", 0usize),
                    cx,
                );
                assert_eq!(
                    window.find(("code-prompt-caption", 0usize)).label(),
                    Some("You to #1 garden")
                );
                let bubble = window.find(("code-prompt-bubble", 0usize)).bounds();
                let column = window.find("code-transcript").bounds();
                assert!(
                    bubble.size.width <= px(560. * rem + SLACK)
                        && bubble.size.width <= column.size.width + px(SLACK)
                        && bubble.left() >= column.left() - px(SLACK),
                    "the bubble is at most 560 and inside its pane at {at}: {bubble:?}"
                );
                assert!(
                    (column.right() - bubble.right()).abs() <= px(SLACK),
                    "the bubble stands at the far side at {at}: {bubble:?} in {column:?}"
                );
                let said = window.find(("code-prompt", 0usize)).bounds();
                assert!(
                    said.left() >= bubble.left() && said.right() <= bubble.right() + px(SLACK),
                    "the words are inside the bubble at {at}: {said:?} in {bubble:?}"
                );
                // Two steps in a row stand on one rail: the same edge, 5 apart.
                // The steps are near the end of a long conversation, and the
                // list draws only the rows near what is in view.
                window.scroll(
                    "code-workspace-scroll",
                    ScrollDelta::Pixels(point(px(0.), px(-100_000.))),
                    cx,
                );
                for _ in 0..400 {
                    window.render_frame(cx);
                    if window.try_find(step_id("look-2")).is_some() {
                        break;
                    }
                    window.scroll(
                        "code-workspace-scroll",
                        ScrollDelta::Pixels(point(px(0.), px(32.))),
                        cx,
                    );
                }
                reveal(window, "code-workspace-scroll", step_id("look-2"), cx);
                let (first, second) = (
                    window.find(step_id("look-1")).bounds(),
                    window.find(step_id("look-2")).bounds(),
                );
                let column = window.find("code-transcript").bounds();
                assert!(
                    (first.left() - second.left()).abs() <= px(SLACK)
                        && first.left() - column.left() >= px(40. * rem - SLACK),
                    "steps share the rail's edge at {at}: {first:?} vs {second:?}"
                );
                let apart = second.top() - first.bottom();
                assert!(
                    apart >= px(0.) && apart <= px(5. * rem + SLACK),
                    "the rail has no break wider than the 5 between rows at {at}: {apart:?}"
                );
            })
            .expect("the window is still open");
        }
    }
}

#[gpui_kit::test]
fn the_message_box_rests_as_one_pill_and_becomes_two_rows(cx: &mut TestAppContext) {
    // Wide enough for one line: the chip, the words and the arrow share it.
    for (width, height) in [(1280., 820.), (2560., 1440.)] {
        for (draft, one_row) in [("", true), ("one\ntwo\nthree", false)] {
            let mut s = session("pill");
            s.title = "Garden site".into();
            s.draft = draft.into();
            let (window, _commands, _events) = open(&s, width, height, 100, ThemeMode::Light, cx);
            let at = format!("{width}x{height}, draft {draft:?}");
            cx.update_window(window, |_, window, cx| {
                for _ in 0..4 {
                    window.render_frame(cx);
                }
                let field = window.find("code-composer-box").bounds();
                let chip = window.find("code-mode-chip").bounds();
                let words = window.find("code-draft").bounds();
                let send = window.find("code-send").bounds();
                assert!(
                    field.size.width <= px(860. + SLACK),
                    "the box is at most 860 wide at {at}: {field:?}"
                );
                for (name, part) in [("chip", chip), ("words", words), ("send", send)] {
                    assert!(
                        part.left() >= field.left()
                            && part.right() <= field.right()
                            && part.top() >= field.top()
                            && part.bottom() <= field.bottom(),
                        "the {name} is inside the box at {at}: {part:?} in {field:?}"
                    );
                }
                assert!(
                    (chip.center().y - send.center().y).abs() <= px(SLACK),
                    "the chip and the arrow share a line at {at}: {chip:?} vs {send:?}"
                );
                if one_row {
                    assert!(
                        chip.right() <= words.left() && words.right() <= send.left(),
                        "chip, words and arrow stand in one row at {at}: {chip:?} {words:?} {send:?}"
                    );
                    assert!(
                        words.top() < chip.bottom() && chip.top() < words.bottom(),
                        "the words are on the chip's line at {at}: {words:?} vs {chip:?}"
                    );
                    assert!(
                        field.size.height <= px(72.),
                        "the box rests as one pill at {at}: {field:?}"
                    );
                } else {
                    assert!(
                        words.bottom() <= chip.top() + px(SLACK),
                        "the words stand over the buttons at {at}: {words:?} vs {chip:?}"
                    );
                }
                // The edge that is dragged stays in reach without the band.
                let composer = window.find("code-composer").bounds();
                let edge = window.find("code-composer-resize");
                assert!(
                    edge.bounds().top() >= composer.top() - px(SLACK)
                        && edge.bounds().bottom() > composer.top(),
                    "the drag edge is in reach at {at}: {:?} in {composer:?}",
                    edge.bounds()
                );
            })
            .expect("the window is still open");
        }
    }
}

#[gpui_kit::test]
fn a_narrow_or_large_text_box_keeps_the_words_over_the_buttons(cx: &mut TestAppContext) {
    for (width, height, scale) in [(640., 420., 100), (640., 420., 200)] {
        let mut s = session("narrow");
        s.title = "Garden site".into();
        let (window, _commands, _events) = open(&s, width, height, scale, ThemeMode::Dark, cx);
        let at = format!("{width}x{height}, {scale}%");
        cx.update_window(window, |_, window, cx| {
            for _ in 0..4 {
                window.render_frame(cx);
            }
            reveal(window, "code-composer", "code-send", cx);
            let pane = window.find("code-composer").bounds();
            let field = window.find("code-composer-box").bounds();
            let send = window.find("code-send").bounds();
            assert!(
                field.left() >= pane.left() && field.right() <= pane.right() + px(SLACK),
                "the box is inside its pane at {at}: {field:?} in {pane:?}"
            );
            assert!(
                send.right() <= field.right() + px(SLACK) && send.left() >= field.left(),
                "Send is never cut at {at}: {send:?} in {field:?}"
            );
            reveal(window, "code-composer", "code-mode-chip", cx);
            let chip = window.find("code-mode-chip").bounds();
            let words = window.find("code-draft").bounds();
            assert!(
                words.bottom() <= chip.top() + px(SLACK),
                "the chip is under the words where one line has no room at {at}: {words:?} vs {chip:?}"
            );
        })
        .expect("the window is still open");
    }
}
