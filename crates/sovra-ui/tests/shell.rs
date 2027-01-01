//! Headless UI tests: real views in a GPUI test window, runtime replaced by loopback channels.

use crate::composer_options;

use crate::nav;

use gpui_kit::component::Root;
use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{AppContext as _, TestAppContext, px, size};
use sovra_core::{AgUiWidget, Command, Event, NavTab, RuntimeStatus, ScreenRoute};
use sovra_runtime::Client;
use sovra_ui::Shell;

#[gpui_kit::test]
fn an_existing_workspace_can_create_a_second_account_for_decision_review(cx: &mut TestAppContext) {
    use gpui_kit::component::{Theme, ThemeMode};
    for (width, height, scale) in [(640., 420., 100), (2560., 1440., 100), (640., 420., 200)] {
        for mode in [ThemeMode::Light, ThemeMode::Dark] {
            let (client, commands, events) = Client::loopback();
            cx.update(|cx| {
                sovra_ui::init(client, cx);
                Theme::change(mode, None, cx);
                sovra_ui::design::set_interface_scale(
                    sovra_core::models::InterfaceScale::from_percent(scale),
                    cx,
                );
            });
            let window = cx.open_window(size(px(width), px(height)), |window, cx| {
                let shell = cx.new(|cx| Shell::new(0, window, cx));
                Root::new(shell, window, cx)
            });
            events
                .send_blocking(Event::Auth(sovra_core::AuthEvent::Loaded {
                    session: None,
                    has_accounts: true,
                    google_ready: false,
                }))
                .unwrap();
            cx.executor()
                .advance_clock(std::time::Duration::from_millis(16));
            cx.run_until_parked();
            cx.update_window(window.into(), |_, window, cx| {
                reveal_login_control(window, "login-account-mode", cx);
                assert_eq!(
                    window.find("login-account-mode").label(),
                    Some("Create another account")
                );
                window.click("login-account-mode", cx);
                reveal_login_control(window, "login-account-mode", cx);
                assert_eq!(
                    window.find("login-account-mode").label(),
                    Some("Use an existing account")
                );
                window.click("login-account-mode", cx);
                window.render_frame(cx);
                assert!(window.try_find("login-name-input").is_none());
                reveal_login_control(window, "login-account-mode", cx);
                window.click("login-account-mode", cx);
                reveal_login_control(window, "login-name-input", cx);
                window.click("login-name-input", cx);
                window.input("Review Test Person", cx);
                reveal_login_control(window, "login-submit-btn", cx);
                window.click("login-submit-btn", cx);
            })
            .unwrap();
            assert!(std::iter::from_fn(|| commands.try_recv().ok()).any(|command| matches!(command, Command::Auth(sovra_core::AuthCommand::CreateAccount { full_name, email, password }) if full_name == "Review Test Person" && email.is_empty() && password.is_empty())));
            cx.update_window(window.into(), |_, window, _| window.remove_window())
                .unwrap();
        }
    }
}

#[gpui_kit::test]
fn enter_on_the_password_field_signs_in(cx: &mut TestAppContext) {
    let (client, commands, events) = Client::loopback();
    cx.update(|cx| sovra_ui::init(client, cx));
    let window = cx.open_window(size(px(1100.), px(800.)), |window, cx| {
        Root::new(cx.new(|cx| Shell::new(0, window, cx)), window, cx)
    });
    events
        .send_blocking(Event::Auth(sovra_core::AuthEvent::Loaded {
            session: None,
            has_accounts: true,
            google_ready: false,
        }))
        .unwrap();
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(16));
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        reveal_login_control(window, "login-email-input", cx);
        window.click("login-email-input", cx);
        window.input("ada@example.com", cx);
        window.press("enter", cx);
    })
    .unwrap();
    cx.run_until_parked();
    assert!(
        std::iter::from_fn(|| commands.try_recv().ok()).all(|command| !matches!(
            command,
            Command::Auth(sovra_core::AuthCommand::SignIn { .. })
        ))
    );
    cx.update_window(window.into(), |_, window, cx| {
        reveal_login_control(window, "login-password-input", cx);
        window.click("login-password-input", cx);
        window.input("correct horse", cx);
        window.press("enter", cx);
        window.press("enter", cx);
    })
    .unwrap();
    cx.run_until_parked();
    let sign_ins: Vec<_> = std::iter::from_fn(|| commands.try_recv().ok())
        .filter_map(|command| match command {
            Command::Auth(sovra_core::AuthCommand::SignIn { email, password }) => {
                Some((email, password))
            }
            _ => None,
        })
        .collect();
    assert_eq!(
        sign_ins,
        vec![("ada@example.com".to_owned(), "correct horse".to_owned())]
    );
    events
        .send_blocking(Event::Auth(sovra_core::AuthEvent::SignedOut))
        .unwrap();
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(16));
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        reveal_login_control(window, "login-submit-btn", cx);
        window.click("login-submit-btn", cx);
    })
    .unwrap();
    cx.run_until_parked();
    assert!(std::iter::from_fn(|| commands.try_recv().ok()).any(|command| matches!(
        command, Command::Auth(sovra_core::AuthCommand::SignIn { password, .. }) if password.is_empty()
    )), "sign-out must clear the previous password from the form");
}

#[gpui_kit::test]
fn continue_as_guest_opens_the_workspace_without_an_account(cx: &mut TestAppContext) {
    use gpui_kit::component::{Theme, ThemeMode};
    use sovra_core::auth::{AuthCommand, AuthEvent, AuthSession};
    for (width, height, scale) in [(640., 420., 100), (2560., 1440., 100), (640., 420., 200)] {
        for mode in [ThemeMode::Light, ThemeMode::Dark] {
            let (client, commands, events) = Client::loopback();
            cx.update(|cx| {
                sovra_ui::init(client, cx);
                Theme::change(mode, None, cx);
                sovra_ui::design::set_interface_scale(
                    sovra_core::models::InterfaceScale::from_percent(scale),
                    cx,
                );
            });
            let mut shell = None;
            let window = cx.open_window(size(px(width), px(height)), |window, cx| {
                let view = cx.new(|cx| Shell::new(0, window, cx));
                shell = Some(view.clone());
                Root::new(view, window, cx)
            });
            let shell = shell.expect("login shell");
            events
                .send_blocking(Event::Auth(AuthEvent::Loaded {
                    session: None,
                    has_accounts: false,
                    google_ready: true,
                }))
                .expect("login state");
            cx.executor()
                .advance_clock(std::time::Duration::from_millis(16));
            cx.run_until_parked();
            cx.update_window(window.into(), |_, window, cx| {
                reveal_login_control(window, "login-guest-btn", cx);
                assert_eq!(
                    window.find("login-guest-btn").label(),
                    Some("Continue as guest")
                );
                reveal_login_control(window, "login-guest-hint", cx);
                window.click("login-guest-btn", cx);
            })
            .expect("guest button");
            assert!(
                std::iter::from_fn(|| commands.try_recv().ok()).any(|command| {
                    matches!(command, Command::Auth(AuthCommand::ContinueAsGuest))
                })
            );
            events
                .send_blocking(Event::Auth(AuthEvent::SignedIn {
                    session: AuthSession::guest(sovra_core::Timestamp(1)),
                    new_account: false,
                }))
                .expect("guest session");
            cx.executor()
                .advance_clock(std::time::Duration::from_millis(16));
            cx.run_until_parked();
            cx.update_window(window.into(), |_, window, cx| {
                window.render_frame(cx);
                assert_eq!(shell.read(cx).workspace().route, ScreenRoute::MainWorkspace);
                assert!(window.find("sovra-main-workspace").visible());
                assert!(window.try_find("sovra-login-screen").is_none());
                window.remove_window();
            })
            .expect("guest workspace");
        }
    }
}

fn reveal_login_control(window: &mut gpui_kit::Window, id: &'static str, cx: &mut gpui_kit::App) {
    reveal_signin_control(window, "sovra-login-screen", id, cx);
}

fn reveal_signin_control(
    window: &mut gpui_kit::Window,
    pane_id: &'static str,
    id: &'static str,
    cx: &mut gpui_kit::App,
) {
    for _ in 0..40 {
        window.render_frame(cx);
        let pane = window.find(pane_id).bounds();
        let bounds = window.find(id).bounds();
        assert!(
            bounds.left() >= pane.left() && bounds.right() <= pane.right(),
            "{id} exceeds the login width"
        );
        if bounds.top() >= pane.top() && bounds.bottom() <= pane.bottom() {
            return;
        }
        let delta = if bounds.top() < pane.top() {
            pane.top() - bounds.top()
        } else {
            pane.bottom() - bounds.bottom()
        };
        window.scroll(
            pane_id,
            gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), delta)),
            cx,
        );
    }
    panic!("{id} must be reachable");
}

fn confirm_schedule(
    cx: &mut TestAppContext,
    events: &async_channel::Sender<Event>,
    name: &str,
    cadence: &str,
    prompt: &str,
) {
    let mut book = sovra_core::ScheduleBook::default();
    let schedule = sovra_core::create_in_book(
        &mut book,
        name,
        cadence,
        prompt,
        None,
        sovra_core::Timestamp(1),
        &sovra_core::LocalZone::utc(),
    )
    .expect("schedule test fixture is available");
    events
        .send_blocking(Event::Schedule(sovra_core::snapshot_event(
            &book,
            &sovra_core::LocalZone::utc(),
        )))
        .expect("schedule test fixture is available");
    events
        .send_blocking(Event::Schedule(sovra_core::ScheduleEvent::Created {
            schedule: Box::new(schedule),
        }))
        .expect("schedule test fixture is available");
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(16));
    cx.run_until_parked();
}

#[gpui_kit::test]
fn name_only_signin_waits_for_the_runtime_before_opening_the_workspace(cx: &mut TestAppContext) {
    use sovra_core::auth::{AuthCommand, AuthEvent, AuthProvider, AuthSession, LocalProfile};
    let (client, commands, events) = Client::loopback();
    cx.update(|cx| sovra_ui::init(client, cx));
    let mut shell = None;
    let window = cx.open_window(size(px(1280.), px(820.)), |window, cx| {
        let view = cx.new(|cx| Shell::new(0, window, cx));
        shell = Some(view.clone());
        Root::new(view, window, cx)
    });
    let shell = shell.unwrap();
    for event in [
        AuthEvent::Loaded {
            session: None,
            has_accounts: true,
            google_ready: false,
        },
        AuthEvent::LocalProfiles(vec![LocalProfile {
            account_id: "local-sam".into(),
            full_name: "Sam Rivera".into(),
        }]),
    ] {
        events.send_blocking(Event::Auth(event)).unwrap();
    }
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(16));
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(
            window
                .find(("login-local-profile", 0usize))
                .label()
                .unwrap()
                .contains("Sam Rivera")
        );
        window.click(("login-local-profile", 0usize), cx);
        window.render_frame(cx);
        assert_eq!(shell.read(cx).workspace().route, ScreenRoute::Login);
    })
    .unwrap();
    assert!(std::iter::from_fn(|| commands.try_recv().ok()).any(|command|
        matches!(command, Command::Auth(AuthCommand::ContinueLocalProfile { account_id }) if account_id == "local-sam")
    ));
    events
        .send_blocking(Event::Auth(AuthEvent::SignedIn {
            session: AuthSession {
                account_id: "local-sam".into(),
                email: String::new(),
                full_name: "Sam Rivera".into(),
                provider: AuthProvider::Password,
                signed_in_at: sovra_core::Timestamp(1),
            },
            new_account: false,
        }))
        .unwrap();
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(16));
    cx.run_until_parked();
    assert_eq!(
        shell.read_with(cx, |shell, _| shell.workspace().route),
        ScreenRoute::MainWorkspace
    );
}

#[gpui_kit::test]
fn status_follows_runtime_events(cx: &mut TestAppContext) {
    let (client, _commands, events) = Client::loopback();
    cx.update(|cx| sovra_ui::init(client, cx));

    let mut shell = None;
    let (_root, cx) = cx.add_window_view(|window, cx| {
        let view = cx.new(|cx| Shell::new(0, window, cx));
        shell = Some(view.clone());
        Root::new(view, window, cx)
    });
    let shell = shell.unwrap();
    shell.read_with(cx, |shell, _| {
        assert_eq!(shell.status(), &RuntimeStatus::Starting);
    });

    events
        .send_blocking(Event::Ready {
            version: "1.2.3".into(),
        })
        .unwrap();
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(16));
    cx.run_until_parked();
    shell.read_with(cx, |shell, _| {
        assert_eq!(shell.status().label(), "Ready · v1.2.3");
    });

    events.send_blocking(Event::Stopped).unwrap();
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(16));
    cx.run_until_parked();
    shell.read_with(cx, |shell, _| {
        assert_eq!(shell.status(), &RuntimeStatus::Stopped);
    });
}

#[gpui_kit::test]
fn main_chat_login_schedules_and_agui_surfaces_work_end_to_end(cx: &mut TestAppContext) {
    let (client, commands, events) = Client::loopback();
    cx.update(|cx| sovra_ui::init(client, cx));

    let mut shell_entity = None;
    let window = cx.open_window(size(px(1280.), px(820.)), |window, cx| {
        let view = cx.new(|cx| Shell::new(0, window, cx));
        shell_entity = Some(view.clone());
        Root::new(view, window, cx)
    });
    let shell = shell_entity.unwrap();

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.find("sovra-main-workspace").visible());
        assert_eq!(
            shell.read(cx).workspace().messages,
            Vec::<sovra_core::ChatMessage>::new()
        );
        assert!(window.try_find("chat-hero-banner").is_none());
        assert!(window.try_find("agui-build-progress-card").is_none());
        assert!(window.try_find("sovra-inspector").is_none());

        // Capability discovery belongs with everyday work, before setup options.
        assert!(
            window.find("nav-skills").bounds().origin.y
                < window.find("sidebar-group-ai-setup").bounds().origin.y
        );
        nav::click_in_sidebar(window, "nav-skills", cx);
        window.render_frame(cx);
        assert_eq!(shell.read(cx).workspace().active_tab, NavTab::Skills);
        assert!(window.find("skill-search").visible());

        // Switch to Schedules tab -> empty invite, then create one and run it.
        nav::click_in_sidebar(window, "nav-schedules", cx);
        window.render_frame(cx);
        assert_eq!(shell.read(cx).workspace().active_tab, NavTab::Schedules);
        assert!(window.find("sovra-schedules-view").visible());
        assert!(window.find("schedules-empty-placeholder").visible());

        window.click("schedule-empty-create-btn", cx);
        window.render_frame(cx);
        assert!(window.find("schedule-create-form").visible());
        window.click("schedule-name-input", cx);
        window.input("Weekday briefing", cx);
        window.click("schedule-cadence-input", cx);
        window.input("every weekday at 9", cx);
        window.click("schedule-prompt-input", cx);
        window.input("Give me a short briefing of what's on today", cx);
        window.click("schedule-save-btn", cx);
        window.render_frame(cx);
        assert_eq!(
            shell.read(cx).workspace().schedules,
            Vec::<sovra_core::ScheduleItem>::new()
        );
    })
    .unwrap();
    confirm_schedule(
        cx,
        &events,
        "Weekday briefing",
        "every weekday at 9",
        "Give me a short briefing of what's on today",
    );
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(shell.read(cx).workspace().schedules.len(), 1);
        assert!(window.find("schedules-timeline").visible());
        assert!(window.find(("schedule-lane", 0usize)).visible());
        assert!(window.find("schedules-now-marker").visible());

        window.click(("schedule-run", 0usize), cx);
        window.render_frame(cx);
        assert_eq!(shell.read(cx).workspace().active_tab, NavTab::Chat);

        // The footer opens Account & security where Sign out is explicit.
        assert_eq!(
            window.find("sidebar-user-profile").label(),
            Some("Account & security")
        );
        window.click("sidebar-user-profile", cx);
        window.render_frame(cx);
        assert_eq!(shell.read(cx).workspace().active_tab, NavTab::Settings);
        assert!(window.find("settings-account-security").visible());
        window.click("settings-sign-out-btn", cx);
        window.render_frame(cx);
        assert_eq!(shell.read(cx).workspace().route, ScreenRoute::Login);
        assert!(window.find("sovra-login-screen").visible());

        window.click("login-submit-btn", cx);
        window.render_frame(cx);
        assert_eq!(shell.read(cx).workspace().route, ScreenRoute::Login);
    })
    .unwrap();

    // Verify the schedule run dispatched a real Command::RunPrompt to the runtime.
    let sent: Vec<_> = std::iter::from_fn(|| commands.try_recv().ok()).collect();
    assert!(
        sent.iter()
            .any(|command| matches!(command, Command::RunPrompt { .. }))
    );
    assert!(sent.iter().any(|command| matches!(
        command,
        Command::Schedule(sovra_core::ScheduleCommand::Create { .. })
    )));
    // Signing out ended the reply as Stop does, and saved it first.
    let place = |what: fn(&Command) -> bool| sent.iter().rposition(what).unwrap();
    let signed_out =
        place(|command| matches!(command, Command::Auth(sovra_core::AuthCommand::SignOut)));
    assert!(place(|command| matches!(command, Command::InterruptSession { .. })) < signed_out);
    assert!(place(|command| matches!(command, Command::SaveChatThread { .. })) < signed_out);
    let auth_commands: Vec<_> = sent
        .into_iter()
        .filter_map(|command| match command {
            Command::Auth(auth) => Some(auth),
            _ => None,
        })
        .collect();
    assert!(matches!(
        auth_commands.as_slice(),
        [
            sovra_core::AuthCommand::SignOut,
            sovra_core::AuthCommand::SignIn { .. }
        ]
    ));
    events
        .send_blocking(Event::Auth(sovra_core::AuthEvent::SignedIn {
            session: sovra_core::AuthSession {
                account_id: "test-account".into(),
                email: "test@example.com".into(),
                full_name: "Test User".into(),
                provider: sovra_core::auth::AuthProvider::Password,
                signed_in_at: sovra_core::Timestamp(1),
            },
            new_account: false,
        }))
        .unwrap();
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(16));
    cx.run_until_parked();
    shell.read_with(cx, |shell, _| {
        assert_eq!(shell.workspace().route, ScreenRoute::MainWorkspace);
        assert!(!shell.workspace().is_generating);
    });

    // Ask, and stream an AG-UI surface and text chunk back from the runtime.
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        nav::click_in_sidebar(window, "nav-chat", cx);
        window.render_frame(cx);
        window.click("chat-composer-input", cx);
        window.input("How is the morning brief going?", cx);
        window.click("composer-send-btn", cx);
        window.render_frame(cx);
    })
    .unwrap();
    let session_id = shell.read_with(cx, |shell, _| {
        assert!(shell.workspace().is_generating);
        shell.workspace().session_id.clone()
    });
    events
        .send_blocking(Event::AgUiSurface {
            session_id: session_id.clone(),
            widget: AgUiWidget::SurfaceCard {
                surface_id: "personal-ai-summary".into(),
                title: "AG-UI Surface · personal-ai-summary".into(),
                summary: "Updated structured AG-UI surface (revision v1).".into(),
            },
        })
        .unwrap();
    events
        .send_blocking(Event::AgentChunk {
            session_id: session_id.clone(),
            text: "Morning brief completed.".into(),
        })
        .unwrap();
    events
        .send_blocking(Event::AgentCompleted { session_id })
        .unwrap();
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(16));
    cx.run_until_parked();

    shell.read_with(cx, |shell, _| {
        assert!(!shell.workspace().is_generating);
        let last = shell.workspace().messages.last().unwrap();
        assert!(last.text.contains("Morning brief completed."));
        assert_eq!(last.widgets.len(), 1);
    });
}

