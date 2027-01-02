//! What the Cockpit does with a held decision when the page or the project goes
//! away, and whose requests it notices. The decision card is not needed for these:
//! the reducer is fed directly.

use super::*;
use gpui_kit::component::Root;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AppContext as _, Pixels, Size, TestAppContext, WindowHandle, size};
use sovra_core::code::projects::ProjectChoice;
use sovra_core::code::{CallKind, CallState, CodeAnswer, CodeCall, CodeEvent, PermissionMode};
use sovra_core::{Command, NavTab};
use sovra_runtime::Client;

pub(super) const GARDEN: &str = "/projects/garden";
pub(super) const RECIPES: &str = "/projects/recipes";

/// An ordinary desktop window. Its size is the window's own, which is the one
/// thing that is not taken from the design tokens.
pub(super) fn desk_size() -> Size<Pixels> {
    size(Pixels::from(1280_u32), Pixels::from(820_u32))
}

pub(super) fn session(number: u32, id: &str, title: &str, folder: &str) -> CodeSessionSummary {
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
        surface: sovra_core::code::Surface::Transcript,
    }
}

pub(super) fn asking(call: &str, summary: &str) -> CodeCall {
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

pub(super) fn asks(id: &str, call: &str) -> [CodeEvent; 2] {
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

pub(super) fn allow(id: &str, call: &str) -> CodeCommand {
    CodeCommand::Answer {
        session_id: id.into(),
        call_id: call.into(),
        answer: CodeAnswer::Allow,
    }
}

/// Code on the garden, which has two sessions; the recipes have one.
pub(super) fn desk(
    cx: &mut TestAppContext,
) -> (
    Entity<Shell>,
    WindowHandle<Root>,
    async_channel::Receiver<Command>,
) {
    desk_of(cx, desk_size(), 100)
}

/// The same in a window of `size`, at `scale` percent of the text size.
pub(super) fn desk_of(
    cx: &mut TestAppContext,
    size: Size<Pixels>,
    scale: u16,
) -> (
    Entity<Shell>,
    WindowHandle<Root>,
    async_channel::Receiver<Command>,
) {
    let (client, commands, _events) = Client::loopback();
    cx.update(|cx| {
        crate::init(client, cx);
        design::set_interface_scale(sovra_core::models::InterfaceScale::from_percent(scale), cx);
    });
    let mut shell = None;
    let window = cx.open_window(size, |window, cx| {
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

pub(super) fn happen(shell: &Entity<Shell>, events: &[CodeEvent], cx: &mut App) {
    shell.update(cx, |shell, cx| {
        for event in events {
            shell.state.code.apply(event);
        }
        cx.notify();
    });
}

pub(super) fn frames(window: &mut Window, cx: &mut App) {
    for _ in 0..3 {
        window.render_frame(cx);
    }
}

/// The Code commands sent so far, without what the page asks for by itself.
pub(super) fn sent(commands: &async_channel::Receiver<Command>) -> Vec<CodeCommand> {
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

/// The same without the saving of what a box holds: what was said to a helper.
pub(super) fn said(commands: &async_channel::Receiver<Command>) -> Vec<CodeCommand> {
    sent(commands)
        .into_iter()
        .filter(|command| !matches!(command, CodeCommand::SaveDraft { .. }))
        .collect()
}

/// Allow once for `one`, decided from the message box so the moment after the
/// screen moved does not swallow it.
pub(super) fn hold_allow(shell: &Entity<Shell>, window: &mut Window, cx: &mut App) {
    let code = shell.read(cx).code_view.clone();
    code.update(cx, |view, cx| {
        view.cockpit_feed(
            Input::Decide {
                session_id: "one".into(),
                call_id: Some("c1".into()),
                commands: vec![allow("one", "c1")],
                label: "Allow once for #1 Claude".into(),
                draft: None,
                origin: Origin::Box,
                stay: false,
            },
            window,
            cx,
        );
    });
}

pub(super) fn open_cockpit(shell: &Entity<Shell>, window: &mut Window, cx: &mut App) {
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
        // The Cockpit's own line left with its page: the page in front says it.
        // (This desk never answers Load, so the line itself waits behind
        // "Opening your sessions…"; what it will say is checked.)
        assert_eq!(
            code.read(cx).info.as_deref(),
            Some("Sent: Allow once for #1 Claude.")
        );
    })
    .expect("the window is open");
}

#[gpui_kit::test]
fn switching_project_says_what_was_sent(cx: &mut TestAppContext) {
    let (shell, window, _commands) = desk(cx);
    cx.update_window(window.into(), |_, window, cx| {
        happen(&shell, &asks("one", "c1"), cx);
        happen(&shell, &asks("soup", "s1"), cx);
        open_cockpit(&shell, window, cx);
        hold_allow(&shell, window, cx);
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
            window.find("code-cockpit-said").label(),
            Some("Sent: Allow once for #1 Claude. Now showing #3 Claude."),
            "what leaving sent is not lost behind the new project's first line"
        );
    })
    .expect("the window is open");
}

#[gpui_kit::test]
fn coming_back_checks_the_session_in_front(cx: &mut TestAppContext) {
    let (shell, window, _commands) = desk(cx);
    cx.update_window(window.into(), |_, window, cx| {
        happen(&shell, &asks("one", "c1"), cx);
        open_cockpit(&shell, window, cx);
        let code = shell.read(cx).code_view.clone();
        assert_eq!(code.read(cx).cockpit_front().as_deref(), Some("one"));
        // Nothing watches the sessions while another page is in front.
        code.update(cx, CodeView::show_agents);
        frames(window, cx);
        happen(
            &shell,
            &[CodeEvent::Archived {
                session_id: "one".into(),
            }],
            cx,
        );
        frames(window, cx);
        open_cockpit(&shell, window, cx);
        assert_eq!(
            code.read(cx).cockpit_front(),
            None,
            "the session that was in front is gone"
        );
        assert!(window.try_find("code-cockpit-seat-one").is_none());
    })
    .expect("the window is open");
}

#[gpui_kit::test]
fn a_tick_after_the_project_changed_sends_the_hold(cx: &mut TestAppContext) {
    let (shell, window, commands) = desk(cx);
    cx.update_window(window.into(), |_, window, cx| {
        happen(&shell, &asks("one", "c1"), cx);
        open_cockpit(&shell, window, cx);
        hold_allow(&shell, window, cx);
        assert_eq!(sent(&commands), Vec::new());
        // The ticker can land before the frame that notices the new project.
        happen(
            &shell,
            &[CodeEvent::Projects(ProjectChoice {
                chosen: Some(RECIPES.into()),
                hidden: Vec::new(),
                ..Default::default()
            })],
            cx,
        );
        let code = shell.read(cx).code_view.clone();
        code.update(cx, |view, cx| view.cockpit_tick(window, cx));
        assert_eq!(
            sent(&commands),
            vec![allow("one", "c1")],
            "sent, not dropped as a session that is gone"
        );
        let view = code.read(cx);
        assert!(view.cockpit.state.hold.is_none());
        assert_eq!(view.cockpit.state.note, None);
        assert_eq!(view.cockpit.project.as_deref(), Some(RECIPES));
    })
    .expect("the window is open");
}

#[gpui_kit::test]
fn a_tick_with_another_tab_in_front_moves_nothing(cx: &mut TestAppContext) {
    let (shell, window, _commands) = desk(cx);
    cx.update_window(window.into(), |_, window, cx| {
        open_cockpit(&shell, window, cx);
        let code = shell.read(cx).code_view.clone();
        assert_eq!(code.read(cx).cockpit_front(), None, "nothing waits");
        shell.update(cx, |shell, cx| shell.select_tab(NavTab::Chat, cx));
        frames(window, cx);
        happen(&shell, &asks("one", "c1"), cx);
        code.update(cx, |view, cx| view.cockpit_tick(window, cx));
        {
            let view = code.read(cx);
            assert_eq!(
                view.cockpit_front(),
                None,
                "nothing comes in front of a page that is not on screen"
            );
            assert!(
                !view.cockpit.card_focus.is_focused(window),
                "the keyboard stays with the page in front"
            );
        }
        // Back on Code the Cockpit looks again, and the request comes in front.
        shell.update(cx, |shell, cx| shell.select_tab(NavTab::Code, cx));
        frames(window, cx);
        assert_eq!(code.read(cx).cockpit_front().as_deref(), Some("one"));
    })
    .expect("the window is open");
}

#[gpui_kit::test]
fn a_hold_is_sent_when_due_with_another_tab_in_front(cx: &mut TestAppContext) {
    let (shell, window, commands) = desk(cx);
    cx.update_window(window.into(), |_, window, cx| {
        happen(&shell, &asks("one", "c1"), cx);
        open_cockpit(&shell, window, cx);
        hold_allow(&shell, window, cx);
        shell.update(cx, |shell, cx| shell.select_tab(NavTab::Chat, cx));
        frames(window, cx);
        let code = shell.read(cx).code_view.clone();
        code.update(cx, |view, cx| view.cockpit_tick(window, cx));
        assert_eq!(sent(&commands), Vec::new(), "not before its time");
        code.update(cx, |view, cx| {
            if let Some(hold) = &mut view.cockpit.state.hold {
                hold.due = Timestamp(0);
            }
            view.cockpit_tick(window, cx);
        });
        assert_eq!(sent(&commands), vec![allow("one", "c1")]);
        assert!(code.read(cx).cockpit.state.hold.is_none());
    })
    .expect("the window is open");
}

#[gpui_kit::test]
fn phone_words_go_to_the_open_session_not_the_cockpit_front(cx: &mut TestAppContext) {
    let (shell, window, commands) = desk(cx);
    cx.update_window(window.into(), |_, window, cx| {
        happen(&shell, &asks("two", "t1"), cx);
        open_cockpit(&shell, window, cx);
        let code = shell.read(cx).code_view.clone();
        assert_eq!(code.read(cx).cockpit_front().as_deref(), Some("two"));
        let open = shell
            .read(cx)
            .state
            .code
            .active_session()
            .map(|session| session.id.clone());
        assert_eq!(
            open.as_deref(),
            Some("one"),
            "what a phone's message is for"
        );
        while commands.try_recv().is_ok() {}

        // A message a phone sends: to the open session, as on every other page.
        let not_taken = code.update(cx, |view, cx| {
            view.submit_phone_code("one", "Add a seed list".into(), window, cx)
        });
        assert_eq!(not_taken, None);
        assert_eq!(
            said(&commands),
            vec![CodeCommand::Send {
                session_id: "one".into(),
                prompt: "Add a seed list".into(),
            }]
        );
        assert_eq!(code.read(cx).cockpit_front().as_deref(), Some("two"));

        // Words a phone puts in the box: the Cockpit gives way to the
        // conversation they are for, and its own session's box is not touched.
        shell.update(cx, |shell, cx| {
            shell.continue_in_code("/goal pause".into(), cx);
        });
        frames(window, cx);
        assert!(
            window.try_find("code-cockpit").is_none(),
            "the open conversation is in front"
        );
        let view = code.read(cx);
        let draft = |id: &str| {
            view.drafts
                .get(id)
                .map(|draft| draft.input.read(cx).value().to_string())
        };
        assert_eq!(draft("one").as_deref(), Some("/goal pause"));
        assert!(draft("two").is_none_or(|words| words.is_empty()));
        assert_eq!(view.cockpit_front().as_deref(), Some("two"));
        assert_eq!(said(&commands), Vec::new(), "put in the box, not sent");
    })
    .expect("the window is open");
}

#[gpui_kit::test]
fn the_first_use_page_keeps_the_keyboard_in_the_workspace(cx: &mut TestAppContext) {
    let (client, _commands, _events) = Client::loopback();
    cx.update(|cx| crate::init(client, cx));
    let mut shell = None;
    let window = cx.open_window(desk_size(), |window, cx| {
        let view = cx.new(|cx| Shell::new(0, window, cx));
        shell = Some(view.clone());
        Root::new(view, window, cx)
    });
    let shell = shell.expect("the window made its shell");
    // No project and no session yet.
    cx.update_window(window.into(), |_, window, cx| {
        shell.update(cx, |shell, cx| {
            shell.state.code.apply(&CodeEvent::Loaded {
                sessions: Vec::new(),
                sandboxed: false,
            });
            shell.select_tab(NavTab::Code, cx);
        });
        open_cockpit(&shell, window, cx);
    })
    .expect("the window is open");
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        frames(window, cx);
        assert!(
            window.try_find("code-cockpit").is_none(),
            "the first step is drawn instead of the bands"
        );
        let code = shell.read(cx).code_view.clone();
        let view = code.read(cx);
        assert!(!view.cockpit.seated);
        assert!(
            !view.cockpit.card_focus.is_focused(window),
            "the card is not drawn: it must not hold the keyboard"
        );
        assert!(
            view.focus.contains_focused(window, cx),
            "Code's shortcuts keep working before any project exists"
        );
        // Esc on the page returns the keyboard to the same place.
        code.update(cx, |view, cx| view.cockpit_step_back(window, cx));
        assert!(code.read(cx).focus.is_focused(window));
    })
    .expect("the window is open");
}
