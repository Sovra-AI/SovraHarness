//! Model-library interactions exercise native controls, real layout and runtime messages.

use crate::nav;

use gpui_kit::component::{Root, Theme, ThemeMode};
use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{
    AppContext as _, Entity, ScrollDelta, TestAppContext, WindowHandle, point, px, size,
};
use sovra_core::models::{
    CatalogSnapshot, ChromeKey, InterfaceScale, ModelCommand, ModelConnection, ModelEvent,
    ModelInfo, ModelPreferences, ProviderKind, UiLanguage, chrome,
};
use sovra_core::{Command, Event};
use sovra_runtime::Client;
use sovra_ui::Shell;

#[path = "models/batch.rs"]
mod batch;

fn open_shell(
    cx: &mut TestAppContext,
    client: Client,
    width: f32,
    height: f32,
) -> (WindowHandle<Root>, Entity<Shell>) {
    cx.update(|cx| sovra_ui::init(client, cx));
    let mut shell = None;
    let window = cx.open_window(size(px(width), px(height)), |window, cx| {
        let view = cx.new(|cx| Shell::new(0, window, cx));
        shell = Some(view.clone());
        Root::new(view, window, cx)
    });
    (window, shell.expect("shell was created"))
}

fn priced_chat(
    id: &str,
    name: &str,
    parameters: &[&str],
    prompt: Option<&str>,
    completion: Option<&str>,
) -> ModelInfo {
    let mut info = model(id, name, "text", false);
    info.supported_parameters = parameters.iter().map(|item| (*item).to_owned()).collect();
    if let (Some(prompt), Some(completion)) = (prompt, completion) {
        info.pricing.insert("prompt".into(), prompt.into());
        info.pricing.insert("completion".into(), completion.into());
    }
    info
}

fn model(id: &str, name: &str, output: &str, tools: bool) -> ModelInfo {
    ModelInfo {
        id: id.into(),
        name: name.into(),
        author: "Example".into(),
        description: "A model supplied by the provider's catalog.".into(),
        context_length: Some(128_000),
        input_modalities: vec!["text".into()],
        output_modalities: vec![output.into()],
        supported_parameters: if tools {
            vec!["tools".into()]
        } else {
            Vec::new()
        },
        details_loaded: true,
        ..ModelInfo::default()
    }
}

fn fixture_events(models: Vec<ModelInfo>) -> [ModelEvent; 2] {
    [
        ModelEvent::Loaded {
            connections: vec![ModelConnection::new("router", ProviderKind::OpenRouter)],
            preferences: ModelPreferences::default(),
        },
        ModelEvent::CatalogLoaded {
            connection_id: "router".into(),
            snapshot: CatalogSnapshot {
                models,
                fetched_at: 1,
            },
            cached: false,
        },
    ]
}

#[gpui_kit::test]
fn search_filters_favorites_and_non_chat_details(cx: &mut TestAppContext) {
    let (client, commands, events) = Client::loopback();
    // Exercise the wide layout with filters and the catalog visible together.
    let (window, shell) = open_shell(cx, client, 1600., 820.);
    let models = vec![
        model("example/alpha", "Alpha", "text", true),
        model("example/beta", "Beta", "text", false),
        model("example/video", "Video", "video", false),
        model("example/embed", "Embeddings", "embeddings", false),
    ];
    let alpha = models[0].key("router");
    for event in fixture_events(models) {
        events
            .send_blocking(Event::Models(event))
            .expect("test operation succeeds");
    }
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(16));
    cx.run_until_parked();

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        nav::click_in_sidebar(window, "nav-models", cx);
        window.click("models-browse-all", cx);
        assert!(window.find("sovra-models-view").visible());
        // Only models that can chat are listed until the user asks for other types.
        assert_eq!(shell.read(cx).models().read(cx).visible_models().len(), 2);
        assert!(window.find(("catalog-row", 0usize)).visible());
        shell.read(cx).models().update(cx, |view, cx| {
            view.show_kind(None, window, cx);
        });
        assert_eq!(shell.read(cx).models().read(cx).visible_models().len(), 4);
        shell.read(cx).models().update(cx, |view, cx| {
            view.show_kind(Some(sovra_core::models::ModelKind::Chat), window, cx);
        });
        window.click("models-search", cx);
        window.input("BETA", cx);
    })
    .expect("test operation succeeds");
    assert!(matches!(
        commands.try_recv().expect("test operation succeeds"),
        Command::Models(ModelCommand::Load)
    ));
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(16));
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(
            shell.read(cx).models().read(cx).visible_models()[0].model_id,
            "example/beta"
        );
        assert_eq!(shell.read(cx).models().read(cx).visible_models().len(), 1);
        window.click("models-toggle-filters", cx);
        window.click("models-clear-filters", cx);
        window.click("models-filter-tools", cx);
        assert_eq!(
            shell.read(cx).models().read(cx).visible_models(),
            std::slice::from_ref(&alpha)
        );
        window.click(("model-favorite", 0usize), cx);
        let command = commands.try_recv();
        assert!(
            matches!(&command, Ok(Command::Models(ModelCommand::SetFavorite { key, favorite: true })) if key == &alpha),
            "{command:?}; favorite={:?}; row={:?}; tools={:?}; price={:?}",
            window.find(("model-favorite", 0usize)),
            window.find(("catalog-row", 0usize)),
            window.find("models-filter-tools"),
            window.find("Price"),
        );
    })
    .expect("test operation succeeds");
    events
        .send_blocking(Event::Models(ModelEvent::PreferencesChanged(
            ModelPreferences {
                favorites: [alpha.clone()].into(),
                active: Some(alpha.clone()),
                ..ModelPreferences::default()
            },
        )))
        .expect("test operation succeeds");
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(16));
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.find("models-active-banner").visible());
        assert!(window.find("models-active-inspect").visible());
        window.click("models-clear-filters", cx);
        window.click(("model-scope", 4usize), cx);
        assert_eq!(shell.read(cx).models().read(cx).visible_models(), &[alpha]);
        window.click(("model-scope", 0usize), cx);
        window.render_frame(cx);
        assert_eq!(window.find(("model-scope", 0usize)).checked(), Some(true));
        assert_eq!(window.find(("model-scope", 4usize)).checked(), Some(false));
        assert!(shell.read(cx).models().read(cx).visible_models().len() > 1);
        window.click(("model-scope", 1usize), cx);
        shell.read(cx).models().update(cx, |view, cx| {
            view.set_search("video", window, cx);
            view.show_kind(Some(sovra_core::models::ModelKind::Video), window, cx);
        });
        window.render_frame(cx);
        window.click(("model-row", 0usize), cx);
        assert!(window.find("model-details").visible());
        let action = window.find("model-activate");
        assert_eq!(action.label(), Some("Can't be used in chat"));
        assert_eq!(action.disabled(), Some(true));
    })
    .expect("test operation succeeds");
}

#[gpui_kit::test]
fn setup_starts_with_one_connection_action_and_no_catalog_controls(cx: &mut TestAppContext) {
    let (client, _commands, events) = Client::loopback();
    let (window, _) = open_shell(cx, client, 1280., 820.);
    for event in fixture_events(Vec::new()) {
        events
            .send_blocking(Event::Models(event))
            .expect("event delivered");
    }
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        nav::click_in_sidebar(window, "nav-models", cx);
        assert!(window.find("models-setup-home").visible());
        assert!(window.find("models-home-connect").visible());
        assert!(window.try_find("models-search").is_none());
        assert!(window.try_find("models-home-chat").is_none());
        window.click("models-home-connect", cx);
        assert!(window.find("settings-key-form").visible());
        assert!(window.find("connection-key").visible());
    })
    .expect("window exists");
}

#[gpui_kit::test]
fn choosing_a_model_waits_for_confirmation_then_goes_straight_to_chat(cx: &mut TestAppContext) {
    let (client, commands, events) = Client::loopback();
    let (window, shell) = open_shell(cx, client, 1280., 820.);
    let mut free = model("example/free", "Free conversation", "text", true);
    free.pricing = [
        ("prompt".into(), "0".into()),
        ("completion".into(), "0".into()),
    ]
    .into();
    let key = free.key("router");
    let mut connection = ModelConnection::new("router", ProviderKind::OpenRouter);
    connection.has_credential = true;
    events
        .send_blocking(Event::Models(ModelEvent::Loaded {
            connections: vec![connection],
            preferences: ModelPreferences::default(),
        }))
        .expect("connection delivered");
    events
        .send_blocking(Event::Models(ModelEvent::CatalogLoaded {
            connection_id: "router".into(),
            snapshot: CatalogSnapshot {
                models: vec![free],
                fetched_at: 1,
            },
            cached: false,
        }))
        .expect("catalog delivered");
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        nav::click_in_sidebar(window, "nav-models", cx);
        let choose = ("models-home-rec-btn", 0usize);
        assert_eq!(window.find(choose).label(), Some("Use this model"));
        window.click(choose, cx);
        assert_eq!(window.find(choose).disabled(), Some(true));
        assert!(window.try_find("models-home-chat").is_none());
    })
    .expect("window exists");
    let mut sent = Vec::new();
    while let Ok(command) = commands.try_recv() {
        sent.push(command);
    }
    assert!(sent.iter().any(|command| matches!(command, Command::Models(ModelCommand::Activate { key: selected }) if selected == &key)));
    events
        .send_blocking(Event::Models(ModelEvent::PreferencesChanged(
            ModelPreferences {
                active: Some(key),
                ..ModelPreferences::default()
            },
        )))
        .expect("activation confirmed");
    cx.update(|cx| {
        assert_eq!(
            shell.read(cx).workspace().active_tab,
            sovra_core::NavTab::Models,
            "nothing moves until the runtime confirms the choice"
        );
    });
    cx.run_until_parked();
    cx.update(|cx| {
        assert_eq!(
            shell.read(cx).workspace().active_tab,
            sovra_core::NavTab::Chat
        );
    });
}