#[gpui_kit::test]
fn models_opens_on_your_chat_ai_and_guides_setup(cx: &mut TestAppContext) {
    use sovra_core::models::{
        ModelConnection, ModelEvent, ModelKey, ModelPreferences, ProviderKind,
    };
    for (width, height, scale) in [(640., 420., 100), (2560., 1440., 100), (640., 420., 200)] {
        for mode in [
            gpui_kit::component::ThemeMode::Light,
            gpui_kit::component::ThemeMode::Dark,
        ] {
            let (client, commands, events) = Client::loopback();
            cx.update(|cx| {
                sovra_ui::init(client, cx);
                sovra_ui::design::set_interface_scale(
                    sovra_core::models::InterfaceScale::from_percent(scale),
                    cx,
                );
                gpui_kit::component::Theme::change(mode, None, cx);
            });
            let mut shell_entity = None;
            let window = cx.open_window(size(px(width), px(height)), |window, cx| {
                let view = cx.new(|cx| Shell::new(0, window, cx));
                shell_entity = Some(view.clone());
                Root::new(view, window, cx)
            });
            let shell = shell_entity.unwrap();
            let key = ModelKey {
                connection_id: "test".into(),
                model_id: "saved-chat-ai".into(),
            };
            // Test empty, missing-key, ready and unavailable states using runtime events.
            // Each names the one next step the section shows.
            for (has_choice, has_key, problem, action, chat) in [
                (false, false, None, "models-home-connect", false),
                (true, false, None, "models-home-add-key", false),
                (true, true, None, "models-home-change", true),
                (
                    true,
                    true,
                    Some("Model unavailable"),
                    "models-home-choose",
                    false,
                ),
            ] {
                let mut connection = ModelConnection::new("test", ProviderKind::OpenRouter);
                connection.has_credential = has_key;
                events
                    .send_blocking(Event::Models(ModelEvent::Loaded {
                        connections: vec![connection],
                        preferences: ModelPreferences {
                            active: has_choice.then(|| key.clone()),
                            ..Default::default()
                        },
                    }))
                    .unwrap();
                events
                    .send_blocking(Event::Models(ModelEvent::ActiveModelStatus {
                        problem: problem.map(str::to_owned),
                    }))
                    .unwrap();
                cx.executor()
                    .advance_clock(std::time::Duration::from_millis(16));
                cx.run_until_parked();
                cx.update_window(window.into(), |_, window, cx| {
                    shell.update(cx, |shell, cx| shell.select_tab(NavTab::Models, cx));
                    window.render_frame(cx);
                    let page = window.find("models-setup-home").bounds();
                    assert!(window.find("models-setup-home").visible());
                    // The simple part is what the page opens on: its heading is in
                    // the window before any scrolling.
                    let heading = window.find("models-chat-ai-title");
                    assert_eq!(heading.label(), Some("Your chat AI"));
                    assert!(
                        heading.bounds().top() >= page.top()
                            && heading.bounds().bottom() <= page.bottom(),
                        "Your chat AI is below the fold at {width}×{height} @{scale}%: {:?} in {page:?}",
                        heading.bounds()
                    );
                    if chat {
                        assert_eq!(
                            window.find("models-home-active-name").label(),
                            Some("saved-chat-ai")
                        );
                    } else {
                        assert!(window.try_find("models-home-active-name").is_none());
                    }
                    assert!(
                        window.try_find(action).is_some(),
                        "the next step {action} is offered"
                    );
                    for removed in [
                        "sovra-my-ais-view",
                        "my-ais-advanced-toggle",
                        "routing-engine-panel",
                        "sovra-specialists-list",
                    ] {
                        assert!(window.try_find(removed).is_none());
                    }
                    // The catalog follows under its own heading, after the chat AI.
                    let browse = window.find("models-browse-title");
                    assert_eq!(browse.label(), Some("Browse all models"));
                    assert!(browse.bounds().top() > window.find("ai-tiers").bounds().top());
                    let cards: Vec<_> = (0..3usize)
                        .map(|index| window.find(("tier-card", index)).bounds())
                        .collect();
                    let same_row = cards
                        .iter()
                        .all(|card| (card.top() - cards[0].top()).abs() < px(2.));
                    if width >= 2560. {
                        assert!(
                            same_row,
                            "tier cards should share one row at {width}×{height}"
                        );
                    }
                    if same_row {
                        let height = cards[0].size.height;
                        for card in &cards {
                            assert!(
                                (card.size.height - height).abs() < px(1.),
                                "tier cards differ in height at {width}×{height} @{scale}%: {cards:?}"
                            );
                        }
                    }
                    for card in &cards {
                        assert!(
                            card.left() >= page.left() - px(1.)
                                && card.right() <= page.right() + px(1.),
                            "a tier card runs outside the page at {width}×{height}"
                        );
                    }
                    if chat {
                        // With sorting off the tiers follow the chat AI at once.
                        assert!(
                            window.find("ai-tiers").bounds().top()
                                >= window.find("models-home-active").bounds().bottom(),
                            "thinking and difficulty sit under the chat AI"
                        );
                        // Change AI lists the other AIs in place.
                        reveal_chat_ai_action(window, "models-home-change", cx);
                        window.click("models-home-change", cx);
                        window.render_frame(cx);
                        assert!(window.try_find("models-home-change-choices").is_some());
                        reveal_chat_ai_action(window, "models-home-change", cx);
                        window.click("models-home-change", cx);
                        window.render_frame(cx);
                    } else {
                        assert!(window.try_find("models-home-chat").is_none());
                    }
                    // The whole catalog is one click away, from the end of the page
                    // and from its top.
                    for open in ["models-open-catalog", "models-browse-all"] {
                        reveal_chat_ai_action(window, open, cx);
                        window.click(open, cx);
                        window.render_frame(cx);
                        assert!(window.find("sovra-models-view").visible(), "{open}");
                        assert!(window.try_find("models-setup-home").is_none());
                        shell.update(cx, |shell, cx| shell.select_tab(NavTab::Models, cx));
                        window.render_frame(cx);
                    }
                    assert_eq!(shell.read(cx).workspace().active_tab, NavTab::Models);
                    if chat {
                        reveal_chat_ai_action(window, "models-home-chat", cx);
                        window.click("models-home-chat", cx);
                    }
                })
                .unwrap();
                if chat {
                    // The page tells the shell, which answers once the press is done.
                    cx.run_until_parked();
                    assert_eq!(
                        shell.read_with(cx, |shell, _| shell.workspace().active_tab),
                        NavTab::Chat,
                        "Go to chat opens Chat at {width}×{height} @{scale}%"
                    );
                }
            }
            let sent: Vec<_> = std::iter::from_fn(|| commands.try_recv().ok()).collect();
            assert!(sent.iter().any(|command| matches!(
                command,
                Command::Models(sovra_core::models::ModelCommand::Load)
            )));
            assert!(
                !sent.iter().any(|command| matches!(
                    command,
                    Command::UpdateRouting { .. }
                        | Command::SimulateRoute { .. }
                        | Command::SetSpecialistModel { .. }
                        | Command::RunPrompt { .. }
                )),
                "Opening Models must not change routing or send a prompt"
            );
        }
    }
}

#[gpui_kit::test]
fn chat_ai_tier_controls_save_routing_download_laya_and_sort_a_sample(cx: &mut TestAppContext) {
    use sovra_core::ai_tiers::{DecisionSource, LayaStatus, Sorter, TierDecision, TierRouting};
    use sovra_core::models::{
        ModelCommand, ModelConnection, ModelEvent, ModelKey, ModelPreferences, ProviderKind,
    };
    use sovra_core::providers::ModelTier;
    for (width, height, scale) in [(640., 420., 100), (2560., 1440., 100), (640., 420., 200)] {
        let (client, commands, events) = Client::loopback();
        cx.update(|cx| {
            sovra_ui::init(client, cx);
            sovra_ui::design::set_interface_scale(
                sovra_core::models::InterfaceScale::from_percent(scale),
                cx,
            );
        });
        let mut shell_entity = None;
        let window = cx.open_window(size(px(width), px(height)), |window, cx| {
            let view = cx.new(|cx| Shell::new(0, window, cx));
            shell_entity = Some(view.clone());
            Root::new(view, window, cx)
        });
        let shell = shell_entity.unwrap();
        let mut connection = ModelConnection::new("test", ProviderKind::OpenRouter);
        connection.has_credential = true;
        let preferences = ModelPreferences {
            active: Some(ModelKey {
                connection_id: "test".into(),
                model_id: "chat".into(),
            }),
            ..Default::default()
        };
        events
            .send_blocking(Event::Models(ModelEvent::Loaded {
                connections: vec![connection],
                preferences: preferences.clone(),
            }))
            .unwrap();
        let settle = |cx: &mut TestAppContext| {
            cx.executor()
                .advance_clock(std::time::Duration::from_millis(16));
            cx.run_until_parked();
        };
        settle(cx);
        let drain = || std::iter::from_fn(|| commands.try_recv().ok()).collect::<Vec<_>>();
        drain();
        cx.update_window(window.into(), |_, window, cx| {
            shell.update(cx, |shell, cx| shell.select_tab(NavTab::Models, cx));
            window.render_frame(cx);
            for card in 0..3usize {
                assert!(window.try_find(("tier-card", card)).is_some());
            }
            assert!(window.try_find("tier-sorter").is_none(), "sorting is off");
            assert_eq!(
                window.find("tier-routing-switch").label(),
                Some("Choose an AI by how hard the question is")
            );
            reveal_chat_ai_action(window, "tier-routing-switch", cx);
            window.click("tier-routing-switch", cx);
        })
        .unwrap();
        settle(cx);
        let sent = drain();
        assert!(
            sent.iter().any(|c| matches!(c,
                Command::Models(ModelCommand::SetTierRouting { routing }) if routing.enabled)),
            "the switch saves routing at {width}×{height} @{scale}%: {sent:?}"
        );

        let enabled = TierRouting {
            enabled: true,
            ..TierRouting::default()
        };
        events
            .send_blocking(Event::Models(ModelEvent::PreferencesChanged(
                ModelPreferences {
                    tier_routing: enabled.clone(),
                    ..preferences.clone()
                },
            )))
            .unwrap();
        events
            .send_blocking(Event::Models(ModelEvent::LayaStatus(
                LayaStatus::NotInstalled,
            )))
            .unwrap();
        settle(cx);
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            let tester = window.find("tier-tester").bounds();
            let field = window.find("tier-question-field").bounds();
            assert!(field.left() >= tester.left() && field.right() <= tester.right() + px(1.));
            reveal_chat_ai_action(window, "tier-sorter-laya", cx);
            window.click("tier-sorter-laya", cx);
            reveal_chat_ai_action(window, "laya-install-btn", cx);
            window.click("laya-install-btn", cx);
        })
        .unwrap();
        settle(cx);
        let sent = drain();
        assert!(sent.iter().any(|c| matches!(c,
            Command::Models(ModelCommand::SetTierRouting { routing }) if routing.sorter == Sorter::Laya)));
        assert!(
            sent.iter()
                .any(|c| matches!(c, Command::Models(ModelCommand::InstallLaya)))
        );

        events
            .send_blocking(Event::Models(ModelEvent::LayaStatus(
                LayaStatus::Downloading {
                    received: 100_000_000,
                    total: 680_000_000,
                },
            )))
            .unwrap();
        events
            .send_blocking(Event::Models(ModelEvent::TierTested {
                prompt: "Prove it".into(),
                decision: TierDecision {
                    tier: ModelTier::Deep,
                    source: DecisionSource::QuickSorter,
                    reason: "it asks for a proof or derivation".into(),
                },
            }))
            .unwrap();
        settle(cx);
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(
                window.find("laya-status").label(),
                Some("Laya: Downloading… 100 of 680 MB")
            );
            assert!(window.try_find("laya-cancel-btn").is_some());
            reveal_chat_ai_action(window, "tier-test-result", cx);
            let result = window
                .find("tier-test-result")
                .label()
                .unwrap_or_default()
                .to_owned();
            assert!(result.contains("complex question"), "{result}");
            assert!(result.contains("Think hard"), "{result}");
            let page = window.find("models-setup-home").bounds();
            for card in 0..3usize {
                let bounds = window.find(("tier-card", card)).bounds();
                assert!(
                    bounds.left() >= page.left() - px(1.)
                        && bounds.right() <= page.right() + px(1.),
                    "tier card {card} leaves the page at {width}×{height} @{scale}%"
                );
            }
        })
        .unwrap();
        let sent = drain();
        assert!(
            !sent.iter().any(|c| matches!(c, Command::RunPrompt { .. })),
            "Your chat AI never sends a chat message"
        );
    }
}

