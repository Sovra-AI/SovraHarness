use super::*;
use gpui_kit::{
    ScrollDelta, TestAppContext,
    component::{Root, Theme, ThemeMode},
    point, size,
    test::{TestEventExt as _, TestWindowExt as _},
};
use sovra_core::{NavTab, models::InterfaceScale};
use sovra_runtime::Client;
use std::sync::Arc;

fn example() -> MapPage {
    let mut page = MapPage::default();
    page.hubs();
    let root = page.node(
        Layer::Files,
        "root:one".into(),
        "Observatory",
        "Granted folder",
    );
    page.member(Layer::Files, &root);
    page.branch(
        &root,
        Some(Branch::Files {
            root: "one".into(),
            after: String::new(),
        }),
    );
    let id = page.node(
        Layer::Artifacts,
        "artifact:one".into(),
        "Starling readings",
        "Saved table",
    );
    page.member(Layer::Artifacts, &id);
    page.subject(&id, "Starling", Layer::Artifacts);
    page.link(&id, &root, "cites", false);
    page
}
#[test]
fn linked_layout_preserves_neighbours_in_a_large_scene() {
    let mut page = MapPage::default();
    page.hubs();
    for i in 0..10_000 {
        let layer = Layer::ALL[i % Layer::ALL.len()];
        let id = page.node(layer, format!("record:{i}"), format!("Record {i}"), "");
        page.member(layer, &id);
        if i > 0 {
            page.link(&id, &format!("record:{}", i - 1), "cites", false);
        }
    }
    let scene = Scene::build(&page, true);
    assert_eq!(scene.nodes.len(), 10_000 + Layer::ALL.len());
    assert_eq!(scene.edges.len(), 19_999);
    assert!(
        scene
            .nodes
            .iter()
            .all(|n| n.x.is_finite() && n.y.is_finite())
    );
    let index = scene.by_id["record:5000"];
    let shown = scene.visible(&BTreeSet::new(), Some(index), false, true);
    assert_eq!(shown.iter().filter(|v| **v).count(), 3);
    for key in ["record:4999", "record:5000", "record:5001"] {
        assert!(shown[scene.by_id[key]]);
    }
}

fn check_hover(shell: &Entity<Shell>, window: &mut Window, cx: &mut gpui_kit::App) {
    let state = &shell.read(cx).knowledge_map;
    let indices = &state.scene.by_id;
    let artifact = indices["artifact:one"];
    let topic = indices["topic:starling"];
    let root = indices["root:one"];
    let hub = indices[&Layer::Artifacts.hub()];
    let files = indices[&Layer::Files.hub()];
    let records = state.visible_nodes;
    let dot = &state.scene.nodes[artifact];
    let position = state.frame.unwrap().to_screen(state.camera, dot.x, dot.y);
    window.pointer_move(position, None, cx);
    window.render_frame(cx);
    let state = &shell.read(cx).knowledge_map;
    let h = state
        .hover
        .as_ref()
        .expect("a painted dot responds without clicking");
    assert_eq!(h.node, artifact);
    assert_eq!(h.neighbours, BTreeSet::from([root, topic, hub]));
    assert!(!h.includes(files), "two hops away");
    assert_eq!(state.visible_nodes, records);
    assert!(state.selected.is_none());

    let empty = window.find("knowledge-map-canvas").bounds().origin
        + point(Pixels::from(3.), Pixels::from(3.));
    window.pointer_move(empty, None, cx);
    window.render_frame(cx);
    assert!(shell.read(cx).knowledge_map.hover.is_none());

    window.click("atlas-filters", cx);
    window.render_frame(cx);
    window.click("atlas-membership", cx);
    window.click(("atlas-layer", Layer::Files as usize), cx);
    window.render_frame(cx);
    window.hover(("atlas-label", artifact), cx);
    window.render_frame(cx);
    assert_eq!(
        shell
            .read(cx)
            .knowledge_map
            .hover
            .as_ref()
            .unwrap()
            .neighbours,
        BTreeSet::from([topic])
    );
    window.click(("atlas-label", artifact), cx);
    window.render_frame(cx);
    window.hover(("atlas-label", hub), cx);
    window.render_frame(cx);
    let state = &shell.read(cx).knowledge_map;
    assert_eq!(state.selected_index(), Some(artifact));
    let h = state
        .hover
        .as_ref()
        .expect("label hover previews an isolated hub");
    assert_eq!(h.node, hub);
    assert!(h.neighbours.is_empty());
    window.hover("atlas-close", cx);
    window.render_frame(cx);
    assert!(shell.read(cx).knowledge_map.hover.is_none());
    assert_eq!(
        shell.read(cx).knowledge_map.selected_index(),
        Some(artifact)
    );

    window.click("atlas-clear", cx);
    window.click(("atlas-layer", Layer::Files as usize), cx);
    window.click("atlas-membership", cx);
    window.click("atlas-filters", cx);
    window.render_frame(cx);
}