fn deliver_selected_catalog(send: impl Fn(Event), models: Vec<ModelInfo>, active: &str) {
    let active_key = models
        .iter()
        .find(|model| model.id == active)
        .expect("selected model is in the catalog")
        .key("router");
    let mut connection = ModelConnection::new("router", ProviderKind::OpenRouter);
    connection.has_credential = true;
    send(Event::Models(ModelEvent::Loaded {
        connections: vec![connection],
        preferences: ModelPreferences {
            active: Some(active_key),
            ..ModelPreferences::default()
        },
    }));
    send(Event::Models(ModelEvent::CatalogLoaded {
        connection_id: "router".into(),
        snapshot: CatalogSnapshot {
            models,
            fetched_at: 1,
        },
        cached: false,
    }));
}

#[gpui_kit::test]
fn changing_the_selected_model_starts_on_its_card(cx: &mut TestAppContext) {
    let (client, commands, events) = Client::loopback();
    let (window, shell) = open_shell(cx, client, 1280., 820.);
    deliver_selected_catalog(
        |event| {
            events.send_blocking(event).expect("saved setup delivered");
        },
        vec![
            priced_chat(
                "example/alpha",
                "Alpha Writer",
                &["tools"],
                Some("0"),
                Some("0"),
            ),
            priced_chat(
                "example/beta",
                "Beta Planner",
                &["reasoning"],
                Some("0.000003"),
                Some("0.000015"),
            ),
            priced_chat("example/quiet", "Quiet Note", &[], None, None),
            model("example/clip", "Clip", "video", false),
        ],
        "example/alpha",
    );
    cx.run_until_parked();
    let active_name = cx.update(|cx| {
        let state = shell.read(cx).models().read(cx).state();
        let active = state
            .preferences
            .active
            .clone()
            .expect("a model is already selected");
        state
            .model(&active)
            .expect("the selected model is loaded")
            .name
            .clone()
    });
    let chosen_key = cx
        .update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            nav::click_in_sidebar(window, "nav-models", cx);
            let shown = window
                .within("models-home-active")
                .find("models-home-active-name")
                .label()
                .map(str::to_owned);
            assert_eq!(shown.as_deref(), Some(active_name.as_str()));
            assert!(window.find("models-browse-all").visible());
            assert!(window.try_find("models-search").is_none());
            let state = shell.read(cx).models().read(cx).state();
            let active = state
                .preferences
                .active
                .clone()
                .expect("a model is already selected");
            let active_info = state.model(&active).expect("the selected model is loaded");
            let expected_price = active_info.plain_price();
            let expected_good_for = active_info.plain_good_for();
            assert_eq!(
                window
                    .find("models-home-active-price")
                    .label()
                    .map(str::to_owned)
                    .as_deref(),
                Some(expected_price.as_str())
            );
            assert_eq!(
                window
                    .find("models-home-active-good-for")
                    .label()
                    .map(str::to_owned)
                    .as_deref(),
                Some(expected_good_for.as_str())
            );
            window
                .within("models-home-active")
                .click("models-home-change", cx);
            assert!(window.try_find("models-search").is_none());
            assert!(
                window
                    .within("models-home-active")
                    .find("models-home-change-choices")
                    .visible()
            );
            let mut rows = Vec::new();
            for index in 0..2usize {
                let name = window
                    .find(("models-home-change-name", index))
                    .label()
                    .map(str::to_owned)
                    .expect("choice name");
                let price = window
                    .find(("models-home-change-price", index))
                    .label()
                    .map(str::to_owned)
                    .expect("choice price");
                let good_for = window
                    .find(("models-home-change-good-for", index))
                    .label()
                    .map(str::to_owned)
                    .expect("choice good for");
                rows.push((name, price, good_for));
            }
            assert!(
                window
                    .try_find(("models-home-change-choice", 2usize))
                    .is_none()
            );
            let state = shell.read(cx).models().read(cx).state();
            let mut chosen = Vec::new();
            for (name, price, good_for) in &rows {
                let info = state
                    .catalogs
                    .get("router")
                    .expect("catalog")
                    .snapshot
                    .models
                    .iter()
                    .find(|info| info.name == *name && info.can_chat())
                    .expect("choice is a loaded chat model");
                assert_ne!(info.name, "Clip");
                assert_eq!(price, &info.plain_price());
                assert_eq!(good_for, &info.plain_good_for());
                chosen.push(info.key("router"));
            }
            assert_ne!(
                rows[0].1, rows[1].1,
                "the choices advertise different prices"
            );
            assert_ne!(
                rows[0].2, rows[1].2,
                "the choices advertise different abilities"
            );
            while commands.try_recv().is_ok() {}
            window
                .within("models-home-active")
                .click(("models-home-change-choice", 0usize), cx);
            window.render_frame(cx);
            for index in 0..2usize {
                assert_eq!(
                    window.find(("models-home-change-choice", index)).disabled(),
                    Some(true)
                );
            }
            // Keep the saved name until the runtime acknowledges the new choice.
            assert_eq!(
                window.find("models-home-active-name").label(),
                Some("Alpha Writer")
            );
            chosen.remove(0)
        })
        .expect("window exists");
    let activations: Vec<_> = std::iter::from_fn(|| commands.try_recv().ok())
        .filter_map(|command| match command {
            Command::Models(ModelCommand::Activate { key }) => Some(key),
            _ => None,
        })
        .collect();
    assert_eq!(activations, vec![chosen_key.clone()]);
    events
        .send_blocking(Event::Models(ModelEvent::PreferencesChanged(
            ModelPreferences {
                active: Some(chosen_key.clone()),
                ..ModelPreferences::default()
            },
        )))
        .expect("switch confirmed");
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(
            shell.read(cx).workspace().active_tab,
            sovra_core::NavTab::Models
        );
        let chosen = shell
            .read(cx)
            .models()
            .read(cx)
            .state()
            .model(&chosen_key)
            .expect("the chosen model stays loaded")
            .clone();
        let name = chosen.name.clone();
        let price = chosen.plain_price();
        let good_for = chosen.plain_good_for();
        assert_eq!(
            window
                .within("models-home-active")
                .find("models-home-active-name")
                .label(),
            Some(name.as_str())
        );
        assert_eq!(
            window
                .find("models-home-active-price")
                .label()
                .map(str::to_owned)
                .as_deref(),
            Some(price.as_str())
        );
        assert_eq!(
            window
                .find("models-home-active-good-for")
                .label()
                .map(str::to_owned)
                .as_deref(),
            Some(good_for.as_str())
        );
        assert!(window.try_find("models-search").is_none());
    })
    .expect("window exists");
}

#[gpui_kit::test]
fn searching_the_change_list_keeps_the_matching_model(cx: &mut TestAppContext) {
    let (client, commands, events) = Client::loopback();
    let (window, shell) = open_shell(cx, client, 1280., 820.);
    deliver_selected_catalog(
        |event| {
            events.send_blocking(event).expect("saved setup delivered");
        },
        vec![
            priced_chat(
                "example/alpha",
                "Alpha Writer",
                &["tools"],
                Some("0"),
                Some("0"),
            ),
            priced_chat(
                "example/beta",
                "Beta Planner",
                &["reasoning"],
                Some("0.000003"),
                Some("0.000015"),
            ),
            priced_chat("example/quiet", "Quiet Note", &[], None, None),
            model("example/clip", "Clip", "video", false),
        ],
        "example/alpha",
    );
    cx.run_until_parked();
    let query = "step";
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        nav::click_in_sidebar(window, "nav-models", cx);
        window
            .within("models-home-active")
            .click("models-home-change", cx);
        assert!(window.try_find("models-search").is_none());
        assert!(window.find("models-home-change-search").visible());
        window.click("models-home-change-search", cx);
        window.input(query, cx);
    })
    .expect("window exists");
    cx.run_until_parked();
    let chosen_key = cx
        .update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            assert!(window.try_find("models-search").is_none());
            let state = shell.read(cx).models().read(cx).state();
            let active = state
                .preferences
                .active
                .clone()
                .expect("a model is already selected");
            let mut hits = Vec::new();
            for info in &state
                .catalogs
                .get("router")
                .expect("catalog")
                .snapshot
                .models
            {
                let key = info.key("router");
                if !info.can_chat() || key == active {
                    continue;
                }
                let visible = format!(
                    "{} {} {}",
                    info.name,
                    info.plain_price(),
                    info.plain_good_for()
                );
                if visible.to_lowercase().contains(query) {
                    hits.push(key);
                }
            }
            assert_eq!(hits.len(), 1);
            let expected = hits.remove(0);
            let info = state
                .model(&expected)
                .expect("the matching model stays loaded");
            let name = info.name.clone();
            let price = info.plain_price();
            let good_for = info.plain_good_for();
            assert_eq!(
                window
                    .find(("models-home-change-name", 0usize))
                    .label()
                    .map(str::to_owned)
                    .as_deref(),
                Some(name.as_str())
            );
            assert_eq!(
                window
                    .find(("models-home-change-price", 0usize))
                    .label()
                    .map(str::to_owned)
                    .as_deref(),
                Some(price.as_str())
            );
            assert_eq!(
                window
                    .find(("models-home-change-good-for", 0usize))
                    .label()
                    .map(str::to_owned)
                    .as_deref(),
                Some(good_for.as_str())
            );
            assert!(
                window
                    .try_find(("models-home-change-choice", 1usize))
                    .is_none()
            );
            while commands.try_recv().is_ok() {}
            window
                .within("models-home-active")
                .click(("models-home-change-choice", 0usize), cx);
            expected
        })
        .expect("window exists");
    let activations: Vec<_> = std::iter::from_fn(|| commands.try_recv().ok())
        .filter_map(|command| match command {
            Command::Models(ModelCommand::Activate { key }) => Some(key),
            _ => None,
        })
        .collect();
    assert_eq!(activations, vec![chosen_key]);
}

fn scroll_change_control_into_window(
    window: &mut gpui_kit::Window,
    width: f32,
    height: f32,
    cx: &mut gpui_kit::App,
) {
    assert!(window.find("models-setup-home").visible());
    for _ in 0..48 {
        window.render_frame(cx);
        let change = window.find("models-home-change");
        let bounds = change.bounds();
        if change.visible()
            && bounds.left() >= px(0.)
            && bounds.top() >= px(0.)
            && bounds.right() <= px(width)
            && bounds.bottom() <= px(height)
        {
            return;
        }
        let dy = if bounds.top() < px(0.) { 80. } else { -80. };
        window.scroll(
            "models-setup-home",
            ScrollDelta::Pixels(point(px(0.), px(dy))),
            cx,
        );
    }
}

