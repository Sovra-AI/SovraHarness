//! The whole Cockpit at the sizes a window can have: everything is reached and
//! nothing is wider than the page in the smallest window and at double text
//! size, and what is read is capped on a wide monitor.

use super::*;

/// Every band of a session in front, in reading order.
const BANDS: [&str; 12] = [
    "code-cockpit-presence",
    "code-cockpit-focus",
    "code-cockpit-card",
    "code-cockpit-allow",
    "code-cockpit-always",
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
            // The seat of the session in front is reached too, inside its row.
            see_seat(window, "one", cx);
            assert!(in_front(window, "one"));
            let row = window.find("code-cockpit-presence").bounds();
            let front = window.find(seat("one")).bounds();
            assert!(
                front.left() >= row.left() - px(1.) && front.right() <= row.right() + px(1.),
                "the front seat is inside the row: {front:?} in {row:?}"
            );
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
            // In the small window a seat is its ring and nothing else, so
            // six of them are still a row: narrower than a seat with a name.
            if at == SIZES[3] {
                let named = design::tokens(cx)
                    .cockpit
                    .seat_min_width
                    .to_pixels(window.rem_size());
                for id in ["one", "two", "six"] {
                    see_seat(window, id, cx);
                    let ring = window.find(seat(id)).bounds();
                    assert!(
                        ring.size.width < named,
                        "the seat of {id} shows its ring only: {ring:?}"
                    );
                }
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

/// The sizes at which the line that starts a session is tried: the four of
/// every page, and double text size in an ordinary window.
const CALM_SIZES: [(f32, f32, u16); 5] =
    [SIZES[0], SIZES[1], SIZES[2], SIZES[3], (1280., 820., 200)];

#[gpui_kit::test]
fn the_line_that_starts_a_session_works_at_every_size(cx: &mut TestAppContext) {
    const WORDS: &str = "Add a photo page";
    for at in CALM_SIZES {
        // Nothing waits: the screen with no session in front.
        let desk = desk(cx, at);
        desk.draw(cx, |window, cx| {
            open_cockpit(window, cx);
            for part in [
                "code-cockpit-calm",
                "code-cockpit-start",
                "code-cockpit-start-line",
                "code-cockpit-start-send",
            ] {
                reveal(window, "code-cockpit", part, cx);
                let page = window.find("code-cockpit").bounds();
                let at_part = window.find(part).bounds();
                assert!(
                    at_part.left() >= page.left() - px(1.)
                        && at_part.right() <= page.right() + px(1.)
                        && at_part.size.height > px(0.),
                    "{part} is inside the page at {at:?}: {at_part:?} in {page:?}"
                );
            }
            // Start and the line share a row: the button is not pushed under.
            let line = window.find("code-cockpit-start-line").bounds();
            let start = window.find("code-cockpit-start-send").bounds();
            assert!(
                start.left() >= line.right() - px(1.) && start.top() < line.bottom(),
                "Start is beside the line at {at:?}: {start:?} and {line:?}"
            );
            assert_eq!(
                label(window, "code-cockpit-start-send"),
                "Start a session, not available: Say what you want done first",
                "{at:?}"
            );
            window.click("code-cockpit-start-line", cx);
            window.render_frame(cx);
            window.input(WORDS, cx);
            window.render_frame(cx);
            reveal(window, "code-cockpit", "code-cockpit-start-send", cx);
            window.click("code-cockpit-start-send", cx);
            for _ in 0..3 {
                window.render_frame(cx);
            }
            assert!(window.try_find("code-cockpit").is_some(), "{at:?}");
            reveal(window, "code-cockpit", "code-cockpit-starting", cx);
            assert_eq!(
                label(window, "code-cockpit-starting"),
                format!("Starting: {WORDS}"),
                "{at:?}"
            );
        });
        let started: Vec<String> = desk
            .drain()
            .into_iter()
            .filter_map(|command| match command {
                Command::Code(CodeCommand::StartAgent(start)) => Some(start.prompt),
                _ => None,
            })
            .collect();
        assert_eq!(started, vec![WORDS.to_owned()], "started once at {at:?}");
    }
}

#[gpui_kit::test]
fn the_keys_row_stays_inside_the_page_where_it_first_shows(cx: &mut TestAppContext) {
    // Around the width at which a page is first wide enough to name its keys,
    // in a window tall enough to spare the line, and at double text size
    // where the same page is wide in points only.
    let mut shown = 0;
    for at in [
        (1400., 1000., 100),
        (1460., 1000., 100),
        (1480., 1000., 100),
        (1560., 1000., 100),
        (2960., 1440., 200),
        (3200., 1440., 200),
    ] {
        let desk = cockpit(cx, at);
        desk.draw(cx, |window, cx| {
            if window.try_find("code-cockpit-keys").is_none() {
                return;
            }
            shown += 1;
            // At double text size the page is taller than its room: the row
            // is at its foot, reached by scrolling like everything else.
            reveal(window, "code-cockpit", "code-cockpit-keys", cx);
            let keys = window.find("code-cockpit-keys").bounds();
            let page = window.find("code-cockpit").bounds();
            assert!(
                keys.left() >= page.left() - px(1.)
                    && keys.right() <= page.right() + px(1.)
                    && keys.bottom() <= page.bottom() + px(1.),
                "the keys are inside the page at {at:?}: {keys:?} in {page:?}"
            );
            // Its words are read whole: one line of them, or wrapped to more.
            let line = design::tokens(cx)
                .layout
                .control_height
                .to_pixels(window.rem_size());
            assert!(
                keys.size.height > px(0.) && keys.size.height <= line * 3.,
                "{keys:?}"
            );
            assert!(
                label(window, "code-cockpit-keys").starts_with(
                    "Keys, with the keyboard on the card: A allow, D deny, J K next, previous"
                ),
                "{at:?}"
            );
        });
        none_sent(&desk, &format!("looking at the keys at {at:?}"));
    }
    assert!(shown >= 2, "the row shows from a wide page on: {shown}");
    // A wide page that is not tall gives the line to the conversation: each
    // key is still on its button.
    let desk = cockpit(cx, (1560., 820., 100));
    desk.draw(cx, |window, _| {
        assert!(window.try_find("code-cockpit-keys").is_none());
        assert!(label(window, "code-cockpit-allow").starts_with("Allow once"));
    });
}

/// Each seat shows its program's letters in the ring of its state, at the drawn
/// size whatever the window and the text size, and the session in front has
/// its filled state pill.
#[gpui_kit::test]
fn each_seat_shows_its_program_and_how_it_stands_at_every_size(cx: &mut TestAppContext) {
    for at in SIZES {
        let desk = cockpit(cx, at);
        desk.draw(cx, |window, cx| {
            let side = design::tokens(cx).cockpit.ring.to_pixels(window.rem_size());
            for (id, says) in [
                ("one", "Claude, needs you"),
                ("two", "Codex, stuck"),
                ("three", "Grok, needs you"),
                ("four", "Claude, ready"),
                ("five", "Sovra, working"),
                ("six", "Sovra, working"),
            ] {
                see_seat(window, id, cx);
                let mark = window.find(format!("code-cockpit-seat-mark-{id}"));
                assert_eq!(mark.label(), Some(says), "{id} at {at:?}");
                let (bounds, seat) = (mark.bounds(), window.find(seat(id)).bounds());
                assert!(
                    (bounds.size.width - side).abs() < px(1.)
                        && (bounds.size.height - side).abs() < px(1.),
                    "the mark of {id} is the drawn size at {at:?}: {bounds:?}"
                );
                assert!(
                    bounds.left() >= seat.left() - px(1.)
                        && bounds.top() >= seat.top() - px(1.)
                        && bounds.right() <= seat.right() + px(1.),
                    "the mark of {id} is inside its seat at {at:?}: {bounds:?} in {seat:?}"
                );
            }
            // The one in front has the same mark in its band, and its state as
            // a filled pill that is read as a status.
            reveal(window, "code-cockpit", "code-cockpit-focus", cx);
            let front = window.find("code-cockpit-focus-mark-one");
            assert_eq!(front.label(), Some("Claude, needs you"), "{at:?}");
            let page = window.find("code-cockpit").bounds();
            let pill = window.find("code-cockpit-pill");
            assert!(label(window, "code-cockpit-pill").starts_with("Needs you"));
            assert_eq!(pill.role(), Some(gpui_kit::Role::Status));
            let height = design::tokens(cx)
                .cockpit
                .pill_height
                .to_pixels(window.rem_size());
            assert!(
                (pill.bounds().size.height - height).abs() < px(1.)
                    && pill.bounds().right() <= page.right() + px(1.),
                "the pill is its drawn height, inside the page at {at:?}: {:?}",
                pill.bounds()
            );
        });
        none_sent(&desk, &format!("looking at the seats at {at:?}"));
    }
}
