//! Check the design contract where failures affect readability or real UI behaviour.

use crate::nav;

#[path = "styling/agent_progress.rs"]
mod agent_progress;
#[path = "styling/artifact_library.rs"]
mod artifact_library;
#[path = "styling/artifact_source.rs"]
mod artifact_source;
#[path = "styling/chat_ai_on_models.rs"]
mod chat_ai_on_models;
#[path = "styling/chat_ai_phone.rs"]
mod chat_ai_phone;
#[path = "styling/chat_keyboard.rs"]
mod chat_keyboard;
#[path = "styling/chat_navigation.rs"]
mod chat_navigation;
#[path = "styling/code_agents.rs"]
mod code_agents;
#[path = "styling/code_console.rs"]
mod code_console;
#[path = "styling/code_git.rs"]
mod code_git;
#[path = "styling/code_live_output.rs"]
mod code_live_output;
#[path = "styling/code_panel.rs"]
mod code_panel;
#[path = "styling/code_phone.rs"]
mod code_phone;
#[path = "styling/code_unfinished.rs"]
mod code_unfinished;
#[path = "styling/code_workspace.rs"]
mod code_workspace;
#[path = "styling/composer_hint.rs"]
mod composer_hint;
#[path = "styling/connection_feedback.rs"]
mod connection_feedback;
#[path = "styling/decisions.rs"]
mod decisions;
#[path = "styling/development.rs"]
mod development;
#[path = "styling/file_knowledge.rs"]
mod file_knowledge;
#[path = "styling/help_hint.rs"]
mod help_hint;
#[path = "styling/history_skill_pill.rs"]
mod history_skill_pill;
#[path = "styling/keyboard_in_sight.rs"]
mod keyboard_in_sight;
#[path = "styling/knowledge_profile.rs"]
mod knowledge_profile;
#[path = "styling/look.rs"]
mod look;
#[path = "styling/media_cards.rs"]
mod media_cards;
#[path = "styling/memory_citations.rs"]
mod memory_citations;
#[path = "styling/memory_directory.rs"]
mod memory_directory;
#[path = "styling/memory_exploration.rs"]
mod memory_exploration;
#[path = "styling/memory_graph.rs"]
mod memory_graph;
#[path = "styling/memory_sources.rs"]
mod memory_sources;
#[path = "styling/messaging.rs"]
mod messaging;
#[path = "styling/microsoft.rs"]
mod microsoft;
#[path = "styling/more_pages_phone.rs"]
mod more_pages_phone;
#[path = "styling/notifications.rs"]
mod notifications;
#[path = "styling/phone_words.rs"]
mod phone_words;
#[path = "styling/plugins.rs"]
mod plugins;
#[path = "styling/pool_cards.rs"]
mod pool_cards;
#[path = "styling/raspberry_pi.rs"]
mod raspberry_pi;
#[path = "styling/records.rs"]
mod records;
#[path = "styling/remote_control.rs"]
mod remote_control;
#[path = "styling/research_board.rs"]
mod research_board;
#[path = "styling/schedules.rs"]
mod schedules;
#[path = "styling/screen_questions.rs"]
mod screen_questions;
#[path = "styling/screens.rs"]
mod screens;
#[path = "styling/skills_example.rs"]
mod skills_example;
#[path = "styling/storage.rs"]
mod storage;
#[path = "styling/terminal.rs"]
mod terminal;
#[path = "styling/training.rs"]
mod training;
#[path = "styling/unsent.rs"]
mod unsent;
#[path = "styling/voice.rs"]
mod voice;
#[path = "styling/welcome.rs"]
mod welcome;
#[path = "styling/whatsapp_link.rs"]
mod whatsapp_link;
#[path = "styling/workflow_apps.rs"]
mod workflow_apps;
#[path = "styling/workflow_board.rs"]
mod workflow_board;
#[path = "styling/workflow_building.rs"]
mod workflow_building;
#[path = "styling/workflow_filling_in.rs"]
mod workflow_filling_in;
#[path = "styling/workflow_in_a_project.rs"]
mod workflow_in_a_project;
#[path = "styling/workflow_needs.rs"]
mod workflow_needs;
#[path = "styling/workflow_phone.rs"]
mod workflow_phone;
#[path = "styling/workflow_plan.rs"]
mod workflow_plan;
#[path = "styling/workflow_questions.rs"]
mod workflow_questions;
#[path = "styling/workflow_running.rs"]
mod workflow_running;
#[path = "styling/workflow_runs.rs"]
mod workflow_runs;
#[path = "styling/workflow_sample.rs"]
mod workflow_sample;
#[path = "styling/workflow_shortcuts.rs"]
mod workflow_shortcuts;
#[path = "styling/workflow_signs.rs"]
mod workflow_signs;
#[path = "styling/workflow_step_editor.rs"]
mod workflow_step_editor;
#[path = "styling/workflow_watch.rs"]
mod workflow_watch;
#[path = "styling/workflows_place.rs"]
mod workflows_place;
#[path = "styling/workspace_fit.rs"]
mod workspace_fit;