#[gpui_kit::test]
fn selected_model_change_control_stays_inside_the_window(cx: &mut TestAppContext) {
    for (width, height, scale, mode) in [
        (640., 420., 100u16, ThemeMode::Dark),
        (640., 420., 100, ThemeMode::Light),
        (2560., 1440., 100, ThemeMode::Dark),
        (640., 420., 200, ThemeMode::Light),
    ] {
        let (client, _commands, events) = Client::loopback();
        let (window, _) = open_shell(cx, client, width, height);
        cx.update(|cx| {
            Theme::change(mode, None, cx);
            sovra_ui::design::set_interface_scale(InterfaceScale::from_percent(scale), cx);
        });
        deliver_selected_catalog(
            |event| {
                events.send_blocking(event).expect("saved setup delivered");
            },
            vec![model("example/alpha", "Alpha Writer", "text", true)],
            "example/alpha",
        );
        cx.run_until_parked();
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            nav::click_in_sidebar(window, "nav-models", cx);
            scroll_change_control_into_window(window, width, height, cx);
            let change = window
                .within("models-home-active")
                .find("models-home-change");
            assert!(
                change.visible(),
                "{width}x{height} @{scale}% {mode:?}: {change:?}"
            );
            let bounds = change.bounds();
            assert!(bounds.left() >= px(0.), "{bounds:?}");
            assert!(bounds.top() >= px(0.), "{bounds:?}");
            assert!(bounds.right() <= px(width), "{bounds:?}");
            assert!(bounds.bottom() <= px(height), "{bounds:?}");
            assert!(window.find("models-browse-all").visible());
            assert!(window.try_find(("model-purpose", 0usize)).is_none());
            assert!(window.try_find("models-home-take-tour").is_none());
            assert!(window.try_find(("models-home-rec", 0usize)).is_none());
            scroll_home_element_into_window(window, "models-file-options", width, height, cx);
            window.click("models-file-options", cx);
            window.render_frame(cx);
            scroll_home_element_into_window(window, ("model-purpose", 0usize), width, height, cx);
            let file_choice = window.find(("model-purpose", 0usize));
            assert!(file_choice.visible());
            assert!(file_choice.bounds().right() <= px(width));
            scroll_home_element_into_window(window, "models-file-options", width, height, cx);
            window.click("models-file-options", cx);
            window.render_frame(cx);
            assert!(window.try_find(("model-purpose", 0usize)).is_none());
        })
        .expect("window exists");
        cx.update(|cx| {
            sovra_ui::design::set_interface_scale(InterfaceScale::default(), cx);
        });
    }
}

fn scroll_home_element_into_window(
    window: &mut gpui_kit::Window,
    id: impl Into<gpui_kit::ElementId>,
    width: f32,
    height: f32,
    cx: &mut gpui_kit::App,
) {
    let id = id.into();
    assert!(window.find("models-setup-home").visible());
    for _ in 0..48 {
        window.render_frame(cx);
        let element = window.find(id.clone());
        let bounds = element.bounds();
        if element.visible()
            && bounds.left() >= px(0.)
            && bounds.top() >= px(0.)
            && bounds.right() <= px(width)
            && bounds.bottom() <= px(height)
            && bounds.bottom() > bounds.top()
        {
            return;
        }
        let dy = if bounds.top() < px(0.) { 80. } else { -80. };
        window.scroll(
            "models-setup-home",
            ScrollDelta::Pixels(point(px(0.), px(dy))),
            cx,
        );
    }
}

fn scroll_choice_facts_into_window(
    window: &mut gpui_kit::Window,
    width: f32,
    height: f32,
    cx: &mut gpui_kit::App,
) {
    assert!(window.find("models-setup-home").visible());
    for _ in 0..48 {
        window.render_frame(cx);
        let (price_visible, price_bounds) = {
            let price = window.find(("models-home-change-price", 0usize));
            (price.visible(), price.bounds())
        };
        let (good_visible, good_bounds) = {
            let good_for = window.find(("models-home-change-good-for", 0usize));
            (good_for.visible(), good_for.bounds())
        };
        let inside = |bounds: gpui_kit::Bounds<gpui_kit::Pixels>| {
            bounds.left() >= px(0.)
                && bounds.top() >= px(0.)
                && bounds.right() <= px(width)
                && bounds.bottom() <= px(height)
                && bounds.bottom() > bounds.top()
        };
        if price_visible && good_visible && inside(price_bounds) && inside(good_bounds) {
            return;
        }
        let dy = if price_bounds.top() < px(0.) {
            80.
        } else {
            -80.
        };
        window.scroll(
            "models-setup-home",
            ScrollDelta::Pixels(point(px(0.), px(dy))),
            cx,
        );
    }
}

#[gpui_kit::test]
fn selected_model_choice_facts_stay_inside_the_window(cx: &mut TestAppContext) {
    for mode in [ThemeMode::Dark, ThemeMode::Light] {
        let (client, _commands, events) = Client::loopback();
        let (window, _) = open_shell(cx, client, 640., 420.);
        cx.update(|cx| {
            Theme::change(mode, None, cx);
            sovra_ui::design::set_interface_scale(InterfaceScale::default(), cx);
        });
        deliver_selected_catalog(
            |event| {
                events.send_blocking(event).expect("saved setup delivered");
            },
            vec![
                priced_chat(
                    "example/alpha",
                    "Alpha Writer",
                    &["tools"],
                    Some("0"),
                    Some("0"),
                ),
                priced_chat(
                    "example/beta",
                    "Beta Planner",
                    &["reasoning"],
                    Some("0.000003"),
                    Some("0.000015"),
                ),
            ],
            "example/alpha",
        );
        cx.run_until_parked();
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            nav::click_in_sidebar(window, "nav-models", cx);
            window
                .within("models-home-active")
                .click("models-home-change", cx);
            assert!(window.try_find("models-search").is_none());
            scroll_home_element_into_window(window, "models-home-change-search", 640., 420., cx);
            let search = window.find("models-home-change-search");
            assert!(search.visible(), "{mode:?}: {search:?}");
            let search_bounds = search.bounds();
            assert!(search_bounds.left() >= px(0.), "{search_bounds:?}");
            assert!(search_bounds.top() >= px(0.), "{search_bounds:?}");
            assert!(search_bounds.right() <= px(640.), "{search_bounds:?}");
            assert!(search_bounds.bottom() <= px(420.), "{search_bounds:?}");
            drop(search);
            scroll_choice_facts_into_window(window, 640., 420., cx);
            let price = window.find(("models-home-change-price", 0usize));
            assert!(price.visible(), "{mode:?}: {price:?}");
            let price_bounds = price.bounds();
            assert!(price_bounds.left() >= px(0.), "{price_bounds:?}");
            assert!(price_bounds.top() >= px(0.), "{price_bounds:?}");
            assert!(price_bounds.right() <= px(640.), "{price_bounds:?}");
            assert!(price_bounds.bottom() <= px(420.), "{price_bounds:?}");
            assert!(
                price_bounds.bottom() > price_bounds.top(),
                "{price_bounds:?}"
            );
            drop(price);
            let good_for = window.find(("models-home-change-good-for", 0usize));
            assert!(good_for.visible(), "{mode:?}: {good_for:?}");
            let good_bounds = good_for.bounds();
            assert!(good_bounds.left() >= px(0.), "{good_bounds:?}");
            assert!(good_bounds.top() >= px(0.), "{good_bounds:?}");
            assert!(good_bounds.right() <= px(640.), "{good_bounds:?}");
            assert!(good_bounds.bottom() <= px(420.), "{good_bounds:?}");
            assert!(good_bounds.bottom() > good_bounds.top(), "{good_bounds:?}");
        })
        .expect("window exists");
    }
}

fn assert_setup_fits_minimum_window(cx: &mut TestAppContext, mode: ThemeMode) {
    let (client, _commands, events) = Client::loopback();
    let (window, _) = open_shell(cx, client, 640., 420.);
    cx.update(|cx| Theme::change(mode, None, cx));
    for event in fixture_events(Vec::new()) {
        events
            .send_blocking(Event::Models(event))
            .expect("setup loaded");
    }
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        nav::click_in_sidebar(window, "nav-models", cx);
        let home = window.find("models-setup-home").bounds();
        let connect = window.find("models-home-connect");
        assert!(
            connect.visible(),
            "the first setup action must be visible without scrolling: {connect:?}"
        );
        assert!(
            connect.bounds().bottom() <= home.bottom(),
            "primary action is clipped: {connect:?}; home={home:?}"
        );
        assert!(connect.bounds().right() <= home.right());
        assert!(window.find("models-browse-all").visible());
    })
    .expect("window exists");
}

#[gpui_kit::test]
fn setup_first_action_fits_minimum_dark_window(cx: &mut TestAppContext) {
    assert_setup_fits_minimum_window(cx, ThemeMode::Dark);
}

#[gpui_kit::test]
fn model_waits_for_its_own_key_to_save_before_activation(cx: &mut TestAppContext) {
    let (client, commands, events) = Client::loopback();
    let (window, _) = open_shell(cx, client, 1600., 900.);
    let chat = model("example/chat", "Example chat", "text", true);
    let chosen = chat.key("router");
    for event in fixture_events(vec![chat]) {
        events.send_blocking(Event::Models(event)).unwrap();
    }
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        nav::click_in_sidebar(window, "nav-models", cx);
        window.click("models-browse-all", cx);
        window.click(("model-use-row", 0usize), cx);
        window.click("connection-key", cx);
        window.input("test-key", cx);
        window.click("connection-save", cx);
    })
    .unwrap();
    let sent: Vec<_> = std::iter::from_fn(|| commands.try_recv().ok()).collect();
    assert!(sent.iter().any(|c| matches!(c, Command::Models(ModelCommand::SaveConnection { connection, .. }) if connection.id == "router")));
    assert!(
        !sent
            .iter()
            .any(|c| matches!(c, Command::Models(ModelCommand::Activate { .. })))
    );
    events
        .send_blocking(Event::Models(ModelEvent::ConnectionSaved {
            id: "different".into(),
        }))
        .unwrap();
    cx.run_until_parked();
    assert!(
        !std::iter::from_fn(|| commands.try_recv().ok())
            .any(|c| matches!(c, Command::Models(ModelCommand::Activate { .. })))
    );
    events
        .send_blocking(Event::Models(ModelEvent::ConnectionSaved {
            id: "router".into(),
        }))
        .unwrap();
    cx.run_until_parked();
    assert!(
        std::iter::from_fn(|| commands.try_recv().ok())
            .any(|c| matches!(c, Command::Models(ModelCommand::Activate { key }) if key == chosen))
    );
}

