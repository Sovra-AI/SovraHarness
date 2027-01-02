//! Follow a real Chat submission through the runtime channel and into Code.

use super::*;
use sovra_core::{
    Event,
    code::{CodeCommand, CodeEvent, projects::ProjectChoice},
    project_prep::{Action, Outcome, Request, Response},
};

const REQUEST: &str = "Find the sovra testing folder, then I want you to search the web for the latest in react prjects as I want tto start a new react project called system monitoring";
const PARENT: &str = "/home/ada/Sovra Testing";
const FOLDER: &str = "/home/ada/Sovra Testing/system-monitoring";
const NOTES: &str = "React setup guide https://react.dev/learn";

fn deliver(events: &async_channel::Sender<Event>, event: Event, cx: &mut TestAppContext) {
    events.send_blocking(event).unwrap();
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(16));
    cx.run_until_parked();
}

fn preparation(commands: &async_channel::Receiver<Command>) -> Vec<Request> {
    sent(commands)
        .into_iter()
        .filter_map(|command| match command {
            Command::PrepareProject(request) => Some(request),
            Command::RunPrompt { .. }
            | Command::RunWithFiles { .. }
            | Command::Code(
                CodeCommand::StartAgent(_)
                | CodeCommand::Send { .. }
                | CodeCommand::Open { .. }
                | CodeCommand::OpenTyped { .. }
                | CodeCommand::SuggestFolder { .. }
                | CodeCommand::Goal { .. },
            ) => {
                panic!("unexpected work before Start: {command:?}")
            }
            _ => None,
        })
        .collect()
}

fn next_step(commands: &async_channel::Receiver<Command>, action: &Action) -> u64 {
    let requests = preparation(commands);
    let [request] = requests.as_slice() else {
        panic!("expected just {action:?}, got {requests:?}");
    };
    assert_eq!(&request.action, action);
    request.id
}

fn submit(shell: &Entity<Shell>, text: &str, window: &mut Window, cx: &mut gpui_kit::App) {
    draft(shell, text, window, cx);
    window.click("composer-send-btn", cx);
    window.render_frame(cx);
}

fn ready(id: u64) -> Event {
    Event::ProjectPrepared(Response {
        id,
        result: Ok(Outcome::Ready {
            folder: FOLDER.into(),
            notes: NOTES.into(),
        }),
    })
}

fn loaded() -> Event {
    Event::Code(CodeEvent::Loaded {
        sessions: vec![],
        sandboxed: false,
    })
}

#[gpui_kit::test]
fn chat_finds_the_folder_then_researches_and_waits_for_start_with_context(cx: &mut TestAppContext) {
    let (client, commands, events) = Client::loopback();
    cx.update(|cx| crate::init(client, cx));
    let (shell, window) = open(cx, viewport(1600., 1200.));
    cx.update_window(window.into(), |_, window, cx| {
        shell.update(cx, |shell, _| {
            shell
                .state
                .record_project_request("Use large text and dark colors.");
            shell
                .state
                .record_project_result("We can show CPU usage first.");
        });
        submit(&shell, REQUEST, window, cx);
        assert_eq!(shell.read(cx).state.active_tab, NavTab::Chat);
        assert!(
            window
                .find("chat-project-preparation")
                .label()
                .unwrap()
                .contains("sovra testing")
        );
        assert_eq!(shell.read(cx).state.messages.last().unwrap().text, REQUEST);
    })
    .unwrap();
    let find = next_step(&commands, &Action::Locate("sovra testing".into()));
    deliver(
        &events,
        Event::ProjectPrepared(Response {
            id: find,
            result: Ok(Outcome::Folders(vec![PARENT.into()])),
        }),
        cx,
    );
    let research = next_step(
        &commands,
        &Action::Prepare {
            parent: Some(PARENT.into()),
            name: "system-monitoring".into(),
            query: Some("latest React project setup".into()),
        },
    );
    assert_ne!(find, research);
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(shell.read(cx).state.active_tab, NavTab::Chat);
        let preparation = window.find("chat-project-preparation");
        let label = preparation.label().unwrap();
        assert!(label.contains("Searching the web") && label.contains(PARENT));
    })
    .unwrap();

    deliver(&events, ready(research), cx);
    deliver(&events, loaded(), cx);
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.render_frame(cx);
        assert_eq!(shell.read(cx).state.active_tab, NavTab::Code);
        assert!(window.find("code-project-brief").visible());
        // Reopening New agent must keep the destination attached to this request.
        window.click("code-git-map", cx);
        window.render_frame(cx);
        window.click("code-new-agent-open", cx);
        window.render_frame(cx);
        assert!(
            window
                .find("code-project-brief")
                .label()
                .unwrap()
                .contains(FOLDER)
        );
        assert!(window.try_find("code-start-project").is_none());
        let reply = &shell.read(cx).state.messages.last().unwrap().text;
        assert!(reply.contains(FOLDER) && reply.contains(NOTES));
        assert_eq!(preparation(&commands), Vec::<Request>::new());
        reveal_inside(
            window,
            "code-new-agent",
            &"code-new-agent-start",
            1600.,
            1200.,
            cx,
        );
        window.click("code-new-agent-start", cx);
    })
    .unwrap();
    let starts = sent(&commands)
        .into_iter()
        .filter_map(|command| match command {
            Command::Code(CodeCommand::StartAgent(start)) => Some(start),
            _ => None,
        })
        .collect::<Vec<_>>();
    let [start] = starts.as_slice() else {
        panic!("expected one approved start: {starts:?}")
    };
    assert_eq!(start.folder, FOLDER);
    assert!(start.prompt.starts_with(REQUEST));
    for part in [
        "Use large text and dark colors.",
        "We can show CPU usage first.",
        NOTES,
    ] {
        assert!(
            start.prompt.contains(part),
            "missing {part} from {:?}",
            start.prompt
        );
    }
}

