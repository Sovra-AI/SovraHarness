//! The bell, its count, the Update pill and the list fit and work at the minimum
//! window, a wide window and 200% text, in both themes; clicks reach the runtime.

#![allow(
    clippy::unwrap_used,
    reason = "headless UI fixtures fail loudly when the window or the runtime is gone"
)]

use gpui_kit::component::{Root, Theme, ThemeMode, WindowExt as _};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    App, AppContext as _, InputEvent as _, KeyDownEvent, KeyUpEvent, Keystroke, TestAppContext,
    Window, px, size,
};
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

/// Opens the list in the smallest window with double text, with the inbox above.
fn small_list(
    cx: &mut TestAppContext,
) -> (
    gpui_kit::AnyWindowHandle,
    async_channel::Receiver<Command>,
    async_channel::Sender<Event>,
) {
    let (client, commands, events) = Client::loopback();
    cx.update(|cx| {
        sovra_ui::init(client, cx);
        design::set_interface_scale(InterfaceScale::from_percent(200), cx);
    });
    let window = cx.open_window(size(px(640.), px(420.)), |window, cx| {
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
        window.activate_window();
        window.render_frame(cx);
        window.click("notifications-bell", cx);
    })
    .unwrap();
    cx.run_until_parked();
    (window.into(), commands, events)
}

/// Presses `key` until `id` has the keyboard.
fn go_to(cx: &mut TestAppContext, window: gpui_kit::AnyWindowHandle, key: &str, id: &str) {
    for _ in 0..80 {
        let there = cx
            .update_window(window, |_, window, cx| {
                window.press(key, cx);
                for _ in 0..3 {
                    window.render_frame(cx);
                }
                window
                    .try_find(id.to_owned())
                    .is_some_and(|one| one.focused() == Some(true))
            })
            .unwrap();
        cx.run_until_parked();
        if there {
            return;
        }
    }
    panic!("{key} reaches {id}");
}

#[gpui_kit::test]
fn the_list_follows_the_keyboard_in_a_small_window(cx: &mut TestAppContext) {
    let (window, _commands, _events) = small_list(cx);
    let down = [
        "notifications-mark-all-read",
        "notification-action-0",
        "notification-dismiss-0",
        "notification-action-1",
        "notification-dismiss-1",
        "notifications-check-updates",
    ];
    let up: Vec<_> = down.iter().rev().skip(1).copied().collect();
    for (key, ids) in [("tab", down.to_vec()), ("shift-tab", up)] {
        for id in ids {
            // There is nothing to check for while a version waits.
            if id == "notifications-check-updates"
                && cx
                    .update_window(window, |_, window, _| window.try_find(id).is_none())
                    .unwrap()
            {
                continue;
            }
            go_to(cx, window, key, id);
            cx.update_window(window, |_, window, _| {
                let panel = window.find("notifications-panel").bounds();
                let button = window.find(id).bounds();
                assert!(
                    button.top() >= panel.top() && button.bottom() <= panel.bottom(),
                    "{key}: {id} at {button:?} is out of {panel:?}"
                );
            })
            .unwrap();
        }
    }
}

/// Enter, held for a while and let go once.
pub(super) fn hold_enter(window: &mut Window, cx: &mut App) {
    let keystroke = Keystroke::parse("enter").unwrap();
    for again in 0..5 {
        let down = KeyDownEvent {
            keystroke: keystroke.clone(),
            is_held: again > 0,
            prefer_character_input: false,
        };
        window.dispatch_event(down.to_platform_input(), cx);
        window.render_frame(cx);
    }
    window.dispatch_event(KeyUpEvent { keystroke }.to_platform_input(), cx);
    for _ in 0..3 {
        window.render_frame(cx);
    }
}

