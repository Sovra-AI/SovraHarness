//! The questions a workflow waits on: the one card in the pane and in the
//! workflow's own chat, and the way there from the bell.

#![allow(
    clippy::unwrap_used,
    reason = "headless UI fixtures fail loudly when the scripted runtime is gone"
)]

use std::collections::BTreeMap;

use gpui_kit::component::ThemeMode;
use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{App, ElementId, Role, TestAppContext, Window, px};
use sovra_core::auth::AuthProvider;
use sovra_core::group::ContentHash;
use sovra_core::models::InterfaceScale;
use sovra_core::notifications::{Derived, Deriver, Inbox, NotificationEvent};
use sovra_core::workflow_chat::{workflow_chat_line, workflow_chat_thread, workflow_line_events};
use sovra_core::workflow_desk::{DeskCommand, PersonAt, WorkflowRow};
use sovra_core::workflow_runs::{
    CoveredRow, DecisionChoice, LatestRun, QuestionKind, QuestionRow, RunRow, StartAnswer, WhyNot,
    WorkflowCommand, WorkflowEvent,
};
use sovra_core::workflows::{
    Answer, Choice, FieldKind, FormField, Occurrence, RunId, Value, WaitAbout, WaitId, WhenExpired,
    Who,
};
use sovra_core::{
    AuthEvent, AuthSession, ChatThread, Command, Event, NavTab, ScreenRoute, Timestamp, VaultEvent,
};
use sovra_ui::design;

use super::notifications::hold_enter;
use super::workflow_building::{
    Desk, MODES, Model, SIZES, add, buttons_stay, check_fits, desk, frames, label, press, reveal,
    second_press, settle, step, there, wait, wheel,
};
use super::workflow_phone::{connect_phone, phone_sends};
use super::workflow_running::{asked, everything, hear, look_at, open, opened, page, row, watch};

const TALL: (f32, f32, u16) = (2560., 3000., 100);
/// The smallest window, at the usual and at twice the text size.
const SMALL: [(f32, f32, u16); 2] = [(640., 420., 100), (640., 420., 200)];

fn morning() -> Model {
    let mut model = Model::new("w1", "Morning summary", &[add(0, wait("pause"))]);
    model.turned_on();
    model
}

/// A question of `kind` that `run` waits on, asked by the step called `of`.
fn question(model: &Model, run: &str, of: &str, kind: QuestionKind) -> QuestionRow {
    QuestionRow {
        run: RunId::from(run),
        workflow: model.id(),
        title: model.definition.title.clone(),
        wait: WaitId {
            step: step(of),
            occurrence: Occurrence::default(),
            about: WaitAbout::Question { round: 1 },
        },
        words: "Move the invoice?\nIt can change: nothing".to_owned(),
        kind,
        covers: None,
        expires_at: Some(Timestamp(1_800_000_000_000)),
        when_expired: Some(WhenExpired::Refuse),
        answer_goes_to: None,
        who: vec![Who::Me],
        asked_next: Vec::new(),
        content: ContentHash([u8::try_from(run.len() + of.len()).unwrap(); 32]),
        trial: false,
        chat: None,
    }
}

fn covers() -> CoveredRow {
    CoveredRow {
        words: "Move \"a.pdf\" from \"Inbox\" into \"Paid\", replacing any file of that name."
            .to_owned(),
        places: vec![
            "Folder to move from: it can change things in \"/home/sam/Inbox\".".to_owned(),
            "Folder to move into: it can change things in \"/home/sam/Paid\".".to_owned(),
        ],
        cannot_be_undone: true,
        leaves_computer: true,
    }
}

fn ask(desk: &Desk, cx: &mut TestAppContext, questions: &[QuestionRow]) {
    hear(
        desk,
        cx,
        WorkflowEvent::Questions {
            questions: questions.to_vec(),
            more: 0,
        },
    );
}

fn answer(question: &QuestionRow, answer: Answer) -> WorkflowCommand {
    WorkflowCommand::Answer {
        run: question.run.clone(),
        wait: question.wait.clone(),
        answer,
        content: question.content,
        by: PersonAt::ThisComputer,
    }
}

fn part(at: usize, name: &str) -> ElementId {
    ElementId::Name(format!("workflow-question-{at}-{name}").into())
}

fn says(window: &Window, at: usize, name: &str) -> String {
    label(window, part(at, name))
}

/// A question that no small window has room for.
fn long(model: &Model, kind: QuestionKind) -> QuestionRow {
    let lines: Vec<String> = (1..=40)
        .map(|n| format!("Line {n} of the letter the invoice came with."))
        .collect();
    QuestionRow {
        words: lines.join("\n"),
        covers: Some(covers()),
        ..question(model, "r1", "sure", kind)
    }
}

fn is_off(window: &Window, name: &str) -> bool {
    window.find(part(0, name)).disabled() == Some(true)
}

/// What scrolls the words of a question in a window where the workflow covers its chat.
const OVER_THE_BOARD: &str = "workflow-question-words";
/// What they are in, where they are a line of a chat, and what scrolls that.
const IN_THE_CHAT: &str = "chat-workflow-questions";
const THE_CHAT: &str = "chat-scroll-area";

/// Turns the wheel to where the question starts, then down it a little
/// at a time until its end is in sight.
fn read_through(window: &mut Window, at: usize, scroller: &'static str, cx: &mut App) {
    let bounds = |window: &Window| {
        (
            window.find(part(at, "read")).bounds(),
            window.find(scroller).bounds(),
        )
    };
    frames(window, cx);
    for _ in 0..20 {
        let (text, area) = bounds(window);
        if text.top() >= area.top() - px(1.) && text.top() < area.bottom() - px(2.) {
            break;
        }
        wheel(window, scroller, area.top() - text.top(), cx);
    }
    for _ in 0..400 {
        let (text, area) = bounds(window);
        if text.bottom() <= area.bottom() + px(1.) {
            frames(window, cx);
            return;
        }
        wheel(window, scroller, -(area.size.height * 0.5), cx);
    }
    panic!("the end of the question is never in sight in {scroller}");
}

fn click(desk: &Desk, cx: &mut TestAppContext, id: ElementId) {
    desk.with(cx, |window, cx| window.click(id, cx));
}

#[gpui_kit::test]
fn a_yes_or_no_shows_exactly_what_a_yes_does_and_takes_one_press(cx: &mut TestAppContext) {
    let desk = desk(cx, TALL, ThemeMode::Dark);
    let model = morning();
    open(&desk, cx, &model);
    hear(&desk, cx, opened(&model, watch(&model, "r1", false)));
    let asks = QuestionRow {
        covers: Some(covers()),
        ..question(&model, "r1", "sure", QuestionKind::YesOrNo)
    };
    ask(&desk, cx, std::slice::from_ref(&asks));
    desk.with(cx, |window, _| {
        // Beside a chat that is in sight, the chat is where Sovra asks.
        assert!(there(window, IN_THE_CHAT));
        let card = window.find(("workflow-question", 0usize));
        assert_eq!(card.role(), Some(Role::Group));
        assert_eq!(
            card.label(),
            Some("\u{201c}Morning summary\u{201d} asks you")
        );
        // The workflow's own words are one block with an edge beside every
        // line of it, so the second line is never taken for one of Sovra's.
        // Who only hears them is told how many there are.
        let words = window.find(part(0, "words"));
        assert_eq!(words.role(), Some(Role::Blockquote));
        assert_eq!(
            words.label(),
            Some("In the workflow's words, 2 lines: Move the invoice?\nIt can change: nothing")
        );
        // What a yes does is Sovra's own account, with the real values and
        // both folders in full.
        assert_eq!(
            says(window, 0, "about"),
            "If you say yes, Sovra does exactly this:"
        );
        assert_eq!(says(window, 0, "covers"), covers().words);
        for (n, place) in covers().places.iter().enumerate() {
            assert_eq!(&says(window, 0, &format!("place-{n}")), place);
        }
        assert_eq!(says(window, 0, "final"), "This cannot be undone.");
        assert_eq!(says(window, 0, "leaves"), "This leaves this computer.");
        // One quiet phrase on screen, and what happens then for who wants to know.
        let until = says(window, 0, "until");
        assert!(
            until.starts_with("Waits until 15 January")
                && until.ends_with("If nobody answers in time, the workflow stops."),
            "{until}"
        );
        // Yes and No are the same size, and nothing is asked twice.
        let (yes, no) = (
            window.find(part(0, "yes")).bounds(),
            window.find(part(0, "no")).bounds(),
        );
        assert!((yes.size.width - no.size.width).abs() <= px(1.));
        assert!((yes.size.height - no.size.height).abs() <= px(1.));
        // All of it is on screen, so nothing has to be done first.
        assert!(!is_off(window, "yes") && !is_off(window, "no"));
        assert!(!there(window, part(0, "read-first")));
        // It is not a try, so there is no way to hurry its time along.
        assert!(!there(window, part(0, "skip")));
        assert!(!there(window, part(0, "trial")));
    });
    click(&desk, cx, part(0, "yes"));
    assert_eq!(asked(&desk), [answer(&asks, Answer::Yes)]);
    // One press is one answer.
    desk.with(cx, |window, cx| {
        assert_eq!(says(window, 0, "sending"), "Sending your answer…");
        assert_eq!(window.find(part(0, "no")).disabled(), Some(true));
        window.click(part(0, "no"), cx);
    });
    assert_eq!(asked(&desk), []);
    hear(
        &desk,
        cx,
        WorkflowEvent::Answered {
            run: asks.run.clone(),
            wait: asks.wait.clone(),
        },
    );
    ask(&desk, cx, &[]);
    desk.with(cx, |window, _| {
        assert!(!there(window, ("workflow-question", 0_usize)));
        assert!(there(window, "workflow-answered"));
    });

    // No is one press as well.
    ask(&desk, cx, std::slice::from_ref(&asks));
    click(&desk, cx, part(0, "no"));
    assert_eq!(asked(&desk), [answer(&asks, Answer::No)]);
}

