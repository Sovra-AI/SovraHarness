//! Personal knowledge actions remain reachable and retain drafts during capture.

#![allow(
    clippy::unwrap_used,
    reason = "headless UI fixtures fail loudly when the scripted runtime is gone"
)]

use gpui_kit::component::{Root, Theme, ThemeMode};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    App, AppContext as _, ElementId, ScrollDelta, TestAppContext, Window, point, px, size,
};
use sovra_core::{
    Command, EpisodeId, Event, FactId, MemoryAction, MemoryActivity, MemoryCommand, MemoryEvent,
    MemoryJob, MemoryJobState, MemoryOverview, MemoryPage, MemoryReviewEvent, MemoryReviewResult,
    NavTab, Timestamp,
    models::{InterfaceScale, ModelEvent, ModelPreferences},
};
use sovra_runtime::Client;
use sovra_ui::{Shell, design};

pub(super) fn settle(cx: &mut TestAppContext) {
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(16));
    cx.run_until_parked();
}

pub(super) fn request(commands: &async_channel::Receiver<Command>) -> MemoryCommand {
    std::iter::from_fn(|| commands.try_recv().ok())
        .find_map(|command| match command {
            Command::Memory(command) => Some(command),
            _ => None,
        })
        .expect("a memory action")
}

pub(super) fn respond(
    events: &async_channel::Sender<Event>,
    request_id: u64,
    result: MemoryReviewResult,
) {
    events
        .send_blocking(Event::Memory(MemoryEvent::Review(MemoryReviewEvent {
            request_id,
            result: Ok(result),
        })))
        .expect("the memory review fixture is accepted");
}

fn page(failed: usize) -> MemoryPage {
    MemoryPage {
        overview: Some(MemoryOverview {
            current: 3,
            waiting: 2,
            working: 1,
            failed,
            recent_activity: (0..8)
                .map(|index| MemoryActivity {
                    episode_id: EpisodeId(format!("episode:{index}")),
                    session_id: "fixture".into(),
                    created_at: Timestamp(index),
                    state: MemoryJobState::Complete,
                    saved: 0,
                    error: None,
                })
                .collect(),
            ..Default::default()
        }),
        ..Default::default()
    }
}

fn on_the_bar(id: &ElementId) -> bool {
    ["explore-query", "explore-settings"]
        .into_iter()
        .any(|there| *id == ElementId::from(there))
}

pub(super) fn reveal(window: &mut Window, id: impl Into<ElementId>, cx: &mut App) {
    let id = id.into();
    for _ in 0..100 {
        window.render_frame(cx);
        let item = window.find(id.clone());
        let bounds = item.bounds();
        let mut viewport = window.find("sovra-knowledge-view").bounds();
        // What lies under the floating search box is not in sight.
        if let Some(bar) = window.try_find("knowledge-search-bar") {
            let bar = bar.bounds();
            // With large text in a low window it scrolls away with the page.
            if bar.top() >= viewport.top() - px(1.) && on_the_bar(&id) {
                return;
            }
            let hidden = (bar.bottom() - viewport.top()).max(px(0.));
            viewport.origin.y += hidden;
            viewport.size.height -= hidden;
        }
        assert!(
            bounds.left() >= viewport.left() && bounds.right() <= viewport.right(),
            "{id:?} overflows: {bounds:?}"
        );
        let taller_than_pane =
            bounds.bottom() - bounds.top() >= viewport.bottom() - viewport.top() - px(1.);
        let on_screen = bounds.top() < viewport.bottom() && bounds.bottom() > viewport.top();
        let contained = bounds.top() >= viewport.top() - px(1.)
            && bounds.bottom() <= viewport.bottom() + px(1.);
        // A 600-character excerpt is taller than the 640×420 window at 200% text.
        // It is reachable when the pane shows part of it. Shorter controls must sit fully inside.
        if item.visible() && (contained || (taller_than_pane && on_screen)) {
            return;
        }
        let delta = if bounds.top() < viewport.top() {
            viewport.top() - bounds.top() + px(1.)
        } else {
            viewport.bottom() - bounds.bottom() - px(1.)
        };
        window.scroll(
            "sovra-knowledge-view",
            ScrollDelta::Pixels(point(px(0.), delta)),
            cx,
        );
    }
    let last = window.find(id.clone());
    let viewport = window.find("sovra-knowledge-view").bounds();
    panic!(
        "{id:?} must be reachable (visible={}, bounds={:?}, viewport={:?})",
        last.visible(),
        last.bounds(),
        viewport
    );
}

