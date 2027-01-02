//! A workflow planned and built in the chat of a project, and what else a chat brings
//! along when it stands on a project's page and not on Chat: the pane beside it, the
//! conversation that is kept between draws, and the words nobody has sent yet.
//!
//! The runtime is a loopback, as in `workflow_watch.rs`.

#![allow(
    clippy::unwrap_used,
    reason = "headless UI fixtures fail loudly when the scripted runtime is gone"
)]

use gpui_kit::component::ThemeMode;
use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{ElementId, ScrollDelta, TestAppContext, Window, point, px};
use sovra_core::development::UiRequest;
use sovra_core::group::ContentHash;
use sovra_core::projects::{Project, ProjectBook, ProjectCommand, ProjectEvent};
use sovra_core::workflow_builder::{BuildReply, PlanId, PlanStanding};
use sovra_core::workflow_chat::{
    answer_line_id, is_workflow_chat, is_workflow_line, said_line_id, workflow_chat_id,
    workflow_chat_line, workflow_chat_thread, workflow_line_events,
};
use sovra_core::workflow_desk::{DeskEvent, PersonAt};
use sovra_core::workflow_runs::{
    QuestionKind, QuestionRow, RunRow, StartAnswer, WorkflowCommand, WorkflowEvent,
};
use sovra_core::workflows::{Answer, Occurrence, RepeatKey, RunId, WaitAbout, WaitId, Who};
use sovra_core::{ChatMessage, Command, Event, NavTab, Timestamp};

use super::workflow_building::{self, Model, add, notify, press_at, press_by_hand, step, wait};
use super::workflow_plan::{Desk, LINES, desk, label, reveal, there};
use super::workflow_running;
use super::workflow_watch::{Build, docks, steps};
use crate::nav::click_in_sidebar;
use crate::remote_control::{pair, request};

const BOX: &str = "chat-composer-input";
const SKILL: &str = "Do things on your computer for you";

fn kitchen() -> Project {
    ProjectBook::default()
        .create("kitchen", "Kitchen refit", Timestamp(1))
        .unwrap()
}

/// The page of the only project, opened from Projects as a person does.
fn open_the_project(desk: &Desk, cx: &mut TestAppContext) {
    desk.with(cx, |window, cx| {
        click_in_sidebar(window, "nav-projects", cx);
    });
    if desk.with(cx, |window, _| !there(window, ("project-card", 0usize))) {
        desk.with(cx, |window, cx| window.click("project-back", cx));
    }
    desk.with(cx, |window, cx| {
        workflow_building::reveal(window, "projects-page", ("project-card", 0usize), cx);
        window.click(("project-card", 0usize), cx);
    });
    assert_eq!(desk.tab(cx), NavTab::Projects);
}

fn in_a_project(cx: &mut TestAppContext, size: (f32, f32, u16), mode: ThemeMode) -> Desk {
    let desk = desk(cx, size, mode);
    desk.tell(cx, Event::Projects(ProjectEvent::Loaded(vec![kitchen()])));
    open_the_project(&desk, cx);
    desk
}

/// The project whose chat is open.
fn project(desk: &Desk, cx: &mut TestAppContext) -> Option<String> {
    let shell = desk.shell.clone();
    cx.update(|cx| {
        shell
            .read(cx)
            .workspace()
            .chat_project()
            .map(|project| project.id.clone())
    })
}

fn go(desk: &Desk, cx: &mut TestAppContext, tab: NavTab) {
    let shell = desk.shell.clone();
    desk.with(cx, |_, cx| {
        shell.update(cx, |shell, cx| shell.select_tab(tab, cx));
    });
}

fn open_chat(desk: &Desk, cx: &mut TestAppContext, chat: &str) {
    let (shell, chat) = (desk.shell.clone(), chat.to_owned());
    desk.with(cx, |_, cx| {
        shell.update(cx, |shell, cx| shell.select_thread(&chat, cx));
    });
}

/// Uncovers the chat where the project's tools have the page to themselves.
fn to_the_chat(desk: &Desk, cx: &mut TestAppContext) {
    if desk.with(cx, |window, _| !there(window, BOX)) {
        desk.with(cx, |window, cx| window.click("project-tools", cx));
    }
}

fn writes(desk: &Desk, cx: &mut TestAppContext, words: &str) {
    to_the_chat(desk, cx);
    desk.with(cx, |window, cx| {
        window.click(BOX, cx);
        window.press("secondary-a", cx);
        window.press("backspace", cx);
        window.input(words, cx);
    });
}

