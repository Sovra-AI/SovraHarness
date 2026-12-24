//! Models opens on **Your chat AI**: the chat AI and what to do with it, how long it
//! thinks, and an AI per question difficulty. The full catalog follows under
//! **Browse all models**. The shortcuts that opened the My AIs page land here.

#![allow(
    clippy::unwrap_used,
    reason = "headless UI fixtures fail loudly when the scripted runtime is gone"
)]

use gpui_kit::component::{Root, Theme, ThemeMode};
use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{App, AppContext as _, Bounds, Entity, Pixels, TestAppContext, Window, px, size};
use sovra_core::models::{
    CatalogSnapshot, InterfaceScale, ModelConnection, ModelEvent, ModelInfo, ModelPreferences,
    ProviderKind,
};
use sovra_core::skills::{SkillEvent, builtin_skills};
use sovra_core::{Command, Event, NavTab};
use sovra_runtime::Client;
use sovra_ui::{Shell, design};

/// A name long enough to wrap or truncate in the narrowest pane.
const CHAT_AI: &str = "Garden writer with a rather long descriptive name (preview)";

/// A chat AI that is ready, and two more to change to.
fn offer_models(events: &async_channel::Sender<Event>, cx: &mut TestAppContext) {
    let models: Vec<ModelInfo> = [CHAT_AI, "Deep thinker", "Quick helper"]
        .into_iter()
        .map(|name| ModelInfo {
            id: name.into(),
            name: name.into(),
            output_modalities: vec!["text".into()],
            ..ModelInfo::default()
        })
        .collect();
    events
        .send_blocking(Event::Models(ModelEvent::Loaded {
            connections: vec![ModelConnection::new("local", ProviderKind::Ollama)],
            preferences: ModelPreferences {
                active: Some(models[0].key("local")),
                ..ModelPreferences::default()
            },
        }))
        .unwrap();
    events
        .send_blocking(Event::Models(ModelEvent::CatalogLoaded {
            connection_id: "local".into(),
            snapshot: CatalogSnapshot {
                models,
                fetched_at: 1,
            },
            cached: false,
        }))
        .unwrap();
    settle(cx);
}

fn settle(cx: &mut TestAppContext) {
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(16));
    cx.run_until_parked();
}

/// Panes measure themselves in one frame and settle in the next.
fn frames(window: &mut Window, cx: &mut App) {
    for _ in 0..3 {
        window.render_frame(cx);
    }
}

fn in_view(part: Bounds<Pixels>, page: Bounds<Pixels>) -> bool {
    part.top() >= page.top() - px(1.) && part.bottom() <= page.bottom() + px(1.)
}

fn within(part: Bounds<Pixels>, frame: Bounds<Pixels>, what: &str, where_: &str) {
    assert!(
        part.left() >= frame.left() - px(1.) && part.right() <= frame.right() + px(1.),
        "{what} runs outside its column at {where_}: {part:?} in {frame:?}"
    );
    assert!(
        part.size.width > px(0.) && part.size.height > px(0.),
        "{what} has no size at {where_}"
    );
}

/// Scrolls the model home until the control is inside it.
fn reveal(window: &mut Window, id: &'static str, cx: &mut App) {
    for _ in 0..40 {
        window.render_frame(cx);
        let bounds = window.find(id).bounds();
        let page = window.find("models-setup-home").bounds();
        if in_view(bounds, page) {
            return;
        }
        let delta = if bounds.top() < page.top() {
            page.top() - bounds.top()
        } else {
            page.bottom() - bounds.bottom()
        };
        window.scroll(
            "models-setup-home",
            gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), delta)),
            cx,
        );
    }
    panic!("{id} must be reachable by scrolling Models");
}