#[gpui_kit::test]
fn composer_thinking_level_is_saved_shown_on_models_and_left_out_of_the_message(
    cx: &mut TestAppContext,
) {
    use sovra_core::MessageRole;
    use sovra_core::ai_tiers::{ThinkingLevel, TierChoice, TierRouting};
    use sovra_core::models::{
        ModelCommand, ModelConnection, ModelEvent, ModelKey, ModelPreferences, ProviderKind,
    };
    use sovra_core::providers::ModelTier;

    let chat = ModelKey {
        connection_id: "test".into(),
        model_id: "chat".into(),
    };
    let fast = ModelKey {
        connection_id: "test".into(),
        model_id: "fast".into(),
    };
    let deep = ModelKey {
        connection_id: "test".into(),
        model_id: "deep".into(),
    };
    let mut routing = TierRouting::default();
    routing.tiers.insert(
        ModelTier::Fast,
        TierChoice {
            model: Some(fast.clone()),
            thinking: ThinkingLevel::Off,
        },
    );
    routing.tiers.insert(
        ModelTier::Standard,
        TierChoice {
            model: None,
            thinking: ThinkingLevel::Medium,
        },
    );
    routing.tiers.insert(
        ModelTier::Deep,
        TierChoice {
            model: Some(deep.clone()),
            thinking: ThinkingLevel::High,
        },
    );
    let tiers = routing.tiers.clone();
    let (client, commands, events) = Client::loopback();
    cx.update(|cx| sovra_ui::init(client, cx));
    let mut shell_entity = None;
    let window = cx.open_window(size(px(1100.), px(720.)), |window, cx| {
        let view = cx.new(|cx| Shell::new(0, window, cx));
        shell_entity = Some(view.clone());
        Root::new(view, window, cx)
    });
    let shell = shell_entity.unwrap();
    let mut connection = ModelConnection::new("test", ProviderKind::OpenRouter);
    connection.has_credential = true;
    let mut preferences = ModelPreferences {
        active: Some(chat.clone()),
        tier_routing: routing,
        ..Default::default()
    };
    events
        .send_blocking(Event::Models(ModelEvent::Loaded {
            connections: vec![connection],
            preferences: preferences.clone(),
        }))
        .unwrap();
    let settle = |cx: &mut TestAppContext| {
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(16));
        cx.run_until_parked();
    };
    settle(cx);
    let drain = || std::iter::from_fn(|| commands.try_recv().ok()).collect::<Vec<_>>();
    drain();
    let session = shell.read_with(cx, |shell, _| shell.workspace().session_id.clone());
    assert!(
        shell.read_with(cx, |shell, _| shell.workspace().has_active_llm),
        "a ready chat AI is required before a message is prepared"
    );

    let echo = |preferences: &mut ModelPreferences, routing: TierRouting| {
        preferences.tier_routing = routing;
        events
            .send_blocking(Event::Models(ModelEvent::PreferencesChanged(
                preferences.clone(),
            )))
            .unwrap();
    };
    let finish_turn = |cx: &mut TestAppContext| {
        events
            .send_blocking(Event::AgentCompleted {
                session_id: session.clone(),
            })
            .unwrap();
        settle(cx);
    };

    for (round, sorting_on) in [(0_u8, false), (1_u8, true)] {
        if sorting_on {
            cx.update_window(window.into(), |_, window, cx| {
                shell.update(cx, |shell, cx| shell.select_tab(NavTab::Models, cx));
                window.render_frame(cx);
                reveal_chat_ai_action(window, "tier-routing-switch", cx);
                window.click("tier-routing-switch", cx);
            })
            .unwrap();
            settle(cx);
            let sent = drain();
            let enabled = sent.iter().find_map(|command| match command {
                Command::Models(ModelCommand::SetTierRouting { routing }) if routing.enabled => {
                    Some(routing.clone())
                }
                _ => None,
            });
            let enabled = enabled.expect("turning sorting on saves routing");
            assert_eq!(enabled.tiers, tiers);
            assert_eq!(
                enabled.chat_thinking,
                preferences.tier_routing.chat_thinking
            );
            echo(&mut preferences, enabled);
            settle(cx);
            cx.update_window(window.into(), |_, window, cx| {
                shell.update(cx, |shell, cx| shell.select_tab(NavTab::Chat, cx));
                window.render_frame(cx);
            })
            .unwrap();
        }

        for (index, level) in ThinkingLevel::ALL.into_iter().enumerate() {
            let label = level.label();
            cx.update_window(window.into(), |_, window, cx| {
                window.render_frame(cx);
                composer_options::open(window, cx);
                if sorting_on {
                    assert_eq!(
                        window.find("composer-thinking-note").label(),
                        Some("Each difficulty keeps its own thinking level.")
                    );
                } else {
                    assert!(window.try_find("composer-thinking-note").is_none());
                }
                reveal_thinking_option(window, index, cx);
                window.click(("composer-thinking-option", index), cx);
                window.render_frame(cx);
                composer_options::open(window, cx);
                assert_eq!(window.find("composer-thinking").label(), Some(label));
                for (other, other_level) in ThinkingLevel::ALL.into_iter().enumerate() {
                    let chip = window.find(("composer-thinking-option", other));
                    assert_eq!(chip.label(), Some(other_level.label()));
                    assert_eq!(
                        chip.checked(),
                        Some(other == index),
                        "{label} is the selected thinking level"
                    );
                }
            })
            .unwrap();
            let sent = drain();
            let saved: Vec<_> = sent
                .iter()
                .filter_map(|command| match command {
                    Command::Models(ModelCommand::SetTierRouting { routing }) => {
                        Some(routing.clone())
                    }
                    _ => None,
                })
                .collect();
            assert!(
                !sent.iter().any(|command| {
                    matches!(
                        command,
                        Command::RunPrompt { .. }
                            | Command::RunWithFiles { .. }
                            | Command::Teams(_)
                    )
                }),
                "choosing a thinking level must not send a chat message: {sent:?}"
            );
            if let Some(routing) = saved.last() {
                assert_eq!(routing.chat_thinking, level);
                assert_eq!(routing.enabled, sorting_on);
                assert_eq!(routing.tiers, tiers);
                echo(&mut preferences, routing.clone());
                settle(cx);
            } else {
                assert_eq!(preferences.tier_routing.chat_thinking, level);
            }
            let typed = format!("Picnic plan {round}-{index}");
            assert!(!typed.contains(label));
            cx.update_window(window.into(), |_, window, cx| {
                window.render_frame(cx);
                let saved = shell
                    .read(cx)
                    .models()
                    .read(cx)
                    .state()
                    .preferences
                    .tier_routing
                    .clone();
                assert_eq!(saved.chat_thinking, level);
                assert_eq!(saved.enabled, sorting_on);
                assert_eq!(saved.tiers, tiers);
                if sorting_on {
                    assert_eq!(
                        saved.resolve(ModelTier::Fast, Some(&chat)),
                        Some((fast.clone(), ThinkingLevel::Off))
                    );
                    assert_eq!(
                        saved.resolve(ModelTier::Standard, Some(&chat)),
                        Some((chat.clone(), ThinkingLevel::Medium))
                    );
                    assert_eq!(
                        saved.resolve(ModelTier::Deep, Some(&chat)),
                        Some((deep.clone(), ThinkingLevel::High))
                    );
                } else {
                    for tier in ModelTier::ALL {
                        assert_eq!(
                            saved.resolve(tier, Some(&chat)),
                            Some((chat.clone(), level)),
                            "sorting off prepares {label}"
                        );
                    }
                }
                shell.update(cx, |shell, cx| shell.select_tab(NavTab::Models, cx));
                window.render_frame(cx);
                reveal_chat_ai_action(window, "Chat AI thinking", cx);
                assert_eq!(window.find("Chat AI thinking").value(), Some(label));
                shell.update(cx, |shell, cx| shell.select_tab(NavTab::Chat, cx));
                window.render_frame(cx);
                composer_options::open(window, cx);
                assert_eq!(window.find("composer-thinking").label(), Some(label));
                shell.update(cx, |shell, cx| {
                    shell.fill_composer_draft(&typed, window, cx);
                });
                window.render_frame(cx);
                assert_eq!(
                    window.find_by_label("Message Sovra").value(),
                    Some(typed.as_str()),
                    "choosing a thinking level leaves the typed message unchanged"
                );
                window.click("composer-send-btn", cx);
            })
            .unwrap();
            let sent = drain();
            let prompt = sent.iter().find_map(|command| match command {
                Command::RunPrompt { prompt, .. } => Some(prompt.clone()),
                _ => None,
            });
            assert_eq!(prompt.as_deref(), Some(typed.as_str()), "{sent:?}");
            cx.update_window(window.into(), |_, _window, cx| {
                let message = shell
                    .read(cx)
                    .workspace()
                    .messages
                    .iter()
                    .find(|message| message.text == typed)
                    .expect("the typed message is in the chat");
                assert_eq!(message.role, MessageRole::User);
                assert_eq!(message.text, typed);
                assert!(
                    message.thinking.is_empty(),
                    "the thinking level stays out of the message"
                );
            })
            .unwrap();
            finish_turn(cx);
            drain();
        }
    }
}

#[gpui_kit::test]
fn composer_thinking_control_stays_inside_small_wide_and_large_text_windows(
    cx: &mut TestAppContext,
) {
    use sovra_core::ai_tiers::ThinkingLevel;
    for (width, height, scale) in [(640., 420., 100), (2560., 1440., 100), (640., 420., 200)] {
        for mode in [
            gpui_kit::component::ThemeMode::Dark,
            gpui_kit::component::ThemeMode::Light,
        ] {
            let (client, _commands, _events) = Client::loopback();
            cx.update(|cx| {
                sovra_ui::init(client, cx);
                gpui_kit::component::Theme::change(mode, None, cx);
                sovra_ui::design::set_interface_scale(
                    sovra_core::models::InterfaceScale::from_percent(scale),
                    cx,
                );
            });
            let window = cx.open_window(size(px(width), px(height)), |window, cx| {
                Root::new(cx.new(|cx| Shell::new(0, window, cx)), window, cx)
            });
            cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            assert!(window.try_find("composer-thinking").is_none());
            assert!(window.find("voice-microphone").visible());
            composer_options::open(window, cx);
            let row = window.find("composer-options-content");
            assert!(row.visible(), "{width}×{height} @{scale}%");
            let row_bounds = row.bounds();
            assert!(
                row_bounds.top() >= px(-1.)
                    && row_bounds.left() >= px(-1.)
                    && row_bounds.right() <= px(width) + px(1.)
                    && row_bounds.bottom() <= px(height) + px(1.),
                "thinking control leaves the window at {width}×{height} @{scale}%: {row_bounds:?}"
            );
            let send = window.find("composer-send-btn").bounds();
            assert!(
                send.right() <= px(width) + px(1.) && send.bottom() <= px(height) + px(1.),
                "send button leaves the window at {width}×{height} @{scale}%: {send:?}"
            );
            let input = window.find("chat-composer-input").bounds();
            assert!(
                input.left() >= px(-1.)
                    && input.right() <= px(width) + px(1.)
                    && input.bottom() <= px(height) + px(1.),
                "the message box leaves the window at {width}×{height} @{scale}%: {input:?}"
            );
            if scale == 100 {
                assert!(
                    input.size.width >= px(160.),
                    "the message box stays usable at {width}×{height} @{scale}%"
                );
            }
            for (index, level) in ThinkingLevel::ALL.into_iter().enumerate() {
                reveal_thinking_option(window, index, cx);
                let option = window.find(("composer-thinking-option", index));
                assert_eq!(option.label(), Some(level.label()));
                assert!(option.visible());
                let bounds = option.bounds();
                assert!(
                    bounds.left() >= px(-1.)
                        && bounds.right() <= px(width) + px(1.)
                        && bounds.bottom() <= px(height) + px(1.),
                    "{label} leaves the window at {width}×{height} @{scale}%: {bounds:?}",
                    label = level.label()
                );
            }
            window.remove_window();
        })
        .unwrap();
        }
    }
}

#[gpui_kit::test]
fn composer_options_escape_preserves_a_partly_typed_shortcut(cx: &mut TestAppContext) {
    let (client, _commands, _events) = Client::loopback();
    cx.update(|cx| sovra_ui::init(client, cx));
    let window = cx.open_window(size(px(1100.), px(800.)), |window, cx| {
        let shell = cx.new(|cx| Shell::new(0, window, cx));
        shell.update(cx, |shell, cx| {
            shell.fill_composer_draft("/hel", window, cx);
        });
        Root::new(shell, window, cx)
    });
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        composer_options::open(window, cx);
        assert!(window.try_find("skill-command-menu").is_none());
        window.press("escape", cx);
        window.render_frame(cx);
        assert!(window.try_find("composer-options-content").is_none());
        assert_eq!(window.find_by_label("Message Sovra").value(), Some("/hel"));
        window.remove_window();
    })
    .unwrap();
}

fn reveal_thinking_option(window: &mut gpui_kit::Window, index: usize, cx: &mut gpui_kit::App) {
    composer_options::reveal(window, ("composer-thinking-option", index), cx);
}

fn reveal_chat_ai_action(window: &mut gpui_kit::Window, id: &'static str, cx: &mut gpui_kit::App) {
    for _ in 0..30 {
        window.render_frame(cx);
        let bounds = window.find(id).bounds();
        let pane = window.find("models-setup-home").bounds();
        assert!(bounds.left() >= pane.left() && bounds.right() <= pane.right());
        if bounds.top() >= pane.top() && bounds.bottom() <= pane.bottom() {
            return;
        }
        let delta = if bounds.top() < pane.top() {
            pane.top() - bounds.top()
        } else {
            pane.bottom() - bounds.bottom()
        };
        window.scroll(
            "models-setup-home",
            gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), delta)),
            cx,
        );
    }
    panic!("Your chat AI action must be reachable");
}

#[gpui_kit::test]
fn sidebar_alignment_and_native_surface_actions_work_in_both_themes(cx: &mut TestAppContext) {
    let (client, commands, events) = Client::loopback();
    cx.update(|cx| sovra_ui::init(client, cx));
    let mut shell = None;
    let window = cx.open_window(size(px(1000.), px(760.)), |window, cx| {
        let view = cx.new(|cx| Shell::new(0, window, cx));
        shell = Some(view.clone());
        Root::new(view, window, cx)
    });
    let shell = shell.unwrap();
    events
        .send_blocking(Event::AgUiSurface {
            session_id: sovra_core::WorkspaceState::new(0).session_id,
            widget: AgUiWidget::Components {
                surface_id: "report".into(),
                version: 3,
                components: vec![sovra_core::UiComponent::Card {
                    title: "Report".into(),
                    description: "From the agent".into(),
                    children: vec![
                        sovra_core::UiComponent::Table {
                            headers: vec!["Name".into(), "Status".into()],
                            rows: vec![vec!["Sovra".into(), "Ready".into()]],
                        },
                        sovra_core::UiComponent::Progress {
                            label: "Progress".into(),
                            value: 75,
                        },
                        sovra_core::UiComponent::Button {
                            label: "Continue".into(),
                            action_id: "next".into(),
                            disabled: false,
                        },
                    ],
                }],
            },
        })
        .unwrap();
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(16));
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        for mode in [
            gpui_kit::component::ThemeMode::Dark,
            gpui_kit::component::ThemeMode::Light,
        ] {
            gpui_kit::component::Theme::change(mode, Some(window), cx);
            window.render_frame(cx);
            let icon = window.find(("nav-icon", 0usize)).bounds();
            let text = window.find(("nav-label", 0usize)).bounds();
            let button = window.find("nav-chat").bounds();
            if sovra_ui::design::is_rtl(cx) {
                assert!(
                    button.right() - icon.right() < px(20.),
                    "nav content must start at inline-start padding"
                );
                assert!(
                    text.left() < icon.left(),
                    "label sits toward the start in RTL"
                );
            } else {
                assert!(
                    icon.left() - button.left() < px(20.),
                    "nav content must start at left padding"
                );
            }
            for index in 1..NavTab::ALL.len() {
                assert_eq!(
                    window.find(("nav-icon", index)).bounds().left(),
                    icon.left()
                );
                assert_eq!(
                    window.find(("nav-label", index)).bounds().left(),
                    text.left()
                );
            }
            assert!(window.find(("native-surface", 0usize)).visible());
            assert!(window.find("surface-action-0-0-2").visible());
        }
        window.click("surface-action-0-0-2", cx);
    })
    .unwrap();
    let dispatched = std::iter::from_fn(|| commands.try_recv().ok())
        .find(|command| matches!(command, Command::RunPrompt { .. }));
    let Some(Command::RunPrompt {
        session_id, prompt, ..
    }) = dispatched
    else {
        panic!("action must return to agent")
    };
    assert_eq!(session_id, sovra_core::WorkspaceState::new(0).session_id);
    assert!(
        prompt.contains("Continue"),
        "click must send the visible label, got {prompt}"
    );
    assert!(
        !prompt.contains("surface_ref"),
        "click must not dump JSON, got {prompt}"
    );
    assert!(
        serde_json::from_str::<serde_json::Value>(&prompt).is_err(),
        "prompt must be human text, not JSON: {prompt}"
    );
    shell.read_with(cx, |shell, _| {
        let user = shell
            .workspace()
            .messages
            .iter()
            .rev()
            .find(|message| message.role == sovra_core::MessageRole::User)
            .expect("button click stores a user turn");
        assert_eq!(user.text, prompt);
        assert_eq!(user.text, "Continue");
    });
}

#[gpui_kit::test]
fn composer_enter_sends_shift_enter_adds_line_and_stop_clears_queue(cx: &mut TestAppContext) {
    let (client, commands, _events) = Client::loopback();
    cx.update(|cx| sovra_ui::init(client, cx));
    let mut shell = None;
    let window = cx.open_window(size(px(1280.), px(820.)), |window, cx| {
        let view = cx.new(|cx| Shell::new(0, window, cx));
        shell = Some(view.clone());
        Root::new(view, window, cx)
    });
    let shell = shell.unwrap();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("composer-attach-btn").is_none());
        assert!(window.try_find("composer-voice-btn").is_none());
        shell.update(cx, |shell, cx| {
            shell.fill_composer_draft("Hello", window, cx);
        });
        window.render_frame(cx);
        window.click("chat-composer-input", cx);
        window.press("shift-enter", cx);
        window.input("world", cx);
        window.press("enter", cx);
    })
    .unwrap();
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(16));
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(shell.read(cx).workspace().messages[0].text, "Hello\nworld");
        assert!(shell.read(cx).workspace().is_generating);
        shell.update(cx, |shell, cx| {
            shell.fill_composer_draft("Follow up", window, cx);
        });
        window.render_frame(cx);
        window.click("composer-send-btn", cx);
        window.render_frame(cx);
        assert_eq!(shell.read(cx).workspace().queued_prompts, ["Follow up"]);
        window.click("composer-stop-btn", cx);
        window.render_frame(cx);
        assert!(!shell.read(cx).workspace().is_generating);
        assert_eq!(
            shell.read(cx).workspace().queued_prompts,
            Vec::<String>::new()
        );
    })
    .unwrap();
    // Startup may request model/history data as well.
    let sent: Vec<_> = std::iter::from_fn(|| commands.try_recv().ok()).collect();
    assert!(sent.iter().any(
        |command| matches!(command, Command::RunPrompt { prompt, .. } if prompt == "Hello\nworld")
    ));
    assert!(
        sent.iter()
            .any(|command| matches!(command, Command::InterruptSession { .. }))
    );
}

