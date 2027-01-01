//! The whole Cockpit at the sizes a window can have: everything is reached and
//! nothing is wider than the page in the smallest window and at double text
//! size, and what is read is capped on a wide monitor.

use super::*;

/// Every band of a session in front, in reading order.
const BANDS: [&str; 11] = [
    "code-cockpit-presence",
    "code-cockpit-focus",
    "code-cockpit-card",
    "code-cockpit-allow",
    "code-cockpit-instead",
    "code-cockpit-deny",
    "code-cockpit-rail",
    "code-cockpit-message",
    "code-cockpit-target",
    "code-cockpit-send",
    "code-cockpit-talk",
];

/// Every band can be scrolled to and stays inside the page's width.
fn all_reached(window: &mut gpui_kit::Window, at: (f32, f32, u16), cx: &mut gpui_kit::App) {
    for band in BANDS {
        reveal(window, "code-cockpit", band, cx);
        let page = window.find("code-cockpit").bounds();
        let part = window.find(band).bounds();
        assert!(
            part.left() >= page.left() - px(1.) && part.right() <= page.right() + px(1.),
            "{band} is inside the page at {at:?}: {part:?} in {page:?}"
        );
        assert!(
            part.size.height > px(0.) && part.size.width > px(0.),
            "{band} has room at {at:?}: {part:?}"
        );
    }
}

#[gpui_kit::test]
fn cockpit_fits_the_smallest_window(cx: &mut TestAppContext) {
    let at = SIZES[0];
    for mode in [ThemeMode::Light, ThemeMode::Dark] {
        let (desk, _) = six(cx, at);
        cx.update(|cx| Theme::change(mode, None, cx));
        desk.draw(cx, open_cockpit);
        desk.draw(cx, |window, cx| {
            all_reached(window, at, cx);
            // The files are one line, so the answers and the box are near.
            assert!(window.try_find("code-cockpit-rail-toggle").is_some());
            assert!(window.try_find("code-cockpit-files").is_none());
            // A low window is one scroll: the box is before the conversation,
            // not under a conversation with no room of its own.
            let message = window.find("code-cockpit-message").bounds();
            let talk = window.find("code-cockpit-talk").bounds();
            assert!(
                message.bottom() <= talk.top() + px(1.),
                "the box is before the conversation: {message:?} and {talk:?}"
            );
            // The keys are not named where there is no room to spare.
            assert!(window.try_find("code-cockpit-keys").is_none());
        });
        none_sent(&desk, "looking at the smallest window");
    }
}

#[gpui_kit::test]
fn cockpit_caps_what_is_read_on_a_wide_window(cx: &mut TestAppContext) {
    let at = SIZES[2];
    let desk = cockpit(cx, at);
    desk.draw(cx, |window, cx| {
        all_reached(window, at, cx);
        let cap = design::tokens(cx)
            .layout
            .page_width
            .to_pixels(window.rem_size());
        for read in [
            "code-cockpit-card",
            "code-cockpit-message",
            "code-cockpit-conversation",
        ] {
            let part = window.find(read).bounds();
            assert!(
                part.size.width <= cap + px(1.),
                "{read} is no wider than a page is read at: {part:?}"
            );
        }
        // The card, the box and the conversation are one column.
        let card = window.find("code-cockpit-card").bounds();
        let message = window.find("code-cockpit-message").bounds();
        assert!(
            (card.left() - message.left()).abs() <= px(1.)
                && (card.right() - message.right()).abs() <= px(1.),
            "the box is under the card's own edges: {message:?} and {card:?}"
        );
        // The files stand beside the card, open, and the box is at the foot.
        assert!(window.try_find("code-cockpit-rail-toggle").is_none());
        assert!(window.try_find("code-cockpit-files").is_some());
        let talk = window.find("code-cockpit-talk").bounds();
        assert!(
            message.top() >= talk.bottom() - px(1.),
            "the box is under the conversation: {message:?} and {talk:?}"
        );
        // A wide page names the keys under everything else.
        let keys = window.find("code-cockpit-keys").bounds();
        assert!(keys.top() >= message.bottom() - px(1.), "{keys:?}");
    });
    none_sent(&desk, "looking at a wide window");
}

#[gpui_kit::test]
fn cockpit_works_at_double_text_size(cx: &mut TestAppContext) {
    for at in [SIZES[3], (1280., 820., 200)] {
        let desk = cockpit(cx, at);
        desk.draw(cx, |window, cx| {
            all_reached(window, at, cx);
            // The name of each answer is read whole: its button is as tall as
            // its words need, never cut to one line's height by a wrapped row.
            for answer in ["code-cockpit-allow", "code-cockpit-deny"] {
                reveal(window, "code-cockpit", answer, cx);
                let card = window.find("code-cockpit-card").bounds();
                let button = window.find(answer).bounds();
                assert!(
                    button.left() >= card.left() - px(1.)
                        && button.right() <= card.right() + px(1.),
                    "{answer} is inside the card at {at:?}: {button:?} in {card:?}"
                );
            }
        });
        none_sent(&desk, &format!("looking at the page at {at:?}"));
    }
}

#[gpui_kit::test]
fn a_message_is_typed_and_sent_at_every_size(cx: &mut TestAppContext) {
    for at in SIZES {
        let desk = cockpit(cx, at);
        desk.draw(cx, |window, cx| {
            assert!(in_front(window, "one"), "{at:?}");
            reveal(window, "code-cockpit", "code-cockpit-draft", cx);
            window.click("code-cockpit-draft", cx);
            window.render_frame(cx);
            window.input("Use the staging server", cx);
            window.render_frame(cx);
            reveal(window, "code-cockpit", "code-cockpit-send", cx);
            assert_eq!(label(window, "code-cockpit-send"), "Send to #1 Claude");
            window.click("code-cockpit-send", cx);
            for _ in 0..3 {
                window.render_frame(cx);
            }
            // A message beside a request answers nothing: the card stays.
            assert!(in_front(window, "one"), "{at:?}");
        });
        let sent: Vec<CodeCommand> = desk
            .drain()
            .into_iter()
            .filter_map(|command| match command {
                Command::Code(command @ CodeCommand::Send { .. }) => Some(command),
                _ => None,
            })
            .collect();
        assert_eq!(
            sent,
            vec![CodeCommand::Send {
                session_id: "one".into(),
                prompt: "Use the staging server".into(),
            }],
            "sent once at {at:?}"
        );
    }
}