use gpui_kit::component::{ActiveTheme as _, Root, Theme, ThemeMode};
use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{AppContext as _, Hsla, Rgba, TestAppContext, px, size};
use sovra_runtime::Client;
use sovra_ui::{Shell, design};

fn contrast(a: Hsla, b: Hsla) -> f32 {
    let luminance = |color: Hsla| {
        let color = Rgba::from(color);
        let linear = |v: f32| {
            if v <= 0.04045 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * linear(color.r) + 0.7152 * linear(color.g) + 0.0722 * linear(color.b)
    };
    let a = luminance(a);
    let b = luminance(b);
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

#[gpui_kit::test]
fn both_modes_keep_native_components_and_product_surfaces_readable(cx: &mut TestAppContext) {
    let (client, _commands, _events) = Client::loopback();
    cx.update(|cx| {
        sovra_ui::init(client, cx);
        for mode in [ThemeMode::Dark, ThemeMode::Light, ThemeMode::Dark] {
            Theme::change(mode, None, cx);
            let theme = cx.theme();
            let t = design::tokens(cx);
            assert!(theme.theme_name().starts_with("Sovra "));
            assert_eq!(
                gpui_kit::base::Theme::global(cx).tokens,
                theme.semantic_tokens()
            );
            for background in [
                t.canvas,
                t.chrome,
                t.canvas.blend(t.glass),
                t.subtle,
                t.matte,
                t.elevated,
                t.code_background,
                t.assistant_background,
            ] {
                for foreground in [
                    theme.foreground,
                    theme.muted_foreground,
                    t.text_secondary,
                    theme.link,
                ] {
                    assert!(
                        contrast(foreground, background) >= 4.5,
                        "{mode:?}: text contrast {}",
                        contrast(foreground, background)
                    );
                }
                assert!(
                    contrast(theme.ring, background) >= 3.0,
                    "focus ring contrast"
                );
                assert!(
                    contrast(theme.input, background) >= 3.0,
                    "input boundary contrast"
                );
            }
            for (index, foreground) in t.terminal.into_iter().enumerate() {
                assert!(
                    contrast(foreground, t.code_background) >= 4.5,
                    "{mode:?}: terminal colour {index} contrast {}",
                    contrast(foreground, t.code_background)
                );
            }
            for (foreground, background) in [
                (theme.primary_foreground, theme.primary),
                (theme.danger_foreground, theme.danger),
                (theme.success_foreground, theme.success),
                (theme.warning_foreground, theme.warning),
                (theme.info_foreground, theme.info),
            ] {
                assert!(
                    contrast(foreground, background) >= 4.5,
                    "filled control contrast"
                );
            }
            // Category tiles carry icons and small counts, so they are held to text contrast.
            let tiles = t.tiles;
            for (name, tone) in std::iter::once(("neutral", tiles.neutral))
                .chain(tiles.categories.iter().map(|tone| ("category", *tone)))
            {
                assert!(
                    contrast(tone.foreground, tone.background) >= 4.5,
                    "{mode:?}: {name} tile contrast {}",
                    contrast(tone.foreground, tone.background)
                );
                assert!(
                    contrast(tone.foreground, t.matte) >= 3.0,
                    "{mode:?}: {name} tile ink on a card {}",
                    contrast(tone.foreground, t.matte)
                );
            }
            for token in [
                theme.tokens.button_primary,
                theme.tokens.button_primary_hover,
            ] {
                assert_ne!(
                    token.background,
                    token.color.into(),
                    "brand gradient was lost"
                );
                let background = serde_json::to_value(token.background).unwrap();
                for stop in background["colors"].as_array().unwrap() {
                    let color: Hsla = serde_json::from_value(stop["color"].clone()).unwrap();
                    assert!(
                        contrast(theme.button_primary_foreground, color) >= 4.5,
                        "gradient label contrast"
                    );
                }
            }
        }
        cx.set_reduce_motion(true);
        let motion = design::tokens(cx).motion;
        assert!(motion.enter.is_zero() && motion.exit.is_zero() && motion.press.is_zero());
        assert!(motion.help_hint.is_zero());
        assert_eq!(motion.enter_distance, px(0.));
    });
}

#[gpui_kit::test]
fn appearance_lives_in_settings_at_minimum_and_default_window_sizes(cx: &mut TestAppContext) {
    let (client, _commands, _events) = Client::loopback();
    cx.update(|cx| sovra_ui::init(client, cx));
    for dimensions in [size(px(640.), px(420.)), size(px(1100.), px(720.))] {
        let window = cx.open_window(dimensions, |window, cx| {
            let shell = cx.new(|cx| Shell::new(0, window, cx));
            Root::new(shell, window, cx)
        });
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            // The title bar stays empty: no product name, no appearance switch.
            assert!(window.try_find("toggle-appearance").is_none());
            assert!(window.try_find("title-logo").is_none());
            nav::click_in_sidebar(window, "nav-settings", cx);
            window.render_frame(cx);
            for id in ["settings-theme-light", "settings-theme-dark"] {
                let button = window.find(id);
                assert!(button.visible());
                assert!(
                    button.bounds().left() >= px(0.) && button.bounds().right() <= dimensions.width
                );
                assert!(
                    button.bounds().top() >= px(0.)
                        && button.bounds().bottom() <= dimensions.height
                );
            }
            assert_eq!(
                window.find("settings-theme-light").label(),
                Some(sovra_core::models::chrome(
                    &sovra_core::models::UiLanguage::default(),
                    sovra_core::models::ChromeKey::SettingsLightA11y,
                ))
            );
            window.click("settings-theme-light", cx);
            assert!(!cx.theme().is_dark());
            window.render_frame(cx);
            // Keyboard users reach the switch through native traversal too.
            for _ in 0..30 {
                window.press("tab", cx);
                if window.find("settings-theme-dark").focused() == Some(true) {
                    break;
                }
            }
            assert_eq!(window.find("settings-theme-dark").focused(), Some(true));
            window.press("space", cx);
            assert!(cx.theme().is_dark());
        })
        .unwrap();
    }
}

