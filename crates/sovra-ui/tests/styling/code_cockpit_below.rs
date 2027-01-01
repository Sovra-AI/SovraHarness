//! What stands beside and under the Cockpit's card at every size: the rail of
//! files and changes, the conversation, and the screen with no session in front.

use super::*;

/// The parts of the rail and of the conversation, in reading order.
const PARTS: [&str; 6] = [
    "code-cockpit-rail",
    "code-cockpit-files",
    "code-cockpit-checks",
    "code-cockpit-changes",
    "code-cockpit-talk",
    "code-cockpit-conversation",
];

fn inside(window: &gpui_kit::Window, id: &'static str, what: &str) {
    let page = window.find("code-cockpit").bounds();
    let part = window.find(id).bounds();
    assert!(
        part.left() >= page.left() - px(1.) && part.right() <= page.right() + px(1.),
        "{id} is inside the page {what}: {part:?} in {page:?}"
    );
}

#[gpui_kit::test]
fn the_rail_and_the_conversation_fit_at_every_size(cx: &mut TestAppContext) {
    for at in SIZES {
        for mode in [ThemeMode::Light, ThemeMode::Dark] {
            let (desk, _) = six(cx, at);
            cx.update(|cx| Theme::change(mode, None, cx));
            desk.draw(cx, open_cockpit);
            desk.draw(cx, |window, cx| {
                for part in PARTS {
                    reveal(window, "code-cockpit", part, cx);
                    inside(window, part, &format!("at {at:?}"));
                }
                assert_eq!(
                    label(window, "code-cockpit-talk"),
                    "Conversation · only #1 Claude"
                );
                let talk = window.find("code-cockpit-conversation").bounds();
                assert!(
                    talk.size.height >= px(64.),
                    "the conversation keeps room to be read at {at:?}: {talk:?}"
                );
                let cap = design::tokens(cx)
                    .layout
                    .page_width
                    .to_pixels(window.rem_size());
                assert!(
                    talk.size.width <= cap + px(1.),
                    "the conversation is no wider than a page is read at, at {at:?}"
                );
            });
            none_sent(&desk, &format!("looking at the page at {at:?}"));
        }
    }
}

#[gpui_kit::test]
fn cockpit_has_the_three_parts_of_the_mockup(cx: &mut TestAppContext) {
    // An ordinary window, and a wide one: the rail stands beside the card, the
    // conversation under it.
    for at in [SIZES[1], SIZES[2]] {
        let desk = cockpit(cx, at);
        desk.draw(cx, |window, _| {
            let focus = window.find("code-cockpit-focus").bounds();
            let card = window.find("code-cockpit-card").bounds();
            let rail = window.find("code-cockpit-rail").bounds();
            let talk = window.find("code-cockpit-conversation").bounds();
            let page = window.find("code-cockpit").bounds();
            assert!(
                rail.left() >= card.right() - px(1.),
                "the rail is beside the card at {at:?}: {rail:?} and {card:?}"
            );
            assert!(
                (rail.right() - page.right()).abs() <= px(1.),
                "at the page's far edge at {at:?}: {rail:?} in {page:?}"
            );
            assert!(focus.bottom() <= card.top() + px(1.));
            assert!(
                talk.top() >= card.bottom() - px(1.) && talk.right() <= rail.left() + px(1.),
                "the conversation is under the card at {at:?}: {talk:?}"
            );
        });
    }
    // A narrow window has no room beside the card: the rail is under it.
    let desk = cockpit(cx, SIZES[0]);
    desk.draw(cx, |window, cx| {
        reveal(window, "code-cockpit", "code-cockpit-rail", cx);
        let card = window.find("code-cockpit-card").bounds();
        let rail = window.find("code-cockpit-rail").bounds();
        assert!(
            rail.top() >= card.bottom() - px(1.),
            "under the card: {rail:?} and {card:?}"
        );
    });
}

#[gpui_kit::test]
fn all_sessions_lists_every_session_at_every_size(cx: &mut TestAppContext) {
    for at in SIZES {
        let desk = cockpit(cx, at);
        desk.draw(cx, |window, cx| {
            window.click("code-cockpit-all", cx);
            for _ in 0..3 {
                window.render_frame(cx);
            }
            assert_eq!(label(window, "code-cockpit-calm-heading"), "All sessions");
            assert_eq!(label(window, "code-cockpit-calm-line"), "4 waiting on you.");
            for id in ["one", "two", "three", "four", "five", "six"] {
                let row = format!("code-cockpit-calm-row-{id}");
                reveal(window, "code-cockpit", row.clone(), cx);
                let page = window.find("code-cockpit").bounds();
                let bounds = window.find(row.clone()).bounds();
                assert!(
                    bounds.left() >= page.left() - px(1.)
                        && bounds.right() <= page.right() + px(1.),
                    "{row} is inside the page at {at:?}: {bounds:?} in {page:?}"
                );
            }
            assert!(window.try_find("code-cockpit-card").is_none());
            reveal(window, "code-cockpit", "code-cockpit-head", cx);
            window.click("code-cockpit-head", cx);
            for _ in 0..3 {
                window.render_frame(cx);
            }
            assert!(in_front(window, "one"), "{at:?}");
        });
        none_sent(&desk, &format!("looking at all sessions at {at:?}"));
    }
}
