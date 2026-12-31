//! Closing, keeping, quitting and coming back, as a person does them.
//!
//! Everything goes through `sovra_ui::start`, the way the app itself runs, with a
//! scripted runtime whose end the test decides. Not shown here: the system's own
//! quitting, how its notices look, and the web pages inside a window.

use std::time::Duration;

use gpui_kit::component::{Theme, ThemeMode};
use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{
    AnyWindowHandle, App, AppContext as _, ScrollDelta, SystemNotification,
    SystemNotificationResponse, TestAppContext, VisualTestContext, Window, point, px, size,
};
use sovra_core::code::{
    CallKind, CallState, CodeCall, CodeCommand, CodeEvent, CodeSessionSummary, PermissionMode,
};
use sovra_core::development::{DevelopmentCommand, DevelopmentEvent, DevelopmentState, UiRequest};
use sovra_core::group::DeviceId;
use sovra_core::models::InterfaceScale;
use sovra_core::notifications::{
    Notification, NotificationAction, NotificationEvent, NotificationKind, Priority,
};
use sovra_core::remote_control::{PairedPhone, RemoteCommand, RemoteEvent, RemoteState};
use sovra_core::residency::{
    FINISHED_NOTICE, LINGER, PresenceCommand, PresenceEvent, Residency, STOP_LIMIT, StopReason,
    WindowState,
};
use sovra_core::skills::{SkillEvent, builtin_skills};
use sovra_core::updates::{UpdateCommand, UpdateEvent, UpdateState, UpdateStatus};
use sovra_core::{AuthCommand, AuthEvent, Command, Event, Timestamp};
use sovra_runtime::{Client, LoopbackRun};
use sovra_ui::{Phase, design};

struct Life {
    commands: async_channel::Receiver<Command>,
    events: async_channel::Sender<Event>,
    run: Option<LoopbackRun>,
}

const WORKING: Residency = Residency {
    working: 2,
    waiting: 0,
    goals: 0,
    commands: 0,
    terminals: 0,
    replies: 0,
    workflows: 0,
    workflow_questions: 0,
    set_times: 0,
    training: false,
    phone_access: false,
};

fn settle(cx: &mut TestAppContext) {
    cx.executor().advance_clock(Duration::from_millis(16));
    cx.run_until_parked();
}

fn phase(cx: &mut TestAppContext) -> Phase {
    cx.update(|cx| sovra_ui::window_phase(cx))
}

fn only_window(cx: &mut TestAppContext) -> AnyWindowHandle {
    let windows = cx.update(|cx| cx.windows());
    assert_eq!(windows.len(), 1, "one window");
    windows[0]
}

fn window_count(cx: &mut TestAppContext) -> usize {
    cx.update(|cx| cx.windows().len())
}

fn click_notice(notice: &SystemNotification, cx: &mut TestAppContext) {
    cx.simulate_system_notification_response(SystemNotificationResponse {
        tag: notice.tag.clone(),
        action_id: None,
    });
    settle(cx);
}

fn draw<T>(cx: &mut TestAppContext, act: impl FnOnce(&mut Window, &mut App) -> T) -> T {
    let window = only_window(cx);
    let value = cx
        .update_window(window, |_, window, cx| {
            window.render_frame(cx);
            act(window, cx)
        })
        .expect("the window is open");
    settle(cx);
    value
}

fn click(id: &'static str, cx: &mut TestAppContext) {
    draw(cx, |window, cx| window.click(id, cx));
}

fn press(key: &str, cx: &mut TestAppContext) {
    draw(cx, |window, cx| window.press(key, cx));
}

fn type_in(text: &str, cx: &mut TestAppContext) {
    draw(cx, |window, cx| window.input(text, cx));
}

fn shows(id: &'static str, cx: &mut TestAppContext) -> bool {
    draw(cx, |window, _| window.try_find(id).is_some())
}

fn label(id: &'static str, cx: &mut TestAppContext) -> String {
    draw(cx, |window, _| {
        window.find(id).label().unwrap_or_default().to_owned()
    })
}

/// The system's close button.
fn press_close(cx: &mut TestAppContext) {
    let window = only_window(cx);
    draw(cx, |_, _| {});
    let closes = VisualTestContext::from_window(window, cx).simulate_close();
    if closes {
        cx.update_window(window, |_, window, _| window.remove_window())
            .expect("the window is open");
    }
    settle(cx);
}

fn close_and_keep(cx: &mut TestAppContext) {
    press_close(cx);
    if window_count(cx) > 0 {
        click("leaving-keep-working", cx);
    }
    assert_eq!(window_count(cx), 0);
}

impl Life {
    fn start(cx: &mut TestAppContext) -> Self {
        let (client, commands, events, run) = Client::loopback_running();
        cx.update(|cx| {
            cx.set_app_identity("test.sovra", "Sovra");
            sovra_ui::init(client, cx);
            sovra_ui::start(0, cx);
        });
        let life = Self {
            commands,
            events,
            run: Some(run),
        };
        life.send(
            Event::Skills(SkillEvent::Loaded {
                skills: builtin_skills(),
                issues: Vec::new(),
            }),
            cx,
        );
        assert_eq!(phase(cx), Phase::Open);
        assert_eq!(life.window_news(), [WindowState::Open]);
        life
    }

