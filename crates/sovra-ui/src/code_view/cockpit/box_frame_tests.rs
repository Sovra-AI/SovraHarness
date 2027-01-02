//! The Cockpit's message box as the drawing has it: one pill with the chip that
//! says who the words are for, the words and the round arrow; what the empty
//! box says; the row over it; and the same pill at the foot of the calm screen.

use super::*;
use crate::code_view::cockpit::card_tests::{arm, code, front, label, started};
use crate::code_view::cockpit::message_tests::{reveal, show, write};
use crate::code_view::cockpit::tests::{asks, desk, desk_of, frames, happen, open_cockpit};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{Pixels, TestAppContext, size};
use sovra_core::code::inbox::{Delivery, QueuedMessage};

/// What the box of `id` says while it is empty.
fn empty_words(shell: &Entity<Shell>, id: &str, cx: &App) -> String {
    code(shell, cx)
        .read(cx)
        .drafts
        .get(id)
        .map(|draft| {
            draft
                .input
                .read(cx)
                .presentation()
                .placeholder()
                .to_string()
        })
        .unwrap_or_default()
}

/// `part` stands inside `whole`, to a pixel.
fn inside(window: &Window, part: &'static str, whole: &'static str) {
    let one = Pixels::from(1_u32);
    let (part_at, whole_at) = (window.find(part).bounds(), window.find(whole).bounds());
    assert!(
        part_at.left() >= whole_at.left() - one
            && part_at.right() <= whole_at.right() + one
            && part_at.top() >= whole_at.top() - one
            && part_at.bottom() <= whole_at.bottom() + one,
        "{part} is inside {whole}: {part_at:?} in {whole_at:?}"
    );
}

#[gpui_kit::test]
fn the_box_is_one_pill_with_its_chip_its_words_and_its_arrow(cx: &mut TestAppContext) {
    let (shell, window, _commands) = desk(cx);
    cx.update_window(window.into(), |_, window, cx| {
        happen(&shell, &[started("one", "Go")], cx);
        open_cockpit(&shell, window, cx);
        show(&shell, "one", window, cx);
        for part in [
            "code-cockpit-target",
            "code-cockpit-draft",
            "code-cockpit-attach",
            "code-cockpit-send",
        ] {
            inside(window, part, "code-cockpit-box");
        }
        inside(window, "code-cockpit-box", "code-cockpit-message");
        // In reading order on one row: who it is for, the words, the arrow.
        let chip = window.find("code-cockpit-target").bounds();
        let words = window.find("code-cockpit-draft").bounds();
        let attach = window.find("code-cockpit-attach").bounds();
        let send = window.find("code-cockpit-send").bounds();
        assert!(chip.right() <= words.left(), "{chip:?} then {words:?}");
        assert!(words.right() <= attach.left(), "{words:?} then {attach:?}");
        assert!(attach.right() <= send.left(), "{attach:?} then {send:?}");
        assert!(
            chip.top() < send.bottom() && send.top() < chip.bottom(),
            "the chip and the arrow share a line: {chip:?} and {send:?}"
        );
        // The pill is as high as the drawing's, whatever is in it.
        let t = design::tokens(cx);
        let pill = window.find("code-cockpit-box").bounds();
        assert!(
            pill.size.height >= t.cockpit.box_min_height.to_pixels(window.rem_size()),
            "{pill:?}"
        );
        // The chip names the session by its number and the name of its work.
        assert_eq!(
            label(window, "code-cockpit-target"),
            "To #1 Fix the login page"
        );
        assert_eq!(
            label(window, "code-cockpit-attach"),
            "Attach files in the full conversation: open the full conversation of #1 Claude"
        );
        assert_eq!(
            label(window, "code-cockpit-send"),
            "Send to #1 Claude, not available: Type a message first"
        );
    })
    .expect("the window is open");
}