#[gpui_kit::test]
fn knowledge_map_fits_the_pane_and_expands_through_the_native_controls(cx: &mut TestAppContext) {
    for (width, height, scale, mode) in [
        (640., 420., 200, ThemeMode::Light),
        (2560., 1440., 100, ThemeMode::Dark),
    ] {
        let (client, commands, _events) = Client::loopback();
        cx.update(|cx| {
            crate::init(client, cx);
            design::set_interface_scale(InterfaceScale::from_percent(scale), cx);
            Theme::change(mode, None, cx);
        });
        let retained = Rc::new(std::cell::OnceCell::new());
        let capture = retained.clone();
        let window = cx.open_window(
            size(Pixels::from(width), Pixels::from(height)),
            move |window, cx| {
                let shell = cx.new(|cx| {
                    let mut shell = Shell::new(0, window, cx);
                    shell.select_tab(NavTab::Knowledge, cx);
                    shell
                });
                capture.set(shell.clone()).ok().unwrap();
                Root::new(shell, window, cx)
            },
        );
        let shell = retained.get().unwrap();
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            shell.update(cx, |shell, cx| {
                shell.open_knowledge(crate::knowledge_view::KnowledgePlace::Map, cx);
            });
            window.render_frame(cx);
            window.render_frame(cx);
            for _ in 0..10 {
                let button = window.find("open-knowledge-map");
                let bounds = button.bounds();
                let pane = window.find("sovra-knowledge-view").bounds();
                if button.visible()
                    && bounds.top() >= pane.top()
                    && bounds.bottom() <= pane.bottom()
                {
                    break;
                }
                window.scroll(
                    "sovra-knowledge-view",
                    ScrollDelta::Pixels(point(Pixels::ZERO, pane.center().y - bounds.center().y)),
                    cx,
                );
                window.render_frame(cx);
            }
            window.click("open-knowledge-map", cx);
            window.render_frame(cx);
            let request = std::iter::from_fn(|| commands.try_recv().ok())
                .find_map(|c| {
                    if let Command::KnowledgeMap(r) = c {
                        Some(r)
                    } else {
                        None
                    }
                })
                .unwrap();
            assert_eq!(request.branch, Branch::Overview);
            shell.update(cx, |s, cx| {
                s.observe_knowledge_map(
                    &Event::KnowledgeMapped {
                        request_id: request.id,
                        result: Ok(Arc::new(example())),
                    },
                    cx,
                );
            });
            window.render_frame(cx);
            window.render_frame(cx);
            let canvas = window.find("knowledge-map-canvas").bounds();
            let pane = window.find("all-knowledge-map").bounds();
            assert!(canvas.size.width >= Pixels::from(width) * 0.95);
            assert!(canvas.top() >= pane.top() && canvas.bottom() <= pane.bottom());
            let minimum_share = if scale == 200 { 0.45 } else { 0.85 };
            assert!(
                canvas.size.height >= pane.size.height * minimum_share,
                "{canvas:?} inside {pane:?}"
            );
            assert!(window.find("atlas-fit").visible());
            assert!(window.try_find("sovra-sidebar").is_none());

            if scale == 100 {
                check_hover(shell, window, cx);
            }
            let map = &shell.read(cx).knowledge_map;
            let projects = map.scene.by_id[&Layer::Projects.hub()];
            assert!(map.shown[projects], "projects are visible by default");
            let floats = ["atlas-bar", "atlas-zoom"].map(|id| window.find(id).bounds());
            let label = (0..map.scene.nodes.len())
                .find(|&i| {
                    window.try_find(("atlas-label", i)).is_some_and(|label| {
                        let at = label.bounds().center();
                        label.visible() && !floats.iter().any(|float| float.contains(&at))
                    })
                })
                .expect("one drawn label");
            let anchor = window.find(("atlas-label", label)).bounds().center();
            let frame = map.frame.unwrap();
            let before = frame.to_screen(map.camera, 500., 500.);
            window.scroll(
                ("atlas-label", label),
                ScrollDelta::Lines(point(0., 3.)),
                cx,
            );
            window.render_frame(cx);
            let zoomed = shell.read(cx).knowledge_map.camera;
            assert!((zoomed.zoom - design::tokens(cx).graph.zoom_step).abs() < f32::EPSILON);
            let after = frame.to_screen(zoomed, 500., 500.);
            let expected = anchor + (before - anchor) * zoomed.zoom;
            assert!(
                (after.x - expected.x).abs() < Pixels::from(1.),
                "{width}: {after:?}, expected {expected:?} at {anchor:?}"
            );
            assert!(
                (after.y - expected.y).abs() < Pixels::from(1.),
                "{width}: {after:?}, expected {expected:?} at {anchor:?}"
            );
            window.scroll(
                "knowledge-map-canvas",
                ScrollDelta::Pixels(point(Pixels::ZERO, -window.line_height())),
                cx,
            );
            window.render_frame(cx);
            assert!(shell.read(cx).knowledge_map.camera.zoom < zoomed.zoom);
            assert_eq!(window.find("knowledge-map-canvas").bounds(), canvas);
            window.click("atlas-fit", cx);
            window.render_frame(cx);
            assert_eq!(shell.read(cx).knowledge_map.camera, Viewport::default());
            window.click("atlas-filters", cx);
            window.render_frame(cx);
            if scale == 200 {
                assert!(window.find("atlas-filter-scroll").visible());
                window.click("atlas-filters", cx);
                window.render_frame(cx);
                assert_eq!(window.find("knowledge-map-canvas").bounds(), canvas);
                return;
            }
            window.click("atlas-list", cx);
            window.render_frame(cx);
            let index = shell.read(cx).knowledge_map.scene.by_id["root:one"];
            window.click(("atlas-record", index), cx);
            window.render_frame(cx);
            assert!(window.find("atlas-inspector-scroll").visible());
            window.click("atlas-expand", cx);
            let request = std::iter::from_fn(|| commands.try_recv().ok())
                .find_map(|c| {
                    if let Command::KnowledgeMap(r) = c {
                        Some(r)
                    } else {
                        None
                    }
                })
                .unwrap();
            assert!(matches!(request.branch,Branch::Files{root,..} if root=="one"));
            let mut next = MapPage::default();
            next.file("one", "starling", "Starling.txt");
            shell.update(cx, |s, cx| {
                s.observe_knowledge_map(
                    &Event::KnowledgeMapped {
                        request_id: request.id,
                        result: Ok(Arc::new(next)),
                    },
                    cx,
                );
            });
            window.render_frame(cx);
            assert!(
                shell
                    .read(cx)
                    .knowledge_map
                    .data
                    .nodes
                    .contains_key("artifact:one")
            );
            assert!(
                shell
                    .read(cx)
                    .knowledge_map
                    .data
                    .nodes
                    .contains_key("file:starling")
            );
            window.click(("atlas-layer", Layer::Files as usize), cx);
            window.render_frame(cx);
            assert!(shell.read(cx).knowledge_map.selected.is_none());
            window.click("atlas-close", cx);
            window.render_frame(cx);
            assert!(window.try_find("open-knowledge-map").is_some());
        })
        .unwrap();
    }
}

