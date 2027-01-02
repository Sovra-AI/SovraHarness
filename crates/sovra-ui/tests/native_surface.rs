//! Headless check that a places map, a picture and a chart share one native surface.

use gpui_kit::component::{Root, Theme, ThemeMode};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AppContext as _, ScrollDelta, TestAppContext, point, px, size};
use sovra_core::{AgUiWidget, ChartKind, ChartValue, Command, Event, MapPlace, UiComponent};
use sovra_runtime::Client;
use sovra_ui::Shell;

/// 1×1 PNG. The surface shows it only because these bytes are a real picture.
const MALL_PNG: &[u8] = &[
    137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 1, 0, 0, 0, 1, 8, 6, 0,
    0, 0, 31, 21, 196, 137, 0, 0, 0, 13, 73, 68, 65, 84, 120, 218, 99, 252, 207, 192, 80, 15, 0, 4,
    133, 1, 128, 132, 169, 140, 33, 0, 0, 0, 0, 73, 69, 78, 68, 174, 66, 96, 130,
];

#[gpui_kit::test]
fn places_image_and_chart_show_in_both_themes(cx: &mut TestAppContext) {
    let (client, commands, events) = Client::loopback();
    cx.update(|cx| sovra_ui::init(client, cx));
    let mut shell = None;
    let window = cx.open_window(size(px(1280.), px(1800.)), |window, cx| {
        let view = cx.new(|cx| Shell::new(0, window, cx));
        shell = Some(view.clone());
        Root::new(view, window, cx)
    });
    let shell = shell.expect("shell");
    events
        .send_blocking(Event::AgUiSurface {
            session_id: sovra_core::WorkspaceState::new(0).session_id,
            widget: AgUiWidget::Components {
                surface_id: "places".into(),
                version: 1,
                components: fixture(),
            },
        })
        .expect("surface event");
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(16));
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        for mode in [ThemeMode::Dark, ThemeMode::Light] {
            Theme::change(mode, Some(window), cx);
            window.render_frame(cx);
            for id in [
                "place-open-0-0-0",
                "place-open-0-0-1",
                "place-area-0-0-1",
                "place-note-0-0-0",
                "place-note-0-0-2",
                "place-marker-0-0-0",
                "place-marker-0-0-1",
                "surface-image-0-1",
                "surface-image-0-3",
                "surface-chart-title-0-2",
                "surface-chart-label-0-2-0",
                "surface-chart-label-0-2-1",
            ] {
                reveal(window, id, cx);
            }
            let central = label(window, "place-open-0-0-0");
            let jungceylon = label(window, "place-open-0-0-1");
            let patong = label(window, "place-area-0-0-1");
            let hours = label(window, "place-note-0-0-0");
            let boat = label(window, "place-open-0-0-2");
            let souvenirs = label(window, "place-note-0-0-2");
            let image = label(window, "surface-image-0-1");
            let missing = label(window, "surface-image-0-3");
            let title = label(window, "surface-chart-title-0-2");
            let floresta = label(window, "surface-chart-label-0-2-0");
            let festival = label(window, "surface-chart-label-0-2-1");
            let central_at = window.find("place-marker-0-0-0").bounds();
            let jung_at = window.find("place-marker-0-0-1").bounds();
            let map_bounds = window.find("place-map-0-0").bounds();
            println!(
                "theme={mode:?} central={central:?} jungceylon={jungceylon:?} patong={patong:?} image={image:?} missing={missing:?} title={title:?} floresta={floresta:?} festival={festival:?} map_bounds={map_bounds:?} central_bounds={central_at:?} jung_bounds={jung_at:?}"
            );
            assert_eq!(central, "Central Phuket");
            assert_eq!(jungceylon, "Jungceylon");
            assert_eq!(patong, "Patong");
            assert!(hours.contains("11:00"), "hours stay with the place: {hours}");
            assert_eq!(boat, "Boat Avenue");
            assert!(
                souvenirs.contains("Local souvenirs"),
                "an unlocated place keeps its description: {souvenirs}"
            );
            assert_eq!(image, "Central Phuket mall");
            assert_eq!(missing, "Missing mall photo");
            assert_eq!(title, "Shops compared");
            assert_eq!(floresta, "Floresta");
            assert_eq!(festival, "Festival");
            assert_ne!(
                central_at, jung_at,
                "different coordinates must land on different markers"
            );
            for marker in [central_at, jung_at] {
                assert!(
                    marker.origin.x >= map_bounds.origin.x - px(1.)
                        && marker.origin.y >= map_bounds.origin.y - px(1.)
                        && marker.bottom_right().x <= map_bounds.bottom_right().x + px(1.)
                        && marker.bottom_right().y <= map_bounds.bottom_right().y + px(1.),
                    "marker {marker:?} must stay inside map bounds {map_bounds:?}"
                );
            }
            assert!(
                window.try_find("place-attribution-0-0").is_some(),
                "OpenStreetMap attribution must be visible"
            );
            assert!(
                window.try_find("place-marker-0-0-2").is_none(),
                "a place without coordinates is listed, not plotted"
            );
        }
        reveal(window, "place-zoom-in-0-0", cx);
        window.click("place-zoom-in-0-0", cx);
        window.render_frame(cx);
        assert!(
            window.try_find("place-zoom-reset-0-0").is_some(),
            "zooming in reveals Fit reset control"
        );
        window.click("place-zoom-reset-0-0", cx);
        window.render_frame(cx);
        assert!(
            window.try_find("place-zoom-reset-0-0").is_none(),
            "resetting zoom hides Fit control"
        );

        // Scroll wheel over the map zooms in/out and reveals Fit.
        reveal(window, "place-map-0-0", cx);
        window.scroll("place-map-0-0", ScrollDelta::Lines(point(0., 1.)), cx);
        window.render_frame(cx);
        assert!(
            window.try_find("place-zoom-reset-0-0").is_some(),
            "scrolling up over the map zooms in and reveals Fit"
        );
        window.scroll("place-map-0-0", ScrollDelta::Lines(point(0., -1.)), cx);
        window.render_frame(cx);
        assert!(
            window.try_find("place-zoom-reset-0-0").is_none(),
            "scrolling back down restores default zoom and hides Fit"
        );

        // Dragging inside the map pans the pins and reveals Fit.
        let before_drag = window.find("place-marker-0-0-0").bounds();
        let map_box = window.find("place-map-0-0").bounds();
        let drag_start = point(
            map_box.origin.x + px(140.),
            map_box.origin.y + px(180.),
        );
        let drag_end = point(
            map_box.origin.x + px(260.),
            map_box.origin.y + px(150.),
        );
        window.drag(drag_start, drag_end, cx);
        window.render_frame(cx);
        let after_drag = window.find("place-marker-0-0-0").bounds();
        assert!(
            after_drag.origin.x > before_drag.origin.x + px(20.),
            "dragging right must move pin right: before={before_drag:?} after={after_drag:?}"
        );
        assert!(
            after_drag.origin.y < before_drag.origin.y - px(5.),
            "dragging up must move pin up: before={before_drag:?} after={after_drag:?}"
        );
        assert!(
            window.try_find("place-zoom-reset-0-0").is_some(),
            "panning reveals Fit reset control"
        );
        window.click("place-zoom-reset-0-0", cx);
        window.render_frame(cx);
        let after_reset = window.find("place-marker-0-0-0").bounds();
        assert!(
            (after_reset.origin.x - before_drag.origin.x).abs() < px(2.)
                && (after_reset.origin.y - before_drag.origin.y).abs() < px(2.),
            "Fit must restore original pin position: before={before_drag:?} after={after_reset:?}"
        );
        assert!(
            window.try_find("place-zoom-reset-0-0").is_none(),
            "Fit hides itself after resetting pan"
        );

        // Clicking a pin selects its callout without starting a drag.
        reveal(window, "place-marker-0-0-0", cx);
        window.click("place-marker-0-0-0", cx);
        window.render_frame(cx);
        assert!(
            window.try_find("place-callout-0-0").is_some(),
            "selecting a pin reveals the callout card"
        );
        assert!(
            window.try_find("place-zoom-reset-0-0").is_none(),
            "clicking a pin must not pan the map"
        );
        reveal(window, "place-open-0-0-0", cx);
        window.click("place-open-0-0-0", cx);
    })
    .expect("window");
    let tile_event = Event::MapTileLoaded {
        coord: sovra_core::map::TileCoord {
            z: 10,
            x: 791,
            y: 489,
        },
        png: Some(MALL_PNG.to_vec()),
    };
    events.send_blocking(tile_event).expect("tile event");
    // Places without any coordinates must not render an empty map box.
    events
        .send_blocking(Event::AgUiSurface {
            session_id: sovra_core::WorkspaceState::new(0).session_id,
            widget: AgUiWidget::Components {
                surface_id: "unlocated".into(),
                version: 1,
                components: vec![UiComponent::Places {
                    places: vec![MapPlace {
                        name: "Mystery Cafe".into(),
                        area: "Old Town".into(),
                        description: "No coordinates yet.".into(),
                        latitude_micro: None,
                        longitude_micro: None,
                    }],
                }],
            },
        })
        .expect("unlocated surface event");
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(16));
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        let unlocated_surface = shell.read(cx).workspace().messages.len() - 1;
        let map_id = format!("place-map-{unlocated_surface}0-0");
        assert!(
            window.try_find(element_id(&map_id)).is_none(),
            "all-unlocated places must not draw an empty map box"
        );
    })
    .expect("window unlocated check");
    let dispatched = std::iter::from_fn(|| commands.try_recv().ok())
        .find(|command| matches!(command, Command::RunPrompt { .. }));
    let Some(Command::RunPrompt { prompt, .. }) = dispatched else {
        panic!("choosing a place must send a message");
    };
    assert_eq!(prompt, "Central Phuket");
    let stored = shell.read_with(cx, |shell, _| {
        let user = shell
            .workspace()
            .messages
            .iter()
            .rev()
            .find(|message| message.role == sovra_core::MessageRole::User)
            .expect("the choice is stored");
        assert_eq!(user.text, "Central Phuket");
        user.text.clone()
    });
    println!("place activation sent only {prompt:?}; stored user text {stored:?}");
    println!("native surface test passed");
}