#[gpui_kit::test]
fn settings_search_filters_controls_and_recovers_from_no_results(cx: &mut TestAppContext) {
    use sovra_core::models::InterfaceScale;

    let (client, _commands, _events) = Client::loopback();
    cx.update(|cx| sovra_ui::init(client, cx));
    for mode in [ThemeMode::Light, ThemeMode::Dark] {
        for (width, height, scale) in [(640., 420., 100), (2560., 1440., 100), (640., 420., 200)] {
            cx.update(|cx| {
                Theme::change(mode, None, cx);
                design::set_interface_scale(InterfaceScale::from_percent(scale), cx);
            });
            let handle = cx.open_window(size(px(width), px(height)), |window, cx| {
                Root::new(cx.new(|cx| Shell::new(0, window, cx)), window, cx)
            });
            cx.update_window(handle.into(), |_, window, cx| {
                window.render_frame(cx);
                nav::click_in_sidebar(window, "nav-settings", cx);
            })
            .unwrap();
            for (query, result) in [
                ("password", "settings-account-security-summary"),
                ("memory", "settings-agent-behavior"),
                ("zzzzzz", "settings-no-results"),
            ] {
                decisions::settle(cx);
                cx.update_window(handle.into(), |_, window, cx| {
                    for _ in 0..3 {
                        window.render_frame(cx);
                    }
                    assert!(window.try_find("settings-appearance").is_some());
                    assert!(window.try_find("settings-no-results").is_none());
                    assert!(window.try_find("settings-search-clear").is_none());
                    window.click("settings-search", cx);
                    window.input(query, cx);
                })
                .unwrap();
                decisions::settle(cx);
                cx.update_window(handle.into(), |_, window, cx| {
                    window.render_frame(cx);
                    let pane = window.find("sovra-settings-view").bounds();
                    let label = format!("{query}, {mode:?} {width}×{height} at {scale}%");
                    for id in ["settings-search", "settings-search-clear", result] {
                        let bounds = window.find(id).bounds();
                        assert!(
                            bounds.left() >= pane.left() && bounds.right() <= pane.right(),
                            "{label}: {id} overflows {pane:?}: {bounds:?}"
                        );
                        if id != result {
                            assert!(pane.contains(&bounds.center()), "{label}: {id} unreachable");
                        }
                    }
                    assert!(window.try_find("settings-appearance").is_none(), "{label}");
                    assert_eq!(
                        window.try_find("settings-open-security").is_some(),
                        query == "password",
                        "{label}"
                    );
                    assert_eq!(
                        window.try_find("settings-agent-behavior").is_some(),
                        query == "memory",
                        "{label}"
                    );
                    window.click("settings-search-clear", cx);
                })
                .unwrap();
            }
            decisions::settle(cx);
            cx.update_window(handle.into(), |_, window, cx| {
                window.render_frame(cx);
                assert!(window.try_find("settings-no-results").is_none());
                assert!(window.try_find("settings-search-clear").is_none());
                assert!(window.try_find("settings-appearance").is_some());
                window.remove_window();
            })
            .unwrap();
        }
    }
}

