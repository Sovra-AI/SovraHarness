//! A screen made from a description stays usable in any window: every control is
//! inside the pane, and what it wants to see can be read and allowed.

use gpui_kit::component::{Root, Theme, ThemeMode};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AppContext as _, ScrollDelta, TestAppContext, point, px, size};
use sovra_core::artifacts::{Artifact, ArtifactDraft, ArtifactEvent, ArtifactKind, ArtifactSource};
use sovra_core::mcp::ToolAccess;
use sovra_core::models::InterfaceScale;
use sovra_core::screens::{ScreenCommand, ScreenEvent, ScreenSpec, UNKEPT_SCREEN_MESSAGE};
use sovra_core::{Command, Event, NavTab, Timestamp};
use sovra_runtime::Client;
use sovra_ui::{Shell, design};

fn screen() -> Artifact {
    let spec = ScreenSpec::new(
        "Shows every open case and what is due this week.",
        "<h1>Cases</h1>",
        "",
        "",
        Vec::new(),
    )
    .expect("a plain heading is a valid screen");
    Artifact::from_draft(
        "cases".into(),
        ArtifactDraft {
            title: "My open court cases with a name that is long enough to be cut".into(),
            kind: ArtifactKind::Screen,
            language: String::new(),
            content: spec.to_content(),
            source: ArtifactSource {
                message_id: UNKEPT_SCREEN_MESSAGE.into(),
                ..ArtifactSource::default()
            },
        },
        Timestamp(1),
    )
}

#[gpui_kit::test]
fn a_saved_screen_opens_from_its_card_and_asks_first_in_any_window(cx: &mut TestAppContext) {
    for mode in [ThemeMode::Dark, ThemeMode::Light] {
        for (width, height, scale) in [(640., 420., 100), (2560., 1440., 100), (640., 420., 200)] {
            let where_ = format!("{width}×{height} at {scale}% {mode:?}");
            let (client, commands, events) = Client::loopback();
            cx.update(|cx| {
                sovra_ui::init(client, cx);
                Theme::change(mode, None, cx);
                design::set_interface_scale(InterfaceScale::from_percent(scale), cx);
            });
            let mut shell = None;
            let window = cx.open_window(size(px(width), px(height)), |window, cx| {
                let view = cx.new(|cx| Shell::new(0, window, cx));
                shell = Some(view.clone());
                Root::new(view, window, cx)
            });
            let shell = shell.unwrap();
            let settle = |cx: &mut TestAppContext| {
                cx.executor()
                    .advance_clock(std::time::Duration::from_millis(16));
                cx.run_until_parked();
            };
            events
                .send_blocking(Event::Artifacts(ArtifactEvent::Loaded(vec![screen()])))
                .unwrap();
            settle(cx);
            cx.update_window(window.into(), |_, window, cx| {
                shell.update(cx, |shell, cx| shell.select_tab(NavTab::Artifacts, cx));
                window.render_frame(cx);
                let blurb = window.find(("artifact-blurb", 0usize));
                let words = blurb.label().unwrap_or_default();
                assert!(
                    words.contains("every open case") && !words.contains("html"),
                    "a card shows code at {where_}: {words}"
                );
                shell.update(cx, |shell, cx| shell.open_artifact("cases", cx));
                window.render_frame(cx);
            })
            .unwrap();
            let mut asked = None;
            while let Ok(command) = commands.try_recv() {
                if let Command::Screens(ScreenCommand::Open { id, request_id, .. }) = command {
                    asked = Some((id, request_id));
                }
            }
            let (id, request_id) = asked.expect("the runtime is asked to open it");
            events
                .send_blocking(Event::Screens(ScreenEvent::NeedsPermission {
                    request_id,
                    id,
                    sources: vec![(
                        "Your open cases".into(),
                        "Court records".into(),
                        ToolAccess::Reads,
                    )],
                }))
                .unwrap();
            settle(cx);
            cx.update_window(window.into(), |_, window, cx| {
                window.render_frame(cx);
                let pane = window.find("screen-pane").bounds();
                assert!(
                    pane.right() <= px(width) + px(1.) && pane.bottom() <= px(height) + px(1.),
                    "the pane leaves the window at {where_}: {pane:?}"
                );
                // Beside the chat in a wide window, Full size gives it the whole body and
                // Show the chat puts it back. A small window shows it over the chat already.
                if width >= 2000. {
                    window.click("screen-full", cx);
                    window.render_frame(cx);
                    let full = window.find("screen-pane").bounds();
                    assert!(
                        full.size.width > pane.size.width * 1.5,
                        "Full size leaves the chat beside it at {where_}: {full:?} from {pane:?}"
                    );
                    window.click("screen-full", cx);
                    window.render_frame(cx);
                    assert_eq!(window.find("screen-pane").bounds(), pane, "{where_}");
                } else {
                    assert!(window.try_find("screen-full").is_none(), "{where_}");
                }
                for control in [
                    "screen-keep",
                    "screen-code",
                    "screen-remove",
                    "screen-close",
                    "screen-allow",
                    "screen-sealed-box",
                ] {
                    for _ in 0..40 {
                        let bounds = window.find(control).bounds();
                        if bounds.bottom() <= pane.bottom() && bounds.top() >= pane.top() {
                            break;
                        }
                        let step = if bounds.top() < pane.top() { 40. } else { -40. };
                        window.scroll(
                            "screen-pane",
                            ScrollDelta::Pixels(point(px(0.), px(step))),
                            cx,
                        );
                        window.render_frame(cx);
                    }
                    let found = window.find(control);
                    let bounds = found.bounds();
                    assert!(
                        bounds.left() >= pane.left() - px(1.)
                            && bounds.right() <= pane.right() + px(1.)
                            && bounds.bottom() <= pane.bottom() + px(1.)
                            && found.visible(),
                        "{control} is cut off at {where_}: {bounds:?} in {pane:?}"
                    );
                }
                // The last control checked is in view: the sealed box explains itself in
                // the guide, the same promise the Plugins page makes.
                window.click("screen-sealed-box", cx);
                // Back to the top, where Close is.
                for _ in 0..40 {
                    window.scroll(
                        "screen-pane",
                        ScrollDelta::Pixels(point(px(0.), px(40.))),
                        cx,
                    );
                }
                window.render_frame(cx);
                window.click("screen-close", cx);
                window.render_frame(cx);
                assert!(window.try_find("screen-pane").is_none(), "{where_}");
                window.remove_window();
            })
            .unwrap();
            assert_eq!(
                cx.opened_url().as_deref(),
                Some(sovra_core::screens::SCREEN_SAFETY_GUIDE),
                "Sealed box opens the screens guide"
            );
        }
    }
}