/// The AI names the places, and **Ask about this place** sends a message in the person's
/// name. A name that looks like a shortcut must not start the skill behind it.
#[gpui_kit::test]
fn asking_about_a_place_never_starts_what_it_is_called(cx: &mut TestAppContext) {
    let (client, commands, events) = Client::loopback();
    cx.update(|cx| sovra_ui::init(client, cx));
    let window = cx.open_window(size(px(1280.), px(1200.)), |window, cx| {
        let view = cx.new(|cx| Shell::new(0, window, cx));
        Root::new(view, window, cx)
    });
    events
        .send_blocking(Event::AgUiSurface {
            session_id: sovra_core::WorkspaceState::new(0).session_id,
            widget: AgUiWidget::Components {
                surface_id: "places".into(),
                version: 1,
                components: vec![UiComponent::Places {
                    places: vec![MapPlace {
                        name: "/pay-bills now".into(),
                        area: "Old Town".into(),
                        description: "Open all day.".into(),
                        latitude_micro: Some(7_875_000),
                        longitude_micro: Some(98_375_000),
                    }],
                }],
            },
        })
        .expect("surface event");
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(16));
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        reveal(window, "place-marker-0-0-0", cx);
        window.click("place-marker-0-0-0", cx);
        window.render_frame(cx);
        reveal(window, "place-callout-ask-0-0-0", cx);
        window.click("place-callout-ask-0-0-0", cx);
    })
    .expect("window");
    let asked = std::iter::from_fn(|| commands.try_recv().ok()).find_map(|command| match command {
        Command::RunPrompt { prompt, .. } => Some(prompt),
        _ => None,
    });
    assert_eq!(asked.as_deref(), Some("Tell me about pay-bills now"));
}

