//! Workflows among the skills: their group on Skills, their lines in the menu under `/`,
//! and `/<name>` sent at the computer and from a paired phone.

use super::code_phone;
use super::workflow_building::{Desk, Model, desk, frames, label, reveal, settle, there};
use gpui_kit::component::ThemeMode;
use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{TestAppContext, px};
use sovra_core::development::UiRequest;
use sovra_core::skills::{SkillEvent, Standing, WorkflowSkill, builtin_skills};
use sovra_core::workflow_desk::DeskCommand;
use sovra_core::{Event, NavTab};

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

fn tell(
    events: &async_channel::Sender<Event>,
    cx: &mut TestAppContext,
    workflows: Vec<WorkflowSkill>,
) {
    events
        .send_blocking(Event::Skills(SkillEvent::Workflows(workflows)))
        .unwrap();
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
    assert_eq!(desk.sent(), [DeskCommand::Open { id: mine.id() }]);
    assert_eq!(desk.tab(cx), NavTab::Chat);
}

#[gpui_kit::test]
fn the_menu_finds_a_workflow_and_only_sending_it_runs_it(cx: &mut TestAppContext) {
    let desk = desk(cx, (1280., 900., 100), ThemeMode::Dark);
    let morning = model("wf-1", "Morning summary");
    let arabic = model("wf-2", "ملخص الصباح");
    let chinese = model("wf-3", "每天早上的摘要");
    tell(
        &desk.events,
        cx,
        vec![
            shortcut(&morning, "morning-summary"),
            shortcut(&arabic, "my-workflow"),
            shortcut(&chinese, "my-workflow-2"),
        ],
    );
    for (words, name, model) in [
        ("/morning", "morning-summary", &morning),
        ("/Morning sum", "morning-summary", &morning),
        ("/ملخص الص", "my-workflow", &arabic),
        ("/每天", "my-workflow-2", &chinese),
    ] {
        typed(&desk, cx, words);
        let offered = first_offered(&desk, cx).unwrap_or_else(|| panic!("no menu for {words}"));
        assert_eq!(
            offered,
            format!(
                "/{name}. Workflow \"{}\". Runs when you send it",
                model.definition.title
            )
        );
        // Enter takes the line, and nothing has started.
        key(&desk, cx, "enter");
        assert_eq!(held(&desk, cx), format!("/{name}"));
        assert_eq!(desk.sent(), [], "{words}");
        // Sent, it runs, and the box is empty again.
        key(&desk, cx, "enter");
        assert_eq!(desk.sent(), [DeskCommand::Open { id: model.id() }]);
        assert_eq!(held(&desk, cx), "");
    }

    // Down to another line, and Enter takes that one instead.
    typed(&desk, cx, "/my-workflow");
    key(&desk, cx, "down");
    key(&desk, cx, "enter");
    assert_eq!(held(&desk, cx), "/my-workflow-2");
    assert_eq!(desk.sent(), []);

    // A click and Tab choose it too, and words after it stay.
    typed(&desk, cx, " for Sam");
    key(&desk, cx, "home");
    desk.with(cx, |window, cx| window.input("/morn", cx));
    key(&desk, cx, "tab");
    assert_eq!(held(&desk, cx), "/morning-summary for Sam");
    assert_eq!(desk.sent(), []);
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
        assert_eq!(desk.sent(), []);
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
    assert_eq!(desk.sent(), []);

    // Help shows it and starts nothing.
    workflow.standing = Standing::On;
    tell(&desk.events, cx, vec![workflow]);
    typed(&desk, cx, "/help morning-summary");
    key(&desk, cx, "enter");
    assert_eq!(desk.sent(), [DeskCommand::Open { id: mine.id() }]);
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
    assert_eq!(desk.sent(), []);
    show_skills(&desk, cx);
    desk.with(cx, |window, _| {
        assert!(!there(window, ("workflow-card", 0usize)));
    });
}

#[gpui_kit::test]
fn a_phone_runs_it_by_name_and_hears_why_not(cx: &mut TestAppContext) {
    let mut desk = code_phone::Desk::open(cx, 1280., 900.);
    let mine = model("wf-1", "Morning summary");
    let mut workflow = shortcut(&mine, "morning-summary");
    tell(&desk.events, cx, vec![workflow.clone()]);
    let mut send = |cx: &mut TestAppContext, text: &str| {
        let view = desk.look(cx);
        desk.phone(
            cx,
            view["revision"].as_str(),
            UiRequest::SendChat {
                chat: None,
                text: text.into(),
                expect_attachments: false,
            },
        )
        .unwrap_or_else(|failure| panic!("{text}: {failure:?}"))
    };
    let reply = send(cx, "/morning-summary now");
    assert_eq!(
        reply["notice"],
        "Nothing was started. The workflow \"Morning summary\" takes no words after its name. \
         Send /morning-summary alone to run it."
    );
    let reply = send(cx, "/morning-summary");
    assert!(reply.get("notice").is_none(), "{reply}");
    workflow.standing = Standing::Off;
    tell(&desk.events, cx, vec![workflow]);
    let mut send = |cx: &mut TestAppContext, text: &str| {
        let view = desk.look(cx);
        desk.phone(
            cx,
            view["revision"].as_str(),
            UiRequest::SendChat {
                chat: None,
                text: text.into(),
                expect_attachments: false,
            },
        )
        .unwrap_or_else(|failure| panic!("{text}: {failure:?}"))
    };
    let reply = send(cx, "/morning-summary");
    assert!(
        reply["notice"]
            .as_str()
            .is_some_and(|said| said.starts_with("This workflow is off.")),
        "{reply}"
    );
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
    assert_eq!(desk.sent(), [DeskCommand::Open { id: mine.id() }]);
}