#[gpui_kit::test]
fn buttons_and_clickable_controls_use_pointer_cursor(cx: &mut TestAppContext) {
    use gpui_kit::{CursorStyle, Styled as _};

    let (client, _commands, _events) = Client::loopback();
    cx.update(|cx| {
        sovra_ui::init(client, cx);
        let mut standard = design::button("test-btn", "Action", cx);
        assert_eq!(
            standard.style().mouse_cursor,
            Some(CursorStyle::PointingHand),
            "design::button must set a pointer cursor"
        );
        let mut primary = design::primary_button("test-primary-btn", "Primary", cx);
        assert_eq!(
            primary.style().mouse_cursor,
            Some(CursorStyle::PointingHand),
            "design::primary_button must set a pointer cursor"
        );
    });
}

#[gpui_kit::test]
fn your_chat_ai_actions_are_keyboard_operable(cx: &mut TestAppContext) {
    use sovra_core::{
        Event, NavTab,
        models::{ModelConnection, ModelEvent, ModelKey, ModelPreferences, ProviderKind},
    };
    let (client, _commands, events) = Client::loopback();
    cx.update(|cx| sovra_ui::init(client, cx));
    let mut shell_entity = None;
    let window = cx.open_window(size(px(1100.), px(720.)), |window, cx| {
        let shell = cx.new(|cx| Shell::new(0, window, cx));
        shell_entity = Some(shell.clone());
        Root::new(shell, window, cx)
    });
    let shell = shell_entity.unwrap();
    let mut connection = ModelConnection::new("test", ProviderKind::OpenRouter);
    connection.has_credential = true;
    events
        .send_blocking(Event::Models(ModelEvent::Loaded {
            connections: vec![connection],
            preferences: ModelPreferences {
                active: Some(ModelKey {
                    connection_id: "test".into(),
                    model_id: "chat-ai".into(),
                }),
                ..Default::default()
            },
        }))
        .unwrap();
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(16));
    cx.run_until_parked();
    for (id, destination) in [
        ("models-home-chat", NavTab::Chat),
        ("models-home-change", NavTab::Models),
    ] {
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            nav::click_in_sidebar(window, "nav-models", cx);
            window.render_frame(cx);
            for _ in 0..50 {
                window.press("tab", cx);
                if window.find(id).focused() == Some(true) {
                    break;
                }
            }
            assert_eq!(
                window.find(id).focused(),
                Some(true),
                "keyboard focus must reach {id}"
            );
            window.press("space", cx);
        })
        .unwrap();
        // Go to chat tells the shell, which answers once the press is done.
        cx.run_until_parked();
        assert_eq!(
            shell.read_with(cx, |shell, _| shell.workspace().active_tab),
            destination,
            "{id}"
        );
    }
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(
            window.try_find("models-home-change-choices").is_some(),
            "Change model lists the other AIs in place"
        );
    })
    .unwrap();
}