/// The whole map, open in a window and still waiting for its first answer.
struct Opened {
    shell: Entity<Shell>,
    window: gpui_kit::AnyWindowHandle,
    commands: async_channel::Receiver<Command>,
    _events: async_channel::Sender<Event>,
}

impl Opened {
    fn new(width: f32, height: f32, scale: u16, mode: ThemeMode, cx: &mut TestAppContext) -> Self {
        let (client, commands, events) = Client::loopback();
        cx.update(|cx| {
            crate::init(client, cx);
            design::set_interface_scale(InterfaceScale::from_percent(scale), cx);
            Theme::change(mode, None, cx);
        });
        let retained = Rc::new(std::cell::OnceCell::new());
        let capture = retained.clone();
        let window = cx.open_window(
            size(Pixels::from(width), Pixels::from(height)),
            move |window, cx| {
                let shell = cx.new(|cx| {
                    let mut shell = Shell::new(0, window, cx);
                    shell.select_tab(NavTab::Knowledge, cx);
                    shell.open_knowledge_map(cx);
                    shell
                });
                capture.set(shell.clone()).ok().unwrap();
                Root::new(shell, window, cx)
            },
        );
        Self {
            shell: retained.get().unwrap().clone(),
            window: window.into(),
            commands,
            _events: events,
        }
    }
    fn on_screen<T>(
        &self,
        cx: &mut TestAppContext,
        does: impl FnOnce(&mut Window, &mut gpui_kit::App) -> T,
    ) -> T {
        cx.update_window(self.window, |_, window, cx| {
            window.render_frame(cx);
            let result = does(window, cx);
            window.render_frame(cx);
            result
        })
        .unwrap()
    }
    fn request(&self) -> MapRequest {
        self.maybe_request().expect("the map asks for something")
    }
    fn maybe_request(&self) -> Option<MapRequest> {
        std::iter::from_fn(|| self.commands.try_recv().ok()).find_map(|command| match command {
            Command::KnowledgeMap(request) => Some(request),
            _ => None,
        })
    }
    fn hears(&self, event: &Event, cx: &mut TestAppContext) {
        self.shell.update(cx, |shell, cx| {
            shell.observe_knowledge_map(event, cx);
        });
    }
    fn answer(&self, result: Result<MapPage, &str>, cx: &mut TestAppContext) -> Branch {
        let request = self.request();
        self.hears(
            &Event::KnowledgeMapped {
                request_id: request.id,
                result: result.map(Arc::new).map_err(ToOwned::to_owned),
            },
            cx,
        );
        request.branch
    }
}