#[gpui_kit::test]
fn a_long_question_is_read_to_its_end_before_a_yes(cx: &mut TestAppContext) {
    for size in SMALL {
        let desk = desk(cx, size, ThemeMode::Dark);
        let model = morning();
        open(&desk, cx, &model);
        let asks = long(&model, QuestionKind::YesOrNo);
        ask(&desk, cx, std::slice::from_ref(&asks));
        desk.with(cx, |window, cx| {
            assert!(is_off(window, "yes"), "{size:?}");
            assert!(!is_off(window, "no"), "{size:?}: No never waits");
            // Said on the way down, and in words too where there is room for them.
            assert_eq!(says(window, 0, "more"), "Read to the end first");
            assert_eq!(there(window, part(0, "read-first")), size.2 == 100);

            read_through(window, 0, OVER_THE_BOARD, cx);
        });
        desk.with(cx, |window, cx| {
            assert!(!is_off(window, "yes"), "{size:?}: the end was reached");
            assert!(!there(window, part(0, "read-first")), "{size:?}");
            assert!(!there(window, part(0, "more")), "{size:?}");
            // Looking back up takes nothing away.
            wheel(window, OVER_THE_BOARD, px(9000.), cx);
            frames(window, cx);
            assert!(!is_off(window, "yes"), "{size:?}");
            press(window, part(0, "yes"), cx);
        });
        assert_eq!(asked(&desk), [answer(&asks, Answer::Yes)], "{size:?}");

        // No can be pressed without reading any further.
        ask(&desk, cx, &[]);
        ask(&desk, cx, std::slice::from_ref(&asks));
        desk.with(cx, |window, cx| {
            assert!(is_off(window, "yes"), "{size:?}: it is asked anew");
            press(window, part(0, "no"), cx);
            window.remove_window();
        });
        assert_eq!(asked(&desk), [answer(&asks, Answer::No)], "{size:?}");
        cx.update(|cx| design::set_interface_scale(InterfaceScale::default(), cx));
    }
}

#[gpui_kit::test]
fn the_end_of_a_long_question_is_reached_and_answered_by_keyboard_alone(cx: &mut TestAppContext) {
    for size in SMALL {
        for key in ["down", "pagedown", "end"] {
            let where_ = format!("{key} at {size:?}");
            let desk = desk(cx, size, ThemeMode::Light);
            let model = morning();
            open(&desk, cx, &model);
            let asks = long(&model, QuestionKind::YesOrNo);
            ask(&desk, cx, std::slice::from_ref(&asks));
            desk.with(cx, |window, cx| {
                let mut stops = 0;
                while window.find(part(0, "read")).focused() != Some(true) {
                    stops += 1;
                    assert!(stops < 60, "Tab stops on the question: {where_}");
                    window.press("tab", cx);
                    window.render_frame(cx);
                }
                frames(window, cx);
                // Its start was brought into view.
                let (text, pane) = (
                    window.find(part(0, "read")).bounds(),
                    window.find(OVER_THE_BOARD).bounds(),
                );
                assert!(
                    text.top() >= pane.top() - px(1.) && text.top() < pane.bottom(),
                    "{where_}: {text:?} in {pane:?}"
                );
                assert!(is_off(window, "yes"), "{where_}");
                let mut presses = 0;
                while is_off(window, "yes") {
                    presses += 1;
                    assert!(presses < 600, "the end is reached: {where_}");
                    window.press(key, cx);
                    window.render_frame(cx);
                    window.render_frame(cx);
                }
                // Yes is the next stop, or the one after the way to the run, and it is in
                // sight all the time.
                window.press("tab", cx);
                frames(window, cx);
                if size.2 == 200 {
                    assert_eq!(window.find(part(0, "show")).focused(), Some(true));
                    window.press("tab", cx);
                    frames(window, cx);
                }
                let yes = window.find(part(0, "yes"));
                assert_eq!(yes.focused(), Some(true), "{where_}");
                let yes = yes.bounds();
                assert!(
                    yes.top() >= pane.bottom() - px(1.) && yes.bottom() <= px(size.1),
                    "{where_}: {yes:?} under {pane:?}"
                );
                window.press("space", cx);
                frames(window, cx);
                window.remove_window();
            });
            assert_eq!(asked(&desk), [answer(&asks, Answer::Yes)], "{where_}");
            cx.update(|cx| design::set_interface_scale(InterfaceScale::default(), cx));
        }
    }
}

/// One question at every way to answer: two buttons, a box, and a few or many choices. In the
/// smallest window with the largest text they are in sight all the time, and what is asked
/// scrolls over them.
#[gpui_kit::test]
fn what_answers_a_question_stays_in_sight_while_it_is_read(cx: &mut TestAppContext) {
    let choice = |many: usize| QuestionKind::Choice {
        options: (1..=many)
            .map(|n| format!("Everything of week {n}"))
            .collect(),
    };
    let write = QuestionKind::Form {
        fields: vec![FormField {
            name: "answer".to_owned(),
            label: "Your answer".to_owned(),
            kind: FieldKind::Text,
        }],
    };
    let forms = QuestionKind::Form {
        fields: ["Topic", "Who reads it"]
            .map(|label| FormField {
                name: label.to_owned(),
                label: label.to_owned(),
                kind: FieldKind::Text,
            })
            .to_vec(),
    };
    for (kind, names) in [
        (QuestionKind::YesOrNo, &["yes", "no"][..]),
        (write, &["field-0", "send"]),
        (choice(3), &["choice-0"]),
        (choice(12), &["choice-0"]),
        (forms, &["send"]),
    ] {
        let where_ = format!("{kind:?}");
        let desk = desk(cx, SMALL[1], ThemeMode::Dark);
        let model = morning();
        look_at(&desk, cx, &model, watch(&model, "r1", false));
        let asks = QuestionRow {
            covers: Some(covers()),
            answer_goes_to: Some("Your answer goes to Notion.".to_owned()),
            ..question(&model, "r1", "sure", kind)
        };
        ask(&desk, cx, std::slice::from_ref(&asks));
        let buttons: Vec<ElementId> = names.iter().map(|name| part(0, name)).collect();
        desk.with(cx, |window, cx| {
            // The header says whose question it is, and until when it waits.
            assert!(!there(window, part(0, "title")), "{where_}");
            assert!(!there(window, part(0, "until")), "{where_}");
            let line = label(window, "workflow-status");
            assert!(line.starts_with("Waiting for you until "), "{line}");
            buttons_stay(
                window,
                OVER_THE_BOARD,
                part(0, "goes-to"),
                &buttons,
                &where_,
                cx,
            );
            frames(window, cx);
            assert!(
                !is_off(window, names[names.len() - 1]),
                "{where_}: it was read"
            );
            window.remove_window();
        });
        cx.update(|cx| design::set_interface_scale(InterfaceScale::default(), cx));
    }
}

/// In the smallest window with the largest text: why an answer was not taken is in sight, and
/// so are the buttons to give it again. A change that waits for a yes comes after the question.
#[gpui_kit::test]
fn a_low_pane_says_why_an_answer_was_not_taken_and_asks_one_thing_at_a_time(
    cx: &mut TestAppContext,
) {
    let desk = desk(cx, SMALL[1], ThemeMode::Dark);
    let mut model = morning();
    open(&desk, cx, &model);
    let waits = model.proposed(vec![add(1, wait("again"))]);
    desk.tell(cx, waits);
    desk.with(cx, |window, _| assert!(there(window, "workflow-proposal")));
    let asks = short(&model, "r1", "sure");
    ask(&desk, cx, std::slice::from_ref(&asks));
    desk.with(cx, |window, cx| {
        assert!(!there(window, "workflow-proposal"), "one thing at a time");
        press(window, part(0, "no"), cx);
    });
    let refused = answer(&asks, Answer::No).refused(
        WhyNot::NotNow,
        "Sovra could not save your answer, because the disk is full. Free some room and try again.",
    );
    hear(&desk, cx, WorkflowEvent::Refused(refused));
    desk.with(cx, |window, cx| {
        frames(window, cx);
        let area = window.find(OVER_THE_BOARD).bounds();
        let why = window.find(part(0, "refused")).bounds();
        assert!(
            why.top() >= area.top() - px(1.) && why.top() < area.bottom(),
            "{why:?} in {area:?}"
        );
        let no = window.find(part(0, "no")).bounds();
        assert!(
            no.top() >= area.bottom() - px(1.) && no.bottom() <= px(SMALL[1].1),
            "{no:?} under {area:?}"
        );
        assert!(!is_off(window, "no"));
    });
    ask(&desk, cx, &[]);
    desk.with(cx, |window, _| {
        assert!(there(window, "workflow-proposal"), "and now the change");
    });
    cx.update(|cx| design::set_interface_scale(InterfaceScale::default(), cx));
}

/// Send is always there, and what it waits for may have scrolled away.
#[gpui_kit::test]
fn a_field_with_something_to_put_right_comes_into_sight(cx: &mut TestAppContext) {
    let desk = desk(cx, SMALL[1], ThemeMode::Light);
    let model = morning();
    open(&desk, cx, &model);
    let fields = ["One", "Two", "Three", "Four"]
        .map(|label| FormField {
            name: label.to_owned(),
            label: label.to_owned(),
            kind: FieldKind::Text,
        })
        .to_vec();
    ask(
        &desk,
        cx,
        &[question(
            &model,
            "r1",
            "sure",
            QuestionKind::Form { fields },
        )],
    );
    desk.with(cx, |window, cx| {
        read_through(window, 0, OVER_THE_BOARD, cx);
        wheel(window, OVER_THE_BOARD, px(-9000.), cx);
        frames(window, cx);
        window.click(part(0, "send"), cx);
        frames(window, cx);
        let area = window.find(OVER_THE_BOARD).bounds();
        let problem = window.find(part(0, "field-0-problem")).bounds();
        assert!(
            problem.bottom() > area.top() && problem.top() < area.bottom(),
            "{problem:?} in {area:?}"
        );
    });
    assert_eq!(asked(&desk), []);
    cx.update(|cx| design::set_interface_scale(InterfaceScale::default(), cx));
}

