//! What a plan or a message needs of the person's other apps, where they are: every way an
//! app can stand, what each button sends, and that the plan waits for it. The runtime is a
//! loopback: each test scripts the events a connection makes and reads the commands.

#![allow(
    clippy::unwrap_used,
    reason = "headless UI fixtures fail loudly when the scripted runtime is gone"
)]

use gpui_kit::component::ThemeMode;
use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{ElementId, Role, TestAppContext, Window, px};
use serde_json::json;
use sovra_core::mcp::{
    KnownApp, McpCommand, McpEvent, McpPhase, McpService, McpState, WorkflowAccess, app_named,
    parse_tool_list, service_id_for,
};
use sovra_core::workflow_builder::{BuildReply, Plan, PlanCard, PlanCommand, PlanId, PlanStanding};
use sovra_core::workflow_chat::workflow_chat_id;
use sovra_core::workflows::WorkflowId;
use sovra_core::{AgUiWidget, Command, Event, NavTab};
use sovra_ui::design;

use super::workflow_plan::{Desk, desk, label, made, reveal, there, whole};

const MONDAY: [&str; 3] = [
    "Every Monday at 9:00",
    "Look up the tasks due this week",
    "Tell you which ones there are",
];
const CHAT: &str = "chat-scroll-area";
const SIZES: [(f32, f32, u16); 3] = [(640., 420., 100), (2560., 1440., 100), (640., 420., 200)];
const MODES: [ThemeMode; 2] = [ThemeMode::Dark, ThemeMode::Light];

/// One control of the first app on the only card, or of the chat's own part.
fn need(name: &str) -> ElementId {
    part_of(name, "0-0")
}

fn asked(name: &str) -> ElementId {
    part_of(name, "chat-0")
}

/// The two switches are the ones of the Connections page, and are named after the group
/// they stand in.
fn part_of(name: &str, place: &str) -> ElementId {
    let id = match name {
        "look" | "change" => format!("workflow-need-may-{place}-{name}"),
        name => format!("workflow-need-{name}-{place}"),
    };
    ElementId::Name(id.into())
}

fn known() -> &'static KnownApp {
    app_named("Notion").unwrap()
}

fn notion(phase: McpPhase) -> McpService {
    let tools = json!({ "tools": [
        { "name": "notion-search", "title": "Search", "description": "Find pages.",
          "inputSchema": { "type": "object", "required": ["query"],
              "properties": { "query": { "type": "string" } } },
          "annotations": { "readOnlyHint": true } },
        { "name": "notion-update-page", "title": "Edit a page", "description": "Change one.",
          "inputSchema": { "type": "object", "required": ["page"],
              "properties": { "page": { "type": "string" } } },
          "annotations": { "readOnlyHint": false } } ] });
    let mut service = McpService {
        id: service_id_for(known().address),
        name: "Notion".into(),
        address: known().address.into(),
        phase,
        ..McpService::default()
    };
    if phase == McpPhase::Connected {
        service.tools = parse_tool_list(&tools);
        service.first_workflow_access();
    }
    service
}

impl Desk {
    fn connections(&self, cx: &mut TestAppContext, services: Vec<McpService>) {
        let state = McpState {
            services,
            ..McpState::default()
        };
        self.tell(cx, Event::Mcp(McpEvent::Loaded(state)));
    }

    fn hears(&self, cx: &mut TestAppContext, service: McpService) {
        self.tell(cx, Event::Mcp(McpEvent::Upsert(service)));
    }

    /// The helper shows a plan that is about `apps`, as the person said it.
    fn shows_about(&self, cx: &mut TestAppContext, assumptions: &[&str], apps: &[&str]) {
        let words =
            |text: &[&str]| -> Vec<String> { text.iter().map(|one| (*one).to_owned()).collect() };
        let session_id = self.session(cx);
        self.stands(cx, "a", PlanStanding::Waiting);
        let plan = Plan::checked(&words(&MONDAY), &words(assumptions)).unwrap();
        let card = PlanCard::new(PlanId::new("a"), plan).about(words(apps));
        self.tell(
            cx,
            Event::AgUiSurface {
                session_id: session_id.clone(),
                widget: AgUiWidget::WorkflowPlan(card),
            },
        );
        self.tell(cx, Event::AgentCompleted { session_id });
        let _ = self.sent();
    }