#[gpui_kit::test]
fn chat_history_rail_and_schedules_placeholder_work_end_to_end(cx: &mut TestAppContext) {
    let (client, commands, events) = Client::loopback();
    cx.update(|cx| sovra_ui::init(client, cx));
    let mut shell = None;
    let window = cx.open_window(size(px(1280.), px(820.)), |window, cx| {
        let view = cx.new(|cx| Shell::new(0, window, cx));
        shell = Some(view.clone());
        Root::new(view, window, cx)
    });
    let shell = shell.unwrap();

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.find("chat-history-rail").visible());
        assert!(window.find("chat-filter-pills").visible());
        assert!(
            window.try_find(("chat-thread-row", 0usize)).is_none(),
            "untouched drafts are not conversation history"
        );

        // Send a prompt in the first thread and verify auto-titling in the history rail.
        shell.update(cx, |shell, cx| {
            shell.send_prompt_text("Analyze Q4 Semiconductor Supply Chain", window, cx);
        });
        window.render_frame(cx);
        assert_eq!(
            window.find(("chat-thread-row", 0usize)).label(),
            Some("Open conversation Analyze Q4 Semiconductor Supply Chain")
        );

        // Start a new chat and send a second prompt.
        window.click("chat-new-btn", cx);
        window.render_frame(cx);
        assert_eq!(
            shell.read(cx).workspace().messages,
            Vec::<sovra_core::ChatMessage>::new()
        );
        shell.update(cx, |shell, cx| {
            shell.send_prompt_text("Draft Rust async trait guidelines", window, cx);
        });
        window.render_frame(cx);

        // Pin the top thread and verify it stays accessible.
        nav::click_in_sidebar(window, ("chat-thread-pin", 0usize), cx);
        window.render_frame(cx);
        assert!(shell.read(cx).workspace().active_thread().unwrap().pinned);

        // Switch back to the first thread by clicking row 1 in the rail.
        // The rail scrolls; bring row 1 fully into view like a person would.
        for _ in 0..20 {
            let rail = window.find("chat-history-rail").bounds();
            let row = window.find(("chat-thread-row", 1usize)).bounds();
            if row.bottom() <= rail.bottom() {
                break;
            }
            window.scroll(
                "chat-history-list",
                gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), px(-40.))),
                cx,
            );
            window.render_frame(cx);
        }
        window.click(("chat-thread-row", 1usize), cx);
        window.render_frame(cx);
        assert_eq!(
            shell.read(cx).workspace().messages[0].text,
            "Analyze Q4 Semiconductor Supply Chain"
        );

        // Collapse and re-expand the chat history rail.
        window.click("chat-history-collapse-btn", cx);
        window.render_frame(cx);
        assert!(window.find("chat-history-rail-collapsed").visible());
        window.click("chat-history-expand-btn", cx);
        window.render_frame(cx);
        assert!(window.find("chat-history-rail").visible());

        // Switch to the Scheduled filter in the history rail -> shows the Schedules placeholder CTA.
        window.click("chat-filter-scheduled", cx);
        window.render_frame(cx);
        assert!(window.find("chat-history-scheduled-placeholder").visible());
        // The history list scrolls; bring the button into its viewport first.
        for _ in 0..40 {
            let list = window.find("chat-history-list").bounds();
            let button = window.find("chat-scheduled-open-schedules-btn").bounds();
            if button.bottom() <= list.bottom() {
                break;
            }
            window.scroll(
                "chat-history-list",
                gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), px(-40.))),
                cx,
            );
            window.render_frame(cx);
        }

        // Click "Open Schedules" CTA from the Scheduled history placeholder -> navigates to Schedules tab.
        // The placeholder shares the scrollable history list with conversation rows.
        for _ in 0..20 {
            let list = window.find("chat-history-list").bounds();
            let button = window.find("chat-scheduled-open-schedules-btn").bounds();
            if button.top() >= list.top() && button.bottom() <= list.bottom() {
                break;
            }
            window.scroll(
                "chat-history-list",
                gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), px(-40.))),
                cx,
            );
            window.render_frame(cx);
        }
        window.click("chat-scheduled-open-schedules-btn", cx);
        window.render_frame(cx);
        assert_eq!(shell.read(cx).workspace().active_tab, NavTab::Schedules);
        assert!(window.find("sovra-schedules-view").visible());
        assert!(window.find("schedules-empty-placeholder").visible());

        // Click "Create schedule" from the empty placeholder -> opens the schedule creation form and creates a schedule.
        window.click("schedule-empty-create-btn", cx);
        window.render_frame(cx);
        assert!(window.find("schedule-create-form").visible());
        window.click("schedule-name-input", cx);
        window.input("Daily Tech Digest", cx);
        window.click("schedule-prompt-input", cx);
        window.input("Summarize top semiconductor and AI news.", cx);
        window.click("schedule-save-btn", cx);
        window.render_frame(cx);
        assert_eq!(
            shell.read(cx).workspace().schedules,
            Vec::<sovra_core::ScheduleItem>::new()
        );
    })
    .unwrap();
    confirm_schedule(
        cx,
        &events,
        "Daily Tech Digest",
        "",
        "Summarize top semiconductor and AI news.",
    );
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(shell.read(cx).workspace().schedules.len(), 1);
        assert_eq!(
            shell.read(cx).workspace().schedules[0].name,
            "Daily Tech Digest"
        );
    })
    .unwrap();

    let sent: Vec<_> = std::iter::from_fn(|| commands.try_recv().ok()).collect();
    assert!(
        sent.iter()
            .any(|cmd| matches!(cmd, Command::SaveChatThread { .. }))
    );
}

#[gpui_kit::test]
fn interactive_system_tour_walks_through_every_page_and_state_aware_chat_setup(
    cx: &mut TestAppContext,
) {
    use sovra_core::models::{ModelConnection, ModelEvent, ModelPreferences, ProviderKind};

    let (client, commands, events) = Client::loopback();
    cx.update(|cx| sovra_ui::init(client, cx));
    let mut shell = None;
    let window = cx.open_window(size(px(1280.), px(820.)), |window, cx| {
        let view = cx.new(|cx| Shell::new(0, window, cx));
        shell = Some(view.clone());
        Root::new(view, window, cx)
    });
    let shell = shell.unwrap();

    // Simulate user having already set an OpenRouter key, but no model selected yet.
    let mut router = ModelConnection::new("router", ProviderKind::OpenRouter);
    router.has_credential = true;
    router.key_preview = "sk-or-••••1234".into();
    events
        .send_blocking(Event::Models(ModelEvent::Loaded {
            connections: vec![router],
            preferences: ModelPreferences::default(),
        }))
        .unwrap();
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(16));
    cx.run_until_parked();

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        // The empty chat's one card shows Step 2 (Pick your AI), NOT Step 1 (Connect),
        // and the top strip stays hidden so there is a single thing to press.
        assert_eq!(
            window.find("chat-first-step-action").label(),
            Some("Pick your AI")
        );
        assert!(window.try_find("sovra-setup-coach-strip").is_none());

        // Sending a message in Chat when key is set must ONLY show Step 2 model selection in chat.
        shell.update(cx, |shell, cx| {
            shell.send_prompt_text("Hi there!", window, cx);
        });
        window.render_frame(cx);
        // Once the chat has a message, the top strip keeps the next step in view.
        assert!(window.find("sovra-setup-coach-strip").visible());
        assert!(window.find("setup-strip-pick-model").visible());
        assert!(window.try_find("setup-strip-connect").is_none());
        assert!(window.find("surface-setup-recommended-models").visible());
        assert!(window.try_find("surface-setup-openrouter-key").is_none());

        // The chat card keeps one job (pick an AI); the tour starts from the setup bar or sidebar.
        assert!(window.try_find("surface-setup-start-tour").is_none());
        assert!(window.find("sidebar-tour-btn").visible());
        nav::reveal_in_sidebar(window, "nav-models", cx);
        assert!(
            window
                .find(("nav-context-badge", NavTab::Models as usize))
                .visible(),
            "Models tab must show a Setup context badge when no LLM is active yet"
        );
        window.click("setup-strip-tour-btn", cx);
        window.render_frame(cx);
        assert!(window.find("sovra-tour-coach-bar").visible());
        assert_eq!(shell.read(cx).workspace().active_tab, NavTab::Chat);
        nav::reveal_in_sidebar(window, "nav-chat", cx);
        assert!(
            window
                .find(("nav-spotlight-badge", NavTab::Chat as usize))
                .visible()
        );

        // Every step opens its page, marks it in the menu and says where it is.
        for step in sovra_core::TourStep::ALL {
            assert_eq!(shell.read(cx).workspace().tour_step, Some(step));
            assert_eq!(shell.read(cx).workspace().active_tab, step.target_tab());
            assert_eq!(window.find("tour-step-title").label(), Some(step.title()));
            // The menu marks the page too (it may sit below the fold of a short menu).
            assert!(
                window
                    .try_find(("nav-spotlight-badge", step.target_tab() as usize))
                    .is_some(),
                "{step:?} marks its page in the menu"
            );
            assert!(window.find("tour-next-btn").visible());
            window.click("tour-next-btn", cx);
            window.render_frame(cx);
        }

        // Finishing returns to Chat and closes the tour card.
        assert_eq!(shell.read(cx).workspace().active_tab, NavTab::Chat);
        assert!(window.try_find("sovra-tour-coach-bar").is_none());
        assert!(shell.read(cx).workspace().onboarding_completed);

        // Once taken, the tour switches off everywhere except Settings.
        assert!(window.find("sovra-setup-coach-strip").visible());
        assert!(window.try_find("sidebar-tour-btn").is_none());
        assert!(window.try_find("setup-strip-tour-btn").is_none());
        shell.update(cx, |shell, cx| shell.select_tab(NavTab::Settings, cx));
        window.render_frame(cx);
        window.click("settings-restart-tour", cx);
    })
    .unwrap();
    // The Settings button reaches the shell through a subscription, after effects flush.
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.find("sovra-tour-coach-bar").visible());
    })
    .unwrap();

    let sent: Vec<_> = std::iter::from_fn(|| commands.try_recv().ok()).collect();
    assert!(sent.iter().any(|cmd| matches!(
        cmd,
        Command::Models(sovra_core::models::ModelCommand::SetOnboardingCompleted {
            completed: true
        })
    )));
}

fn sign_in_newcomer(cx: &mut TestAppContext, events: &async_channel::Sender<Event>) {
    use sovra_core::models::{ModelEvent, ModelPreferences};
    events
        .send_blocking(Event::Models(ModelEvent::Loaded {
            connections: Vec::new(),
            preferences: ModelPreferences::default(),
        }))
        .expect("settings delivered");
    events
        .send_blocking(Event::Auth(sovra_core::AuthEvent::SignedIn {
            session: sovra_core::AuthSession {
                account_id: "new-account".into(),
                email: "new@example.com".into(),
                full_name: "New Person".into(),
                provider: sovra_core::auth::AuthProvider::Password,
                signed_in_at: sovra_core::Timestamp(1),
            },
            new_account: true,
        }))
        .expect("sign-in delivered");
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(16));
    cx.run_until_parked();
}

#[gpui_kit::test]
fn a_newcomer_is_walked_through_sovra_after_first_signing_in(cx: &mut TestAppContext) {
    use sovra_core::TourStep;

    let (client, commands, events) = Client::loopback();
    cx.update(|cx| sovra_ui::init(client, cx));
    let mut shell = None;
    let window = cx.open_window(size(px(1280.), px(820.)), |window, cx| {
        let view = cx.new(|cx| Shell::new(0, window, cx));
        shell = Some(view.clone());
        Root::new(view, window, cx)
    });
    let shell = shell.unwrap();
    sign_in_newcomer(cx, &events);

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(
            shell.read(cx).workspace().tour_step,
            Some(TourStep::Welcome)
        );
        assert!(window.find("sovra-tour-coach-bar").visible());
        assert_eq!(
            window.find("tour-step-count").label(),
            Some(
                format!(
                    "Guided tour · Step 1 of {} · {}",
                    TourStep::COUNT,
                    TourStep::Welcome.chapter()
                )
                .as_str()
            )
        );
        assert!(window.find("tour-step-explanation").visible());
        assert!(window.try_find("tour-prev-btn").is_none());

        // Step 2 offers both ways to give Sovra an AI, each with its own buttons.
        window.click("tour-next-btn", cx);
        window.render_frame(cx);
        assert_eq!(shell.read(cx).workspace().active_tab, NavTab::Models);
        assert_eq!(
            window.find("tour-step-title").label(),
            Some("Give Sovra a brain")
        );
        for id in [
            "tour-choice-openrouter",
            "tour-open-openrouter",
            "tour-openrouter-key",
            "tour-choice-ollama",
            "tour-get-ollama",
            "tour-setup-ollama",
        ] {
            assert!(window.find(id).visible(), "{id} is shown");
        }

        // Paste my key opens the online AI card on Connections; the tour stays open.
        // The choices fit inside the card at a normal window size, without scrolling.
        let body = window.find("tour-card-body").bounds();
        for id in ["tour-openrouter-key", "tour-setup-ollama"] {
            let button = window.find(id).bounds();
            assert!(
                button.bottom() <= body.bottom(),
                "{id} is cut off by the card ({button:?} in {body:?})"
            );
        }
        window.click("tour-openrouter-key", cx);
        window.render_frame(cx);
        assert_eq!(shell.read(cx).workspace().active_tab, NavTab::Connections);
        assert_eq!(
            shell.read(cx).workspace().tour_step,
            Some(TourStep::ConnectAi)
        );
        assert!(window.find("sovra-tour-coach-bar").visible());

        // Set up Ollama opens the on-this-computer setup in Models.
        window.click("tour-setup-ollama", cx);
        window.render_frame(cx);
        assert_eq!(shell.read(cx).workspace().active_tab, NavTab::Models);

        window.click("tour-skip-btn", cx);
        window.render_frame(cx);
        assert!(window.try_find("sovra-tour-coach-bar").is_none());
    })
    .unwrap();

    let sent: Vec<_> = std::iter::from_fn(|| commands.try_recv().ok()).collect();
    assert!(sent.iter().any(|cmd| matches!(
        cmd,
        Command::Models(sovra_core::models::ModelCommand::SetOnboardingCompleted {
            completed: true
        })
    )));

    // Settings reload on every visit to Models; a tour already ended stays closed.
    sign_in_newcomer(cx, &events);
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(shell.read(cx).workspace().tour_step, None);
    })
    .unwrap();
}

#[gpui_kit::test]
fn a_connected_ai_is_confirmed_instead_of_asking_again(cx: &mut TestAppContext) {
    use sovra_core::models::{ModelConnection, ModelEvent, ModelPreferences, ProviderKind};

    let (client, _commands, events) = Client::loopback();
    cx.update(|cx| sovra_ui::init(client, cx));
    let mut shell = None;
    let window = cx.open_window(size(px(1280.), px(820.)), |window, cx| {
        let view = cx.new(|cx| Shell::new(0, window, cx));
        shell = Some(view.clone());
        Root::new(view, window, cx)
    });
    let shell = shell.unwrap();
    let mut router = ModelConnection::new("router", ProviderKind::OpenRouter);
    router.has_credential = true;
    events
        .send_blocking(Event::Models(ModelEvent::Loaded {
            connections: vec![router],
            preferences: ModelPreferences {
                active: Some(sovra_core::models::ModelKey {
                    connection_id: "router".into(),
                    model_id: "openrouter/free".into(),
                }),
                ..ModelPreferences::default()
            },
        }))
        .unwrap();
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        shell.update(cx, Shell::start_system_tour);
        window.render_frame(cx);
        window.click("tour-next-btn", cx);
        window.render_frame(cx);
        assert!(window.find("tour-ai-ready").visible());
        assert!(window.try_find("tour-ai-choices").is_none());
    })
    .unwrap();
}