#[gpui_kit::test]
fn workspace_pages_and_actions_fit_compact_windows(cx: &mut TestAppContext) {
    let (client, _commands, events) = Client::loopback();
    cx.update(|cx| sovra_ui::init(client, cx));
    let dimensions = size(px(640.), px(420.));
    let window = cx.open_window(dimensions, |window, cx| {
        let shell = cx.new(|cx| Shell::new(0, window, cx));
        Root::new(shell, window, cx)
    });
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        nav::click_in_sidebar(window, "nav-schedules", cx);
        window.render_frame(cx);
        window.click("schedule-create-toggle-btn", cx);
        window.render_frame(cx);
        schedules::reveal(window, "schedule-name-input", cx);
        window.click("schedule-name-input", cx);
        window.input("Weekday briefing", cx);
        schedules::reveal(window, "schedule-prompt-input", cx);
        window.click("schedule-prompt-input", cx);
        window.input("Give me a short briefing of what's on today", cx);
        schedules::reveal(window, "schedule-save-btn", cx);
        window.click("schedule-save-btn", cx);
        window.render_frame(cx);
        assert!(window.find("schedule-create-form").visible());
    })
    .unwrap();
    let mut book = sovra_core::ScheduleBook::default();
    let saved = sovra_core::create_in_book(
        &mut book,
        "Weekday briefing",
        "",
        "Give me a short briefing of what's on today",
        None,
        sovra_core::Timestamp(1),
        &sovra_core::LocalZone::utc(),
    )
    .unwrap();
    events
        .send_blocking(sovra_core::Event::Schedule(sovra_core::snapshot_event(
            &book,
            &sovra_core::LocalZone::utc(),
        )))
        .unwrap();
    events
        .send_blocking(sovra_core::Event::Schedule(
            sovra_core::ScheduleEvent::Created {
                schedule: Box::new(saved),
            },
        ))
        .unwrap();
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(16));
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.find("schedules-timeline").visible());
        assert!(window.find(("schedule-lane", 0usize)).visible());
        assert!(window.find("schedules-now-marker").visible());
        for mode in [ThemeMode::Dark, ThemeMode::Light] {
            Theme::change(mode, Some(window), cx);
            window.render_frame(cx);
            for (tab, page) in [
                ("nav-knowledge", "sovra-knowledge-view"),
                ("nav-schedules", "sovra-schedules-view"),
                ("nav-workflows", "sovra-workflows-view"),
                ("nav-skills", "sovra-skills-view"),
                ("nav-plugins", "sovra-plugins-view"),
                ("nav-settings", "sovra-settings-view"),
                ("nav-connections", "connections-page"),
                ("nav-groups", "sovra-groups-view"),
                ("nav-models", "models-setup-home"),
            ] {
                nav::click_in_sidebar(window, tab, cx);
                window.render_frame(cx);
                let bounds = window.find(page).bounds();
                assert!(
                    bounds.left() >= px(0.) && bounds.right() <= dimensions.width,
                    "{page}"
                );
                assert!(
                    bounds.top() >= px(0.) && bounds.bottom() <= dimensions.height,
                    "{page}"
                );
                if tab == "nav-knowledge" {
                    assert!(
                        bounds.size.width >= px(500.),
                        "reading space must survive at minimum width"
                    );
                }
                if tab == "nav-schedules" {
                    let action = window.find(("schedule-run", 0usize));
                    assert!(
                        action.bounds().right() <= dimensions.width,
                        "schedule action overflow"
                    );
                    assert!(
                        action.focused().is_some(),
                        "schedule action needs native keyboard focus"
                    );
                }
            }
        }
    })
    .unwrap();
}

#[gpui_kit::test]
fn local_profile_signin_fits_both_themes_and_large_text(cx: &mut TestAppContext) {
    use sovra_core::auth::{AuthEvent, LocalProfile};
    for (width, height, scale) in [(640., 420., 100), (2560., 1440., 100), (640., 420., 200)] {
        for mode in [ThemeMode::Light, ThemeMode::Dark] {
            let (client, _commands, events) = Client::loopback();
            cx.update(|cx| {
                sovra_ui::init(client, cx);
                Theme::change(mode, None, cx);
                design::set_interface_scale(
                    sovra_core::models::InterfaceScale::from_percent(scale),
                    cx,
                );
            });
            let window = cx.open_window(size(px(width), px(height)), |window, cx| {
                let shell = cx.new(|cx| Shell::new(0, window, cx));
                Root::new(shell, window, cx)
            });
            for event in [
                AuthEvent::Loaded {
                    session: None,
                    has_accounts: true,
                    google_ready: false,
                },
                AuthEvent::LocalProfiles(vec![LocalProfile {
                    account_id: "local".into(),
                    full_name: "A person with a very long name that still needs to fit".into(),
                }]),
            ] {
                events
                    .send_blocking(sovra_core::Event::Auth(event))
                    .unwrap();
            }
            cx.executor()
                .advance_clock(std::time::Duration::from_millis(16));
            cx.run_until_parked();
            cx.update_window(window.into(), |_, window, cx| {
                let id = ("login-local-profile", 0usize);
                let mut reached = false;
                for _ in 0..40 {
                    window.render_frame(cx);
                    let page = window.find("sovra-login-screen").bounds();
                    let button = window.find(id).bounds();
                    assert!(
                        button.left() >= page.left() && button.right() <= page.right(),
                        "{button:?} overflows {page:?}"
                    );
                    if button.top() >= page.top() && button.bottom() <= page.bottom() {
                        reached = true;
                        break;
                    }
                    let delta = if button.top() < page.top() {
                        page.top() - button.top()
                    } else {
                        page.bottom() - button.bottom()
                    };
                    window.scroll(
                        "sovra-login-screen",
                        gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), delta)),
                        cx,
                    );
                }
                assert!(
                    reached,
                    "sign-in must be reachable at {width}x{height}, {scale}%, {mode:?}"
                );
                assert!(window.find(id).focused().is_some());
            })
            .unwrap();
        }
    }
}