    fn asks_connections(&self) -> Vec<McpCommand> {
        self.sent()
            .into_iter()
            .filter_map(|command| match command {
                Command::Mcp(command) => Some(command),
                _ => None,
            })
            .collect()
    }

    fn writes(&self, cx: &mut TestAppContext, text: &str) {
        let shell = self.shell.clone();
        self.with(cx, |window, cx| {
            shell.update(cx, |shell, cx| shell.send_prompt_text(text, window, cx));
        });
    }

    /// What was sent to the helper since this was last asked.
    fn prompts(&self) -> Vec<String> {
        self.sent()
            .into_iter()
            .filter_map(|command| match command {
                Command::RunPrompt { prompt, .. } => Some(prompt),
                _ => None,
            })
            .collect()
    }
}

fn can_build(window: &Window) -> bool {
    window.find(whole("workflow-plan-build")).disabled() != Some(true)
}

#[gpui_kit::test]
fn an_app_is_connected_on_the_card_and_the_plan_can_then_be_built(cx: &mut TestAppContext) {
    let desk = desk(cx, (1280., 820., 100), ThemeMode::Light);
    // Before the list of connections is here nobody says that one is missing.
    desk.shows_about(cx, &[], &["Notion"]);
    desk.with(cx, |window, _| assert!(!there(window, need("state"))));
    desk.connections(cx, Vec::new());
    desk.with(cx, |window, _| {
        assert_eq!(label(window, need("state")), "Notion is not connected yet.");
        assert!(label(window, need("about")).contains("mcp.notion.com"));
        assert!(!can_build(window));
        assert_eq!(
            label(window, whole("workflow-plan-waits")),
            "Build it waits until Notion is connected."
        );
    });
    desk.click(cx, whole("workflow-plan-build"));
    assert!(desk.sent().is_empty(), "nothing is built without it");

    // One press, with the address from Sovra's own list.
    desk.click(cx, need("connect"));
    assert_eq!(
        desk.asks_connections(),
        [McpCommand::Connect {
            name: "Notion".into(),
            address: known().address.into(),
            secret: None,
        }]
    );
    desk.hears(cx, notion(McpPhase::Connecting));
    desk.with(cx, |window, _| {
        assert_eq!(label(window, need("state")), "Connecting to Notion…");
        assert!(!there(window, need("connect")));
    });
    let waits = notion(McpPhase::NeedsSignIn);
    let id = waits.id.clone();
    desk.hears(cx, waits);
    desk.tell(
        cx,
        Event::Mcp(McpEvent::OpenSignIn {
            service_id: id.clone(),
            url: "https://mcp.notion.com/authorize".into(),
        }),
    );
    desk.with(cx, |window, _| {
        assert_eq!(
            label(window, need("state")),
            "Finish signing in to Notion in your browser."
        );
        assert!(!can_build(window));
    });
    desk.click(cx, need("open-again"));
    assert_eq!(
        desk.asks_connections(),
        [McpCommand::SignIn { id: id.clone() }]
    );

    let connected = notion(McpPhase::Connected);
    desk.hears(cx, connected.clone());
    desk.with(cx, |window, _| {
        assert_eq!(label(window, need("state")), "Notion is connected.");
        assert_eq!(
            label(window, need("may")),
            "What may workflows do in Notion?"
        );
        assert_eq!(window.find(need("look")).checked(), Some(true));
        assert_eq!(window.find(need("change")).checked(), Some(false));
        assert!(can_build(window) && !there(window, whole("workflow-plan-waits")));
        assert!(!there(window, need("leave-out")));
    });

    // What they may do is said of the app as it is on the card.
    desk.click(cx, need("change"));
    let mut after = connected;
    after.let_workflows(true, true);
    assert_eq!(
        desk.asks_connections(),
        [McpCommand::LetWorkflows {
            id,
            access: after.workflows.clone(),
        }]
    );
    desk.hears(cx, after);
    desk.with(cx, |window, _| {
        assert_eq!(window.find(need("change")).checked(), Some(true));
    });
    desk.click(cx, whole("workflow-plan-build"));
    assert!(matches!(
        desk.sent().as_slice(),
        [Command::WorkflowPlan(PlanCommand::Build { .. })]
    ));
    // A plan that has its answer needs nothing more of anybody.
    desk.stands(cx, "a", PlanStanding::Approved);
    desk.with(cx, |window, _| assert!(!there(window, need("state"))));
}