#[gpui_kit::test]
fn personal_knowledge_saves_retries_and_preserves_drafts_at_every_size(cx: &mut TestAppContext) {
    for (width, height, scale) in [(640., 420., 100), (2560., 1440., 100), (640., 420., 200)] {
        for mode in [ThemeMode::Dark, ThemeMode::Light] {
            let (client, commands, events) = Client::loopback();
            cx.update(|cx| {
                sovra_ui::init(client, cx);
                design::set_interface_scale(InterfaceScale::from_percent(scale), cx);
                Theme::change(mode, None, cx);
            });
            let window = cx.open_window(size(px(width), px(height)), |window, cx| {
                let shell = cx.new(|cx| {
                    let mut shell = Shell::new(0, window, cx);
                    shell.select_tab(NavTab::Knowledge, cx);
                    shell
                });
                Root::new(shell, window, cx)
            });
            events
                .send_blocking(Event::Models(ModelEvent::Loaded {
                    connections: vec![],
                    preferences: ModelPreferences::default(),
                }))
                .unwrap();
            // The settings bring a text size of their own, so it is set after them.
            settle(cx);
            cx.update(|cx| {
                design::set_interface_scale(InterfaceScale::from_percent(scale), cx);
            });
            // The home page asks for its own few newest details first.
            let newest = request(&commands);
            respond(
                &events,
                newest.request_id,
                MemoryReviewResult::Page(MemoryPage::default()),
            );
            settle(cx);
            cx.update_window(window.into(), |_, window, cx| {
                crate::knowledge_support::open(window, "knowledge-memories", cx);
                assert_eq!(window.find("knowledge-title").label(), Some("About you"));
            })
            .unwrap();
            let load = request(&commands);
            assert_ne!(load.request_id, newest.request_id);
            respond(&events, load.request_id, MemoryReviewResult::Page(page(1)));
            settle(cx);
            cx.update_window(window.into(), |_, window, cx| {
                window.render_frame(cx);
                assert!(window.try_find("file-index-panel").is_none());
                reveal(window, "memory-activity-toggle", cx);
                window.click("memory-activity-toggle", cx);
                window.render_frame(cx);
                for (id, label) in [
                    ("memory-total-current", "3 details saved"),
                    (
                        "memory-total-pending",
                        "3 messages waiting to be read, or being read",
                    ),
                    ("memory-total-failed", "1 message could not be read"),
                ] {
                    reveal(window, id, cx);
                    assert_eq!(window.find(id).label(), Some(label));
                }
                for index in 0..8usize {
                    reveal(window, ("memory-activity-source", index), cx);
                    assert!(
                        window
                            .find(("memory-activity-source", index))
                            .label()
                            .unwrap()
                            .contains("nothing new in it")
                    );
                }
                reveal(window, "memory-retry-failed", cx);
                window.click("memory-retry-failed", cx);
            })
            .unwrap();
            let retry = request(&commands);
            assert_eq!(retry.action, MemoryAction::RetryFailed);
            respond(&events, retry.request_id, MemoryReviewResult::Retried(1));
            settle(cx);
            let reload = request(&commands);
            respond(
                &events,
                reload.request_id,
                MemoryReviewResult::Page(page(0)),
            );
            settle(cx);
            cx.update_window(window.into(), |_, window, cx| {
                window.render_frame(cx);
                assert!(window.try_find("memory-retry-failed").is_none());
                reveal(window, "memory-part-close", cx);
                window.click("memory-part-close", cx);
                window.render_frame(cx);
                reveal(window, "memory-note-input", cx);
                window.click("memory-note-input", cx);
                window.input("I prefer short answers", cx);
            })
            .unwrap();
            events
                .send_blocking(Event::Memory(MemoryEvent::Processed(MemoryJob {
                    episode_id: EpisodeId("episode:background".into()),
                    state: MemoryJobState::Complete,
                    attempts: 1,
                    error: None,
                    fact_ids: vec![],
                    candidates: vec![],
                    extraction_model: Some("fixture".into()),
                })))
                .unwrap();
            settle(cx);
            // The list follows what was read meanwhile; the words stay.
            let follows = request(&commands);
            assert!(matches!(follows.action, MemoryAction::List(_)));
            respond(
                &events,
                follows.request_id,
                MemoryReviewResult::Page(page(0)),
            );
            settle(cx);
            cx.update_window(window.into(), |_, window, cx| {
                reveal(window, "memory-add-save", cx);
                window.click("memory-add-save", cx);
                window.render_frame(cx);
                assert_eq!(window.find("memory-add-save").disabled(), Some(true));
            })
            .unwrap();
            let save = request(&commands);
            assert!(
                matches!(save.action, MemoryAction::Remember(note) if note.text == "I prefer short answers")
            );
            respond(
                &events,
                save.request_id,
                MemoryReviewResult::Changed(FactId("fact:note".into())),
            );
            settle(cx);
            let reload = request(&commands);
            respond(
                &events,
                reload.request_id,
                MemoryReviewResult::Page(page(0)),
            );
            settle(cx);
            cx.update_window(window.into(), |_, window, cx| {
                window.render_frame(cx);
                assert!(
                    window
                        .find("memory-action-notice")
                        .label()
                        .unwrap()
                        .starts_with("Saved exactly")
                );
                // The box stays, and is empty for the next one.
                reveal(window, "memory-add-save", cx);
                window.click("memory-add-save", cx);
                window.render_frame(cx);
                assert!(
                    window
                        .find("memory-action-problem")
                        .label()
                        .unwrap()
                        .starts_with("Write something first")
                );
            })
            .unwrap();
        }
    }
}