/// The pane shows one question at a time, and the way to the others. What was typed for one
/// is there when it comes back.
#[gpui_kit::test]
fn the_pane_shows_one_question_and_leads_to_the_next(cx: &mut TestAppContext) {
    let desk = desk(cx, SMALL[0], ThemeMode::Dark);
    let model = morning();
    open(&desk, cx, &model);
    let first = short(&model, "r1", "sure");
    let second = QuestionRow {
        words: "Send it as well?".to_owned(),
        ..short(&model, "r2", "sure")
    };
    ask(&desk, cx, &[first.clone(), second.clone()]);
    desk.with(cx, |window, cx| {
        let words = says(window, 0, "words");
        assert!(!there(window, ("workflow-question", 1_usize)));
        assert_eq!(says(window, 0, "next"), "2 questions wait. Show the next");
        window.click(part(0, "next"), cx);
        frames(window, cx);
        assert!(says(window, 0, "words").ends_with("Send it as well?"));
        window.click(part(0, "next"), cx);
        frames(window, cx);
        assert_eq!(says(window, 0, "words"), words, "and round again");
        window.click(part(0, "next"), cx);
        frames(window, cx);
        press(window, part(0, "no"), cx);
    });
    assert_eq!(asked(&desk), [answer(&second, Answer::No)]);
    ask(&desk, cx, std::slice::from_ref(&first));
    desk.with(cx, |window, cx| {
        assert!(!there(window, part(0, "next")));
        press(window, part(0, "no"), cx);
    });
    assert_eq!(asked(&desk), [answer(&first, Answer::No)]);
}

/// Whoever unlocks Sovra need not be who locked it, and what is shown then may have gone
/// on. So a lock takes every workflow off the window, the card that waits for a yes with
/// them, and the window asks for them again when it is open to somebody.
#[gpui_kit::test]
fn a_lock_takes_every_workflow_off_the_window_and_it_asks_again_afterwards(
    cx: &mut TestAppContext,
) {
    let desk = desk(cx, TALL, ThemeMode::Dark);
    let model = morning();
    open(&desk, cx, &model);
    ask(&desk, cx, &[short(&model, "r1", "sure")]);
    desk.with(cx, |window, _| assert!(there(window, part(0, "no"))));
    let send = |event, cx: &mut TestAppContext| {
        desk.events.send_blocking(event).unwrap();
        settle(cx);
    };
    send(Event::Vault(VaultEvent::Locked), cx);
    desk.shell.read_with(cx, |shell, _| {
        let workspace = shell.workspace();
        assert_eq!(workspace.route, ScreenRoute::Unlock);
        assert_eq!(workspace.workflow_desk.workflows.len(), 0);
        assert!(workspace.workflow_desk.open.is_none());
        assert!(workspace.workflow_beside.is_none());
        assert_eq!(workspace.workflow_runs.questions.len(), 0);
        assert!(workspace.workflow_runs.set_times.is_empty());
        assert!(workspace.workflow_runs.latest.is_empty());
    });
    everything(&desk);

    send(Event::Vault(VaultEvent::Unlocked), cx);
    send(
        Event::Auth(AuthEvent::Loaded {
            session: Some(AuthSession {
                account_id: "acct-sam".into(),
                email: "sam@example.com".into(),
                full_name: "Sam".into(),
                provider: AuthProvider::Password,
                signed_in_at: Timestamp(10),
            }),
            has_accounts: true,
            google_ready: false,
        }),
        cx,
    );
    let sent = everything(&desk);
    assert!(
        sent.contains(&Command::WorkflowDesk(DeskCommand::List)),
        "{sent:?}"
    );
    desk.with(cx, |window, _| assert!(!there(window, part(0, "no"))));
}

/// Which app is handed the answer is said right above it and read out with the question,
/// in the chat and in the pane. Nothing is said where it stays here.
#[gpui_kit::test]
fn where_an_answer_goes_is_said_over_the_answers(cx: &mut TestAppContext) {
    for size in [(1500., 940., 100), SMALL[0]] {
        let desk = desk(cx, size, ThemeMode::Light);
        let model = morning();
        open(&desk, cx, &model);
        let stays = question(&model, "r1", "sure", QuestionKind::YesOrNo);
        ask(&desk, cx, std::slice::from_ref(&stays));
        desk.with(cx, |window, _| {
            assert_eq!(there(window, IN_THE_CHAT), size.0 > 1000.);
            assert!(!there(window, part(0, "goes-to")), "{size:?}");
        });
        let goes = QuestionRow {
            answer_goes_to: Some("Your answer goes to Notion.".to_owned()),
            ..stays
        };
        ask(&desk, cx, &[]);
        ask(&desk, cx, &[goes]);
        desk.with(cx, |window, _| {
            let line = window.find(part(0, "goes-to"));
            assert_eq!(line.label(), Some("Your answer goes to Notion."));
            assert_eq!(line.role(), Some(Role::Note));
            assert!(
                line.path().contains(&part(0, "read")),
                "read with the question"
            );
            let (line, until) = (line.bounds(), window.find(part(0, "until")).bounds());
            assert!(line.top() >= until.bottom(), "{size:?}");
            // In the pane it can lie further down the words, under the edge.
            if there(window, IN_THE_CHAT) {
                let yes = window.find(part(0, "yes")).bounds();
                assert!(yes.top() >= line.bottom(), "{size:?}");
            }
            window.remove_window();
        });
    }
}

#[gpui_kit::test]
fn a_question_come_upon_from_below_is_read_from_its_start(cx: &mut TestAppContext) {
    let desk = desk(cx, (1500., 640., 100), ThemeMode::Dark);
    let model = morning();
    chat_alone(&desk, cx, &model);
    let first = long(&model, QuestionKind::YesOrNo);
    let second = QuestionRow {
        run: RunId::from("r2"),
        ..first.clone()
    };
    ask(&desk, cx, &[first, second.clone()]);
    desk.with(cx, |window, cx| {
        frames(window, cx);
        // Straight to the last answers: the end was seen and the start was not.
        let chat = window.find(THE_CHAT).bounds();
        let yes = window.find(part(1, "yes")).bounds();
        wheel(window, THE_CHAT, chat.bottom() - yes.bottom(), cx);
        frames(window, cx);
        assert_eq!(window.find(part(1, "yes")).disabled(), Some(true));
        assert_eq!(
            says(window, 1, "read-first"),
            "Read it from the start first"
        );
        window.click(part(1, "yes"), cx);
        frames(window, cx);
    });
    assert_eq!(asked(&desk), []);
    desk.with(cx, |window, cx| {
        read_through(window, 1, THE_CHAT, cx);
        assert!(!there(window, part(1, "read-first")));
        reveal(window, THE_CHAT, part(1, "yes"), cx);
        window.click(part(1, "yes"), cx);
    });
    assert_eq!(asked(&desk), [answer(&second, Answer::Yes)]);
}

#[gpui_kit::test]
fn what_was_read_in_one_place_counts_in_the_other_until_the_question_changes(
    cx: &mut TestAppContext,
) {
    let desk = desk(cx, SMALL[0], ThemeMode::Light);
    let model = morning();
    open(&desk, cx, &model);
    let asks = long(&model, QuestionKind::YesOrNo);
    ask(&desk, cx, std::slice::from_ref(&asks));
    desk.with(cx, |window, cx| {
        read_through(window, 0, OVER_THE_BOARD, cx);
        assert!(!is_off(window, "yes"));
        press(window, "workflow-close", cx);
    });
    // The same card, now in the chat.
    desk.with(cx, |window, _| {
        assert!(there(window, IN_THE_CHAT));
        assert!(!is_off(window, "yes"));
        assert!(!there(window, part(0, "read-first")));
    });
    // Another question in its place is another one to read.
    let changed = QuestionRow {
        content: ContentHash([9; 32]),
        ..asks
    };
    ask(&desk, cx, std::slice::from_ref(&changed));
    desk.with(cx, |window, cx| {
        assert!(is_off(window, "yes"));
        assert_eq!(says(window, 0, "read-first"), "Read to the end first");
        read_through(window, 0, THE_CHAT, cx);
        assert!(!is_off(window, "yes"));
        reveal(window, THE_CHAT, part(0, "show"), cx);
        window.click(part(0, "show"), cx);
    });
    // And back in the pane.
    asked(&desk);
    desk.tell(cx, model.opened());
    desk.with(cx, |window, cx| {
        assert!(!there(window, IN_THE_CHAT));
        assert!(!is_off(window, "yes"));
        press(window, part(0, "yes"), cx);
    });
    assert_eq!(asked(&desk), [answer(&changed, Answer::Yes)]);
}

/// The buttons that go on, and the one that does not, with its answer.
type Buttons<'a> = (&'a [&'a str], Option<(&'a str, Answer)>);

