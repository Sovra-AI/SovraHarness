//! The edges between the panes: dragged, moved with the arrow keys, put back with a
//! double click, and never squeezing the conversation out of a smaller window.
use super::*;
use sovra_core::{
    code::panes::PaneSizes,
    models::{ModelEvent, ModelPreferences},
};

fn width(window: &gpui_kit::Window, id: &'static str) -> gpui_kit::Pixels {
    window.find(id).bounds().size.width
}

fn drag(window: &mut gpui_kit::Window, edge: &'static str, by: f32, cx: &mut gpui_kit::App) {
    let grip = window.find(edge).bounds().center();
    window.drag(grip, point(grip.x + px(by), grip.y), cx);
    window.render_frame(cx);
    window.render_frame(cx);
}

fn saved(desk: &Desk) -> Option<PaneSizes> {
    desk.drain()
        .into_iter()
        .filter_map(|command| match command {
            Command::Models(ModelCommand::SetCodePanes { sizes }) => Some(sizes),
            _ => None,
        })
        .last()
}

#[gpui_kit::test]
fn the_projects_list_is_dragged_wider_and_the_width_is_kept(cx: &mut TestAppContext) {
    let desk = two_projects(cx, (1600., 900., 100));
    let before = desk.draw(cx, |window, cx| {
        open_list(window, cx);
        window.render_frame(cx);
        width(window, "code-session-list")
    });
    desk.drain();
    desk.draw(cx, |window, cx| {
        drag(window, "code-edge-projects", 96., cx);
        let now = width(window, "code-session-list");
        assert!(
            (now - before - px(96.)).abs() < px(2.),
            "{before:?} → {now:?}"
        );
    });
    let sizes = saved(&desk).expect("the width is saved once the edge is let go");
    // Saved for the next window: the same width from the preferences alone.
    let next = two_projects(cx, (1600., 900., 100));
    next.events
        .send_blocking(Event::Models(ModelEvent::PreferencesChanged(
            ModelPreferences {
                code_panes: sizes,
                ..ModelPreferences::default()
            },
        )))
        .expect("the window listens");
    settle(cx);
    next.draw(cx, |window, cx| {
        open_list(window, cx);
        window.render_frame(cx);
        window.render_frame(cx);
        let now = width(window, "code-session-list");
        assert!(
            (now - before - px(96.)).abs() < px(2.),
            "{before:?} → {now:?}"
        );
        window.double_click("code-edge-projects", cx);
        window.render_frame(cx);
        assert!((width(window, "code-session-list") - before).abs() < px(2.));
    });
    // With the keyboard: Tab reaches the edge, and the arrows move it.
    for _ in 0..60 {
        let there = next.draw(cx, |window, cx| {
            window.render_frame(cx);
            window.find("code-edge-projects").focused() == Some(true)
        });
        if there {
            break;
        }
        next.draw(cx, |window, cx| window.press("tab", cx));
    }
    next.draw(cx, |window, cx| {
        assert_eq!(
            window.find("code-edge-projects").focused(),
            Some(true),
            "Tab reaches the edge"
        );
        window.press("right", cx);
        window.press("right", cx);
        window.render_frame(cx);
        let now = width(window, "code-session-list");
        assert!(
            (now - before - px(32.)).abs() < px(2.),
            "{before:?} → {now:?}"
        );
        window.press("home", cx);
        window.render_frame(cx);
        assert!((width(window, "code-session-list") - before).abs() < px(2.));
    });
}

#[gpui_kit::test]
fn a_dragged_pane_never_pushes_the_conversation_out(cx: &mut TestAppContext) {
    for at in [
        (1000., 700., 100),
        (1280., 820., 100),
        (2560., 1440., 100),
        (2560., 1440., 200),
    ] {
        let desk = two_projects(cx, at);
        desk.draw(cx, |window, cx| {
            open_list(window, cx);
            window.render_frame(cx);
            window.render_frame(cx);
            if window.try_find("code-edge-projects").is_none() {
                return;
            }
            drag(window, "code-edge-projects", 5_000., cx);
            let area = window.find("code-session-area").bounds();
            let chat = window.find("code-composer").bounds();
            let least = px(400. * f32::from(at.2) / 100.);
            assert!(
                chat.right() <= area.right() + px(1.) && chat.size.width >= least - px(40.),
                "the conversation keeps its room at {at:?}: {chat:?} in {area:?}"
            );
            drag(window, "code-edge-projects", -5_000., cx);
            assert!(
                width(window, "code-session-list") >= px(170. * f32::from(at.2) / 100.),
                "the list stays readable at {at:?}"
            );
        });
    }
}

#[gpui_kit::test]
fn files_and_more_have_edges_of_their_own(cx: &mut TestAppContext) {
    let desk = two_projects(cx, (1900., 1000., 100));
    desk.draw(cx, |window, cx| {
        window.render_frame(cx);
        window.render_frame(cx);
        let files = width(window, "code-files");
        drag(window, "code-edge-files", 80., cx);
        assert!((width(window, "code-files") - files - px(80.)).abs() < px(2.));
        window.click("code-more", cx);
        window.render_frame(cx);
        window.render_frame(cx);
        let more = width(window, "code-strip-scroll");
        // More is at the right: its edge is pulled to the left to widen it.
        drag(window, "code-edge-chat", -100., cx);
        let now = width(window, "code-strip-scroll");
        assert!((now - more - px(100.)).abs() < px(2.), "{more:?} → {now:?}");
    });
}

#[gpui_kit::test]
fn a_narrow_window_has_one_pane_and_no_edges(cx: &mut TestAppContext) {
    for at in [SIZES[0], SIZES[3]] {
        let desk = two_projects(cx, at);
        desk.draw(cx, |window, cx| {
            open_list(window, cx);
            window.render_frame(cx);
            for edge in ["code-edge-projects", "code-edge-files", "code-edge-chat"] {
                assert!(window.try_find(edge).is_none(), "{edge} at {at:?}");
            }
        });
    }
}