#[gpui_kit::test]
fn models_key_menu_targets_the_named_service_and_skips_keyless_servers(cx: &mut TestAppContext) {
    let (client, _, events) = Client::loopback();
    let (window, _) = open_shell(cx, client, 1280., 820.);
    let mut custom = ModelConnection::new("work", ProviderKind::OpenAiCompatible);
    custom.name = "Work service".into();
    custom.base_url = "https://work.example.test/v1".into();
    custom.authentication = sovra_core::models::Authentication::ApiKey;
    events
        .send_blocking(Event::Models(ModelEvent::Loaded {
            connections: vec![custom, ModelConnection::new("local", ProviderKind::Ollama)],
            preferences: ModelPreferences::default(),
        }))
        .expect("connections delivered");
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        nav::click_in_sidebar(window, "nav-models", cx);
        window.click("models-api-keys", cx);
        assert!(window.find("models-key-preset-OpenRouter").visible());
        assert!(window.find("models-key-preset-Anthropic").visible());
        assert!(window.find("models-key-preset-Ollama cloud").visible());
        assert!(window.try_find("models-key-local").is_none());
        for (button, endpoint) in [
            (
                "models-key-preset-OpenRouter",
                "https://openrouter.ai/api/v1",
            ),
            ("models-key-preset-Anthropic", "https://api.anthropic.com"),
            ("models-key-preset-Ollama cloud", "https://ollama.com"),
        ] {
            window.click(button, cx);
            assert!(window.find("connection-key").visible());
            assert_eq!(
                window.find("provider-key-destination").label(),
                Some(endpoint)
            );
            window.click("connection-cancel", cx);
        }
        window.click("models-key-work", cx);
        assert!(window.find("connection-key").visible());
        assert_eq!(
            window.find("provider-key-destination").label(),
            Some("https://work.example.test/v1")
        );
    })
    .expect("window exists");
}

#[gpui_kit::test]
fn selected_custom_connection_setup_asks_for_its_own_key(cx: &mut TestAppContext) {
    let (client, _commands, events) = Client::loopback();
    let (window, shell) = open_shell(cx, client, 1280., 820.);
    let mut connection = ModelConnection::new("my-service", ProviderKind::OpenAiCompatible);
    connection.name = "My service".into();
    connection.base_url = "https://models.example.test/v1".into();
    connection.authentication = sovra_core::models::Authentication::Bearer;
    events
        .send_blocking(Event::Models(ModelEvent::Loaded {
            connections: vec![connection],
            preferences: ModelPreferences {
                active: Some(sovra_core::models::ModelKey {
                    connection_id: "my-service".into(),
                    model_id: "chat".into(),
                }),
                ..ModelPreferences::default()
            },
        }))
        .expect("saved setup delivered");
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        nav::click_in_sidebar(window, "nav-models", cx);
        assert!(window.find("models-home-add-key").visible());
        assert!(window.try_find("models-home-connect").is_none());
        window.click("models-home-add-key", cx);
    })
    .expect("window exists");
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(
            window.find("provider-key-destination").label(),
            Some("https://models.example.test/v1")
        );
        assert!(
            window.try_find("settings-key-form").is_none(),
            "must not open OpenRouter key setup"
        );
        shell.update(cx, |shell, cx| {
            shell.handle_llm_setup_action("selected-key", window, cx);
        });
        window.render_frame(cx);
        assert_eq!(
            window.find("provider-key-destination").label(),
            Some("https://models.example.test/v1")
        );
    })
    .expect("window exists");
}

#[gpui_kit::test]
fn setup_first_action_fits_minimum_light_window(cx: &mut TestAppContext) {
    assert_setup_fits_minimum_window(cx, ThemeMode::Light);
}

#[gpui_kit::test]
fn next_setup_actions_fit_minimum_window_in_both_themes(cx: &mut TestAppContext) {
    let (client, _commands, events) = Client::loopback();
    let (window, _) = open_shell(cx, client, 640., 420.);
    let mut free = model("openrouter/free", "Free conversation", "text", false);
    free.pricing = [
        ("prompt".into(), "0".into()),
        ("completion".into(), "0".into()),
    ]
    .into();
    let key = free.key("router");
    for theme in [ThemeMode::Dark, ThemeMode::Light] {
        cx.update(|cx| Theme::change(theme, None, cx));
        for (active, action) in [
            (
                None,
                gpui_kit::ElementId::from(("models-home-rec-btn", 0usize)),
            ),
            (
                Some(key.clone()),
                gpui_kit::ElementId::from("models-home-chat"),
            ),
        ] {
            let mut connection = ModelConnection::new("router", ProviderKind::OpenRouter);
            connection.has_credential = true;
            events
                .send_blocking(Event::Models(ModelEvent::Loaded {
                    connections: vec![connection],
                    preferences: ModelPreferences {
                        active,
                        ..ModelPreferences::default()
                    },
                }))
                .expect("saved setup delivered");
            events
                .send_blocking(Event::Models(ModelEvent::CatalogLoaded {
                    connection_id: "router".into(),
                    snapshot: CatalogSnapshot {
                        models: vec![free.clone()],
                        fetched_at: 1,
                    },
                    cached: false,
                }))
                .expect("catalog delivered");
            cx.run_until_parked();
            cx.update_window(window.into(), |_, window, cx| {
                window.render_frame(cx);
                nav::click_in_sidebar(window, "nav-models", cx);
                let home = window.find("models-setup-home").bounds();
                let button = window.find(action.clone());
                assert!(button.visible(), "next action must be visible: {button:?}");
                assert!(
                    button.bounds().bottom() <= home.bottom(),
                    "next action is clipped: {button:?}; home={home:?}"
                );
                assert!(button.bounds().right() <= home.right());
            })
            .expect("window exists");
        }
    }
}

fn assert_large_catalog_layout(cx: &mut TestAppContext, width: f32, height: f32, mode: ThemeMode) {
    let (client, _commands, events) = Client::loopback();
    let (window, shell) = open_shell(cx, client, width, height);
    cx.update(|cx| Theme::change(mode, None, cx));
    let models = (0..1000)
        .map(|i| {
            model(
                &format!("example/model-{i:04}"),
                &format!("Model {i:04} with a detailed provider name"),
                "text",
                true,
            )
        })
        .collect();
    for event in fixture_events(models) {
        events
            .send_blocking(Event::Models(event))
            .expect("test operation succeeds");
    }
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(16));
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        nav::click_in_sidebar(window, "nav-models", cx);
        window.click("models-browse-all", cx);
        assert_eq!(
            shell.read(cx).models().read(cx).visible_models().len(),
            1000
        );
        let page = window.find("sovra-models-view").bounds();
        assert!(page.right() <= px(width) && page.bottom() <= px(height));
        assert!(window.find("models-search").visible());
        let rows: Vec<_> = window
            .elements()
            .into_iter()
            .filter(|element| {
                element
                    .label()
                    .is_some_and(|label| label.starts_with("View details for example/"))
            })
            .collect();
        assert!(
            !rows.is_empty(),
            "the catalog needs visible, usable rows at minimum size"
        );
        assert!(rows.len() < 20, "large catalogs must stay virtualized");
        assert!(rows.iter().any(gpui_kit::test::ElementSnapshot::visible));
        for row in rows {
            assert!(row.bounds().left() >= page.left());
            assert!(row.bounds().right() <= page.right());
        }
    })
    .expect("test operation succeeds");
}

#[gpui_kit::test]
fn large_catalog_dark_desktop(cx: &mut TestAppContext) {
    assert_large_catalog_layout(cx, 1280., 820., ThemeMode::Dark);
}

#[gpui_kit::test]
fn large_catalog_light_desktop(cx: &mut TestAppContext) {
    assert_large_catalog_layout(cx, 1280., 820., ThemeMode::Light);
}

#[gpui_kit::test]
fn large_catalog_dark_minimum(cx: &mut TestAppContext) {
    assert_large_catalog_layout(cx, 640., 420., ThemeMode::Dark);
}

#[gpui_kit::test]
fn large_catalog_light_minimum(cx: &mut TestAppContext) {
    assert_large_catalog_layout(cx, 640., 420., ThemeMode::Light);
}

#[gpui_kit::test]
fn minimum_window_filters_keep_apply_action_visible(cx: &mut TestAppContext) {
    let (client, _commands, events) = Client::loopback();
    let (window, _) = open_shell(cx, client, 640., 420.);
    for event in fixture_events(vec![model("a/text", "Text", "text", true)]) {
        events
            .send_blocking(Event::Models(event))
            .expect("fixture delivered");
    }
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(16));
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        nav::click_in_sidebar(window, "nav-models", cx);
        window.click("models-browse-all", cx);
        window.click("models-toggle-filters", cx);
        assert!(window.find("models-apply-filters").visible());
        assert!(window.find("models-apply-filters").bounds().bottom() <= px(420.));
        window.scroll(
            "models-filter-panel",
            ScrollDelta::Pixels(point(px(0.), px(-1000.))),
            cx,
        );
        assert!(window.find("models-filter-tools").visible());
        window.click("models-filter-tools", cx);
        window.click("models-apply-filters", cx);
        assert!(window.find(("model-row", 0usize)).visible());
    })
    .expect("window exists");
}