#[gpui_kit::test]
fn a_saved_key_without_a_chosen_ai_points_to_the_last_step(cx: &mut TestAppContext) {
    use sovra_core::models::{ModelConnection, ModelEvent, ModelPreferences, ProviderKind};

    let (client, _commands, events) = Client::loopback();
    cx.update(|cx| sovra_ui::init(client, cx));
    let mut shell = None;
    let window = cx.open_window(size(px(1280.), px(820.)), |window, cx| {
        let view = cx.new(|cx| Shell::new(0, window, cx));
        shell = Some(view.clone());
        Root::new(view, window, cx)
    });
    let shell = shell.unwrap();
    let mut router = ModelConnection::new("router", ProviderKind::OpenRouter);
    router.has_credential = true;
    events
        .send_blocking(Event::Models(ModelEvent::Loaded {
            connections: vec![router],
            preferences: ModelPreferences::default(),
        }))
        .unwrap();
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        shell.update(cx, Shell::start_system_tour);
        window.render_frame(cx);
        window.click("tour-next-btn", cx);
        window.render_frame(cx);
        assert!(window.find("tour-ai-pick").visible());
        assert!(window.try_find("tour-ai-choices").is_none());
        window.click("tour-pick-ai", cx);
        window.render_frame(cx);
        assert_eq!(shell.read(cx).workspace().active_tab, NavTab::Models);
    })
    .unwrap();
}

fn assert_tour_fits(
    cx: &mut TestAppContext,
    width: f32,
    height: f32,
    scale: u16,
    mode: gpui_kit::component::ThemeMode,
) {
    use sovra_core::models::InterfaceScale;

    let (client, _commands, events) = Client::loopback();
    cx.update(|cx| {
        sovra_ui::init(client, cx);
        gpui_kit::component::Theme::change(mode, None, cx);
        sovra_ui::design::set_interface_scale(InterfaceScale::from_percent(scale), cx);
    });
    let mut shell = None;
    let window = cx.open_window(size(px(width), px(height)), |window, cx| {
        let view = cx.new(|cx| Shell::new(0, window, cx));
        shell = Some(view.clone());
        Root::new(view, window, cx)
    });
    let shell = shell.expect("window opened");
    sign_in_newcomer(cx, &events);
    cx.update_window(window.into(), |_, window, cx| {
        let viewport = window.viewport_size();
        for step in sovra_core::TourStep::ALL {
            window.render_frame(cx);
            assert_eq!(shell.read(cx).workspace().tour_step, Some(step));
            let card = window.find("sovra-tour-coach-bar").bounds();
            assert!(
                card.size.height <= viewport.height * 0.6,
                "{step:?} at {width}x{height} {scale}%: the card leaves room for the page ({card:?})"
            );
            for id in ["tour-step-title", "tour-skip-btn", "tour-next-btn"] {
                let found = window.find(id);
                let bounds = found.bounds();
                assert!(
                    found.visible()
                        && bounds.right() <= viewport.width
                        && bounds.bottom() <= viewport.height
                        && bounds.left() >= px(0.)
                        && bounds.top() >= px(0.),
                    "{step:?} at {width}x{height} {scale}%: {id} is off screen ({bounds:?})"
                );
            }
            window.click("tour-next-btn", cx);
        }
        window.render_frame(cx);
        assert_eq!(shell.read(cx).workspace().tour_step, None);
    })
    .expect("window exists");
}

#[gpui_kit::test]
fn every_tour_step_fits_the_smallest_window(cx: &mut TestAppContext) {
    assert_tour_fits(cx, 640., 420., 100, gpui_kit::component::ThemeMode::Light);
}

#[gpui_kit::test]
fn every_tour_step_fits_the_smallest_window_with_double_text(cx: &mut TestAppContext) {
    assert_tour_fits(cx, 640., 420., 200, gpui_kit::component::ThemeMode::Dark);
}

#[gpui_kit::test]
fn every_tour_step_fits_a_wide_monitor(cx: &mut TestAppContext) {
    assert_tour_fits(cx, 2560., 1440., 100, gpui_kit::component::ThemeMode::Dark);
}

#[gpui_kit::test]
fn tour_progress_jump_opens_privacy_and_security_and_make_it_yours_offers_phone_pairing(
    cx: &mut TestAppContext,
) {
    use sovra_core::TourStep;

    let (client, _commands, events) = Client::loopback();
    cx.update(|cx| sovra_ui::init(client, cx));
    let mut shell = None;
    let window = cx.open_window(size(px(1280.), px(820.)), |window, cx| {
        let view = cx.new(|cx| Shell::new(0, window, cx));
        shell = Some(view.clone());
        Root::new(view, window, cx)
    });
    let shell = shell.unwrap();
    sign_in_newcomer(cx, &events);

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(
            shell.read(cx).workspace().tour_step,
            Some(TourStep::Welcome)
        );

        // Clicking segment 15 jumps straight to Step 16 (PrivacyAndSecurity),
        // switches to Settings, and opens Account & security automatically.
        window.click(("tour-progress-step", 15usize), cx);
        window.render_frame(cx);
        assert_eq!(
            shell.read(cx).workspace().tour_step,
            Some(TourStep::PrivacyAndSecurity)
        );
        assert_eq!(shell.read(cx).workspace().active_tab, NavTab::Settings);
        assert_eq!(
            window.find("tour-step-count").label(),
            Some("Guided tour · Step 16 of 17 · Privacy & yours")
        );
        assert!(window.find("settings-account-security").visible());
        assert_eq!(
            window.find("tour-step-tip").label(),
            TourStep::PrivacyAndSecurity.try_this()
        );
        assert!(
            window
                .find("tour-step-tip")
                .label()
                .is_some_and(|label| !label.is_empty()),
            "tour-step-tip must expose a non-empty aria_label for inspection"
        );

        // Advancing to Step 16 (MakeItYours) returns to main Settings and offers Pair a phone.
        window.click("tour-next-btn", cx);
        window.render_frame(cx);
        assert_eq!(
            shell.read(cx).workspace().tour_step,
            Some(TourStep::MakeItYours)
        );
        assert_eq!(shell.read(cx).workspace().active_tab, NavTab::Settings);
        assert!(window.try_find("settings-account-security").is_none());
        assert!(window.find("tour-pair-phone-btn").visible());
        assert_eq!(
            window.find("tour-step-tip").label(),
            TourStep::MakeItYours.try_this()
        );

        // Clicking Pair a phone opens phone controls without closing the tour.
        window.click("tour-pair-phone-btn", cx);
        window.render_frame(cx);
        assert_eq!(
            shell.read(cx).workspace().tour_step,
            Some(TourStep::MakeItYours)
        );
        assert!(window.find("sovra-tour-coach-bar").visible());
    })
    .unwrap();
}

#[gpui_kit::test]
fn unified_single_sidebar_and_ai_title_generation_work_end_to_end(cx: &mut TestAppContext) {
    let (client, commands, events) = Client::loopback();
    cx.update(|cx| sovra_ui::init(client, cx));
    let mut shell = None;
    let window = cx.open_window(size(px(1280.), px(820.)), |window, cx| {
        let view = cx.new(|cx| Shell::new(0, window, cx));
        shell = Some(view.clone());
        Root::new(view, window, cx)
    });
    let shell = shell.unwrap();

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        // Verify there is ONE unified sidebar containing both navigation and chat history,
        // with "+ New Chat" at the top and the chat column directly adjacent to it.
        let sidebar_bounds = window.find("sovra-sidebar").bounds();
        let history_bounds = window.find("chat-history-rail").bounds();
        let new_chat_bounds = window.find("chat-new-btn").bounds();
        let nav_chat_bounds = window.find("nav-chat").bounds();
        let nav_schedules_bounds = window.find("nav-schedules").bounds();
        let group_header_bounds = window.find("sidebar-group-ai-setup").bounds();
        let nav_models_bounds = window.find("nav-models").bounds();

        assert!(
            history_bounds.left() >= sidebar_bounds.left()
                && history_bounds.right() <= sidebar_bounds.right(),
            "chat history must live inside the single unified sidebar"
        );
        assert!(
            new_chat_bounds.top() < nav_chat_bounds.top(),
            "+ New Chat must be at the top of the sidebar above navigation"
        );
        assert!(
            nav_schedules_bounds.bottom() <= group_header_bounds.top()
                && group_header_bounds.bottom() <= nav_models_bounds.top(),
            "Your AI & Setup section header must separate everyday workspace tabs from AI setup tabs"
        );
        assert!(
            window
                .try_find(("nav-context-badge", NavTab::Schedules as usize))
                .is_none(),
            "Schedules tab has no count badge when the list is empty"
        );
        nav::click_in_sidebar(window, "nav-schedules", cx);
        window.render_frame(cx);
        window.click("schedule-empty-create-btn", cx);
        window.render_frame(cx);
        window.click("schedule-name-input", cx);
        window.input("Weekday briefing", cx);
        window.click("schedule-prompt-input", cx);
        window.input("Give me a short briefing of what's on today", cx);
        window.click("schedule-save-btn", cx);
        window.render_frame(cx);
        assert_eq!(shell.read(cx).workspace().schedules, Vec::<sovra_core::ScheduleItem>::new());
    }).unwrap();
    confirm_schedule(
        cx,
        &events,
        "Weekday briefing",
        "",
        "Give me a short briefing of what's on today",
    );
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        nav::click_in_sidebar(window, "nav-chat", cx);
        window.render_frame(cx);
        assert!(
            window
                .find(("nav-context-badge", NavTab::Schedules as usize))
                .visible(),
            "Schedules tab must display live count badge when schedules exist"
        );
        let sidebar_bounds = window.find("sovra-sidebar").bounds();
        let chat_main_bounds = window.find("sovra-chat-main").bounds();
        if sovra_ui::design::is_rtl(cx) {
            assert!(
                (sidebar_bounds.left() - chat_main_bounds.right()).abs() < px(4.),
                "chat column must sit directly beside the single sidebar with no second sidebar in between"
            );
        } else {
            assert!(
                (chat_main_bounds.left() - sidebar_bounds.right()).abs() < px(4.),
                "chat column must sit directly beside the single sidebar with no second sidebar in between"
            );
        }

        // Send first user prompt
        shell.update(cx, |shell, cx| {
            shell.send_prompt_text(
                "Can you help me design a zero-copy parser in Rust for HTTP/3 frames?",
                window,
                cx,
            );
        });
        window.render_frame(cx);
    })
    .unwrap();

    // Simulate assistant response completing
    events
        .send_blocking(Event::AgentChunk {
            session_id: sovra_core::WorkspaceState::new(0).session_id,
            text: "Here is how to build a zero-copy HTTP/3 frame parser in Rust.".into(),
        })
        .unwrap();
    events
        .send_blocking(Event::AgentCompleted {
            session_id: sovra_core::WorkspaceState::new(0).session_id,
        })
        .unwrap();
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(16));
    cx.run_until_parked();

    // Verify the shell automatically requested an AI-generated title from the model
    let sent: Vec<_> = std::iter::from_fn(|| commands.try_recv().ok()).collect();
    assert!(
        sent.iter().any(|cmd| matches!(
            cmd,
            Command::GenerateChatTitle { session_id, prompt, reply }
                if session_id == &sovra_core::WorkspaceState::new(0).session_id
                && prompt.contains("zero-copy parser")
                && reply.contains("HTTP/3 frame parser")
        )),
        "completing the first exchange must dispatch Command::GenerateChatTitle"
    );

    // Deliver the model-generated title and verify it updates the sidebar history row
    events
        .send_blocking(Event::ChatTitleGenerated {
            session_id: sovra_core::WorkspaceState::new(0).session_id,
            title: "\"Rust Zero-Copy HTTP/3 Parser\"".into(),
        })
        .unwrap();
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(16));
    cx.run_until_parked();

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(
            shell.read(cx).workspace().active_thread().unwrap().title,
            "Rust Zero-Copy HTTP/3 Parser"
        );
        assert_eq!(
            window.find(("chat-thread-row", 0usize)).label(),
            Some("Open conversation Rust Zero-Copy HTTP/3 Parser")
        );
        // Also verify history stays visible in the unified sidebar when switching to another tab (e.g. Models)
        nav::click_in_sidebar(window, "nav-models", cx);
        window.render_frame(cx);
        assert!(window.find("chat-history-rail").visible());
        assert_eq!(
            window.find(("chat-thread-row", 0usize)).label(),
            Some("Open conversation Rust Zero-Copy HTTP/3 Parser")
        );
    })
    .unwrap();
}

#[gpui_kit::test]
fn file_setup_keeps_draft_and_returns_to_send_real_attachments(cx: &mut TestAppContext) {
    file_setup_flow(cx, false, sovra_core::models::Appearance::Dark);
}

#[gpui_kit::test]
fn file_setup_is_reachable_at_minimum_size_in_light_mode(cx: &mut TestAppContext) {
    file_setup_flow(cx, true, sovra_core::models::Appearance::Light);
}

#[gpui_kit::test]
fn file_setup_is_reachable_at_minimum_size_in_dark_mode(cx: &mut TestAppContext) {
    file_setup_flow(cx, true, sovra_core::models::Appearance::Dark);
}

fn file_setup_flow(
    cx: &mut TestAppContext,
    compact: bool,
    appearance: sovra_core::models::Appearance,
) {
    use sovra_core::files::{Attachment, FileCommand, FilePrepared, ModelPurpose};
    use sovra_core::models::*;
    let (client, commands, events) = Client::loopback();
    cx.update(|cx| sovra_ui::init(client, cx));
    let mut entity = None;
    let dimensions = if compact {
        size(px(640.), px(420.))
    } else {
        size(px(1280.), px(820.))
    };
    let window = cx.open_window(dimensions, |window, cx| {
        let shell = cx.new(|cx| Shell::new(0, window, cx));
        entity = Some(shell.clone());
        Root::new(shell, window, cx)
    });
    let shell = entity.expect("file setup test fixture succeeds");
    let mut connection = ModelConnection::new("pictures", ProviderKind::OpenRouter);
    connection.has_credential = true;
    let model = ModelInfo {
        id: "reader".into(),
        name: "Picture Reader".into(),
        input_modalities: vec!["text".into(), "image".into()],
        output_modalities: vec!["text".into()],
        ..ModelInfo::default()
    };
    let key = model.key("pictures");
    let mut preferences = ModelPreferences {
        active: Some(
            ModelInfo {
                id: "text".into(),
                ..ModelInfo::default()
            }
            .key("pictures"),
        ),
        appearance,
        ..ModelPreferences::default()
    };
    events
        .send_blocking(Event::Models(ModelEvent::Loaded {
            connections: vec![connection],
            preferences: preferences.clone(),
        }))
        .expect("file setup test fixture succeeds");
    events
        .send_blocking(Event::Models(ModelEvent::CatalogLoaded {
            connection_id: "pictures".into(),
            snapshot: CatalogSnapshot {
                models: vec![
                    model,
                    ModelInfo {
                        id: "text".into(),
                        input_modalities: vec!["text".into()],
                        output_modalities: vec!["text".into()],
                        ..ModelInfo::default()
                    },
                ],
                ..CatalogSnapshot::default()
            },
            cached: false,
        }))
        .expect("file setup test fixture succeeds");
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        shell.update(cx, |shell, cx| {
            shell.fill_composer_draft("What does this sign say?", window, cx);
        });
        window.render_frame(cx);
        composer_options::reveal(window, "composer-add-files", cx);
        window.click("composer-add-files", cx);
    })
    .expect("file setup test fixture succeeds");
    cx.simulate_path_prompt_response(|options| {
        assert!(options.files && options.multiple && !options.directories);
        Some(vec!["sign.png".into()])
    });
    cx.run_until_parked();
    let request = std::iter::from_fn(|| commands.try_recv().ok())
        .find_map(|command| {
            if let Command::Files(FileCommand::Prepare { session_id, id, .. }) = command {
                Some((session_id, id))
            } else {
                None
            }
        })
        .expect("file setup test fixture succeeds");
    let attachment = Attachment {
        id: request.1.clone(),
        name: "sign.png".into(),
        mime_type: "image/png".into(),
        size_bytes: 42,
        purpose: ModelPurpose::Images,
        sections: 1,
        note: None,
        thumbnail: Vec::new(),
    };
    events
        .send_blocking(Event::FilePrepared(FilePrepared {
            session_id: request.0,
            id: request.1.clone(),
            result: Ok(attachment.clone()),
        }))
        .expect("file setup test fixture succeeds");
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.find("attachment-model-guidance").visible());
        let guidance = window.find("attachment-choose-model").bounds();
        assert!(guidance.top() >= px(0.) && guidance.bottom() <= dimensions.height);
        assert_eq!(
            shell.read(cx).workspace().messages,
            [] as [sovra_core::ChatMessage; 0]
        );
        window.click("attachment-choose-model", cx);
        // The first layout measures the newly opened model pane's width class.
        window.render_frame(cx);
        window.render_frame(cx);
        assert_eq!(shell.read(cx).workspace().active_tab, NavTab::Models);
        // A short window scrolls the page; bring the first choice fully into view as
        // a person would before choosing it.
        let page = window.find("sovra-models-view").bounds();
        for _ in 0..20 {
            let choose = window.find(("model-row", 0usize)).bounds();
            if choose.bottom() <= page.bottom() {
                break;
            }
            window.scroll(
                "sovra-models-view",
                gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), px(-40.))),
                cx,
            );
            window.render_frame(cx);
        }
        let choose = window.find(("model-row", 0usize)).bounds();
        assert!(choose.top() >= page.top() && choose.bottom() <= page.bottom());
        window.click(("model-row", 0usize), cx);
    })
    .expect("file setup test fixture succeeds");
    assert!(
        std::iter::from_fn(|| commands.try_recv().ok()).any(|command| matches!(
            command,
            Command::Models(ModelCommand::AssignPurpose {
                purpose: ModelPurpose::Images,
                key: Some(_)
            })
        ))
    );
    preferences.purposes.insert(ModelPurpose::Images, key);
    events
        .send_blocking(Event::Models(ModelEvent::PreferencesChanged(preferences)))
        .expect("file setup test fixture succeeds");
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(shell.read(cx).workspace().active_tab, NavTab::Chat);
        assert!(window.try_find("attachment-model-guidance").is_none());
        window.click("composer-send-btn", cx);
        window.render_frame(cx);
        let message = &shell.read(cx).workspace().messages[0];
        assert_eq!(message.text, "What does this sign say?");
        assert_eq!(message.attachments, vec![attachment]);
    })
    .expect("file setup test fixture succeeds");
    assert!(std::iter::from_fn(|| commands.try_recv().ok()).any(|command| matches!(command, Command::RunWithFiles { prompt, attachment_ids, .. } if prompt == "What does this sign say?" && attachment_ids == vec![request.1.clone()])));
}