/// Somebody was added to the people a person knows.
fn elsewhere() -> Event {
    Event::Connections(sovra_core::connections::ConnectionEvent::PeopleChanged(
        sovra_core::people::PeopleBook::default(),
    ))
}

#[gpui_kit::test]
fn a_change_elsewhere_keeps_the_points_the_zoom_and_what_is_open(cx: &mut TestAppContext) {
    let map = Opened::new(1280., 800., 100, ThemeMode::Light, cx);
    assert_eq!(map.answer(Ok(example()), cx), Branch::Overview);
    map.on_screen(cx, |window, cx| {
        window.click("atlas-in", cx);
        map.shell.update(cx, |shell, _| {
            let state = &mut shell.knowledge_map;
            let root = state.scene.by_id["root:one"];
            state.select_index(root);
        });
        window.render_frame(cx);
        window.click("atlas-expand", cx);
    });
    let mut files = MapPage::default();
    files.file("one", "starling", "Starling.txt");
    assert!(matches!(map.answer(Ok(files), cx), Branch::Files { .. }));
    let camera = map
        .shell
        .read_with(cx, |shell, _| shell.knowledge_map.camera);
    assert!(camera.zoom > 1.);

    map.hears(&elsewhere(), cx);
    map.on_screen(cx, |window, _| {
        assert!(window.find("atlas-show-new").visible());
    });
    assert!(map.maybe_request().is_none(), "nothing is asked by itself");
    map.shell.read_with(cx, |shell, _| {
        let state = &shell.knowledge_map;
        assert!(state.data.nodes.contains_key("file:starling"));
        assert_eq!(state.camera, camera);
        assert_eq!(state.selected.as_deref(), Some("root:one"));
    });

    // What is new comes with the points a person had added, once it is whole.
    map.on_screen(cx, |window, cx| window.click("atlas-show-new", cx));
    let mut newer = example();
    newer.node(Layer::Artifacts, "artifact:two".into(), "Second", "");
    assert_eq!(map.answer(Ok(newer), cx), Branch::Overview);
    map.shell.read_with(cx, |shell, _| {
        let state = &shell.knowledge_map;
        assert!(state.data.nodes.contains_key("file:starling"));
        assert!(!state.data.nodes.contains_key("artifact:two"), "not half");
    });
    let mut files = MapPage::default();
    files.file("one", "starling", "Starling.txt");
    assert!(matches!(map.answer(Ok(files), cx), Branch::Files { .. }));
    map.shell.read_with(cx, |shell, _| {
        let state = &shell.knowledge_map;
        assert!(state.data.nodes.contains_key("file:starling"));
        assert!(state.data.nodes.contains_key("artifact:two"));
        assert_eq!(state.camera, camera);
        assert_eq!(state.selected.as_deref(), Some("root:one"));
    });
    map.on_screen(cx, |window, _| {
        assert!(window.try_find("atlas-show-new").is_none());
    });
}