#[gpui_kit::test]
fn ollama_installed_models_and_download_panel_fit_minimum_window(cx: &mut TestAppContext) {
    let (client, _commands, events) = Client::loopback();
    let (window, _) = open_shell(cx, client, 640., 420.);
    events
        .send_blocking(Event::Models(ModelEvent::Loaded {
            connections: vec![ModelConnection::new("ollama", ProviderKind::Ollama)],
            preferences: ModelPreferences::default(),
        }))
        .expect("connections delivered");
    events
        .send_blocking(Event::Models(ModelEvent::CatalogLoaded {
            connection_id: "ollama".into(),
            snapshot: CatalogSnapshot {
                models: vec![model("local:8b", "Local model", "text", true)],
                fetched_at: 1,
            },
            cached: false,
        }))
        .expect("catalog delivered");
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(16));
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        nav::click_in_sidebar(window, "nav-models", cx);
        window.click("models-browse-all", cx);
        window.click(("model-scope", 2usize), cx);
        assert!(window.find(("model-row", 0usize)).visible());
        window.click("ollama-toggle-download", cx);
        assert!(window.find("ollama-download-back").visible());
        // The live library sits above the typed-name row, so a short window
        // scrolls that row into view instead of clipping the Download button.
        window.scroll(
            "ollama-download-scroll",
            ScrollDelta::Pixels(point(px(0.), px(-2000.))),
            cx,
        );
        assert!(window.find("ollama-pull").visible());
        window.click("ollama-download-back", cx);
        assert!(window.find(("model-row", 0usize)).visible());
    })
    .expect("window exists");
}

#[gpui_kit::test]
fn connection_preset_and_save_acknowledgement_preserve_draft(cx: &mut TestAppContext) {
    let (client, commands, events) = Client::loopback();
    let (window, _) = open_shell(cx, client, 1280., 2400.);
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        nav::click_in_sidebar(window, "nav-connections", cx);
        window.render_frame(cx);
        window.click("connection-action-compatible", cx);
        window.click(("connection-preset", 3usize), cx);
    })
    .expect("window exists");
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(16));
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(
            window.find("connection-url").value(),
            Some("http://localhost:8000/v1")
        );
        window.scroll(
            "model-connection-form",
            ScrollDelta::Pixels(point(px(0.), px(-2000.))),
            cx,
        );
        window.click("connection-save", cx);
        assert_eq!(window.find("connection-save").disabled(), Some(true));
    })
    .expect("window exists");
    let saved = loop {
        if let Command::Models(ModelCommand::SaveConnection {
            connection,
            credential,
        }) = commands.try_recv().expect("save dispatched")
        {
            break (connection, credential);
        }
    };
    assert_eq!(saved.0.base_url, "http://localhost:8000/v1");
    assert_eq!(
        saved.0.authentication,
        sovra_core::models::Authentication::None
    );
    events
        .send_blocking(Event::Models(ModelEvent::Loaded {
            connections: vec![],
            preferences: ModelPreferences::default(),
        }))
        .expect("replay delivered");
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(16));
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(
            window.find("model-connection-form").visible(),
            "an unrelated Load is not save confirmation"
        );
    })
    .expect("window exists");
    events
        .send_blocking(Event::Models(ModelEvent::Error(
            "Credential store unavailable".into(),
        )))
        .expect("error delivered");
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(16));
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.find("model-connection-form").visible());
        assert_ne!(window.find("connection-save").disabled(), Some(true));
        window.click("connection-save", cx);
    })
    .expect("window exists");
    events
        .send_blocking(Event::Models(ModelEvent::ConnectionSaved {
            id: saved.0.id,
        }))
        .expect("ack delivered");
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(16));
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.find("model-connection-form").visible());
        assert_ne!(window.find("connection-save").disabled(), Some(true));
        assert_eq!(
            window.find("connection-url").value(),
            Some("http://localhost:8000/v1")
        );
    })
    .expect("window exists");
}

#[gpui_kit::test]
fn settings_saves_openrouter_key_through_secure_connection_protocol(cx: &mut TestAppContext) {
    let (client, commands, events) = Client::loopback();
    let (window, _) = open_shell(cx, client, 1000., 760.);
    events
        .send_blocking(Event::Models(fixture_events(vec![])[0].clone()))
        .unwrap();
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(16));
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        nav::click_in_sidebar(window, "nav-connections", cx);
        window.render_frame(cx);
        assert!(window.find("connections-page").visible());
        window.click("connection-action-online-ai", cx);
        window.render_frame(cx);
        window.click("connection-key", cx);
        window.input("test-openrouter-key", cx);
        window.click("connection-save", cx);
    })
    .unwrap();
    let mut saved = None;
    while let Ok(command) = commands.try_recv() {
        if let Command::Models(ModelCommand::SaveConnection {
            connection,
            credential,
        }) = command
        {
            saved = Some((connection, credential));
        }
    }
    let Some((connection, credential)) = saved else {
        panic!("Connections must dispatch a connection save");
    };
    assert_eq!(connection.id, "router");
    assert_eq!(connection.kind, ProviderKind::OpenRouter);
    assert!(
        matches!(credential, sovra_core::models::CredentialChange::Replace(secret) if secret.0 == "test-openrouter-key")
    );
}

#[gpui_kit::test]
fn saved_openrouter_key_stays_visible_and_can_be_tested_replaced_and_removed(
    cx: &mut TestAppContext,
) {
    let (client, commands, events) = Client::loopback();
    let (window, _) = open_shell(cx, client, 1000., 760.);
    let mut connection = ModelConnection::new("router", ProviderKind::OpenRouter);
    events
        .send_blocking(Event::Models(ModelEvent::Loaded {
            connections: vec![connection.clone()],
            preferences: ModelPreferences::default(),
        }))
        .unwrap();
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(16));
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        nav::click_in_sidebar(window, "nav-connections", cx);
        window.click("connection-action-online-ai", cx);
        window.click("connection-key", cx);
        window.input("test-key", cx);
        window.click("connection-save", cx);
    })
    .unwrap();
    assert!(
        std::iter::from_fn(|| commands.try_recv().ok()).any(|command| matches!(
            command,
            Command::Models(ModelCommand::SaveConnection { .. })
        )),
        "saving the key sends it to the runtime"
    );
    connection.has_credential = true;
    events
        .send_blocking(Event::Models(ModelEvent::Loaded {
            connections: vec![connection.clone()],
            preferences: ModelPreferences::default(),
        }))
        .unwrap();
    events
        .send_blocking(Event::Models(ModelEvent::ConnectionSaved {
            id: connection.id.clone(),
        }))
        .unwrap();
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(16));
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(
            window
                .find("settings-key-status")
                .label()
                .unwrap()
                .contains("Key saved on this computer")
        );
        assert!(window.find("connection-key").visible());
        assert_eq!(
            window.find("connection-save").disabled(),
            Some(true),
            "saved secret must be cleared from draft"
        );
        window.click("connection-cancel", cx);
        window.render_frame(cx);
        assert_eq!(
            window.find("connection-status-online-ai").label(),
            Some("Linked")
        );
        window.click("connection-action-online-ai", cx);
        window.render_frame(cx);
        assert!(
            window
                .find("settings-key-status")
                .label()
                .unwrap()
                .contains("Key saved on this computer")
        );
        window.click("connection-test", cx);
    })
    .unwrap();
    assert!(matches!(
        commands.try_recv().unwrap(),
        Command::Models(ModelCommand::TestConnection {
            credential: sovra_core::models::CredentialChange::Keep,
            ..
        })
    ));
    cx.update_window(window.into(), |_, window, cx| {
        window.click("connection-key", cx);
        window.input("replacement-key", cx);
        window.click("connection-save", cx);
    })
    .unwrap();
    assert!(
        matches!(commands.try_recv().unwrap(), Command::Models(ModelCommand::SaveConnection { credential: sovra_core::models::CredentialChange::Replace(secret), .. }) if secret.0 == "replacement-key")
    );
    events
        .send_blocking(Event::Models(ModelEvent::ConnectionSaved {
            id: connection.id.clone(),
        }))
        .unwrap();
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(16));
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click("settings-remove-key", cx);
    })
    .unwrap();
    assert!(matches!(
        commands.try_recv().unwrap(),
        Command::Models(ModelCommand::SaveConnection {
            credential: sovra_core::models::CredentialChange::Remove,
            ..
        })
    ));
    connection.has_credential = false;
    events
        .send_blocking(Event::Models(ModelEvent::Loaded {
            connections: vec![connection.clone()],
            preferences: ModelPreferences::default(),
        }))
        .unwrap();
    events
        .send_blocking(Event::Models(ModelEvent::ConnectionSaved {
            id: connection.id,
        }))
        .unwrap();
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(16));
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(
            window.find("settings-key-status").label(),
            Some("No key added yet")
        );
        assert!(window.find("connection-key").visible());
    })
    .unwrap();
}

#[gpui_kit::test]
fn existing_system_key_can_continue_without_creating_or_saving_another_key(
    cx: &mut TestAppContext,
) {
    let (client, commands, events) = Client::loopback();
    let (window, _) = open_shell(cx, client, 1000., 760.);
    let mut connection = ModelConnection::new("router", ProviderKind::OpenRouter);
    connection.environment_credential = true;
    events
        .send_blocking(Event::Models(ModelEvent::Loaded {
            connections: vec![connection],
            preferences: ModelPreferences::default(),
        }))
        .unwrap();
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(16));
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        nav::click_in_sidebar(window, "nav-connections", cx);
        window.click("connection-action-online-ai", cx);
        window.render_frame(cx);
        assert!(window.try_find("openrouter-open-browser").is_none());
        assert!(window.find("settings-key-next-step").visible());
        assert!(window.try_find("settings-remove-key").is_none());
        assert_eq!(window.find("connection-save").disabled(), Some(true));
        window.click("connection-test", cx);
    })
    .unwrap();
    assert!(
        std::iter::from_fn(|| commands.try_recv().ok()).any(|command| matches!(
            command,
            Command::Models(ModelCommand::TestConnection {
                credential: sovra_core::models::CredentialChange::Keep,
                ..
            })
        ))
    );
    events
        .send_blocking(Event::Models(ModelEvent::Error(
            "Could not reach the service. Check your internet connection and try again.".into(),
        )))
        .unwrap();
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(16));
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.find("settings-key-form").visible());
        assert_eq!(
            window.find("connection-model-error").label(),
            Some("Could not reach the service. Check your internet connection and try again.")
        );
        assert_ne!(window.find("connection-test").disabled(), Some(true));
        window.click("settings-key-choose-model", cx);
        window.render_frame(cx);
        assert!(window.try_find("settings-key-form").is_none());
    })
    .unwrap();
    assert!(
        !std::iter::from_fn(|| commands.try_recv().ok()).any(|command| matches!(
            command,
            Command::Models(ModelCommand::SaveConnection { .. })
        ))
    );
}

