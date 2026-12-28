//! Workflows among the skills: their group on Skills, their lines in the menu under `/`,
//! and `/<name>` sent at the computer and from a paired phone.

use super::workflow_building::{
    Desk, Model, add, desk, frames, label, reveal, settle, step, there, wait, wait_for,
};
use super::workflow_editing::{
    connect_phone, open_from_list, phone, phone_sends, show_steps, type_into, value,
};
use super::workflow_running::{everything, hear, named, opened, watch};
use gpui_kit::component::ThemeMode;
use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{KeyDownEvent, KeyUpEvent, Keystroke, PlatformInput, TestAppContext, px};
use sovra_core::development::UiRequest;
use sovra_core::pool::PoolCard;
use sovra_core::skills::{SkillEvent, Standing, WorkflowSkill, builtin_skills};
use sovra_core::workflow_desk::{DeskCommand, PersonAt};
use sovra_core::workflow_runs::{RunRow, StartAnswer, WhyNot, WorkflowCommand, WorkflowEvent};
use sovra_core::workflows::{DefinitionHash, Edit, RunId, WorkflowId};
use sovra_core::{
    AgUiWidget, ClarifyChip, Command, Event, MapPlace, NavTab, Timestamp, UiComponent,
    WorkspaceState,
};

const BOX: &str = "chat-composer-input";
const PAGE: &str = "sovra-skills-view";

fn model(id: &str, title: &str) -> Model {
    let mut model = Model::new(id, title, &[]);
    let _ = model.turned_on();
    model
}

/// What the desk tells the skills of a workflow.
fn shortcut(model: &Model, name: &str) -> WorkflowSkill {
    let view = model.view();
    let (does, more) = WorkflowSkill::sentences(&view.sentences);
    WorkflowSkill {
        id: view.id.clone(),
        name: name.into(),
        former: Vec::new(),
        title: view.definition.title.clone(),
        version: view.hash,
        standing: Standing::On,
        by_itself: false,
        does,
        more,
    }
}

/// What the `n`th press of **Run** in this window asks for.
fn press(workflow: &WorkflowSkill, n: usize, by: PersonAt) -> WorkflowCommand {
    WorkflowCommand::RunNow {
        workflow: workflow.id.clone(),
        seen: workflow.version,
        press: named("run", n),
        by,
        scheduled_too: workflow.by_itself,
        agreed: false,
        chat: None,
    }
}

/// Everything the window sends when a workflow is run by its name or from its card: it is
/// opened, its runs are asked for, and **Run** is pressed once.
fn runs(workflow: &WorkflowSkill, n: usize, by: PersonAt) -> Vec<Command> {
    vec![
        Command::WorkflowDesk(DeskCommand::Open {
            id: workflow.id.clone(),
        }),
        Command::Workflow(WorkflowCommand::ListRuns {
            workflow: workflow.id.clone(),
        }),
        Command::Workflow(press(workflow, n, by)),
    ]
}

/// What the service says to the `n`th press.
fn answered(workflow: &WorkflowSkill, n: usize, answer: StartAnswer) -> WorkflowEvent {
    WorkflowEvent::StartAnswered {
        workflow: workflow.id.clone(),
        press: named("run", n),
        answer,
    }
}

const HERE: PersonAt = PersonAt::ThisComputer;

fn tell(
    events: &async_channel::Sender<Event>,
    cx: &mut TestAppContext,
    workflows: Vec<WorkflowSkill>,
) {
    events
        .send_blocking(Event::Skills(SkillEvent::Workflows(workflows)))
        .expect("the window listens");
    settle(cx);
}

fn show_skills(desk: &Desk, cx: &mut TestAppContext) {
    let shell = desk.shell.clone();
    desk.with(cx, |_, cx| {
        shell.update(cx, |shell, cx| shell.select_tab(NavTab::Skills, cx));
    });
}

fn typed(desk: &Desk, cx: &mut TestAppContext, words: &str) {
    desk.with(cx, |window, cx| {
        window.click(BOX, cx);
        window.press("secondary-a", cx);
        window.press("backspace", cx);
        window.input(words, cx);
    });
}

fn key(desk: &Desk, cx: &mut TestAppContext, key: &str) {
    desk.with(cx, |window, cx| window.press(key, cx));
}

/// Enter that stays down a little long: it comes again and again, and is let go once.
fn hold_enter(desk: &Desk, cx: &mut TestAppContext) {
    let keystroke = Keystroke::parse("enter").expect("a key there is");
    for _ in 0..4 {
        let pressed = PlatformInput::KeyDown(KeyDownEvent {
            keystroke: keystroke.clone(),
            // On X11 a key that repeats does not say so.
            is_held: false,
            prefer_character_input: false,
        });
        desk.with(cx, |window, cx| window.dispatch_event(pressed, cx));
    }
    let let_go = PlatformInput::KeyUp(KeyUpEvent { keystroke });
    desk.with(cx, |window, cx| window.dispatch_event(let_go, cx));
}

fn held(desk: &Desk, cx: &mut TestAppContext) -> String {
    desk.with(cx, |window, _| {
        window
            .find_by_label("Message Sovra")
            .value()
            .unwrap_or_default()
            .to_owned()
    })
}

/// The first line of the menu under `/`.
fn first_offered(desk: &Desk, cx: &mut TestAppContext) -> Option<String> {
    desk.with(cx, |window, _| {
        there(window, ("skill-command", 0usize)).then(|| label(window, ("skill-command", 0usize)))
    })
}

