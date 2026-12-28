//! The board of a workflow: its cards, the **+** between them, and what a
//! person does with either.
//!
//! The first tests are about the **+**. It was once drawn and did nothing
//! while the helper wrote about a workflow, while a run had not arrived yet,
//! and while another step was marked. Now one function says whether the board
//! can be changed, and a **+** is either there and works, or is not there and
//! the line under the name says why. The presses are the events a mouse makes,
//! with the slip of a pixel every hand has.

#![allow(
    clippy::unwrap_used,
    reason = "headless UI fixtures fail loudly when the scripted runtime is gone"
)]

use gpui_kit::component::ThemeMode;
use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{ElementId, TestAppContext, Window, px};
use sovra_core::workflow_builder::{BuildReply, PlanEvent, PlanId, PlanStanding};
use sovra_core::workflow_desk::{DeskCommand, PersonAt, Proposer};
use sovra_core::workflow_runs::WorkflowEvent;
use sovra_core::workflows::{
    AskKind, AskStep, Comparison, Edit, IfStep, Input, NO, OnExpiry, Reference, SequenceRef, Slot,
    Step, StepState, Template, Value, Who, YES,
};
use sovra_core::{Command, Event, Timestamp};

use super::workflow_building::{
    Desk, Model, add, bring, desk, label, notify, press_by_hand, settle, step, there,
};
use super::workflow_running::{asked, everything, hear, opened, page, row, watch};
use super::workflow_sample::say;

/// The least window, one with the pane beside the chat, and a wide one.
const PLACES: [(f32, f32, u16); 3] = [(640., 420., 100), (1500., 940., 100), (2560., 1400., 100)];

/// A yes/no question and the two paths after it, which are one card.
fn yes_or_no(name: &str, question: &str, then: Vec<Step>, otherwise: Vec<Step>) -> [Step; 2] {
    [
        Step::AskMeFirst(AskStep {
            id: step(name),
            question: Template::plain(question),
            answer: AskKind::Choice {
                options: vec![YES.to_owned(), NO.to_owned()],
            },
            who: vec![Who::Me],
            expires_after_ms: 600_000,
            on_expiry: OnExpiry::Refuse,
        }),
        Step::If(IfStep {
            id: step("which"),
            left: Reference::new(name, ["choice"]),
            test: Comparison::Equals {
                value: Input::Value(Value::text(YES)),
            },
            then,
            otherwise,
        }),
    ]
}

/// "Good morning", a yes/no question with a step on its first path, and an end
/// where both paths meet.
fn check_in() -> Model {
    let [sure, which] = yes_or_no(
        "sure",
        "Shall I look for your tasks?",
        vec![notify("found")],
        Vec::new(),
    );
    Model::new(
        "w1",
        "Morning summary",
        &[
            add(0, say("hello", "Good morning")),
            add(1, sure),
            add(2, which),
        ],
    )
}

fn at(sequence: SequenceRef, index: usize) -> Slot {
    Slot::new(sequence, index)
}