#[gpui_kit::test]
fn what_goes_on_is_told_and_can_be_stopped_and_tried_again(cx: &mut TestAppContext) {
    let map = Opened::new(1280., 800., 100, ThemeMode::Dark, cx);
    map.on_screen(cx, |window, cx| {
        let status = window.find("atlas-status");
        assert_eq!(status.role(), Some(gpui_kit::Role::Status));
        assert_eq!(status.label(), Some("Looking up what Sovra knows…"));
        window.click("atlas-stop", cx);
    });
    map.request();
    map.on_screen(cx, |window, cx| {
        assert_eq!(
            window.find("atlas-status").label(),
            Some("Stopped. What is drawn already stays.")
        );
        window.click("atlas-retry", cx);
    });
    assert_eq!(
        map.answer(Err("The library is busy."), cx),
        Branch::Overview
    );
    map.on_screen(cx, |window, cx| {
        let failed = window.find("atlas-status");
        assert_eq!(failed.role(), Some(gpui_kit::Role::Alert));
        assert!(failed.label().unwrap().contains("The library is busy."));
        window.click("atlas-retry", cx);
    });
    assert_eq!(map.answer(Ok(example()), cx), Branch::Overview);
    // A part that cannot be read leaves the rest as it is, and is tried alone.
    map.on_screen(cx, |window, cx| {
        map.shell.update(cx, |shell, _| {
            let state = &mut shell.knowledge_map;
            let root = state.scene.by_id["root:one"];
            state.select_index(root);
        });
        window.render_frame(cx);
        window.click("atlas-expand", cx);
    });
    assert!(matches!(
        map.answer(Err("The folder is away."), cx),
        Branch::Files { .. }
    ));
    map.on_screen(cx, |window, cx| window.click("atlas-retry", cx));
    assert!(matches!(map.request().branch, Branch::Files { .. }));
    map.shell.read_with(cx, |shell, _| {
        assert!(shell.knowledge_map.data.nodes.contains_key("artifact:one"));
    });
}

#[gpui_kit::test]
fn an_empty_map_says_what_it_shows_and_where_to_begin(cx: &mut TestAppContext) {
    for (width, height, scale, mode) in [
        (640., 420., 100, ThemeMode::Dark),
        (640., 420., 200, ThemeMode::Light),
        (2560., 1440., 100, ThemeMode::Light),
    ] {
        let map = Opened::new(width, height, scale, mode, cx);
        let mut hubs = MapPage::default();
        hubs.hubs();
        map.answer(Ok(hubs), cx);
        map.on_screen(cx, |window, _| {
            assert!(window.find("atlas-empty").visible());
            assert!(window.try_find("atlas-count").is_none(), "nothing counts");
            assert!(window.try_find("atlas-add-folder").is_some());
            assert!(window.try_find("atlas-tell").is_some());
            assert!(window.try_find("atlas-show-all").is_none());
        });
        // What was added elsewhere appears by itself, as nobody looks at a point.
        map.hears(&elsewhere(), cx);
        map.answer(Ok(example()), cx);
        map.on_screen(cx, |window, _| {
            assert!(window.try_find("atlas-empty").is_none());
        });
        // Only all eight switched off is an empty map, not seven of them.
        for (index, layer) in Layer::ALL.into_iter().enumerate() {
            map.shell.update(cx, |shell, cx| {
                shell.knowledge_map.toggle_collection(layer);
                cx.notify();
            });
            let empty = map.on_screen(cx, |window, _| window.try_find("atlas-empty").is_some());
            assert_eq!(empty, index + 1 == Layer::ALL.len(), "{layer:?}");
        }
        map.on_screen(cx, |window, cx| {
            // At twice the text size the words come first, and the press after them.
            let card = window.find("atlas-empty").bounds();
            let press = window.find("atlas-show-all").bounds();
            window.scroll(
                "atlas-empty",
                ScrollDelta::Pixels(point(
                    Pixels::ZERO,
                    (card.center().y - press.center().y).min(Pixels::ZERO),
                )),
                cx,
            );
            window.render_frame(cx);
            window.click("atlas-show-all", cx);
        });
        map.shell.read_with(cx, |shell, _| {
            assert!(shell.knowledge_map.hidden.is_empty());
        });
        map.on_screen(cx, |window, _| window.remove_window());
    }
}

