//! The Google and GitHub cards on the Connections tab, end to end through the shell with a scripted runtime.

use crate::nav;

use std::collections::BTreeSet;

use gpui_kit::component::{Root, Theme, ThemeMode};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    App, AppContext as _, Entity, ScrollDelta, TestAppContext, Window, WindowHandle, point, px,
    size,
};
use sovra_core::github::{GitHubAccount, GitHubCommand, GitHubEvent, GitHubKey, GitHubState};
use sovra_core::google::{
    DESKTOP_CLIENT_NEEDED, GOOGLE_NOT_INCLUDED, GoogleAccount, GoogleCommand, GoogleEvent,
    GoogleService, GoogleState,
};
use sovra_core::models::InterfaceScale;
use sovra_core::{Command, Event, NavTab};
use sovra_runtime::Client;
use sovra_ui::{Shell, design};

type Opened = (
    WindowHandle<Root>,
    Entity<Shell>,
    async_channel::Receiver<Command>,
    async_channel::Sender<Event>,
);

fn open(cx: &mut TestAppContext, width: f32, height: f32) -> Opened {
    let (client, commands, events) = Client::loopback();
    cx.update(|cx| sovra_ui::init(client, cx));
    let mut shell = None;
    let window = cx.open_window(size(px(width), px(height)), |window, cx| {
        let view = cx.new(|cx| Shell::new(0, window, cx));
        shell = Some(view.clone());
        Root::new(view, window, cx)
    });
    settle(cx);
    (
        window,
        shell.expect("headless test fixture is available"),
        commands,
        events,
    )
}

fn settle(cx: &mut TestAppContext) {
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(16));
    cx.run_until_parked();
}

fn google(events: &async_channel::Sender<Event>, state: GoogleState, cx: &mut TestAppContext) {
    events
        .send_blocking(Event::Google(GoogleEvent::Changed(state)))
        .expect("headless test fixture is available");
    settle(cx);
}

fn google_commands(commands: &async_channel::Receiver<Command>) -> Vec<GoogleCommand> {
    std::iter::from_fn(|| commands.try_recv().ok())
        .filter_map(|command| match command {
            Command::Google(command) => Some(command),
            _ => None,
        })
        .collect()
}

fn account() -> GoogleAccount {
    GoogleAccount {
        email: "sam.lee@example.com".into(),
        name: "Sam Lee".into(),
        granted: BTreeSet::from([GoogleService::Mail, GoogleService::Calendar]),
        turned_off: BTreeSet::new(),
    }
}

#[gpui_kit::test]
fn signed_in_google_account_is_linked_before_service_consent(cx: &mut TestAppContext) {
    let (window, _, commands, events) = open(cx, 1100., 2400.);
    let email = "sam@example.com";
    events
        .send_blocking(Event::Auth(sovra_core::AuthEvent::Loaded {
            session: Some(sovra_core::AuthSession {
                account_id: "account".into(),
                full_name: "Sam".into(),
                email: email.into(),
                provider: sovra_core::auth::AuthProvider::Google,
                signed_in_at: sovra_core::Timestamp(1),
            }),
            has_accounts: true,
            google_ready: true,
        }))
        .unwrap();
    google(&events, GoogleState::NotConnected, cx);
    cx.update_window(window.into(), |_, window, cx| {
        nav::click_in_sidebar(window, "nav-connections", cx);
        window.render_frame(cx);
        assert_eq!(
            window.find("connection-status-google").label(),
            Some("Linked")
        );
        window.click("connection-action-google", cx);
        window.render_frame(cx);
        assert_eq!(
            window.find("google-status").label(),
            Some("Signed in (identity only)")
        );
        assert!(
            window
                .find("google-account-summary")
                .label()
                .unwrap()
                .contains(email)
        );
        assert_eq!(
            window.find("google-connect").label(),
            Some("Choose Google services")
        );
        window.click("google-connect", cx);
    })
    .unwrap();
    assert_eq!(
        google_commands(&commands),
        [GoogleCommand::ConnectSignedInAccount {
            email: email.into()
        }]
    );
}