/// The last search the page sent: an answer to any other one is dropped.
fn explore(
    commands: &async_channel::Receiver<Command>,
) -> sovra_core::knowledge_analysis::ExploreRequest {
    std::iter::from_fn(|| commands.try_recv().ok())
        .filter_map(|command| match command {
            Command::Explore(request) => Some(request),
            _ => None,
        })
        .last()
        .expect("a search")
}

#[gpui_kit::test]
fn knowledge_starts_with_search_and_readable_results_at_every_size(cx: &mut TestAppContext) {
    use sovra_core::knowledge_analysis::{Excerpt, Exploration};
    let saved =
        |name: &str, text: &str| Excerpt::artifact(name.into(), Timestamp(1), name.into(), text, 0);
    for (width, height, scale) in [
        (640., 420., 100),
        (1280., 800., 100),
        (2560., 1440., 100),
        (640., 420., 200),
    ] {
        for mode in [ThemeMode::Dark, ThemeMode::Light] {
            let (client, commands, events) = Client::loopback();
            cx.update(|cx| {
                sovra_ui::init(client, cx);
                design::set_interface_scale(InterfaceScale::from_percent(scale), cx);
                Theme::change(mode, None, cx);
            });
            let window = cx.open_window(size(px(width), px(height)), |window, cx| {
                let shell = cx.new(|cx| {
                    let mut shell = Shell::new(0, window, cx);
                    shell.select_tab(NavTab::Knowledge, cx);
                    shell
                });
                Root::new(shell, window, cx)
            });
            settle(cx);
            let wide = width > 1000.;
            cx.update_window(window.into(), |_, window, cx| {
                for id in ["explore-query", "explore-settings", "knowledge-add"] {
                    window.render_frame(cx);
                    assert!(window.find(id).visible(), "{id} is there at once");
                }
                assert!(window.try_find("open-knowledge-map").is_none());
                assert!(window.try_find("knowledge-auto-overview").is_none());
                assert!(
                    window.try_find("knowledge-folder-status").is_none(),
                    "no line that says nothing"
                );
                window.click("explore-query", cx);
                window.input("my CV", cx);
            })
            .unwrap();
            // Nobody has to press anything.
            cx.executor()
                .advance_clock(std::time::Duration::from_millis(320));
            settle(cx);
            let request = explore(&commands);
            assert_eq!(request.query, "my CV");
            let result = Exploration::from_excerpts(
                vec![
                    saved(
                        "Profile",
                        "Professional resume and employment history, my CV.",
                    ),
                    saved("Parcel", "My parcel weighs 0.5 kg."),
                    saved("Letter with my CV", "My letter weighs 500 g."),
                ],
                &request.options,
                &sovra_core::LocalZone::utc(),
                vec!["Folders \u{b7} One folder could not be read.".into()],
            )
            .unwrap();
            events
                .send_blocking(Event::Explored {
                    request_id: request.id,
                    result: Ok(result),
                })
                .unwrap();
            settle(cx);
            cx.update_window(window.into(), |_, window, cx| {
                window.render_frame(cx);
                window.render_frame(cx);
                assert!(window.find("explore-query").visible());
                reveal(window, "explore-status", cx);
                assert_eq!(
                    window.find("explore-status").label(),
                    Some("3 things found for \u{201c}my CV\u{201d}")
                );
                for choice in 0..6usize {
                    reveal(window, ("explore-filter", choice), cx);
                }
                for place in 0..3usize {
                    reveal(window, ("explore-source", place), cx);
                }
                reveal(window, ("explore-source", 0usize), cx);
                assert!(
                    window
                        .find(("explore-source", 0usize))
                        .label()
                        .unwrap()
                        .contains("CV")
                );
                window.click(("explore-source", 0usize), cx);
                window.render_frame(cx);
                window.render_frame(cx);
                assert_eq!(window.try_find("explore-beside").is_some(), wide);
                for id in [
                    ElementId::from("explore-close"),
                    ("explore-source-provenance", 0usize).into(),
                    ("explore-source-wording", 0usize).into(),
                    ("explore-artifact", 0usize).into(),
                ] {
                    reveal(window, id, cx);
                }
                reveal(window, ("explore-summary", 0usize), cx);
                assert_eq!(
                    window.find(("explore-summary", 0usize)).label(),
                    Some("Your folders: One folder could not be read.")
                );
                assert!(window.try_find("explore-map-count").is_none());
                reveal(window, "explore-analysis", cx);
                window.click("explore-analysis", cx);
                window.render_frame(cx);
                for id in ["explore-map-count", "explore-map", "explore-map-all"] {
                    reveal(window, id, cx);
                }
                reveal(window, ("explore-connection", 0usize), cx);
                reveal(window, ("explore-map-source", 1usize), cx);
                window.click(("explore-map-source", 1usize), cx);
                window.render_frame(cx);
                reveal(window, "explore-line-wording", cx);
                reveal(window, "explore-line-check", cx);
                // The options, from any place on the page.
                reveal(window, "explore-settings", cx);
                window.click("explore-settings", cx);
                window.render_frame(cx);
                window.render_frame(cx);
                for language in 0..8usize {
                    reveal(window, ("explorer-language", language), cx);
                }
                reveal(window, ("explorer-window", 2usize), cx);
                reveal(window, "explore-expert", cx);
                window.click("explore-expert", cx);
                window.render_frame(cx);
                reveal(window, "explore-rules-told", cx);
                reveal(window, "explore-settings-json", cx);
                reveal(window, "explore-settings", cx);
                window.click("explore-settings", cx);
                // And a search that finds nothing.
                window.render_frame(cx);
                reveal(window, "explore-query", cx);
                window.click("explore-query", cx);
                window.press("end", cx);
                window.input(" nowhere", cx);
                window.press("enter", cx);
            })
            .unwrap();
            settle(cx);
            let request = explore(&commands);
            assert_eq!(request.query, "my CV nowhere");
            events
                .send_blocking(Event::Explored {
                    request_id: request.id,
                    result: Ok(Exploration {
                        readings: vec![],
                        shared: vec![],
                        notices: vec![],
                    }),
                })
                .unwrap();
            settle(cx);
            cx.update_window(window.into(), |_, window, cx| {
                window.render_frame(cx);
                for id in [
                    "explore-status",
                    "explore-nothing-where",
                    "explore-nothing-help",
                    "explore-add-folder",
                ] {
                    reveal(window, id, cx);
                }
            })
            .unwrap();
        }
    }
}