#[gpui_kit::test]
fn login_controls_remain_reachable_at_every_interface_size(cx: &mut TestAppContext) {
    for (width, height, scale) in [(640., 420., 100), (2560., 1440., 100), (640., 420., 200)] {
        for mode in [ThemeMode::Dark, ThemeMode::Light] {
            let (client, _commands, events) = Client::loopback();
            cx.update(|cx| {
                sovra_ui::init(client, cx);
                Theme::change(mode, None, cx);
                design::set_interface_scale(
                    sovra_core::models::InterfaceScale::from_percent(scale),
                    cx,
                );
            });
            let window = cx.open_window(size(px(width), px(height)), |window, cx| {
                let shell = cx.new(|cx| Shell::new(0, window, cx));
                Root::new(shell, window, cx)
            });
            events
                .send_blocking(sovra_core::Event::Auth(sovra_core::AuthEvent::Loaded {
                    session: None,
                    has_accounts: true,
                    google_ready: false,
                }))
                .unwrap();
            cx.executor()
                .advance_clock(std::time::Duration::from_millis(16));
            cx.run_until_parked();
            cx.update_window(window.into(), |_, window, cx| {
                window.render_frame(cx);
                for id in [
                    "login-email-input",
                    "login-password-input",
                    "login-submit-btn",
                    "login-language",
                ] {
                    let mut reached = false;
                    for _ in 0..40 {
                        window.render_frame(cx);
                        let page = window.find("sovra-login-screen").bounds();
                        let bounds = window.find(id).bounds();
                        assert!(
                            bounds.left() >= page.left() && bounds.right() <= page.right(),
                            "{id} exceeds the viewport width"
                        );
                        if bounds.top() >= page.top() && bounds.bottom() <= page.bottom() {
                            reached = true;
                            break;
                        }
                        let delta = if bounds.top() < page.top() {
                            page.top() - bounds.top()
                        } else {
                            page.bottom() - bounds.bottom()
                        };
                        window.scroll(
                            "sovra-login-screen",
                            gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), delta)),
                            cx,
                        );
                    }
                    assert!(
                        reached,
                        "{id} must remain reachable at {width}x{height}, {scale}%, {mode:?}"
                    );
                }
            })
            .unwrap();
        }
    }
}

#[gpui_kit::test]
fn interface_scale_resizes_the_layout_and_survives_theme_changes(cx: &mut TestAppContext) {
    use sovra_core::models::InterfaceScale;
    let (client, _commands, _events) = Client::loopback();
    cx.update(|cx| sovra_ui::init(client, cx));
    let window = cx.open_window(size(px(1100.), px(720.)), |window, cx| {
        let shell = cx.new(|cx| Shell::new(0, window, cx));
        Root::new(shell, window, cx)
    });
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        let full = window.find("sovra-sidebar").bounds().size.width;
        assert!(full >= px(240.), "full sidebar at 100%: {full:?}");

        design::set_interface_scale(InterfaceScale::from_percent(150), cx);
        window.render_frame(cx);
        assert!((window.rem_size() - px(24.)).abs() < px(0.01));
        // 1100px is under 52.5rem at 24px/rem, so the sidebar yields to a rail.
        let rail = window.find("sovra-sidebar").bounds().size.width;
        assert!(rail < full, "zoomed sidebar collapses to a rail: {rail:?}");
        assert!(window.try_find("chat-history-rail-collapsed").is_some());
        let main = window.find("sovra-chat-main").bounds().size.width;
        let floor = design::tokens(cx)
            .layout
            .content_min_width
            .to_pixels(window.rem_size());
        assert!(
            main >= floor,
            "side panes yield before the main pane: {main:?}"
        );

        Theme::change(ThemeMode::Light, Some(window), cx);
        window.render_frame(cx);
        assert_eq!(design::interface_scale(cx).percent(), 150);

        design::set_interface_scale(InterfaceScale::default(), cx);
        window.render_frame(cx);
        assert_eq!(window.find("sovra-sidebar").bounds().size.width, full);
    })
    .unwrap();
}