#[gpui_kit::test]
fn models_opens_on_your_chat_ai_at_every_test_size(cx: &mut TestAppContext) {
    for (width, height, scale) in [(640., 420., 100u16), (2560., 1440., 100), (640., 420., 200)] {
        for mode in [ThemeMode::Dark, ThemeMode::Light] {
            let where_ = format!("{width}×{height} @{scale}% {mode:?}");
            let (client, _commands, events) = Client::loopback();
            cx.update(|cx| {
                sovra_ui::init(client, cx);
                design::set_interface_scale(InterfaceScale::from_percent(scale), cx);
                Theme::change(mode, None, cx);
            });
            let mut shell_entity = None;
            let window = cx.open_window(size(px(width), px(height)), |window, cx| {
                let shell = cx.new(|cx| Shell::new(0, window, cx));
                shell_entity = Some(shell.clone());
                Root::new(shell, window, cx)
            });
            let shell = shell_entity.unwrap();
            offer_models(&events, cx);
            cx.update_window(window.into(), |_, window, cx| {
                shell.update(cx, |shell, cx| shell.select_tab(NavTab::Models, cx));
                frames(window, cx);
                let page = window.find("models-setup-home").bounds();
                assert!(
                    page.left() >= px(0.)
                        && page.right() <= px(width) + px(1.)
                        && page.top() >= px(0.)
                        && page.bottom() <= px(height) + px(1.),
                    "Models leaves the window at {where_}: {page:?}"
                );
                let column = window.find("models-home-column").bounds();
                within(column, page, "the column", &where_);

                // One AI and one obvious action come first: the section's heading
                // and the chat AI's name are in the window before any scrolling.
                let heading = window.find("models-chat-ai-title");
                assert_eq!(heading.label(), Some("Your chat AI"));
                assert!(
                    in_view(heading.bounds(), page),
                    "Your chat AI starts below the fold at {where_}: {:?} in {page:?}",
                    heading.bounds()
                );
                let name = window.find("models-home-active-name");
                assert_eq!(name.label(), Some(CHAT_AI));
                within(name.bounds(), column, "the chat AI's name", &where_);
                if scale == 100 {
                    assert!(
                        in_view(name.bounds(), page),
                        "the chat AI's name is below the fold at {where_}"
                    );
                }

                // Every part keeps to the column, in the order a person reads it.
                let parts = [
                    "models-chat-ai",
                    "chat-thinking",
                    "tier-routing-row",
                    "tier-cards",
                    "models-file-options",
                    "models-browse-section",
                ];
                let mut above = page.top() - px(1.);
                for part in parts {
                    let bounds = window.find(part).bounds();
                    within(bounds, column, part, &where_);
                    assert!(
                        bounds.top() >= above,
                        "{part} is out of order at {where_}: {bounds:?}"
                    );
                    above = bounds.top();
                }
                for control in [
                    "models-home-chat",
                    "models-home-change",
                    "tier-routing-switch",
                    "models-open-catalog",
                    "models-browse-all",
                ] {
                    within(window.find(control).bounds(), column, control, &where_);
                }
                for card in 0..3usize {
                    within(
                        window.find(("tier-card", card)).bounds(),
                        column,
                        "a difficulty card",
                        &where_,
                    );
                }
                // The two actions never sit on top of each other.
                let chat = window.find("models-home-chat").bounds();
                let change = window.find("models-home-change").bounds();
                assert!(
                    !chat.intersects(&change),
                    "Go to chat and Change model overlap at {where_}: {chat:?} {change:?}"
                );
                assert_eq!(
                    window.find("models-home-change").label(),
                    Some("Change the selected AI")
                );

                if width >= 2560. {
                    // Reading width, centred: no full-bleed text on a large monitor.
                    let cap = design::tokens(cx)
                        .layout
                        .reading_width
                        .to_pixels(window.rem_size());
                    assert!(
                        column.size.width <= cap + px(2.),
                        "the column is full-bleed at {where_}: {column:?} > {cap:?}"
                    );
                    let left = column.left() - page.left();
                    let right = page.right() - column.right();
                    assert!(
                        (left - right).abs() <= px(2.),
                        "the column is not centred at {where_}: {left:?} / {right:?}"
                    );
                    // With room to spare the whole simple part is seen at once.
                    for part in ["models-home-chat", "models-home-change", "chat-thinking"] {
                        assert!(
                            in_view(window.find(part).bounds(), page),
                            "{part} is below the fold at {where_}"
                        );
                    }
                }

                // Every control can be scrolled to and used in the smallest pane.
                for control in [
                    "models-home-chat",
                    "models-home-change",
                    "Chat AI thinking",
                    "tier-routing-switch",
                    "models-file-options",
                    "models-open-catalog",
                ] {
                    reveal(window, control, cx);
                }

                // The catalog is one click from the end of the page, and Back to
                // Models returns to the chat AI at the top.
                window.click("models-open-catalog", cx);
                frames(window, cx);
                assert!(
                    window.find("sovra-models-view").visible(),
                    "the catalog opens at {where_}"
                );
                assert!(window.try_find("models-setup-home").is_none());
                window.click("models-back-home", cx);
                frames(window, cx);
                let page = window.find("models-setup-home").bounds();
                assert!(
                    in_view(window.find("models-chat-ai-title").bounds(), page),
                    "Back to Models shows the chat AI again at {where_}"
                );
                // And one click from the top.
                window.click("models-browse-all", cx);
                frames(window, cx);
                assert!(window.find("sovra-models-view").visible());
                window.remove_window();
            })
            .unwrap();
        }
    }
}