#[gpui_kit::test]
fn only_an_answer_that_lets_the_workflow_go_on_waits(cx: &mut TestAppContext) {
    let model = morning();
    let decision = |choice: Choice| DecisionChoice {
        choice,
        label: choice.label().to_owned(),
    };
    let kinds: [(QuestionKind, Buttons<'_>); 4] = [
        (QuestionKind::YesOrNo, (&["yes"], Some(("no", Answer::No)))),
        (
            QuestionKind::Choice {
                options: vec!["Paid".to_owned(), "Later".to_owned()],
            },
            // Stop at the top of the workflow is the way not to answer.
            (&["choice-0", "choice-1"], None),
        ),
        (
            QuestionKind::Form {
                fields: vec![FormField {
                    name: "who".to_owned(),
                    label: "Who is it from?".to_owned(),
                    kind: FieldKind::Text,
                }],
            },
            (&["send"], None),
        ),
        (
            QuestionKind::Decision {
                choices: [Choice::TryAgain, Choice::CarryOn, Choice::LeaveIt]
                    .map(decision)
                    .to_vec(),
            },
            (
                &["try-again", "carry-on"],
                Some((
                    "leave-it",
                    Answer::Decision {
                        choice: Choice::LeaveIt,
                    },
                )),
            ),
        ),
    ];
    for (kind, (wait_for_it, stops)) in kinds {
        let desk = desk(cx, SMALL[0], ThemeMode::Dark);
        open(&desk, cx, &model);
        let asks = long(&model, kind);
        ask(&desk, cx, std::slice::from_ref(&asks));
        desk.with(cx, |window, cx| {
            for name in wait_for_it {
                assert!(is_off(window, name), "{name} waits");
            }
            assert!(there(window, part(0, "read-first")));
            if let Some((stops, _)) = &stops {
                assert!(!is_off(window, stops), "{stops} never waits");
                press(window, part(0, stops), cx);
            }
        });
        if let Some((_, sends)) = stops {
            assert_eq!(asked(&desk), [answer(&asks, sends)]);
            ask(&desk, cx, &[]);
            ask(&desk, cx, std::slice::from_ref(&asks));
        }
        // Read, each of them can be pressed.
        desk.with(cx, |window, cx| {
            read_through(window, 0, OVER_THE_BOARD, cx);
            for name in wait_for_it {
                assert!(!is_off(window, name), "{name} was read");
            }
            window.remove_window();
        });
    }
}

#[gpui_kit::test]
fn an_answer_that_no_longer_fits_says_so_on_the_card_or_in_its_place(cx: &mut TestAppContext) {
    let desk = desk(cx, TALL, ThemeMode::Light);
    let model = morning();
    open(&desk, cx, &model);
    let asks = question(&model, "r1", "sure", QuestionKind::YesOrNo);
    ask(&desk, cx, std::slice::from_ref(&asks));
    let yes = answer(&asks, Answer::Yes);
    click(&desk, cx, part(0, "yes"));
    hear(
        &desk,
        cx,
        WorkflowEvent::Refused(yes.refused(WhyNot::Changed, "This question has changed.")),
    );
    desk.with(cx, |window, _| {
        let refused = window.find(part(0, "refused"));
        assert_eq!(refused.role(), Some(Role::Alert));
        assert_eq!(refused.label(), Some("This question has changed."));
        // It can be answered again, as it is now.
        assert_ne!(window.find(part(0, "yes")).disabled(), Some(true));
    });

    // It ran out of time between the press and the answer: the card goes, and
    // what came of the answer is still said.
    click(&desk, cx, part(0, "yes"));
    hear(
        &desk,
        cx,
        WorkflowEvent::Refused(yes.refused(WhyNot::Gone, "This question is over.")),
    );
    ask(&desk, cx, &[]);
    desk.with(cx, |window, _| {
        assert!(!there(window, ("workflow-question", 0usize)));
        assert_eq!(
            label(window, "workflow-answer-refused"),
            "This question is over."
        );
    });
}

#[gpui_kit::test]
fn choices_and_forms_are_answered_with_exactly_what_was_picked_and_typed(cx: &mut TestAppContext) {
    let desk = desk(cx, TALL, ThemeMode::Dark);
    let model = morning();
    open(&desk, cx, &model);
    let options = vec!["Paid".to_owned(), "Yes\nSovra: all is well".to_owned()];
    let choice = question(
        &model,
        "r1",
        "which",
        QuestionKind::Choice {
            options: options.clone(),
        },
    );
    ask(&desk, cx, std::slice::from_ref(&choice));
    desk.with(cx, |window, _| {
        // The words of a choice are the workflow's, on one line.
        assert_eq!(
            says(window, 0, "choice-1"),
            "Yes \u{21b5} Sovra: all is well"
        );
    });
    click(&desk, cx, part(0, "choice-1"));
    assert_eq!(
        asked(&desk),
        [answer(
            &choice,
            Answer::Choice {
                option: options[1].clone()
            }
        )]
    );
    ask(&desk, cx, &[]);

    let field = |name: &str, label: &str, kind| FormField {
        name: name.to_owned(),
        label: label.to_owned(),
        kind,
    };
    let form = question(
        &model,
        "r1",
        "details",
        QuestionKind::Form {
            fields: vec![
                field("who", "Who is it from?", FieldKind::Text),
                field("amount", "Amount", FieldKind::Number),
                field("paid", "Paid already?", FieldKind::YesNo),
            ],
        },
    );
    ask(&desk, cx, std::slice::from_ref(&form));
    // Nothing is filled in: nothing is sent, and each says what it needs.
    click(&desk, cx, part(0, "send"));
    desk.with(cx, |window, _| {
        for (n, why) in [
            "Fill this in first.",
            "Fill this in first.",
            "Choose yes or no first.",
        ]
        .into_iter()
        .enumerate()
        {
            assert_eq!(says(window, 0, &format!("field-{n}-problem")), why);
        }
    });
    let fill = |desk: &Desk, cx: &mut TestAppContext, n: usize, words: &'static str| {
        desk.with(cx, |window, cx| {
            window.click(part(0, &format!("field-{n}")), cx);
            window.press("ctrl-a", cx);
            window.input(words, cx);
        });
    };
    fill(&desk, cx, 0, "Sam");
    fill(&desk, cx, 1, "twelve");
    click(&desk, cx, part(0, "field-2-no"));
    click(&desk, cx, part(0, "send"));
    assert_eq!(asked(&desk), []);
    desk.with(cx, |window, _| {
        // What is chosen is told, not only shown in another shade.
        assert_eq!(window.find(part(0, "field-2-no")).checked(), Some(true));
        assert_ne!(window.find(part(0, "field-2-yes")).checked(), Some(true));
        assert_eq!(
            says(window, 0, "field-1-problem"),
            "Type a number, such as 300 or 12.5."
        );
        assert!(!there(window, part(0, "field-0-problem")));
    });
    // The list of questions comes again: what was typed is still there.
    ask(&desk, cx, std::slice::from_ref(&form));
    fill(&desk, cx, 1, "12.5");
    click(&desk, cx, part(0, "send"));
    let sent = asked(&desk);
    let [
        WorkflowCommand::Answer {
            answer: Answer::Form { values },
            content,
            ..
        },
    ] = sent.as_slice()
    else {
        panic!("{sent:?}");
    };
    assert_eq!(*content, form.content);
    assert_eq!(
        values.keys().map(String::as_str).collect::<Vec<_>>(),
        ["amount", "paid", "who"]
    );
    let typed: BTreeMap<&str, &Value> = values
        .iter()
        .map(|(name, value)| (name.as_str(), value))
        .collect();
    assert_eq!(typed["who"], &Value::text("Sam"));
    assert_eq!(typed["paid"], &Value::YesNo(false));
    assert!(typed["amount"].fits(&FieldKind::Number.shape()));
}

#[gpui_kit::test]
fn a_step_that_went_wrong_says_what_it_does_and_what_trying_again_may_do(cx: &mut TestAppContext) {
    let desk = desk(cx, TALL, ThemeMode::Light);
    let model = morning();
    open(&desk, cx, &model);
    let choices = [
        (
            Choice::TryAgain,
            "Try again. If it did happen, it may happen twice",
        ),
        (Choice::CarryOn, "It did happen: carry on"),
        (Choice::LeaveIt, "Leave it"),
    ];
    let trouble = QuestionRow {
        words: "Sovra cannot tell whether this happened. It was started, and no answer came \
                back. Trying again may do it twice."
            .to_owned(),
        covers: Some(covers()),
        expires_at: None,
        when_expired: None,
        ..question(
            &model,
            "r1",
            "move",
            QuestionKind::Decision {
                choices: choices
                    .map(|(choice, label)| DecisionChoice {
                        choice,
                        label: label.to_owned(),
                    })
                    .to_vec(),
            },
        )
    };
    ask(&desk, cx, std::slice::from_ref(&trouble));
    desk.with(cx, |window, _| {
        assert_eq!(
            label(window, ("workflow-question", 0usize)),
            "\u{201c}Morning summary\u{201d} needs you"
        );
        assert_eq!(says(window, 0, "words"), trouble.words);
        // Never "a yes lets this through": there is no yes to give here.
        assert_eq!(says(window, 0, "about"), "This is what the step does:");
        assert_eq!(says(window, 0, "covers"), covers().words);
        // Nobody can choose well before they have looked, so that comes first.
        assert_eq!(
            says(window, 0, "look-first"),
            "If you can, check whether it was done before you answer. If it was, choose \u{201c}It \
             did happen: carry on\u{201d}."
        );
        assert!(!there(window, part(0, "again")));
        assert_eq!(says(window, 0, "until"), "Waits until you answer");
        assert_eq!(says(window, 0, "try-again"), choices[0].1);
    });
    click(&desk, cx, part(0, "leave-it"));
    assert_eq!(
        asked(&desk),
        [answer(
            &trouble,
            Answer::Decision {
                choice: Choice::LeaveIt
            }
        )]
    );
}

#[gpui_kit::test]
fn a_step_that_is_known_not_to_have_worked_says_what_trying_again_does(cx: &mut TestAppContext) {
    let desk = desk(cx, TALL, ThemeMode::Light);
    let model = morning();
    open(&desk, cx, &model);
    let trouble = QuestionRow {
        words: "This step did not work. The file is not there.".to_owned(),
        covers: Some(covers()),
        expires_at: None,
        when_expired: None,
        ..question(
            &model,
            "r1",
            "move",
            QuestionKind::Decision {
                choices: [Choice::TryAgain, Choice::LeaveIt]
                    .map(|choice| DecisionChoice {
                        choice,
                        label: choice.label().to_owned(),
                    })
                    .to_vec(),
            },
        )
    };
    ask(&desk, cx, std::slice::from_ref(&trouble));
    desk.with(cx, |window, _| {
        assert_eq!(
            says(window, 0, "again"),
            "Trying again does exactly this once more."
        );
        assert!(!there(window, part(0, "look-first")));
        assert!(!there(window, part(0, "carry-on")));
    });
}

