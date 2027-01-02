//! The Connections tab: the real shell, the real catalogue, both themes.

use crate::nav;

use std::collections::BTreeMap;

use gpui_kit::component::{Root, Theme, ThemeMode};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AppContext as _, TestAppContext, px, size};
use sovra_core::NavTab;
use sovra_core::connection_catalogue::{
    UPCOMING, UpcomingCopy, first_screen_asks_for_secret, whatsapp_phase,
};
use sovra_core::connections::{ConnectionEvent, LinkedDevice, TelegramStatus, WhatsAppStatus};
use sovra_core::google::{GoogleAccount, GoogleEvent, GoogleState};
use sovra_core::mcp::McpService;
use sovra_core::models::{CatalogState, ModelConnection};
use sovra_core::{CatalogueKind, CatalogueSources, Event, LinkPhase, Timestamp, catalogue_from};

fn settle(cx: &mut TestAppContext) {
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(16));
    cx.run_until_parked();
}

fn fresh_sources<'a>(
    connections: &'a [ModelConnection],
    catalogs: &'a BTreeMap<String, CatalogState>,
    whatsapp: &'a WhatsAppStatus,
    telegram: &'a TelegramStatus,
    google: &'a GoogleState,
    services: &'a [McpService],
    probed: &'a BTreeMap<CatalogueKind, LinkPhase>,
) -> CatalogueSources<'a> {
    CatalogueSources {
        connections,
        catalogs,
        whatsapp,
        telegram,
        google,
        github: &sovra_core::github::GitHubState::NotConnected,
        microsoft: &sovra_core::microsoft::MicrosoftState::NotConnected,
        notebooklm: &sovra_core::notebooklm::NotebookLmState::NotConnected,
        storage: &NO_STORAGE,
        services,
        probed,
    }
}

static NO_STORAGE: sovra_core::storage::StorageBook = sovra_core::storage::StorageBook {
    loaded: false,
    places: Vec::new(),
    status: BTreeMap::new(),
    browsing: None,
    refused: None,
    saved: None,
    answered: None,
    notice: None,
};