#[gpui_kit::test]
fn one_button_connects_and_every_service_has_a_switch(cx: &mut TestAppContext) {
    let (window, shell, commands, events) = open(cx, 1100., 2400.);
    google(&events, GoogleState::NotConnected, cx);
    cx.update_window(window.into(), |_, window, cx| {
        nav::click_in_sidebar(window, "nav-connections", cx);
        window.render_frame(cx);
        assert!(window.find("connections-page").visible());
        window.click("connection-action-google", cx);
        window.render_frame(cx);
        assert_eq!(
            window.find("google-connect").label(),
            Some("Connect Google")
        );
        window.click("google-connect", cx);
    })
    .unwrap();
    assert_eq!(google_commands(&commands), [GoogleCommand::Connect]);

    google(
        &events,
        GoogleState::Connecting {
            url: "https://accounts.google.com/o/oauth2/v2/auth?x".into(),
            adding: None,
        },
        cx,
    );
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.find("google-open-again").visible());
        assert!(window.find("google-copy-link").visible());
        window.click("google-cancel", cx);
    })
    .unwrap();
    assert_eq!(google_commands(&commands), [GoogleCommand::Cancel]);

    google(&events, GoogleState::Connected(account()), cx);
    shell.read_with(cx, |shell, _| {
        assert!(
            shell
                .workspace()
                .google
                .notice
                .as_deref()
                .is_some_and(|t| t.contains("sam.lee@example.com")),
            "the person is told it worked"
        );
    });
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.find("google-notice").visible());
        for index in 0..GoogleService::ALL.len() {
            assert!(
                window.find(("google-service", index)).visible(),
                "row {index}"
            );
        }
        // Email off; Files was never allowed, so turning it on asks Google.
        window.click(("google-service-switch", 0usize), cx);
        window.click(("google-service-switch", 2usize), cx);
    })
    .unwrap();
    assert_eq!(
        google_commands(&commands),
        [
            GoogleCommand::SetService {
                service: GoogleService::Mail,
                on: false
            },
            GoogleCommand::SetService {
                service: GoogleService::Files,
                on: true
            },
        ]
    );

    cx.update_window(window.into(), |_, window, cx| {
        window.click(("google-try", 1usize), cx);
        window.render_frame(cx);
    })
    .unwrap();
    shell.read_with(cx, |shell, _| {
        assert_eq!(
            shell.workspace().active_tab,
            NavTab::Chat,
            "examples open Chat"
        );
    });

    cx.update_window(window.into(), |_, window, cx| {
        nav::click_in_sidebar(window, "nav-connections", cx);
        window.render_frame(cx);
        window.click("connection-action-google", cx);
        window.render_frame(cx);
        window.click("google-disconnect", cx);
        window.render_frame(cx);
        assert!(
            window.find("google-disconnect-confirm").visible(),
            "asks first"
        );
    })
    .unwrap();
    assert!(
        google_commands(&commands).is_empty(),
        "nothing until confirmed"
    );
    cx.update_window(window.into(), |_, window, cx| {
        window.click("google-disconnect-yes", cx);
    })
    .unwrap();
    assert_eq!(google_commands(&commands), [GoogleCommand::Disconnect]);
}

#[gpui_kit::test]
fn an_expired_sign_in_offers_one_button_to_fix_it(cx: &mut TestAppContext) {
    let (window, _shell, commands, events) = open(cx, 1100., 1600.);
    google(&events, GoogleState::NeedsSignIn(account()), cx);
    cx.update_window(window.into(), |_, window, cx| {
        nav::click_in_sidebar(window, "nav-connections", cx);
        window.render_frame(cx);
        window.click("connection-action-google", cx);
        window.render_frame(cx);
        assert!(window.find("google-account").visible());
        window.click("google-reconnect", cx);
    })
    .unwrap();
    assert_eq!(google_commands(&commands), [GoogleCommand::Connect]);
}

#[gpui_kit::test]
fn google_card_fits_minimum_wide_and_double_size(cx: &mut TestAppContext) {
    for (width, height, scale) in [(640., 420., 100), (2560., 1440., 100), (1280., 820., 200)] {
        let (window, _shell, _commands, events) = open(cx, width, height);
        google(&events, GoogleState::Connected(account()), cx);
        cx.update(|cx| design::set_interface_scale(InterfaceScale::from_percent(scale), cx));
        cx.update_window(window.into(), |_, window, cx| {
            nav::click_in_sidebar(window, "nav-connections", cx);
            window.render_frame(cx);
            reveal(window, "connection-action-google", cx);
            window.click("connection-action-google", cx);
            window.render_frame(cx);
            let page = window.find("connections-page").bounds();
            let card = window.find("google-card").bounds();
            let at = format!("{width}x{height}@{scale}");
            assert!(
                card.left() >= page.left() && card.right() <= page.right(),
                "{at}: card"
            );
            for id in ["google-status", "google-account", "google-disconnect"] {
                let element = window.find(id).bounds();
                assert!(element.right() <= card.right(), "{at}: {id} overflows");
            }
            let row = window.find(("google-service-switch", 4usize)).bounds();
            assert!(row.right() <= card.right(), "{at}: switch overflows");
            if width > 2000. {
                let cap = design::tokens(cx)
                    .layout
                    .reading_width
                    .to_pixels(window.rem_size());
                assert!(card.size.width <= cap, "{at}: the card stays readable");
            }
        })
        .unwrap();
        google(
            &events,
            GoogleState::Unavailable {
                reason: "Google sign-in isn't set up in this copy of Sovra yet. A newer version \
                         will include it."
                    .into(),
            },
            cx,
        );
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            let at = format!("{width}x{height}@{scale}");
            let card = window.find("google-card").bounds();
            for id in ["google-not-included", "google-own-client"] {
                let element = window.find(id).bounds();
                assert!(
                    element.left() >= card.left() && element.right() <= card.right(),
                    "{at}: {id} overflows"
                );
            }
            window.click("google-own-client", cx);
            window.render_frame(cx);
            let card = window.find("google-card").bounds();
            for id in [
                "google-client-help",
                "google-client-id",
                "google-client-secret",
                "google-save-client",
            ] {
                let element = window.find(id).bounds();
                assert!(
                    element.left() >= card.left() && element.right() <= card.right(),
                    "{at}: {id} overflows"
                );
            }
        })
        .unwrap();
        cx.update(|cx| design::set_interface_scale(InterfaceScale::default(), cx));
    }
}