fn held(desk: &Desk, cx: &mut TestAppContext) -> String {
    desk.with(cx, |window, _| message(window))
}

fn message(window: &Window) -> String {
    window
        .find_by_label("Message Sovra")
        .value()
        .unwrap_or_default()
        .to_owned()
}

/// Presses a part of the only card, in whichever message that is.
fn press_on_the_card(desk: &Desk, cx: &mut TestAppContext, name: &'static str) {
    desk.with(cx, |window, cx| {
        for _ in 0..80 {
            window.render_frame(cx);
            // A card is numbered by its message, ten to each.
            let part = (0..4usize)
                .map(|message| ElementId::from((name, message * 10)))
                .find(|id| there(window, id.clone()));
            if let Some(id) = part {
                reveal(window, id.clone(), cx);
                // Scroll the whole button clear of the floating navigation controls.
                let part = window.find(id.clone()).bounds();
                if ["chat-jump-latest", "chat-nav-pill"]
                    .into_iter()
                    .any(|overlay| {
                        window
                            .try_find(overlay)
                            .is_some_and(|control| control.bounds().intersects(&part))
                    })
                {
                    let chat = window.find("chat-scroll-area").bounds();
                    let delta = point(px(0.), chat.top() - part.top());
                    window.scroll("chat-scroll-area", ScrollDelta::Pixels(delta), cx);
                    window.render_frame(cx);
                }
                let button = window.find(id.clone()).bounds();
                for overlay in ["chat-jump-latest", "chat-nav-pill"] {
                    if let Some(control) = window.try_find(overlay) {
                        assert!(
                            !control.bounds().intersects(&button),
                            "{name} at {button:?} is behind {overlay} {:?}",
                            control.bounds()
                        );
                    }
                }
                window.click(id, cx);
                return;
            }
            // The chat draws only what is near its end, and a small one is short.
            let area = window.find("chat-scroll-area").bounds();
            let up = point(px(0.), area.size.height * 0.5);
            window.scroll("chat-scroll-area", ScrollDelta::Pixels(up), cx);
        }
        panic!("{name} is on no card");
    });
}

fn shown(desk: &Desk, cx: &mut TestAppContext) -> bool {
    desk.with(cx, |window, _| there(window, "workflow-pane"))
}

impl Build {
    /// **Show it being built** on the card, and the workflow that answers it.
    fn is_shown_again(&self, cx: &mut TestAppContext) {
        press_on_the_card(&self.desk, cx, "workflow-plan-watch");
        self.says(cx, self.model.opened());
    }
}

/// The chats that were put into the project since this was last asked, and what was sent
/// to the helper.
fn linked_and_asked(desk: &Desk) -> (Vec<String>, Vec<(String, String)>) {
    let (mut linked, mut asked) = (Vec::new(), Vec::new());
    for command in desk.sent() {
        match command {
            Command::Projects(ProjectCommand::AddChat { id, session_id }) => {
                assert_eq!(id, "kitchen");
                linked.push(session_id);
            }
            Command::RunPrompt {
                session_id, prompt, ..
            } => asked.push((session_id, prompt)),
            _ => {}
        }
    }
    (linked, asked)
}