    fn working(cx: &mut TestAppContext) -> Self {
        let life = Self::start(cx);
        life.runs(WORKING, cx);
        life
    }

    fn send(&self, event: Event, cx: &mut TestAppContext) {
        self.events.send_blocking(event).expect("Sovra reads on");
        settle(cx);
    }

    fn runs(&self, residency: Residency, cx: &mut TestAppContext) {
        self.send(Event::Presence(PresenceEvent::Residency(residency)), cx);
    }

    fn sent(&self) -> Vec<Command> {
        std::iter::from_fn(|| self.commands.try_recv().ok()).collect()
    }

    fn window_news(&self) -> Vec<WindowState> {
        self.sent()
            .into_iter()
            .filter_map(|command| match command {
                Command::Presence(PresenceCommand::Window(state)) => Some(state),
                _ => None,
            })
            .collect()
    }

    fn shutdowns(&self) -> usize {
        self.sent()
            .iter()
            .filter(|command| matches!(command, Command::Shutdown))
            .count()
    }
}

#[gpui_kit::test]
fn closing_with_nothing_running_quits_once_the_runtime_has_stopped(cx: &mut TestAppContext) {
    let mut life = Life::start(cx);
    press_close(cx);
    assert_eq!(window_count(cx), 0, "no question: the window goes at once");
    assert_eq!(life.shutdowns(), 1);
    assert_eq!(phase(cx), Phase::Quitting, "it is still saving");
    life.run = None;
    settle(cx);
    assert_eq!(phase(cx), Phase::Left);
    assert_eq!(cx.shown_system_notifications(), []);
}

#[gpui_kit::test]
fn the_first_close_asks_and_keeping_drops_only_the_window(cx: &mut TestAppContext) {
    let life = Life::working(cx);
    click("chat-composer-input", cx);
    type_in("Water the roses", cx);
    press_close(cx);
    assert_eq!(window_count(cx), 1, "it asks first");
    assert_eq!(label("leaving-heading", cx), "Keep your sessions working?");
    assert!(label("leaving-text", cx).starts_with("2 sessions are working."));
    // Closing again does not stack a second question.
    press_close(cx);
    click("leaving-keep-working", cx);
    assert_eq!(window_count(cx), 0);
    assert_eq!(phase(cx), Phase::Closed);
    let sent = life.sent();
    assert!(!sent.iter().any(|sent| matches!(sent, Command::Shutdown)));
    assert!(sent.iter().any(|sent| matches!(
        sent,
        Command::Presence(PresenceCommand::Window(WindowState::Closed))
    )));
    assert_eq!(cx.shown_system_notifications(), [], "the question said it");
    // Hours later it still runs.
    cx.executor().advance_clock(LINGER * 20);
    settle(cx);
    assert_eq!(phase(cx), Phase::Closed);
    assert_eq!(life.shutdowns(), 0);

    // Opened again: the same contents. Two requests at once make one window.
    for request_id in [7, 8] {
        life.events
            .send_blocking(Event::Presence(PresenceEvent::Show { request_id }))
            .expect("Sovra reads on");
    }
    settle(cx);
    let answers: Vec<_> = life
        .sent()
        .into_iter()
        .filter_map(|sent| match sent {
            Command::Presence(PresenceCommand::Shown { request_id, shown }) => {
                Some((request_id, shown))
            }
            _ => None,
        })
        .collect();
    assert_eq!(answers, [(7, true), (8, true)]);
    let draft = draw(cx, |window, _| {
        window
            .find_by_label("Message Sovra")
            .value()
            .unwrap_or_default()
            .to_owned()
    });
    assert_eq!(draft, "Water the roses");

    // Later closes do not ask; a notice says it, and its click opens Sovra.
    press_close(cx);
    assert_eq!(window_count(cx), 0);
    let notices = cx.shown_system_notifications();
    assert_eq!(notices.len(), 1);
    assert_eq!(notices[0].title, "Sovra is still running");
    assert!(notices[0].body.starts_with("2 sessions are working."));
    assert_eq!(notices[0].actions, []);
    click_notice(&notices[0], cx);
    assert_eq!(phase(cx), Phase::Open);
}

#[gpui_kit::test]
fn stopping_from_the_question_sends_it_once_and_quits_after_the_runtime(cx: &mut TestAppContext) {
    let mut life = Life::working(cx);
    press_close(cx);
    click("leaving-stop", cx);
    assert_eq!(life.shutdowns(), 1);
    assert_eq!(phase(cx), Phase::Quitting);
    assert_eq!(label("leaving-heading", cx), "Saving your work…");
    assert!(!shows("leaving-stop", cx), "nothing more to press");
    for key in ["escape", "enter", "secondary-q"] {
        press(key, cx);
    }
    assert!(shows("leaving-heading", cx), "it still says so");
    assert_eq!(life.shutdowns(), 0, "and never asks the runtime twice");
    // Another launch is not shown a window that is about to go.
    life.send(Event::Presence(PresenceEvent::Show { request_id: 1 }), cx);
    assert!(life.sent().iter().any(|sent| matches!(
        sent,
        Command::Presence(PresenceCommand::Shown { shown: false, .. })
    )));
    assert_eq!(phase(cx), Phase::Quitting, "not before it has stopped");
    life.run = None;
    settle(cx);
    assert_eq!(phase(cx), Phase::Left);
}