#[gpui_kit::test]
fn ambiguous_folder_waits_for_a_choice_and_cancel_ignores_late_research(cx: &mut TestAppContext) {
    let (client, commands, events) = Client::loopback();
    cx.update(|cx| crate::init(client, cx));
    let (shell, window) = open(cx, viewport(1280., 900.));
    cx.update_window(window.into(), |_, window, cx| {
        submit(&shell, REQUEST, window, cx);
    })
    .unwrap();
    let find = next_step(&commands, &Action::Locate("sovra testing".into()));
    deliver(
        &events,
        Event::ProjectPrepared(Response {
            id: find,
            result: Ok(Outcome::Folders(vec![
                "/other/Sovra Testing".into(),
                PARENT.into(),
            ])),
        }),
        cx,
    );
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(shell.read(cx).state.active_tab, NavTab::Chat);
        assert_eq!(preparation(&commands), Vec::<Request>::new());
        reveal_inside(
            window,
            "chat-project-preparation",
            &"chat-project-folder-1",
            1280.,
            900.,
            cx,
        );
        assert!(window.find("chat-project-folder-1").visible());
        window.click("chat-project-folder-1", cx);
        window.render_frame(cx);
    })
    .unwrap();
    let research = next_step(
        &commands,
        &Action::Prepare {
            parent: Some(PARENT.into()),
            name: "system-monitoring".into(),
            query: Some("latest React project setup".into()),
        },
    );
    cx.update_window(window.into(), |_, window, cx| {
        reveal_inside(
            window,
            "chat-project-preparation",
            &"chat-project-cancel",
            1280.,
            900.,
            cx,
        );
        assert!(window.find("chat-project-cancel").visible());
        window.click("chat-project-cancel", cx);
        window.render_frame(cx);
    })
    .unwrap();
    assert_eq!(next_step(&commands, &Action::Cancel), research);
    deliver(&events, ready(research), cx);
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(shell.read(cx).state.active_tab, NavTab::Chat);
        assert_eq!(
            shell.read(cx).composer_input.read(cx).value().as_ref(),
            REQUEST
        );
        assert!(window.try_find("chat-project-preparation").is_none());
    })
    .unwrap();
    assert_eq!(preparation(&commands), Vec::<Request>::new());
}

#[gpui_kit::test]
fn project_git_from_chat_reads_the_selected_project_without_starting_an_agent(
    cx: &mut TestAppContext,
) {
    let (client, commands, events) = Client::loopback();
    cx.update(|cx| crate::init(client, cx));
    let (shell, window) = open(cx, viewport(1280., 820.));
    cx.update_window(window.into(), |_, window, cx| {
        submit(&shell, "/project-git ", window, cx);
        assert!(window.find("chat-skill-help").visible());
        window.click("help-open-action", cx);
        window.render_frame(cx);
    })
    .unwrap();
    let mut choice = ProjectChoice::default();
    choice.choose(PARENT);
    deliver(&events, Event::Code(CodeEvent::Projects(choice)), cx);
    deliver(&events, loaded(), cx);
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.render_frame(cx);
        assert_eq!(shell.read(cx).state.active_tab, NavTab::Code);
        assert!(shell.read(cx).composer_input.read(cx).value().is_empty());
        assert!(
            window
                .find("code-git-heading")
                .label()
                .unwrap()
                .contains("Sovra Testing")
        );
    })
    .unwrap();
    let mut projects = vec![];
    for command in sent(&commands) {
        match command {
            Command::Code(CodeCommand::GitMap { project, .. }) => projects.push(project),
            Command::RunPrompt { .. }
            | Command::PrepareProject(_)
            | Command::Code(
                CodeCommand::StartAgent(_) | CodeCommand::Send { .. } | CodeCommand::Open { .. },
            ) => panic!("unexpected work for /project-git: {command:?}"),
            _ => {}
        }
    }
    assert_eq!(projects, [PARENT]);
}

/// Sovra takes a request out of the box to prepare a project, and Cancel puts it back. It
/// is no more the person's than before, when the AI wrote it.
#[gpui_kit::test]
fn cancel_gives_words_back_as_what_they_were(cx: &mut TestAppContext) {
    for typed in [true, false] {
        let (client, commands, events) = Client::loopback();
        cx.update(|cx| crate::init(client, cx));
        let (shell, window) = open(cx, viewport(1280., 900.));
        cx.update_window(window.into(), |_, window, cx| {
            draft(&shell, REQUEST, window, cx);
            if !typed {
                shell.update(cx, |shell, _| shell.put_not_typed(vec![REQUEST.into()]));
            }
            window.click("composer-send-btn", cx);
            window.render_frame(cx);
        })
        .unwrap();
        let find = next_step(&commands, &Action::Locate("sovra testing".into()));
        deliver(
            &events,
            Event::ProjectPrepared(Response {
                id: find,
                result: Ok(Outcome::Folders(vec![
                    "/other/Sovra Testing".into(),
                    PARENT.into(),
                ])),
            }),
            cx,
        );
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            reveal_inside(
                window,
                "chat-project-preparation",
                &"chat-project-cancel",
                1280.,
                900.,
                cx,
            );
            window.click("chat-project-cancel", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window.into(), |_, _, cx| {
            let shell = shell.read(cx);
            assert_eq!(shell.draft_in_the_box(cx), REQUEST);
            assert_eq!(shell.the_box_is_typed(cx), typed);
        })
        .unwrap();
    }
}