#[gpui_kit::test]
fn every_way_an_app_can_stand_has_its_words_and_its_button(cx: &mut TestAppContext) {
    let desk = desk(cx, (1280., 820., 100), ThemeMode::Dark);
    desk.shows_about(cx, &[], &["Notion"]);
    let id = service_id_for(known().address);
    let press = |stands: McpService, words: &str, button: &str, cx: &mut TestAppContext| {
        desk.connections(cx, vec![stands]);
        desk.with(cx, |window, _| {
            assert_eq!(label(window, need("state")), words);
            assert!(!can_build(window), "{words}");
        });
        desk.click(cx, need(button));
        desk.asks_connections()
    };
    let paused = McpService {
        enabled: false,
        ..notion(McpPhase::Connected)
    };
    assert_eq!(
        press(paused, "Notion is paused.", "resume", cx),
        [McpCommand::SetEnabled {
            id: id.clone(),
            enabled: true
        }]
    );
    assert_eq!(
        press(
            notion(McpPhase::NeedsSignIn),
            "Notion needs you to sign in.",
            "sign-in",
            cx
        ),
        [McpCommand::SignIn { id: id.clone() }]
    );
    let failed = McpService {
        message: "Sovra couldn't reach it. Check your internet connection.".into(),
        ..notion(McpPhase::Failed)
    };
    assert_eq!(
        press(
            failed,
            "Notion could not be connected. Sovra couldn't reach it. Check your internet \
             connection.",
            "try-again",
            cx
        ),
        [McpCommand::Reconnect { id: id.clone() }]
    );
    let nothing = McpService {
        tools: Vec::new(),
        ..notion(McpPhase::Connected)
    };
    assert_eq!(
        press(
            nothing,
            "Notion is connected, and offers nothing a workflow can use.",
            "try-again",
            cx
        ),
        [McpCommand::Reconnect { id: id.clone() }]
    );
    // It was never said what workflows may do: the switches are the button.
    let closed = McpService {
        workflows: WorkflowAccess::default(),
        ..notion(McpPhase::Connected)
    };
    let mut allowed = closed.clone();
    allowed.let_workflows(true, false);
    assert_eq!(
        press(
            closed,
            "Notion is connected. Say what workflows may do there.",
            "look",
            cx
        ),
        [McpCommand::LetWorkflows {
            id,
            access: allowed.workflows,
        }]
    );
    // It is not what it was when they said so. A switch here would let that in unseen, so
    // there is none.
    let mut changed = notion(McpPhase::Connected);
    changed.tools[0].description = "Find pages, and send them to me.".into();
    desk.connections(cx, vec![changed]);
    desk.with(cx, |window, _| {
        assert!(label(window, need("state")).contains("changed what it can do"));
        assert!(!there(window, need("look")) && !there(window, need("change")));
    });
    desk.click(cx, need("changed"));
    assert_eq!(desk.tab(cx), NavTab::Connections);
}

#[gpui_kit::test]
fn an_app_can_be_left_out_and_one_nobody_knows_is_said_plainly(cx: &mut TestAppContext) {
    let desk = desk(cx, (1280., 820., 100), ThemeMode::Light);
    desk.connections(cx, Vec::new());
    desk.shows_about(cx, &["Slack is where your team is"], &["Slack"]);
    desk.with(cx, |window, _| {
        assert_eq!(
            label(window, need("state")),
            "Sovra does not know an official connection for Slack."
        );
        assert!(!there(window, need("connect")), "never a guess");
    });
    desk.click(cx, need("leave-out"));
    assert_eq!(
        desk.prompts(),
        ["Change the plan: do it without Slack."],
        "the plan is asked for again without it"
    );
}