#[gpui_kit::test]
fn a_runtime_that_never_stops_does_not_hold_sovra_for_ever(cx: &mut TestAppContext) {
    let _life = Life::start(cx);
    press_close(cx);
    cx.executor()
        .advance_clock(STOP_LIMIT.saturating_sub(Duration::from_secs(2)));
    settle(cx);
    assert_eq!(phase(cx), Phase::Quitting);
    cx.executor().advance_clock(Duration::from_secs(3));
    settle(cx);
    assert_eq!(phase(cx), Phase::Left);
}

#[gpui_kit::test]
fn cancel_changes_nothing_and_quit_always_lists_what_stops(cx: &mut TestAppContext) {
    let life = Life::working(cx);
    press_close(cx);
    click("leaving-cancel", cx);
    life.sent();
    for leave in ["escape", "button"] {
        press("secondary-q", cx);
        assert_eq!(label("leaving-heading", cx), "Quit Sovra?");
        let stops = draw(cx, |window, _| {
            window
                .find(("leaving-stops", 0_usize))
                .label()
                .map(str::to_owned)
        });
        assert_eq!(stops.as_deref(), Some("2 sessions that are working"));
        // Enter must not be able to throw work away.
        press("enter", cx);
        assert!(shows("leaving-heading", cx));
        if leave == "escape" {
            press("escape", cx);
        } else {
            click("leaving-cancel", cx);
        }
        assert!(!shows("leaving-heading", cx));
        assert_eq!(phase(cx), Phase::Open);
        assert_eq!(life.shutdowns(), 0);
    }
    // Cancelling was not an answer: the next close asks again.
    press_close(cx);
    assert_eq!(label("leaving-heading", cx), "Keep your sessions working?");
    // The same question follows what is running.
    life.runs(Residency::default(), cx);
    assert_eq!(label("leaving-heading", cx), "Everything has finished");
}

#[gpui_kit::test]
fn leaving_says_what_stops_and_what_goes_on_later(cx: &mut TestAppContext) {
    let life = Life::working(cx);
    let both = Residency {
        workflow_questions: 1,
        ..WORKING
    };
    life.runs(both, cx);
    let line = |id: &'static str, cx: &mut TestAppContext| {
        draw(cx, |window, _| {
            window
                .try_find((id, 0_usize))
                .and_then(|line| line.label().map(str::to_owned))
        })
    };
    press_close(cx);
    assert_eq!(
        line("leaving-stops", cx).as_deref(),
        Some("2 sessions that are working")
    );
    assert_eq!(
        line("leaving-goes-on", cx).as_deref(),
        Some("1 workflow that needs you")
    );
    // A workflow alone is not said to stop: its question waits.
    life.runs(
        Residency {
            workflow_questions: 1,
            ..Residency::default()
        },
        cx,
    );
    assert!(!shows("leaving-stops-title", cx));
    assert_eq!(line("leaving-stops", cx), None);
    assert_eq!(
        label("leaving-goes-on-title", cx),
        "If you quit Sovra, these go on when it is opened again:"
    );
    assert_eq!(label("leaving-stop", cx), "Quit Sovra");
    click("leaving-cancel", cx);
    press("secondary-q", cx);
    assert_eq!(label("leaving-heading", cx), "Quit Sovra?");
    assert_eq!(
        label("leaving-goes-on-title", cx),
        "These go on when Sovra is opened again:"
    );
    assert_eq!(
        line("leaving-goes-on", cx).as_deref(),
        Some("1 workflow that needs you")
    );
    click("leaving-cancel", cx);

    // One with a set time holds Sovra open, and quitting loses none of it.
    life.runs(
        Residency {
            set_times: 2,
            ..Residency::default()
        },
        cx,
    );
    press_close(cx);
    assert_eq!(label("leaving-heading", cx), "Keep Sovra running?");
    assert!(!shows("leaving-stops-title", cx));
    assert_eq!(
        line("leaving-goes-on", cx).as_deref(),
        Some(
            "2 workflows start at a set time. A start that is missed meanwhile is made up for once."
        )
    );
}

#[gpui_kit::test]
fn quit_with_nothing_running_does_not_ask(cx: &mut TestAppContext) {
    let life = Life::start(cx);
    press("secondary-q", cx);
    assert_eq!(life.shutdowns(), 1);
    assert_eq!(phase(cx), Phase::Quitting);
}