#[gpui_kit::test]
fn a_workflow_is_planned_and_built_in_a_projects_chat(cx: &mut TestAppContext) {
    for (size, mode) in [
        ((640., 420., 100), ThemeMode::Dark),
        ((640., 420., 200), ThemeMode::Light),
        ((1600., 1000., 100), ThemeMode::Light),
        ((2560., 1440., 200), ThemeMode::Dark),
    ] {
        let where_ = format!("{size:?} {mode:?}");
        let docked = docks(size);
        let desk = in_a_project(cx, size, mode);
        to_the_chat(&desk, cx);
        let chat = desk.session(cx);
        let _ = desk.sent();
        writes(&desk, cx, "/workflows Count my invoices");
        desk.with(cx, |window, cx| window.press("enter", cx));
        // The project has the chat before anything is said in it.
        let (linked, _) = linked_and_asked(&desk);
        assert_eq!(linked, std::slice::from_ref(&chat), "{where_}");
        assert_eq!(desk.session(cx), chat, "{where_}: it stays in this chat");
        assert_eq!(project(&desk, cx).as_deref(), Some("kitchen"), "{where_}");
        assert_eq!(held(&desk, cx), "", "{where_}: the words were taken");

        desk.shows(cx, "a", &LINES, &[]);
        press_on_the_card(&desk, cx, "workflow-plan-build");
        desk.stands(cx, "a", PlanStanding::Approved);
        assert_eq!(desk.tab(cx), NavTab::Projects, "{where_}: nobody is moved");
        let mut model = Model::new("w1", "Count my invoices", &[]);
        model.tried = false;
        let mut build = Build {
            desk,
            model,
            chat,
            plan: PlanId::new("a"),
        };
        // The pane has the place of the project's tools, whatever they were.
        build.desk.with(cx, |window, _| {
            assert!(window.find("workflow-pane").visible(), "{where_}");
            assert!(!there(window, "project-inspector"), "{where_}");
            assert_eq!(there(window, "sovra-chat-main"), docked, "{where_}");
            assert_eq!(there(window, "project-title"), docked, "{where_}");
            if docked {
                let chat = window.find("sovra-chat-main").bounds();
                let pane = window.find("side-pane").bounds();
                assert!(chat.right() <= pane.left() + px(1.), "{where_}");
                assert_eq!(
                    window.find_by_label("Message Sovra").focused(),
                    Some(true),
                    "{where_}: nobody's typing is cut off"
                );
            }
        });
        build.draft(cx);
        for edit in steps() {
            build.helper(cx, edit);
        }
        // Put away while it is being built, it comes back from the card.
        build.desk.with(cx, |window, cx| {
            workflow_building::press(window, "workflow-close", cx);
        });
        assert!(!shown(&build.desk, cx), "{where_}");
        build.is_shown_again(cx);
        assert!(shown(&build.desk, cx), "{where_}");
        if docked {
            // The project's own button gives the place back to the tools.
            build
                .desk
                .with(cx, |window, cx| window.click("project-tools", cx));
            build.desk.with(cx, |window, _| {
                assert!(there(window, "project-inspector"), "{where_}");
                assert!(!there(window, "workflow-pane"), "{where_}");
            });
            build.is_shown_again(cx);
            build.desk.with(cx, |window, _| {
                assert!(!there(window, "project-inspector"), "{where_}");
                assert!(there(window, "workflow-pane"), "{where_}");
            });
        }
        build.ends(cx, BuildReply::Ended);
        build.desk.with(cx, |window, cx| {
            assert!(there(window, "workflow-board"), "{where_}");
            assert_eq!(
                label(window, "workflow-status"),
                "1 thing to fill in",
                "{where_}"
            );
            workflow_building::press(window, "workflow-status-go", cx);
        });
        assert!(
            build
                .desk
                .with(cx, |window, _| there(window, "workflow-step-editor")),
            "{where_}: the pane works here"
        );
        // In a small window the open step has scrolled the top of the pane away.
        build.desk.with(cx, |window, cx| {
            workflow_building::press(window, "workflow-close", cx);
        });
        // Its own Close leads back to the project's chat, and Enter would send.
        build.desk.with(cx, |window, _| {
            assert!(!there(window, "workflow-pane"), "{where_}");
            assert!(there(window, "project-title"), "{where_}");
            assert_eq!(
                window.find_by_label("Message Sovra").focused(),
                Some(true),
                "{where_}"
            );
        });
        assert_eq!(build.desk.session(cx), build.chat, "{where_}");
        // **Open the workflow** leads to the workflow's own chat, as from any other. The
        // plan is still in the project.
        press_on_the_card(&build.desk, cx, "workflow-plan-open");
        assert!(shown(&build.desk, cx), "{where_}");
        assert_eq!(build.desk.tab(cx), NavTab::Chat, "{where_}");
        assert!(is_workflow_chat(&build.desk.session(cx)), "{where_}");
        assert_eq!(project(&build.desk, cx), None, "{where_}");
        // In a small window the pane covers the sidebar, too.
        build.desk.with(cx, |window, cx| {
            workflow_building::press(window, "workflow-close", cx);
        });
        open_the_project(&build.desk, cx);
        assert_eq!(build.desk.session(cx), build.chat, "{where_}");
        build.close(cx);
    }
}