/// The same place in the list under the map, where its name is the button. A place without
/// a position on the map has only this one.
#[gpui_kit::test]
fn the_name_of_a_place_in_the_list_never_starts_what_it_is_called(cx: &mut TestAppContext) {
    let (client, commands, events) = Client::loopback();
    cx.update(|cx| sovra_ui::init(client, cx));
    let window = cx.open_window(size(px(1280.), px(1200.)), |window, cx| {
        let view = cx.new(|cx| Shell::new(0, window, cx));
        Root::new(view, window, cx)
    });
    events
        .send_blocking(Event::AgUiSurface {
            session_id: sovra_core::WorkspaceState::new(0).session_id,
            widget: AgUiWidget::Components {
                surface_id: "places".into(),
                version: 1,
                components: vec![UiComponent::Places {
                    places: vec![MapPlace {
                        name: "/pay-bills now".into(),
                        area: "Old Town".into(),
                        description: "Open all day.".into(),
                        latitude_micro: None,
                        longitude_micro: None,
                    }],
                }],
            },
        })
        .expect("surface event");
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(16));
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        reveal(window, "place-open-0-0-0", cx);
        window.click("place-open-0-0-0", cx);
    })
    .expect("window");
    let asked = std::iter::from_fn(|| commands.try_recv().ok()).find_map(|command| match command {
        Command::RunPrompt { prompt, .. } => Some(prompt),
        _ => None,
    });
    let asked = asked.expect("the person's message is sent");
    assert!(
        !asked.trim_start().starts_with('/'),
        "the AI's name for a place was sent as a shortcut: {asked}"
    );
}