#[gpui_kit::test]
fn connections_lists_every_shipped_kind_and_settings_does_not(cx: &mut TestAppContext) {
    let (client, _commands, events) = sovra_runtime::Client::loopback();
    cx.update(|cx| sovra_ui::init(client, cx));
    let window = cx.open_window(size(px(1100.), px(2400.)), |window, cx| {
        let shell = cx.new(|cx| sovra_ui::Shell::new(0, window, cx));
        Root::new(shell, window, cx)
    });
    events
        .send_blocking(Event::Google(GoogleEvent::Changed(
            GoogleState::NotConnected,
        )))
        .expect("loopback accepts the scripted sign-in state");
    events
        .send_blocking(Event::GitHub(sovra_core::github::GitHubEvent::Changed {
            state: sovra_core::github::GitHubState::NotConnected,
            device_sign_in: true,
        }))
        .expect("loopback accepts the scripted GitHub state");
    events
        .send_blocking(Event::Microsoft(
            sovra_core::microsoft::MicrosoftEvent::Changed(
                sovra_core::microsoft::MicrosoftState::NotConnected,
            ),
        ))
        .expect("Microsoft state");
    events
        .send_blocking(Event::NotebookLm(
            sovra_core::notebooklm::NotebookLmEvent::Changed(
                sovra_core::notebooklm::NotebookLmState::NotConnected,
            ),
        ))
        .expect("NotebookLM state");
    settle(cx);

    let connections = Vec::new();
    let catalogs = BTreeMap::new();
    let whatsapp = WhatsAppStatus::Disconnected;
    let telegram = TelegramStatus::Disconnected;
    let google = GoogleState::NotConnected;
    let services = Vec::new();
    let probed = BTreeMap::new();
    let expected = catalogue_from(&fresh_sources(
        &connections,
        &catalogs,
        &whatsapp,
        &telegram,
        &google,
        &services,
        &probed,
    ));
    let secret_words = expected.first_screen_copy();
    assert!(
        !first_screen_asks_for_secret(&secret_words),
        "catalogue copy asks for a secret"
    );

    let mut seen = Vec::new();
    cx.update_window(window.into(), |_, window, cx| {
        for mode in [ThemeMode::Dark, ThemeMode::Light] {
            Theme::change(mode, Some(window), cx);
            window.render_frame(cx);
            nav::click_in_sidebar(window, "nav-connections", cx);
            window.render_frame(cx);
            assert!(window.find("connections-page").visible());
            assert!(window.find("connections-refresh").visible());
            let mut labels = Vec::new();
            for card in expected.cards() {
                let slug = card.kind.slug();
                let title = window.find(format!("connection-title-{slug}"));
                let sentence = window.find(format!("connection-sentence-{slug}"));
                let status = window.find(format!("connection-status-{slug}"));
                let action = window.find(format!("connection-action-{slug}"));
                assert!(title.visible(), "{slug} title");
                assert!(sentence.visible(), "{slug} sentence");
                assert!(status.visible(), "{slug} status");
                assert!(action.visible(), "{slug} action");
                assert_eq!(title.label(), Some(card.title), "{slug}");
                assert_eq!(sentence.label(), Some(card.sentence), "{slug}");
                assert_eq!(status.label(), Some(card.phase.label()), "{slug}");
                assert_eq!(action.label(), Some(card.action), "{slug}");
                labels.push((card.title, card.sentence, card.phase.label(), card.action));
            }
            for copy in &UPCOMING {
                let slug = copy.slug;
                let group = window.find(format!("connections-group-{}", copy.group.slug()));
                assert!(group.visible(), "{slug} section");
                let title = window.find(format!("connection-title-{slug}"));
                assert!(title.visible(), "{slug} title");
                assert_eq!(title.label(), Some(copy.title), "{slug}");
                assert_eq!(
                    window.find(format!("connection-sentence-{slug}")).label(),
                    Some(copy.sentence),
                    "{slug}"
                );
                assert_eq!(
                    window.find(format!("connection-status-{slug}")).label(),
                    Some(UpcomingCopy::STATUS),
                    "{slug}"
                );
                assert_eq!(
                    window.find(format!("connection-action-{slug}")).label(),
                    Some(UpcomingCopy::STATUS),
                    "{slug}"
                );
                labels.push((
                    copy.title,
                    copy.sentence,
                    UpcomingCopy::STATUS,
                    UpcomingCopy::STATUS,
                ));
            }
            for id in [
                "connection-key",
                "telegram-token-input",
                "google-client-id",
                "notebooklm-client-id",
                "notebooklm-project-id",
                "mcp-service-address",
                "connection-url",
            ] {
                assert!(
                    window.try_find(id).is_none(),
                    "{id} is not on the first screen"
                );
            }
            seen.push(labels);
        }
        assert_eq!(seen[0], seen[1], "both themes show the same catalogue");

        // A planned link is greyed out: clicking it opens nothing.
        for copy in &UPCOMING {
            window.click(format!("connection-action-{}", copy.slug), cx);
            window.render_frame(cx);
            assert!(
                window.try_find("connections-back").is_none(),
                "{}",
                copy.slug
            );
            assert!(
                window.find("connections-refresh").visible(),
                "{}",
                copy.slug
            );
        }

        window.click("connection-action-whatsapp", cx);
        window.render_frame(cx);
        assert_eq!(
            window.find("whatsapp-connect-btn").label(),
            Some("Connect WhatsApp")
        );
        window.click("connections-back", cx);
        window.render_frame(cx);
        assert!(window.find("connection-card-whatsapp").visible());
    })
    .unwrap();

    let linked = WhatsAppStatus::Connected {
        device: LinkedDevice {
            phone_display: "+1 555-0142".into(),
            device_jid: "15550142:1@s.whatsapp.net".into(),
            companion_name: "Sovra".into(),
            linked_at: Timestamp(10_000),
        },
        online: true,
    };
    events
        .send_blocking(Event::Connections(ConnectionEvent::StatusChanged(
            linked.clone(),
        )))
        .expect("loopback accepts the scripted WhatsApp status");
    settle(cx);
    let after = catalogue_from(&fresh_sources(
        &connections,
        &catalogs,
        &linked,
        &telegram,
        &google,
        &services,
        &probed,
    ));
    assert_eq!(whatsapp_phase(&linked), LinkPhase::Linked);
    assert_eq!(
        after.card(CatalogueKind::Telegram).phase,
        LinkPhase::NotLinked
    );

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(
            window.find("connection-status-whatsapp").label(),
            Some(after.card(CatalogueKind::WhatsApp).phase.label())
        );
        assert_eq!(
            window.find("connection-status-telegram").label(),
            Some(after.card(CatalogueKind::Telegram).phase.label())
        );
        nav::click_in_sidebar(window, "nav-settings", cx);
        window.render_frame(cx);
        assert!(window.find("sovra-settings-view").visible());
        assert!(window.find("settings-appearance").visible());
        assert!(window.find("settings-open-connections").visible());
        for id in [
            "settings-ai",
            "connection-key",
            "telegram-token-input",
            "google-client-id",
            "google-connect",
            "mcp-service-address",
            "connection-url",
            "whatsapp-connect-btn",
        ] {
            assert!(
                window.try_find(id).is_none(),
                "{id} is not edited from Settings"
            );
        }
    })
    .unwrap();
}