#[gpui_kit::test]
fn a_pane_left_in_a_project_is_not_drawn_on_its_other_pages(cx: &mut TestAppContext) {
    let desk = in_a_project(cx, (1600., 1000., 100), ThemeMode::Dark);
    let chat = desk.session(cx);
    desk.shows(cx, "a", &LINES, &[]);
    press_on_the_card(&desk, cx, "workflow-plan-build");
    desk.stands(cx, "a", PlanStanding::Approved);
    assert!(shown(&desk, cx));
    // All projects: there is no chat to stand beside.
    desk.with(cx, |window, cx| window.click("project-back", cx));
    assert!(!shown(&desk, cx));
    go(&desk, cx, NavTab::Skills);
    assert!(!shown(&desk, cx));
    // Back in the project it is there again, beside the same chat.
    open_chat(&desk, cx, &chat);
    assert_eq!(desk.tab(cx), NavTab::Projects);
    assert!(shown(&desk, cx));
}

/// What stands in the chat on screen, from the top down, with who wrote it.
fn conversation(desk: &Desk, cx: &mut TestAppContext) -> Vec<String> {
    desk.with(cx, |window, _| {
        let mut lines: Vec<_> = (0..12usize)
            .flat_map(|at| [("assistant-answer", at), ("user-text", at)])
            .filter_map(|line| window.try_find(line))
            .map(|line| {
                (
                    line.bounds().top(),
                    line.label().unwrap_or_default().to_owned(),
                )
            })
            .collect();
        lines.sort_by(|one, other| f32::from(one.0).total_cmp(&f32::from(other.0)));
        lines.into_iter().map(|(_, words)| words).collect()
    })
}

/// A run of a workflow, and what it says and asks in chats as the runtime tells it.
struct Talk<'a> {
    build: &'a Build,
    run: RunId,
}

impl Talk<'_> {
    fn hears(&self, cx: &mut TestAppContext, event: WorkflowEvent) {
        self.build.desk.tell(cx, Event::Workflow(event));
    }

    /// The runtime tells of a line in `chat`, and tells of it twice.
    fn line(
        &self,
        cx: &mut TestAppContext,
        (chat, id): (&str, String),
        words: &str,
        after: Option<&str>,
    ) {
        let workflow = self.build.model.id();
        let line: ChatMessage = workflow_chat_line(&workflow, id, words, Timestamp(5));
        for _ in 0..2 {
            let mut known = workflow_chat_thread(&workflow, "Count my invoices", Timestamp(1));
            chat.clone_into(&mut known.id);
            for event in workflow_line_events(known, &line, after) {
                self.build.desk.tell(cx, event);
            }
        }
    }

    fn question(&self, chat: Option<&str>) -> QuestionRow {
        QuestionRow {
            run: self.run.clone(),
            workflow: self.build.model.id(),
            title: "Count my invoices".to_owned(),
            wait: WaitId {
                step: step("ask"),
                occurrence: Occurrence::default(),
                about: WaitAbout::Question { round: 1 },
            },
            words: "Shall I go on?".to_owned(),
            kind: QuestionKind::YesOrNo,
            covers: None,
            expires_at: None,
            when_expired: None,
            answer_goes_to: None,
            who: vec![Who::Me],
            asked_next: Vec::new(),
            content: ContentHash([7; 32]),
            trial: false,
            chat: chat.map(str::to_owned),
        }
    }

    /// The questions that wait, and that the run is going.
    fn waits(&self, cx: &mut TestAppContext, questions: Vec<QuestionRow>) {
        let needs_you = !questions.is_empty();
        self.hears(cx, WorkflowEvent::Questions { questions, more: 0 });
        self.hears(
            cx,
            workflow_running::page(
                &self.build.model,
                vec![RunRow {
                    needs_you,
                    ..workflow_running::row(self.run.as_str(), 100)
                }],
            ),
        );
    }
}

/// Presses **Run** as a hand does and lets the run begin. Returns the chat the press gave.
fn runs_from(build: &Build, cx: &mut TestAppContext) -> Option<String> {
    let _ = build.desk.sent();
    build
        .desk
        .with(cx, |window, cx| press_by_hand(window, "workflow-run", cx));
    let (press, chat) = build
        .desk
        .sent()
        .into_iter()
        .find_map(|command| match command {
            Command::Workflow(WorkflowCommand::RunNow { press, chat, .. }) => Some((press, chat)),
            _ => None,
        })
        .unwrap();
    build.desk.tell(
        cx,
        Event::Workflow(WorkflowEvent::StartAnswered {
            workflow: build.model.id(),
            press,
            answer: StartAnswer::Started {
                run: RunId::from("r1"),
            },
        }),
    );
    let run = workflow_running::watch(&build.model, "r1", false);
    build.desk.tell(
        cx,
        Event::Workflow(workflow_running::opened(&build.model, run)),
    );
    chat
}

