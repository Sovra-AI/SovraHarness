//! Native UI automation uses the same channel contract as the local MCP bridge.
use gpui_kit::component::Root;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AppContext as _, TestAppContext, px, size};
use sovra_core::{
    Command, Event, NavTab,
    development::{DevelopmentCommand, DevelopmentEvent, DevelopmentState, UiRequest},
};
use sovra_runtime::Client;
use sovra_ui::Shell;
use std::time::{Duration, Instant};

fn deliver(
    cx: &mut TestAppContext,
    events: &async_channel::Sender<Event>,
    event: DevelopmentEvent,
) {
    events
        .send_blocking(Event::Development(event))
        .expect("UI event channel");
    cx.executor().advance_clock(Duration::from_millis(16));
    cx.run_until_parked();
}

fn request(
    cx: &mut TestAppContext,
    events: &async_channel::Sender<Event>,
    commands: &async_channel::Receiver<Command>,
    generation: &str,
    request: UiRequest,
) -> Result<serde_json::Value, String> {
    deliver(
        cx,
        events,
        DevelopmentEvent::UiRequest {
            generation: generation.into(),
            request_id: 7,
            request,
            deadline: Instant::now() + Duration::from_secs(3),
        },
    );
    loop {
        if let Command::Development(DevelopmentCommand::UiReply {
            request_id, result, ..
        }) = commands.try_recv().expect("UI must answer every request")
        {
            assert_eq!(request_id, 7);
            return result;
        }
    }
}

#[gpui_kit::test]
fn large_text_navigation_never_clicks_the_profile_below_its_scroll_pane(cx: &mut TestAppContext) {
    let (client, commands, events) = Client::loopback();
    cx.update(|cx| {
        sovra_ui::init(client, cx);
        sovra_ui::design::set_interface_scale(
            sovra_core::models::InterfaceScale::from_percent(200),
            cx,
        );
    });
    let mut shell = None;
    let window = cx.open_window(size(px(1280.), px(820.)), |window, cx| {
        let view = cx.new(|cx| Shell::new(0, window, cx));
        view.update(cx, |shell, cx| shell.select_tab(NavTab::Settings, cx));
        shell = Some(view.clone());
        Root::new(view, window, cx)
    });
    let shell = shell.unwrap();
    deliver(
        cx,
        &events,
        DevelopmentEvent::State(DevelopmentState {
            enabled: true,
            generation: Some("large-text".into()),
            error: None,
            connection_command: "sovra --development-mcp".into(),
        }),
    );
    let snapshot = request(cx, &events, &commands, "large-text", UiRequest::Inspect {}).unwrap();
    let plugin = snapshot["elements"]
        .as_array()
        .unwrap()
        .iter()
        .find(|element| element["label"] == "Plugins")
        .unwrap();
    let result = request(
        cx,
        &events,
        &commands,
        "large-text",
        UiRequest::Click {
            target: plugin["target"].as_str().unwrap().into(),
        },
    );
    cx.update(|cx| {
        assert_eq!(
            shell.read(cx).workspace().route,
            sovra_core::ScreenRoute::MainWorkspace,
            "clipped navigation must never sign out"
        );
        if result.is_ok() {
            assert_eq!(shell.read(cx).workspace().active_tab, NavTab::Plugins);
        }
    });
    cx.update_window(window.into(), |_, window, _| window.remove_window())
        .unwrap();
}