#[gpui_kit::test]
fn settings_keeps_advanced_and_technical_options_out_of_the_way(cx: &mut TestAppContext) {
    fn reveal(window: &mut gpui_kit::Window, id: &'static str, cx: &mut gpui_kit::App) {
        for _ in 0..100 {
            window.render_frame(cx);
            let item = window.find(id);
            let bounds = item.bounds();
            let viewport = window.find("connections-scroll").bounds();
            if item.visible()
                && bounds.top() >= viewport.top()
                && bounds.bottom() <= viewport.bottom()
            {
                return;
            }
            let delta = if bounds.top() < viewport.top() {
                60.
            } else {
                -60.
            };
            window.scroll(
                "connections-scroll",
                ScrollDelta::Pixels(point(px(0.), px(delta))),
                cx,
            );
        }
        panic!("{id} must be reachable in Connections");
    }
    let (client, _commands, events) = Client::loopback();
    let (window, _) = open_shell(cx, client, 1000., 760.);
    events
        .send_blocking(Event::Models(fixture_events(vec![])[0].clone()))
        .unwrap();
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(16));
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        nav::click_in_sidebar(window, "nav-settings", cx);
        window.render_frame(cx);
        assert!(window.find("settings-appearance").visible());
        assert!(
            window.try_find("settings-ai").is_none(),
            "Settings no longer edits connections"
        );
        assert!(window.try_find("connection-url").is_none());
        assert!(window.find("settings-open-connections").visible());
        nav::click_in_sidebar(window, "nav-connections", cx);
        window.render_frame(cx);
        assert!(
            window.try_find("connection-url").is_none(),
            "the first screen does not ask for an address"
        );
        reveal(window, "connection-action-compatible", cx);
        window.click("connection-action-compatible", cx);
        window.render_frame(cx);
        assert!(window.find("connection-url").visible());
        assert!(
            window.try_find("connection-timeout").is_none(),
            "technical fields are hidden by default"
        );
        assert!(window.try_find("connection-clear-key").is_none());
        window.click("connection-more-options", cx);
        window.render_frame(cx);
        reveal(window, "connection-timeout", cx);
        reveal(window, "connection-streaming", cx);
        reveal(window, "connection-legacy-max-tokens", cx);
        reveal(window, "connection-timeout", cx);
        assert!(window.find("connection-timeout").visible());
    })
    .unwrap();
}

#[gpui_kit::test]
fn appearance_choice_is_saved_and_restored(cx: &mut TestAppContext) {
    use gpui_kit::component::ActiveTheme as _;
    use sovra_core::models::Appearance;

    let (client, commands, events) = Client::loopback();
    let (window, _) = open_shell(cx, client, 1000., 760.);
    events
        .send_blocking(Event::Models(ModelEvent::Loaded {
            connections: vec![],
            preferences: ModelPreferences {
                appearance: Appearance::Light,
                ..ModelPreferences::default()
            },
        }))
        .unwrap();
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(16));
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        assert!(!cx.theme().is_dark(), "saved Light choice applies on load");
        window.render_frame(cx);
        nav::click_in_sidebar(window, "nav-settings", cx);
        window.render_frame(cx);
        window.click("settings-theme-dark", cx);
        assert!(cx.theme().is_dark());
    })
    .unwrap();
    let saved = loop {
        if let Command::Models(ModelCommand::SetAppearance { appearance }) =
            commands.try_recv().expect("appearance saved")
        {
            break appearance;
        }
    };
    assert_eq!(saved, Appearance::Dark);
    cx.update(|cx| Theme::change(ThemeMode::Dark, None, cx));
}

fn reveal_language_choice(window: &mut gpui_kit::Window, tag: &str, cx: &mut gpui_kit::App) {
    let id = format!("settings-language-choice-{tag}");
    for _ in 0..40 {
        window.render_frame(cx);
        let choices = window.find("settings-language-choices");
        let item = window.find(id.clone());
        let item_bounds = item.bounds();
        let choices_bounds = choices.bounds();
        if item.visible()
            && item_bounds.top() >= choices_bounds.top()
            && item_bounds.bottom() <= choices_bounds.bottom()
        {
            return;
        }
        let delta = if item_bounds.top() < choices_bounds.top() {
            px(80.)
        } else {
            px(-80.)
        };
        window.scroll(
            "settings-language-choices",
            ScrollDelta::Pixels(point(px(0.), delta)),
            cx,
        );
    }
}