#[gpui_kit::test]
fn saving_a_desktop_client_id_enables_connect_google(cx: &mut TestAppContext) {
    let (window, _shell, commands, events) = open(cx, 1100., 2400.);
    google(
        &events,
        GoogleState::Unavailable {
            reason: "Google sign-in isn't set up in this copy of Sovra yet. A newer version \
                     will include it."
                .into(),
        },
        cx,
    );
    cx.update_window(window.into(), |_, window, cx| {
        nav::click_in_sidebar(window, "nav-connections", cx);
        window.render_frame(cx);
        reveal(window, "connection-action-google", cx);
        window.click("connection-action-google", cx);
        window.render_frame(cx);
        reveal(window, "google-not-included", cx);
        let lead = window
            .find("google-not-included")
            .label()
            .map(ToString::to_string);
        assert_eq!(lead.as_deref(), Some(GOOGLE_NOT_INCLUDED));
        // The bring-your-own-client form stays folded until asked for.
        assert!(window.try_find("google-client-id").is_none());
        reveal(window, "google-own-client", cx);
        window.click("google-own-client", cx);
        window.render_frame(cx);
        reveal(window, "google-client-help", cx);
        let help = window
            .find("google-client-help")
            .label()
            .map(ToString::to_string);
        assert_eq!(help.as_deref(), Some(DESKTOP_CLIENT_NEEDED));
        assert!(window.try_find("google-connect").is_none());
        assert_eq!(window.find("google-save-client").disabled(), Some(true));
        reveal(window, "google-client-id", cx);
        window.click("google-client-id", cx);
        window.input("typed-id.apps.googleusercontent.com", cx);
        reveal(window, "google-client-secret", cx);
        window.click("google-client-secret", cx);
        window.input("fixture-desktop-secret-9c2e", cx);
        window.render_frame(cx);
        reveal(window, "google-save-client", cx);
        assert_ne!(window.find("google-save-client").disabled(), Some(true));
        window.click("google-save-client", cx);
    })
    .unwrap();

    let saved = google_commands(&commands);
    let [
        GoogleCommand::SaveClient {
            client_id,
            client_secret,
        },
    ] = saved.as_slice()
    else {
        panic!("saving must send the desktop client");
    };
    assert_eq!(client_id, "typed-id.apps.googleusercontent.com");
    let secret = client_secret
        .as_ref()
        .expect("the optional secret is sent once");
    assert_eq!(secret.as_str(), "fixture-desktop-secret-9c2e");
    let shown = format!("{saved:?}");
    assert!(
        !shown.contains("fixture-desktop-secret-9c2e"),
        "the command debug output omits the secret"
    );

    google(&events, GoogleState::NotConnected, cx);
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        reveal(window, "google-connect", cx);
        assert_eq!(
            window.find("google-connect").label(),
            Some("Connect Google")
        );
        assert_ne!(window.find("google-connect").disabled(), Some(true));
    })
    .unwrap();
}

fn reveal(window: &mut Window, id: &'static str, cx: &mut App) {
    for _ in 0..100 {
        window.render_frame(cx);
        let item = window.find(id);
        let bounds = item.bounds();
        let viewport = window.find("connections-scroll").bounds();
        if item.visible() && bounds.top() >= viewport.top() && bounds.bottom() <= viewport.bottom()
        {
            return;
        }
        let delta = if bounds.top() < viewport.top() {
            (viewport.top() - bounds.top()).min(px(60.))
        } else {
            -(bounds.bottom() - viewport.bottom()).min(px(60.))
        };
        window.scroll(
            "connections-scroll",
            ScrollDelta::Pixels(point(px(0.), delta)),
            cx,
        );
    }
    panic!("{id} must be reachable in Connections");
}

fn github(
    events: &async_channel::Sender<Event>,
    state: GitHubState,
    device_sign_in: bool,
    cx: &mut TestAppContext,
) {
    events
        .send_blocking(Event::GitHub(GitHubEvent::Changed {
            state,
            device_sign_in,
        }))
        .expect("headless test fixture is available");
    settle(cx);
}

fn github_commands(commands: &async_channel::Receiver<Command>) -> Vec<GitHubCommand> {
    std::iter::from_fn(|| commands.try_recv().ok())
        .filter_map(|command| match command {
            Command::GitHub(command) => Some(command),
            _ => None,
        })
        .collect()
}

fn octocat() -> GitHubAccount {
    GitHubAccount {
        login: "octocat".into(),
        name: "Mona Lisa".into(),
    }
}

#[gpui_kit::test]
fn github_connects_with_one_button_and_shows_the_code(cx: &mut TestAppContext) {
    let (window, _shell, commands, events) = open(cx, 1100., 2400.);
    github(&events, GitHubState::NotConnected, true, cx);
    cx.update_window(window.into(), |_, window, cx| {
        nav::click_in_sidebar(window, "nav-connections", cx);
        window.render_frame(cx);
        reveal(window, "connection-action-github", cx);
        window.click("connection-action-github", cx);
        window.render_frame(cx);
        assert_eq!(
            window.find("github-connect").label(),
            Some("Connect GitHub")
        );
        window.click("github-connect", cx);
    })
    .unwrap();
    assert_eq!(github_commands(&commands), [GitHubCommand::Connect]);

    github(
        &events,
        GitHubState::Connecting {
            code: "WDJB-MJHT".into(),
            url: "https://github.com/login/device".into(),
        },
        true,
        cx,
    );
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(
            window.find("github-code").label(),
            Some("Your code is WDJB-MJHT")
        );
        window.click("github-cancel", cx);
    })
    .unwrap();
    assert_eq!(github_commands(&commands), [GitHubCommand::Cancel]);

    github(&events, GitHubState::Connected(octocat()), true, cx);
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.find("github-account").visible());
        window.click("github-disconnect", cx);
        window.render_frame(cx);
        window.click("github-disconnect-yes", cx);
    })
    .unwrap();
    assert_eq!(github_commands(&commands), [GitHubCommand::Disconnect]);
}