fn linked_whatsapp() -> WhatsAppStatus {
    WhatsAppStatus::Connected {
        device: LinkedDevice {
            phone_display: "+1 555-0142".into(),
            device_jid: "15550142:1@s.whatsapp.net".into(),
            companion_name: "Sovra".into(),
            linked_at: Timestamp(10_000),
        },
        online: true,
    }
}

fn connections_mark(window: &gpui_kit::Window) -> Option<String> {
    window
        .try_find(("nav-context-badge", NavTab::Connections as usize))
        .and_then(|item| item.label().map(str::to_owned))
}

#[gpui_kit::test]
fn connections_nav_counts_every_linked_kind(cx: &mut TestAppContext) {
    let (client, _commands, events) = sovra_runtime::Client::loopback();
    cx.update(|cx| sovra_ui::init(client, cx));
    let window = cx.open_window(size(px(1100.), px(2400.)), |window, cx| {
        let shell = cx.new(|cx| sovra_ui::Shell::new(0, window, cx));
        Root::new(shell, window, cx)
    });
    events
        .send_blocking(Event::Google(GoogleEvent::Changed(
            GoogleState::NotConnected,
        )))
        .expect("loopback accepts the scripted sign-in state");
    events
        .send_blocking(Event::GitHub(sovra_core::github::GitHubEvent::Changed {
            state: sovra_core::github::GitHubState::NotConnected,
            device_sign_in: true,
        }))
        .expect("loopback accepts the scripted GitHub state");
    events
        .send_blocking(Event::Microsoft(
            sovra_core::microsoft::MicrosoftEvent::Changed(
                sovra_core::microsoft::MicrosoftState::NotConnected,
            ),
        ))
        .expect("loopback accepts the scripted Microsoft state");
    events
        .send_blocking(Event::NotebookLm(
            sovra_core::notebooklm::NotebookLmEvent::Changed(
                sovra_core::notebooklm::NotebookLmState::NotConnected,
            ),
        ))
        .expect("loopback accepts the scripted NotebookLM state");
    events
        .send_blocking(Event::Connections(ConnectionEvent::StatusChanged(
            linked_whatsapp(),
        )))
        .expect("loopback accepts the scripted WhatsApp status");
    settle(cx);

    cx.update_window(window.into(), |_, window, cx| {
        nav::click_in_sidebar(window, "nav-connections", cx);
        window.render_frame(cx);
        for mode in [ThemeMode::Dark, ThemeMode::Light] {
            Theme::change(mode, Some(window), cx);
            window.render_frame(cx);
            let summary = connections_mark(window).expect("one link still shows a mark");
            assert_eq!(summary, "1");
            assert_eq!(
                window.find("connection-status-whatsapp").label(),
                Some("Linked")
            );
            for kind in CatalogueKind::ALL {
                if kind == CatalogueKind::WhatsApp {
                    continue;
                }
                let slug = kind.slug();
                assert_eq!(
                    window.find(format!("connection-status-{slug}")).label(),
                    Some("Not linked"),
                    "{slug}"
                );
            }
        }
        window.click("connection-action-whatsapp", cx);
        window.render_frame(cx);
        assert!(window.find("whatsapp-disconnect-top").visible());
        window.click("connections-back", cx);
        window.render_frame(cx);
        assert!(window.find("connection-card-whatsapp").visible());
    })
    .unwrap();

    events
        .send_blocking(Event::Google(GoogleEvent::Changed(GoogleState::Connected(
            GoogleAccount::default(),
        ))))
        .expect("loopback accepts the scripted Google account");
    settle(cx);

    cx.update_window(window.into(), |_, window, cx| {
        for mode in [ThemeMode::Dark, ThemeMode::Light] {
            Theme::change(mode, Some(window), cx);
            window.render_frame(cx);
            assert!(window.find("connections-page").visible());
            assert!(
                window.try_find("settings-connections").is_none(),
                "the catalogue stays up while several kinds are linked"
            );
            let summary = connections_mark(window).expect("linked kinds show a mark");
            assert_eq!(summary, "2");
            for kind in CatalogueKind::ALL {
                let slug = kind.slug();
                assert!(
                    window.find(format!("connection-card-{slug}")).visible(),
                    "{slug}"
                );
                let expected = match kind {
                    CatalogueKind::WhatsApp | CatalogueKind::Google => "Linked",
                    _ => "Not linked",
                };
                assert_eq!(
                    window.find(format!("connection-status-{slug}")).label(),
                    Some(expected),
                    "{slug}"
                );
            }
            for id in [
                "connection-key",
                "telegram-token-input",
                "google-client-id",
                "notebooklm-client-id",
                "notebooklm-project-id",
                "mcp-service-address",
                "connection-url",
            ] {
                assert!(
                    window.try_find(id).is_none(),
                    "{id} is not on the first screen"
                );
            }
        }
    })
    .unwrap();

    events
        .send_blocking(Event::Connections(ConnectionEvent::StatusChanged(
            WhatsAppStatus::Disconnected,
        )))
        .expect("loopback accepts a cleared WhatsApp status");
    events
        .send_blocking(Event::Google(GoogleEvent::Changed(
            GoogleState::NotConnected,
        )))
        .expect("loopback accepts a cleared Google status");
    settle(cx);

    cx.update_window(window.into(), |_, window, cx| {
        for mode in [ThemeMode::Dark, ThemeMode::Light] {
            Theme::change(mode, Some(window), cx);
            window.render_frame(cx);
            assert_eq!(connections_mark(window), None);
            assert_eq!(
                window.find("connection-status-whatsapp").label(),
                Some("Not linked")
            );
            assert_eq!(
                window.find("connection-status-google").label(),
                Some("Not linked")
            );
        }
        window.click("connection-action-whatsapp", cx);
        window.render_frame(cx);
        assert_eq!(
            window.find("whatsapp-connect-btn").label(),
            Some("Connect WhatsApp")
        );
        window.click("connections-back", cx);
        window.render_frame(cx);
        assert!(window.find("connection-card-whatsapp").visible());
    })
    .unwrap();
}