/// A workflow that lacks nothing, built in the chat of a project beside it.
fn built_in_the_project(cx: &mut TestAppContext) -> Build {
    let desk = in_a_project(cx, (1600., 1000., 100), ThemeMode::Dark);
    let chat = desk.session(cx);
    desk.shows(cx, "a", &LINES, &[]);
    press_on_the_card(&desk, cx, "workflow-plan-build");
    desk.stands(cx, "a", PlanStanding::Approved);
    let model = Model::new("w1", "Count my invoices", &[]);
    let mut build = Build {
        desk,
        model,
        chat,
        plan: PlanId::new("a"),
    };
    build.draft(cx);
    build.helper(cx, add(0, notify("hello")));
    build.helper(cx, add(1, notify("ask")));
    build.helper(cx, add(2, notify("bye")));
    build.ends(cx, BuildReply::Ended);
    build
}

/// The owner's own case: what a run says and asks stands in the chat it was started in,
/// under what was said before, and takes nothing from the message that is being written.
#[gpui_kit::test]
fn a_run_talks_in_the_projects_chat_it_was_started_from(cx: &mut TestAppContext) {
    let build = built_in_the_project(cx);
    writes(&build.desk, cx, "And tomorrow I want");
    assert_eq!(runs_from(&build, cx).as_deref(), Some(build.chat.as_str()));
    let talk = Talk {
        build: &build,
        run: RunId::from("r1"),
    };
    let chat = build.chat.as_str();
    talk.line(cx, (chat, "said-hello".to_owned()), "Hello", None);
    let question = talk.question(Some(chat));
    talk.line(cx, (chat, question.line_id()), &question.words, None);
    talk.waits(cx, vec![question.clone()]);
    // It is asked once, with its answers, and the line in the chat waits for that.
    let yes = ElementId::from("workflow-question-0-yes");
    build.desk.with(cx, |window, _| {
        assert!(window.find(yes.clone()).visible());
        let card = window.find(("workflow-question", 0usize)).bounds();
        let area = window.find("sovra-chat-main").bounds();
        assert!(card.left() >= area.left() && card.right() <= area.right());
        assert_eq!(
            label(window, "workflow-status"),
            "Waiting for you in the chat"
        );
    });
    let said = conversation(&build.desk, cx);
    assert_eq!(said.last().map(String::as_str), Some("Hello"), "{said:?}");

    let _ = build.desk.sent();
    build
        .desk
        .with(cx, |window, cx| press_by_hand(window, yes.clone(), cx));
    let answered = build.desk.sent().into_iter().any(|command| {
        matches!(
            command,
            Command::Workflow(WorkflowCommand::Answer {
                answer: Answer::Yes,
                by: PersonAt::ThisComputer,
                ..
            })
        )
    });
    assert!(answered);
    talk.hears(
        cx,
        WorkflowEvent::Answered {
            run: question.run.clone(),
            wait: question.wait.clone(),
        },
    );
    talk.waits(cx, Vec::new());
    // What follows may be told first: the answer stands under its question all the same.
    talk.line(cx, (chat, "said-bye".to_owned()), "All done", None);
    talk.line(
        cx,
        (chat, answer_line_id(&question.run, &question.wait)),
        "You said yes.",
        Some(&question.line_id()),
    );
    let said = conversation(&build.desk, cx);
    assert_eq!(
        said[said.len() - 4..],
        ["Hello", "Shall I go on?", "You answered: Yes", "All done"],
        "{said:?}"
    );
    // It looks like the person's own words, at the right, and what the workflow says
    // after it has its name again. Underneath it is a line of the workflow: no AI is
    // sent it as a message.
    build.desk.with(cx, |window, _| {
        let at = |words: &str| {
            (0..12usize)
                .find(|at| {
                    window
                        .try_find(("user-text", *at))
                        .is_some_and(|line| line.label() == Some(words))
                })
                .expect("it is in the chat")
        };
        let answer = at("You answered: Yes");
        let bubble = window.find(("user-bubble", answer)).bounds();
        let said = window.find(("assistant-answer", answer + 1)).bounds();
        assert!(bubble.left() > said.center().x, "{bubble:?} {said:?}");
        assert!(there(window, ("team-speaker", answer + 1)));
        assert!(!there(window, ("copy-user-message", answer)));
    });
    let kept = {
        let shell = build.desk.shell.clone();
        cx.update(|cx| shell.read(cx).workspace().messages.clone())
    };
    let kept = kept
        .iter()
        .find(|line| line.text == "You said yes.")
        .unwrap();
    assert!(is_workflow_line(kept), "{kept:?}");
    assert!(
        !build
            .desk
            .sent()
            .iter()
            .any(|command| matches!(command, Command::RunPrompt { .. }))
    );
    build.desk.with(cx, |window, _| {
        assert!(!there(window, yes.clone()));
        assert!(!there(window, "workflow-answered"), "the chat says it");
    });
    assert_eq!(held(&build.desk, cx), "And tomorrow I want");
    assert_eq!(build.desk.session(cx), build.chat, "nobody was moved");
    assert_eq!(project(&build.desk, cx).as_deref(), Some("kitchen"));
    build.close(cx);
}