#[gpui_kit::test]
fn without_github_sign_in_connect_shows_the_key_steps(cx: &mut TestAppContext) {
    for (width, height, scale) in [(640., 420., 100), (2560., 1440., 100), (1280., 820., 200)] {
        for mode in [ThemeMode::Dark, ThemeMode::Light] {
            let (window, _shell, commands, events) = open(cx, width, height);
            cx.update(|cx| {
                design::set_interface_scale(InterfaceScale::from_percent(scale), cx);
                Theme::change(mode, None, cx);
            });
            github(&events, GitHubState::NotConnected, false, cx);
            cx.update_window(window.into(), |_, window, cx| {
                nav::click_in_sidebar(window, "nav-connections", cx);
                window.render_frame(cx);
                reveal(window, "connection-action-github", cx);
                window.click("connection-action-github", cx);
                window.render_frame(cx);
                assert!(
                    window.try_find("github-use-key").is_none(),
                    "one way in, so no second button"
                );
                reveal(window, "github-connect", cx);
                window.click("github-connect", cx);
                window.render_frame(cx);
                reveal(window, "github-key", cx);
                assert!(window.find("github-key").visible());
                assert_eq!(window.find("github-use-key-connect").disabled(), Some(true));
                reveal(window, "github-key", cx);
                window.click("github-key", cx);
                window.input("  ghp_example  ", cx);
                window.render_frame(cx);
                reveal(window, "github-use-key-connect", cx);
                window.click("github-use-key-connect", cx);
            })
            .unwrap();
            assert_eq!(
                github_commands(&commands),
                [GitHubCommand::UseKey(
                    GitHubKey::new("ghp_example").expect("key")
                )]
            );
            github(&events, GitHubState::CheckingKey, false, cx);
            events
                .send_blocking(Event::GitHub(GitHubEvent::Notice(
                    "GitHub could not check the key. Paste it again to retry.".into(),
                )))
                .unwrap();
            github(&events, GitHubState::NotConnected, false, cx);
            cx.update_window(window.into(), |_, window, cx| {
                window.render_frame(cx);
                assert!(
                    window.try_find("github-key-steps").is_some(),
                    "a failed key check returns directly to the steps and input"
                );
                reveal(window, "github-use-key-connect", cx);
                assert_eq!(window.find("github-use-key-connect").disabled(), Some(true));
                reveal(window, "github-key", cx);
                window.click("github-key", cx);
                window.input("ghp_retry", cx);
                window.render_frame(cx);
                reveal(window, "github-use-key-connect", cx);
                window.click("github-use-key-connect", cx);
            })
            .unwrap();
            assert_eq!(
                github_commands(&commands),
                [GitHubCommand::UseKey(
                    GitHubKey::new("ghp_retry").expect("test key")
                )]
            );

            cx.update(|cx| design::set_interface_scale(InterfaceScale::default(), cx));
        }
    }
}

#[gpui_kit::test]
fn github_card_fits_minimum_wide_and_double_size(cx: &mut TestAppContext) {
    for (width, height, scale) in [(640., 420., 100), (2560., 1440., 100), (1280., 820., 200)] {
        let (window, _shell, _commands, events) = open(cx, width, height);
        cx.update(|cx| design::set_interface_scale(InterfaceScale::from_percent(scale), cx));
        github(
            &events,
            GitHubState::Connecting {
                code: "WDJB-MJHT".into(),
                url: "https://github.com/login/device".into(),
            },
            true,
            cx,
        );
        cx.update_window(window.into(), |_, window, cx| {
            nav::click_in_sidebar(window, "nav-connections", cx);
            window.render_frame(cx);
            reveal(window, "connection-action-github", cx);
            window.click("connection-action-github", cx);
            window.render_frame(cx);
            let at = format!("{width}x{height}@{scale}");
            let page = window.find("connections-page").bounds();
            let card = window.find("github-card").bounds();
            assert!(
                card.left() >= page.left() && card.right() <= page.right(),
                "{at}: card"
            );
            for id in ["github-status", "github-code", "github-cancel"] {
                let element = window.find(id).bounds();
                assert!(element.right() <= card.right(), "{at}: {id} overflows");
            }
            if width > 2000. {
                let cap = design::tokens(cx)
                    .layout
                    .reading_width
                    .to_pixels(window.rem_size());
                assert!(card.size.width <= cap, "{at}: the card stays readable");
            }
        })
        .unwrap();
        github(&events, GitHubState::Connected(octocat()), true, cx);
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            let at = format!("{width}x{height}@{scale}");
            let card = window.find("github-card").bounds();
            for id in ["github-account", "github-disconnect", "github-notice"] {
                let element = window.find(id).bounds();
                assert!(
                    element.left() >= card.left() && element.right() <= card.right(),
                    "{at}: {id} overflows"
                );
            }
        })
        .unwrap();
        cx.update(|cx| design::set_interface_scale(InterfaceScale::default(), cx));
    }
}

