//! What stands beside and under the Cockpit's card at every size: the rail of
//! files and changes, the conversation, and the screen with no session in front.

use super::*;

/// The parts of the rail and of the conversation, in reading order.
const PARTS: [&str; 5] = [
    "code-cockpit-rail",
    "code-cockpit-files",
    "code-cockpit-changes",
    "code-cockpit-talk",
    "code-cockpit-conversation",
];

/// Opens the files and changes where they are one line under the card: a page
/// with room beside the card shows them there already.
fn open_rail(window: &mut gpui_kit::Window, cx: &mut gpui_kit::App) {
    if window.try_find("code-cockpit-rail-toggle").is_some() {
        reveal(window, "code-cockpit", "code-cockpit-rail-toggle", cx);
        window.click("code-cockpit-rail-toggle", cx);
        window.render_frame(cx);
    }
}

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
                open_rail(window, cx);
                for part in PARTS {
                    reveal(window, "code-cockpit", part, cx);
                    inside(window, part, &format!("at {at:?}"));
                }
                // Sovra reads no test results yet, so nothing is said of checks.
                assert!(window.try_find("code-cockpit-checks").is_none());
                assert_eq!(
                    label(window, "code-cockpit-talk"),
                    "Conversation · every session, in time order"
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
        // One line there, which opens in place: the card and the box keep the room.
        assert!(window.try_find("code-cockpit-files").is_none());
        let line = label(window, "code-cockpit-rail-toggle");
        assert!(
            line.starts_with("No files edited · ") && line.ends_with(" Show the files"),
            "{line}"
        );
        window.click("code-cockpit-rail-toggle", cx);
        window.render_frame(cx);
        assert!(window.try_find("code-cockpit-files").is_some());
        assert!(
            label(window, "code-cockpit-rail-toggle").ends_with("Hide the files"),
            "{}",
            label(window, "code-cockpit-rail-toggle")
        );
        reveal(window, "code-cockpit", "code-cockpit-rail-toggle", cx);
        window.click("code-cockpit-rail-toggle", cx);
        window.render_frame(cx);
        assert!(window.try_find("code-cockpit-files").is_none());
    });
    none_sent(&desk, "opening the files");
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

/// What was saved for `id` arrives: nothing, or why it could not be read.
fn peeked(desk: &Desk, id: &str, error: Option<&str>, cx: &mut TestAppContext) {
    desk.deliver(
        CodeEvent::Peeked {
            session_id: id.into(),
            transcript: None,
            error: error.map(Into::into),
        },
        cx,
    );
}

/// How often the page asked for what was saved for `id` since the last look.
fn asked_for(desk: &Desk, id: &str) -> usize {
    desk.drain()
        .into_iter()
        .filter(|command| {
            matches!(
                command,
                Command::Code(CodeCommand::Peek { session_id }) if session_id == id
            )
        })
        .count()
}

/// Brings a part of the conversation onto the screen by scrolling the page
/// alone: these states are short, so they must fit the conversation's room
/// without a second scroll inside it.
fn read(window: &mut gpui_kit::Window, id: &'static str, cx: &mut gpui_kit::App) {
    reveal(window, "code-cockpit", id, cx);
    inside(window, id, "in the conversation");
}

#[gpui_kit::test]
fn the_conversation_says_loading_nothing_and_what_went_wrong_at_every_size(
    cx: &mut TestAppContext,
) {
    const WHY: &str = "The saved conversation could not be read.";
    for at in SIZES {
        let desk = desk(cx, at);
        desk.draw(cx, open_cockpit);
        // Nothing waits: the second session is put in front from the list. It
        // has not run since Sovra started, so what was saved for it is read.
        desk.draw(cx, |window, cx| {
            reveal(window, "code-cockpit", "code-cockpit-calm-row-two", cx);
            window.click("code-cockpit-calm-row-two", cx);
            for _ in 0..3 {
                window.render_frame(cx);
            }
            assert!(in_front(window, "two"), "{at:?}");
            read(window, "code-cockpit-talk-empty", cx);
            assert_eq!(
                label(window, "code-cockpit-talk-empty"),
                "Loading the conversation…",
                "{at:?}"
            );
        });
        assert_eq!(asked_for(&desk, "two"), 1, "asked once at {at:?}");

        // Nothing was saved for it.
        peeked(&desk, "two", None, cx);
        desk.draw(cx, |window, cx| {
            read(window, "code-cockpit-talk-empty", cx);
            assert_eq!(
                label(window, "code-cockpit-talk-empty"),
                "Nothing said yet.",
                "{at:?}"
            );
            assert!(window.try_find("code-cockpit-talk-problem").is_none());
        });

        // It could not be read: what happened, why, and two ways on.
        peeked(&desk, "two", Some(WHY), cx);
        desk.draw(cx, |window, cx| {
            window.render_frame(cx);
            assert_eq!(
                label(window, "code-cockpit-talk-problem"),
                format!("Sovra could not load this conversation. {WHY}"),
                "{at:?}"
            );
            assert!(window.try_find("code-cockpit-talk-empty").is_none());
            inside(window, "code-cockpit-talk-problem", &format!("at {at:?}"));
            read(window, "code-cockpit-talk-problem-open", cx);
            read(window, "code-cockpit-talk-retry", cx);
            window.click("code-cockpit-talk-retry", cx);
            for _ in 0..3 {
                window.render_frame(cx);
            }
            // The press is seen to have done something.
            assert_eq!(
                label(window, "code-cockpit-talk-empty"),
                "Loading the conversation…",
                "{at:?}"
            );
            assert!(window.try_find("code-cockpit-talk-problem").is_none());
        });
        assert_eq!(asked_for(&desk, "two"), 1, "asked again at {at:?}");

        // The same answer again is still an answer: the way on comes back.
        peeked(&desk, "two", Some(WHY), cx);
        desk.draw(cx, |window, cx| {
            window.render_frame(cx);
            read(window, "code-cockpit-talk-retry", cx);
            window.click("code-cockpit-talk-retry", cx);
        });
        assert_eq!(asked_for(&desk, "two"), 1, "and again at {at:?}");
        peeked(&desk, "two", None, cx);
        desk.draw(cx, |window, cx| {
            window.render_frame(cx);
            assert!(window.try_find("code-cockpit-talk-problem").is_none());
            assert_eq!(
                label(window, "code-cockpit-talk-empty"),
                "Nothing said yet.",
                "{at:?}"
            );
        });
    }
}