#[gpui_kit::test]
fn removed_upload_cannot_reappear_after_preparation_finishes(cx: &mut TestAppContext) {
    use sovra_core::files::{FileCommand, FileError, FilePrepared};
    let (client, commands, events) = Client::loopback();
    cx.update(|cx| sovra_ui::init(client, cx));
    let mut entity = None;
    let window = cx.open_window(size(px(640.), px(420.)), |window, cx| {
        let shell = cx.new(|cx| Shell::new(0, window, cx));
        entity = Some(shell.clone());
        Root::new(shell, window, cx)
    });
    let shell = entity.unwrap();
    cx.update_window(window.into(), |_, window, cx| {
        shell.update(cx, |shell, cx| {
            shell.add_files(vec!["notes.txt".into()], cx);
        });
        window.render_frame(cx);
        assert!(window.find("attachment-draft-strip").visible());
        window.click(("remove-attachment", 0usize), cx);
    })
    .unwrap();
    let (session_id, id) = std::iter::from_fn(|| commands.try_recv().ok())
        .find_map(|command| {
            if let Command::Files(FileCommand::Prepare { session_id, id, .. }) = command {
                Some((session_id, id))
            } else {
                None
            }
        })
        .unwrap();
    events
        .send_blocking(Event::FilePrepared(FilePrepared {
            session_id,
            id,
            result: Err(FileError("late error".into())),
        }))
        .unwrap();
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("attachment-draft-strip").is_none());
    })
    .unwrap();
}

#[gpui_kit::test]
fn reopening_a_saved_chat_sends_bounded_role_preserving_context(cx: &mut TestAppContext) {
    let (client, commands, events) = Client::loopback();
    cx.update(|cx| sovra_ui::init(client, cx));
    let mut shell = None;
    let window = cx.open_window(size(px(1280.), px(820.)), |window, cx| {
        let view = cx.new(|cx| Shell::new(0, window, cx));
        shell = Some(view.clone());
        Root::new(view, window, cx)
    });
    let shell = shell.unwrap();
    let mut thread = sovra_core::ChatThread::new("saved-chat", sovra_core::Timestamp(1));
    thread.title = "Garden app".into();
    let mut reply = sovra_core::ChatMessage::assistant(
        "old-assistant",
        "We chose Rust",
        "",
        vec![sovra_core::default_personal_ai_build_widget()],
    );
    reply.thinking = "private scratchpad".into();
    thread.messages = vec![
        sovra_core::ChatMessage::user("old-user", "I am making a garden app", ""),
        reply,
    ];
    events
        .send_blocking(Event::ChatHistoryLoaded {
            threads: vec![thread],
        })
        .unwrap();
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(16));
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.find("chat-history-section-Older").visible());
        assert!(window.try_find("chat-history-section-Today").is_none());
        shell.update(cx, |shell, cx| {
            shell.select_thread("saved-chat", cx);
            shell.send_prompt_text("What did we choose?", window, cx);
        });
    })
    .unwrap();
    let command = std::iter::from_fn(|| commands.try_recv().ok()).find(|command| matches!(command, Command::RunPrompt { session_id, .. } if session_id == "saved-chat")).unwrap();
    let Command::RunPrompt {
        context: Some(context),
        prompt,
        ..
    } = command
    else {
        panic!("restored chat needs its visible history")
    };
    assert_eq!(prompt, "What did we choose?");
    assert_eq!(context.messages().len(), 2);
    assert_eq!(context.messages()[0].speaker, sovra_core::SaidBy::Person);
    assert_eq!(context.messages()[0].text(), "I am making a garden app");
    assert_eq!(
        context.messages()[1].speaker,
        sovra_core::SaidBy::Helper(None)
    );
    assert_eq!(context.messages()[1].text(), "We chose Rust");
}

#[gpui_kit::test]
fn whatsapp_personal_qr_pairing_and_message_bridge_work_end_to_end(cx: &mut TestAppContext) {
    use gpui_kit::{ScrollDelta, point};
    use sovra_core::connections::{
        BridgedMessage, ConnectionCommand, ConnectionEvent, LinkedDevice, WhatsAppQrTicket,
        WhatsAppStatus,
    };

    fn reveal(window: &mut gpui_kit::Window, id: &'static str, cx: &mut gpui_kit::App) {
        for _ in 0..40 {
            window.render_frame(cx);
            let item = window.find(id);
            let pane = window.find("connections-scroll").bounds();
            let bounds = item.bounds();
            // GPUI clicks the centre. A partially painted button can still miss the click.
            if item.visible() && bounds.top() >= pane.top() && bounds.bottom() <= pane.bottom() {
                return;
            }
            let delta = if bounds.top() < pane.top() { 80. } else { -80. };
            window.scroll(
                "connections-scroll",
                ScrollDelta::Pixels(point(px(0.), px(delta))),
                cx,
            );
        }
        panic!("{id} must be reachable in Connections");
    }

    let (client, commands, events) = Client::loopback();
    cx.update(|cx| sovra_ui::init(client, cx));
    let mut shell = None;
    let window = cx.open_window(size(px(1280.), px(820.)), |window, cx| {
        let view = cx.new(|cx| Shell::new(0, window, cx));
        shell = Some(view.clone());
        Root::new(view, window, cx)
    });
    let shell = shell.unwrap();

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        nav::click_in_sidebar(window, "nav-connections", cx);
        window.render_frame(cx);
        assert_eq!(shell.read(cx).workspace().active_tab, NavTab::Connections);
        assert!(window.find("connections-page").visible());
        reveal(window, "connection-action-whatsapp", cx);
        window.click("connection-action-whatsapp", cx);
        window.render_frame(cx);
        assert!(window.find("settings-connections").visible());
        assert!(window.find("whatsapp-connect-btn").visible());

        // Click Connect WhatsApp -> dispatches StartWhatsAppPairing
        window.click("whatsapp-connect-btn", cx);
    })
    .unwrap();

    assert!(
        std::iter::from_fn(|| commands.try_recv().ok()).any(|cmd| matches!(
            cmd,
            Command::Connections(ConnectionCommand::StartWhatsAppPairing)
        )),
        "clicking Connect WhatsApp must dispatch StartWhatsAppPairing"
    );

    // WhatsApp issues a code -> the QR window opens and paints the grid
    let ticket = WhatsAppQrTicket {
        qr_payload: "2@ref,noise,identity,adv,7".into(),
        qr_matrix: (0..29)
            .map(|row| (0..29).map(|col| (row + col) % 3 == 0).collect())
            .collect(),
        expires_in_secs: 60,
        pairing_code: None,
    };
    events
        .send_blocking(Event::Connections(ConnectionEvent::StatusChanged(
            WhatsAppStatus::AwaitingQrScan { ticket },
        )))
        .unwrap();
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(16));
    cx.run_until_parked();

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.find("whatsapp-qr-modal").visible());
        assert!(window.find("whatsapp-qr-matrix").visible());
        assert!(
            window.try_find("whatsapp-confirm-scan-btn").is_none(),
            "linking completes when the phone scans; there is nothing to confirm by hand"
        );
        reveal(window, "whatsapp-refresh-qr-btn", cx);
        window.click("whatsapp-refresh-qr-btn", cx);
    })
    .unwrap();

    assert!(
        std::iter::from_fn(|| commands.try_recv().ok()).any(|cmd| matches!(
            cmd,
            Command::Connections(ConnectionCommand::RefreshWhatsAppQr)
        )),
        "asking for a new code must dispatch RefreshWhatsAppQr"
    );

    // The phone scans, the link completes, and a message arrives with Sovra's answer
    events
        .send_blocking(Event::Connections(ConnectionEvent::StatusChanged(
            WhatsAppStatus::Connected {
                device: LinkedDevice {
                    phone_display: "+1 555-0142".into(),
                    device_jid: "15550142:1@s.whatsapp.net".into(),
                    companion_name: "Sovra".into(),
                    linked_at: sovra_core::Timestamp(10_000),
                },
                online: true,
            },
        )))
        .unwrap();
    events
        .send_blocking(Event::Connections(ConnectionEvent::MessageBridged(
            BridgedMessage {
                id: "wa-1".into(),
                channel: sovra_core::connections::ChannelKind::WhatsApp,
                chat_jid: "15550142@s.whatsapp.net".into(),
                sender_name: "You (WhatsApp)".into(),
                sender_jid: "15550142@s.whatsapp.net".into(),
                text: "Summarize my afternoon schedule".into(),
                reply_text: None,
                received_at: sovra_core::Timestamp(11_000),
            },
        )))
        .unwrap();
    events
        .send_blocking(Event::Connections(ConnectionEvent::ReplySent {
            message_id: "wa-1".into(),
            reply: "Two meetings and a dentist appointment.".into(),
        }))
        .unwrap();
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(16));
    cx.run_until_parked();

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("whatsapp-qr-modal").is_none());
        reveal(window, "whatsapp-connected-details", cx);
        assert!(window.find("whatsapp-connected-details").visible());
        reveal(window, "whatsapp-bridged-messages", cx);
        assert!(window.find("whatsapp-bridged-messages").visible());
        assert!(
            window
                .find(("nav-context-badge", NavTab::Connections as usize))
                .visible(),
            "Connections tab in the sidebar shows a mark when WhatsApp is linked"
        );
    })
    .unwrap();
}

#[gpui_kit::test]
fn telegram_bot_connects_with_a_token_and_shows_the_link_code(cx: &mut TestAppContext) {
    use gpui_kit::{ScrollDelta, point};
    use sovra_core::connections::{ConnectionCommand, ConnectionEvent, TelegramStatus};

    fn reveal(window: &mut gpui_kit::Window, id: &'static str, cx: &mut gpui_kit::App) {
        for _ in 0..40 {
            window.render_frame(cx);
            let item = window.find(id);
            if item.visible() {
                return;
            }
            let delta = if item.bounds().top() < window.find("connections-scroll").bounds().top() {
                80.
            } else {
                -80.
            };
            window.scroll(
                "connections-scroll",
                ScrollDelta::Pixels(point(px(0.), px(delta))),
                cx,
            );
        }
        panic!("{id} must be reachable in Connections");
    }

    let (client, commands, events) = Client::loopback();
    cx.update(|cx| sovra_ui::init(client, cx));
    let mut shell = None;
    let window = cx.open_window(size(px(1280.), px(2600.)), |window, cx| {
        let view = cx.new(|cx| Shell::new(0, window, cx));
        shell = Some(view.clone());
        Root::new(view, window, cx)
    });
    let shell = shell.unwrap();

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        nav::click_in_sidebar(window, "nav-connections", cx);
        window.render_frame(cx);
        assert_eq!(shell.read(cx).workspace().active_tab, NavTab::Connections);
        reveal(window, "connection-action-telegram", cx);
        window.click("connection-action-telegram", cx);
        window.render_frame(cx);
        reveal(window, "settings-telegram", cx);
        reveal(window, "telegram-connect-btn", cx);
        // Nothing typed yet: Connect still dispatches, and the runtime answers with a notice.
        window.click("telegram-connect-btn", cx);
    })
    .unwrap();
    let dispatched: Vec<Command> = std::iter::from_fn(|| commands.try_recv().ok()).collect();
    assert!(
        dispatched.iter().any(|cmd| matches!(
            cmd,
            Command::Connections(ConnectionCommand::ConnectTelegram { .. })
        )),
        "Connect Telegram must dispatch ConnectTelegram; saw {dispatched:?}"
    );

    events
        .send_blocking(Event::Connections(ConnectionEvent::TelegramStatusChanged(
            TelegramStatus::AwaitingOwner {
                bot_username: "sovra_test_bot".into(),
                code: "482913".into(),
            },
        )))
        .unwrap();
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(16));
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        reveal(window, "telegram-link-code", cx);
        assert!(window.find("telegram-link-code").visible());
        assert!(
            window.try_find("telegram-token-input").is_none(),
            "the token field goes away once the bot is live"
        );
    })
    .unwrap();

    events
        .send_blocking(Event::Connections(ConnectionEvent::TelegramStatusChanged(
            TelegramStatus::Connected {
                bot_username: "sovra_test_bot".into(),
                owner_chat_id: "777".into(),
                owner_name: "Sam".into(),
                linked_at: sovra_core::Timestamp(10_000),
                online: true,
            },
        )))
        .unwrap();
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(16));
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        reveal(window, "telegram-connected-details", cx);
        assert!(window.find("telegram-connected-details").visible());
        reveal(window, "telegram-disconnect-btn", cx);
        window.click("telegram-disconnect-btn", cx);
    })
    .unwrap();
    assert!(
        std::iter::from_fn(|| commands.try_recv().ok()).any(|cmd| matches!(
            cmd,
            Command::Connections(ConnectionCommand::DisconnectTelegram)
        )),
        "Disconnect Telegram must dispatch DisconnectTelegram"
    );
}

#[gpui_kit::test]
fn quitting_requests_runtime_shutdown(cx: &mut TestAppContext) {
    let (client, commands, _events) = Client::loopback();
    cx.update(|cx| {
        sovra_ui::init(client, cx);
        cx.shutdown();
    });
    assert_eq!(commands.try_recv().unwrap(), Command::Shutdown);
}

/// Under server-side decorations (i3, X11 without a compositor) the window
/// manager already frames the window, so the shell must not stack an empty
/// in-app bar beneath it.
#[cfg(target_os = "linux")]
#[gpui_kit::test]
fn no_in_app_title_bar_under_window_manager_decorations(cx: &mut TestAppContext) {
    let (client, _commands, _events) = Client::loopback();
    cx.update(|cx| sovra_ui::init(client, cx));

    let window = cx.open_window(size(px(1280.), px(820.)), |window, cx| {
        let view = cx.new(|cx| Shell::new(0, window, cx));
        Root::new(view, window, cx)
    });

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.find("sovra-main-workspace").visible());
        assert!(window.try_find("title-bar").is_none());
        assert!(window.try_find("title-bar-page").is_none());
    })
    .unwrap();
}

#[gpui_kit::test]
fn new_chat_dates_are_real_before_storage_and_navigation_keeps_them(cx: &mut TestAppContext) {
    let (client, commands, _events) = Client::loopback();
    cx.update(|cx| sovra_ui::init(client, cx));
    let earliest = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis();
    let mut view = None;
    let window = cx.open_window(size(px(1280.), px(820.)), |window, cx| {
        let shell = cx.new(|cx| Shell::new(42, window, cx));
        view = Some(shell.clone());
        Root::new(shell, window, cx)
    });
    let shell = view.unwrap();
    cx.update_window(window.into(), |_, window, cx| {
        shell.update(cx, |shell, cx| {
            shell.send_prompt_text("Fictional date fixture.", window, cx);
        });
        let first = shell.read(cx).workspace().active_thread().unwrap().clone();
        window.render_frame(cx);
        assert!(window.find("chat-history-section-Today").visible());
        assert!(window.try_find("chat-history-section-Older").is_none());
        assert!(
            u128::try_from(first.created_at.millis()).unwrap() >= earliest,
            "a live chat must not display the message counter as a date"
        );
        assert!(first.updated_at >= first.created_at);
        assert_eq!(
            sovra_core::recency_bucket(first.updated_at, first.updated_at),
            sovra_core::RecencyBucket::Today
        );
        shell.update(cx, |shell, cx| shell.start_new_chat(window, cx));
        assert_eq!(
            shell
                .read(cx)
                .workspace()
                .threads
                .iter()
                .find(|t| t.id == first.id)
                .unwrap()
                .updated_at,
            first.updated_at,
            "navigation is not a new conversation event"
        );
        let saved = std::iter::from_fn(|| commands.try_recv().ok())
            .filter_map(|command| {
                if let Command::SaveChatThread { thread } = command {
                    Some(thread)
                } else {
                    None
                }
            })
            .filter(|thread| thread.id == first.id)
            .collect::<Vec<_>>();
        assert_ne!(saved, Vec::new());
        assert!(
            saved
                .iter()
                .all(|thread| thread.created_at == first.created_at
                    && thread.updated_at == first.updated_at)
        );
    })
    .unwrap();
}