/// Runs what is in the message box, as Enter does.
fn send(shell: &Entity<Shell>, text: &str, window: &mut Window, cx: &mut App) {
    shell.update(cx, |shell, cx| {
        shell.fill_composer_draft(text, window, cx);
        shell.submit_composer(window, cx);
    });
    window.render_frame(cx);
}

/// Leaves Models scrolled to its end with the catalog's heading in view, so a
/// shortcut has to bring the chat AI back.
fn leave_models_scrolled_down(shell: &Entity<Shell>, window: &mut Window, cx: &mut App) {
    shell.update(cx, |shell, cx| shell.select_tab(NavTab::Models, cx));
    frames(window, cx);
    reveal(window, "models-open-catalog", cx);
    let page = window.find("models-setup-home").bounds();
    assert!(
        !in_view(window.find("models-chat-ai-title").bounds(), page),
        "the page is scrolled past the chat AI"
    );
    shell.update(cx, |shell, cx| shell.select_tab(NavTab::Chat, cx));
    window.render_frame(cx);
}

fn shows_your_chat_ai(shell: &Entity<Shell>, window: &mut Window, cx: &mut App, how: &str) {
    frames(window, cx);
    assert_eq!(
        shell.read(cx).workspace().active_tab,
        NavTab::Models,
        "{how} opens Models"
    );
    let page = window.find("models-setup-home").bounds();
    let heading = window.find("models-chat-ai-title");
    assert_eq!(heading.label(), Some("Your chat AI"));
    assert!(
        in_view(heading.bounds(), page),
        "{how} lands on Your chat AI: {:?} in {page:?}",
        heading.bounds()
    );
    assert_eq!(
        window.find("models-home-active-name").label(),
        Some(CHAT_AI),
        "{how}"
    );
    assert!(window.try_find("ai-tiers").is_some(), "{how}");
}

/// A workspace with the built-in skills and a chat AI that is ready.
fn desk(
    cx: &mut TestAppContext,
    width: f32,
    height: f32,
) -> (
    gpui_kit::WindowHandle<Root>,
    Entity<Shell>,
    async_channel::Receiver<Command>,
) {
    let (client, commands, events) = Client::loopback();
    cx.update(|cx| sovra_ui::init(client, cx));
    let mut shell_entity = None;
    let window = cx.open_window(size(px(width), px(height)), |window, cx| {
        let shell = cx.new(|cx| Shell::new(0, window, cx));
        shell_entity = Some(shell.clone());
        Root::new(shell, window, cx)
    });
    events
        .send_blocking(Event::Skills(SkillEvent::Loaded {
            skills: builtin_skills(),
            issues: Vec::new(),
        }))
        .unwrap();
    offer_models(&events, cx);
    (window, shell_entity.unwrap(), commands)
}