#[gpui_kit::test]
fn long_words_make_the_pill_taller_with_the_arrow_on_its_last_line(cx: &mut TestAppContext) {
    let (shell, window, _commands) = desk(cx);
    cx.update_window(window.into(), |_, window, cx| {
        happen(&shell, &[started("one", "Go")], cx);
        open_cockpit(&shell, window, cx);
        show(&shell, "one", window, cx);
        let short = window.find("code-cockpit-box").bounds();
        write(
            &shell,
            &"Use the staging server and tell me what it answers. ".repeat(12),
            window,
            cx,
        );
        let tall = window.find("code-cockpit-box").bounds();
        assert!(
            tall.size.height > short.size.height,
            "the pill grew: {tall:?} from {short:?}"
        );
        let send = window.find("code-cockpit-send").bounds();
        let chip = window.find("code-cockpit-target").bounds();
        let middle = tall.top() + tall.size.height / 2.;
        assert!(
            send.top() >= middle && chip.top() >= middle,
            "the arrow and the chip are on the last line: {send:?}, {chip:?} in {tall:?}"
        );
    })
    .expect("the window is open");
}

#[gpui_kit::test]
fn the_empty_box_says_who_a_message_goes_to_only_on_the_cockpit(cx: &mut TestAppContext) {
    let (shell, window, _commands) = desk(cx);
    cx.update_window(window.into(), |_, window, cx| {
        happen(&shell, &asks("one", "c1"), cx);
        open_cockpit(&shell, window, cx);
        assert_eq!(front(&shell, cx).as_deref(), Some("one"));
        assert_eq!(empty_words(&shell, "one", cx), "Reply to #1 Claude");
        // Words the card asked for: the box says what to type, and its chip
        // says they are an answer.
        arm(&shell, cx);
        window.click("code-cockpit-instead", cx);
        frames(window, cx);
        assert_eq!(
            empty_words(&shell, "one", cx),
            "Tell Claude what to try or what to do instead"
        );
        assert_eq!(
            label(window, "code-cockpit-target"),
            "Instead of this step, for #1"
        );
        inside(window, "code-cockpit-target-back", "code-cockpit-box");
        assert_eq!(label(window, "code-cockpit-target-back"), "Write a message");
        window.click("code-cockpit-target-back", cx);
        frames(window, cx);
        assert_eq!(empty_words(&shell, "one", cx), "Reply to #1 Claude");
        assert_eq!(
            label(window, "code-cockpit-target"),
            "To #1 Fix the login page"
        );
        assert!(window.try_find("code-cockpit-target-back").is_none());
        // The box is the session's own on every page: elsewhere it says what
        // it always said there.
        window.click("code-cockpit-instead", cx);
        frames(window, cx);
        code(&shell, cx).update(cx, |view, cx| {
            view.page = Page::Session;
            cx.notify();
        });
        frames(window, cx);
        assert_eq!(empty_words(&shell, "one", cx), DRAFT_WORDS);
    })
    .expect("the window is open");
}