fn storage(
    events: &async_channel::Sender<Event>,
    event: sovra_core::storage::StorageEvent,
    cx: &mut TestAppContext,
) {
    events
        .send_blocking(Event::Storage(event))
        .expect("headless test fixture is available");
    settle(cx);
}

/// Fills the new-place form for Amazon S3 and presses "Check and link".
fn link_a_bucket(window: &mut Window, name: &str, cx: &mut App) {
    reveal(window, "storage-add", cx);
    window.click("storage-add", cx);
    reveal(window, "storage-service-amazon-s3", cx);
    window.click("storage-service-amazon-s3", cx);
    for (field, text) in [
        ("storage-field-name", name),
        ("storage-field-bucket", "family-photos"),
        ("storage-field-user", "AKIDEXAMPLE"),
        ("storage-field-secret", "s3cret"),
    ] {
        reveal(window, field, cx);
        window.click(field, cx);
        window.input(text, cx);
    }
}

/// Regression: the answer to a save whose form was cancelled closed whichever
/// storage form was open when it arrived, or showed its refusal there.
#[gpui_kit::test]
fn an_answer_to_a_cancelled_storage_save_leaves_the_next_form_alone(cx: &mut TestAppContext) {
    use sovra_core::storage::{StorageCommand, StorageEvent};

    let (window, shell, commands, events) = open(cx, 1200., 900.);
    cx.update_window(window.into(), |_, _, cx| {
        shell.update(cx, |shell, cx| shell.select_tab(NavTab::Connections, cx));
    })
    .expect("headless test fixture is available");
    storage(&events, StorageEvent::Places(Vec::new()), cx);
    cx.update_window(window.into(), |_, window, cx| {
        reveal(window, "connection-action-storage", cx);
        window.click("connection-action-storage", cx);
        link_a_bucket(window, "First", cx);
        reveal(window, "storage-save", cx);
        window.click("storage-save", cx);
    })
    .expect("headless test fixture is available");
    settle(cx);
    let mut first = None;
    while let Ok(command) = commands.try_recv() {
        if let Command::Storage(StorageCommand::Save { token, .. }) = command {
            first = Some(token);
        }
    }
    let first = first.expect("the first form's save was sent");

    // Cancel while it is being checked, then start a second place.
    cx.update_window(window.into(), |_, window, cx| {
        reveal(window, "storage-form-cancel", cx);
        window.click("storage-form-cancel", cx);
        link_a_bucket(window, "Second", cx);
    })
    .expect("headless test fixture is available");
    settle(cx);

    storage(
        &events,
        StorageEvent::SaveRefused {
            message: "The bucket was not found.".into(),
            token: first,
        },
        cx,
    );
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("storage-form").is_some());
        assert!(
            window.try_find("storage-form-error").is_none(),
            "another place's refusal is not this form's"
        );
    })
    .expect("headless test fixture is available");
    storage(
        &events,
        StorageEvent::Saved {
            id: "place-1".into(),
            name: "First".into(),
            token: first,
        },
        cx,
    );
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(
            window.try_find("storage-form").is_some(),
            "the second form keeps what was typed"
        );
        // The second form's own save still closes it.
        reveal(window, "storage-save", cx);
        window.click("storage-save", cx);
    })
    .expect("headless test fixture is available");
    settle(cx);
    let mut second = None;
    while let Ok(command) = commands.try_recv() {
        if let Command::Storage(StorageCommand::Save { token, place, .. }) = command {
            assert_eq!(place.name, "Second");
            second = Some(token);
        }
    }
    let second = second.expect("the second form's save was sent");
    assert_ne!(first, second);
    storage(
        &events,
        StorageEvent::Saved {
            id: "place-2".into(),
            name: "Second".into(),
            token: second,
        },
        cx,
    );
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("storage-form").is_none());
    })
    .expect("headless test fixture is available");
}

/// Scrolls the Allow card, as a person would in a short window, until `id` shows.
fn reveal_in_card(window: &mut Window, id: &'static str, cx: &mut App) {
    for _ in 0..60 {
        window.render_frame(cx);
        let bounds = window.find(id).bounds();
        let card = window.find("github-approvals").bounds();
        if window.find(id).visible()
            && bounds.top() >= card.top()
            && bounds.bottom() <= card.bottom()
        {
            return;
        }
        let delta = if bounds.top() < card.top() { 40. } else { -40. };
        window.scroll(
            "github-approvals",
            ScrollDelta::Pixels(point(px(0.), px(delta))),
            cx,
        );
    }
    panic!(
        "{id} must be reachable on the Allow card: target={:?}, card={:?}, visible={}",
        window.find(id).bounds(),
        window.find("github-approvals").bounds(),
        window.find(id).visible()
    );
}

/// Brings a bounded scroll area into the card by its hit target. Its complete
/// content can be taller than the outer card viewport by design.
fn reveal_scroll_area_in_card(window: &mut Window, id: &'static str, cx: &mut App) {
    for _ in 0..60 {
        window.render_frame(cx);
        let target = window.find(id);
        let bounds = target.bounds();
        let card = window.find("github-approvals").bounds();
        let center = bounds.center().y;
        if target.visible() && center >= card.top() && center <= card.bottom() {
            return;
        }
        let delta = if center < card.top() { 40. } else { -40. };
        window.scroll(
            "github-approvals",
            ScrollDelta::Pixels(point(px(0.), px(delta))),
            cx,
        );
    }
    panic!("{id} scroll area must be reachable on the Allow card");
}