fn asked_no_ai_and_changed_nothing(commands: &async_channel::Receiver<Command>) {
    let sent: Vec<_> = std::iter::from_fn(|| commands.try_recv().ok()).collect();
    assert!(
        !sent.iter().any(|command| matches!(
            command,
            Command::RunPrompt { .. }
                | Command::Models(sovra_core::models::ModelCommand::SetTierRouting { .. })
        )),
        "opening the page asks no AI and changes no setting: {sent:?}"
    );
}

#[gpui_kit::test]
fn the_agents_shortcut_and_its_other_names_open_models_at_your_chat_ai(cx: &mut TestAppContext) {
    // The smallest window: the section must be scrolled back to, not merely open.
    let (window, shell, commands) = desk(cx, 640., 420.);
    cx.update_window(window.into(), |_, window, cx| {
        // The shortcut alone explains itself in Chat first, like every shortcut.
        // Its one action, or Enter again, opens the page.
        for shortcut in ["/agents", "/chat-ai", "/my-ais", "/thinking", "/think"] {
            leave_models_scrolled_down(&shell, window, cx);
            send(&shell, shortcut, window, cx);
            assert_eq!(shell.read(cx).workspace().active_tab, NavTab::Chat);
            assert!(window.find("chat-skill-help").visible(), "{shortcut}");
            assert_eq!(
                window.find("help-open-action").label(),
                Some("Open your chat AI"),
                "{shortcut}"
            );
            // Enter on the empty box presses the card's one action.
            shell.update(cx, |shell, cx| shell.submit_composer(window, cx));
            shows_your_chat_ai(&shell, window, cx, shortcut);
        }

        // With words after it the shortcut goes straight there, and keeps the words.
        for shortcut in ["/agents", "/share-helper"] {
            leave_models_scrolled_down(&shell, window, cx);
            send(
                &shell,
                &format!("{shortcut} which AI answers me?"),
                window,
                cx,
            );
            shows_your_chat_ai(&shell, window, cx, shortcut);
            shell.update(cx, |shell, cx| shell.select_tab(NavTab::Chat, cx));
            window.render_frame(cx);
            assert_eq!(
                window.find_by_label("Message Sovra").value(),
                Some("which AI answers me?"),
                "{shortcut}"
            );
            shell.update(cx, |shell, cx| shell.fill_composer_draft("", window, cx));
        }
        window.remove_window();
    })
    .unwrap();
    asked_no_ai_and_changed_nothing(&commands);
}

#[gpui_kit::test]
fn the_skills_card_reaches_your_chat_ai_by_clicking(cx: &mut TestAppContext) {
    let (window, shell, commands) = desk(cx, 2560., 1440.);
    let skill = builtin_skills()
        .into_iter()
        .find(|skill| skill.name == "agents")
        .unwrap();
    cx.update_window(window.into(), |_, window, cx| {
        shell.update(cx, |shell, cx| shell.select_tab(NavTab::Skills, cx));
        window.render_frame(cx);
        window.click("skill-search", cx);
        window.input("easy questions", cx);
        window.render_frame(cx);
        let index = super::skills_example::card_index(window, &skill);
        // The card's words are named on its text, which is what a phone reads.
        let card = window.find(("skill-card-text", index));
        let words = card.label().unwrap_or_default().to_owned();
        assert!(!words.contains("My AIs"), "{words}");
        assert!(words.contains("Open Models"), "{words}");
        // Try in chat puts the shortcut in the message box; sending it explains
        // the skill, and its one action opens the page.
        window.click(("skill-use", index), cx);
        window.render_frame(cx);
        assert_eq!(shell.read(cx).workspace().active_tab, NavTab::Chat);
        assert_eq!(
            window.find_by_label("Message Sovra").value(),
            Some("/agents ")
        );
        shell.update(cx, |shell, cx| shell.submit_composer(window, cx));
        window.render_frame(cx);
        assert!(window.find("chat-skill-help").visible());
        window.click("help-open-action", cx);
        shows_your_chat_ai(&shell, window, cx, "Skills, Try in chat");
        window.remove_window();
    })
    .unwrap();
    asked_no_ai_and_changed_nothing(&commands);
}