#[gpui_kit::test]
fn a_project_with_no_sessions_offers_to_start_one_at_every_size(cx: &mut TestAppContext) {
    for at in SIZES {
        let desk = desk(cx, at);
        desk.deliver(
            CodeEvent::Projects(sovra_core::code::projects::ProjectChoice {
                chosen: Some("/projects/blog".into()),
                hidden: Vec::new(),
                ..Default::default()
            }),
            cx,
        );
        desk.drain();
        desk.draw(cx, open_cockpit);
        desk.draw(cx, |window, cx| {
            assert_eq!(
                label(window, "code-cockpit-calm-heading"),
                "No sessions yet",
                "{at:?}"
            );
            assert_eq!(
                label(window, "code-cockpit-calm-line"),
                "Say what you want done below.",
                "{at:?}"
            );
            assert!(window.try_find("code-cockpit-calm-rows").is_none());
            assert!(window.try_find("code-cockpit-card").is_none());
            // The box the line names is there, and the form with every choice
            // is one press away under its own name.
            for part in [
                "code-cockpit-calm-heading",
                "code-cockpit-calm-line",
                "code-cockpit-start-line",
                "code-cockpit-start-send",
                "code-cockpit-calm-new",
            ] {
                reveal(window, "code-cockpit", part, cx);
                inside(window, part, &format!("at {at:?}"));
            }
            assert_eq!(label(window, "code-cockpit-calm-new"), "New session");
            window.click("code-cockpit-calm-new", cx);
            for _ in 0..3 {
                window.render_frame(cx);
            }
            assert!(
                window.try_find("code-new-agent-prompt").is_some(),
                "the form to start a session opens at {at:?}"
            );
            assert!(window.try_find("code-cockpit").is_none());
        });
    }
}

#[gpui_kit::test]
fn a_rail_under_the_card_says_how_many_more_files_there_are(cx: &mut TestAppContext) {
    let edits = |desk: &Desk, cx: &mut TestAppContext| {
        desk.starts("one", cx);
        for n in 0..9 {
            let path = format!("src/garden/bed-{n}.ts");
            let mut edit = step(&format!("d{n}"), &format!("Edit {path}"));
            edit.state = CallState::Done;
            edit.change = Some(FileChange::between(&path, None, "x"));
            desk.asks("one", edit, cx);
        }
        desk.asks("one", step("c1", "Run the tests: npm test"), cx);
        desk.drain();
    };
    // Under the card the list is short, and says what it leaves out.
    for at in [SIZES[0], SIZES[3]] {
        let desk = desk(cx, at);
        edits(&desk, cx);
        desk.draw(cx, open_cockpit);
        desk.draw(cx, |window, cx| {
            assert!(
                label(window, "code-cockpit-rail-toggle").starts_with("Files edited 9 · "),
                "the line says how many at {at:?}: {}",
                label(window, "code-cockpit-rail-toggle")
            );
            open_rail(window, cx);
            assert_eq!(
                label(window, "code-cockpit-files"),
                "Files edited: 9",
                "{at:?}"
            );
            reveal(window, "code-cockpit", "code-cockpit-files-more", cx);
            inside(window, "code-cockpit-files-more", &format!("at {at:?}"));
            assert_eq!(
                label(window, "code-cockpit-files-more"),
                "and 3 more files",
                "{at:?}"
            );
            assert!(window.try_find("code-cockpit-file-5").is_some());
            assert!(window.try_find("code-cockpit-file-6").is_none());
        });
    }
    // Beside the card there is room for all of them.
    let desk = desk(cx, SIZES[1]);
    edits(&desk, cx);
    desk.draw(cx, open_cockpit);
    desk.draw(cx, |window, _| {
        assert!(window.try_find("code-cockpit-file-8").is_some());
        assert!(window.try_find("code-cockpit-files-more").is_none());
    });
}