/// A button the AI made is the same: it shows what it sends, and neither is a shortcut.
#[gpui_kit::test]
fn a_button_the_ai_made_never_starts_what_it_is_called(cx: &mut TestAppContext) {
    let (client, commands, events) = Client::loopback();
    cx.update(|cx| sovra_ui::init(client, cx));
    let window = cx.open_window(size(px(1280.), px(1200.)), |window, cx| {
        let view = cx.new(|cx| Shell::new(0, window, cx));
        Root::new(view, window, cx)
    });
    events
        .send_blocking(Event::AgUiSurface {
            session_id: sovra_core::WorkspaceState::new(0).session_id,
            widget: AgUiWidget::Components {
                surface_id: "next".into(),
                version: 1,
                components: vec![UiComponent::Button {
                    label: "/pay-bills now, or use /pay-bills later".into(),
                    action_id: "pay".into(),
                    disabled: false,
                }],
            },
        })
        .expect("surface event");
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(16));
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        reveal(window, "surface-action-0-0", cx);
        assert_eq!(
            label(window, "surface-action-0-0"),
            "pay-bills now, or use pay-bills later"
        );
        window.click("surface-action-0-0", cx);
    })
    .expect("window");
    let asked = std::iter::from_fn(|| commands.try_recv().ok()).find_map(|command| match command {
        Command::RunPrompt { prompt, .. } => Some(prompt),
        _ => None,
    });
    assert_eq!(
        asked.as_deref(),
        Some("pay-bills now, or use pay-bills later")
    );
}

fn fixture() -> Vec<UiComponent> {
    vec![
        UiComponent::Places {
            places: vec![
                MapPlace {
                    name: "Central Phuket".into(),
                    area: "Phuket Town".into(),
                    description: "Floresta and Festival, joined by a skywalk. Open 11:00–22:00."
                        .into(),
                    latitude_micro: Some(7_875_000),
                    longitude_micro: Some(98_375_000),
                },
                MapPlace {
                    name: "Jungceylon".into(),
                    area: "Patong".into(),
                    description:
                        "In Patong, with a food court and an evening square. Open 11:00–22:00."
                            .into(),
                    latitude_micro: Some(7_750_000),
                    longitude_micro: Some(98_250_000),
                },
                MapPlace {
                    name: "Boat Avenue".into(),
                    area: "Chalong".into(),
                    description: "Local souvenirs, better than the malls for gifts.".into(),
                    latitude_micro: None,
                    longitude_micro: None,
                },
            ],
        },
        UiComponent::Image {
            name: "Central Phuket mall".into(),
            bytes: Some(MALL_PNG.to_vec()),
        },
        UiComponent::Chart {
            title: "Shops compared".into(),
            kind: ChartKind::Bar,
            values: vec![
                ChartValue {
                    label: "Floresta".into(),
                    value_milli: 120_000,
                },
                ChartValue {
                    label: "Festival".into(),
                    value_milli: 80_000,
                },
            ],
        },
        UiComponent::Image {
            name: "Missing mall photo".into(),
            bytes: Some(vec![1, 2, 3]),
        },
    ]
}

fn element_id(id: &str) -> gpui_kit::SharedString {
    gpui_kit::SharedString::from(id.to_owned())
}

fn label(window: &gpui_kit::Window, id: &str) -> String {
    window.find(element_id(id)).label().unwrap_or("").to_owned()
}

fn reveal(window: &mut gpui_kit::Window, id: &str, cx: &mut gpui_kit::App) {
    for _ in 0..40 {
        window.render_frame(cx);
        if window.find(element_id(id)).visible() {
            return;
        }
        let bounds = window.find(element_id(id)).bounds();
        let pane = window.find("chat-scroll-area").bounds();
        let delta = if bounds.top() < pane.top() {
            pane.top() - bounds.top()
        } else {
            pane.bottom() - bounds.bottom()
        };
        window.scroll(
            "chat-scroll-area",
            ScrollDelta::Pixels(point(px(0.), delta)),
            cx,
        );
    }
    panic!("{id} must be visible");
}