/// A workflow says its name once, over all that one run says. The next run starts anew, or
/// its first words would read as the end of the run before.
#[gpui_kit::test]
fn every_run_starts_with_the_name_of_its_workflow(cx: &mut TestAppContext) {
    let build = built_in_the_project(cx);
    let _ = runs_from(&build, cx);
    let talk = Talk {
        build: &build,
        run: RunId::from("r1"),
    };
    let chat = build.chat.as_str();
    for (run, step) in [
        ("r1", "hello"),
        ("r1", "bye"),
        ("r2", "hello"),
        ("r2", "bye"),
    ] {
        let key = RepeatKey(ContentHash::of(step.as_bytes()));
        let line = said_line_id(&RunId::from(run), &key);
        talk.line(cx, (chat, line), step, None);
    }
    let first = {
        let shell = build.desk.shell.clone();
        cx.update(|cx| shell.read(cx).workspace().messages.len()) - 4
    };
    build.desk.with(cx, |window, _| {
        let named = |line: usize| there(window, ("team-speaker", first + line));
        assert_eq!([0, 1, 2, 3].map(named), [true, false, true, false]);
    });
    build.close(cx);
}

/// A run may ask in another chat than the one on screen: the pane says so and leads there.
#[gpui_kit::test]
fn the_pane_leads_to_the_chat_a_question_stands_in(cx: &mut TestAppContext) {
    let build = built_in_the_project(cx);
    let _ = runs_from(&build, cx);
    let talk = Talk {
        build: &build,
        run: RunId::from("r1"),
    };
    let own = workflow_chat_id(&build.model.id());
    let question = talk.question(Some(&own));
    talk.line(cx, (&own, question.line_id()), &question.words, None);
    talk.waits(cx, vec![question]);
    let yes = ElementId::from("workflow-question-0-yes");
    build.desk.with(cx, |window, cx| {
        assert!(!there(window, yes.clone()), "it is not asked here");
        assert_eq!(
            label(window, "workflow-status"),
            "Waiting for you in another chat"
        );
        press_by_hand(window, "workflow-status-go", cx);
    });
    assert_eq!(build.desk.session(cx), own);
    assert!(shown(&build.desk, cx), "the workflow came along");
    build.desk.with(cx, |window, _| {
        assert!(window.find(yes).visible());
        assert_eq!(
            label(window, "workflow-status"),
            "Waiting for you in the chat"
        );
    });
    build.close(cx);
}

/// A line of the conversation, as somebody reads it.
fn replies(desk: &Desk, cx: &mut TestAppContext, words: &str) {
    let session_id = desk.session(cx);
    desk.tell(
        cx,
        Event::AgentChunk {
            session_id: session_id.clone(),
            text: words.to_owned(),
        },
    );
    desk.tell(cx, Event::AgentCompleted { session_id });
}

/// Whether a reply with these words is drawn.
fn reads(desk: &Desk, cx: &mut TestAppContext, words: &str) -> bool {
    desk.with(cx, |window, _| {
        (0..8usize).any(|at| {
            window
                .try_find(("assistant-answer", at))
                .is_some_and(|reply| reply.label().is_some_and(|said| said.contains(words)))
        })
    })
}