#[gpui_kit::test]
fn what_waits_to_be_read_and_what_was_kept_stand_over_the_box(cx: &mut TestAppContext) {
    let (shell, window, _commands) = desk(cx);
    cx.update_window(window.into(), |_, window, cx| {
        happen(&shell, &asks("one", "c1"), cx);
        happen(&shell, &asks("two", "c2"), cx);
        open_cockpit(&shell, window, cx);
        assert_eq!(front(&shell, cx).as_deref(), Some("one"));
        // Two waits behind one: who is next is all the row says, and nothing
        // of what is not true.
        assert!(window.try_find("code-cockpit-waiting").is_none());
        assert!(window.try_find("code-cockpit-kept-two").is_none());
        inside(window, "code-cockpit-next-up", "code-cockpit-over-box");
        write(&shell, "half a thought", window, cx);
        show(&shell, "two", window, cx);
        // One row, as the drawing has it: who is next leads it, and what was
        // kept closes it.
        inside(window, "code-cockpit-next-up", "code-cockpit-over-box");
        let next = window.find("code-cockpit-next-up").bounds();
        let kept = window.find("code-cockpit-kept-one").bounds();
        assert!(label(window, "code-cockpit-next-up").starts_with("Next: #1 Claude. "));
        assert!(next.right() <= kept.left(), "{next:?} then {kept:?}");
        assert!(
            next.top() < kept.bottom() && kept.top() < next.bottom(),
            "who is next and what was kept share a line: {next:?} and {kept:?}"
        );
        happen(
            &shell,
            &[CodeEvent::Inbox {
                session_id: "two".into(),
                messages: vec![QueuedMessage {
                    id: 1,
                    text: "Use the staging server".into(),
                    delivery: Delivery::Steer,
                }],
            }],
            cx,
        );
        frames(window, cx);
        assert_eq!(
            label(window, "code-cockpit-waiting"),
            "1 message waiting: Claude reads it when its current step ends"
        );
        // Over the pill, what waits first and what was kept at the far end.
        let t = design::tokens(cx);
        let row = window.find("code-cockpit-over-box").bounds();
        let pill = window.find("code-cockpit-box").bounds();
        let waits = window.find("code-cockpit-waiting").bounds();
        let kept = window.find("code-cockpit-kept-one").bounds();
        assert!(row.bottom() <= pill.top(), "{row:?} over {pill:?}");
        assert!(
            waits.left() <= kept.left() && waits.top() <= kept.top(),
            "{waits:?} then {kept:?}"
        );
        assert!(
            pill.right() - kept.right() <= t.space.small.to_pixels(window.rem_size()),
            "what was kept stands at the far end: {kept:?} over {pill:?}"
        );
        inside(window, "code-cockpit-over-box", "code-cockpit-message");
        // With all three there is no room for one row here: who is next
        // still leads, with room to be read, and the rest goes under it.
        inside(window, "code-cockpit-next-up", "code-cockpit-over-box");
        let next = window.find("code-cockpit-next-up").bounds();
        assert!(
            next.left() <= waits.left() && next.top() <= waits.top() && next.top() <= kept.top(),
            "{next:?} then {waits:?} then {kept:?}"
        );
        assert!(
            next.size.width >= t.cockpit.seat_min_width.to_pixels(window.rem_size()) / 2.,
            "who is next has room to be read: {next:?}"
        );
    })
    .expect("the window is open");
}

#[gpui_kit::test]
fn the_line_that_starts_a_session_is_the_same_pill_at_the_foot(cx: &mut TestAppContext) {
    let (shell, window, _commands) = desk(cx);
    cx.update_window(window.into(), |_, window, cx| {
        happen(&shell, &[started("one", "Go")], cx);
        open_cockpit(&shell, window, cx);
        assert_eq!(front(&shell, cx), None, "nothing waits");
        for part in [
            "code-cockpit-start-chip",
            "code-cockpit-start-line",
            "code-cockpit-start-send",
        ] {
            inside(window, part, "code-cockpit-start-box");
        }
        assert_eq!(label(window, "code-cockpit-start-chip"), "New session");
        let chip = window.find("code-cockpit-start-chip").bounds();
        let line = window.find("code-cockpit-start-line").bounds();
        let send = window.find("code-cockpit-start-send").bounds();
        assert!(chip.right() <= line.left() && line.right() <= send.left());
        // Pinned to the foot of the page, under the list and away from it.
        let t = design::tokens(cx);
        let rem = window.rem_size();
        let page = window.find("code-cockpit").bounds();
        let calm = window.find("code-cockpit-calm").bounds();
        let pill = window.find("code-cockpit-start-box").bounds();
        assert!(pill.top() >= calm.bottom(), "{pill:?} under {calm:?}");
        let foot = t.cockpit.band_pad.to_pixels(rem) + t.cockpit.gutter.to_pixels(rem);
        assert!(
            page.bottom() - pill.bottom() <= foot + Pixels::from(1_u32),
            "the pill is at the foot of the page: {pill:?} in {page:?}"
        );
        assert!(
            pill.size.width <= t.cockpit.column_width.to_pixels(rem) + Pixels::from(1_u32),
            "{pill:?}"
        );
    })
    .expect("the window is open");
    // A low room is one scroll: the pill follows the list and is reached.
    let low = size(Pixels::from(640_u32), Pixels::from(420_u32));
    let (shell, window, _commands) = desk_of(cx, low, 200);
    cx.update_window(window.into(), |_, window, cx| {
        happen(&shell, &[started("one", "Go")], cx);
        open_cockpit(&shell, window, cx);
        reveal(window, "code-cockpit-start-send", cx);
        inside(window, "code-cockpit-start-send", "code-cockpit-start-box");
        let page = window.find("code-cockpit").bounds();
        let pill = window.find("code-cockpit-start-box").bounds();
        assert!(
            pill.left() >= page.left() && pill.right() <= page.right(),
            "{pill:?} in {page:?}"
        );
    })
    .expect("the window is open");
}