#[gpui_kit::test]
fn default_chrome_is_english_and_choosing_another_language_updates_labels(cx: &mut TestAppContext) {
    let (client, commands, events) = Client::loopback();
    let (window, shell) = open_shell(cx, client, 1000., 760.);
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.find("chat-welcome").visible());
        let name = shell
            .read(cx)
            .workspace()
            .user
            .full_name
            .split_whitespace()
            .next()
            .unwrap_or(chrome(&UiLanguage::default(), ChromeKey::ChatWelcomeGuest));
        let welcome =
            chrome(&UiLanguage::default(), ChromeKey::ChatWelcomeTitle).replace("{name}", name);
        assert_eq!(
            window.find("chat-welcome-title").label(),
            Some(welcome.as_str())
        );
        assert!(
            !welcome
                .chars()
                .any(|c| ('\u{0600}'..='\u{06FF}').contains(&c)),
            "a new person reads the chat welcome in English: {welcome}"
        );
        assert_eq!(
            window.find("chat-welcome-subtitle").label(),
            Some(chrome(
                &UiLanguage::default(),
                ChromeKey::ChatWelcomeSubtitle
            ))
        );
        assert_eq!(
            window.find(("chat-starter", 1usize)).label(),
            Some(chrome(&UiLanguage::default(), ChromeKey::ChatStarterEmail))
        );
        assert_eq!(
            window.find("chat-welcome-help-hint").label(),
            Some(chrome(
                &UiLanguage::default(),
                ChromeKey::ChatWelcomeHelpHint
            ))
        );
        assert_eq!(
            shell.read(cx).composer_placeholder(cx),
            chrome(&UiLanguage::default(), ChromeKey::ChatComposerPlaceholder)
        );
        assert_eq!(
            shell.read(cx).login_password_placeholder(cx),
            chrome(&UiLanguage::default(), ChromeKey::LoginPasswordPlaceholder)
        );
        window.click("sidebar-user-profile", cx);
        window.render_frame(cx);
        window.click("settings-sign-out-btn", cx);
        window.render_frame(cx);
        assert!(window.find("sovra-login-screen").visible());
        assert_eq!(
            window.find("login-welcome-title").label(),
            Some(chrome(&UiLanguage::default(), ChromeKey::LoginWelcomeTitle))
        );
        assert_eq!(
            window.find("login-submit-btn").label(),
            Some(chrome(&UiLanguage::default(), ChromeKey::LoginSignIn))
        );
        assert_eq!(
            shell.read(cx).login_password_placeholder(cx),
            chrome(&UiLanguage::default(), ChromeKey::LoginPasswordPlaceholder)
        );
    })
    .unwrap();
    events
        .send_blocking(Event::Auth(sovra_core::AuthEvent::SignedIn {
            session: sovra_core::AuthSession {
                account_id: "test-account".into(),
                email: "test@example.com".into(),
                full_name: "Ahmed Al Mansoori".into(),
                provider: sovra_core::auth::AuthProvider::Password,
                signed_in_at: sovra_core::Timestamp(1),
            },
            new_account: false,
        }))
        .unwrap();
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(16));
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        nav::click_in_sidebar(window, "nav-settings", cx);
        window.render_frame(cx);
        assert_eq!(
            window.find("nav-settings").label(),
            Some(chrome(&UiLanguage::default(), ChromeKey::NavSettings))
        );
        assert_eq!(
            chrome(&UiLanguage::default(), ChromeKey::NavSettings),
            "Settings",
            "default nav Settings is English"
        );
        assert_eq!(
            window.find("settings-restart-tour").label(),
            Some(chrome(&UiLanguage::default(), ChromeKey::SettingsTour))
        );
        assert!(
            window.find("settings-language").visible(),
            "Settings must present a language chooser"
        );
        assert!(window.find("settings-language-choices").visible());
        assert!(
            window.find("settings-language-choice-ar").visible(),
            "Arabic must be a choosable language"
        );
        assert!(
            window.find("settings-language-choice-en").visible(),
            "English must be a choosable language"
        );
        let arabic_choice = window
            .find("settings-language-choice-ar")
            .label()
            .map(str::to_owned);
        let english_choice = window
            .find("settings-language-choice-en")
            .label()
            .map(str::to_owned);
        assert_ne!(
            arabic_choice, english_choice,
            "the chooser must offer more than one distinct language: {arabic_choice:?} vs {english_choice:?}"
        );
        assert!(
            !sovra_ui::design::is_rtl(cx),
            "default Settings chrome is left to right"
        );
        reveal_language_choice(window, "tr", cx);
        assert!(
            window.find("settings-language-choice-tr").visible(),
            "Turkish must be a choosable language"
        );
        assert_eq!(
            window.find("settings-language-choice-tr").label(),
            Some("Türkçe (Turkish)")
        );
        window.click("settings-language-choice-tr", cx);
        window.render_frame(cx);
        let turkish = UiLanguage::from_tag("tr");
        assert!(
            !sovra_ui::design::is_rtl(cx),
            "Turkish stays left to right"
        );
        assert_eq!(
            window.find("settings-page-title").label(),
            Some("Ayarlar")
        );
        assert_eq!(window.find("settings-language-title").label(), Some("Dil"));
        assert_eq!(window.find("nav-chat").label(), Some("Sohbet"));
        assert_eq!(window.find("nav-settings").label(), Some("Ayarlar"));
        assert_eq!(
            window.find("settings-theme-light").label(),
            Some("Açık görünüm")
        );
        assert_eq!(
            window.find("settings-theme-dark").label(),
            Some("Koyu görünüm")
        );
        assert_eq!(chrome(&turkish, ChromeKey::SettingsLight), "Açık");
        assert_eq!(chrome(&turkish, ChromeKey::SettingsDark), "Koyu");
        assert_eq!(chrome(&turkish, ChromeKey::LoginCancel), "İptal");
        assert_eq!(
            window.find("settings-restart-tour").label(),
            Some(chrome(&turkish, ChromeKey::SettingsTour))
        );
        reveal_language_choice(window, "en", cx);
        window.click("settings-language-choice-en", cx);
        window.render_frame(cx);
        assert!(
            !sovra_ui::design::is_rtl(cx),
            "English stays left to right"
        );
        assert_eq!(
            window.find("settings-page-title").label(),
            Some("Settings")
        );
        assert_eq!(
            window.find("nav-chat").label(),
            Some(chrome(&UiLanguage::english(), ChromeKey::NavChat))
        );
        assert_eq!(
            window.find("settings-restart-tour").label(),
            Some(chrome(&UiLanguage::english(), ChromeKey::SettingsTour)),
            "choosing English must update visible Settings chrome immediately"
        );
        reveal_language_choice(window, "ar", cx);
        window.click("settings-language-choice-ar", cx);
        window.render_frame(cx);
        assert!(
            sovra_ui::design::is_rtl(cx),
            "Arabic restores right to left"
        );
        assert_eq!(
            window.find("settings-page-title").label(),
            Some(chrome(&UiLanguage::arabic(), ChromeKey::SettingsTitle))
        );
        assert_eq!(
            window.find("nav-settings").label(),
            Some(chrome(&UiLanguage::arabic(), ChromeKey::NavSettings))
        );
        assert_eq!(
            window.find("settings-restart-tour").label(),
            Some(chrome(&UiLanguage::arabic(), ChromeKey::SettingsTour)),
            "choosing Arabic must restore Arabic Settings chrome"
        );
    })
    .unwrap();
    let mut saved = Vec::new();
    while saved.len() < 3 {
        if let Command::Models(ModelCommand::SetLanguage { language }) =
            commands.try_recv().expect("language saved")
        {
            saved.push(language);
        }
    }
    assert_eq!(
        saved.iter().map(UiLanguage::tag).collect::<Vec<_>>(),
        ["tr", "en", "ar"]
    );
    events
        .send_blocking(Event::Models(ModelEvent::PreferencesChanged(
            ModelPreferences {
                language: UiLanguage::from_tag("tr"),
                ..ModelPreferences::default()
            },
        )))
        .unwrap();
    events
        .send_blocking(Event::Auth(sovra_core::AuthEvent::GoogleSignInStarted {
            auth_url: "https://example.test/google".into(),
        }))
        .unwrap();
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(16));
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(
            !sovra_ui::design::is_rtl(cx),
            "Turkish cancel stays left to right"
        );
        assert_eq!(
            window.find("login-google-cancel-btn").label(),
            Some("İptal")
        );
        window.click("login-google-open-again-btn", cx);
        let open_requests = std::iter::from_fn(|| commands.try_recv().ok())
            .filter(|cmd| {
                matches!(
                    cmd,
                    Command::Auth(sovra_core::AuthCommand::OpenGoogleSignInPage)
                )
            })
            .count();
        assert_eq!(
            open_requests, 2,
            "the automatic handoff and retry both open the pending Google page"
        );
    })
    .unwrap();
    // The external browser owns focus while the person signs in.
    cx.add_empty_window()
        .update(|other, _| other.activate_window());
    assert_ne!(cx.update(|app| app.active_window()), Some(window.into()));
    events
        .send_blocking(Event::Auth(sovra_core::AuthEvent::SignedIn {
            session: sovra_core::AuthSession {
                account_id: "test-account".into(),
                email: "test@example.com".into(),
                full_name: "Ahmed Al Mansoori".into(),
                provider: sovra_core::auth::AuthProvider::Password,
                signed_in_at: sovra_core::Timestamp(1),
            },
            new_account: false,
        }))
        .unwrap();
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(16));
    cx.run_until_parked();
    assert_eq!(cx.update(|app| app.active_window()), Some(window.into()));
    events
        .send_blocking(Event::Models(ModelEvent::PreferencesChanged(
            ModelPreferences {
                language: UiLanguage::english(),
                ..ModelPreferences::default()
            },
        )))
        .unwrap();
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(16));
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(
            window.find("nav-settings").label(),
            Some(chrome(&UiLanguage::english(), ChromeKey::NavSettings))
        );
        assert_eq!(
            window.find("chat-new-btn").label(),
            Some(chrome(&UiLanguage::english(), ChromeKey::NavNewChatHint))
        );
        nav::click_in_sidebar(window, "nav-chat", cx);
        window.render_frame(cx);
        let name = shell
            .read(cx)
            .workspace()
            .user
            .full_name
            .split_whitespace()
            .next()
            .unwrap_or(chrome(&UiLanguage::english(), ChromeKey::ChatWelcomeGuest));
        let welcome =
            chrome(&UiLanguage::english(), ChromeKey::ChatWelcomeTitle).replace("{name}", name);
        assert_eq!(
            window.find("chat-welcome-title").label(),
            Some(welcome.as_str())
        );
        assert_eq!(
            window.find("chat-welcome-help-hint").label(),
            Some(chrome(
                &UiLanguage::english(),
                ChromeKey::ChatWelcomeHelpHint
            ))
        );
        assert_eq!(
            shell.read(cx).composer_placeholder(cx),
            chrome(&UiLanguage::english(), ChromeKey::ChatComposerPlaceholder)
        );
        assert_eq!(
            shell.read(cx).login_password_placeholder(cx),
            chrome(&UiLanguage::english(), ChromeKey::LoginPasswordPlaceholder)
        );
        window.click("sidebar-user-profile", cx);
        window.render_frame(cx);
        window.click("settings-sign-out-btn", cx);
        window.render_frame(cx);
        assert_eq!(
            window.find("login-submit-btn").label(),
            Some(chrome(&UiLanguage::english(), ChromeKey::LoginSignIn))
        );
        assert_eq!(
            shell.read(cx).login_password_placeholder(cx),
            chrome(&UiLanguage::english(), ChromeKey::LoginPasswordPlaceholder)
        );
    })
    .unwrap();
}

#[gpui_kit::test]
fn setup_with_saved_key_only_shows_step_two_and_curated_recommendations(cx: &mut TestAppContext) {
    let (client, commands, events) = Client::loopback();
    let (window, _) = open_shell(cx, client, 1280., 820.);

    let mut free = model("openrouter/free", "Free Starter", "text", false);
    free.pricing = [
        ("prompt".into(), "0".into()),
        ("completion".into(), "0".into()),
    ]
    .into();
    let mut smart = model("anthropic/claude-3.5-sonnet", "Claude Sonnet", "text", true);
    smart.pricing = [
        ("prompt".into(), "0.000003".into()),
        ("completion".into(), "0.000015".into()),
    ]
    .into();
    let mut thinker = model("deepseek/deepseek-r1", "DeepSeek R1", "text", true);
    thinker.supported_parameters.push("reasoning".into());
    thinker.pricing = [
        ("prompt".into(), "0.000002".into()),
        ("completion".into(), "0.000004".into()),
    ]
    .into();

    let mut connection = ModelConnection::new("router", ProviderKind::OpenRouter);
    connection.has_credential = true;
    connection.key_preview = "sk-or-••••1234".into();

    events
        .send_blocking(Event::Models(ModelEvent::Loaded {
            connections: vec![connection],
            preferences: ModelPreferences::default(),
        }))
        .unwrap();
    events
        .send_blocking(Event::Models(ModelEvent::CatalogLoaded {
            connection_id: "router".into(),
            snapshot: CatalogSnapshot {
                models: vec![free, smart, thinker],
                fetched_at: 10,
            },
            cached: false,
        }))
        .unwrap();
    cx.run_until_parked();

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        nav::click_in_sidebar(window, "nav-models", cx);
        window.render_frame(cx);

        // Step 1 connection action must be hidden when key is already connected!
        assert!(window.try_find("models-home-connect").is_none());
        assert!(window.try_find("models-home-local").is_none());
        // Step 1 completion badge and Step 2 curated recommendation cards must be visible.
        assert!(window.find("models-home-step1-done").visible());
        assert!(window.find(("models-home-rec", 0usize)).visible());
        assert!(window.find(("models-home-rec", 1usize)).visible());
        assert!(window.find(("models-home-rec", 2usize)).visible());
        // Prices read as cost per message, never per-million-token rates.
        let prices: Vec<_> = (0..3usize)
            .map(|index| {
                window
                    .find(("models-home-rec-price", index))
                    .label()
                    .map(str::to_owned)
            })
            .collect();
        assert_eq!(
            prices.iter().map(Option::as_deref).collect::<Vec<_>>(),
            [
                Some("Free"),
                Some("About 1¢ a message"),
                Some("About 0.5¢ a message")
            ]
        );

        // Also verify direct 1-click model activation in the full catalog row.
        window.click("models-browse-all", cx);
        window.render_frame(cx);
        assert!(window.find(("model-use-row", 0usize)).visible());
        window.click(("model-use-row", 0usize), cx);
    })
    .unwrap();

    let mut activated = false;
    while let Ok(cmd) = commands.try_recv() {
        if matches!(cmd, Command::Models(ModelCommand::Activate { .. })) {
            activated = true;
        }
    }
    assert!(
        activated,
        "clicking Use Model on a catalog row must dispatch Activate"
    );
}