#[gpui_kit::test]
fn the_conversation_is_drawn_again_when_it_moves_between_chat_and_a_project(
    cx: &mut TestAppContext,
) {
    for size in [(640., 420., 100), (1600., 1000., 100)] {
        let where_ = format!("{size:?}");
        let desk = desk(cx, size, ThemeMode::Dark);
        desk.tell(cx, Event::Projects(ProjectEvent::Loaded(vec![kitchen()])));
        let chat = desk.session(cx);
        replies(&desk, cx, "Said in Chat");
        assert!(reads(&desk, cx, "Said in Chat"), "{where_}");
        let area = |desk: &Desk, cx: &mut TestAppContext| {
            desk.with(cx, |window, _| window.find("chat-scroll-area").bounds())
        };
        let before = area(&desk, cx);

        // The same chat, put into the project: it stands on the project's page.
        let mut book = ProjectBook::default();
        let mut moved = book
            .create("kitchen", "Kitchen refit", Timestamp(1))
            .unwrap();
        moved.chats.push(chat.clone());
        desk.tell(cx, Event::Projects(ProjectEvent::Loaded(vec![moved])));
        assert_eq!(desk.tab(cx), NavTab::Projects, "{where_}");
        to_the_chat(&desk, cx);
        assert_eq!(desk.session(cx), chat, "{where_}");
        assert!(reads(&desk, cx, "Said in Chat"), "{where_}");
        assert_ne!(area(&desk, cx), before, "{where_}: it has another place");
        let lies_inside = |desk: &Desk, cx: &mut TestAppContext| {
            desk.with(cx, |window, _| {
                let column = window.find("sovra-chat-main").bounds();
                let area = window.find("chat-scroll-area").bounds();
                area.left() >= column.left() && area.right() <= column.right()
            })
        };
        assert!(lies_inside(&desk, cx), "{where_}");

        // What comes in while it stands there is drawn, too.
        replies(&desk, cx, "Said in the project");
        assert!(reads(&desk, cx, "Said in the project"), "{where_}");

        // A chat of its own on Chat shows nothing of it, and the way back shows all.
        desk.with(cx, |window, cx| click_in_sidebar(window, "nav-chat", cx));
        assert_eq!(desk.tab(cx), NavTab::Chat, "{where_}");
        assert_ne!(desk.session(cx), chat, "{where_}");
        assert!(!reads(&desk, cx, "Said in the project"), "{where_}");
        replies(&desk, cx, "Said somewhere else");
        open_the_project(&desk, cx);
        to_the_chat(&desk, cx);
        assert_eq!(desk.session(cx), chat, "{where_}");
        assert!(reads(&desk, cx, "Said in the project"), "{where_}");
        assert!(!reads(&desk, cx, "Said somewhere else"), "{where_}");
        desk.with(cx, |window, _| window.remove_window());
    }
}

/// A workflow asked for on its page with a project's chat open last is planned in an
/// ordinary chat, and no words are lost anywhere.
#[gpui_kit::test]
fn a_new_workflow_is_not_planned_in_a_projects_chat_from_the_workflows_page(
    cx: &mut TestAppContext,
) {
    let describe = |desk: &Desk, cx: &mut TestAppContext| {
        go(desk, cx, NavTab::Workflows);
        desk.with(cx, |window, cx| {
            window.click("workflows-say", cx);
            window.input("count my invoices", cx);
            window.press("enter", cx);
        });
    };
    for typed_in_chat in ["", "every Monday"] {
        for typed_in_the_project in ["", "Ask Malik for the quote"] {
            let where_ = format!("{typed_in_chat:?} and {typed_in_the_project:?}");
            let desk = desk(cx, (1280., 900., 100), ThemeMode::Dark);
            desk.tell(cx, Event::Projects(ProjectEvent::Loaded(vec![kitchen()])));
            let ordinary = desk.session(cx);
            writes(&desk, cx, typed_in_chat);
            open_the_project(&desk, cx);
            let of_the_project = desk.session(cx);
            assert_ne!(of_the_project, ordinary, "{where_}");
            writes(&desk, cx, typed_in_the_project);
            let _ = desk.sent();

            describe(&desk, cx);
            assert_eq!(desk.tab(cx), NavTab::Chat, "{where_}");
            assert_eq!(project(&desk, cx), None, "{where_}");
            assert_eq!(desk.session(cx), ordinary, "{where_}: the chat open before");
            // It is asked there, and what was being written there stays.
            assert_eq!(held(&desk, cx), typed_in_chat, "{where_}");
            // Nobody asked for a chat of the project.
            let asked = (ordinary, "/workflows count my invoices".to_owned());
            assert_eq!(linked_and_asked(&desk), (vec![], vec![asked]), "{where_}");
            open_the_project(&desk, cx);
            assert_eq!(desk.session(cx), of_the_project, "{where_}");
            assert_eq!(held(&desk, cx), typed_in_the_project, "{where_}");
            desk.with(cx, |window, _| window.remove_window());
        }
    }
}

