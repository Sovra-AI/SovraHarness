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
use gpui_kit::test::{TestEventExt as _, TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{ElementId, TestAppContext, Window, point, px};
use sovra_core::models::InterfaceScale;
use sovra_core::workflow_builder::{BuildReply, PlanEvent, PlanId, PlanStanding};
use sovra_core::workflow_desk::{DeskCommand, PersonAt, Proposer};
use sovra_core::workflow_runs::WorkflowEvent;
use sovra_core::workflows::{
    AskKind, AskStep, Board, BuiltinAction, Comparison, Edit, IfStep, Input, NO, OnExpiry,
    Reference, SequenceRef, Slot, Step, StepState, Template, Value, Who, YES, board,
    readable_answer,
};
use sovra_core::{Command, Event, Timestamp};
use sovra_ui::design;

use super::workflow_building::{
    Desk, Model, add, bring, check_fits, desk, label, notify, press_at, press_by_hand, settle,
    step, there, wheel_over, zone,
};
use super::workflow_running::{asked, everything, hear, opened, page, row, watch};
use super::workflow_sample::{act, family, largest, say, text};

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
pub(super) fn check_in() -> Model {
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

/// The second press of a double click falls on what the first one opened. It
/// closes nothing again and chooses nothing.
#[gpui_kit::test]
fn a_double_click_opens_once(cx: &mut TestAppContext) {
    for place in PLACES {
        let desk = desk(cx, place, ThemeMode::Dark);
        desk.open(cx, &check_in());
        everything(&desk);
        for (pressed, opens) in places()
            .map(|(key, _)| (plus(key), "workflow-picker"))
            .into_iter()
            .chain([
                ("workflow-card-hello".into(), "workflow-step-close"),
                ("workflow-start".into(), "workflow-step-close"),
                ("workflow-more".into(), "workflow-menu"),
            ])
        {
            let context = format!("{place:?}, {pressed:?}");
            desk.with(cx, |window, cx| {
                bring(window, pressed.clone(), cx);
                let at = window.find(pressed.clone()).bounds().center();
                press_at(window, at, 1, cx);
                press_at(window, at, 2, cx);
            });
            desk.with(cx, |window, cx| {
                assert!(there(window, opens), "{context}: it stays open");
                window.press("escape", cx);
            });
            desk.with(cx, |window, _| {
                assert!(!there(window, opens), "{context}: Escape closes it");
            });
            assert_eq!(everything(&desk), [], "{context}: nothing is chosen");
        }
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

// ---------------------------------------------------------------------------
// The keyboard alone
// ---------------------------------------------------------------------------

/// Every size the board is judged at, with the text as large as it goes.
const EVERYWHERE: [(f32, f32, u16); 5] = [
    (640., 420., 100),
    (1000., 1000., 100),
    (1500., 940., 100),
    (2560., 1400., 100),
    (640., 420., 200),
];

fn card(step: &str) -> ElementId {
    ElementId::Name(format!("workflow-card-{step}").into())
}

/// Tab until the board has the keyboard.
pub(super) fn into_the_board(window: &mut Window, cx: &mut gpui_kit::App) {
    for _ in 0..60 {
        if window.find("workflow-board").focused() == Some(true) {
            return;
        }
        window.press("tab", cx);
        window.render_frame(cx);
    }
    panic!("Tab reaches the board");
}

/// The one part of the board the keyboard is on, as a screen reader names it.
pub(super) fn marked(window: &Window) -> String {
    let board = ElementId::Name("workflow-board".into());
    let marked: Vec<String> = window
        .elements()
        .iter()
        .filter(|one| one.path().contains(&board) && one.selected() == Some(true))
        .filter_map(|one| match one.path().last() {
            Some(ElementId::Name(name)) => Some(name.to_string()),
            _ => None,
        })
        .collect();
    let [one] = marked.as_slice() else {
        panic!("one thing is marked: {marked:?}");
    };
    one.clone()
}

pub(super) fn key(desk: &Desk, cx: &mut TestAppContext, key: &str) {
    desk.with(cx, |window, cx| window.press(key, cx));
    desk.with(cx, |_, _| ());
}

fn the_edits(desk: &Desk) -> Vec<Edit> {
    let sent = everything(desk);
    let [Command::WorkflowDesk(DeskCommand::ApplyEdits { edits, .. })] = sent.as_slice() else {
        panic!("one change is made: {sent:?}");
    };
    edits.clone()
}

/// The picture of `model` as the core lays it out.
fn picture(model: &Model) -> Board {
    let view = model.view();
    board(&model.definition, &model.catalogue, &view.report, &zone())
}

fn title(model: &Model, step_name: &str) -> String {
    picture(model).card(&step(step_name)).unwrap().title.clone()
}

#[gpui_kit::test]
fn arrows_go_from_card_to_card_and_enter_opens_one(cx: &mut TestAppContext) {
    for place in EVERYWHERE {
        let desk = desk(cx, place, ThemeMode::Dark);
        let model = check_in();
        desk.open(cx, &model);
        desk.with(cx, into_the_board);
        key(&desk, cx, "home");
        for next in [
            "workflow-start",
            "workflow-card-hello",
            "workflow-card-sure",
            "workflow-card-found",
        ] {
            desk.with(cx, |window, _| {
                assert_eq!(marked(window), next, "{place:?}");
                let (part, board) = (
                    window.find(next).bounds(),
                    window.find("workflow-board").bounds(),
                );
                assert!(
                    part.top() >= board.top() - px(1.)
                        && (part.bottom() <= board.bottom() + px(1.)
                            || part.size.height > board.size.height),
                    "{place:?}: {next} is in sight: {part:?} in {board:?}"
                );
            });
            key(&desk, cx, "down");
        }
        // From a card with two paths, left and right go into them.
        key(&desk, cx, "home");
        key(&desk, cx, "down");
        key(&desk, cx, "down");
        key(&desk, cx, "right");
        desk.with(cx, |window, _| {
            assert_eq!(marked(window), "workflow-add-which-no-0", "{place:?}");
        });
        key(&desk, cx, "left");
        desk.with(cx, |window, _| {
            assert_eq!(marked(window), "workflow-card-found", "{place:?}");
        });
        // Enter opens the card, and Escape leads back to it.
        key(&desk, cx, "enter");
        desk.with(cx, |window, _| {
            assert_eq!(
                window.find(card("found")).expanded(),
                Some(true),
                "{place:?}"
            );
        });
        key(&desk, cx, "escape");
        desk.with(cx, |window, _| {
            assert!(!there(window, "workflow-step-close"), "{place:?}");
            assert_eq!(
                window.find("workflow-board").focused(),
                Some(true),
                "{place:?}"
            );
            assert_eq!(marked(window), "workflow-card-found", "{place:?}");
        });
        assert_eq!(everything(&desk), [], "{place:?}: looking changes nothing");
        desk.with(cx, |window, _| window.remove_window());
        cx.update(|cx| design::set_interface_scale(InterfaceScale::default(), cx));
    }
}

#[gpui_kit::test]
fn a_key_adds_after_a_card_and_escape_comes_back_to_it(cx: &mut TestAppContext) {
    for place in EVERYWHERE {
        let desk = desk(cx, place, ThemeMode::Dark);
        let model = check_in();
        desk.open(cx, &model);
        desk.with(cx, into_the_board);
        key(&desk, cx, "home");
        key(&desk, cx, "down");
        key(&desk, cx, "a");
        desk.with(cx, |window, _| {
            assert!(there(window, "workflow-picker"), "{place:?}");
            assert_eq!(
                window.find(plus("top-1")).expanded(),
                Some(true),
                "{place:?}"
            );
        });
        key(&desk, cx, "escape");
        desk.with(cx, |window, _| {
            assert!(!there(window, "workflow-picker"), "{place:?}");
            assert_eq!(
                window.find("workflow-board").focused(),
                Some(true),
                "{place:?}"
            );
        });
        // An empty path is a stop of its own, and Enter opens the list there.
        key(&desk, cx, "end");
        for _ in 0..8 {
            if desk.with(cx, |window, _| marked(window)) == "workflow-add-which-no-0" {
                break;
            }
            key(&desk, cx, "up");
        }
        key(&desk, cx, "enter");
        desk.with(cx, |window, _| {
            assert!(there(window, "workflow-picker"), "{place:?}");
            assert_eq!(
                window.find(plus("which-no-0")).expanded(),
                Some(true),
                "{place:?}"
            );
            window.remove_window();
        });
        cx.update(|cx| design::set_interface_scale(InterfaceScale::default(), cx));
    }
}

#[gpui_kit::test]
fn delete_takes_a_card_away_at_once_and_undo_brings_it_back(cx: &mut TestAppContext) {
    for place in EVERYWHERE {
        let desk = desk(cx, place, ThemeMode::Dark);
        let mut model = check_in();
        desk.open(cx, &model);
        let gone = title(&model, "sure");
        desk.with(cx, into_the_board);
        for stop in ["home", "down", "down"] {
            key(&desk, cx, stop);
        }
        everything(&desk);
        key(&desk, cx, "delete");
        // One card is two steps of the workflow, and both go.
        let edits = the_edits(&desk);
        assert_eq!(
            edits,
            picture(&model).removal(&step("sure")),
            "{place:?}: with what is on its paths"
        );
        let changed = model.edit(&edits);
        desk.tell(cx, changed);
        desk.with(cx, |window, _| {
            assert!(!there(window, card("sure")), "{place:?}");
            assert!(
                label(window, "workflow-happened").contains(&gone),
                "{place:?}: {}",
                label(window, "workflow-happened")
            );
            assert_eq!(
                window.find("workflow-board").focused(),
                Some(true),
                "{place:?}: the keyboard stays"
            );
            assert_eq!(marked(window), "workflow-card-hello", "{place:?}");
        });
        desk.press(cx, "workflow-happened-undo");
        assert_eq!(
            everything(&desk),
            [Command::WorkflowDesk(DeskCommand::Undo { id: model.id() })],
            "{place:?}"
        );
        desk.with(cx, |window, _| window.remove_window());
        cx.update(|cx| design::set_interface_scale(InterfaceScale::default(), cx));
    }
}

#[gpui_kit::test]
fn a_card_is_moved_with_the_keys_alone(cx: &mut TestAppContext) {
    for place in EVERYWHERE {
        let desk = desk(cx, place, ThemeMode::Dark);
        let model = check_in();
        desk.open(cx, &model);
        desk.with(cx, into_the_board);
        for stop in ["home", "down", "m"] {
            key(&desk, cx, stop);
        }
        everything(&desk);
        // Every place it can go to is offered, and the marked one is said.
        let offered = [
            "workflow-place-which-yes-0",
            "workflow-place-which-yes-1",
            "workflow-place-which-no-0",
            "workflow-place-top-3",
        ];
        for next in offered {
            desk.with(cx, |window, _| {
                assert_eq!(marked(window), next, "{place:?}");
                assert!(
                    label(window, "workflow-board-hint").contains("Enter puts it there"),
                    "{place:?}"
                );
            });
            key(&desk, cx, "down");
        }
        // Escape leaves it where it was.
        key(&desk, cx, "escape");
        assert_eq!(everything(&desk), [], "{place:?}");
        for press in ["m", "end", "enter"] {
            key(&desk, cx, press);
        }
        assert_eq!(
            the_edits(&desk),
            [Edit::MoveStep {
                step: step("hello"),
                to: at(SequenceRef::Top, 3)
            }],
            "{place:?}"
        );
        desk.with(cx, |window, _| window.remove_window());
        cx.update(|cx| design::set_interface_scale(InterfaceScale::default(), cx));
    }
}

// ---------------------------------------------------------------------------
// Carrying a card
// ---------------------------------------------------------------------------

/// Takes hold of the card of `from`, carries it over the **+** of `to` and lets
/// go, or presses Escape first.
fn carry(desk: &Desk, cx: &mut TestAppContext, from: &str, to: &str, lets_go: bool) {
    use gpui_kit::InputEvent as _;
    let button = gpui_kit::MouseButton::Left;
    desk.with(cx, |window, cx| {
        bring(window, card(from), cx);
        let modifiers = window.modifiers();
        let start = window.find(card(from)).bounds().center();
        let end = window.find(plus(to)).bounds().center();
        let moved = |position| {
            gpui_kit::MouseMoveEvent {
                position,
                pressed_button: Some(button),
                modifiers,
            }
            .to_platform_input()
        };
        window.pointer_move(start, None, cx);
        window.dispatch_event(
            gpui_kit::MouseDownEvent {
                button,
                position: start,
                modifiers,
                click_count: 1,
                first_mouse: false,
            }
            .to_platform_input(),
            cx,
        );
        window.render_frame(cx);
        // A slip of the hand carries nothing.
        window.dispatch_event(moved(point(start.x + px(2.), start.y + px(1.))), cx);
        window.render_frame(cx);
        assert!(!there(window, "workflow-carried"));
        for part in [0.25, 0.5, 0.75, 1.] {
            window.dispatch_event(
                moved(point(
                    start.x + (end.x - start.x) * part,
                    start.y + (end.y - start.y) * part,
                )),
                cx,
            );
            window.render_frame(cx);
        }
        assert!(
            there(window, "workflow-carried"),
            "it goes with the pointer"
        );
        let lit = marked(window);
        assert!(lit.ends_with(to), "{lit} and not {to}");
        assert!(label(window, "workflow-board-hint").starts_with("Let go to put it"));
        if !lets_go {
            window.press("escape", cx);
            window.render_frame(cx);
        }
        window.dispatch_event(
            gpui_kit::MouseUpEvent {
                button,
                position: end,
                modifiers,
                click_count: 1,
            }
            .to_platform_input(),
            cx,
        );
    });
    desk.with(cx, |window, _| {
        assert!(!there(window, "workflow-carried"));
    });
}

#[gpui_kit::test]
fn a_card_is_carried_onto_the_line_and_into_a_path(cx: &mut TestAppContext) {
    // Tall enough for the whole of it to be in sight at once.
    for place in [(1000., 1000., 100), (1500., 940., 100), (2560., 1400., 100)] {
        for (to, slot) in [
            (
                "which-no-0",
                at(SequenceRef::Otherwise { of: step("which") }, 0),
            ),
            ("top-3", at(SequenceRef::Top, 3)),
        ] {
            let desk = desk(cx, place, ThemeMode::Dark);
            desk.open(cx, &check_in());
            everything(&desk);
            carry(&desk, cx, "hello", to, false);
            assert_eq!(everything(&desk), [], "{place:?}: Escape puts it back");
            carry(&desk, cx, "hello", to, true);
            assert_eq!(
                the_edits(&desk),
                [Edit::MoveStep {
                    step: step("hello"),
                    to: slot
                }],
                "{place:?}"
            );
            desk.with(cx, |window, _| {
                assert!(
                    !there(window, "workflow-step-close"),
                    "{place:?}: it is not opened"
                );
                window.remove_window();
            });
        }
        let desk = desk(cx, place, ThemeMode::Dark);
        let mut model = check_in();
        desk.open(cx, &model);
        everything(&desk);
        // A question goes with the paths that follow it.
        carry(&desk, cx, "sure", "top-0", true);
        let edits = the_edits(&desk);
        assert_eq!(edits.len(), 2, "{place:?}: {edits:?}");
        let changed = model.edit(&edits);
        desk.tell(cx, changed);
        let order: Vec<_> = model
            .definition
            .steps
            .iter()
            .map(|step| step.id().to_string())
            .collect();
        assert_eq!(order, ["sure", "which", "hello"], "{place:?}");
        desk.with(cx, |window, _| window.remove_window());
    }
}

// ---------------------------------------------------------------------------
// What is on a card, and that it can be read everywhere
// ---------------------------------------------------------------------------

#[gpui_kit::test]
fn every_card_fits_in_both_themes_at_every_size(cx: &mut TestAppContext) {
    for place in EVERYWHERE {
        for mode in [ThemeMode::Dark, ThemeMode::Light] {
            let desk = desk(cx, place, mode);
            let mut model = Model::new("w1", "One of everything", &[]);
            model.definition = family();
            desk.open(cx, &model);
            let cards = picture(&model);
            for one in cards.cards() {
                desk.with(cx, |window, cx| {
                    let context = format!("{place:?} {mode:?} {}", one.title);
                    bring(window, card(&one.step.to_string()), cx);
                    check_fits(window, &["workflow-actions"], &context);
                    let said = label(window, card(&one.step.to_string()));
                    assert!(said.starts_with(&one.title), "{context}: {said}");
                    for need in &one.needs {
                        assert!(
                            said.contains(&format!("To fill in: {need}")),
                            "{context}: {said}"
                        );
                    }
                });
            }
            desk.with(cx, |window, _| window.remove_window());
            cx.update(|cx| design::set_interface_scale(InterfaceScale::default(), cx));
        }
    }
}

/// The largest workflow Sovra takes.
#[gpui_kit::test]
fn two_hundred_steps_are_all_reached_and_few_of_them_are_drawn(cx: &mut TestAppContext) {
    for place in EVERYWHERE {
        let desk = desk(cx, place, ThemeMode::Dark);
        let mut model = Model::new("w1", "The largest", &[]);
        model.definition = largest();
        desk.open(cx, &model);
        let cards = picture(&model).cards().len();
        assert_eq!(cards, 200);
        let drawn = |window: &Window| {
            window
                .elements()
                .iter()
                .filter(|one| {
                    matches!(one.path().last(), Some(ElementId::Name(name))
                        if name.starts_with("workflow-card-"))
                })
                .count()
        };
        desk.with(cx, |window, cx| {
            // The wheel reaches the end, and a key comes back to the start.
            for _ in 0..200 {
                wheel_over(window, "workflow-board", px(-2000.), cx);
            }
            assert!(there(window, plus("top-80")), "{place:?}");
            assert!(drawn(window) < 60, "{place:?}: {}", drawn(window));
            into_the_board(window, cx);
            window.press("home", cx);
        });
        desk.with(cx, |window, _| {
            assert_eq!(marked(window), "workflow-start", "{place:?}");
            assert!(window.find("workflow-start").visible(), "{place:?}");
            assert!(there(window, card("a0")), "{place:?}");
            assert!(drawn(window) < 60, "{place:?}: {}", drawn(window));
        });
        key(&desk, cx, "end");
        desk.with(cx, |window, _| {
            let last = marked(window);
            let (last, board) = (
                window.find(ElementId::Name(last.into())).bounds(),
                window.find("workflow-board").bounds(),
            );
            assert!(
                last.top() >= board.top() - px(1.) && last.top() < board.bottom(),
                "{place:?}: {last:?} in {board:?}"
            );
            window.remove_window();
        });
        cx.update(|cx| design::set_interface_scale(InterfaceScale::default(), cx));
    }
}

/// What a step gave is told in words and in a table, and never as the raw
/// answer of an app.
#[gpui_kit::test]
fn a_run_says_on_each_card_what_came_of_it(cx: &mut TestAppContext) {
    for place in EVERYWHERE {
        for mode in [ThemeMode::Dark, ThemeMode::Light] {
            let where_ = format!("{place:?} {mode:?}");
            let desk = desk(cx, place, mode);
            let model = check_in();
            desk.open(cx, &model);
            hear(&desk, cx, page(&model, vec![row("r", 100)]));
            let mut run = watch(&model, "r", false);
            let answer = r#"[{"object":"page","id":"1f2","url":"https://www.notion.so/1f2","properties":{
                "Name":{"type":"title","title":[{"plain_text":"Send the invoice"}]},
                "Due":{"type":"date","date":{"start":"2026-12-29"}}}},
                {"object":"page","id":"1f3","url":"https://www.notion.so/1f3","properties":{
                "Name":{"type":"title","title":[{"plain_text":"Book the train"}]},
                "Due":{"type":"date","date":{"start":"2026-12-30"}}}}]"#;
            for ran in &mut run.steps {
                ran.state = StepState::Done;
            }
            run.steps[0].gave = Some(readable_answer(
                answer,
                &zone(),
                Timestamp(1_830_000_000_000),
            ));
            let failed = run
                .steps
                .iter_mut()
                .find(|ran| ran.step == step("found"))
                .expect("the step on the yes path is told");
            failed.state = StepState::Failed;
            failed.why = Some("Notion did not answer.".to_owned());
            run.in_progress = false;
            hear(&desk, cx, opened(&model, run));
            desk.with(cx, |window, cx| {
                bring(window, "workflow-answer-hello", cx);
                let said: String = window
                    .elements()
                    .iter()
                    .filter_map(|one| one.label().map(|label| format!("{label}\n")))
                    .collect();
                for raw in ["{", "plain_text", "notion.so", "1f2"] {
                    assert!(!said.contains(raw), "{where_}: “{raw}” is not for a person");
                }
                assert_eq!(
                    label(window, "workflow-answer-hello"),
                    "What came back: 2 rows",
                    "{where_}"
                );
                check_fits(window, &["workflow-actions"], &where_);
                bring(window, "workflow-why-found", cx);
                assert_eq!(
                    label(window, "workflow-why-found"),
                    "Notion did not answer.",
                    "{where_}"
                );
                window.remove_window();
            });
            cx.update(|cx| design::set_interface_scale(InterfaceScale::default(), cx));
        }
    }
}

/// Seen in the real window: both ways were called "Ask me", which is the card they
/// come from. Who only hears them has to be told where they lead.
#[gpui_kit::test]
fn the_two_ways_say_where_they_lead(cx: &mut TestAppContext) {
    for place in PLACES {
        let desk = desk(cx, place, ThemeMode::Dark);
        let model = check_in();
        desk.open(cx, &model);
        desk.with(cx, |window, cx| {
            bring(window, "workflow-path-sure-yes", cx);
            assert_eq!(
                label(window, "workflow-path-sure-yes"),
                format!("Yes: {}", title(&model, "found")),
                "{place:?}"
            );
            bring(window, "workflow-path-sure-no", cx);
            assert_eq!(
                label(window, "workflow-path-sure-no"),
                "No: nothing yet",
                "{place:?}"
            );
            window.remove_window();
        });
    }
}

/// Seen in the real window: "Reply warmly and say more. Looks at", and then nothing. What
/// the AI looks at had no room left on the card.
#[gpui_kit::test]
fn a_card_shows_what_the_ai_looks_at_however_long_the_question_is(cx: &mut TestAppContext) {
    let long = "Reply warmly, say more about it, and tell me what I could do next about all of it.";
    for place in PLACES {
        for asked in ["Reply warmly and say more.", long] {
            let desk = desk(cx, place, ThemeMode::Dark);
            let said = Input::From(Reference::new("reply", ["answer"]));
            let first = [("question", text("Think of a greeting."))];
            let then = [("question", text(asked)), ("text", said)];
            let model = Model::new(
                "w1",
                "Morning summary",
                &[
                    add(0, act("reply", BuiltinAction::AiAnswer, &first)),
                    add(1, act("more", BuiltinAction::AiAnswer, &then)),
                ],
            );
            desk.open(cx, &model);
            desk.with(cx, |window, cx| {
                bring(window, card("more"), cx);
                let context = format!("{place:?} {asked}");
                let whole = window.find(card("more")).bounds();
                let line = window.find("workflow-looks-at-more").bounds();
                assert!(line.size.height > px(8.), "{context}");
                assert!(
                    line.top() >= whole.top()
                        && line.bottom() <= whole.bottom()
                        && line.left() >= whole.left()
                        && line.right() <= whole.right(),
                    "{context}: {line:?} in {whole:?}"
                );
                let says = label(window, card("more"));
                // Two steps ask the AI, so it says which answer is meant.
                assert!(
                    says.ends_with(
                        " Looks at the AI's answer to \u{201c}Think of a greeting.\u{201d}."
                    ),
                    "{says}"
                );
                assert!(
                    !there(window, "workflow-looks-at-reply"),
                    "it was given nothing to read"
                );
                window.remove_window();
            });
        }
    }
}

/// Escape closes what is open, one thing at a time, and then has nothing to do. What a
/// person has just run stays on the cards for them to look at.
#[gpui_kit::test]
fn escape_leaves_a_finished_run_on_the_board(cx: &mut TestAppContext) {
    let desk = desk(cx, PLACES[1], ThemeMode::Dark);
    let model = check_in();
    desk.open(cx, &model);
    hear(&desk, cx, page(&model, vec![row("r", 100)]));
    let mut run = watch(&model, "r", false);
    for ran in &mut run.steps {
        ran.state = StepState::Done;
    }
    run.steps[0].gave = Some(readable_answer(
        "Two tasks are due.",
        &zone(),
        Timestamp(1_830_000_000_000),
    ));
    run.in_progress = false;
    hear(&desk, cx, opened(&model, run));
    let gave = |window: &Window| there(window, "workflow-answer-hello");
    desk.with(cx, |window, cx| {
        assert!(gave(window));
        window.click(card("hello"), cx);
    });
    key(&desk, cx, "escape");
    desk.with(cx, |window, _| {
        assert!(!there(window, "workflow-step-editor"), "it closes the card");
        assert!(gave(window), "and leaves the run");
    });
    for _ in 0..3 {
        key(&desk, cx, "escape");
    }
    desk.with(cx, |window, _| {
        assert!(there(window, "workflow-pane"));
        assert!(gave(window), "there is nothing else to close");
    });
}