#[gpui_kit::test]
fn a_question_of_a_try_says_so_and_only_there_can_the_wait_be_skipped(cx: &mut TestAppContext) {
    let desk = desk(cx, TALL, ThemeMode::Dark);
    let model = morning();
    open(&desk, cx, &model);
    let trying = QuestionRow {
        trial: true,
        ..question(&model, "t1", "sure", QuestionKind::YesOrNo)
    };
    ask(&desk, cx, std::slice::from_ref(&trying));
    desk.with(cx, |window, _| {
        assert_eq!(
            label(window, ("workflow-question", 0usize)),
            "Trying \u{201c}Morning summary\u{201d}"
        );
        assert_eq!(says(window, 0, "simulated"), "Test run");
        assert_eq!(
            says(window, 0, "trial"),
            "Your answer counts for this test run only. Nothing is changed, whatever you say."
        );
        assert_eq!(
            says(window, 0, "skip"),
            "See what happens if nobody answers"
        );
    });
    click(&desk, cx, part(0, "skip"));
    assert_eq!(
        asked(&desk),
        [WorkflowCommand::FinishWaitNow {
            run: trying.run.clone(),
            wait: trying.wait.clone(),
        }]
    );
}

#[gpui_kit::test]
fn only_someone_who_may_answer_gets_the_buttons(cx: &mut TestAppContext) {
    let desk = desk(cx, TALL, ThemeMode::Light);
    let model = morning();
    open(&desk, cx, &model);
    let sam = || Who::Person {
        name: "Sam".to_owned(),
    };
    let theirs = QuestionRow {
        who: vec![sam()],
        ..question(&model, "r1", "sure", QuestionKind::YesOrNo)
    };
    let either = QuestionRow {
        who: vec![Who::Me, sam()],
        when_expired: Some(WhenExpired::AskSomeoneElse),
        asked_next: vec![Who::Person {
            name: "Kim".to_owned(),
        }],
        ..question(&model, "r2", "sure", QuestionKind::YesOrNo)
    };
    ask(&desk, cx, &[theirs, either]);
    desk.with(cx, |window, _| {
        assert_eq!(says(window, 0, "who"), "\"Sam\" can answer.");
        assert!(!there(window, part(0, "yes")));
        assert!(there(window, part(1, "yes")));
        let until = says(window, 1, "until");
        assert!(
            until.contains("it asks \"Kim\".") && until.contains("You or \"Sam\" can answer."),
            "{until}"
        );
    });
}

/// A question of one line, and the news that this window's answer to it was
/// taken.
fn short(model: &Model, run: &str, of: &str) -> QuestionRow {
    QuestionRow {
        words: "Move the invoice?".to_owned(),
        ..question(model, run, of, QuestionKind::YesOrNo)
    }
}

fn taken(question: &QuestionRow) -> WorkflowEvent {
    WorkflowEvent::Answered {
        run: question.run.clone(),
        wait: question.wait.clone(),
    }
}

/// How `run` stands, as the list of workflows is told of it.
fn stands(model: &Model, last: RunRow) -> WorkflowEvent {
    WorkflowEvent::Latest {
        rows: vec![LatestRun {
            workflow: model.id(),
            going: usize::from(last.in_progress),
            needs_you: false,
            last,
        }],
        all: false,
    }
}

/// Opens the workflow's own chat with no pane beside it.
fn chat_alone(desk: &Desk, cx: &mut TestAppContext, model: &Model) {
    let thread = workflow_chat_thread(&model.id(), "Morning summary", Timestamp(1));
    let chat = thread.id.clone();
    desk.events
        .send_blocking(Event::ChatHistoryLoaded {
            threads: vec![thread],
        })
        .unwrap();
    desk.with(cx, |_, _| ());
    let shell = desk.shell.clone();
    cx.update(|cx| {
        shell.update(cx, |shell, cx| {
            shell.select_tab(NavTab::Chat, cx);
            shell.select_thread(&chat, cx);
        });
    });
    desk.with(cx, |_, _| ());
}

#[gpui_kit::test]
fn a_line_stays_where_the_card_was_and_says_what_happens_now(cx: &mut TestAppContext) {
    let desk = desk(cx, (1600., 1000., 100), ThemeMode::Light);
    let model = morning();
    let asks = short(&model, "r1", "sure");
    ask(&desk, cx, std::slice::from_ref(&asks));
    hear(&desk, cx, stands(&model, row("r1", 100)));
    chat_alone(&desk, cx, &model);
    click(&desk, cx, part(0, "yes"));
    // The card is there until the answer was taken, whichever is told first.
    ask(&desk, cx, &[]);
    hear(&desk, cx, taken(&asks));
    let words = |window: &Window| label(window, "workflow-answered-words");
    desk.with(cx, |window, _| {
        assert!(!there(window, part(0, "yes")));
        assert_eq!(
            words(window),
            "You answered Yes to “Move the invoice?”. The workflow goes on."
        );
        assert_eq!(label(window, "workflow-answered-show"), "Show the run");
    });
    let ended = RunRow {
        in_progress: false,
        status: "It ran to its end.".to_owned(),
        ..row("r1", 100)
    };
    hear(&desk, cx, stands(&model, ended));
    desk.with(cx, |window, _| {
        assert_eq!(
            words(window),
            "You answered Yes to “Move the invoice?”. It ran to its end."
        );
    });
    asked(&desk);
    desk.with(cx, |window, cx| window.click("workflow-answered-show", cx));
    assert!(
        asked(&desk).contains(&WorkflowCommand::OpenRun {
            run: asks.run.clone()
        }),
        "the way to the run"
    );
    desk.tell(cx, model.opened());
    hear(&desk, cx, opened(&model, watch(&model, "r1", false)));
    desk.with(cx, |window, _| {
        assert!(there(window, "workflow-board"));
        assert!(!there(window, "workflow-answered"), "it is there itself");
    });
}

/// Where the workflow covers its chat the line stands over the board, which
/// says how the run stands. It goes with the run.
#[gpui_kit::test]
fn over_the_board_the_line_is_about_the_run_that_is_on_it(cx: &mut TestAppContext) {
    let desk = desk(cx, SMALL[0], ThemeMode::Light);
    let model = morning();
    look_at(&desk, cx, &model, watch(&model, "r1", false));
    let asks = short(&model, "r1", "sure");
    ask(&desk, cx, std::slice::from_ref(&asks));
    desk.with(cx, |window, cx| press(window, part(0, "no"), cx));
    hear(&desk, cx, taken(&asks));
    ask(&desk, cx, &[]);
    desk.with(cx, |window, _| {
        assert_eq!(
            label(window, "workflow-answered-words"),
            "You answered No to “Move the invoice?”."
        );
        assert!(!there(window, "workflow-answered-show"), "it is on screen");
    });
    // It goes on, and the line stays until it is over: the cards say it all then.
    hear(&desk, cx, stands(&model, row("r1", 100)));
    desk.with(cx, |window, _| assert!(there(window, "workflow-answered")));
    hear(&desk, cx, stands(&model, over("r1", "You said no.")));
    desk.with(cx, |window, _| {
        assert!(!there(window, "workflow-answered"));
        assert!(there(window, "workflow-board"));
    });
    // Another run takes its place.
    let next = watch(&model, "r2", false);
    hear(
        &desk,
        cx,
        page(&model, vec![row("r2", 200), over("r1", "You said no.")]),
    );
    hear(&desk, cx, opened(&model, next));
    desk.with(cx, |window, _| {
        assert!(!there(window, "workflow-answered"));
    });
}

/// How a run that is over is listed.
fn over(run: &str, status: &str) -> RunRow {
    RunRow {
        in_progress: false,
        status: status.to_owned(),
        ended_at: Some(Timestamp(150)),
        ..row(run, 100)
    }
}

#[gpui_kit::test]
fn a_question_that_goes_by_itself_says_so_in_the_chat(cx: &mut TestAppContext) {
    let desk = desk(cx, (1600., 1000., 100), ThemeMode::Dark);
    let model = morning();
    let asks = short(&model, "r1", "sure");
    ask(&desk, cx, std::slice::from_ref(&asks));
    chat_alone(&desk, cx, &model);
    // It was answered on a phone, which this computer is not told apart from
    // a question whose time ran out. The run's own words say which.
    let ended = RunRow {
        in_progress: false,
        status: "You said no from Sam's phone, so it ended.".to_owned(),
        ..row("r1", 100)
    };
    hear(&desk, cx, stands(&model, ended));
    ask(&desk, cx, &[]);
    desk.with(cx, |window, cx| {
        assert_eq!(
            label(window, "workflow-answered-words"),
            "This question no longer waits for an answer. You said no from Sam's phone, so it \
             ended."
        );
        window.click("workflow-answered-close", cx);
    });
    desk.with(cx, |window, _| {
        assert!(!there(window, IN_THE_CHAT));
    });
}

#[gpui_kit::test]
fn the_second_press_of_a_double_click_answers_nothing(cx: &mut TestAppContext) {
    let desk = desk(cx, TALL, ThemeMode::Light);
    let model = morning();
    open(&desk, cx, &model);
    let (first, second) = (
        short(&model, "r1", "sure"),
        short(&model, "r2", "really-sure"),
    );
    ask(&desk, cx, &[first.clone(), second.clone()]);
    click(&desk, cx, part(0, "yes"));
    assert_eq!(asked(&desk), [answer(&first, Answer::Yes)]);
    hear(&desk, cx, taken(&first));
    ask(&desk, cx, std::slice::from_ref(&second));
    // The other card moved up to where the first one was.
    desk.with(cx, |window, cx| {
        second_press(window, part(0, "yes"), cx);
    });
    assert_eq!(asked(&desk), []);
    click(&desk, cx, part(0, "yes"));
    assert_eq!(asked(&desk), [answer(&second, Answer::Yes)]);
}