#[gpui_kit::test]
fn settings_has_a_button_that_stops_everything(cx: &mut TestAppContext) {
    let life = Life::working(cx);
    click("chat-composer-input", cx);
    type_in("/keep-working", cx);
    // A bare slash command opens its local help & capabilities card in Chat;
    // the card's primary action opens Settings → Closing.
    press("enter", cx);
    assert!(shows("chat-skill-help", cx));
    click("help-open-action", cx);
    assert!(shows("settings-closing", cx), "the skill opens it");
    assert_eq!(label("settings-stop-and-quit", cx), "Quit Sovra");
    click("settings-stop-and-quit", cx);
    assert_eq!(life.shutdowns(), 0, "it lists what will stop first");
    click("leaving-stop", cx);
    assert_eq!(life.shutdowns(), 1);
}

#[gpui_kit::test]
fn the_skills_page_leads_to_what_closing_does(cx: &mut TestAppContext) {
    let _life = Life::working(cx);
    click("nav-skills", cx);
    // Found the way a person finds it: with words, not with the shortcut.
    click("skill-search", cx);
    type_in("when I close Sovra", cx);
    draw(cx, |window, cx| {
        let card = (0..160_usize)
            .find(|index| {
                window
                    .try_find(("skill-card-text", *index))
                    .is_some_and(|card| {
                        card.label().is_some_and(|label| {
                            label.contains("Keep sessions working when I close")
                        })
                    })
            })
            .expect("a card on the Skills page");
        let pane = window.find("sovra-skills-view").bounds();
        let button = window.find(("skill-use", card)).bounds();
        let delta = pane.center().y - button.center().y;
        window.scroll(
            "sovra-skills-view",
            ScrollDelta::Pixels(point(px(0.), delta)),
            cx,
        );
        window.render_frame(cx);
        window.click(("skill-use", card), cx);
    });
    press("enter", cx);
    assert!(shows("chat-skill-help", cx));
    click("help-open-action", cx);
    assert!(shows("settings-closing", cx));
    assert_eq!(label("settings-stop-and-quit", cx), "Quit Sovra");
}

#[gpui_kit::test]
fn when_the_last_work_ends_it_says_so_waits_and_quits(cx: &mut TestAppContext) {
    let life = Life::working(cx);
    close_and_keep(cx);
    life.sent();
    life.runs(Residency::default(), cx);
    let notices = cx.shown_system_notifications();
    assert_eq!(notices.len(), 1);
    assert_eq!(notices[0].body, FINISHED_NOTICE);
    cx.executor().advance_clock(LINGER / 2);
    settle(cx);
    // A phone starts something: the wait is over and begins again after it.
    life.runs(WORKING, cx);
    cx.executor().advance_clock(LINGER);
    settle(cx);
    assert_eq!(phase(cx), Phase::Closed);
    life.runs(Residency::default(), cx);
    cx.executor()
        .advance_clock(LINGER.saturating_sub(Duration::from_secs(1)));
    settle(cx);
    assert_eq!(phase(cx), Phase::Closed);
    assert_eq!(life.shutdowns(), 0);
    cx.executor().advance_clock(Duration::from_secs(2));
    settle(cx);
    assert_eq!(phase(cx), Phase::Quitting);
    assert_eq!(life.shutdowns(), 1);
}

#[gpui_kit::test]
fn opening_in_the_last_ten_minutes_keeps_sovra(cx: &mut TestAppContext) {
    let life = Life::working(cx);
    close_and_keep(cx);
    life.runs(Residency::default(), cx);
    cx.executor()
        .advance_clock(LINGER.saturating_sub(Duration::from_secs(5)));
    click_notice(&cx.shown_system_notifications()[0], cx);
    life.sent();
    cx.executor().advance_clock(Duration::from_secs(10));
    settle(cx);
    assert_eq!(phase(cx), Phase::Open);
    assert_eq!(life.shutdowns(), 0);
}

#[gpui_kit::test]
fn a_stop_from_outside_leaves_without_asking(cx: &mut TestAppContext) {
    for closed in [false, true] {
        let mut life = Life::working(cx);
        if closed {
            close_and_keep(cx);
        }
        life.sent();
        life.send(
            Event::Presence(PresenceEvent::Stopping(StopReason::Signal)),
            cx,
        );
        assert_eq!(phase(cx), Phase::Quitting);
        assert_eq!(life.shutdowns(), 0, "the runtime stops already");
        if !closed {
            assert_eq!(label("leaving-heading", cx), "Saving your work…");
        }
        life.run = None;
        settle(cx);
        assert_eq!(phase(cx), Phase::Left);
        for window in cx.update(|cx| cx.windows()) {
            cx.update_window(window, |_, window, _| window.remove_window())
                .expect("open");
        }
        settle(cx);
    }
}

fn agent(number: u32, id: &str) -> CodeSessionSummary {
    CodeSessionSummary {
        feature: None,
        last_active: None,
        number: Some(number),
        thinking: sovra_core::ai_tiers::ThinkingLevel::default(),
        engine: Some("claude".into()),
        agent: None,
        id: id.into(),
        title: format!("Task {number}"),
        folder: "/projects/garden".into(),
        mode: PermissionMode::Manual,
        model: None,
        draft: String::new(),
        archived: false,
        device: None,
        language: None,
        worktree_root: None,
        project: None,
        surface: sovra_core::code::Surface::Transcript,
    }
}