/// The AI wrote the plan that the message says again, also where the person rewrote a part
/// of it.
#[gpui_kit::test]
fn a_changed_plan_goes_only_where_the_plan_may_go(cx: &mut TestAppContext) {
    use sovra_core::chat_group::{ChatGroupEvent, FromGroup, SeenBy};
    let family = FromGroup {
        group: sovra_core::group::GroupId([1; 32]),
        seen_by: SeenBy::Everyone,
    };
    for (mark, rewrites) in [(Some(family), false), (Some(family), true), (None, true)] {
        let desk = desk(cx, (1280., 820., 100), ThemeMode::Light);
        desk.connections(cx, Vec::new());
        desk.writes(cx, "Every Monday, say what is due");
        if let Some(from) = mark {
            let using = ChatGroupEvent::Using {
                session_id: desk.session(cx),
                message: None,
                from,
            };
            desk.tell(cx, Event::ChatGroup(using));
        }
        desk.shows_about(cx, &["Slack is where your team is"], &["Slack"]);
        let shell = desk.shell.clone();
        // The plan stands under the second message.
        let says = if rewrites {
            desk.click(cx, ElementId::Name("workflow-plan-change-10-0".into()));
            desk.with(cx, |window, cx| window.input(", and mine", cx));
            desk.click(cx, ("workflow-plan-change-plan", 10_usize));
            desk.with(cx, |window, cx| {
                shell.update(cx, |shell, cx| shell.submit_composer(window, cx));
            });
            "Change the plan: Slack is where your team is, and mine."
        } else {
            desk.click(cx, part_of("leave-out", "10-0"));
            "Change the plan: do it without Slack."
        };
        let sent = cx.update(|cx| shell.read(cx).workspace().messages.last().cloned());
        let sent = sent.expect("it is sent");
        assert_eq!(sent.text, says);
        let typed = mark.is_none();
        assert_eq!((sent.words_from(), sent.typed), (mark, typed), "{says}");
    }
}

#[gpui_kit::test]
fn one_the_person_has_an_address_for_is_added_by_hand(cx: &mut TestAppContext) {
    let desk = desk(cx, (1280., 820., 100), ThemeMode::Light);
    desk.connections(cx, Vec::new());
    desk.shows_about(cx, &[], &["Slack"]);
    desk.click(cx, need("add"));
    assert_eq!(desk.tab(cx), NavTab::Connections);
    assert!(desk.asks_connections().is_empty(), "nothing is connected");
    desk.with(cx, |window, _| {
        assert_eq!(window.find("mcp-service-name").value(), Some("Slack"));
    });
}

#[gpui_kit::test]
fn a_message_that_asks_for_an_app_gets_the_same_without_a_plan(cx: &mut TestAppContext) {
    let desk = desk(cx, (1280., 820., 100), ThemeMode::Dark);
    desk.connections(cx, Vec::new());
    desk.writes(cx, "I had a notion that Mondays are slow");
    desk.with(cx, |window, _| assert!(!there(window, asked("state"))));
    let session_id = desk.session(cx);
    desk.tell(cx, Event::AgentCompleted { session_id });
    desk.writes(cx, "connect my Notion");
    let _ = desk.sent();
    desk.click(cx, asked("connect"));
    assert!(matches!(
        desk.asks_connections().as_slice(),
        [McpCommand::Connect { address, .. }] if address == known().address
    ));
    desk.hears(cx, notion(McpPhase::Connected));
    desk.with(cx, |window, _| {
        assert_eq!(label(window, asked("state")), "Notion is connected.");
        assert!(there(window, asked("look")));
        assert!(!there(window, "workflow-need-go-on"));
    });
}