fn notice(desk: &Desk, cx: &mut TestAppContext) -> Option<String> {
    desk.with(cx, |window, _| {
        there(window, "skill-command-notice").then(|| label(window, "skill-command-notice"))
    })
}

#[gpui_kit::test]
fn a_workflow_that_is_on_stands_on_skills_with_what_it_does_and_run(cx: &mut TestAppContext) {
    let desk = desk(cx, (1280., 900., 100), ThemeMode::Light);
    show_skills(&desk, cx);
    desk.with(cx, |window, _| {
        assert!(!there(window, "skill-filter-workflows"));
        assert!(!there(window, ("workflow-card", 0usize)));
    });

    // Its title is that of a skill of Sovra's. It still reads as somebody's workflow.
    let copied = builtin_skills()[0].friendly_card_copy().friendly_title;
    let mine = model("wf-1", &copied);
    let off = model("wf-2", "Something that is off");
    let mut second = shortcut(&off, "something-that-is-off");
    second.standing = Standing::Off;
    let first = shortcut(&mine, "copied");
    tell(&desk.events, cx, vec![first.clone(), second]);
    desk.with(cx, |window, cx| {
        let chip = label(window, "skill-filter-workflows");
        assert_eq!(chip, "Your workflows, 1");
        window.click("skill-filter-workflows", cx);
        frames(window, cx);
        let card = label(window, ("workflow-card-text", 0usize));
        assert!(
            card.starts_with(&format!("Workflow \"{copied}\"\n")),
            "{card}"
        );
        for line in &first.does {
            assert!(card.contains(line.as_str()), "{card}");
        }
        assert!(card.ends_with("In chat, send /copied"), "{card}");
        assert!(!there(window, ("workflow-card", 1usize)), "one is off");
        assert!(!there(window, ("skill-card", 0usize)), "a group of its own");
        reveal(window, PAGE, ("workflow-card-run", 0usize), cx);
        assert_eq!(
            label(window, ("workflow-card-run", 0usize)),
            format!("Run: \"{copied}\"")
        );
        window.click(("workflow-card-run", 0usize), cx);
    });
    assert_eq!(everything(&desk), runs(&first, 1, HERE));
    assert_eq!(desk.tab(cx), NavTab::Chat);

    // One with a time of its own is run now, too, and its button says so.
    hear(&desk, cx, answered(&first, 1, StartAnswer::Skipped));
    let timed = WorkflowSkill {
        by_itself: true,
        ..first
    };
    tell(&desk.events, cx, vec![timed.clone()]);
    show_skills(&desk, cx);
    desk.with(cx, |window, cx| {
        reveal(window, PAGE, ("workflow-card-run", 0usize), cx);
        assert_eq!(
            label(window, ("workflow-card-run", 0usize)),
            format!("Run now: \"{copied}\"")
        );
        window.click(("workflow-card-run", 0usize), cx);
    });
    assert_eq!(everything(&desk), runs(&timed, 2, HERE));
}

#[gpui_kit::test]
fn the_menu_finds_a_workflow_and_only_sending_it_runs_it(cx: &mut TestAppContext) {
    let desk = desk(cx, (1280., 900., 100), ThemeMode::Dark);
    let morning = model("wf-1", "Morning summary");
    let arabic = model("wf-2", "ملخص الصباح");
    let chinese = model("wf-3", "每天早上的摘要");
    let morning = shortcut(&morning, "morning-summary");
    let arabic = shortcut(&arabic, "my-workflow");
    let chinese = shortcut(&chinese, "my-workflow-2");
    tell(
        &desk.events,
        cx,
        vec![morning.clone(), arabic.clone(), chinese.clone()],
    );
    for (at, (words, name, workflow)) in [
        ("/morning", "morning-summary", &morning),
        ("/Morning sum", "morning-summary", &morning),
        ("/ملخص الص", "my-workflow", &arabic),
        ("/每天", "my-workflow-2", &chinese),
    ]
    .into_iter()
    .enumerate()
    {
        typed(&desk, cx, words);
        let offered = first_offered(&desk, cx).unwrap_or_else(|| panic!("no menu for {words}"));
        assert_eq!(
            offered,
            format!(
                "/{name}. Workflow \"{}\". Runs when you send it",
                workflow.title
            )
        );
        // Enter takes the line, and nothing has started.
        key(&desk, cx, "enter");
        assert_eq!(held(&desk, cx), format!("/{name}"));
        assert_eq!(everything(&desk), [], "{words}");
        // Sent, it runs, and the box is empty again.
        key(&desk, cx, "enter");
        assert_eq!(everything(&desk), runs(workflow, at + 1, HERE), "{words}");
        assert_eq!(held(&desk, cx), "");
        hear(&desk, cx, answered(workflow, at + 1, StartAnswer::Skipped));
    }

    // Down to another line, and Enter takes that one instead.
    typed(&desk, cx, "/my-workflow");
    key(&desk, cx, "down");
    key(&desk, cx, "enter");
    assert_eq!(held(&desk, cx), "/my-workflow-2");
    assert_eq!(everything(&desk), []);

    // A click and Tab choose it too, and words after it stay.
    typed(&desk, cx, " for Sam");
    key(&desk, cx, "home");
    desk.with(cx, |window, cx| window.input("/morn", cx));
    key(&desk, cx, "tab");
    assert_eq!(held(&desk, cx), "/morning-summary for Sam");
    assert_eq!(everything(&desk), []);
}