#[gpui_kit::test]
fn inspect_click_and_keyboard_drive_real_controls_and_reject_stale_requests(
    cx: &mut TestAppContext,
) {
    let (client, commands, events) = Client::loopback();
    cx.update(|cx| sovra_ui::init(client, cx));
    let mut shell = None;
    let window = cx.open_window(size(px(1280.), px(820.)), |window, cx| {
        let view = cx.new(|cx| Shell::new(0, window, cx));
        shell = Some(view.clone());
        Root::new(view, window, cx)
    });
    let shell = shell.unwrap();
    assert!(request(cx, &events, &commands, "session", UiRequest::Inspect {}).is_err());
    deliver(
        cx,
        &events,
        DevelopmentEvent::State(DevelopmentState {
            enabled: true,
            generation: Some("session".into()),
            error: None,
            connection_command: "sovra --development-mcp".into(),
        }),
    );
    let snapshot = request(cx, &events, &commands, "session", UiRequest::Inspect {}).unwrap();
    assert_eq!(snapshot["input_values"], "omitted for privacy");
    let composer = snapshot["elements"]
        .as_array()
        .unwrap()
        .iter()
        .find(|element| {
            element["target"]
                .as_str()
                .unwrap()
                .ends_with("Name(\"chat-composer-input\")]")
        })
        .unwrap()["target"]
        .as_str()
        .unwrap()
        .to_owned();
    request(
        cx,
        &events,
        &commands,
        "session",
        UiRequest::Click { target: composer },
    )
    .unwrap();
    request(
        cx,
        &events,
        &commands,
        "session",
        UiRequest::Type {
            text: "Development test 🌱".into(),
        },
    )
    .unwrap();
    let typed = request(cx, &events, &commands, "session", UiRequest::Inspect {}).unwrap();
    assert!(
        !typed.to_string().contains("Development test"),
        "input values stay private"
    );
    request(
        cx,
        &events,
        &commands,
        "session",
        UiRequest::Key {
            key: "enter".into(),
        },
    )
    .unwrap();
    cx.update(|cx| {
        assert!(
            shell
                .read(cx)
                .workspace()
                .messages
                .iter()
                .any(|message| message.text == "Development test 🌱")
        );
    });
    // The page list scrolls in a short window; a client scrolls a clipped control into
    // view before acting, as the bridge's error text tells it to.
    let find_target = |snapshot: &serde_json::Value, id: &str| {
        snapshot["elements"]
            .as_array()
            .unwrap()
            .iter()
            .find(|element| element["target"].as_str().unwrap().contains(id))
            .unwrap()["target"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    let pages = find_target(&snapshot, "sidebar-nav-scroll");
    // A drag is delivered inside an observed control and refused for anything else.
    let dragged = request(
        cx,
        &events,
        &commands,
        "session",
        UiRequest::Drag {
            target: pages.clone(),
            from: [500, 100],
            to: [500, 900],
        },
    )
    .unwrap();
    assert_eq!(dragged["input_delivered"], true);
    assert!(
        request(
            cx,
            &events,
            &commands,
            "session",
            UiRequest::Drag {
                target: "session:not-a-control".into(),
                from: [0, 0],
                to: [1000, 1000],
            },
        )
        .is_err()
    );
    request(
        cx,
        &events,
        &commands,
        "session",
        UiRequest::Scroll {
            target: pages,
            lines: -40,
        },
    )
    .unwrap();
    let snapshot = request(cx, &events, &commands, "session", UiRequest::Inspect {}).unwrap();
    let target = find_target(&snapshot, "nav-settings");
    request(
        cx,
        &events,
        &commands,
        "session",
        UiRequest::Click { target },
    )
    .unwrap();
    cx.update(|cx| assert_eq!(shell.read(cx).workspace().active_tab, NavTab::Settings));
    let snapshot = request(cx, &events, &commands, "session", UiRequest::Inspect {}).unwrap();
    assert!(
        snapshot["elements"]
            .as_array()
            .unwrap()
            .iter()
            .any(|element| element["target"]
                .as_str()
                .unwrap()
                .contains("settings-development"))
    );
    request(
        cx,
        &events,
        &commands,
        "session",
        UiRequest::Key { key: "tab".into() },
    )
    .unwrap();
    assert!(
        request(
            cx,
            &events,
            &commands,
            "stale",
            UiRequest::Click {
                target: "anything".into()
            }
        )
        .is_err()
    );
    assert!(
        request(
            cx,
            &events,
            &commands,
            "session",
            UiRequest::Click {
                target: "missing".into()
            }
        )
        .is_err()
    );
    deliver(
        cx,
        &events,
        DevelopmentEvent::State(DevelopmentState::default()),
    );
    assert!(request(cx, &events, &commands, "session", UiRequest::Inspect {}).is_err());
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("development-mode-badge").is_none());
    })
    .unwrap();
}

#[gpui_kit::test]
fn a_project_reminder_opens_the_board_from_the_title_bar_popup(cx: &mut TestAppContext) {
    use sovra_core::{
        Timestamp,
        notifications::{
            Inbox, Notification, NotificationAction, NotificationEvent, NotificationKind, Priority,
        },
        projects::{ProjectBook, ProjectEvent},
    };
    let (client, commands, events) = Client::loopback();
    cx.update(|cx| sovra_ui::init(client, cx));
    let window = cx.open_window(size(px(1280.), px(820.)), |window, cx| {
        let view = cx.new(|cx| Shell::new(0, window, cx));
        Root::new(view, window, cx)
    });
    let now = Timestamp(1);
    let project = ProjectBook::default()
        .create("test", "Delivery", now)
        .expect("project");
    let mut inbox = Inbox::default();
    inbox.post(
        Notification::new(
            "project-task:test:1",
            NotificationKind::Schedule,
            Priority::High,
            "To-do · Delivery",
            "Check arrival time",
            now,
        )
        .with_action(NotificationAction::OpenProjectBoard {
            project: "test".into(),
        }),
        now,
    );
    events
        .send_blocking(Event::Projects(ProjectEvent::Loaded(vec![project])))
        .expect("project list");
    events
        .send_blocking(Event::Notifications(NotificationEvent::Inbox(inbox)))
        .expect("inbox");
    deliver(
        cx,
        &events,
        DevelopmentEvent::State(DevelopmentState {
            enabled: true,
            generation: Some("bell".into()),
            error: None,
            connection_command: "sovra --development-mcp".into(),
        }),
    );
    for id in ["notifications-bell", "notification-action-0"] {
        let snapshot = request(cx, &events, &commands, "bell", UiRequest::Inspect {})
            .expect("visible controls");
        let target = snapshot["elements"]
            .as_array()
            .expect("elements")
            .iter()
            .filter_map(|e| e["target"].as_str())
            .find(|s| s.ends_with(&format!("Name(\"{id}\")]")))
            .expect("visible button");
        request(
            cx,
            &events,
            &commands,
            "bell",
            UiRequest::Click {
                target: target.into(),
            },
        )
        .expect("button in open popover");
    }
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.find("project-board-panel").visible());
        window.remove_window();
    })
    .expect("board window");
}