#[gpui_kit::test]
fn the_bar_of_keys_ends_with_how_many_sessions_there_are(cx: &mut TestAppContext) {
    let wide = size(Pixels::from(2560_u32), Pixels::from(1440_u32));
    let (shell, window, _commands) = desk_of(cx, wide, 100);
    cx.update_window(window.into(), |_, window, cx| {
        happen(&shell, &asks("one", "c1"), cx);
        happen(&shell, &asks("two", "c2"), cx);
        open_cockpit(&shell, window, cx);
        frames(window, cx);
        let keys = label(window, "code-cockpit-keys");
        assert!(keys.ends_with("Z cancel or go back. 2 sessions."), "{keys}");
        let t = design::tokens(cx);
        let rem = window.rem_size();
        let bar = window.find("code-cockpit-keys").bounds();
        let count = window.find("code-cockpit-keys-sessions").bounds();
        // At the far end of the bar, inside its padding.
        let pad = t.cockpit.band_pad.to_pixels(rem);
        assert!(
            (bar.right() - count.right() - pad).abs() <= Pixels::from(1_u32),
            "{count:?} in {bar:?}"
        );
        // The drawing's bar: one cap high with a little room over and under.
        let high = t.cockpit.gutter.to_pixels(rem);
        assert!(
            (bar.size.height - high).abs() <= Pixels::from(1_u32),
            "{bar:?}"
        );
    })
    .expect("the window is open");
}

#[gpui_kit::test]
fn a_line_with_buttons_is_as_tall_as_the_drawing_has_it(cx: &mut TestAppContext) {
    // Wide enough for the line's words to stand on one row beside its buttons.
    let wide = size(Pixels::from(1800_u32), Pixels::from(1000_u32));
    let (shell, window, _commands) = desk_of(cx, wide, 100);
    cx.update_window(window.into(), |_, window, cx| {
        happen(&shell, &asks("one", "c1"), cx);
        happen(&shell, &asks("two", "c2"), cx);
        open_cockpit(&shell, window, cx);
        arm(&shell, cx);
        window.click("code-cockpit-allow", cx);
        frames(window, cx);
        let t = design::tokens(cx);
        let rem = window.rem_size();
        let one = Pixels::from(1_u32);
        let small = t.layout.compact_control_height.to_pixels(rem);
        // The drawing's small button, not the full one of a form.
        for button in ["code-cockpit-cancel", "code-cockpit-send-now"] {
            let at = window.find(button).bounds();
            assert!(
                (at.size.height - small).abs() <= one,
                "{button} is the small button: {at:?}"
            );
            inside(window, button, "code-cockpit-hold");
        }
        // Seven above and below the button, and the line's own edge.
        let line = window.find("code-cockpit-hold").bounds();
        let tall = small + t.cockpit.inset_row.to_pixels(rem) * 2. + one * 2.;
        assert!(
            (line.size.height - tall).abs() <= one * 2.,
            "the held line is one row: {line:?}, for {tall:?}"
        );
    })
    .expect("the window is open");
}