/// A GitHub change that matters shows an Allow card on whatever page is open,
/// its buttons stay on screen in the smallest window at the largest text, and
/// only the person's own click answers it.
#[gpui_kit::test]
fn github_allow_card_answers_only_on_the_persons_click(cx: &mut TestAppContext) {
    use sovra_core::github::{GitHubRequest, RepoName, approval_for};
    let card = |id: u64| {
        approval_for(
            id,
            &GitHubRequest::WriteFile {
                repo: RepoName::parse("octocat/hello").expect("repo"),
                path: "README.md".into(),
                branch: Some("fix-typo".into()),
                content: (1..=30)
                    .map(|n| format!("Line {n} of the new text."))
                    .collect::<Vec<_>>()
                    .join("\n"),
                message: "Fix the typo".into(),
            },
        )
        .expect("changing a file asks first")
    };
    for (width, height, scale) in [(640., 420., 200), (2560., 1440., 100), (1280., 820., 100)] {
        for mode in [ThemeMode::Dark, ThemeMode::Light] {
            let (window, _shell, commands, events) = open(cx, width, height);
            cx.update(|cx| {
                design::set_interface_scale(InterfaceScale::from_percent(scale), cx);
                Theme::change(mode, None, cx);
            });
            github(&events, GitHubState::Connected(octocat()), true, cx);
            events
                .send_blocking(Event::GitHub(GitHubEvent::ApprovalAsked(card(7))))
                .expect("card");
            settle(cx);
            cx.update_window(window.into(), |_, window, cx| {
                window.render_frame(cx);
                let page = window.viewport_size();
                assert_eq!(
                    window.find("github-approval-action").label(),
                    Some("Sovra would like to: Change the file README.md")
                );
                // The complete proposal is part of the card even in a short
                // window; the bounded inner review area keeps its controls usable.
                assert!(window.try_find("github-approval-details").is_some());
                reveal_scroll_area_in_card(window, "github-approval-proposed-file", cx);
                let proposal = window.find("github-approval-proposed-file");
                assert!(proposal.visible(), "proposal at {width}x{height} {scale}%");
                window.scroll(
                    "github-approval-proposed-file",
                    ScrollDelta::Pixels(point(px(0.), px(-120.))),
                    cx,
                );
                assert!(
                    proposal
                        .label()
                        .unwrap_or("")
                        .contains("Line 30 of the new text."),
                    "complete proposal at {width}x{height} {scale}%"
                );
                for id in [
                    "github-approval-allow",
                    "github-approval-deny",
                    "github-approval-look",
                ] {
                    reveal_in_card(window, id, cx);
                    let button = window.find(id).bounds();
                    assert!(window.find(id).visible(), "{id} {width}x{height}");
                    assert!(
                        button.bottom() <= page.height && button.right() <= page.width,
                        "{id} must stay on screen at {width}x{height} {scale}%"
                    );
                }
                window.click("github-approval-deny", cx);
            })
            .unwrap();
            assert_eq!(
                github_commands(&commands),
                [GitHubCommand::Answer {
                    id: 7,
                    allow: false
                }]
            );
            events
                .send_blocking(Event::GitHub(GitHubEvent::ApprovalEnded { id: 7 }))
                .expect("ended");
            events
                .send_blocking(Event::GitHub(GitHubEvent::ApprovalAsked(card(8))))
                .expect("card");
            settle(cx);
            cx.update_window(window.into(), |_, window, cx| {
                // The card follows the person to another page.
                nav::click_in_sidebar(window, "nav-connections", cx);
                window.render_frame(cx);
                assert!(window.find("github-approval").visible());
                reveal_in_card(window, "github-approval-allow", cx);
                window.click("github-approval-allow", cx);
            })
            .unwrap();
            assert_eq!(
                github_commands(&commands),
                [GitHubCommand::Answer { id: 8, allow: true }]
            );
            events
                .send_blocking(Event::GitHub(GitHubEvent::ApprovalEnded { id: 8 }))
                .expect("ended");
            settle(cx);
            cx.update_window(window.into(), |_, window, cx| {
                window.render_frame(cx);
                assert!(window.try_find("github-approval").is_none());
            })
            .unwrap();
        }
    }
}

fn notebooklm(
    events: &async_channel::Sender<Event>,
    state: sovra_core::notebooklm::NotebookLmState,
    cx: &mut TestAppContext,
) {
    events
        .send_blocking(Event::NotebookLm(
            sovra_core::notebooklm::NotebookLmEvent::Changed(state),
        ))
        .expect("headless test fixture is available");
    settle(cx);
}

fn notebooklm_commands(
    commands: &async_channel::Receiver<Command>,
) -> Vec<sovra_core::notebooklm::NotebookLmCommand> {
    std::iter::from_fn(|| commands.try_recv().ok())
        .filter_map(|command| match command {
            Command::NotebookLm(command) => Some(command),
            _ => None,
        })
        .collect()
}