#[gpui_kit::test]
fn background_completion_saves_and_dispatches_the_originating_chat(cx: &mut TestAppContext) {
    let (client, commands, events) = Client::loopback();
    cx.update(|cx| sovra_ui::init(client, cx));
    let mut shell = None;
    let window = cx.open_window(size(px(1280.), px(820.)), |window, cx| {
        let view = cx.new(|cx| Shell::new(0, window, cx));
        shell = Some(view.clone());
        Root::new(view, window, cx)
    });
    let shell = shell.unwrap();
    cx.update_window(window.into(), |_, window, cx| {
        shell.update(cx, |shell, cx| {
            shell.send_prompt_text("First context only", window, cx);
        });
    })
    .unwrap();
    let first = shell.read_with(cx, |shell, _| shell.workspace().session_id.clone());
    events
        .send_blocking(Event::AgentChunk {
            session_id: first.clone(),
            text: "First half, ".into(),
        })
        .unwrap();
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(16));
    cx.run_until_parked();
    while commands.try_recv().is_ok() {}
    cx.update_window(window.into(), |_, window, cx| {
        shell.update(cx, |shell, cx| {
            shell.send_prompt_text("First follow-up", window, cx);
            shell.start_new_chat(window, cx);
            shell.send_prompt_text("Second context only", window, cx);
        });
    })
    .unwrap();
    let second = shell.read_with(cx, |shell, _| shell.workspace().session_id.clone());
    let before = std::iter::from_fn(|| commands.try_recv().ok()).collect::<Vec<_>>();
    assert!(before.iter().any(|command| matches!(command, Command::SaveChatThread { thread }
        if thread.id == first && thread.messages.iter().any(|message| message.text == "First half, "))));
    for event in [
        Event::AgentChunk {
            session_id: first.clone(),
            text: "second half.".into(),
        },
        Event::AgentCompleted {
            session_id: first.clone(),
        },
    ] {
        events.send_blocking(event).unwrap();
    }
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(16));
    cx.run_until_parked();
    let emitted = std::iter::from_fn(|| commands.try_recv().ok()).collect::<Vec<_>>();
    assert!(emitted.iter().any(|command| matches!(command, Command::SaveChatThread { thread }
        if thread.id == first && thread.messages.iter().any(|message| message.text == "First half, second half."))));
    let command = emitted.iter().find(|command| matches!(command, Command::RunPrompt { prompt, .. } if prompt == "First follow-up")).unwrap();
    let Command::RunPrompt {
        session_id,
        context: Some(context),
        ..
    } = command
    else {
        unreachable!()
    };
    assert_eq!(session_id, &first);
    assert!(
        context
            .messages()
            .iter()
            .any(|message| message.text() == "First half, second half.")
    );
    assert!(
        context
            .messages()
            .iter()
            .all(|message| !message.text().contains("Second context"))
    );
    shell.read_with(cx, |shell, _| {
        assert_eq!(shell.workspace().session_id, second);
        assert!(shell.workspace().is_generating);
        assert_eq!(shell.workspace().messages.len(), 1);
    });
}

#[gpui_kit::test]
fn late_source_receipt_saves_the_originating_transcript_without_changing_selection(
    cx: &mut TestAppContext,
) {
    let (client, commands, events) = Client::loopback();
    cx.update(|cx| sovra_ui::init(client, cx));
    let mut view = None;
    let window = cx.open_window(size(px(1280.), px(820.)), |window, cx| {
        let shell = cx.new(|cx| Shell::new(0, window, cx));
        view = Some(shell.clone());
        Root::new(shell, window, cx)
    });
    let shell = view.unwrap();
    let first = cx
        .update_window(window.into(), |_, window, cx| {
            shell.update(cx, |shell, cx| {
                shell.send_prompt_text("Receipt fixture", window, cx);
            });
            let thread = shell.read(cx).workspace().active_thread().unwrap().clone();
            shell.update(cx, |shell, cx| shell.start_new_chat(window, cx));
            thread
        })
        .unwrap();
    let selected = shell.read_with(cx, |shell, _| shell.workspace().session_id.clone());
    while commands.try_recv().is_ok() {}
    events
        .send_blocking(Event::Memory(sovra_core::MemoryEvent::SourceSaved {
            session_id: first.id.clone(),
            message: Some(sovra_core::MemorySourceMessage {
                id: Some(first.messages[0].id.clone()),
                in_reply_to: None,
                role: sovra_core::MessageRole::User,
                text: first.messages[0].text.clone(),
            }),
            receipt: sovra_core::MemorySourceReceipt {
                source_id: sovra_core::EpisodeId("episode:receipt".into()),
                version: 1,
                has_processing_job: true,
            },
        }))
        .unwrap();
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(16));
    cx.run_until_parked();
    assert_eq!(
        shell.read_with(cx, |shell, _| shell.workspace().session_id.clone()),
        selected
    );
    let saves = std::iter::from_fn(|| commands.try_recv().ok())
        .filter_map(|command| match command {
            Command::SaveChatThread { thread } => Some(thread),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert!(saves.iter().any(|thread| thread.id == first.id
        && thread.updated_at == first.updated_at
        && thread.messages[0].source == Some(sovra_core::EpisodeId("episode:receipt".into()))));
}

#[gpui_kit::test]
fn schedule_save_keeps_the_draft_until_confirmed_and_can_retry(cx: &mut TestAppContext) {
    let (client, commands, events) = Client::loopback();
    cx.update(|cx| sovra_ui::init(client, cx));
    let mut shell = None;
    let window = cx.open_window(size(px(1280.), px(1000.)), |window, cx| {
        let view = cx.new(|cx| Shell::new(0, window, cx));
        shell = Some(view.clone());
        Root::new(view, window, cx)
    });
    let shell = shell.unwrap();
    cx.update_window(window.into(), |_, window, cx| {
        shell.update(cx, |shell, cx| shell.select_tab(NavTab::Schedules, cx));
        window.render_frame(cx);
        window.click("schedule-empty-create-btn", cx);
        window.click("schedule-name-input", cx);
        window.input("Garden reminder", cx);
        window.click("schedule-cadence-input", cx);
        window.input("every day at 9", cx);
        window.click("schedule-prompt-input", cx);
        window.input("Check the garden", cx);
        window.click("schedule-save-btn", cx);
        assert!(window.find("schedule-create-form").visible());
        assert_eq!(
            shell.read(cx).workspace().schedules,
            Vec::<sovra_core::ScheduleItem>::new()
        );
    })
    .unwrap();
    let first = std::iter::from_fn(|| commands.try_recv().ok())
        .find(|command| {
            matches!(
                command,
                Command::Schedule(sovra_core::ScheduleCommand::Create { .. })
            )
        })
        .unwrap();
    events
        .send_blocking(Event::Schedule(sovra_core::ScheduleEvent::Error(
            "Test storage unavailable".into(),
        )))
        .unwrap();
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(16));
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.find("schedule-error").visible());
        window.click("schedule-save-btn", cx);
        assert!(window.find("schedule-create-form").visible());
    })
    .unwrap();
    assert!(std::iter::from_fn(|| commands.try_recv().ok()).any(|command| command == first));
    let mut book = sovra_core::ScheduleBook::default();
    let saved = sovra_core::create_in_book(
        &mut book,
        "Garden reminder",
        "every day at 9",
        "Check the garden",
        None,
        sovra_core::Timestamp(1),
        &sovra_core::LocalZone::utc(),
    )
    .unwrap();
    events
        .send_blocking(Event::Schedule(sovra_core::snapshot_event(
            &book,
            &sovra_core::LocalZone::utc(),
        )))
        .unwrap();
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(16));
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(
            window.find("schedule-create-form").visible(),
            "a list refresh is not a save acknowledgement"
        );
    })
    .unwrap();
    events
        .send_blocking(Event::Schedule(sovra_core::ScheduleEvent::Created {
            schedule: Box::new(saved),
        }))
        .unwrap();
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(16));
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("schedule-create-form").is_none());
        assert_eq!(shell.read(cx).workspace().schedules.len(), 1);
        window.click("schedule-create-toggle-btn", cx);
        window.click("schedule-save-btn", cx);
        assert!(
            window.find("schedule-error").visible(),
            "the next task must start with blank fields"
        );
    })
    .unwrap();
    assert!(
        !std::iter::from_fn(|| commands.try_recv().ok()).any(|command| matches!(
            command,
            Command::Schedule(sovra_core::ScheduleCommand::Create { .. })
        ))
    );
}

/// Regression: a dated one-off ("tomorrow at 9") is placed on the clock by the
/// runtime, in the computer's own offset and at its own instant, so its saved
/// delay never equals the page's guess. The save must still be acknowledged.
#[gpui_kit::test]
fn a_dated_one_off_save_is_acknowledged_though_the_runtime_placed_it(cx: &mut TestAppContext) {
    let (client, commands, events) = Client::loopback();
    cx.update(|cx| sovra_ui::init(client, cx));
    let mut shell = None;
    let window = cx.open_window(size(px(1280.), px(1000.)), |window, cx| {
        let view = cx.new(|cx| Shell::new(0, window, cx));
        shell = Some(view.clone());
        Root::new(view, window, cx)
    });
    let shell = shell.unwrap();
    cx.update_window(window.into(), |_, window, cx| {
        shell.update(cx, |shell, cx| shell.select_tab(NavTab::Schedules, cx));
        window.render_frame(cx);
        window.click("schedule-empty-create-btn", cx);
        window.click("schedule-name-input", cx);
        window.input("Morning hello", cx);
        window.click("schedule-cadence-input", cx);
        window.input("tomorrow at 9", cx);
        window.click("schedule-prompt-input", cx);
        window.input("Say good morning", cx);
        window.click("schedule-save-btn", cx);
    })
    .unwrap();
    assert!(
        std::iter::from_fn(|| commands.try_recv().ok()).any(|command| matches!(
            command,
            Command::Schedule(sovra_core::ScheduleCommand::Create { .. })
        ))
    );
    let saved = sovra_core::create_in_book(
        &mut sovra_core::ScheduleBook::default(),
        "Morning hello",
        "tomorrow at 9",
        "Say good morning",
        None,
        sovra_core::Timestamp(1_800_000_123_456),
        &sovra_core::LocalZone::fixed_offset(240),
    )
    .unwrap();
    events
        .send_blocking(Event::Schedule(sovra_core::ScheduleEvent::Created {
            schedule: Box::new(saved),
        }))
        .unwrap();
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(16));
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(
            window.try_find("schedule-create-form").is_none(),
            "the form must not stay on Saving… after the task was saved"
        );
    })
    .unwrap();
}

/// A scheduled look-up waits while Web search is off. Its row says so in plain
/// words and has the switch beside it, in any window and with large text.
#[gpui_kit::test]
fn a_look_up_task_says_that_web_search_is_off_and_turns_it_on(cx: &mut TestAppContext) {
    use sovra_core::models::{ModelCommand, ModelEvent, ModelPreferences};
    for (width, height, scale) in [(640., 420., 100), (2560., 1440., 100), (640., 420., 200)] {
        let (client, commands, events) = Client::loopback();
        cx.update(|cx| {
            sovra_ui::init(client, cx);
            sovra_ui::design::set_interface_scale(
                sovra_core::models::InterfaceScale::from_percent(scale),
                cx,
            );
        });
        let mut shell = None;
        let window = cx.open_window(size(px(width), px(height)), |window, cx| {
            let view = cx.new(|cx| Shell::new(0, window, cx));
            shell = Some(view.clone());
            Root::new(view, window, cx)
        });
        let shell = shell.unwrap();
        let mut book = sovra_core::ScheduleBook::default();
        let now = sovra_core::Timestamp(1_800_000_123_456);
        let utc = sovra_core::LocalZone::utc();
        sovra_core::create_research_in_book(
            &mut book,
            "Bridge news",
            "every day at 9",
            "Look up the bridge",
            sovra_core::ResearchRequest {
                channel: sovra_core::connections::ChannelKind::WhatsApp,
                recipient: "120363419000000001@g.us".into(),
                query: "bridge".into(),
            },
            &sovra_core::people::PeopleBook::default(),
            &[],
            now,
            &utc,
        )
        .unwrap();
        sovra_core::create_in_book(
            &mut book,
            "Morning hello",
            "every day at 9",
            "Say good morning",
            None,
            now,
            &utc,
        )
        .unwrap();
        let mut preferences = ModelPreferences::default();
        preferences.agent_settings.web_search_enabled = false;
        for event in [
            Event::Schedule(sovra_core::snapshot_event(&book, &utc)),
            Event::Models(ModelEvent::Loaded {
                connections: Vec::new(),
                preferences,
            }),
        ] {
            events.send_blocking(event).unwrap();
        }
        cx.update_window(window.into(), |_, _, cx| {
            shell.update(cx, |shell, cx| shell.select_tab(NavTab::Schedules, cx));
        })
        .unwrap();
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(16));
        cx.run_until_parked();
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            reveal_schedule_control(window, ("schedule-waiting", 0usize), cx);
            assert_eq!(
                window.find(("schedule-waiting", 0usize)).label(),
                Some("Waiting: web search is off")
            );
            assert!(
                !window
                    .find(("schedule-when", 0usize))
                    .label()
                    .unwrap_or_default()
                    .contains("Next:"),
                "no time is promised"
            );
            assert!(
                window.try_find(("schedule-waiting", 1usize)).is_none(),
                "a task that looks nothing up does not wait"
            );
            reveal_schedule_control(window, ("schedule-web-on", 0usize), cx);
            window.click(("schedule-web-on", 0usize), cx);
            window.render_frame(cx);
            assert!(window.try_find(("schedule-waiting", 0usize)).is_none());
        })
        .unwrap();
        assert!(
            std::iter::from_fn(|| commands.try_recv().ok()).any(|command| matches!(
                command,
                Command::Models(ModelCommand::SetAgentSettings { settings })
                    if settings.web_search_enabled && settings.memory_enabled
            )),
            "the same switch as in Settings, and nothing else with it"
        );
        cx.update_window(window.into(), |_, window, _| window.remove_window())
            .unwrap();
    }
}

fn reveal_schedule_control(
    window: &mut gpui_kit::Window,
    id: (&'static str, usize),
    cx: &mut gpui_kit::App,
) {
    for _ in 0..80 {
        window.render_frame(cx);
        let pane = window.find("sovra-schedules-view").bounds();
        if let Some(found) = window.try_find(id) {
            let bounds = found.bounds();
            assert!(
                bounds.left() >= pane.left() && bounds.right() <= pane.right(),
                "{id:?} is wider than the page"
            );
            if bounds.top() >= pane.top() && bounds.bottom() <= pane.bottom() {
                return;
            }
        }
        window.scroll(
            "sovra-schedules-view",
            gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), px(-40.))),
            cx,
        );
    }
    panic!("{id:?} never comes into view");
}

/// Regression: the form checked a one-off against the newest saved task's
/// time zone, or UTC with none, so "today at 9" at 03:00 in UTC+4 was refused
/// as already passed and never sent. Only the runtime knows the computer's
/// clock, so until it says which zone this is, the form leaves timing to it.
#[gpui_kit::test]
fn a_one_off_is_not_refused_by_a_guessed_time_zone(cx: &mut TestAppContext) {
    let (client, commands, _events) = Client::loopback();
    cx.update(|cx| sovra_ui::init(client, cx));
    let mut shell = None;
    let window = cx.open_window(size(px(1280.), px(1000.)), |window, cx| {
        let view = cx.new(|cx| Shell::new(0, window, cx));
        shell = Some(view.clone());
        Root::new(view, window, cx)
    });
    let shell = shell.unwrap();
    // Midnight today has always passed in UTC, but not in every zone's "today".
    cx.update_window(window.into(), |_, window, cx| {
        shell.update(cx, |shell, cx| shell.select_tab(NavTab::Schedules, cx));
        window.render_frame(cx);
        window.click("schedule-empty-create-btn", cx);
        window.click("schedule-name-input", cx);
        window.input("Night note", cx);
        window.click("schedule-cadence-input", cx);
        window.input("today at 0:00", cx);
        window.click("schedule-prompt-input", cx);
        window.input("Write the night note", cx);
        window.click("schedule-save-btn", cx);
        assert!(window.try_find("schedule-error").is_none());
    })
    .unwrap();
    assert!(
        std::iter::from_fn(|| commands.try_recv().ok()).any(|command| matches!(
            command,
            Command::Schedule(sovra_core::ScheduleCommand::Create { .. })
        )),
        "the runtime, which knows the computer's clock, decides"
    );
}