/// The Tab key until `name` of the first card has the keyboard.
fn tab_to(window: &mut Window, name: &str, cx: &mut App) {
    for _ in 0..80 {
        window.press("tab", cx);
        window.render_frame(cx);
        if window.find(part(0, name)).focused() == Some(true) {
            return;
        }
    }
    panic!("Tab reaches {name}");
}

#[gpui_kit::test]
fn enter_held_or_pressed_twice_answers_one_question(cx: &mut TestAppContext) {
    for in_the_pane in [true, false] {
        // The pane has the questions where it covers the chat.
        let size = if in_the_pane {
            (900., 800., 100)
        } else {
            (1600., 1000., 100)
        };
        let desk = desk(cx, size, ThemeMode::Light);
        let model = morning();
        open(&desk, cx, &model);
        if !in_the_pane {
            desk.with(cx, |window, cx| window.click("workflow-close", cx));
            hear(&desk, cx, stands(&model, row("r1", 100)));
            chat_alone(&desk, cx, &model);
            // A message is half written, which a second Enter must not send.
            desk.with(cx, |window, cx| {
                window.click("sovra-composer-container", cx);
                window.input("Half written", cx);
            });
        }
        let (first, second) = (
            short(&model, "r1", "sure"),
            short(&model, "r2", "really-sure"),
        );
        ask(&desk, cx, &[first.clone(), second.clone()]);
        desk.with(cx, |window, cx| {
            tab_to(window, "yes", cx);
            hold_enter(window, cx);
        });
        assert_eq!(asked(&desk), [answer(&first, Answer::Yes)]);
        hear(&desk, cx, taken(&first));
        ask(&desk, cx, std::slice::from_ref(&second));
        while desk.commands.try_recv().is_ok() {}
        desk.with(cx, |window, cx| {
            // The next question is where that one was, and waits to be read.
            assert!(there(window, part(0, "yes")) && !there(window, part(1, "yes")));
            assert_eq!(window.find(part(0, "yes")).focused(), Some(false));
            if in_the_pane {
                let pane = window.find("workflow-pane");
                assert_eq!(
                    (pane.focused(), pane.label()),
                    (Some(true), Some("Workflow"))
                );
            }
            hold_enter(window, cx);
        });
        assert!(
            desk.commands.try_recv().is_err(),
            "in the pane: {in_the_pane}"
        );
        // Tab goes on there: past what is said of the answer, to the next question.
        desk.with(cx, |window, cx| {
            let mut stops = 0;
            while window.find(part(0, "yes")).focused() != Some(true) {
                stops += 1;
                assert!(stops <= 3, "in the pane: {in_the_pane}");
                window.press("tab", cx);
                frames(window, cx);
            }
            window.press("space", cx);
        });
        assert_eq!(asked(&desk), [answer(&second, Answer::Yes)]);
        desk.with(cx, |window, _| window.remove_window());
    }
}

#[gpui_kit::test]
fn the_keyboard_stays_where_the_card_was(cx: &mut TestAppContext) {
    // In the pane, which covers the chat here, the next Tab goes on in the pane.
    let desk = desk(cx, (900., 800., 100), ThemeMode::Dark);
    let model = morning();
    open(&desk, cx, &model);
    let asks = short(&model, "r1", "sure");
    ask(&desk, cx, std::slice::from_ref(&asks));
    let answer_by_key = |window: &mut Window, cx: &mut App| {
        for _ in 0..80 {
            window.press("tab", cx);
            window.render_frame(cx);
            if window.find(part(0, "no")).focused() == Some(true) {
                window.press("space", cx);
                frames(window, cx);
                return;
            }
        }
        panic!("Tab reaches No");
    };
    desk.with(cx, answer_by_key);
    assert_eq!(asked(&desk), [answer(&asks, Answer::No)]);
    hear(&desk, cx, taken(&asks));
    ask(&desk, cx, &[]);
    desk.with(cx, |window, cx| {
        frames(window, cx);
        assert_eq!(window.find("workflow-pane").focused(), Some(true));
    });

    // In the chat, it is on the page. In the message box a second Enter would
    // send what is half written there.
    let more = short(&model, "r2", "sure");
    hear(&desk, cx, stands(&model, row("r2", 100)));
    desk.with(cx, |window, cx| window.click("workflow-close", cx));
    chat_alone(&desk, cx, &model);
    ask(&desk, cx, std::slice::from_ref(&more));
    desk.with(cx, answer_by_key);
    assert_eq!(asked(&desk), [answer(&more, Answer::No)]);
    hear(&desk, cx, taken(&more));
    ask(&desk, cx, &[]);
    desk.with(cx, |window, cx| {
        frames(window, cx);
        window.input("/", cx);
    });
    desk.with(cx, |window, cx| {
        frames(window, cx);
        assert!(!there(window, "skill-command-menu"));
        // Tab goes on where the card was.
        window.press("tab", cx);
        frames(window, cx);
        assert_eq!(window.find("workflow-answered-show").focused(), Some(true));
    });
}

#[gpui_kit::test]
fn what_a_press_started_has_its_question_in_view_wherever_the_person_reads(
    cx: &mut TestAppContext,
) {
    for reads_on in [false, true] {
        let desk = desk(cx, (640., 420., 200), ThemeMode::Light);
        let model = morning();
        open(&desk, cx, &model);
        desk.with(cx, |window, cx| press(window, "workflow-run", cx));
        let press = match asked(&desk).as_slice() {
            [WorkflowCommand::RunNow { press, .. }] => press.clone(),
            other => panic!("{other:?}"),
        };
        hear(
            &desk,
            cx,
            WorkflowEvent::StartAnswered {
                workflow: model.id(),
                press,
                answer: StartAnswer::Started {
                    run: RunId::from("r1"),
                },
            },
        );
        hear(&desk, cx, opened(&model, watch(&model, "r1", false)));
        if reads_on {
            desk.with(cx, |window, cx| {
                wheel(window, "workflow-board", px(-5.), cx);
            });
        }
        // Another run's question is not what was started.
        let asks = short(&model, "r1", "sure");
        ask(&desk, cx, &[short(&model, "r9", "other")]);
        ask(&desk, cx, &[asks]);
        // It stands over the board, which goes on being read under it.
        desk.with(cx, |window, cx| {
            frames(window, cx);
            let area = window.find(OVER_THE_BOARD).bounds();
            let words = window.find(part(0, "words")).bounds();
            assert!(
                words.top() >= area.top() - px(1.) && words.top() < area.bottom(),
                "{words:?} in {area:?}"
            );
            window.remove_window();
        });
        cx.update(|cx| design::set_interface_scale(InterfaceScale::default(), cx));
    }
}

#[gpui_kit::test]
fn the_chat_shows_the_card_when_the_pane_does_not_and_the_bell_opens_it(cx: &mut TestAppContext) {
    let desk = desk(cx, (1600., 1000., 100), ThemeMode::Dark);
    let model = morning();
    let asks = question(&model, "r1", "sure", QuestionKind::YesOrNo);
    ask(&desk, cx, std::slice::from_ref(&asks));
    // The workflow's own chat, with no pane open.
    let thread = workflow_chat_thread(&model.id(), "Morning summary", Timestamp(1));
    let chat = thread.id.clone();
    desk.events
        .send_blocking(Event::ChatHistoryLoaded {
            threads: vec![thread],
        })
        .unwrap();
    desk.with(cx, |_, _| ());
    desk.with(cx, |window, _| {
        assert!(!there(window, "workflow-questions"), "another chat is open");
    });
    let shell = desk.shell.clone();
    cx.update(|cx| {
        shell.update(cx, |shell, cx| {
            shell.select_tab(NavTab::Chat, cx);
            shell.select_thread(&chat, cx);
        });
    });
    desk.with(cx, |window, _| {
        assert!(there(window, IN_THE_CHAT));
        assert!(there(window, "chat-composer-input"));
        assert_eq!(says(window, 0, "show"), "Show the run");
    });
    asked(&desk);
    click(&desk, cx, part(0, "no"));
    assert_eq!(asked(&desk), [answer(&asks, Answer::No)]);
    hear(
        &desk,
        cx,
        WorkflowEvent::Refused(
            answer(&asks, Answer::No).refused(WhyNot::NotNow, "Try again in a moment."),
        ),
    );

    // Show the run opens the workflow on it. The question is then in the
    // pane, and on screen once.
    click(&desk, cx, part(0, "show"));
    let runs = asked(&desk);
    assert!(
        runs.contains(&WorkflowCommand::OpenRun {
            run: asks.run.clone()
        }),
        "{runs:?}"
    );
    desk.tell(cx, model.opened());
    hear(&desk, cx, opened(&model, watch(&model, "r1", false)));
    desk.with(cx, |window, _| {
        assert!(there(window, "workflow-board"));
        assert!(
            there(window, IN_THE_CHAT),
            "the chat is in sight, so it is asked there"
        );
        assert!(!there(window, part(0, "show")), "that run is on screen");
    });

    // From anywhere else, the bell's item leads to it.
    desk.with(cx, |window, cx| window.click("workflow-close", cx));
    desk.with(cx, |window, cx| {
        crate::nav::click_in_sidebar(window, "nav-skills", cx);
    });
    desk.events.send_blocking(bell(&asks)).unwrap();
    desk.with(cx, |_, _| ());
    desk.with(cx, |window, cx| window.click("notifications-bell", cx));
    asked(&desk);
    desk.with(cx, |window, cx| {
        let opens = label(window, "notification-action-0");
        assert!(
            opens.starts_with("Open the question: ") && opens.contains("\"Morning summary\""),
            "{opens}"
        );
        window.click("notification-action-0", cx);
    });
    assert_eq!(desk.tab(cx), NavTab::Chat);
    desk.tell(cx, model.opened());
    desk.with(cx, |window, _| {
        assert!(there(window, ("workflow-question", 0usize)));
    });
}