fn notebooklm_account(
    mode: sovra_core::notebooklm::NotebookLmMode,
    location: sovra_core::notebooklm::NotebookLmLocation,
    read_only: bool,
    paused: bool,
) -> sovra_core::notebooklm::NotebookLmAccount {
    sovra_core::notebooklm::NotebookLmAccount {
        email: "researcher@example.com".into(),
        name: "Maya Patel".into(),
        mode,
        project_id: "my-notebook-123".into(),
        location,
        read_only,
        include_drive: mode == sovra_core::notebooklm::NotebookLmMode::Enterprise,
        paused,
        via_google: false,
    }
}

#[gpui_kit::test]
fn notebooklm_card_setup_modes_pause_and_recovery(cx: &mut TestAppContext) {
    use sovra_core::notebooklm::{
        ACCOUNT_NOT_INITIALIZED_MESSAGE, NotebookLmCommand, NotebookLmEvent, NotebookLmLocation,
        NotebookLmMode, NotebookLmState, WORKSPACE_UNSUPPORTED_MESSAGE,
    };

    let (window, _shell, commands, events) = open(cx, 1280., 960.);
    notebooklm(&events, NotebookLmState::NotConnected, cx);

    cx.update_window(window.into(), |_, window, cx| {
        nav::click_in_sidebar(window, "nav-connections", cx);
        window.render_frame(cx);
        reveal(window, "connection-action-notebooklm", cx);
        window.click("connection-action-notebooklm", cx);
        window.render_frame(cx);

        assert!(window.find("notebooklm-card").visible());
        assert_eq!(
            window.find("notebooklm-status").label(),
            Some("Not connected")
        );
        // Client form is collapsed on first view.
        assert!(window.try_find("notebooklm-client-id").is_none());
        // Location selector only shows in Enterprise mode.
        assert!(window.try_find("notebooklm-location-group").is_none());

        reveal(window, "notebooklm-mode-enterprise", cx);
        window.click("notebooklm-mode-enterprise", cx);
        window.render_frame(cx);
        assert!(window.find("notebooklm-location-group").visible());
        reveal(window, "notebooklm-location-eu", cx);
        window.click("notebooklm-location-eu", cx);
        reveal(window, "notebooklm-include-drive", cx);
        window.click("notebooklm-include-drive", cx);
        reveal(window, "notebooklm-read-only", cx);
        window.click("notebooklm-read-only", cx);

        reveal(window, "notebooklm-project-id", cx);
        window.click("notebooklm-project-id", cx);
        window.input("123456789012", cx);
        reveal(window, "notebooklm-connect", cx);
        window.click("notebooklm-connect", cx);
    })
    .unwrap();
    settle(cx);

    let sent = notebooklm_commands(&commands);
    assert!(sent.iter().any(|cmd| matches!(
        cmd,
        NotebookLmCommand::SaveSettings(s)
            if s.mode == NotebookLmMode::Enterprise
                && s.location == NotebookLmLocation::Eu
                && s.include_drive
                && s.read_only
                && s.project_id == "123456789012"
    )));
    assert!(
        sent.contains(&NotebookLmCommand::Connect),
        "Connect should be sent after valid settings"
    );

    // Recovery: WORKSPACE_ACCOUNT_NOT_SUPPORTED notice offers switching to Enterprise.
    events
        .send_blocking(Event::NotebookLm(NotebookLmEvent::Notice(
            WORKSPACE_UNSUPPORTED_MESSAGE.into(),
        )))
        .unwrap();
    settle(cx);
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.find("notebooklm-switch-enterprise").visible());
    })
    .unwrap();

    // Recovery: Account not found offers opening notebooklm.google.com.
    events
        .send_blocking(Event::NotebookLm(NotebookLmEvent::Notice(
            ACCOUNT_NOT_INITIALIZED_MESSAGE.into(),
        )))
        .unwrap();
    settle(cx);
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.find("notebooklm-open-webapp-recovery").visible());
    })
    .unwrap();

    // Connected Enterprise read-only state + Pause/Resume toggle.
    notebooklm(
        &events,
        NotebookLmState::Connected(notebooklm_account(
            NotebookLmMode::Enterprise,
            NotebookLmLocation::Us,
            true,
            false,
        )),
        cx,
    );
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(window.find("notebooklm-status").label(), Some("Connected"));
        assert!(window.find("notebooklm-readonly-badge").visible());
        assert_eq!(
            window.find("notebooklm-mode-pill").label(),
            Some("Enterprise (Business)")
        );
        assert_eq!(
            window.find("notebooklm-location-pill").label(),
            Some("United States (us)")
        );
        reveal(window, "notebooklm-pause-toggle", cx);
        window.click("notebooklm-pause-toggle", cx);
    })
    .unwrap();
    settle(cx);
    assert!(notebooklm_commands(&commands).contains(&NotebookLmCommand::SetPaused(true)));

    notebooklm(
        &events,
        NotebookLmState::Connected(notebooklm_account(
            NotebookLmMode::Enterprise,
            NotebookLmLocation::Us,
            true,
            true,
        )),
        cx,
    );
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(window.find("notebooklm-status").label(), Some("Paused"));
        reveal(window, "notebooklm-pause-toggle", cx);
        window.click("notebooklm-pause-toggle", cx);
    })
    .unwrap();
    settle(cx);
    assert!(notebooklm_commands(&commands).contains(&NotebookLmCommand::SetPaused(false)));
}

