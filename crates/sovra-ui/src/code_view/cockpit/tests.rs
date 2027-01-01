//! What the Cockpit does with a held decision when the page or the project goes
//! away, and whose requests it notices. The decision card is not needed for these:
//! the reducer is fed directly.

use super::*;
use gpui_kit::component::Root;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AppContext as _, TestAppContext, WindowHandle, px, size};
use sovra_core::code::projects::ProjectChoice;
use sovra_core::code::{CallKind, CallState, CodeAnswer, CodeCall, CodeEvent, PermissionMode};
use sovra_core::{Command, NavTab};
use sovra_runtime::Client;

const GARDEN: &str = "/projects/garden";
const RECIPES: &str = "/projects/recipes";

fn session(number: u32, id: &str, title: &str, folder: &str) -> CodeSessionSummary {
    CodeSessionSummary {
        feature: None,
        last_active: None,
        number: Some(number),
        thinking: sovra_core::ai_tiers::ThinkingLevel::default(),
        engine: Some("claude".into()),
        agent: None,
        id: id.into(),
        title: title.into(),
        folder: folder.into(),
        mode: PermissionMode::Manual,
        model: None,
        draft: String::new(),
        archived: false,
        device: None,
        language: None,
        worktree_root: None,
        project: None,
    }
}

fn asking(call: &str, summary: &str) -> CodeCall {
    CodeCall {
        request: None,
        call_id: call.into(),
        kind: CallKind::Command,
        summary: summary.into(),
        state: CallState::Asking,
        note: None,
        output: String::new(),
        change: None,
        more_changes: Vec::new(),
    }
}

fn asks(id: &str, call: &str) -> [CodeEvent; 2] {
    [
        CodeEvent::TurnStarted {
            session_id: id.into(),
            prompt: "Go".into(),
        },
        CodeEvent::Call {
            session_id: id.into(),
            call: asking(call, "Run make bake"),
        },
    ]
}

fn allow(id: &str, call: &str) -> CodeCommand {
    CodeCommand::Answer {
        session_id: id.into(),
        call_id: call.into(),
        answer: CodeAnswer::Allow,
    }
}

/// Code on the garden, which has two sessions; the recipes have one.
fn desk(
    cx: &mut TestAppContext,
) -> (
    Entity<Shell>,
    WindowHandle<Root>,
    async_channel::Receiver<Command>,
) {
    let (client, commands, _events) = Client::loopback();
    cx.update(|cx| crate::init(client, cx));
    let mut shell = None;
    let window = cx.open_window(size(px(1280.), px(820.)), |window, cx| {
        let view = cx.new(|cx| Shell::new(0, window, cx));
        shell = Some(view.clone());
        Root::new(view, window, cx)
    });
    let shell = shell.expect("the window made its shell");
    let sessions = vec![
        session(1, "one", "Fix the login page", GARDEN),
        session(2, "two", "Write the tests", GARDEN),
        session(3, "soup", "Add a soup page", RECIPES),
    ];
    cx.update(|cx| {
        shell.update(cx, |shell, cx| {
            shell.state.code.apply(&CodeEvent::Loaded {
                sessions: sessions.clone(),
                sandboxed: false,
            });
            shell
                .state
                .code
                .apply(&CodeEvent::Opened(sessions[0].clone()));
            shell.select_tab(NavTab::Code, cx);
        });
    });
    (shell, window, commands)
}

fn happen(shell: &Entity<Shell>, events: &[CodeEvent], cx: &mut App) {
    shell.update(cx, |shell, cx| {
        for event in events {
            shell.state.code.apply(event);
        }
        cx.notify();
    });
}

fn frames(window: &mut Window, cx: &mut App) {
    for _ in 0..3 {
        window.render_frame(cx);
    }
}

/// The Code commands sent so far, without what the page asks for by itself.
fn sent(commands: &async_channel::Receiver<Command>) -> Vec<CodeCommand> {
    std::iter::from_fn(|| commands.try_recv().ok())
        .filter_map(|command| match command {
            Command::Code(
                CodeCommand::ListFolder { .. }
                | CodeCommand::Peek { .. }
                | CodeCommand::GitRefresh { .. }
                | CodeCommand::CheckEngines
                | CodeCommand::Load
                | CodeCommand::SuggestFolder { .. },
            ) => None,
            Command::Code(command) => Some(command),
            _ => None,
        })
        .collect()
}

/// Allow once for `one`, decided from the message box so the moment after the
/// screen moved does not swallow it.
fn hold_allow(shell: &Entity<Shell>, window: &mut Window, cx: &mut App) {
    let code = shell.read(cx).code_view.clone();
    code.update(cx, |view, cx| {
        view.cockpit_feed(
            Input::Decide {
                session_id: "one".into(),
                call_id: Some("c1".into()),
                commands: vec![allow("one", "c1")],
                label: "Allow once for #1 Claude".into(),
                draft: None,
                origin: rules::Origin::Box,
                stay: false,
            },
            window,
            cx,
        );
    });
}

fn open_cockpit(shell: &Entity<Shell>, window: &mut Window, cx: &mut App) {
    let code = shell.read(cx).code_view.clone();
    code.update(cx, CodeView::show_cockpit);
    frames(window, cx);
}