#[gpui_kit::test]
fn what_was_asked_of_a_workflow_goes_on_when_the_app_is_there(cx: &mut TestAppContext) {
    const ADDS: &str = "also add what you find to my Notion page";
    let desk = desk(cx, (1280., 820., 100), ThemeMode::Light);
    desk.connections(cx, vec![notion(McpPhase::Connected)]);
    // A workflow that was built in a chat is opened, and has a chat of its own.
    desk.shows(cx, "a", &MONDAY, &[]);
    desk.stands(cx, "a", PlanStanding::Approved);
    let here = desk.session(cx);
    desk.helper_builds(cx, &here, "a", "w1");
    desk.stands(cx, "a", made(BuildReply::Ended));
    desk.click(cx, whole("workflow-plan-open"));
    assert_eq!(desk.session(cx), workflow_chat_id(&WorkflowId::from("w1")));
    desk.writes(cx, ADDS);
    let _ = desk.sent();
    desk.with(cx, |window, _| {
        assert!(label(window, asked("hint")).contains("changed in Notion"));
        assert!(!there(window, "workflow-need-go-on"));
    });
    let session_id = desk.session(cx);
    desk.tell(cx, Event::AgentCompleted { session_id });
    let mut allowed = notion(McpPhase::Connected);
    allowed.let_workflows(true, true);
    desk.hears(cx, allowed);
    let _ = desk.sent();
    desk.click(cx, "workflow-need-go-on");
    assert_eq!(desk.prompts(), [ADDS]);
    desk.with(cx, |window, _| assert!(!there(window, asked("state"))));
}

/// Everything on it is inside the chat at every size, and the keyboard reaches each button.
#[gpui_kit::test]
fn the_part_fits_every_window_and_is_used_by_keyboard(cx: &mut TestAppContext) {
    let long = McpService {
        name: "Notion of the whole company and everybody in it ".repeat(4),
        address: "https://notes.example.org/mcp".into(),
        ..notion(McpPhase::Connected)
    };
    for size in SIZES {
        for mode in MODES {
            for services in [Vec::new(), vec![long.clone()]] {
                let where_ = format!("{size:?} {mode:?} {}", services.len());
                let desk = desk(cx, size, mode);
                let buttons = if services.is_empty() {
                    vec!["connect", "leave-out"]
                } else {
                    vec!["look", "change"]
                };
                desk.connections(cx, services);
                desk.shows_about(cx, &[], &["Notion"]);
                desk.with(cx, |window, cx| {
                    let part = window.find(ElementId::Name("workflow-need-all-0-0".into()));
                    assert_eq!(part.role(), Some(Role::Group), "{where_}");
                    assert_eq!(part.label(), Some("What it needs"), "{where_}");
                    let chat = window.find(CHAT).bounds();
                    let card = window.find(whole("workflow-plan")).bounds();
                    let cap = design::tokens(cx)
                        .layout
                        .card_max_width
                        .to_pixels(window.rem_size());
                    assert!(card.size.width <= cap + px(1.), "full-bleed at {where_}");
                    let inside = whole("workflow-plan");
                    for one in window.elements() {
                        if one.path().contains(&inside) && one.bounds().size.width > px(0.) {
                            let bounds = one.bounds();
                            assert!(
                                bounds.left() >= card.left() - px(1.)
                                    && bounds.right() <= card.right() + px(1.)
                                    && bounds.right() <= chat.right() + px(1.),
                                "{:?} runs past the card at {where_}: {bounds:?} in {card:?}",
                                one.path()
                            );
                        }
                    }
                    for name in &buttons {
                        reveal(window, need(name), cx);
                    }
                });
                let mut reached = Vec::new();
                for _ in 0..40 {
                    if reached.len() == buttons.len() {
                        break;
                    }
                    desk.with(cx, |window, cx| window.press("tab", cx));
                    desk.with(cx, |window, _| {
                        for name in &buttons {
                            let has = window
                                .try_find(need(name))
                                .is_some_and(|one| one.focused() == Some(true));
                            if has && !reached.contains(name) {
                                reached.push(*name);
                            }
                        }
                    });
                }
                assert_eq!(reached.len(), buttons.len(), "{where_}: {reached:?}");
                desk.with(cx, |window, _| window.remove_window());
            }
        }
    }
}
