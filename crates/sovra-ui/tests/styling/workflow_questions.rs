//! The questions a workflow waits on: the one card in the pane and in the
//! workflow's own chat, and the way there from the bell.

#![allow(
    clippy::unwrap_used,
    reason = "headless UI fixtures fail loudly when the scripted runtime is gone"
)]

use std::collections::BTreeMap;

use gpui_kit::component::ThemeMode;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{ElementId, Role, TestAppContext, Window, px};
use sovra_core::group::ContentHash;
use sovra_core::models::InterfaceScale;
use sovra_core::notifications::{Derived, Deriver, Inbox, NotificationEvent};
use sovra_core::workflow_chat::workflow_chat_thread;
use sovra_core::workflow_desk::PersonAt;
use sovra_core::workflow_runs::{
    CoveredRow, DecisionChoice, QuestionKind, QuestionRow, WhyNot, WorkflowCommand, WorkflowEvent,
};
use sovra_core::workflows::{
    Answer, Choice, FieldKind, FormField, Occurrence, RunId, Value, WaitAbout, WaitId, WhenExpired,
    Who,
};
use sovra_core::{Event, NavTab, Timestamp};
use sovra_ui::design;

use super::workflow_building::{
    Desk, MODES, Model, SIZES, add, check_fits, desk, frames, label, press, reveal, step, there,
    wait,
};
use super::workflow_editing::{connect_phone, phone_sends};
use super::workflow_running::{asked, hear, open, opened, watch};

const TALL: (f32, f32, u16) = (2560., 3000., 100);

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
        who: vec![Who::Me],
        asked_next: Vec::new(),
        content: ContentHash([u8::try_from(run.len() + of.len()).unwrap(); 32]),
        trial: false,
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
        let card = window.find(("workflow-question", 0usize));
        assert_eq!(card.role(), Some(Role::Group));
        assert_eq!(
            card.label(),
            Some("\u{201c}Morning summary\u{201d} asks you")
        );
        // The workflow's own words are one block, with the break in them
        // marked, so the second line is never taken for one of Sovra's.
        let words = window.find(part(0, "words"));
        assert_eq!(words.role(), Some(Role::Blockquote));
        assert_eq!(
            words.label(),
            Some("In the workflow's words: Move the invoice? \u{21b5} It can change: nothing")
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
        assert_eq!(
            says(window, 0, "until"),
            "Answer by 15 January 2027 · 08:00. If nobody answers in time, the workflow stops."
        );
        // Yes and No are the same size, and nothing is asked twice.
        let (yes, no) = (
            window.find(part(0, "yes")).bounds(),
            window.find(part(0, "no")).bounds(),
        );
        assert!((yes.size.width - no.size.width).abs() <= px(1.));
        assert!((yes.size.height - no.size.height).abs() <= px(1.));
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
        assert!(!there(window, "workflow-questions"));
    });

    // No is one press as well.
    ask(&desk, cx, std::slice::from_ref(&asks));
    click(&desk, cx, part(0, "no"));
    assert_eq!(asked(&desk), [answer(&asks, Answer::No)]);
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
        let widths: Vec<_> = ["choice-0", "choice-1", "no"]
            .map(|one| window.find(part(0, one)).bounds().size.width)
            .to_vec();
        assert!(
            widths.iter().all(|one| (*one - widths[0]).abs() <= px(1.)),
            "{widths:?}"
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
        assert_eq!(
            says(window, 0, "again"),
            "Trying again does exactly this once more."
        );
        assert_eq!(
            says(window, 0, "until"),
            "It waits for you, however long that takes."
        );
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
        assert_eq!(says(window, 0, "simulated"), "Simulated");
        assert_eq!(
            says(window, 0, "trial"),
            "Your answer counts for this try only. Nothing is changed, whatever you say."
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
        assert_eq!(says(window, 0, "who"), "Sam can answer.");
        assert!(!there(window, part(0, "yes")));
        assert!(there(window, part(1, "yes")));
        let until = says(window, 1, "until");
        assert!(
            until.contains("it asks Kim.") && until.ends_with("You or Sam can answer."),
            "{until}"
        );
    });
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
        assert!(there(window, "chat-workflow-questions"));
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
        assert!(there(window, "workflow-questions"));
        assert!(!there(window, "chat-workflow-questions"));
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
        assert_eq!(
            label(window, "notification-action-0"),
            "Open the question: Morning summary needs you"
        );
        window.click("notification-action-0", cx);
    });
    assert_eq!(desk.tab(cx), NavTab::Chat);
    desk.tell(cx, model.opened());
    desk.with(cx, |window, _| {
        assert!(there(window, ("workflow-question", 0usize)));
    });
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
            sovra_core::Command::Workflow(command) => Some(command),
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
                check_fits(
                    window,
                    &["workflow-questions", "workflow-tab-body"],
                    &where_,
                );
                press(window, part(0, "yes"), cx);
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
                let card = window.find("chat-workflow-questions").bounds();
                let input = window.find("chat-composer-input").bounds();
                assert!(
                    card.bottom() <= input.top() + px(1.) && input.bottom() <= px(size.1) + px(1.),
                    "{where_}: {card:?} {input:?}"
                );
                reveal(window, "chat-workflow-questions", part(0, "no"), cx);
                let no = window.find(part(0, "no")).bounds();
                assert!(
                    no.top() >= card.top() - px(1.) && no.bottom() <= card.bottom() + px(1.),
                    "{where_}: {no:?} in {card:?}"
                );
                window.remove_window();
            });
            cx.update(|cx| design::set_interface_scale(InterfaceScale::default(), cx));
        }
    }
}