/// `/connections gmail` opens Connections already searching, the page shows only
/// the card that does the job, and a word nothing matches offers the way out.
#[gpui_kit::test]
fn connections_search_finds_a_link_by_everyday_words(cx: &mut TestAppContext) {
    let (client, _commands, _events) = sovra_runtime::Client::loopback();
    cx.update(|cx| sovra_ui::init(client, cx));
    let mut shell = None;
    let window = cx.open_window(size(px(1100.), px(2400.)), |window, cx| {
        let view = cx.new(|cx| sovra_ui::Shell::new(0, window, cx));
        shell = Some(view.clone());
        Root::new(view, window, cx)
    });
    let shell = shell.expect("shell");
    settle(cx);
    cx.update_window(window.into(), |_, window, cx| {
        for mode in [ThemeMode::Dark, ThemeMode::Light] {
            Theme::change(mode, Some(window), cx);
            shell.update(cx, |shell, cx| {
                shell.fill_composer_draft("/connections gmail", window, cx);
                shell.submit_composer(window, cx);
            });
            window.render_frame(cx);
            assert!(window.find("connections-page").visible(), "{mode:?}");
            assert!(window.find("connection-search").visible());
            assert!(window.find("connection-card-google").visible());
            for hidden in ["github", "microsoft", "whatsapp", "storage", "online-ai"] {
                assert!(
                    window
                        .try_find(format!("connection-card-{hidden}"))
                        .is_none(),
                    "{hidden} is hidden while searching for gmail"
                );
            }
            assert!(window.try_find("connections-group-chat").is_none());

            // An app is looked for by its own name, and not by what Sovra uses to reach it.
            shell.update(cx, |shell, cx| {
                shell.fill_composer_draft("/connections notion", window, cx);
                shell.submit_composer(window, cx);
            });
            window.render_frame(cx);
            assert!(window.find("connection-card-web-address").visible());
            assert_eq!(
                window.find("connection-match-web-address").label(),
                Some("You can connect Notion here")
            );
            assert!(window.try_find("connection-card-google").is_none());
            window.click("connection-action-web-address", cx);
            window.render_frame(cx);
            assert!(window.find("mcp-known-apps-list").visible());

            shell.update(cx, |shell, cx| {
                shell.fill_composer_draft("/connections zebra", window, cx);
                shell.submit_composer(window, cx);
            });
            window.render_frame(cx);
            assert!(window.find("connections-no-match").visible());
            assert_eq!(
                window.find("connections-no-match-title").label(),
                Some("Nothing here matches “zebra”")
            );
            assert!(window.find("connections-no-match-add-tool").visible());
            window.click("connections-no-match-clear", cx);
            window.render_frame(cx);
            assert!(window.try_find("connections-no-match").is_none());
            for kind in CatalogueKind::ALL {
                assert!(
                    window
                        .find(format!("connection-card-{}", kind.slug()))
                        .visible(),
                    "{kind:?} is back after Show everything"
                );
            }
        }
    })
    .expect("window");
}

