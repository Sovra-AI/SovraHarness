//! The connect screen sends commands and only shows what the runtime reports.

use crate::nav;

use gpui_kit::component::Root;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{App, AppContext as _, ScrollDelta, TestAppContext, Window, point, px, size};
use sovra_core::mcp::{McpCommand, McpEvent, McpPhase, McpService, McpToolInfo};
use sovra_core::{AgUiWidget, Command, Event, UiComponent, WorkspaceState};
use sovra_runtime::Client;
use sovra_ui::Shell;

fn open_shell(cx: &mut TestAppContext, client: Client) -> gpui_kit::WindowHandle<Root> {
    cx.update(|cx| sovra_ui::init(client, cx));
    cx.open_window(size(px(1280.), px(820.)), |window, cx| {
        Root::new(cx.new(|cx| Shell::new(0, window, cx)), window, cx)
    })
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

fn service(phase: McpPhase, message: &str, tools: Vec<McpToolInfo>) -> McpService {
    McpService {
        id: "recipe-box".into(),
        name: "Recipe box".into(),
        address: "https://recipes.example.com".into(),
        phase,
        message: message.into(),
        tools,
        ..McpService::default()
    }
}

fn apply(cx: &mut TestAppContext, events: &async_channel::Sender<Event>, event: Event) {
    events.send_blocking(event).expect("event delivered");
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(16));
    cx.run_until_parked();
}

#[gpui_kit::test]
fn connect_screen_sends_commands_and_shows_sign_in_then_connected(cx: &mut TestAppContext) {
    let (client, commands, events) = Client::loopback();
    let window = open_shell(cx, client);
    apply(
        cx,
        &events,
        Event::Ready {
            version: "test".into(),
        },
    );
    apply(
        cx,
        &events,
        Event::Auth(sovra_core::AuthEvent::Loaded {
            session: Some(sovra_core::AuthSession::guest(sovra_core::Timestamp(1))),
            has_accounts: false,
            google_ready: false,
        }),
    );
    let startup: Vec<_> = std::iter::from_fn(|| commands.try_recv().ok()).collect();
    assert!(
        startup
            .iter()
            .any(|command| matches!(command, Command::Mcp(McpCommand::Load))),
        "opening the app asks the runtime for saved services"
    );

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        nav::click_in_sidebar(window, "nav-connections", cx);
        window.render_frame(cx);
        reveal(window, "connection-action-web-address", cx);
        window.click("connection-action-web-address", cx);
        window.render_frame(cx);
        reveal(window, "mcp-connect-section-title", cx);
        reveal(window, "mcp-add-sample", cx);
        assert_eq!(
            window.find("mcp-add-sample").label(),
            Some("Try the sample MCP server")
        );
        window.click("mcp-add-sample", cx);
        window.render_frame(cx);
        reveal(window, "mcp-mode-web", cx);
        window.click("mcp-mode-web", cx);
        window.render_frame(cx);
        reveal(window, "mcp-service-address", cx);
        assert_eq!(
            window.find("mcp-service-address").label(),
            Some("Server address (URL)")
        );
        reveal(window, "mcp-connect", cx);
        assert_eq!(window.find("mcp-connect").label(), Some("Add server"));
        assert_eq!(window.find("mcp-connect").disabled(), Some(true));
        window.click("mcp-service-name", cx);
        window.input("Recipe box", cx);
        window.click("mcp-service-address", cx);
        window.input("https://recipes.example.com", cx);
        reveal(window, "mcp-connect", cx);
        assert_ne!(window.find("mcp-connect").disabled(), Some(true));
        window.click("mcp-connect", cx);
        assert!(window.try_find("mcp-service-recipe-box").is_none());
        assert!(window.try_find("mcp-status-recipe-box").is_none());
    })
    .expect("window exists");

    let sent: Vec<_> = std::iter::from_fn(|| commands.try_recv().ok()).collect();
    assert!(
        sent.iter().any(|command| matches!(
            command,
            Command::Mcp(McpCommand::Connect {
                name,
                address,
                secret: None,
            }) if name == "Recipe box" && address == "https://recipes.example.com"
        )),
        "Connect must send the typed address instead of marking the service connected"
    );
    assert!(
        sent.iter()
            .any(|command| matches!(command, Command::Mcp(McpCommand::AddSample))),
        "the sample button adds Sovra's own sample server"
    );

    apply(
        cx,
        &events,
        Event::Mcp(McpEvent::Upsert(service(
            McpPhase::NeedsSignIn,
            "This service needs you to sign in.",
            Vec::new(),
        ))),
    );
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        reveal(window, "mcp-sign-in-recipe-box", cx);
        assert_eq!(
            window.find("mcp-sign-in-recipe-box").label(),
            Some("Sign in")
        );
        assert_eq!(
            window.find("mcp-message-recipe-box").label(),
            Some("This service needs you to sign in.")
        );
        assert_eq!(
            window.find("mcp-status-recipe-box").label(),
            Some("Sign in")
        );
    })
    .expect("window exists");

    apply(
        cx,
        &events,
        Event::Mcp(McpEvent::Upsert(service(
            McpPhase::Connected,
            "Connected.",
            vec![McpToolInfo {
                title: String::new(),
                name: "echo".into(),
                description: "Repeat a short note.".into(),
                input_schema: serde_json::Value::Null,
                access: sovra_core::mcp::ToolAccess::Unknown,
            }],
        ))),
    );
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        reveal(window, "mcp-status-recipe-box", cx);
        assert_eq!(
            window.find("mcp-status-recipe-box").label(),
            Some("Connected")
        );
        // Tool lists start folded so a long list of services stays short.
        assert!(window.try_find("mcp-tool-recipe-box-echo").is_none());
        reveal(window, "mcp-tools-toggle-recipe-box", cx);
        assert_eq!(
            window.find("mcp-tools-toggle-recipe-box").label(),
            Some("1 of 1 tools on")
        );
        window.click("mcp-tools-toggle-recipe-box", cx);
        window.render_frame(cx);
        reveal(window, "mcp-tool-recipe-box-echo", cx);
        assert_eq!(
            window.find("mcp-tool-recipe-box-echo").label(),
            Some("Repeat a short note.")
        );
        reveal(window, "mcp-remove-recipe-box", cx);
        assert_eq!(window.find("mcp-remove-recipe-box").label(), Some("Remove"));
        assert!(window.try_find("mcp-sign-in-recipe-box").is_none());
        window.click("mcp-remove-recipe-box", cx);
        window.render_frame(cx);
        // Removing asks once more, in place.
        reveal(window, "mcp-remove-confirm-recipe-box", cx);
        assert_eq!(
            window.find("mcp-remove-confirm-recipe-box").label(),
            Some("Yes, remove")
        );
        window.click("mcp-remove-confirm-recipe-box", cx);
        assert!(window.find("mcp-service-recipe-box").visible());
    })
    .expect("window exists");

    let sent: Vec<_> = std::iter::from_fn(|| commands.try_recv().ok()).collect();
    assert!(
        sent.iter().any(|command| matches!(
            command,
            Command::Mcp(McpCommand::Remove { id }) if id == "recipe-box"
        )),
        "Remove must ask the runtime to drop the service"
    );

    apply(
        cx,
        &events,
        Event::Mcp(McpEvent::Removed {
            id: "recipe-box".into(),
        }),
    );
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("mcp-service-recipe-box").is_none());
        assert!(window.try_find("mcp-status-recipe-box").is_none());
    })
    .expect("window exists");
}