#[gpui_kit::test]
fn a_request_with_no_window_allows_nothing_and_its_notice_opens_that_agent(
    cx: &mut TestAppContext,
) {
    let life = Life::working(cx);
    let code = |event: CodeEvent, cx: &mut TestAppContext| life.send(Event::Code(event), cx);
    let agents = vec![agent(1, "one"), agent(2, "two")];
    code(
        CodeEvent::Loaded {
            sessions: agents.clone(),
            sandboxed: false,
        },
        cx,
    );
    code(CodeEvent::Opened(agents[0].clone()), cx);
    close_and_keep(cx);
    life.sent();
    code(
        CodeEvent::TurnStarted {
            session_id: "two".into(),
            prompt: "Go".into(),
        },
        cx,
    );
    code(
        CodeEvent::Call {
            session_id: "two".into(),
            call: CodeCall {
                request: None,
                call_id: "ask".into(),
                kind: CallKind::Command,
                summary: "Run the tests".into(),
                state: CallState::Asking,
                note: None,
                output: String::new(),
                change: None,
                more_changes: Vec::new(),
            },
        },
        cx,
    );
    life.send(
        Event::Notifications(NotificationEvent::Alert(
            Notification::new(
                "agent:two",
                NotificationKind::Agent,
                Priority::High,
                "Session 2 needs you",
                "Run the tests",
                Timestamp(1),
            )
            .with_action(NotificationAction::OpenAgent {
                session_id: "two".into(),
            }),
        )),
        cx,
    );
    let notices = cx.shown_system_notifications();
    assert_eq!(notices.len(), 1);
    assert_eq!(notices[0].title, "Session 2 needs you");
    assert_eq!(notices[0].actions, [], "no Allow on a notice");
    let answered = |sent: &[Command]| {
        sent.iter()
            .any(|sent| matches!(sent, Command::Code(CodeCommand::Answer { .. })))
    };
    assert!(!answered(&life.sent()));
    click_notice(&notices[0], cx);
    assert_eq!(phase(cx), Phase::Open);
    draw(cx, |_, _| {});
    let sent = life.sent();
    assert!(!answered(&sent), "opening is not allowing: {sent:?}");
    assert!(
        sent.iter().any(|sent| matches!(
            sent,
            Command::Code(CodeCommand::Resume { session_id }) if session_id == "two"
        )),
        "that agent: {sent:?}"
    );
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
fn an_update_asks_before_it_stops_agents(cx: &mut TestAppContext) {
    let life = Life::start(cx);
    let installs = |life: &Life| {
        life.sent()
            .iter()
            .filter(|sent| matches!(sent, Command::Updates(UpdateCommand::Install)))
            .count()
    };
    life.send(ready(), cx);
    life.runs(WORKING, cx);
    click("update-ready-pill", cx);
    assert_eq!(label("leaving-heading", cx), "Stop these and update?");
    click("leaving-cancel", cx);
    assert_eq!(installs(&life), 0);
    click("update-ready-pill", cx);
    click("leaving-update", cx);
    assert_eq!(installs(&life), 1);
    // Phone access comes back by itself after the restart.
    life.runs(
        Residency {
            phone_access: true,
            ..Residency::default()
        },
        cx,
    );
    click("update-ready-pill", cx);
    assert_eq!(installs(&life), 1);
    // The installer waits for Sovra to end: saved first, and not asked again.
    life.send(
        Event::Updates(UpdateEvent::QuitToInstall {
            version: "0.11.0".into(),
        }),
        cx,
    );
    assert_eq!(life.shutdowns(), 1);
    assert_eq!(phase(cx), Phase::Quitting);
}

#[gpui_kit::test]
fn signing_out_with_no_window_empties_a_typed_password(cx: &mut TestAppContext) {
    let life = Life::working(cx);
    life.send(
        Event::Auth(AuthEvent::Loaded {
            session: None,
            has_accounts: true,
            google_ready: false,
        }),
        cx,
    );
    click("login-email-input", cx);
    type_in("ada@example.com", cx);
    click("login-password-input", cx);
    type_in("correct horse", cx);
    close_and_keep(cx);
    life.send(Event::Auth(AuthEvent::SignedOut), cx);
    life.send(Event::Presence(PresenceEvent::Show { request_id: 1 }), cx);
    life.sent();
    click("login-submit-btn", cx);
    let sent = life.sent();
    assert!(
        sent.iter().any(|sent| matches!(
            sent,
            Command::Auth(AuthCommand::SignIn { password, .. }) if password.is_empty()
        )),
        "the password is gone"
    );
}

#[gpui_kit::test]
fn a_folder_picker_left_open_does_not_hold_the_code_page(cx: &mut TestAppContext) {
    let life = Life::working(cx);
    click("chat-composer-input", cx);
    type_in("/code", cx);
    // A bare slash command opens its local help & capabilities card in Chat;
    // the card's primary action opens Code.
    press("enter", cx);
    assert!(shows("chat-skill-help", cx));
    click("help-open-action", cx);
    life.send(
        Event::Code(CodeEvent::Loaded {
            sessions: Vec::new(),
            sandboxed: false,
        }),
        cx,
    );
    click("code-start-project", cx);
    assert!(cx.did_prompt_for_paths());
    close_and_keep(cx);
    // Answered while no window is open: nothing to show it in.
    cx.simulate_path_prompt_response(|_| None);
    settle(cx);
    life.send(Event::Presence(PresenceEvent::Show { request_id: 1 }), cx);
    click("code-start-project", cx);
    assert!(cx.did_prompt_for_paths(), "the page offers it again");
}

/// Every button of every question can be reached and read in both looks.
#[gpui_kit::test]
fn the_questions_fit_every_window_and_work_by_keyboard(cx: &mut TestAppContext) {
    let everything = Residency {
        working: 3,
        waiting: 2,
        goals: 1,
        commands: 2,
        terminals: 2,
        replies: 1,
        workflows: 2,
        workflow_questions: 1,
        set_times: 2,
        training: true,
        phone_access: true,
    };
    for mode in [ThemeMode::Dark, ThemeMode::Light] {
        for (width, height, scale) in [(640., 420., 100), (2560., 1440., 100), (640., 420., 200)] {
            let mut life = Life::start(cx);
            life.runs(everything, cx);
            cx.update(|cx| {
                Theme::change(mode, None, cx);
                design::set_interface_scale(InterfaceScale::from_percent(scale), cx);
            });
            let window = only_window(cx);
            VisualTestContext::from_window(window, cx).simulate_resize(size(px(width), px(height)));
            for close in [true, false] {
                if close {
                    press_close(cx);
                } else {
                    press("secondary-q", cx);
                }
                draw(cx, |_, _| {});
                draw(cx, |window, _| {
                    for id in [
                        "leaving-heading",
                        "leaving-keep-working",
                        "leaving-cancel",
                        "leaving-stop",
                    ] {
                        let found = window.find(id);
                        let bounds = found.bounds();
                        assert!(
                            found.visible()
                                && bounds.left() >= px(0.)
                                && bounds.right() <= px(width)
                                && bounds.top() >= px(0.)
                                && bounds.bottom() <= px(height),
                            "{id} {bounds:?} close={close} {mode:?} {width}x{height} {scale}%"
                        );
                    }
                });
                // Every line of what will stop and of what goes on later, with
                // keys only.
                let lines: Vec<(&'static str, usize)> = (0..7)
                    .map(|line| ("leaving-stops", line))
                    .chain((0..4).map(|line| ("leaving-goes-on", line)))
                    .collect();
                tab_to("leaving-body", cx);
                let mut read = std::collections::BTreeSet::new();
                for key in ["home"].into_iter().chain(["down"; 60]) {
                    press(key, cx);
                    draw(cx, |window, _| {
                        let shown = window.find("leaving-body").bounds();
                        for line in &lines {
                            let found = window.find(*line).bounds();
                            if found.top() >= shown.top() && found.bottom() <= shown.bottom() {
                                read.insert(*line);
                            }
                        }
                    });
                }
                assert_eq!(
                    read.len(),
                    lines.len(),
                    "{read:?} close={close} {mode:?} {width}x{height} {scale}% {:?}",
                    draw(cx, |window, _| window.find("leaving-body").bounds())
                );
                let mut reached = std::collections::BTreeSet::new();
                for _ in 0..6 {
                    press("tab", cx);
                    draw(cx, |window, _| {
                        for id in ["leaving-keep-working", "leaving-cancel", "leaving-stop"] {
                            if window.find(id).focused() == Some(true) {
                                reached.insert(id);
                            }
                        }
                    });
                }
                assert_eq!(reached.len(), 3, "Tab reaches every button: {reached:?}");
                press("escape", cx);
                assert!(!shows("leaving-heading", cx));
            }
            life.run = None;
            settle(cx);
            cx.update_window(window, |_, window, _| window.remove_window())
                .expect("open");
            settle(cx);
        }
    }
}

#[gpui_kit::test]
fn the_work_goes_on_in_the_page_behind_the_closed_window(cx: &mut TestAppContext) {
    let life = Life::working(cx);
    close_and_keep(cx);
    life.sent();
    for _ in 0..5000 {
        life.events
            .send_blocking(Event::AgentThinkingChunk {
                session_id: "elsewhere".into(),
                text: "word ".into(),
                elapsed_ms: 1,
            })
            .expect("Sovra reads on");
    }
    // A frame's worth at a time.
    for _ in 0..8 {
        settle(cx);
    }
    assert_eq!(life.events.len(), 0);
    assert_eq!(phase(cx), Phase::Closed);
    assert_eq!(life.shutdowns(), 0);
}

#[gpui_kit::test]
fn a_phone_and_development_mode_are_told_the_window_is_closed(cx: &mut TestAppContext) {
    const ID: DeviceId = DeviceId([1; 32]);
    let life = Life::working(cx);
    life.send(
        Event::RemoteControl(Box::new(RemoteEvent::State(RemoteState {
            generation: Some(ID),
            connected_phone: Some(ID),
            session: Some(ID),
            phones: vec![PairedPhone {
                device: ID,
                name: "Test phone".into(),
            }],
            ..RemoteState::default()
        }))),
        cx,
    );
    life.send(
        Event::Development(DevelopmentEvent::State(DevelopmentState {
            enabled: true,
            generation: Some("one".into()),
            error: None,
            connection_command: String::new(),
        })),
        cx,
    );
    close_and_keep(cx);
    life.sent();
    let deadline = std::time::Instant::now() + Duration::from_secs(3);
    life.send(
        Event::RemoteControl(Box::new(RemoteEvent::UiRequest {
            generation: ID,
            phone: ID,
            session: ID,
            request_id: 1,
            revision: None,
            request: UiRequest::Inspect {},
            deadline,
        })),
        cx,
    );
    life.send(
        Event::Development(DevelopmentEvent::UiRequest {
            generation: "one".into(),
            request_id: 2,
            request: UiRequest::Screenshot {},
            deadline,
        }),
        cx,
    );
    let replies: Vec<String> = life
        .sent()
        .into_iter()
        .filter_map(|sent| match sent {
            Command::RemoteControl(RemoteCommand::UiReply {
                request_id: 1,
                result: Err(failure),
                ..
            }) => {
                // The code every phone knows, plus the flag that tells a closed
                // window from revoked access.
                assert_eq!(
                    failure.code,
                    sovra_core::remote_control::ErrorCode::Disabled
                );
                assert_eq!(
                    failure.detail,
                    Some(sovra_core::remote_control::ErrorDetail::WINDOW_CLOSED)
                );
                Some(failure.message)
            }
            Command::Development(DevelopmentCommand::UiReply {
                request_id: 2,
                result: Err(message),
                ..
            }) => Some(message),
            _ => None,
        })
        .collect();
    assert_eq!(replies.len(), 2, "both are answered: {replies:?}");
    assert!(
        replies
            .iter()
            .all(|reply| reply.starts_with("Sovra's window is closed"))
    );
    assert_eq!(window_count(cx), 0, "asking does not open it");
}

const PHONE: DeviceId = DeviceId([1; 32]);

fn phone_request(
    life: &Life,
    revision: Option<&serde_json::Value>,
    request: UiRequest,
    cx: &mut TestAppContext,
) -> serde_json::Value {
    life.sent();
    life.send(
        Event::RemoteControl(Box::new(RemoteEvent::UiRequest {
            generation: PHONE,
            phone: PHONE,
            session: PHONE,
            request_id: 1,
            revision: revision.map(|revision| revision.as_str().expect("text").to_owned()),
            request,
            deadline: std::time::Instant::now() + Duration::from_secs(30),
        })),
        cx,
    );
    let sent = life.sent();
    assert!(
        !sent.iter().any(|sent| matches!(sent, Command::Shutdown)),
        "a phone ended Sovra"
    );
    sent.into_iter()
        .find_map(|sent| match sent {
            Command::RemoteControl(RemoteCommand::UiReply { result, .. }) => Some(result),
            _ => None,
        })
        .expect("the phone is answered")
        .expect("the input was delivered")
}

/// Looks first, as a phone does: an input without a fresh look is refused before it
/// reaches any control, and would prove nothing.
fn phone_presses(life: &Life, label: Option<&str>, key: &str, cx: &mut TestAppContext) {
    draw(cx, |_, _| {});
    let seen = phone_request(life, None, UiRequest::Inspect {}, cx);
    let request = match label {
        Some(label) => {
            let found = seen["elements"]
                .as_array()
                .expect("elements")
                .iter()
                .filter(|element| element["role"] == "Button" && element["label"] == label)
                .filter_map(|element| element["target"].as_str())
                .next_back()
                .unwrap_or_else(|| panic!("{label} is among {}", seen["elements"]));
            UiRequest::Click {
                target: found.to_owned(),
            }
        }
        None => UiRequest::Key { key: key.into() },
    };
    phone_request(life, Some(&seen["revision"]), request, cx);
    settle(cx);
}

/// A phone works the real controls, so it must not be able to end Sovra for the
/// person at the computer, nor answer the question for them.
#[gpui_kit::test]
fn a_phone_cannot_quit_sovra(cx: &mut TestAppContext) {
    let life = Life::working(cx);
    life.send(
        Event::RemoteControl(Box::new(RemoteEvent::State(RemoteState {
            generation: Some(PHONE),
            connected_phone: Some(PHONE),
            session: Some(PHONE),
            phones: vec![PairedPhone {
                device: PHONE,
                name: "Test phone".into(),
            }],
            ..RemoteState::default()
        }))),
        cx,
    );
    phone_presses(&life, None, "secondary-q", cx);
    assert_eq!(phase(cx), Phase::Open);
    assert!(!shows("leaving-heading", cx));
    // The person has the question open; the phone presses its buttons.
    press_close(cx);
    for label in ["Quit Sovra", "Keep working"] {
        phone_presses(&life, Some(label), "", cx);
        assert_eq!(phase(cx), Phase::Open, "{label}");
        assert!(shows("leaving-heading", cx), "{label} waits for the person");
    }
    phone_presses(&life, None, "enter", cx);
    assert_eq!(phase(cx), Phase::Open);
    click("leaving-keep-working", cx);
    assert_eq!(phase(cx), Phase::Closed, "the person can");
}

/// Tab until `id` has the keyboard.
fn tab_to(id: &'static str, cx: &mut TestAppContext) {
    for _ in 0..8 {
        press("tab", cx);
        if draw(cx, |window, _| window.find(id).focused() == Some(true)) {
            return;
        }
    }
    panic!("Tab never reaches {id}");
}

#[gpui_kit::test]
fn enter_does_what_the_focused_button_says_in_every_question(cx: &mut TestAppContext) {
    let life = Life::working(cx);
    life.send(ready(), cx);
    let ask = |question: &str, cx: &mut TestAppContext| {
        match question {
            "close" => press_close(cx),
            "quit" => press("secondary-q", cx),
            _ => click("update-ready-pill", cx),
        }
        assert!(shows("leaving-heading", cx), "{question}");
        life.sent();
    };
    for question in ["close", "quit", "update"] {
        ask(question, cx);
        tab_to("leaving-cancel", cx);
        press("enter", cx);
        assert_eq!(phase(cx), Phase::Open, "{question}");
        assert!(!shows("leaving-heading", cx), "{question}: cancelled");
        assert_eq!(life.shutdowns(), 0, "{question}");
    }
    ask("update", cx);
    tab_to("leaving-update", cx);
    press("enter", cx);
    assert!(
        life.sent()
            .iter()
            .any(|sent| matches!(sent, Command::Updates(UpdateCommand::Install)))
    );
    ask("close", cx);
    tab_to("leaving-stop", cx);
    press("enter", cx);
    assert_eq!(life.shutdowns(), 1);
    assert_eq!(phase(cx), Phase::Quitting);
}

#[gpui_kit::test]
fn enter_on_stop_quits_and_enter_alone_keeps_working(cx: &mut TestAppContext) {
    let life = Life::working(cx);
    press_close(cx);
    press("enter", cx);
    assert_eq!(phase(cx), Phase::Closed, "the main button, as it is marked");
    life.send(Event::Presence(PresenceEvent::Show { request_id: 1 }), cx);
    life.sent();
    press("secondary-q", cx);
    tab_to("leaving-stop", cx);
    press("enter", cx);
    assert_eq!(life.shutdowns(), 1);
}

#[gpui_kit::test]
fn quit_says_that_closing_the_window_lets_the_work_carry_on(cx: &mut TestAppContext) {
    let life = Life::working(cx);
    press("secondary-q", cx);
    assert_eq!(label("leaving-keep-working", cx), "Close window");
    let text = label("leaving-text", cx);
    assert!(text.contains("close the window instead: opening Sovra shows it again"));
    click("leaving-keep-working", cx);
    assert_eq!(phase(cx), Phase::Closed);
    assert_eq!(life.shutdowns(), 0);
}

#[gpui_kit::test]
fn what_closing_does_is_a_readable_page_at_every_size(cx: &mut TestAppContext) {
    for mode in [ThemeMode::Dark, ThemeMode::Light] {
        for (width, height, scale) in [(640., 420., 100), (2560., 1440., 100), (640., 420., 200)] {
            let mut life = Life::working(cx);
            let window = only_window(cx);
            click("chat-composer-input", cx);
            type_in("/keep-working", cx);
            press("enter", cx);
            assert!(shows("chat-skill-help", cx));
            click("help-open-action", cx);
            cx.update(|cx| {
                Theme::change(mode, None, cx);
                design::set_interface_scale(InterfaceScale::from_percent(scale), cx);
            });
            VisualTestContext::from_window(window, cx).simulate_resize(size(px(width), px(height)));
            draw(cx, |_, _| {});
            draw(cx, |window, cx| {
                for _ in 0..40 {
                    if window.find("settings-stop-and-quit").visible() {
                        break;
                    }
                    window.scroll(
                        "settings-sections",
                        ScrollDelta::Pixels(point(px(0.), px(-30.))),
                        cx,
                    );
                    window.render_frame(cx);
                }
                let found = window.find("settings-stop-and-quit");
                assert!(
                    found.visible() && found.bounds().right() <= px(width),
                    "{mode:?} {width}x{height} {scale}%"
                );
            });
            draw(cx, |window, cx| {
                window.scroll(
                    "settings-sections",
                    ScrollDelta::Pixels(point(px(0.), px(4000.))),
                    cx,
                );
            });
            click("settings-closing-back", cx);
            assert!(shows("settings-appearance", cx));
            life.run = None;
            cx.update(|cx| design::set_interface_scale(InterfaceScale::from_percent(100), cx));
            cx.update_window(window, |_, window, _| window.remove_window())
                .expect("open");
            settle(cx);
        }
    }
}