fn reveal(
    window: &mut gpui_kit::Window,
    id: impl Into<gpui_kit::ElementId>,
    cx: &mut gpui_kit::App,
) {
    let id = id.into();
    for _ in 0..80 {
        window.render_frame(cx);
        let pane = window.find("connections-scroll").bounds();
        let item = window.find(id.clone()).bounds();
        if item.top() >= pane.top() && item.bottom() <= pane.bottom() {
            return;
        }
        let delta = if item.top() < pane.top() {
            pane.top() - item.top()
        } else {
            pane.bottom() - item.bottom()
        };
        window.scroll(
            "connections-scroll",
            gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), delta)),
            cx,
        );
    }
    panic!("{id:?} must be reachable");
}

#[gpui_kit::test]
fn phone_install_moves_into_chat_and_ignores_an_old_lookup(cx: &mut TestAppContext) {
    use sovra_core::{
        Command,
        phone_install::{
            InstallChannel, PhoneDownload, PhoneInstallCommand, PhoneInstallEvent,
            PhoneInstallResult, PhonePlatform,
        },
    };

    let (client, commands, events) = sovra_runtime::Client::loopback();
    cx.update(|cx| sovra_ui::init(client, cx));
    let window = cx.open_window(size(px(1280.), px(820.)), |window, cx| {
        let shell = cx.new(|cx| sovra_ui::Shell::new(0, window, cx));
        Root::new(shell, window, cx)
    });
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        nav::click_in_sidebar(window, "nav-connections", cx);
        window.render_frame(cx);
        for id in ["install-android", "install-iphone"] {
            reveal(window, id, cx);
            let option = window.find(id);
            assert!(option.visible());
            assert!(option.label().unwrap().contains("Untested on a phone"));
        }
        reveal(window, "install-android", cx);
        window.click("install-android", cx);
    })
    .unwrap();
    settle(cx);
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.find("phone-install-untested").visible());
        assert!(
            window
                .find("phone-install-status")
                .label()
                .unwrap()
                .starts_with("Looking")
        );
    })
    .unwrap();
    let request = std::iter::from_fn(|| commands.try_recv().ok())
        .find_map(|command| match command {
            Command::PhoneInstall(PhoneInstallCommand::Check {
                platform: PhonePlatform::Android,
                request,
            }) => Some(request),
            _ => None,
        })
        .expect("the Connections button checks Android releases");
    for (request, result) in [
        (
            request,
            PhoneInstallResult::Ready {
                download: PhoneDownload {
                    url: "https://play.google.com/store/apps/details?id=ai.sovra.remote".into(),
                    channel: InstallChannel::GooglePlay,
                },
                qr: vec![vec![true]],
            },
        ),
        (request.wrapping_sub(1), PhoneInstallResult::Unpublished),
    ] {
        events
            .send_blocking(Event::PhoneInstall(Box::new(PhoneInstallEvent {
                request,
                result,
            })))
            .unwrap();
    }
    settle(cx);
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(
            window
                .find("phone-install-status")
                .label()
                .unwrap()
                .contains("Google Play")
        );
        assert!(window.find("phone-install-qr").visible());
        assert!(window.find("phone-install-copy").visible());
        window.click("phone-install-close", cx);
        window.render_frame(cx);
        assert!(window.try_find("phone-install-status").is_none());
        assert!(window.find("chat-composer-input").visible());
    })
    .unwrap();
}