/// Enter takes the line, and Enter again sends it. One long press is not both.
#[gpui_kit::test]
fn enter_held_on_a_line_of_the_menu_only_takes_it(cx: &mut TestAppContext) {
    let desk = desk(cx, (1280., 900., 100), ThemeMode::Light);
    let morning = shortcut(&model("wf-1", "Morning summary"), "morning-summary");
    tell(&desk.events, cx, vec![morning.clone()]);
    typed(&desk, cx, "/morning");
    hold_enter(&desk, cx);
    assert_eq!(everything(&desk), []);
    assert_eq!(held(&desk, cx), "/morning-summary");
    // Let go and pressed again, it runs. Held, it still runs once.
    hold_enter(&desk, cx);
    assert_eq!(everything(&desk), runs(&morning, 1, HERE));
    assert_eq!(held(&desk, cx), "");

    // The same for a skill put in front of words that are there.
    let sent = |desk: &Desk| {
        std::iter::from_fn(|| desk.commands.try_recv().ok())
            .filter_map(|command| match command {
                Command::RunPrompt { prompt, .. } => Some(prompt),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    typed(&desk, cx, " three phones");
    key(&desk, cx, "home");
    desk.with(cx, |window, cx| window.input("/tabl", cx));
    hold_enter(&desk, cx);
    assert_eq!(sent(&desk), Vec::<String>::new());
    assert_eq!(held(&desk, cx), "/table three phones");
    key(&desk, cx, "enter");
    assert_eq!(sent(&desk), ["/table three phones"]);
}

#[gpui_kit::test]
fn what_cannot_run_says_why_and_the_words_stay(cx: &mut TestAppContext) {
    let desk = desk(cx, (1280., 900., 100), ThemeMode::Light);
    let mine = model("wf-1", "Morning summary");
    let mut workflow = shortcut(&mine, "morning-summary");
    workflow.former = vec!["daily-news".into()];
    tell(&desk.events, cx, vec![workflow.clone()]);
    for (words, says) in [
        (
            "/morning-summary for Sam",
            "Nothing was started. The workflow \"Morning summary\" takes no words after its \
             name. Send /morning-summary alone to run it.",
        ),
        (
            "/daily-news",
            "Nothing was started. That workflow is now called \"Morning summary\" and runs \
             with /morning-summary.",
        ),
    ] {
        typed(&desk, cx, words);
        key(&desk, cx, "enter");
        assert_eq!(notice(&desk, cx).as_deref(), Some(says));
        assert_eq!(held(&desk, cx), words);
        assert_eq!(everything(&desk), []);
    }

    // It is turned off while its name stands in the box.
    typed(&desk, cx, "/morning-summary");
    workflow.standing = Standing::Off;
    tell(&desk.events, cx, vec![workflow.clone()]);
    key(&desk, cx, "enter");
    assert_eq!(
        notice(&desk, cx).as_deref(),
        Some(
            "This workflow is off. Turn it on before you run it. Open Workflows and choose \
             \"Morning summary\"."
        )
    );
    assert_eq!(held(&desk, cx), "/morning-summary");
    workflow.standing = Standing::Deleted;
    tell(&desk.events, cx, vec![workflow.clone()]);
    key(&desk, cx, "enter");
    assert_eq!(
        notice(&desk, cx).as_deref(),
        Some("That workflow is no longer here.")
    );
    assert_eq!(everything(&desk), []);

    // Help shows it and starts nothing.
    workflow.standing = Standing::On;
    tell(&desk.events, cx, vec![workflow]);
    typed(&desk, cx, "/help morning-summary");
    key(&desk, cx, "enter");
    let shown = everything(&desk);
    assert_eq!(shown.len(), 2, "{shown:?}");
    assert_eq!(
        shown[0],
        Command::WorkflowDesk(DeskCommand::Open { id: mine.id() })
    );
    assert!(
        matches!(
            &shown[1],
            Command::Workflow(WorkflowCommand::ListRuns { .. })
        ),
        "{shown:?}"
    );
}

#[gpui_kit::test]
fn a_skill_of_that_name_is_what_runs(cx: &mut TestAppContext) {
    let desk = desk(cx, (1280., 900., 100), ThemeMode::Light);
    let mine = model("wf-1", "Schedules");
    // The desk would not give this name. Whoever sends it here gets the skill.
    tell(&desk.events, cx, vec![shortcut(&mine, "schedules")]);
    typed(&desk, cx, "/schedules");
    let offered = first_offered(&desk, cx).unwrap();
    assert!(!offered.contains("Workflow \""), "{offered}");
    key(&desk, cx, "enter");
    key(&desk, cx, "enter");
    assert_eq!(everything(&desk), []);
    show_skills(&desk, cx);
    desk.with(cx, |window, _| {
        assert!(!there(window, ("workflow-card", 0usize)));
    });
}

/// What the phone called "Test phone" is told when it sends `text` in its chat, and what
/// that sent on.
fn phone_says(desk: &Desk, cx: &mut TestAppContext, text: &str) -> (Option<String>, Vec<Command>) {
    let (look, _) = phone(desk, cx, None, UiRequest::Inspect {});
    let (reply, mut sent) = phone(
        desk,
        cx,
        look["revision"].as_str(),
        UiRequest::SendChat {
            chat: None,
            text: text.into(),
            expect_attachments: false,
        },
    );
    sent.extend(std::iter::from_fn(|| desk.commands.try_recv().ok()));
    sent.retain(|command| matches!(command, Command::Workflow(_) | Command::WorkflowDesk(_)));
    (reply["notice"].as_str().map(str::to_owned), sent)
}

#[gpui_kit::test]
fn a_phone_runs_it_by_name_and_hears_why_not(cx: &mut TestAppContext) {
    let desk = desk(cx, (1280., 900., 100), ThemeMode::Light);
    connect_phone(&desk, cx);
    let mine = model("wf-1", "Morning summary");
    let mut workflow = shortcut(&mine, "morning-summary");
    tell(&desk.events, cx, vec![workflow.clone()]);
    let on_phone = PersonAt::Phone {
        device: "Test phone".to_owned(),
    };
    let (notice, sent) = phone_says(&desk, cx, "/morning-summary now");
    assert_eq!(
        notice.as_deref(),
        Some(
            "Nothing was started. The workflow \"Morning summary\" takes no words after its \
             name. Send /morning-summary alone to run it."
        )
    );
    assert_eq!(sent, []);
    // It is the phone's press, by its name and on the card alike.
    let (notice, sent) = phone_says(&desk, cx, "/morning-summary");
    assert_eq!(notice, None);
    assert_eq!(sent, runs(&workflow, 1, on_phone.clone()));
    // Sent again while that is on its way, nothing more is started, and it says so.
    let (notice, sent) = phone_says(&desk, cx, "/morning-summary");
    assert!(
        notice.is_some_and(|said| said.starts_with("Nothing new was started")),
        "a phone hears that this one did nothing"
    );
    assert!(
        !sent
            .iter()
            .any(|command| matches!(command, Command::Workflow(WorkflowCommand::RunNow { .. }))),
        "{sent:?}"
    );
    hear(&desk, cx, answered(&workflow, 1, StartAnswer::Skipped));
    show_skills(&desk, cx);
    desk.with(cx, |window, cx| {
        reveal(window, PAGE, ("workflow-card-run", 0usize), cx);
    });
    let mut sent = phone_sends(&desk, cx, "Run: \"Morning summary\"");
    sent.retain(|command| matches!(command, Command::Workflow(_) | Command::WorkflowDesk(_)));
    assert_eq!(sent, runs(&workflow, 2, on_phone));

    workflow.standing = Standing::Off;
    tell(&desk.events, cx, vec![workflow]);
    let (notice, sent) = phone_says(&desk, cx, "/morning-summary");
    assert!(
        notice.is_some_and(|said| said.starts_with("This workflow is off.")),
        "a phone hears that it is off"
    );
    assert_eq!(sent, []);
}

/// What only the service knows is said where the workflow is, in the service's own words,
/// just as after a press of its own button.
#[gpui_kit::test]
fn what_came_of_it_stands_in_the_workflow(cx: &mut TestAppContext) {
    let desk = desk(cx, (1600., 1000., 100), ThemeMode::Light);
    let mine = model("wf-1", "Morning summary");
    let workflow = shortcut(&mine, "morning-summary");
    tell(&desk.events, cx, vec![workflow.clone()]);
    let send = |cx: &mut TestAppContext, n: usize| {
        typed(&desk, cx, "/morning-summary");
        key(&desk, cx, "enter");
        assert_eq!(everything(&desk), runs(&workflow, n, HERE));
        desk.tell(cx, mine.opened());
    };
    let refused = |cx: &mut TestAppContext| {
        desk.with(cx, |window, _| {
            there(window, "workflow-run-refused").then(|| label(window, "workflow-run-refused"))
        })
    };

    send(cx, 1);
    desk.with(cx, |window, _| {
        assert_eq!(label(window, "workflow-run"), "Run this workflow");
        assert_eq!(window.find("workflow-run").disabled(), Some(true));
    });
    // Sent again before there is an answer: that is one press.
    typed(&desk, cx, "/morning-summary");
    key(&desk, cx, "enter");
    let again = everything(&desk);
    assert!(
        !again
            .iter()
            .any(|command| matches!(command, Command::Workflow(WorkflowCommand::RunNow { .. }))),
        "{again:?}"
    );

    let limit = "It has run 50 times today, which is its limit.";
    let answers = [
        (
            answered(&workflow, 1, StartAnswer::Skipped),
            StartAnswer::Skipped.words(),
        ),
        (
            answered(
                &workflow,
                2,
                StartAnswer::NotRun {
                    kind: WhyNot::Limit,
                    why: limit.to_owned(),
                },
            ),
            limit.to_owned(),
        ),
        (
            WorkflowEvent::Refused(
                press(&workflow, 3, HERE).refused(WhyNot::Stopped, "All workflows are stopped."),
            ),
            "All workflows are stopped.".to_owned(),
        ),
    ];
    for (at, (event, words)) in answers.into_iter().enumerate() {
        if at > 0 {
            send(cx, at + 1);
            assert_eq!(refused(cx), None, "the last refusal is over");
        }
        hear(&desk, cx, event);
        assert_eq!(refused(cx), Some(words));
    }

    send(cx, 4);
    let run = RunId::from("r1");
    hear(
        &desk,
        cx,
        answered(&workflow, 4, StartAnswer::Started { run: run.clone() }),
    );
    assert_eq!(
        everything(&desk),
        [Command::Workflow(WorkflowCommand::OpenRun { run })]
    );
    hear(&desk, cx, opened(&mine, watch(&mine, "r1", false)));
    desk.with(cx, |window, _| {
        assert_eq!(label(window, "workflow-happened"), "It has started.");
        assert_eq!(label(window, "workflow-run-bar-words"), "Running");
    });
}

fn row(run: &str, status: &str) -> RunRow {
    RunRow {
        run: RunId::from(run),
        status: status.to_owned(),
        started_by: None,
        started_at: Some(Timestamp(1)),
        ended_at: None,
        in_progress: true,
        trial: false,
        waiting_its_turn: false,
        needs_you: false,
    }
}

fn followed(row: RunRow) -> WorkflowEvent {
    WorkflowEvent::Followed {
        rows: vec![row],
        gone: Vec::new(),
    }
}

fn go_to_chat(desk: &Desk, cx: &mut TestAppContext, chat: &str) {
    let shell = desk.shell.clone();
    desk.with(cx, |_, cx| {
        shell.update(cx, |shell, cx| shell.select_thread(chat, cx));
    });
}

fn chat_on_screen(desk: &Desk, cx: &mut TestAppContext) -> String {
    let shell = desk.shell.clone();
    cx.update(|cx| shell.read(cx).workspace().session_id.clone())
}

/// The chats the window saved and the runs it asked for news of since this was last read.
fn saved_and_followed(desk: &Desk) -> (Vec<(String, Vec<String>)>, Vec<RunId>) {
    let (mut saved, mut runs) = (Vec::new(), Vec::new());
    for command in std::iter::from_fn(|| desk.commands.try_recv().ok()) {
        match command {
            Command::SaveChatThread { thread } => {
                let says = thread.messages.into_iter().map(|line| line.text);
                saved.push((thread.id, says.collect()));
            }
            Command::FollowWorkflowRuns { runs: of } => runs.extend(of),
            _ => {}
        }
    }
    (saved, runs)
}

/// The name was sent in a chat, and running it opens another place. So the chat says what
/// came of it: in one line that changes, that is saved, and that leads to the run.
#[gpui_kit::test]
fn the_chat_says_what_came_of_the_name_in_one_line_that_leads_to_the_run(cx: &mut TestAppContext) {
    for from_a_phone in [false, true] {
        let desk = desk(cx, (1600., 1000., 100), ThemeMode::Light);
        connect_phone(&desk, cx);
        let mine = model("wf-1", "Morning [summary](https://example.com)");
        let title = "\"Morning [summary](https://example.com)\"";
        let workflow = shortcut(&mine, "morning-summary");
        tell(&desk.events, cx, vec![workflow.clone()]);
        let chat = chat_on_screen(&desk, cx);
        if from_a_phone {
            let (notice, _) = phone_says(&desk, cx, "/morning-summary");
            assert_eq!(notice, None);
        } else {
            typed(&desk, cx, "/morning-summary");
            key(&desk, cx, "enter");
        }
        desk.tell(cx, mine.opened());
        assert_ne!(chat_on_screen(&desk, cx), chat, "it opens in its own chat");
        saved_and_followed(&desk);

        let run = RunId::from("r1");
        let answer = StartAnswer::Started { run: run.clone() };
        hear(&desk, cx, answered(&workflow, 1, answer));
        let says = |words: &str| vec![(chat.clone(), vec![format!("Started {title}.{words}")])];
        assert_eq!(saved_and_followed(&desk), (says(""), vec![run.clone()]));
        let asks = RunRow {
            needs_you: true,
            ..row("r1", "Waiting for an answer.")
        };
        hear(&desk, cx, followed(asks));
        let needs_you = " Needs you. Waiting for an answer.";
        assert_eq!(saved_and_followed(&desk), (says(needs_you), Vec::new()));

        go_to_chat(&desk, cx, &chat);
        everything(&desk);
        desk.with(cx, |window, _| {
            assert_eq!(
                label(window, ("workflow-line", 0usize)),
                format!("Workflow: Started {title}.{needs_you}")
            );
            assert!(!there(window, "workflow-pane"));
            assert!(!there(window, ("workflow-line", 1usize)));
        });
        desk.with(cx, |window, cx| {
            window.click(("workflow-line-open", 0usize), cx);
        });
        let open = Command::WorkflowDesk(DeskCommand::Open {
            id: workflow.id.clone(),
        });
        assert_eq!(everything(&desk).first(), Some(&open));
        desk.tell(cx, mine.opened());
        hear(&desk, cx, opened(&mine, watch(&mine, "r1", false)));
        desk.with(cx, |window, _| assert!(there(window, "workflow-run-bar")));

        // It ends while something else is on screen.
        saved_and_followed(&desk);
        let over = RunRow {
            in_progress: false,
            ended_at: Some(Timestamp(9)),
            ..row("r1", "It finished.")
        };
        hear(&desk, cx, followed(over));
        assert_eq!(
            saved_and_followed(&desk),
            (says(" It finished."), Vec::new())
        );
        desk.with(cx, |window, _| window.remove_window());
    }
}

#[gpui_kit::test]
fn the_chat_says_why_the_name_started_nothing(cx: &mut TestAppContext) {
    let desk = desk(cx, (640., 420., 200), ThemeMode::Dark);
    let mine = model("wf-1", "Morning summary");
    let workflow = shortcut(&mine, "morning-summary");
    tell(&desk.events, cx, vec![workflow.clone()]);
    let chat = chat_on_screen(&desk, cx);
    typed(&desk, cx, "/morning-summary");
    key(&desk, cx, "enter");
    desk.tell(cx, mine.opened());
    hear(&desk, cx, answered(&workflow, 1, StartAnswer::Skipped));
    go_to_chat(&desk, cx, &chat);
    desk.with(cx, |window, _| {
        assert_eq!(
            label(window, ("workflow-line", 0usize)),
            format!(
                "Workflow: \"Morning summary\" was not started. {}",
                StartAnswer::Skipped.words()
            )
        );
        assert!(!there(window, ("workflow-line-open", 0usize)));
    });

    // The card on Skills is no name sent in a chat, and what is said beside the box is
    // not said again.
    show_skills(&desk, cx);
    desk.with(cx, |window, cx| {
        reveal(window, PAGE, ("workflow-card-run", 0usize), cx);
        window.click(("workflow-card-run", 0usize), cx);
    });
    desk.tell(cx, mine.opened());
    hear(&desk, cx, answered(&workflow, 2, StartAnswer::Skipped));
    go_to_chat(&desk, cx, &chat);
    typed(&desk, cx, "/morning-summary now");
    key(&desk, cx, "enter");
    desk.with(cx, |window, _| {
        assert!(!there(window, ("workflow-line", 1usize)));
    });
}

/// After a restart the line is there once, and goes on where it was.
#[gpui_kit::test]
fn a_line_whose_run_was_not_over_is_followed_after_a_restart(cx: &mut TestAppContext) {
    let desk = desk(cx, (640., 420., 200), ThemeMode::Dark);
    let mut state = WorkspaceState::new(77);
    let chat = state.session_id.clone();
    let (workflow, run) = (WorkflowId::from("wf-1"), RunId::from("r1"));
    state.workflow_named_in(&chat, "p1".into(), workflow.clone(), "Morning".into());
    state.apply_event(&Event::Workflow(WorkflowEvent::StartAnswered {
        workflow,
        press: "p1".into(),
        answer: StartAnswer::Started { run: run.clone() },
    }));
    saved_and_followed(&desk);
    desk.events
        .send_blocking(Event::ChatHistoryLoaded {
            threads: state.threads,
        })
        .unwrap();
    settle(cx);
    assert_eq!(saved_and_followed(&desk), (Vec::new(), vec![run]));
    let status = "It was stopped. It reached its time limit.";
    let over = RunRow {
        in_progress: false,
        ..row("r1", status)
    };
    hear(&desk, cx, followed(over));
    let says = format!("Started \"Morning\". {status}");
    assert_eq!(
        saved_and_followed(&desk),
        (vec![(chat.clone(), vec![says.clone()])], Vec::new())
    );
    go_to_chat(&desk, cx, &chat);
    desk.with(cx, |window, _| {
        assert_eq!(
            label(window, ("workflow-line", 0usize)),
            format!("Workflow: {says}")
        );
        assert!(!there(window, ("workflow-line", 1usize)));
        assert!(window.find(("workflow-line-open", 0usize)).visible());
    });
    // This window has not shown the run yet, so it asks for it.
    everything(&desk);
    desk.with(cx, |window, cx| {
        window.click(("workflow-line-open", 0usize), cx);
    });
    let sent = everything(&desk);
    for wanted in [
        Command::WorkflowDesk(DeskCommand::Open {
            id: WorkflowId::from("wf-1"),
        }),
        Command::Workflow(WorkflowCommand::OpenRun {
            run: RunId::from("r1"),
        }),
    ] {
        assert!(sent.contains(&wanted), "{sent:?}");
    }
}

/// By its name the version in use runs. What somebody is changing there meanwhile is
/// neither run nor saved nor lost.
#[gpui_kit::test]
fn it_runs_the_version_in_use_and_leaves_the_changes_alone(cx: &mut TestAppContext) {
    let desk = desk(cx, (2560., 3000., 100), ThemeMode::Light);
    let mut mine = Model::new("wf-1", "Morning summary", &[add(0, wait("pause"))]);
    let _ = mine.turned_on();
    let workflow = shortcut(&mine, "morning-summary");
    let in_use: DefinitionHash = workflow.version;
    tell(&desk.events, cx, vec![workflow.clone()]);
    let _ = mine.edit(&[Edit::ReplaceStep {
        step: step("pause"),
        with: wait_for("pause", 5),
    }]);
    assert_ne!(mine.view().hash, in_use);
    desk.open(cx, &mine);
    show_steps(&desk, cx);
    open_from_list(&desk, cx, "pause");
    desk.with(cx, |window, cx| {
        type_into(window, cx, "workflow-step-wait-for", "7");
    });
    everything(&desk);

    typed(&desk, cx, "/morning-summary");
    key(&desk, cx, "enter");
    assert_eq!(everything(&desk), runs(&workflow, 1, HERE));
    desk.tell(cx, mine.opened());
    hear(&desk, cx, answered(&workflow, 1, StartAnswer::Skipped));
    desk.with(cx, |window, _| {
        assert_eq!(
            label(window, "workflow-run-refused"),
            StartAnswer::Skipped.words()
        );
        assert_eq!(value(window, "workflow-step-wait-for"), "7");
        assert!(there(window, "workflow-step-wait-for-unsaved"));
    });
    assert_eq!(everything(&desk), []);
}

#[gpui_kit::test]
fn the_named_workflow_starts_while_words_wait_in_another(cx: &mut TestAppContext) {
    let desk = desk(cx, (2560., 3000., 100), ThemeMode::Light);
    let other = Model::new("wf-2", "Evening tidy", &[add(0, wait("pause"))]);
    let mut mine = Model::new("wf-1", "Morning summary", &[add(0, wait("pause"))]);
    let _ = mine.turned_on();
    let workflow = shortcut(&mine, "morning-summary");
    tell(&desk.events, cx, vec![workflow.clone()]);
    desk.open(cx, &other);
    show_steps(&desk, cx);
    open_from_list(&desk, cx, "pause");
    desk.with(cx, |window, cx| {
        type_into(window, cx, "workflow-step-wait-for", "7");
    });
    everything(&desk);

    typed(&desk, cx, "/morning-summary");
    key(&desk, cx, "enter");
    assert_eq!(everything(&desk), runs(&workflow, 1, HERE));
}

/// What an AI may draw in a chat with words that a press sends on, each with the control
/// that sends them. The words are the name of a workflow, and one of them does not show it.
fn drawn_with(name: &str) -> Vec<(gpui_kit::ElementId, AgUiWidget)> {
    let surface = |component| AgUiWidget::Components {
        surface_id: "drawn".into(),
        version: 1,
        components: vec![component],
    };
    let places = || UiComponent::Places {
        places: vec![MapPlace {
            name: name.into(),
            area: String::new(),
            description: String::new(),
            latitude_micro: Some(7_884_400),
            longitude_micro: Some(98_391_800),
        }],
    };
    vec![
        (
            "surface-action-0-0".into(),
            surface(UiComponent::Button {
                label: name.into(),
                action_id: "continue".into(),
                disabled: false,
            }),
        ),
        ("place-open-0-0-0".into(), surface(places())),
        ("place-pin-0-0-0".into(), surface(places())),
        (
            ("agui-chip", 0usize).into(),
            AgUiWidget::ClarifyChips {
                question: "Shall I go on?".into(),
                chips: vec![ClarifyChip {
                    label: "Yes, go on".into(),
                    prompt: name.into(),
                }],
            },
        ),
        (
            ("pool-action", 0usize).into(),
            AgUiWidget::Pool(PoolCard::Setup {
                steps: Vec::new(),
                action: name.into(),
            }),
        ),
    ]
}

/// A person presses it, but an AI wrote it. So the words go where every message of a
/// chat goes, and the runtime refuses a workflow's name there
/// (`a_schedule_and_a_prompt_do_not_start_a_workflow`).
#[gpui_kit::test]
fn what_an_ai_draws_in_a_chat_does_not_start_a_workflow(cx: &mut TestAppContext) {
    let mine = model("wf-1", "Morning summary");
    let workflow = shortcut(&mine, "morning-summary");
    let name = "/morning-summary";

    // Typed by the person, the very same words run it.
    let typing = desk(cx, (1280., 1800., 100), ThemeMode::Light);
    tell(&typing.events, cx, vec![workflow.clone()]);
    typed(&typing, cx, name);
    key(&typing, cx, "enter");
    assert_eq!(everything(&typing), runs(&workflow, 1, HERE));
    typing.with(cx, |window, _| window.remove_window());

    for (control, widget) in drawn_with(name) {
        let desk = desk(cx, (1280., 1800., 100), ThemeMode::Light);
        tell(&desk.events, cx, vec![workflow.clone()]);
        desk.events
            .send_blocking(Event::AgUiSurface {
                session_id: WorkspaceState::new(0).session_id,
                widget,
            })
            .unwrap();
        settle(cx);
        while desk.commands.try_recv().is_ok() {}
        desk.with(cx, |window, cx| window.click(control.clone(), cx));
        let sent: Vec<_> = std::iter::from_fn(|| desk.commands.try_recv().ok()).collect();
        assert!(
            !sent
                .iter()
                .any(|one| matches!(one, Command::Workflow(_) | Command::WorkflowDesk(_))),
            "{control:?}: {sent:?}"
        );
        let prompts: Vec<_> = sent
            .iter()
            .filter_map(|one| match one {
                Command::RunPrompt { prompt, .. } => Some(prompt.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(prompts, [name], "{control:?}");
        desk.with(cx, |window, _| {
            assert!(!there(window, "workflow-pane"), "{control:?}");
            window.remove_window();
        });
    }
}

#[gpui_kit::test]
fn the_group_and_the_menu_fit_every_window(cx: &mut TestAppContext) {
    for (width, height, scale) in [
        (640., 420., 100),
        (640., 420., 200),
        (1280., 820., 100),
        (2560., 1300., 100),
        (2560., 1300., 200),
    ] {
        for mode in [ThemeMode::Light, ThemeMode::Dark] {
            let context = format!("{width}x{height} at {scale} %, {mode:?}");
            let desk = desk(cx, (width, height, scale), mode);
            let long = model("wf-1", &"A title that goes on and on ".repeat(4));
            let mut first = shortcut(&long, &"a-title-that-goes-on-and-on-".repeat(3)[..64]);
            first.does = vec!["It reads every invoice in the folder and asks you. ".repeat(3); 6];
            first.more = 3;
            let mut broken = shortcut(&model("wf-2", "Broken"), "broken");
            broken.standing = Standing::CannotRun("Turn it off and on again to run it.".into());
            tell(&desk.events, cx, vec![first, broken]);
            show_skills(&desk, cx);
            desk.with(cx, |window, cx| {
                reveal(window, PAGE, "skill-filter-workflows", cx);
                window.click("skill-filter-workflows", cx);
                frames(window, cx);
                let page = window.find(PAGE).bounds();
                for index in [0usize, 1] {
                    for part in ["workflow-card", "workflow-card-run", "workflow-card-open"] {
                        if part != "workflow-card" {
                            reveal(window, PAGE, (part, index), cx);
                        }
                        let at = window.find((part, index)).bounds();
                        assert!(
                            at.left() >= page.left() - px(1.)
                                && at.right() <= page.right() + px(1.),
                            "{part} {index} at {context}: {at:?} in {page:?}"
                        );
                    }
                }
                let run = window.find(("workflow-card-run", 0usize));
                assert_ne!(run.disabled(), Some(true));
                let broken = window.find(("workflow-card-run", 1usize));
                assert_eq!(broken.disabled(), Some(true));
                assert_eq!(
                    label(window, ("workflow-card-problem", 1usize)),
                    "Turn it off and on again to run it."
                );
            });
            let shell = desk.shell.clone();
            desk.with(cx, |_, cx| {
                shell.update(cx, |shell, cx| shell.select_tab(NavTab::Chat, cx));
            });
            typed(&desk, cx, "/a-title");
            desk.with(cx, |window, _| {
                let menu = window.find("skill-command-menu").bounds();
                let line = window.find(("skill-command", 0usize)).bounds();
                assert!(
                    line.left() >= menu.left() - px(1.) && line.right() <= menu.right() + px(1.),
                    "{context}: {line:?} in {menu:?}"
                );
                assert!(menu.right() <= px(width) + px(1.), "{context}");
            });
        }
    }
}

/// The page says one number of skills, also with workflows on it.
#[gpui_kit::test]
fn skills_counts_the_workflows_in_both_places(cx: &mut TestAppContext) {
    let desk = desk(cx, (1280., 900., 100), ThemeMode::Light);
    let counts = |cx: &mut TestAppContext| {
        desk.with(cx, |window, cx| {
            frames(window, cx);
            let number = |text: String| -> Option<usize> {
                text.split(|c: char| !c.is_ascii_digit())
                    .find(|digits| !digits.is_empty())?
                    .parse()
                    .ok()
            };
            (
                number(label(window, "skills-tip")).expect("the tip says how many"),
                number(label(window, "skill-filter-all")).expect("so does All skills"),
            )
        })
    };
    show_skills(&desk, cx);
    let (ready, all) = counts(cx);
    assert_eq!(ready, all);
    let two = [("wf-1", "Water the plants"), ("wf-2", "Morning summary")]
        .map(|(id, title)| shortcut(&model(id, title), id));
    tell(&desk.events, cx, two.to_vec());
    assert_eq!(counts(cx), (ready + 2, all + 2));
}

/// Two workflows are told apart by their titles. So where a line of the menu has no room
/// for both, the title is there in full and the shortcut goes below it.
#[gpui_kit::test]
fn a_line_of_the_menu_shows_the_title_before_the_shortcut(cx: &mut TestAppContext) {
    for scale in [100, 200] {
        let mut whole: Vec<gpui_kit::Size<gpui_kit::Pixels>> = Vec::new();
        for (width, height) in [(2560., 1300.), (1280., 820.), (640., 420.)] {
            let at = format!("{width}x{height} at {scale} %");
            let desk = desk(cx, (width, height, scale), ThemeMode::Light);
            let two =
                [("wf-1", "Water the plants"), ("wf-2", "Water the garden")].map(|(id, title)| {
                    shortcut(&model(id, title), &title.to_lowercase().replace(' ', "-"))
                });
            tell(&desk.events, cx, two.to_vec());
            typed(&desk, cx, "/water");
            desk.with(cx, |window, _| {
                let menu = window.find("skill-command-menu").bounds();
                let mut above = menu.top();
                for index in [0usize, 1] {
                    let line = window.find(("skill-command", index)).bounds();
                    let title = window.find(("skill-command-title", index)).bounds();
                    let name = window.find(("skill-command-name", index)).bounds();
                    if whole.len() == index {
                        // The widest window has room for all of it, on one line.
                        whole.push(title.size);
                        assert!((name.top() - title.top()).abs() < px(8.), "{at}");
                    }
                    let full = whole[index];
                    let wraps = title.size.height > full.height * 1.5;
                    assert!(
                        wraps || title.size.width >= full.width - px(1.),
                        "{index} at {at}: the title is cut, {title:?} of {full:?}"
                    );
                    assert!(
                        name.top() >= title.bottom() - px(1.)
                            || name.left() >= title.right() - px(1.),
                        "{index} at {at}: {name:?} over {title:?}"
                    );
                    for part in [title, name] {
                        assert!(
                            part.left() >= line.left()
                                && part.right() <= line.right()
                                && part.top() >= line.top()
                                && part.bottom() <= line.bottom(),
                            "{index} at {at}: {part:?} in {line:?}"
                        );
                    }
                    assert!(line.right() <= menu.right(), "{at}: {line:?} in {menu:?}");
                    assert!(line.top() >= above, "{at}: a line over the one before");
                    above = line.bottom();
                }
            });
        }
    }
}

#[gpui_kit::test]
fn the_card_is_worked_with_the_keyboard(cx: &mut TestAppContext) {
    let desk = desk(cx, (1280., 900., 100), ThemeMode::Light);
    let mine = model("wf-1", "Morning summary");
    tell(&desk.events, cx, vec![shortcut(&mine, "morning-summary")]);
    show_skills(&desk, cx);
    desk.with(cx, |window, cx| {
        window.click("skill-filter-workflows", cx);
        frames(window, cx);
        for _ in 0..80 {
            if window.find(("workflow-card-run", 0usize)).focused() == Some(true) {
                break;
            }
            window.press("tab", cx);
            frames(window, cx);
        }
        assert_eq!(
            window.find(("workflow-card-run", 0usize)).focused(),
            Some(true)
        );
        window.press("enter", cx);
    });
    let workflow = shortcut(&mine, "morning-summary");
    assert_eq!(everything(&desk), runs(&workflow, 1, HERE));
}