#[gpui_kit::test]
fn the_keyboard_moves_the_map_and_closes_what_is_open(cx: &mut TestAppContext) {
    let map = Opened::new(1280., 800., 100, ThemeMode::Light, cx);
    map.answer(Ok(example()), cx);
    let camera = |cx: &mut TestAppContext| {
        map.shell
            .read_with(cx, |shell, _| shell.knowledge_map.camera)
    };
    map.on_screen(cx, |window, cx| {
        // A press on an empty spot gives the map the keyboard.
        let empty = window.find("knowledge-map-canvas").bounds().bottom_left()
            + point(Pixels::from(3.), Pixels::from(-3.));
        window.pointer_down(empty, gpui_kit::MouseButton::Left, cx);
        window.pointer_up(empty, gpui_kit::MouseButton::Left, cx);
        window.press("right", cx);
    });
    assert!(camera(cx).pan.x < Pixels::ZERO);
    map.on_screen(cx, |window, cx| window.press("=", cx));
    assert!(camera(cx).zoom > 1.);
    map.on_screen(cx, |window, cx| window.press("0", cx));
    assert_eq!(camera(cx), Viewport::default());
    map.on_screen(cx, |window, cx| {
        map.shell.update(cx, |shell, cx| {
            shell.knowledge_map.select_index(0);
            shell.knowledge_map.filters_open = true;
            cx.notify();
        });
        window.render_frame(cx);
        window.press("escape", cx);
        window.render_frame(cx);
        assert!(window.try_find("atlas-filter-scroll").is_none());
        assert!(window.try_find("atlas-inspector-scroll").is_some());
        window.press("escape", cx);
        window.render_frame(cx);
        assert!(window.try_find("atlas-inspector-scroll").is_none());
        assert!(window.try_find("all-knowledge-map").is_some());
    });
}

#[gpui_kit::test]
fn words_looked_for_while_the_map_is_drawn_follow_it(cx: &mut TestAppContext) {
    let map = Opened::new(1280., 800., 100, ThemeMode::Light, cx);
    map.on_screen(cx, |window, cx| {
        map.shell.update(cx, |shell, cx| {
            assert!(shell.knowledge_map.pending.is_some(), "it is being drawn");
            let query = shell.knowledge_map.query.clone();
            query.update(cx, |query, cx| query.set_value("Mia", window, cx));
            shell.search_knowledge_map(cx);
            shell.search_knowledge_map(cx);
        });
    });
    assert_eq!(map.answer(Ok(example()), cx), Branch::Overview);
    assert_eq!(
        map.answer(Ok(MapPage::default()), cx),
        Branch::Search("Mia".into())
    );
    assert!(map.maybe_request().is_none(), "it is looked for once");
}

#[gpui_kit::test]
fn a_stop_holds_and_a_step_on_its_way_is_not_lost(cx: &mut TestAppContext) {
    let map = Opened::new(1280., 800., 100, ThemeMode::Light, cx);
    map.request();
    map.on_screen(cx, |window, cx| window.click("atlas-stop", cx));
    map.hears(&elsewhere(), cx);
    assert!(map.maybe_request().is_none(), "a person said stop");
    map.on_screen(cx, |window, cx| window.click("atlas-show-new", cx));
    map.answer(Ok(example()), cx);

    // Earlier things are switched on while more of a folder is on its way.
    map.on_screen(cx, |window, cx| {
        map.shell.update(cx, |shell, _| {
            let state = &mut shell.knowledge_map;
            let root = state.scene.by_id["root:one"];
            state.select_index(root);
            state.filters_open = true;
        });
        window.render_frame(cx);
        window.click("atlas-expand", cx);
    });
    map.shell.update(cx, |shell, cx| {
        shell.knowledge_map.options.insert(OptionKey::History);
        shell.show_what_is_new(cx);
    });
    let asked = std::iter::from_fn(|| map.maybe_request()).last().unwrap();
    assert_eq!((asked.branch, asked.history), (Branch::Overview, true));
    map.hears(
        &Event::KnowledgeMapped {
            request_id: asked.id,
            result: Ok(Arc::new(example())),
        },
        cx,
    );
    assert!(matches!(map.request().branch, Branch::Files { .. }));
}