#[gpui_kit::test]
fn sample_dice_tool_result_shows_a_native_card(cx: &mut TestAppContext) {
    let (client, _commands, events) = Client::loopback();
    let window = open_shell(cx, client);
    apply(
        cx,
        &events,
        Event::Ready {
            version: "test".into(),
        },
    );
    let session_id = WorkspaceState::new(0).session_id;
    apply(
        cx,
        &events,
        Event::Mcp(McpEvent::ToolResult {
            service_id: "svc-sample".into(),
            service_name: "Sovra sample tools".into(),
            tool: "roll_dice".into(),
            text: "🎲 You rolled 1 (on a 6-sided dice).".into(),
            widget: Some(AgUiWidget::Components {
                surface_id: "sample-dice".into(),
                version: 1,
                components: vec![UiComponent::Card {
                    title: "Dice roll".into(),
                    description: "6-sided dice".into(),
                    children: vec![
                        UiComponent::Text {
                            text: "🎲 You rolled 1".into(),
                            heading: true,
                        },
                        UiComponent::Button {
                            label: "Roll again".into(),
                            action_id: "roll_again".into(),
                            disabled: false,
                        },
                    ],
                }],
            }),
            session_id: Some(session_id),
        }),
    );
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.find(("native-surface", 0usize)).visible());
        assert!(window.find("surface-action-0-0-1").visible());
    })
    .expect("window exists");
}

#[gpui_kit::test]
fn an_address_that_cannot_be_used_keeps_what_was_typed(cx: &mut TestAppContext) {
    let (client, commands, events) = Client::loopback();
    let window = open_shell(cx, client);
    apply(
        cx,
        &events,
        Event::Ready {
            version: "test".into(),
        },
    );
    while commands.try_recv().is_ok() {}
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        nav::click_in_sidebar(window, "nav-connections", cx);
        window.render_frame(cx);
        reveal(window, "connection-action-web-address", cx);
        window.click("connection-action-web-address", cx);
        window.render_frame(cx);
        reveal(window, "mcp-mode-web", cx);
        window.click("mcp-mode-web", cx);
        window.render_frame(cx);
        reveal(window, "mcp-service-name", cx);
        window.click("mcp-service-name", cx);
        window.input("Recipe box", cx);
        reveal(window, "mcp-service-address", cx);
        window.click("mcp-service-address", cx);
        // Not a secure address: the runtime would refuse it.
        window.input("http://recipes.example.com", cx);
        reveal(window, "mcp-connect", cx);
        window.click("mcp-connect", cx);
        window.render_frame(cx);
        reveal(window, "mcp-form-problem", cx);
        assert!(window.find("mcp-form-problem").visible());
        reveal(window, "mcp-connect", cx);
        assert_ne!(
            window.find("mcp-connect").disabled(),
            Some(true),
            "the address stays in the box to be corrected: an empty box disables the button"
        );
    })
    .expect("window exists");
    assert!(
        !std::iter::from_fn(|| commands.try_recv().ok())
            .any(|command| matches!(command, Command::Mcp(McpCommand::Connect { .. }))),
        "nothing is sent for an address that would be refused"
    );
}