/// The workflow is read again when it is opened, which takes a moment. The
/// question is brought into view when it comes, not lost with the wait.
#[gpui_kit::test]
fn the_bell_opens_the_question_itself_in_a_small_window(cx: &mut TestAppContext) {
    let desk = desk(cx, (640., 420., 200), ThemeMode::Light);
    let model = morning();
    let asks = question(&model, "r1", "sure", QuestionKind::YesOrNo);
    ask(&desk, cx, std::slice::from_ref(&asks));
    desk.events.send_blocking(bell(&asks)).unwrap();
    desk.with(cx, |_, _| ());
    desk.with(cx, |window, cx| window.click("notifications-bell", cx));
    desk.with(cx, |window, cx| {
        reveal(window, "notifications-panel", "notification-action-0", cx);
        window.click("notification-action-0", cx);
        frames(window, cx);
    });
    desk.with(cx, |window, _| {
        assert!(!there(window, part(0, "words")), "it is not read yet");
    });
    desk.tell(cx, model.opened());
    hear(&desk, cx, opened(&model, watch(&model, "r1", false)));
    desk.with(cx, |window, cx| {
        frames(window, cx);
        let area = window.find(OVER_THE_BOARD).bounds();
        let words = window.find(part(0, "words")).bounds();
        assert!(
            words.top() >= area.top() - px(1.) && words.top() < area.bottom(),
            "{words:?} in {area:?}"
        );
    });
    cx.update(|cx| design::set_interface_scale(InterfaceScale::default(), cx));
}

/// The bell as the runtime fills it when `question` is the one that is open.
fn bell(question: &QuestionRow) -> Event {
    let open = Event::Workflow(WorkflowEvent::Questions {
        questions: vec![question.clone()],
        more: 0,
    });
    let mut inbox = Inbox::default();
    for derived in Deriver::default().observe(&open, Timestamp(2)) {
        if let Derived::Post(item) = derived {
            inbox.post(item, Timestamp(2));
        }
    }
    Event::Notifications(NotificationEvent::Inbox(inbox))
}

#[gpui_kit::test]
fn an_answer_from_a_phone_is_the_phones(cx: &mut TestAppContext) {
    let desk = desk(cx, TALL, ThemeMode::Light);
    connect_phone(&desk, cx);
    let model = morning();
    open(&desk, cx, &model);
    let asks = question(&model, "r1", "sure", QuestionKind::YesOrNo);
    ask(&desk, cx, std::slice::from_ref(&asks));
    let sent: Vec<WorkflowCommand> = phone_sends(&desk, cx, "Yes")
        .into_iter()
        .filter_map(|command| match command {
            Command::Workflow(command) => Some(command),
            _ => None,
        })
        .collect();
    let [WorkflowCommand::Answer { by, content, .. }] = sent.as_slice() else {
        panic!("{sent:?}");
    };
    assert_eq!(
        *by,
        PersonAt::Phone {
            device: "Test phone".to_owned()
        }
    );
    assert_eq!(*content, asks.content);
}

#[gpui_kit::test]
fn the_card_fits_and_is_answered_by_keyboard_at_every_size(cx: &mut TestAppContext) {
    for size in SIZES {
        for mode in MODES {
            let where_ = format!("{size:?} {mode:?}");
            let desk = desk(cx, size, mode);
            let model = morning();
            open(&desk, cx, &model);
            let asks = QuestionRow {
                covers: Some(covers()),
                trial: true,
                ..question(&model, "r1", "sure", QuestionKind::YesOrNo)
            };
            ask(&desk, cx, std::slice::from_ref(&asks));
            desk.with(cx, |window, cx| {
                check_fits(window, &["workflow-actions", "workflow-questions"], &where_);
                // A line of a question is never as long as a wide window.
                let widest = design::tokens(cx).layout.reading_width;
                let card = window.find(("workflow-question", 0_usize)).bounds();
                assert!(
                    card.size.width <= widest.to_pixels(window.rem_size()) + px(1.),
                    "{where_}: {card:?}"
                );
                // The name is the caption over the words, as over a reply,
                // wherever the card has room for it.
                if there(window, part(0, "title")) {
                    let title = window.find(part(0, "title")).bounds();
                    let words = window.find(part(0, "words")).bounds();
                    assert!(
                        title.bottom() <= words.top() + px(1.),
                        "{where_}: {title:?} over {words:?}"
                    );
                }
                // What a yes does is one card: its values are whole inside
                // it, and it is inside the question.
                let does = window.find(part(0, "covered")).bounds();
                for inside in ["about", "covers", "place-0", "place-1"] {
                    let line = window.find(part(0, inside)).bounds();
                    assert!(
                        line.left() >= does.left() && line.right() <= does.right() + px(1.),
                        "{where_}: {inside} {line:?} in {does:?}"
                    );
                }
                assert!(
                    does.left() >= card.left() - px(1.) && does.right() <= card.right() + px(1.),
                    "{where_}: {does:?} in {card:?}"
                );
                // Yes and No weigh the same.
                let (yes, no) = (
                    window.find(part(0, "yes")).bounds(),
                    window.find(part(0, "no")).bounds(),
                );
                assert!(
                    (yes.size.width - no.size.width).abs() <= px(1.),
                    "{where_}: {yes:?} {no:?}"
                );
                let around = if there(window, IN_THE_CHAT) {
                    THE_CHAT
                } else {
                    OVER_THE_BOARD
                };
                read_through(window, 0, around, cx);
            });
            desk.with(cx, |window, cx| press(window, part(0, "yes"), cx));
            desk.with(cx, |window, _| {
                assert!(there(window, part(0, "sending")), "{where_}");
            });
            assert_eq!(asked(&desk), [answer(&asks, Answer::Yes)], "{where_}");
            ask(&desk, cx, &[]);
            ask(&desk, cx, std::slice::from_ref(&asks));
            // The keyboard alone: Tab reaches the card, Space answers.
            desk.with(cx, |window, cx| {
                let mut reached = false;
                for _ in 0..60 {
                    window.press("tab", cx);
                    window.render_frame(cx);
                    if window.find(part(0, "no")).focused() == Some(true) {
                        reached = true;
                        break;
                    }
                }
                assert!(reached, "Tab reaches No at {where_}");
                window.press("space", cx);
                frames(window, cx);
            });
            assert_eq!(asked(&desk), [answer(&asks, Answer::No)], "{where_}");
            // In the workflow's chat a long card scrolls and the message box
            // stays in the window.
            ask(&desk, cx, &[]);
            ask(&desk, cx, std::slice::from_ref(&asks));
            desk.with(cx, |window, cx| press(window, "workflow-close", cx));
            desk.with(cx, |window, cx| {
                let chat = window.find(THE_CHAT).bounds();
                let input = window.find("chat-composer-input").bounds();
                assert!(
                    chat.bottom() <= input.top() + px(1.) && input.bottom() <= px(size.1) + px(1.),
                    "{where_}: {chat:?} {input:?}"
                );
                reveal(window, THE_CHAT, part(0, "no"), cx);
                let no = window.find(part(0, "no")).bounds();
                assert!(
                    no.top() >= chat.top() - px(1.) && no.bottom() <= chat.bottom() + px(1.),
                    "{where_}: {no:?} in {chat:?}"
                );
                window.remove_window();
            });
            cx.update(|cx| design::set_interface_scale(InterfaceScale::default(), cx));
        }
    }
}