/// The chat before the project was another workflow's own. The new one is planned in an
/// empty chat, and what was typed in that before is still there.
#[gpui_kit::test]
fn a_new_workflow_finds_an_empty_chat_behind_a_project_and_a_workflow(cx: &mut TestAppContext) {
    let desk = desk(cx, (1500., 1050., 100), ThemeMode::Dark);
    desk.tell(cx, Event::Projects(ProjectEvent::Loaded(vec![kitchen()])));
    let empty = desk.session(cx);
    writes(&desk, cx, "every Monday");
    let model = Model::new("w1", "Morning summary", &[add(0, wait("pause"))]);
    go(&desk, cx, NavTab::Workflows);
    desk.tell(
        cx,
        Event::WorkflowDesk(DeskEvent::Listed {
            workflows: vec![model.row()],
        }),
    );
    desk.with(cx, |window, cx| {
        let row = ("workflows-row", 0usize);
        workflow_building::reveal(window, "sovra-workflows-view", row, cx);
        window.click(row, cx);
    });
    desk.tell(cx, Event::WorkflowDesk(model.opened()));
    let own = desk.session(cx);
    assert_ne!(own, empty);
    open_the_project(&desk, cx);
    go(&desk, cx, NavTab::Workflows);
    desk.with(cx, |window, cx| {
        window.click("workflows-say", cx);
        window.input("count my invoices", cx);
        window.press("enter", cx);
    });
    assert_eq!(desk.session(cx), empty);
    assert_eq!(held(&desk, cx), "every Monday");
}

/// A skill tried from its page goes to an ordinary chat, and its words are in the box
/// of that chat also after the box was given its own draft back.
#[gpui_kit::test]
fn words_offered_from_another_page_are_not_drawn_over_by_the_chat_they_go_to(
    cx: &mut TestAppContext,
) {
    let desk = desk(cx, (1280., 900., 100), ThemeMode::Light);
    desk.tell(cx, Event::Projects(ProjectEvent::Loaded(vec![kitchen()])));
    open_the_project(&desk, cx);
    go(&desk, cx, NavTab::Skills);
    desk.with(cx, |window, cx| {
        let search = window.find_by_label("Search skills").bounds().center();
        press_at(window, search, 1, cx);
        window.input(SKILL, cx);
    });
    desk.with(cx, |window, cx| {
        let button = window.find_by_label(&format!("Try in chat: {SKILL}"));
        press_at(window, button.bounds().center(), 1, cx);
    });
    assert_eq!(desk.tab(cx), NavTab::Chat);
    assert_eq!(project(&desk, cx), None);
    assert_ne!(
        held(&desk, cx),
        "",
        "the words of the example are in the box"
    );
}

/// A phone writes into the message box of the computer. Opened from the phone, a
/// project's chat is not left under the workflow that is being built over it.
#[gpui_kit::test]
fn a_phone_that_opens_a_projects_chat_can_write_there_while_a_workflow_is_built(
    cx: &mut TestAppContext,
) {
    let desk = in_a_project(cx, (800., 600., 100), ThemeMode::Dark);
    pair(cx, &desk.events);
    to_the_chat(&desk, cx);
    let ask = |cx: &mut TestAppContext, seen: Option<&str>, action: UiRequest| {
        request(cx, &desk.events, &desk.commands, seen, action)
    };
    writes(&desk, cx, "/workflows Count my invoices");
    desk.with(cx, |window, cx| window.press("enter", cx));
    let chat = desk.session(cx);
    desk.shows(cx, "a", &LINES, &[]);
    press_on_the_card(&desk, cx, "workflow-plan-build");
    desk.stands(cx, "a", PlanStanding::Approved);
    assert!(desk.with(cx, |window, _| !there(window, "sovra-chat-main")));
    let _ = desk.sent();

    let open = UiRequest::OpenProjectChat {
        project: "kitchen".into(),
        chat: Some(chat.clone()),
    };
    let seen = ask(cx, None, UiRequest::Inspect {}).unwrap();
    assert!(seen.get("chat_project").is_none(), "it is covered");
    let opened = ask(cx, seen["revision"].as_str(), open).unwrap();
    assert_eq!(opened["chat_session"], chat);
    let seen = ask(cx, None, UiRequest::Inspect {}).unwrap();
    assert_eq!(seen["chat_project"], "kitchen");
    let send = UiRequest::SendChat {
        chat: Some(chat.clone()),
        text: "How much paint do we need?".into(),
        expect_attachments: false,
    };
    let sent = ask(cx, seen["revision"].as_str(), send).unwrap();
    assert_eq!(sent["chat_session"], chat);
}