/// Once the runtime has said which time zone this computer is in, the form
/// checks a one-off against that zone, not against UTC.
/// A zone, by its minutes from UTC, and a time today that is ahead there and over in UTC,
/// or the other way round, with whether it is ahead there. None of it changes while a test
/// runs.
fn disagrees_with_utc(now: i64) -> (i32, String, bool) {
    let accepted = |phrase: &str, at: i64, offset: i32| {
        sovra_core::parse_cadence(
            phrase,
            sovra_core::Timestamp(at),
            &sovra_core::LocalZone::fixed_offset(offset),
        )
        .is_ok()
    };
    // Shortly before midnight in UTC every answer there is about to change. Then it only
    // has to hold for as long as the test takes.
    [600_000, 60_000, 10_000]
        .into_iter()
        .find_map(|holds| {
            (-12 * 60..=14 * 60)
                .step_by(30)
                .flat_map(|offset| {
                    (0..48).map(move |half| {
                        (
                            offset,
                            format!("today at {}:{:02}", half / 2, half % 2 * 30),
                        )
                    })
                })
                .find_map(|(offset, phrase)| {
                    let here = accepted(&phrase, now, offset);
                    let utc = accepted(&phrase, now, 0);
                    let settled = here == accepted(&phrase, now + holds, offset)
                        && utc == accepted(&phrase, now + holds, 0);
                    (settled && here != utc).then_some((offset, phrase, here))
                })
        })
        .expect("some zone disagrees with UTC about today")
}

#[test]
fn some_zone_disagrees_with_utc_at_any_time_of_the_day() {
    let midnight = 1_782_518_400_000;
    for minute in (0..24 * 60).step_by(7).chain(23 * 60 + 45..24 * 60) {
        disagrees_with_utc(midnight + minute * 60_000);
    }
}

#[gpui_kit::test]
fn the_form_checks_a_one_off_in_the_time_zone_the_runtime_reports(cx: &mut TestAppContext) {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|time| i64::try_from(time.as_millis()).unwrap())
        .unwrap();
    let (offset, phrase, here) = disagrees_with_utc(now);

    let (client, commands, events) = Client::loopback();
    cx.update(|cx| sovra_ui::init(client, cx));
    let mut shell = None;
    let window = cx.open_window(size(px(1280.), px(1000.)), |window, cx| {
        let view = cx.new(|cx| Shell::new(0, window, cx));
        shell = Some(view.clone());
        Root::new(view, window, cx)
    });
    let shell = shell.unwrap();
    events
        .send_blocking(Event::Schedule(sovra_core::snapshot_event(
            &sovra_core::ScheduleBook::default(),
            &sovra_core::LocalZone::fixed_offset(offset),
        )))
        .unwrap();
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(16));
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        assert_eq!(
            shell.read(cx).workspace().local_zone,
            Some(sovra_core::LocalZone::fixed_offset(offset))
        );
        shell.update(cx, |shell, cx| shell.select_tab(NavTab::Schedules, cx));
        window.render_frame(cx);
        assert!(
            window.find("schedules-time-zone").visible(),
            "the page says which clock its times are on"
        );
        window.click("schedule-empty-create-btn", cx);
        window.click("schedule-name-input", cx);
        window.input("Note", cx);
        window.click("schedule-cadence-input", cx);
        window.input(&phrase, cx);
        window.click("schedule-prompt-input", cx);
        window.input("Write the note", cx);
        window.click("schedule-save-btn", cx);
        assert_eq!(
            window.try_find("schedule-error").is_some(),
            !here,
            "{phrase} at offset {offset}"
        );
    })
    .unwrap();
    let sent = std::iter::from_fn(|| commands.try_recv().ok()).any(|command| {
        matches!(
            command,
            Command::Schedule(sovra_core::ScheduleCommand::Create { .. })
        )
    });
    assert_eq!(sent, here, "{phrase} at offset {offset}");
}

#[gpui_kit::test]
fn the_chat_box_pastes_from_the_keyboard_and_the_edit_menu(cx: &mut TestAppContext) {
    use gpui_kit::{ClipboardItem, OsAction, OwnedMenuItem};
    let (client, _commands, _events) = Client::loopback();
    cx.update(|cx| sovra_ui::init(client, cx));
    let window = cx.open_window(size(px(1280.), px(820.)), |window, cx| {
        Root::new(cx.new(|cx| Shell::new(0, window, cx)), window, cx)
    });
    let paste = cx.update(|cx| {
        let menus = cx.get_menus().expect("the app sets a menu bar");
        let edit = menus
            .iter()
            .find(|menu| menu.name == "Edit")
            .expect("an Edit menu, as every Mac app has");
        edit.items
            .iter()
            .find_map(|item| match item {
                OwnedMenuItem::Action {
                    action,
                    os_action: Some(OsAction::Paste),
                    ..
                } => Some(action.boxed_clone()),
                _ => None,
            })
            .expect("Edit ▸ Paste, wired to the system paste command")
    });
    cx.update(|cx| cx.write_to_clipboard(ClipboardItem::new_string("copied ".into())));
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click("chat-composer-input", cx);
        window.press("secondary-v", cx);
        window.render_frame(cx);
        assert_eq!(
            window.find_by_label("Message Sovra").value(),
            Some("copied ")
        );
        // Menu items reach the focused box after the current update, as a click does.
        window.dispatch_action(paste, cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(
            window.find_by_label("Message Sovra").value(),
            Some("copied copied ")
        );
    })
    .unwrap();
}

#[gpui_kit::test]
fn advanced_signin_is_available_before_login_and_preserves_failed_setup(cx: &mut TestAppContext) {
    use gpui_kit::component::{Theme, ThemeMode};
    for (width, height, scale) in [(640., 420., 100), (2560., 1440., 100), (640., 420., 200)] {
        for mode in [ThemeMode::Light, ThemeMode::Dark] {
            let (client, commands, events) = Client::loopback();
            cx.update(|cx| {
                sovra_ui::init(client, cx);
                Theme::change(mode, None, cx);
                sovra_ui::design::set_interface_scale(
                    sovra_core::models::InterfaceScale::from_percent(scale),
                    cx,
                );
            });
            let window = cx.open_window(size(px(width), px(height)), |window, cx| {
                let shell = cx.new(|cx| Shell::new(0, window, cx));
                Root::new(shell, window, cx)
            });
            events
                .send_blocking(Event::Auth(sovra_core::AuthEvent::Loaded {
                    session: None,
                    has_accounts: false,
                    google_ready: false,
                }))
                .unwrap();
            cx.executor()
                .advance_clock(std::time::Duration::from_millis(16));
            cx.run_until_parked();
            cx.update_window(window.into(), |_, window, cx| {
                reveal_login_control(window, "login-advanced-btn", cx);
                window.click("login-advanced-btn", cx);
                reveal_signin_control(window, "advanced-sign-in-screen", "advanced-email", cx);
                assert!(window.try_find("advanced-password").is_some());
                reveal_signin_control(
                    window,
                    "advanced-sign-in-screen",
                    "advanced-provider-supabase-oauth",
                    cx,
                );
                window.click("advanced-provider-supabase-oauth", cx);
                reveal_signin_control(window, "advanced-sign-in-screen", "advanced-address", cx);
                window.click("advanced-address", cx);
                window.input("https://project.supabase.co", cx);
                reveal_signin_control(window, "advanced-sign-in-screen", "advanced-client-id", cx);
                window.click("advanced-client-id", cx);
                window.input("registered-client", cx);
                reveal_signin_control(window, "advanced-sign-in-screen", "advanced-connect", cx);
                window.click("advanced-connect", cx);
            })
            .unwrap();
            assert!(std::iter::from_fn(|| commands.try_recv().ok()).any(|command| matches!(command, Command::Auth(sovra_core::AuthCommand::StartAdvancedSignIn(setup)) if setup.address == "https://project.supabase.co" && setup.client_id == "registered-client")));
            // A sign-out acknowledgement can arrive after the next attempt was queued.
            events
                .send_blocking(Event::Auth(sovra_core::AuthEvent::AdvancedSignedOut {
                    message: "Earlier sign-in removed.".into(),
                }))
                .unwrap();
            events
                .send_blocking(Event::Auth(sovra_core::AuthEvent::Failed {
                    field: sovra_core::auth::AuthField::General,
                    message: "The server is unavailable. Retry shortly.".into(),
                }))
                .unwrap();
            // A slow public-setup lookup must not replace a person's draft or
            // change the screen after they have started configuring sign-in.
            events
                .send_blocking(Event::Auth(sovra_core::AuthEvent::AdvancedSetup(Some(
                    sovra_core::advanced_signin::SignInSetup {
                        client_id: "older-saved-client".into(),
                        address: "https://older.supabase.co".into(),
                        ..Default::default()
                    },
                ))))
                .unwrap();
            cx.executor()
                .advance_clock(std::time::Duration::from_millis(16));
            cx.run_until_parked();
            cx.update_window(window.into(), |_, window, cx| {
                reveal_signin_control(window, "advanced-sign-in-screen", "advanced-client-id", cx);
                assert_eq!(
                    window.find("advanced-client-id").value(),
                    Some("registered-client")
                );
                reveal_signin_control(
                    window,
                    "advanced-sign-in-screen",
                    "advanced-sign-in-status",
                    cx,
                );
                assert_eq!(
                    window.find("advanced-sign-in-status").label(),
                    Some("The server is unavailable. Retry shortly.")
                );
                // A provider's public fields have different meanings on another service.
                for (provider, expected) in [
                    ("advanced-provider-firebase", ""),
                    ("advanced-provider-supabase-oauth", "registered-client"),
                ] {
                    reveal_signin_control(window, "advanced-sign-in-screen", provider, cx);
                    window.click(provider, cx);
                    reveal_signin_control(
                        window,
                        "advanced-sign-in-screen",
                        "advanced-client-id",
                        cx,
                    );
                    assert_eq!(
                        window
                            .find("advanced-client-id")
                            .value()
                            .unwrap_or_default(),
                        expected
                    );
                }
                reveal_signin_control(window, "advanced-sign-in-screen", "advanced-back", cx);
                window.click("advanced-back", cx);
                window.render_frame(cx);
                assert!(window.try_find("sovra-login-screen").is_some());
                window.remove_window();
            })
            .unwrap();
        }
    }
}

#[gpui_kit::test]
fn advanced_google_uses_the_configured_desktop_client(cx: &mut TestAppContext) {
    let (client, commands, events) = Client::loopback();
    cx.update(|cx| sovra_ui::init(client, cx));
    let window = cx.open_window(size(px(900.), px(720.)), |window, cx| {
        let shell = cx.new(|cx| Shell::new(0, window, cx));
        Root::new(shell, window, cx)
    });
    events
        .send_blocking(Event::Auth(sovra_core::AuthEvent::Loaded {
            session: None,
            has_accounts: false,
            google_ready: true,
        }))
        .unwrap();
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        reveal_login_control(window, "login-advanced-btn", cx);
        window.click("login-advanced-btn", cx);
        reveal_signin_control(
            window,
            "advanced-sign-in-screen",
            "advanced-provider-google",
            cx,
        );
        window.click("advanced-provider-google", cx);
        reveal_signin_control(
            window,
            "advanced-sign-in-screen",
            "advanced-google-connect",
            cx,
        );
        assert!(window.try_find("advanced-client-id").is_none());
        assert!(
            !std::iter::from_fn(|| commands.try_recv().ok()).any(|cmd| matches!(
                cmd,
                Command::Auth(sovra_core::AuthCommand::StartGoogleSignIn)
            ))
        );
        window.click("advanced-google-connect", cx);
        assert!(
            std::iter::from_fn(|| commands.try_recv().ok()).any(|cmd| matches!(
                cmd,
                Command::Auth(sovra_core::AuthCommand::StartGoogleSignIn)
            ))
        );
        reveal_signin_control(
            window,
            "advanced-sign-in-screen",
            "advanced-google-cancel",
            cx,
        );
        window.click("advanced-google-cancel", cx);
        assert!(
            std::iter::from_fn(|| commands.try_recv().ok()).any(|cmd| matches!(
                cmd,
                Command::Auth(sovra_core::AuthCommand::CancelGoogleSignIn)
            ))
        );
    })
    .unwrap();
    events
        .send_blocking(Event::Auth(sovra_core::AuthEvent::GoogleSignInCancelled))
        .unwrap();
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        reveal_signin_control(
            window,
            "advanced-sign-in-screen",
            "advanced-google-custom",
            cx,
        );
        window.click("advanced-google-custom", cx);
        reveal_signin_control(window, "advanced-sign-in-screen", "advanced-client-id", cx);
        window.remove_window();
    })
    .unwrap();
}

#[gpui_kit::test]
fn advanced_project_signin_waits_for_verification_and_clears_password(cx: &mut TestAppContext) {
    let (client, commands, events) = Client::loopback();
    cx.update(|cx| sovra_ui::init(client, cx));
    let window = cx.open_window(size(px(640.), px(420.)), |window, cx| {
        let shell = cx.new(|cx| Shell::new(0, window, cx));
        Root::new(shell, window, cx)
    });
    events
        .send_blocking(Event::Auth(sovra_core::AuthEvent::Loaded {
            session: None,
            has_accounts: false,
            google_ready: false,
        }))
        .unwrap();
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(16));
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        reveal_login_control(window, "login-advanced-btn", cx);
        window.click("login-advanced-btn", cx);
        reveal_signin_control(
            window,
            "advanced-sign-in-screen",
            "advanced-provider-firebase",
            cx,
        );
        window.click("advanced-provider-firebase", cx);
        for (id, value) in [
            ("advanced-address", "example-project"),
            (
                "advanced-client-id",
                "AIzaAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA",
            ),
            ("advanced-email", "sam@example.com"),
            ("advanced-password", "test-only-password"),
        ] {
            reveal_signin_control(window, "advanced-sign-in-screen", id, cx);
            window.click(id, cx);
            window.input(value, cx);
        }
        reveal_signin_control(window, "advanced-sign-in-screen", "advanced-connect", cx);
        window.click("advanced-connect", cx);
        reveal_signin_control(window, "advanced-sign-in-screen", "advanced-password", cx);
        assert_eq!(
            window.find("advanced-password").value().unwrap_or_default(),
            ""
        );
    })
    .unwrap();
    assert!(std::iter::from_fn(|| commands.try_recv().ok()).any(|command| matches!(command,
        Command::Auth(sovra_core::AuthCommand::StartProjectSignIn { setup, credentials })
        if setup.provider == sovra_core::advanced_signin::SignInProvider::Firebase
            && credentials.email == "sam@example.com" && credentials.password == "test-only-password"
    )));
    events
        .send_blocking(Event::Auth(sovra_core::AuthEvent::AdvancedSignInProgress(
            sovra_core::advanced_signin::SignInProgress::VerificationRequired,
        )))
        .unwrap();
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(16));
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        assert!(window.try_find("advanced-sign-in-screen").is_some());
        reveal_signin_control(
            window,
            "advanced-sign-in-screen",
            "advanced-verification-code",
            cx,
        );
        window.click("advanced-verification-code", cx);
        window.input("123456", cx);
        reveal_signin_control(window, "advanced-sign-in-screen", "advanced-verify", cx);
        window.click("advanced-verify", cx);
    })
    .unwrap();
    assert!(std::iter::from_fn(|| commands.try_recv().ok()).any(|command| matches!(command,
        Command::Auth(sovra_core::AuthCommand::VerifyAdvancedSignIn { code }) if code == "123456"
    )));
    events
        .send_blocking(Event::Auth(sovra_core::AuthEvent::Failed {
            field: sovra_core::auth::AuthField::General,
            message: "The verification code expired. Sign in again.".into(),
        }))
        .unwrap();
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(16));
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        reveal_signin_control(window, "advanced-sign-in-screen", "advanced-recover", cx);
        window.click("advanced-recover", cx);
    })
    .unwrap();
    assert!(std::iter::from_fn(|| commands.try_recv().ok()).any(|command| matches!(command,
        Command::Auth(sovra_core::AuthCommand::RecoverAdvancedSignIn { email, .. }) if email == "sam@example.com"
    )));
    events
        .send_blocking(Event::Auth(sovra_core::AuthEvent::AdvancedRecoverySent {
            message: "Check your inbox, then return here to sign in.".into(),
        }))
        .unwrap();
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(16));
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        assert!(window.try_find("advanced-sign-in-screen").is_some());
        reveal_signin_control(window, "advanced-sign-in-screen", "advanced-forget", cx);
        window.click("advanced-forget", cx);
    })
    .unwrap();
    assert!(
        !std::iter::from_fn(|| commands.try_recv().ok()).any(|command| matches!(
            command,
            Command::Auth(sovra_core::AuthCommand::ForgetAdvancedSignIn(_))
        ))
    );
    cx.update_window(window.into(), |_, window, cx| {
        reveal_signin_control(
            window,
            "advanced-sign-in-screen",
            "advanced-forget-confirm",
            cx,
        );
        window.click("advanced-forget-confirm", cx);
        window.remove_window();
    })
    .unwrap();
    assert!(
        std::iter::from_fn(|| commands.try_recv().ok()).any(|command| matches!(command,
            Command::Auth(sovra_core::AuthCommand::ForgetAdvancedSignIn(setup))
                if setup.provider == sovra_core::advanced_signin::SignInProvider::Firebase
        ))
    );
}