/// Saving a key during setup leads straight on: to the chat when a model was already
/// chosen, or to picking one otherwise. Nobody is left on a settings form.
#[gpui_kit::test]
fn saving_a_key_during_setup_continues_to_the_next_step(cx: &mut TestAppContext) {
    for chosen in [true, false] {
        let (client, commands, events) = Client::loopback();
        let (window, shell) = open_shell(cx, client, 1280., 1000.);
        let chat = model("example/chat", "Chat", "text", false);
        let key = chat.key("openrouter");
        let connection = ModelConnection::new("openrouter", ProviderKind::OpenRouter);
        let preferences = ModelPreferences {
            active: chosen.then(|| key.clone()),
            ..ModelPreferences::default()
        };
        for event in [
            ModelEvent::Loaded {
                connections: vec![connection.clone()],
                preferences: preferences.clone(),
            },
            ModelEvent::CatalogLoaded {
                connection_id: "openrouter".into(),
                snapshot: CatalogSnapshot {
                    models: vec![chat],
                    fetched_at: 1,
                },
                cached: false,
            },
        ] {
            events.send_blocking(Event::Models(event)).unwrap();
        }
        cx.run_until_parked();
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            nav::click_in_sidebar(window, "nav-models", cx);
            window.click(
                if chosen {
                    "models-home-add-key"
                } else {
                    "models-home-connect"
                },
                cx,
            );
            window.render_frame(cx);
            window.click("connection-key", cx);
            window.input("sk-or-test-key", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            window.click("connection-save", cx);
        })
        .unwrap();
        assert!(
            std::iter::from_fn(|| commands.try_recv().ok())
                .any(|c| matches!(c, Command::Models(ModelCommand::SaveConnection { .. }))),
            "the key is saved"
        );
        let mut saved = connection.clone();
        saved.has_credential = true;
        for event in [
            ModelEvent::Loaded {
                connections: vec![saved],
                preferences,
            },
            ModelEvent::ConnectionSaved {
                id: "openrouter".into(),
            },
        ] {
            events.send_blocking(Event::Models(event)).unwrap();
        }
        cx.run_until_parked();
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            let tab = shell.read(cx).workspace().active_tab;
            if chosen {
                assert_eq!(tab, sovra_core::NavTab::Chat);
            } else {
                assert_eq!(tab, sovra_core::NavTab::Models);
                assert!(window.find("models-setup-home").visible());
                assert!(window.find("models-home-step1-done").visible());
            }
        })
        .unwrap();
    }
}

#[gpui_kit::test]
fn a_new_person_sees_one_next_step_in_an_empty_chat(cx: &mut TestAppContext) {
    for (width, height, scale) in [(640., 420., 100), (2560., 1440., 100), (1280., 820., 200)] {
        let (client, _commands, events) = Client::loopback();
        let (window, shell) = open_shell(cx, client, width, height);
        cx.update(|cx| {
            sovra_ui::design::set_interface_scale(InterfaceScale::from_percent(scale), cx);
        });
        for event in fixture_events(Vec::new()) {
            events
                .send_blocking(Event::Models(event))
                .expect("event delivered");
        }
        cx.run_until_parked();
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            let at = format!("{width}x{height}@{scale}");
            assert!(window.find("chat-first-step").visible(), "{at}");
            assert_eq!(
                window.find("chat-first-step-title").label(),
                Some("First, connect an AI"),
                "{at}: a new person reads the first step in English"
            );
            assert!(
                window.try_find(("chat-starter", 0usize)).is_none(),
                "{at}: no starter questions before an AI can answer"
            );
            assert!(
                window.try_find("sovra-setup-coach-strip").is_none(),
                "{at}: one call to action, not two"
            );
            // The welcome card scrolls above the composer in a short window.
            for _ in 0..40 {
                window.render_frame(cx);
                let action = window.find("chat-first-step-action").bounds();
                let pane = window.find("chat-welcome").bounds();
                if action.top() >= pane.top() && action.bottom() <= pane.bottom() {
                    break;
                }
                window.scroll(
                    "chat-welcome",
                    ScrollDelta::Pixels(point(px(0.), pane.center().y - action.center().y)),
                    cx,
                );
            }
            window.render_frame(cx);
            let action = window.find("chat-first-step-action").bounds();
            let pane = window.find("chat-welcome").bounds();
            let viewport = window.viewport_size();
            assert!(
                action.left() >= px(0.)
                    && action.right() <= viewport.width
                    && action.top() >= pane.top()
                    && action.bottom() <= pane.bottom()
                    && window.find("chat-first-step-action").visible(),
                "{at}: the button is reachable inside {pane:?}: {action:?}"
            );
            window.click("chat-first-step-action", cx);
            window.render_frame(cx);
            assert_eq!(
                shell.read(cx).workspace().active_tab,
                sovra_core::NavTab::Connections,
                "{at}: the button goes straight to connecting an AI"
            );
        })
        .expect("window exists");
        cx.update(|cx| {
            sovra_ui::design::set_interface_scale(InterfaceScale::default(), cx);
        });
    }
}

#[gpui_kit::test]
fn sign_in_starts_in_english_offers_arabic_and_hides_google_until_set_up(cx: &mut TestAppContext) {
    let (client, commands, events) = Client::loopback();
    let (window, _shell) = open_shell(cx, client, 1000., 760.);
    let loaded = |google_ready| {
        Event::Auth(sovra_core::AuthEvent::Loaded {
            session: None,
            has_accounts: false,
            google_ready,
        })
    };
    events.send_blocking(loaded(false)).expect("auth loaded");
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.find("sovra-login-screen").visible());
        assert_eq!(
            window.find("login-welcome-title").label(),
            Some("Create your account")
        );
        assert!(window.find("login-language-en").visible());
        assert!(window.find("login-language-ar").visible());
        assert!(
            window.try_find("login-google-btn").is_none(),
            "Google stays hidden until this copy can sign in with it"
        );
        window.click("login-language-ar", cx);
        window.render_frame(cx);
        assert!(sovra_ui::design::is_rtl(cx), "Arabic reads right to left");
        assert_eq!(
            window.find("login-welcome-title").label(),
            Some(chrome(&UiLanguage::arabic(), ChromeKey::LoginCreateTitle))
        );
        window.click("login-language-en", cx);
        window.render_frame(cx);
        assert!(!sovra_ui::design::is_rtl(cx));
    })
    .expect("window exists");
    let chosen: Vec<_> = std::iter::from_fn(|| commands.try_recv().ok())
        .filter_map(|command| match command {
            Command::Models(ModelCommand::SetLanguage { language }) => Some(language),
            _ => None,
        })
        .collect();
    assert_eq!(chosen, [UiLanguage::arabic(), UiLanguage::english()]);

    events.send_blocking(loaded(true)).expect("auth loaded");
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        let google = window.find("login-google-btn");
        assert!(google.visible());
        assert!(google.bounds().top() >= window.find("login-submit-btn").bounds().bottom());
        window.click("login-google-btn", cx);
    })
    .expect("window exists");
    assert!(
        std::iter::from_fn(|| commands.try_recv().ok()).any(|command| matches!(
            command,
            Command::Auth(sovra_core::AuthCommand::StartGoogleSignIn)
        ))
    );
}

#[gpui_kit::test]
fn every_local_preset_is_reachable_at_all_supported_sizes(cx: &mut TestAppContext) {
    for (width, height, scale) in [(640., 420., 100), (2560., 1440., 100), (640., 420., 200)] {
        for mode in [ThemeMode::Light, ThemeMode::Dark] {
            let (client, _commands, events) = Client::loopback();
            let (window, shell) = open_shell(cx, client, width, height);
            events
                .send_blocking(Event::Models(ModelEvent::Loaded {
                    connections: vec![],
                    preferences: ModelPreferences {
                        interface_scale: InterfaceScale::from_percent(scale),
                        appearance: if mode.is_dark() {
                            sovra_core::models::Appearance::Dark
                        } else {
                            sovra_core::models::Appearance::Light
                        },
                        ..ModelPreferences::default()
                    },
                }))
                .unwrap();
            cx.executor()
                .advance_clock(std::time::Duration::from_millis(16));
            cx.run_until_parked();
            cx.update_window(window.into(), |_, window, cx| {
                shell.update(cx, |shell, cx| {
                    shell.select_tab(sovra_core::NavTab::Connections, cx);
                });
                window.render_frame(cx);
                // The page's real add-connection control, also used by onboarding.
                for _ in 0..40 {
                    let bounds = window.find("connection-action-compatible").bounds();
                    let pane = window.find("connections-scroll").bounds();
                    if bounds.top() >= pane.top() && bounds.bottom() <= pane.bottom() {
                        break;
                    }
                    window.scroll(
                        "connections-scroll",
                        ScrollDelta::Pixels(point(px(0.), px(-150.))),
                        cx,
                    );
                    window.render_frame(cx);
                }
                window.click("connection-action-compatible", cx);
                window.render_frame(cx);
                for (index, preset) in sovra_core::models::CONNECTION_PRESETS.iter().enumerate() {
                    let id = ("connection-preset", index);
                    let mut reached = false;
                    for _ in 0..60 {
                        window.render_frame(cx);
                        let bounds = window.find(id).bounds();
                        let pane = window.find("connections-scroll").bounds();
                        assert!(
                            bounds.left() >= pane.left() && bounds.right() <= pane.right(),
                            "{} overflows at {width}/{scale}: {bounds:?} {pane:?}",
                            preset.name
                        );
                        if bounds.top() >= pane.top() && bounds.bottom() <= pane.bottom() {
                            reached = true;
                            break;
                        }
                        let delta = if bounds.top() < pane.top() {
                            pane.top() - bounds.top()
                        } else {
                            pane.bottom() - bounds.bottom()
                        };
                        window.scroll(
                            "connections-scroll",
                            ScrollDelta::Pixels(point(px(0.), delta)),
                            cx,
                        );
                    }
                    assert!(
                        reached,
                        "{} must be reachable at {width}/{scale}",
                        preset.name
                    );
                    window.click(id, cx);
                }
            })
            .unwrap();
        }
    }
}

#[gpui_kit::test]
fn the_models_tour_button_goes_away_once_the_tour_is_done(cx: &mut TestAppContext) {
    let (client, _commands, events) = Client::loopback();
    let (window, shell) = open_shell(cx, client, 1600., 820.);
    for event in fixture_events(vec![model("example/alpha", "Alpha", "text", true)]) {
        events
            .send_blocking(Event::Models(event))
            .expect("test operation succeeds");
    }
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        nav::click_in_sidebar(window, "nav-models", cx);
        window.render_frame(cx);
        assert!(window.find("models-start-tour").visible());
    })
    .expect("test operation succeeds");

    let done = ModelPreferences {
        onboarding_completed: true,
        ..ModelPreferences::default()
    };
    events
        .send_blocking(Event::Models(ModelEvent::PreferencesChanged(done)))
        .expect("test operation succeeds");
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.find("models-browse-all").visible());
        assert!(window.try_find("models-start-tour").is_none());
        // Settings keeps the way back in.
        shell.update(cx, |shell, cx| {
            shell.select_tab(sovra_core::NavTab::Settings, cx);
        });
        window.render_frame(cx);
        assert!(window.find("settings-restart-tour").visible());
    })
    .expect("test operation succeeds");
}