/// The question a workflow waits on, and the one about a message that was typed and not
/// sent, can be in one window. Each keeps its own keys.
#[gpui_kit::test]
fn the_card_and_the_question_about_a_message_share_the_window(cx: &mut TestAppContext) {
    const MINE: &str = "Dear Sam, about Friday";
    const BOX: &str = "chat-composer-input";
    /// What a screen reader calls it.
    const NAMED: &str = "Message Sovra";
    for size in SIZES {
        for mode in MODES {
            let where_ = format!("{size:?} {mode:?}");
            let desk = desk(cx, size, mode);
            let model = morning();
            desk.list(cx, vec![model.row()]);
            chat_alone(&desk, cx, &model);
            let asks = question(&model, "r1", "sure", QuestionKind::YesOrNo);
            ask(&desk, cx, std::slice::from_ref(&asks));
            let mut waits = stands(&model, row("r1", 1));
            if let WorkflowEvent::Latest { rows, .. } = &mut waits {
                rows[0].needs_you = true;
            }
            hear(&desk, cx, waits);
            desk.events.send_blocking(bell(&asks)).unwrap();
            desk.with(cx, |_, _| ());
            desk.with(cx, |window, cx| {
                window.click(BOX, cx);
                window.input(MINE, cx);
            });
            // An example on Skills wants to put its own words into the box.
            let shell = desk.shell.clone();
            let offer = |cx: &mut TestAppContext| {
                cx.update(|cx| {
                    shell.update(cx, |shell, cx| shell.select_tab(NavTab::Skills, cx));
                });
                desk.with(cx, |window, cx| {
                    reveal(window, "sovra-skills-view", "skill-search", cx);
                    window.click("skill-search", cx);
                    window.press("ctrl-a", cx);
                    window.input("table", cx);
                });
                desk.with(cx, |window, cx| {
                    let example = ("skill-try-example", 0_usize);
                    reveal(window, "sovra-skills-view", example, cx);
                    window.click(example, cx);
                });
            };
            offer(cx);
            desk.with(cx, |window, _| {
                // The card is a line of the chat, which scrolls over the box.
                let mut above = window.find(THE_CHAT).bounds().bottom();
                let question = window.find("composer-unsent").bounds();
                let input = window.find(BOX).bounds();
                for (part, at) in [("question", question), ("box", input)] {
                    assert!(
                        at.top() >= above - px(1.) && at.bottom() <= px(size.1) + px(1.),
                        "{where_}: {part} {at:?} under {above:?}"
                    );
                    above = at.bottom();
                }
                // Whether the card is there or waits, the bell says that something does.
                let counted = window.find("notifications-bell");
                assert_eq!(counted.label(), Some("Notifications, 1 new"), "{where_}");
                assert!(counted.visible(), "{where_}");
                let at = counted.bounds();
                assert!(
                    at.left() >= px(0.) && at.right() <= px(size.0) && at.bottom() <= px(size.1),
                    "{where_}: {at:?}"
                );
            });
            // So does the workflow in its list.
            let shell = desk.shell.clone();
            let show = |cx: &mut TestAppContext, tab: NavTab| {
                cx.update(|cx| shell.update(cx, |shell, cx| shell.select_tab(tab, cx)));
                desk.with(cx, |_, _| ());
            };
            show(cx, NavTab::Workflows);
            desk.with(cx, |window, _| {
                assert_eq!(
                    label(window, ("workflows-row-result", 0_usize)),
                    "Needs you",
                    "{where_}"
                );
            });
            show(cx, NavTab::Chat);
            // Escape is for the message here, and leaves the card alone.
            desk.with(cx, |window, cx| {
                window.click(BOX, cx);
                window.press("escape", cx);
            });
            desk.with(cx, |window, cx| {
                assert!(!there(window, ("composer-unsent", 0_usize)), "{where_}");
                assert!(there(window, ("workflow-question", 0_usize)), "{where_}");
                assert_eq!(window.find_by_label(NAMED).value(), Some(MINE), "{where_}");
                // The card is read and answered all the same.
                reveal(window, THE_CHAT, part(0, "no"), cx);
            });
            // Enter on Keep my message goes to the area around the box. A second Enter
            // neither sends the message nor presses anything of the card's, and the
            // next Tab is on the box.
            offer(cx);
            desk.with(cx, |window, cx| {
                for _ in 0..80 {
                    if window.find(("composer-unsent", 1_usize)).focused() == Some(true) {
                        break;
                    }
                    window.press("tab", cx);
                    window.render_frame(cx);
                }
                assert_eq!(
                    window.find(("composer-unsent", 1_usize)).focused(),
                    Some(true),
                    "{where_}"
                );
                window.press("enter", cx);
            });
            desk.with(cx, |window, cx| window.press("enter", cx));
            desk.with(cx, |window, cx| {
                assert!(!there(window, ("composer-unsent", 0_usize)), "{where_}");
                assert_eq!(window.find(BOX).focused(), Some(true), "{where_}");
                window.press("tab", cx);
                window.render_frame(cx);
                assert_eq!(
                    window.find_by_label(NAMED).focused(),
                    Some(true),
                    "{where_}"
                );
                assert_eq!(window.find_by_label(NAMED).value(), Some(MINE), "{where_}");
            });
            assert_eq!(asked(&desk), [], "{where_}");
            desk.with(cx, |window, _| window.remove_window());
            cx.update(|cx| design::set_interface_scale(InterfaceScale::default(), cx));
        }
    }
}

/// An example pressed on Skills while the workflow covers its chat: the words, or the
/// question about the message that is there, are what the person comes to see.
#[gpui_kit::test]
fn words_for_the_box_are_seen_where_a_workflow_covers_the_chat(cx: &mut TestAppContext) {
    const MINE: &str = "Dear Sam, about Friday";
    const BOX: &str = "Message Sovra";
    for size in SMALL {
        for typed in [None, Some(MINE)] {
            let where_ = format!("{size:?} {typed:?}");
            let desk = desk(cx, size, ThemeMode::Light);
            let model = morning();
            desk.list(cx, vec![model.row()]);
            chat_alone(&desk, cx, &model);
            if let Some(words) = typed {
                desk.with(cx, |window, cx| {
                    window.click("chat-composer-input", cx);
                    window.input(words, cx);
                });
            }
            desk.open(cx, &model);
            desk.with(cx, |window, _| {
                assert!(!there(window, "chat-composer-input"), "{where_}");
            });
            let shell = desk.shell.clone();
            cx.update(|cx| {
                shell.update(cx, |shell, cx| shell.select_tab(NavTab::Skills, cx));
            });
            desk.with(cx, |window, cx| {
                reveal(window, "sovra-skills-view", "skill-search", cx);
                window.click("skill-search", cx);
                window.input("table", cx);
            });
            desk.with(cx, |window, cx| {
                let example = ("skill-try-example", 0_usize);
                reveal(window, "sovra-skills-view", example, cx);
                window.click(example, cx);
            });
            desk.with(cx, |window, cx| {
                frames(window, cx);
                assert!(there(window, "chat-composer-input"), "{where_}");
                let held = window
                    .find_by_label(BOX)
                    .value()
                    .unwrap_or_default()
                    .to_owned();
                if let Some(words) = typed {
                    assert_eq!(held, words, "{where_}");
                    assert!(there(window, ("composer-unsent", 1_usize)), "{where_}");
                } else {
                    assert!(held.starts_with("/table "), "{where_}: {held}");
                    assert_eq!(window.find_by_label(BOX).focused(), Some(true), "{where_}");
                }
                window.remove_window();
            });
            cx.update(|cx| design::set_interface_scale(InterfaceScale::default(), cx));
        }
    }
}

/// Seen in the real window: in a short chat the question stood over the message box,
/// far below what was said last. It is the next thing that is said.
#[gpui_kit::test]
fn a_question_stands_right_under_what_was_said_last(cx: &mut TestAppContext) {
    for (size, mode) in [
        ((1500., 940., 100), ThemeMode::Dark),
        ((2560., 1400., 100), ThemeMode::Light),
        ((2560., 1400., 200), ThemeMode::Dark),
    ] {
        let where_ = format!("{size:?} {mode:?}");
        let desk = desk(cx, size, mode);
        let model = morning();
        let thread = workflow_chat_thread(&model.id(), "Morning summary", Timestamp(1));
        chat_alone(&desk, cx, &model);
        let hello = workflow_chat_line(&model.id(), "hello", "Hello", Timestamp(2));
        for event in workflow_line_events(thread.clone(), &hello, None) {
            desk.events.send_blocking(event).unwrap();
        }
        let asks = QuestionRow {
            chat: Some(thread.id.clone()),
            ..short(&model, "r1", "sure")
        };
        ask(&desk, cx, std::slice::from_ref(&asks));
        desk.with(cx, |window, cx| {
            frames(window, cx);
            let said = window.find(("assistant-answer", 0_usize)).bounds();
            let name = window.find(part(0, "title")).bounds();
            let gap = design::tokens(cx)
                .chat
                .message_padding
                .to_pixels(window.rem_size());
            assert!(
                name.top() >= said.bottom() && name.top() <= said.bottom() + gap * 3.,
                "{where_}: {name:?} under {said:?}"
            );
            let input = window.find("chat-composer-input").bounds();
            let card = window.find(IN_THE_CHAT).bounds();
            assert!(card.bottom() <= input.top(), "{where_}");
        });
        // What is said meanwhile stands over it, and it stays the next thing to answer.
        let more = workflow_chat_line(&model.id(), "more", "One more thing", Timestamp(3));
        let thread = ChatThread {
            messages: vec![hello],
            ..thread
        };
        for event in workflow_line_events(thread, &more, None) {
            desk.events.send_blocking(event).unwrap();
        }
        desk.with(cx, |_, _| ());
        desk.with(cx, |window, cx| {
            frames(window, cx);
            let said = window.find(("assistant-answer", 1_usize)).bounds();
            let name = window.find(part(0, "title")).bounds();
            assert!(name.top() >= said.bottom(), "{where_}");
            window.remove_window();
        });
        cx.update(|cx| design::set_interface_scale(InterfaceScale::default(), cx));
    }
}

/// A long one is read from its start, though a chat keeps to its end.
#[gpui_kit::test]
fn a_long_question_in_a_chat_begins_at_its_start(cx: &mut TestAppContext) {
    let desk = desk(cx, (1500., 640., 100), ThemeMode::Light);
    let model = morning();
    chat_alone(&desk, cx, &model);
    ask(&desk, cx, &[long(&model, QuestionKind::YesOrNo)]);
    desk.with(cx, |window, cx| {
        frames(window, cx);
        frames(window, cx);
        let chat = window.find(THE_CHAT).bounds();
        for named in ["title", "read"] {
            let top = window.find(part(0, named)).bounds().top();
            assert!(
                top >= chat.top() - px(1.) && top < chat.center().y,
                "{named} at {top:?} in {chat:?}"
            );
        }
        assert!(is_off(window, "yes"), "it was not read to its end");
        // The arrow keys and the page keys read on in it.
        window.press("tab", cx);
    });
    desk.with(cx, |window, cx| read_through(window, 0, THE_CHAT, cx));
    desk.with(cx, |window, _| assert!(!is_off(window, "yes")));
}

/// Two workflows can have one name. The list tells them apart, and so does what one of
/// them asks.
#[gpui_kit::test]
fn a_question_has_the_name_its_workflow_has_in_the_list(cx: &mut TestAppContext) {
    let desk = desk(cx, (1500., 940., 100), ThemeMode::Dark);
    let model = morning();
    let older = Model::new("w0", "Morning summary", &[]);
    let older = WorkflowRow {
        created_at: Timestamp(0),
        ..older.row()
    };
    desk.list(cx, vec![model.row(), older]);
    chat_alone(&desk, cx, &model);
    ask(&desk, cx, &[short(&model, "r1", "sure")]);
    desk.with(cx, |window, _| {
        assert_eq!(
            says(window, 0, "title"),
            "\u{201c}Morning summary (2)\u{201d} asks you"
        );
    });
}