#[gpui_kit::test]
fn wide_windows_keep_a_centred_readable_column(cx: &mut TestAppContext) {
    let (client, _commands, _events) = Client::loopback();
    cx.update(|cx| sovra_ui::init(client, cx));
    let dimensions = size(px(2560.), px(1440.));
    let window = cx.open_window(dimensions, |window, cx| {
        let shell = cx.new(|cx| Shell::new(0, window, cx));
        Root::new(shell, window, cx)
    });
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        let main = window.find("sovra-chat-main").bounds();
        let composer = window.find("chat-composer-input").bounds();
        let cap = design::tokens(cx)
            .chat
            .column_width
            .to_pixels(window.rem_size());
        assert!(composer.size.width <= cap, "{composer:?} exceeds {cap:?}");
        // The words stand after the chip inside the pill, so the pill is what
        // is centred, at the drawing's frame.
        let bar = window.find("sovra-composer-bar").bounds();
        let frame = design::tokens(cx)
            .cockpit
            .column_width
            .to_pixels(window.rem_size());
        assert!(
            bar.size.width <= frame + px(2.),
            "{bar:?} exceeds {frame:?}"
        );
        let left = bar.left() - main.left();
        let right = main.right() - bar.right();
        assert!(
            (left - right).abs() < px(80.),
            "column is centred: {left:?} vs {right:?}"
        );
        nav::click_in_sidebar(window, "nav-connections", cx);
        window.render_frame(cx);
        let connections = window.find("connections-page").bounds();
        assert!(
            connections.left() >= px(0.) && connections.right() <= dimensions.width,
            "connections page fits a wide window: {connections:?}"
        );
        assert!(window.find("connection-card-online-ai").visible());
    })
    .unwrap();
}

#[gpui_kit::test]
fn workspace_pages_fit_at_double_interface_size(cx: &mut TestAppContext) {
    use sovra_core::models::InterfaceScale;
    let (client, _commands, _events) = Client::loopback();
    cx.update(|cx| sovra_ui::init(client, cx));
    let dimensions = size(px(1280.), px(820.));
    let window = cx.open_window(dimensions, |window, cx| {
        let shell = cx.new(|cx| Shell::new(0, window, cx));
        Root::new(shell, window, cx)
    });
    cx.update_window(window.into(), |_, window, cx| {
        design::set_interface_scale(InterfaceScale::LARGEST, cx);
        window.render_frame(cx);
        for (tab, page) in [
            ("nav-chat", "sovra-chat-main"),
            ("nav-code", "code-workspace"),
            ("nav-team", "sovra-team-view"),
            ("nav-artifacts", "sovra-artifacts-view"),
            ("nav-training", "training-page"),
            ("nav-knowledge", "sovra-knowledge-view"),
            ("nav-schedules", "sovra-schedules-view"),
            ("nav-workflows", "sovra-workflows-view"),
            ("nav-skills", "sovra-skills-view"),
            ("nav-plugins", "sovra-plugins-view"),
            ("nav-settings", "sovra-settings-view"),
            ("nav-connections", "connections-page"),
            ("nav-groups", "sovra-groups-view"),
            ("nav-models", "models-setup-home"),
        ] {
            nav::click_in_sidebar(window, tab, cx);
            window.render_frame(cx);
            let bounds = window.find(page).bounds();
            assert!(
                bounds.left() >= px(0.) && bounds.right() <= dimensions.width,
                "{page} overflows horizontally at 200%: {bounds:?}"
            );
        }
        nav::click_in_sidebar(window, "nav-settings", cx);
        window.render_frame(cx);
        let larger = window.find("settings-text-larger");
        assert!(larger.bounds().right() <= dimensions.width);
        window.click("settings-text-reset", cx);
        assert_eq!(design::interface_scale(cx).percent(), 100);
    })
    .unwrap();
}

#[gpui_kit::test]
fn sidebar_navigation_survives_resizing_and_the_tour(cx: &mut TestAppContext) {
    use sovra_core::models::InterfaceScale;
    let (client, _commands, _events) = Client::loopback();
    cx.update(|cx| sovra_ui::init(client, cx));
    let mut view = None;
    let handle = cx.open_window(size(px(2560.), px(1440.)), |window, cx| {
        let shell = cx.new(|cx| Shell::new(0, window, cx));
        view = Some(shell.clone());
        Root::new(shell, window, cx)
    });
    let shell = view.unwrap();
    let draft = "Help me plan a garden";
    cx.update_window(handle.into(), |_, window, cx| {
        shell.update(cx, |shell, cx| shell.fill_composer_draft(draft, window, cx));
        window.render_frame(cx);
    })
    .unwrap();
    for (width, height, scale, tab, page) in [
        (2560., 1440., 100, "nav-skills", "sovra-skills-view"),
        (1040., 420., 100, "nav-settings", "sovra-settings-view"),
        (1400., 540., 150, "nav-skills", "sovra-skills-view"),
        (640., 420., 200, "nav-settings", "sovra-settings-view"),
        (2560., 1440., 100, "nav-skills", "sovra-skills-view"),
    ] {
        cx.simulate_window_scale_factor_change(handle.into(), if scale == 150 { 1.5 } else { 1. });
        cx.simulate_window_resize(handle.into(), size(px(width), px(height)));
        cx.update_window(handle.into(), |_, window, cx| {
            design::set_interface_scale(InterfaceScale::from_percent(scale), cx);
            for _ in 0..4 {
                window.render_frame(cx);
            }
            if width > 640. {
                let list = window.find("sidebar-nav-scroll").bounds();
                let row = window.find(tab).bounds();
                assert!(
                    list.size.height >= row.size.height * 2.,
                    "{list:?} at {width}"
                );
            }
            nav::click_in_sidebar(window, tab, cx);
            window.render_frame(cx);
            assert!(window.find(page).visible());
            nav::click_in_sidebar(window, "nav-chat", cx);
            window.render_frame(cx);
            assert_eq!(window.find_by_label("Message Sovra").value(), Some(draft));
        })
        .unwrap();
    }
    cx.simulate_window_resize(handle.into(), size(px(1100.), px(560.)));
    cx.update_window(handle.into(), |_, window, cx| {
        shell.update(cx, Shell::start_system_tour);
        for _ in 0..4 {
            window.render_frame(cx);
        }
        let list = window.find("sidebar-nav-scroll").bounds();
        let sidebar = window.find("sovra-sidebar").bounds();
        assert!(list.size.height > sidebar.size.height * 0.8);
        window.click("tour-skip-btn", cx);
        for _ in 0..4 {
            window.render_frame(cx);
        }
        assert!(window.find("chat-history-rail").visible());
    })
    .unwrap();
}