#[gpui_kit::test]
fn connections_responsive_layout_orders_sections_and_caps_reading_column(cx: &mut TestAppContext) {
    use sovra_core::models::InterfaceScale;

    for mode in [ThemeMode::Dark, ThemeMode::Light] {
        for (width, height, scale) in [(640., 420., 100), (2560., 1440., 100), (640., 420., 200)] {
            let (client, _commands, events) = sovra_runtime::Client::loopback();
            cx.update(|cx| {
                sovra_ui::init(client, cx);
                Theme::change(mode, None, cx);
                sovra_ui::design::set_interface_scale(InterfaceScale::from_percent(scale), cx);
            });
            let window = cx.open_window(size(px(width), px(height)), |window, cx| {
                let shell = cx.new(|cx| sovra_ui::Shell::new(0, window, cx));
                Root::new(shell, window, cx)
            });
            events
                .send_blocking(Event::Connections(ConnectionEvent::StatusChanged(
                    linked_whatsapp(),
                )))
                .unwrap();
            events
                .send_blocking(Event::Google(GoogleEvent::Changed(
                    GoogleState::NeedsSignIn(GoogleAccount::default()),
                )))
                .unwrap();
            settle(cx);

            cx.update_window(window.into(), |_, window, cx| {
                nav::click_in_sidebar(window, "nav-connections", cx);
                window.render_frame(cx);
                let page = window.find("connections-page").bounds();
                let column = window.find("connections-column").bounds();
                let cap = sovra_ui::design::tokens(cx)
                    .layout
                    .page_width
                    .to_pixels(window.rem_size());
                assert!(
                    column.size.width <= cap + px(2.),
                    "{mode:?} {width}x{height}@{scale}% column {:?} > cap {cap:?}",
                    column.size.width
                );
                assert!(
                    column.left() >= page.left() - px(1.)
                        && column.right() <= page.right() + px(1.),
                    "{mode:?} {width}x{height}@{scale}% column {column:?} outside {page:?}"
                );
                assert!(window.find("connections-refresh").visible());
                assert!(window.find("connection-search").visible());
                reveal(window, "connection-card-google", cx);
                assert!(window.find("connections-section-needs-you").visible());
                let needs_top = window.find("connections-section-needs-you").bounds().top();
                let linked_top = window.find("connections-section-linked").bounds().top();
                assert!(
                    needs_top < linked_top,
                    "Needs you must appear above Your connections"
                );
                reveal(window, "connection-card-whatsapp", cx);
                assert!(window.find("connections-section-linked").visible());
                // Every shipped kind appears exactly once (no duplicate card IDs) and is reachable.
                for kind in CatalogueKind::ALL {
                    let slug = kind.slug();
                    reveal(window, format!("connection-card-{slug}"), cx);
                    assert!(
                        window.find(format!("connection-card-{slug}")).visible(),
                        "{slug} missing"
                    );
                }
                // Scroll back to the top before checking the search bar.
                reveal(window, "connections-search-bar", cx);
                // On short windows at 200% text, search scrolls inside the column;
                // on wide tall windows, the floating search bar stays pinned near the top.
                let scroll = window.find("connections-scroll").bounds();
                let bar = window.find("connections-search-bar").bounds();
                assert!(
                    bar.top() >= scroll.top() - px(2.)
                        && bar.left() >= page.left() - px(1.)
                        && bar.right() <= page.right() + px(1.),
                    "{mode:?} {width}x{height}@{scale}% bar {bar:?} outside {scroll:?}"
                );
            })
            .unwrap();
        }
    }
    cx.update(|cx| {
        sovra_ui::design::set_interface_scale(InterfaceScale::default(), cx);
    });
}