#[gpui_kit::test]
fn switching_project_sends_the_hold_and_clears_the_front(cx: &mut TestAppContext) {
    let (shell, window, commands) = desk(cx);
    cx.update_window(window.into(), |_, window, cx| {
        happen(&shell, &asks("one", "c1"), cx);
        open_cockpit(&shell, window, cx);
        let code = shell.read(cx).code_view.clone();
        assert_eq!(code.read(cx).cockpit_front().as_deref(), Some("one"));
        hold_allow(&shell, window, cx);
        assert!(code.read(cx).cockpit.state.hold.is_some());
        assert_eq!(sent(&commands), Vec::new(), "held, not sent");

        happen(
            &shell,
            &[CodeEvent::Projects(ProjectChoice {
                chosen: Some(RECIPES.into()),
                hidden: Vec::new(),
                ..Default::default()
            })],
            cx,
        );
        frames(window, cx);
        assert_eq!(
            sent(&commands),
            vec![allow("one", "c1")],
            "the decision belongs to the project that was left: it is sent"
        );
        let view = code.read(cx);
        assert!(view.cockpit.state.hold.is_none());
        assert_eq!(view.cockpit_front(), None, "nothing waits in the recipes");
        assert_eq!(view.cockpit.project.as_deref(), Some(RECIPES));
        assert!(window.try_find("code-cockpit-seat-soup").is_some());
        assert!(window.try_find("code-cockpit-seat-one").is_none());
    })
    .expect("the window is open");
}

#[gpui_kit::test]
fn a_request_in_another_project_is_not_an_arrival(cx: &mut TestAppContext) {
    let (shell, window, _commands) = desk(cx);
    cx.update_window(window.into(), |_, window, cx| {
        happen(&shell, &asks("one", "c1"), cx);
        open_cockpit(&shell, window, cx);
        happen(&shell, &asks("soup", "s1"), cx);
        frames(window, cx);
        let code = shell.read(cx).code_view.clone();
        let view = code.read(cx);
        assert_eq!(view.cockpit_front().as_deref(), Some("one"));
        assert_eq!(view.cockpit.state.arrival, None);
        assert_eq!(view.cockpit_waiting(cx), 1, "only the garden's own");
        assert_eq!(
            window.find("code-cockpit-elsewhere").label(),
            Some("1 needs you in another project. Show every project's sessions")
        );
        // The same request in this project is one: the screen stays and says so.
        happen(&shell, &asks("two", "t1"), cx);
        frames(window, cx);
        let view = code.read(cx);
        assert_eq!(view.cockpit_front().as_deref(), Some("one"));
        assert_eq!(
            view.cockpit
                .state
                .arrival
                .as_ref()
                .map(|arrival| &arrival.item),
            Some(&Item::Session("two".into()))
        );
    })
    .expect("the window is open");
}

#[gpui_kit::test]
fn a_request_from_chat_leaves_the_cockpit_and_sends_the_hold(cx: &mut TestAppContext) {
    let (shell, window, commands) = desk(cx);
    cx.update_window(window.into(), |_, window, cx| {
        happen(&shell, &asks("one", "c1"), cx);
        open_cockpit(&shell, window, cx);
        hold_allow(&shell, window, cx);
        assert_eq!(sent(&commands), Vec::new());
        let code = shell.read(cx).code_view.clone();
        code.update(cx, |view, cx| {
            view.carry_request("Make a page for the seed swap".into(), cx);
        });
        frames(window, cx);
        assert!(
            window.try_find("code-cockpit").is_none(),
            "the request has its own page"
        );
        assert_eq!(sent(&commands), vec![allow("one", "c1")]);
        assert!(code.read(cx).cockpit.state.hold.is_none());
    })
    .expect("the window is open");
}

#[gpui_kit::test]
fn the_cockpit_leaves_the_open_session_alone(cx: &mut TestAppContext) {
    let (shell, window, commands) = desk(cx);
    cx.update_window(window.into(), |_, window, cx| {
        happen(&shell, &asks("two", "t1"), cx);
        open_cockpit(&shell, window, cx);
        let code = shell.read(cx).code_view.clone();
        assert_eq!(code.read(cx).cockpit_front().as_deref(), Some("two"));
        assert_eq!(
            shell.read(cx).state.code.active.as_deref(),
            Some("one"),
            "the conversation page still has its own session"
        );
        assert!(
            !sent(&commands)
                .iter()
                .any(|command| matches!(command, CodeCommand::Resume { .. })),
            "coming in front is not opening"
        );
    })
    .expect("the window is open");
}

#[gpui_kit::test]
fn the_session_in_front_is_looked_into_once(cx: &mut TestAppContext) {
    let (shell, window, commands) = desk(cx);
    cx.update_window(window.into(), |_, window, cx| {
        happen(&shell, &asks("two", "t1"), cx);
        while commands.try_recv().is_ok() {}
        open_cockpit(&shell, window, cx);
        frames(window, cx);
        let asked: Vec<Command> = std::iter::from_fn(|| commands.try_recv().ok()).collect();
        let refreshes = asked
            .iter()
            .filter(|command| {
                matches!(
                    command,
                    Command::Code(CodeCommand::GitRefresh { session_id }) if session_id == "two"
                )
            })
            .count();
        assert_eq!(refreshes, 1, "{asked:?}");
        assert!(
            !asked.iter().any(|command| matches!(
                command,
                Command::Code(
                    CodeCommand::Peek { session_id } | CodeCommand::GitRefresh { session_id }
                ) if session_id == "one"
            )),
            "a seat is not opened just to be listed: {asked:?}"
        );
    })
    .expect("the window is open");
}