#[gpui_kit::test]
fn ctrl_wheel_zooms_over_scrollable_content_without_scrolling_it(cx: &mut TestAppContext) {
    use gpui_kit::{InputEvent as _, Modifiers, ScrollDelta, ScrollEvent, point};
    use sovra_core::{Command, models::ModelCommand};
    for (width, height) in [(640., 420.), (2560., 1440.)] {
        let (client, commands, _events) = Client::loopback();
        cx.update(|cx| sovra_ui::init(client, cx));
        let handle = cx.open_window(size(px(width), px(height)), |window, cx| {
            Root::new(cx.new(|cx| Shell::new(0, window, cx)), window, cx)
        });
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            nav::click_in_sidebar(window, "nav-settings", cx);
            window.render_frame(cx);
            let initial = window.find("settings-text-reset").bounds().top();
            let mut wheel = |delta, modifiers| {
                let position = window.find("sovra-settings-view").bounds().center();
                window.dispatch_event(
                    ScrollEvent {
                        position,
                        delta,
                        modifiers,
                        ..Default::default()
                    }
                    .to_platform_input(),
                    cx,
                );
                window.render_frame(cx);
                design::interface_scale(cx).percent()
            };
            let ctrl = Modifiers::control();
            let lines = |y| ScrollDelta::Lines(point(0., y));
            assert_eq!(wheel(lines(-3.), ctrl), 90);
            assert_eq!(wheel(lines(3.), ctrl), 100);
            assert_eq!(wheel(ScrollDelta::Lines(point(1., 0.)), ctrl), 100);
            for expected in [110, 125, 150, 175, 200, 200] {
                assert_eq!(wheel(lines(1.), ctrl), expected);
            }
            for expected in [175, 150, 125, 110, 100, 90, 80, 75, 75] {
                assert_eq!(wheel(lines(-1.), ctrl), expected);
            }
            let pixels = |y| ScrollDelta::Pixels(point(px(0.), px(y)));
            assert_eq!(wheel(pixels(1.), ctrl), 75);
            assert_eq!(wheel(pixels(100.), ctrl), 80);
            assert_eq!(wheel(lines(1.), ctrl), 90);
            assert_eq!(wheel(lines(1.), ctrl), 100);
            assert_eq!(window.find("settings-text-reset").bounds().top(), initial);
            let saved: Vec<_> = std::iter::from_fn(|| commands.try_recv().ok())
                .filter_map(|command| match command {
                    Command::Models(ModelCommand::SetInterfaceScale { scale }) => {
                        Some(scale.percent())
                    }
                    _ => None,
                })
                .collect();
            assert_eq!(
                saved,
                [
                    90, 100, 110, 125, 150, 175, 200, 175, 150, 125, 110, 100, 90, 80, 75, 80, 90,
                    100
                ]
            );
            window.dispatch_event(
                gpui_kit::ModifiersChangedEvent::default().to_platform_input(),
                cx,
            );
            window.scroll("sovra-settings-view", lines(-3.), cx);
            window.render_frame(cx);
            assert_eq!(design::interface_scale(cx).percent(), 100);
            if height < 500. {
                assert!(window.find("settings-text-reset").bounds().top() < initial);
            }
        })
        .unwrap();
    }
}