#[gpui_kit::test]
fn notebooklm_card_fits_minimum_wide_and_double_size_and_themes(cx: &mut TestAppContext) {
    use sovra_core::notebooklm::{NotebookLmLocation, NotebookLmMode, NotebookLmState};

    for (width, height, scale) in [(640., 420., 200), (1280., 800., 100), (2560., 1440., 100)] {
        for mode in [ThemeMode::Dark, ThemeMode::Light] {
            let (window, _shell, _commands, events) = open(cx, width, height);
            cx.update(|cx| {
                design::set_interface_scale(InterfaceScale::from_percent(scale), cx);
                Theme::change(mode, None, cx);
            });
            notebooklm(&events, NotebookLmState::NotConnected, cx);
            cx.update_window(window.into(), |_, window, cx| {
                nav::click_in_sidebar(window, "nav-connections", cx);
                window.render_frame(cx);
                reveal(window, "connection-action-notebooklm", cx);
                window.click("connection-action-notebooklm", cx);
                window.render_frame(cx);
                let at = format!("{width}x{height}@{scale}% {mode:?}");
                let page = window.find("connections-page").bounds();
                let card = window.find("notebooklm-card").bounds();
                assert!(
                    card.left() >= page.left() && card.right() <= page.right(),
                    "{at}: card overflows page"
                );
                for id in [
                    "notebooklm-status",
                    "notebooklm-mode-personal",
                    "notebooklm-mode-enterprise",
                    "notebooklm-project-id",
                    "notebooklm-connect",
                ] {
                    reveal(window, id, cx);
                    let element = window.find(id).bounds();
                    assert!(element.right() <= card.right(), "{at}: {id} overflows card");
                }
            })
            .unwrap();
            notebooklm(
                &events,
                NotebookLmState::Connected(notebooklm_account(
                    NotebookLmMode::Enterprise,
                    NotebookLmLocation::Eu,
                    false,
                    false,
                )),
                cx,
            );
            cx.update_window(window.into(), |_, window, cx| {
                window.render_frame(cx);
                let at = format!("{width}x{height}@{scale}% {mode:?}");
                let card = window.find("notebooklm-card").bounds();
                for id in [
                    "notebooklm-account",
                    "notebooklm-pause-toggle",
                    "notebooklm-disconnect",
                ] {
                    reveal(window, id, cx);
                    let element = window.find(id).bounds();
                    assert!(
                        element.left() >= card.left() && element.right() <= card.right(),
                        "{at}: {id} overflows card"
                    );
                }
            })
            .unwrap();
            cx.update(|cx| design::set_interface_scale(InterfaceScale::default(), cx));
        }
    }
}

#[gpui_kit::test]
fn notebooklm_allow_card_answers_only_on_persons_click(cx: &mut TestAppContext) {
    use sovra_core::notebooklm::{
        NotebookLmCommand, NotebookLmEvent, NotebookLmLocation, NotebookLmMode, NotebookLmRequest,
        NotebookLmState, approval_for,
    };

    let approval = approval_for(
        42,
        &NotebookLmRequest::BatchDeleteNotebooks {
            notebook_ids: vec!["nb-123".into()],
        },
    )
    .expect("deleting a notebook asks first");

    let (window, _shell, commands, events) = open(cx, 640., 420.);
    cx.update(|cx| design::set_interface_scale(InterfaceScale::from_percent(200), cx));
    notebooklm(
        &events,
        NotebookLmState::Connected(notebooklm_account(
            NotebookLmMode::Enterprise,
            NotebookLmLocation::Global,
            false,
            false,
        )),
        cx,
    );
    events
        .send_blocking(Event::NotebookLm(NotebookLmEvent::ApprovalAsked(approval)))
        .expect("card");
    settle(cx);

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        let page = window.viewport_size();
        assert_eq!(
            window.find("notebooklm-approval-action").label(),
            Some("Sovra would like to: Delete notebook nb-123")
        );
        for id in [
            "notebooklm-approval-allow",
            "notebooklm-approval-deny",
            "notebooklm-approval-look",
        ] {
            let mut found = false;
            for _ in 0..40 {
                window.render_frame(cx);
                let bounds = window.find(id).bounds();
                let card = window.find("notebooklm-approvals").bounds();
                if window.find(id).visible()
                    && bounds.top() >= card.top()
                    && bounds.bottom() <= card.bottom()
                {
                    found = true;
                    break;
                }
                let delta = if bounds.top() < card.top() { 40. } else { -40. };
                window.scroll(
                    "notebooklm-approvals",
                    ScrollDelta::Pixels(point(px(0.), px(delta))),
                    cx,
                );
            }
            assert!(found, "{id} must be reachable in 640x420@200%");
            let bounds = window.find(id).bounds();
            assert!(
                bounds.bottom() <= page.height && bounds.right() <= page.width,
                "{id} must stay on screen"
            );
        }
        window.click("notebooklm-approval-deny", cx);
    })
    .unwrap();
    assert_eq!(
        notebooklm_commands(&commands),
        [NotebookLmCommand::Answer {
            id: 42,
            allow: false
        }]
    );
    events
        .send_blocking(Event::NotebookLm(NotebookLmEvent::ApprovalEnded { id: 42 }))
        .unwrap();
    settle(cx);
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("notebooklm-approval").is_none());
    })
    .unwrap();
    cx.update(|cx| design::set_interface_scale(InterfaceScale::default(), cx));
}
