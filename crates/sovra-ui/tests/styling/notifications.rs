//! The bell, its count, the Update pill and the list fit and work at the minimum
//! window, a wide window and 200% text, in both themes; clicks reach the runtime.
use gpui_kit::component::{Root, Theme, ThemeMode, WindowExt as _};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AppContext as _, TestAppContext, px, size};
use sovra_core::notifications::{
    Derived, Deriver, Inbox, Notification, NotificationAction, NotificationCommand,
    NotificationEvent, NotificationKind, Priority,
};
use sovra_core::updates::{UpdateCommand, UpdateEvent, UpdateState, UpdateStatus};
use sovra_core::{Command, Event, Timestamp, models::InterfaceScale};
use sovra_runtime::Client;
use sovra_ui::{Shell, design};

fn inbox() -> Inbox {
    let mut inbox = Inbox::default();
    let now = Timestamp(
        i64::try_from(
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("clock after 1970")
                .as_millis(),
        )
        .expect("millis fit"),
    );
    inbox.post(
        Notification::new(
            "schedule-failed:daily",
            NotificationKind::Schedule,
            Priority::High,
            "“Morning news with a rather long name that has to wrap” didn’t finish",
            "No internet connection when it was due. Open Schedules to try again.",
            now,
        )
        .with_action(NotificationAction::OpenSchedules),
        now,
    );
    inbox.post(release_item(now), now);
    inbox
}

/// The bell item the shipped deriver posts for a known newer version.
fn release_item(now: Timestamp) -> Notification {
    let event = Event::Updates(UpdateEvent::State(UpdateState {
        current: "0.10.0".into(),
        status: UpdateStatus::Downloading {
            version: "0.11.0".into(),
            percent: 30,
        },
        last_checked: None,
    }));
    let derived = Deriver::default().observe(&event, now);
    let [Derived::Post(item)] = derived.as_slice() else {
        panic!("the shipped deriver posts one release item, got {derived:?}");
    };
    item.clone()
}

fn downloading() -> Event {
    Event::Updates(UpdateEvent::State(UpdateState {
        current: "0.10.0".into(),
        status: UpdateStatus::Downloading {
            version: "0.11.0".into(),
            percent: 30,
        },
        last_checked: None,
    }))
}

fn ready() -> Event {
    Event::Updates(UpdateEvent::State(UpdateState {
        current: "0.10.0".into(),
        status: UpdateStatus::Ready {
            version: "0.11.0".into(),
        },
        last_checked: None,
    }))
}

#[gpui_kit::test]
fn bell_badge_pill_and_list_fit_and_work_at_every_size(cx: &mut TestAppContext) {
    for mode in [ThemeMode::Dark, ThemeMode::Light] {
        for (width, height, scale) in [(640., 420., 100), (2560., 1440., 100), (640., 420., 200)] {
            let (client, commands, events) = Client::loopback();
            cx.update(|cx| {
                sovra_ui::init(client, cx);
                Theme::change(mode, None, cx);
                design::set_interface_scale(InterfaceScale::from_percent(scale), cx);
            });
            let window = cx.open_window(size(px(width), px(height)), |window, cx| {
                Root::new(cx.new(|cx| Shell::new(0, window, cx)), window, cx)
            });
            events
                .send_blocking(Event::Notifications(NotificationEvent::Inbox(inbox())))
                .unwrap();
            events.send_blocking(ready()).unwrap();
            cx.executor()
                .advance_clock(std::time::Duration::from_millis(16));
            cx.run_until_parked();
            cx.update_window(window.into(), |_, window, cx| {
                window.render_frame(cx);
                let bell = window.find("notifications-bell");
                let model = window.find("status-model").bounds();
                let version = window.find("status-version").bounds();
                let pill = window.find("update-ready-pill").bounds();
                assert!(bell.visible(), "bell at {width}x{height} {scale}%");
                assert!(bell.bounds().right() <= px(width));
                assert!(model.right() <= px(width));
                assert!(version.right() <= px(width));
                assert!(pill.right() <= px(width));
                assert!(
                    bell.bounds().right() <= px(width),
                    "{mode:?} bell {:?} at {width}x{height} {scale}%",
                    bell.bounds()
                );
                assert!(
                    bell.bounds().bottom() <= px(height),
                    "bell {:?} at {width}x{height} {scale}%",
                    bell.bounds()
                );
                // Linux windows framed by the system keep the bell in the status
                // bar. When Sovra draws the title bar, the bell stays inside it.
                if let Some(title) = window.try_find("title-bar") {
                    assert!(
                        bell.bounds().bottom() <= title.bounds().bottom(),
                        "bell stays in the title bar at {width}x{height} {scale}%"
                    );
                } else {
                    let workspace = window.find("sovra-main-workspace").bounds();
                    assert!(bell.bounds().top() >= workspace.bottom());
                }
                let badge = window.find("notifications-badge");
                assert!(badge.visible());
                assert_eq!(
                    badge.label(),
                    Some("2"),
                    "the bell shows how many are unread"
                );
                assert_eq!(bell.label(), Some("Notifications, 2 new"));
                assert!(badge.bounds().right() <= px(width));
                let pill = window.find("update-ready-pill");
                assert!(pill.visible());
                assert!(pill.bounds().right() <= bell.bounds().left());
                assert!(window.find("chat-composer-input").visible());
                window.click("notifications-bell", cx);
            })
            .unwrap();
            cx.run_until_parked();
            cx.update_window(window.into(), |_, window, cx| {
                window.render_frame(cx);
                let panel = window.find("notifications-panel");
                assert!(panel.visible(), "list opens at {width}x{height} {scale}%");
                let case = format!("{width}x{height} {scale}% {mode:?}: {:?}", panel.bounds());
                assert!(panel.bounds().right() <= px(width), "{case}");
                assert!(panel.bounds().bottom() <= px(height), "{case}");
                assert!(panel.bounds().left() >= px(0.), "{case}");
                window.click("notifications-mark-all-read", cx);
                // The newest item, the update, is first with its one button. In a
                // tiny window it may be below the fold: scroll to it as a person would.
                for _ in 0..40 {
                    window.render_frame(cx);
                    let panel = window.find("notifications-panel").bounds();
                    let install = window.find("notification-action-0");
                    if install.visible() && install.bounds().bottom() <= panel.bottom() {
                        break;
                    }
                    window.scroll(
                        "notifications-panel",
                        gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), px(-30.))),
                        cx,
                    );
                }
                let install = window.find("notification-action-0");
                assert!(
                    install.visible(),
                    "install reachable at {width}x{height} {scale}%"
                );
                window.click("notification-action-0", cx);
            })
            .unwrap();
            cx.run_until_parked();
            let sent: Vec<Command> = std::iter::from_fn(|| commands.try_recv().ok()).collect();
            assert!(
                sent.contains(&Command::Updates(UpdateCommand::Install)),
                "install sent: {sent:?}"
            );
            assert!(sent.contains(&Command::Notifications(NotificationCommand::MarkAllRead)));
            cx.update_window(window.into(), |_, window, _| window.remove_window())
                .unwrap();
        }
    }
}