/// Every place of [`check_in`] a step can come to, by the key of its **+**.
fn places() -> [(&'static str, Slot); 6] {
    let of = || step("which");
    [
        ("top-0", at(SequenceRef::Top, 0)),
        ("top-1", at(SequenceRef::Top, 1)),
        ("which-yes-0", at(SequenceRef::Then { of: of() }, 0)),
        ("which-yes-1", at(SequenceRef::Then { of: of() }, 1)),
        ("which-no-0", at(SequenceRef::Otherwise { of: of() }, 0)),
        ("top-3", at(SequenceRef::Top, 3)),
    ]
}

fn plus(key: &str) -> ElementId {
    ElementId::Name(format!("workflow-add-{key}").into())
}

fn pluses(window: &Window) -> usize {
    window
        .elements()
        .iter()
        .filter(|one| {
            matches!(one.path().last(), Some(ElementId::Name(name))
                if name.starts_with("workflow-add-"))
        })
        .count()
}

/// Presses every **+** there is, each while something else is open or marked,
/// and each a second time.
fn every_plus_works(desk: &Desk, cx: &mut TestAppContext, context: &str) {
    everything(desk);
    for (key, _) in places() {
        desk.press(cx, "workflow-card-hello");
        desk.with(cx, |window, _| {
            assert!(
                there(window, "workflow-step-editor"),
                "{context}: a press opens a card"
            );
        });
        desk.press(cx, plus(key));
        desk.with(cx, |window, cx| {
            let context = format!("{context}, {key}");
            assert!(
                there(window, "workflow-picker"),
                "{context}: the list opens"
            );
            assert_eq!(
                window.find(plus(key)).expanded(),
                Some(true),
                "{context}: the + that was pressed is marked"
            );
            assert!(
                !there(window, "workflow-step-close"),
                "{context}: the card that was open is closed"
            );
            let (list, pane) = (
                window.find("workflow-picker").bounds(),
                window.find("workflow-board").bounds(),
            );
            assert!(
                list.left() >= pane.left() - px(1.)
                    && list.right() <= pane.right() + px(1.)
                    && list.top() >= pane.top() - px(1.)
                    && list.bottom() <= pane.bottom() + px(1.),
                "{context}: all of the list is in sight: {list:?} in {pane:?}"
            );
            press_again(window, key, cx);
        });
        desk.with(cx, |window, _| {
            assert!(
                !there(window, "workflow-picker"),
                "{context}, {key}: a second press closes it"
            );
        });
    }
    assert_eq!(everything(desk), [], "{context}: looking changes nothing");
}

/// The same **+** once more. The list may lie over it in a low window: then a
/// press beside the list is what closes it.
fn press_again(window: &mut Window, key: &str, cx: &mut gpui_kit::App) {
    let (list, plus_at) = (
        window.find("workflow-picker").bounds(),
        window.find(plus(key)).bounds(),
    );
    if list.contains(&plus_at.center()) {
        window.press("escape", cx);
    } else {
        press_by_hand(window, plus(key), cx);
    }
}

/// The helper's reply about `model`, as the chat it is written in says.
fn helper_stands(desk: &Desk, cx: &mut TestAppContext, model: &Model, reply: BuildReply) {
    desk.events
        .send_blocking(Event::WorkflowPlan(PlanEvent {
            session_id: "elsewhere".to_owned(),
            plan: PlanId::new("a"),
            standing: PlanStanding::Built {
                workflow: model.id(),
                reply,
            },
            assumptions: None,
        }))
        .unwrap();
    settle(cx);
    desk.with(cx, |_, _| ());
}

#[gpui_kit::test]
fn a_plus_works_beside_an_open_card_and_a_second_press_closes_the_list(cx: &mut TestAppContext) {
    for place in PLACES {
        let desk = desk(cx, place, ThemeMode::Dark);
        desk.open(cx, &check_in());
        every_plus_works(&desk, cx, &format!("{place:?}"));
    }
}

#[gpui_kit::test]
fn a_plus_works_while_the_helper_writes_about_the_workflow(cx: &mut TestAppContext) {
    for place in PLACES {
        for in_use in [false, true] {
            let desk = desk(cx, place, ThemeMode::Dark);
            let mut model = check_in();
            if in_use {
                model.turned_on();
            }
            desk.open(cx, &model);
            helper_stands(&desk, cx, &model, BuildReply::Going);
            every_plus_works(&desk, cx, &format!("{place:?}, in use: {in_use}"));
        }
    }
}

#[gpui_kit::test]
fn a_plus_works_from_the_press_on_run_until_the_run_is_over(cx: &mut TestAppContext) {
    for place in PLACES {
        let desk = desk(cx, place, ThemeMode::Dark);
        let model = check_in();
        desk.open(cx, &model);
        hear(&desk, cx, page(&model, Vec::new()));
        desk.press(cx, "workflow-run");
        assert_eq!(asked(&desk).len(), 1, "the run is asked for");
        every_plus_works(&desk, cx, &format!("{place:?}: it has not arrived"));

        hear(&desk, cx, page(&model, vec![row("r", 100)]));
        let mut run = watch(&model, "r", false);
        for (state, needs_you, context) in [
            (StepState::Running, false, "it runs"),
            (StepState::NeedsYou, true, "it waits for the person"),
            (StepState::Done, false, "it is over"),
        ] {
            run.steps[0].state = StepState::Done;
            run.steps[1].state = state;
            run.in_progress = state != StepState::Done;
            hear(&desk, cx, opened(&model, run.clone()));
            let mut listed = row("r", 100);
            (listed.in_progress, listed.needs_you) = (run.in_progress, needs_you);
            hear(&desk, cx, page(&model, vec![listed]));
            every_plus_works(&desk, cx, &format!("{place:?}: {context}"));
        }
    }
}

#[gpui_kit::test]
fn where_nothing_can_be_added_there_is_no_plus_and_the_reason_is_said(cx: &mut TestAppContext) {
    for place in PLACES {
        let desk = desk(cx, place, ThemeMode::Dark);
        let mut model = check_in();
        desk.open(cx, &model);
        // An older run is on the board.
        let mut old = row("r", 100);
        old.in_progress = false;
        hear(&desk, cx, page(&model, vec![old]));
        desk.press(cx, "workflow-more");
        desk.press(cx, "workflow-past-runs");
        desk.press(cx, ("workflow-run-row", 0usize));
        let mut run = watch(&model, "r", false);
        run.in_progress = false;
        run.started_at = Some(Timestamp(100));
        hear(&desk, cx, opened(&model, run));
        desk.with(cx, |window, _| {
            assert_eq!(pluses(window), 0, "{place:?}: how it was cannot be changed");
            assert!(
                label(window, "workflow-status").contains("1970"),
                "{place:?}: the line says which day this is"
            );
        });
        desk.press(cx, "workflow-back-to-now");
        desk.with(cx, |window, _| {
            assert!(pluses(window) > 0, "{place:?}: the + is back");
        });
        // A suggestion is on the board and waits for an answer.
        let suggested = model.proposed(vec![Edit::AddStep {
            at: Slot::new(SequenceRef::Top, 0),
            step: say("news", "Here is the news"),
        }]);
        desk.tell(cx, suggested);
        desk.with(cx, |window, cx| {
            assert_eq!(pluses(window), 0, "{place:?}: it is not made yet");
            assert!(there(window, "workflow-proposal"), "{place:?}: it asks");
            bring(window, "workflow-card-news", cx);
            assert!(label(window, "workflow-card-news").contains("New"));
        });
    }
}

#[gpui_kit::test]
fn a_step_chosen_at_a_plus_comes_there_and_is_open(cx: &mut TestAppContext) {
    for place in PLACES {
        for (key, slot) in places() {
            let desk = desk(cx, place, ThemeMode::Dark);
            let mut model = check_in();
            desk.open(cx, &model);
            everything(&desk);
            desk.press(cx, plus(key));
            desk.press(cx, "workflow-step-action-notify.show");
            let sent = everything(&desk);
            let [
                Command::WorkflowDesk(DeskCommand::ApplyEdits {
                    id,
                    edits,
                    by: Proposer::Person,
                    from: PersonAt::ThisComputer,
                }),
            ] = sent.as_slice()
            else {
                panic!("{place:?}, {key}: one change is made: {sent:?}");
            };
            assert_eq!(*id, model.id());
            let [Edit::AddStep { at, step }] = edits.as_slice() else {
                panic!("{place:?}, {key}: one step is added: {edits:?}");
            };
            assert_eq!(*at, slot, "{place:?}, {key}");
            let added = step.id().clone();
            let changed = model.edit(edits);
            desk.tell(cx, changed);
            desk.with(cx, |window, _| {
                assert!(!there(window, "workflow-picker"), "{place:?}, {key}");
                let card = window.find(ElementId::Name(format!("workflow-card-{added}").into()));
                assert_eq!(card.expanded(), Some(true), "{place:?}, {key}: it is open");
                assert!(card.visible(), "{place:?}, {key}: it is in sight");
            });
        }
    }
}

/// A question the run waits with is answered in the chat or in the pane, and
/// the board says whose turn it is.
#[gpui_kit::test]
fn a_card_that_waits_for_the_person_says_so(cx: &mut TestAppContext) {
    let desk = desk(cx, PLACES[1], ThemeMode::Dark);
    let model = check_in();
    desk.open(cx, &model);
    let mut going = row("r", 100);
    going.needs_you = true;
    hear(&desk, cx, page(&model, vec![going]));
    let mut run = watch(&model, "r", false);
    run.steps[0].state = StepState::Done;
    run.steps[1].state = StepState::NeedsYou;
    hear(&desk, cx, opened(&model, run));
    hear(
        &desk,
        cx,
        WorkflowEvent::Questions {
            questions: Vec::new(),
            more: 0,
        },
    );
    desk.with(cx, |window, _| {
        assert!(there(window, "workflow-turn-sure"));
        assert!(label(window, "workflow-status").starts_with("Waiting for you"));
    });
}