/// What the commands sent dismiss.
fn dismissed(commands: &async_channel::Receiver<Command>) -> Vec<String> {
    std::iter::from_fn(|| commands.try_recv().ok())
        .filter_map(|command| match command {
            Command::Notifications(NotificationCommand::Dismiss { key }) => Some(key),
            _ => None,
        })
        .collect()
}

#[gpui_kit::test]
fn enter_held_or_pressed_twice_dismisses_one_item_and_tab_goes_on_from_there(
    cx: &mut TestAppContext,
) {
    let (window, commands, events) = small_list(cx);
    let hear = |cx: &mut TestAppContext, inbox: &Inbox| {
        events
            .send_blocking(Event::Notifications(NotificationEvent::Inbox(
                inbox.clone(),
            )))
            .unwrap();
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(16));
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            for _ in 0..3 {
                window.render_frame(cx);
            }
        })
        .unwrap();
    };
    let mut left = inbox();
    let first = left.items()[0].key.clone();
    go_to(cx, window, "tab", "notification-dismiss-0");
    dismissed(&commands);
    cx.update_window(window, |_, window, cx| hold_enter(window, cx))
        .unwrap();
    assert_eq!(
        dismissed(&commands),
        std::slice::from_ref(&first),
        "held is one press"
    );
    left.apply(&NotificationCommand::Dismiss { key: first }, Timestamp(0));
    hear(cx, &left);

    // The other item is where that one was. The keyboard is on the list, and a
    // screen reader says so.
    let on_the_list = |cx: &mut TestAppContext| {
        cx.update_window(window, |_, window, _| {
            assert!(window.try_find("notification-dismiss-1").is_none());
            let button = window.find("notification-dismiss-0");
            assert_eq!(button.focused(), Some(false));
            let list = window.find("notifications-panel");
            assert_eq!(list.focused(), Some(true));
            assert_eq!(list.role(), Some(gpui_kit::Role::Group));
            assert_eq!(list.label(), Some("Notifications"));
        })
        .unwrap();
    };
    on_the_list(cx);
    cx.update_window(window, |_, window, cx| hold_enter(window, cx))
        .unwrap();
    assert_eq!(dismissed(&commands), Vec::<String>::new());
    on_the_list(cx);

    // Tab goes on after the place, which is what came to it, and back from it is
    // what was before it.
    let next = |cx: &mut TestAppContext, key: &str, id: &str| {
        cx.update_window(window, |_, window, cx| {
            window.press(key, cx);
            window.render_frame(cx);
        })
        .unwrap();
        cx.update_window(window, |_, window, _| {
            assert_eq!(
                window.find(id.to_owned()).focused(),
                Some(true),
                "{key} goes to {id}"
            );
        })
        .unwrap();
    };
    next(cx, "tab", "notification-action-0");
    next(cx, "tab", "notification-dismiss-0");

    // A list that closes gives the keyboard back to what opened it, also when a
    // button in it went meanwhile.
    let escape = |cx: &mut TestAppContext| {
        cx.update_window(window, |_, window, cx| window.press("escape", cx))
            .unwrap();
        hear(cx, &left);
        cx.update_window(window, |_, window, _| {
            assert!(window.try_find("notifications-panel").is_none());
        })
        .unwrap();
    };
    escape(cx);
    go_to(cx, window, "tab", "notifications-bell");
    cx.update_window(window, |_, window, cx| hold_enter(window, cx))
        .unwrap();
    hear(cx, &left);
    go_to(cx, window, "tab", "notification-dismiss-0");
    cx.update_window(window, |_, window, cx| hold_enter(window, cx))
        .unwrap();
    assert_eq!(dismissed(&commands).len(), 1);
    hear(cx, &Inbox::default());
    cx.update_window(window, |_, window, _| {
        assert_eq!(window.find("notifications-panel").focused(), Some(true));
    })
    .unwrap();
    escape(cx);
    cx.update_window(window, |_, window, _| {
        assert_eq!(window.find("notifications-bell").focused(), Some(true));
    })
    .unwrap();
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