#[gpui_kit::test]
fn an_empty_list_says_all_caught_up_and_offers_a_check(cx: &mut TestAppContext) {
    let (client, commands, events) = Client::loopback();
    cx.update(|cx| sovra_ui::init(client, cx));
    let window = cx.open_window(size(px(1280.), px(820.)), |window, cx| {
        Root::new(cx.new(|cx| Shell::new(0, window, cx)), window, cx)
    });
    events
        .send_blocking(Event::Updates(UpdateEvent::State(UpdateState {
            current: "0.10.0".into(),
            status: UpdateStatus::UpToDate,
            last_checked: None,
        })))
        .unwrap();
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("notifications-badge").is_none());
        assert_eq!(
            window.find("notifications-bell").label(),
            Some("Notifications")
        );
        assert!(window.try_find("update-ready-pill").is_none());
        window.click("notifications-bell", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.find("notifications-empty").visible());
        window.click("notifications-check-updates", cx);
    })
    .unwrap();
    cx.run_until_parked();
    assert!(
        std::iter::from_fn(|| commands.try_recv().ok())
            .any(|command| command == Command::Updates(UpdateCommand::CheckNow))
    );
}

/// The bell lists the release while it is still downloading. One click of its
/// install control sends exactly one Install and does not open a dialog.
#[gpui_kit::test]
fn the_bell_installs_a_known_release_with_one_click(cx: &mut TestAppContext) {
    let (client, commands, events) = Client::loopback();
    cx.update(|cx| sovra_ui::init(client, cx));
    let window = cx.open_window(size(px(1280.), px(820.)), |window, cx| {
        Root::new(cx.new(|cx| Shell::new(0, window, cx)), window, cx)
    });
    let now = Timestamp(
        i64::try_from(
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("clock after 1970")
                .as_millis(),
        )
        .expect("millis fit"),
    );
    let mut inbox = Inbox::default();
    inbox.post(release_item(now), now);
    events
        .send_blocking(Event::Notifications(NotificationEvent::Inbox(inbox)))
        .unwrap();
    events.send_blocking(downloading()).unwrap();
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("update-ready-pill").is_none());
        window.click("notifications-bell", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        let install = window.find("notification-action-0");
        assert!(install.visible());
        assert_eq!(
            install.label(),
            Some("Restart to update: A new version of Sovra is released")
        );
        assert!(!window.has_active_dialog(cx));
        window.click("notification-action-0", cx);
        window.render_frame(cx);
        assert!(
            !window.has_active_dialog(cx),
            "install does not open a dialog"
        );
    })
    .unwrap();
    cx.run_until_parked();
    let sent: Vec<Command> = std::iter::from_fn(|| commands.try_recv().ok()).collect();
    let installs = sent
        .iter()
        .filter(|command| matches!(command, Command::Updates(UpdateCommand::Install)))
        .count();
    assert_eq!(installs, 1, "one click sends one install: {sent:?}");
}

/// The one-button path: the Update pill sends Install, and when the installer is
/// waiting the window closes the normal way. Closing tells the runtime to shut
/// down (it saves and drains first) before the process ends, so the update never
/// starts on top of unsaved work. The headless platform cannot quit for real, so
/// the test ends the app itself to run the same quit hooks.
#[gpui_kit::test]
fn one_click_installs_and_sovra_closes_after_saving(cx: &mut TestAppContext) {
    let (client, commands, events) = Client::loopback();
    cx.update(|cx| sovra_ui::init(client, cx));
    let window = cx.open_window(size(px(1280.), px(820.)), |window, cx| {
        Root::new(cx.new(|cx| Shell::new(0, window, cx)), window, cx)
    });
    events.send_blocking(ready()).unwrap();
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click("update-ready-pill", cx);
    })
    .unwrap();
    cx.run_until_parked();
    assert!(
        std::iter::from_fn(|| commands.try_recv().ok())
            .any(|command| command == Command::Updates(UpdateCommand::Install)),
        "one click on Update installs"
    );
    events
        .send_blocking(Event::Updates(UpdateEvent::QuitToInstall {
            version: "0.11.0".into(),
        }))
        .unwrap();
    cx.run_until_parked();
    cx.quit();
    assert!(
        std::iter::from_fn(|| commands.try_recv().ok()).any(|command| command == Command::Shutdown),
        "closing asks the runtime to save and stop first"
    );
}
