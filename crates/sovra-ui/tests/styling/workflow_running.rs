//! Trying, running and stopping a workflow from its pane.
//!
//! The runtime is a loopback. Each test reads the exact commands the pane
//! sends and scripts what the service that runs workflows would answer.

#![allow(
    clippy::unwrap_used,
    reason = "headless UI fixtures fail loudly when the scripted runtime is gone"
)]

use gpui_kit::component::ThemeMode;
use gpui_kit::test::TestWindowExt;
use gpui_kit::{ElementId, TestAppContext, Window, px};
use sovra_core::models::InterfaceScale;
use sovra_core::workflow_desk::{DeskCommand, DeskEvent, NewToAgree, PersonAt, TEST_RUN_WILL};
use sovra_core::workflow_runs::{
    MadeFrom, RunRow, RunWatch, StartAnswer, TryAnswer, WhyNot, WorkflowCommand, WorkflowEvent,
    WorkflowRuns,
};
use sovra_core::workflows::{
    BuiltinAction, DefinitionHash, Edit, RunId, StartTime, StepId, StepState, StepView,
    TrialResult, When, WouldKind, WouldView,
};
use sovra_core::{Command, Event, Timestamp};
use sovra_ui::design;

use super::workflow_building::{
    Desk, MODES, Model, SIZES, add, bring, buttons_stay, desk, frames, label, press, second_press,
    settle, there, type_into, unfinished,
};
use super::workflow_sample::{PAID, act, note, say, text, tidy};

const WIDE: (f32, f32, u16) = (1600., 1000., 100);

// ---------------------------------------------------------------------------
// A service that answers as the real one does
// ---------------------------------------------------------------------------

/// Every command about runs the window sent since this was last asked.
pub(super) fn asked(desk: &Desk) -> Vec<WorkflowCommand> {
    everything(desk)
        .into_iter()
        .filter_map(|command| match command {
            Command::Workflow(command) => Some(command),
            _ => None,
        })
        .collect()
}

/// Every command to the desk or about runs, in the order they were sent.
pub(super) fn everything(desk: &Desk) -> Vec<Command> {
    std::iter::from_fn(|| desk.commands.try_recv().ok())
        .filter(|command| matches!(command, Command::Workflow(_) | Command::WorkflowDesk(_)))
        .collect()
}

/// What the service says, folded and drawn.
pub(super) fn hear(desk: &Desk, cx: &mut TestAppContext, event: WorkflowEvent) {
    desk.events.send_blocking(Event::Workflow(event)).unwrap();
    settle(cx);
    desk.with(cx, |_, _| ());
}

/// The name of the `n`th press in a window of these tests.
pub(super) fn named(what: &str, n: usize) -> String {
    format!("{what}-{:032x}-{n}", 0)
}

pub(super) fn row(run: &str, at: i64) -> RunRow {
    RunRow {
        run: RunId::from(run),
        status: "Running.".to_owned(),
        started_by: None,
        started_at: Some(Timestamp(at)),
        ended_at: None,
        in_progress: true,
        trial: false,
        waiting_its_turn: false,
        needs_you: false,
    }
}

pub(super) fn page(model: &Model, runs: Vec<RunRow>) -> WorkflowEvent {
    WorkflowEvent::Runs {
        runs: Box::new(WorkflowRuns {
            workflow: model.id(),
            runs,
            older: 0,
            not_run: Vec::new(),
        }),
    }
}

/// A run of the workflow as it is now that has just started.
pub(super) fn watch(model: &Model, run: &str, trial: bool) -> RunWatch {
    RunWatch {
        run: RunId::from(run),
        workflow: Some(model.id()),
        title: model.definition.title.clone(),
        definition: Some(model.definition.hash()),
        status: "Running.".to_owned(),
        in_progress: true,
        steps: model
            .definition
            .outline()
            .into_iter()
            .map(|row| StepView {
                step: row.step.id().clone(),
                number: row.number,
                depth: row.depth,
                state: StepState::NotYet,
                tries: 0,
                started_at: None,
                ended_at: None,
                would: None,
                why: None,
                exchange: None,
                gave: None,
            })
            .collect(),
        entries: 1,
        started_by: None,
        started_at: Some(Timestamp(1_800_000_000_000)),
        ended_at: None,
        waiting_its_turn: false,
        damage: None,
        set_aside: None,
        trial,
        trial_result: None,
        trial_notes: Vec::new(),
    }
}

/// The first the pane hears of a run it opened: the run, with the workflow it
/// was made from.
pub(super) fn opened(model: &Model, run: RunWatch) -> WorkflowEvent {
    WorkflowEvent::Run {
        run: Box::new(run),
        made_from: Some(MadeFrom::Kept(model.definition.clone().into())),
    }
}

/// A finished workflow nobody has tried.
fn never_tried(edits: &[Edit]) -> Model {
    let mut model = Model::new("w1", "Morning summary", edits);
    model.tried = false;
    model
}

/// Opens `model` with none of its runs going.
pub(super) fn open(desk: &Desk, cx: &mut TestAppContext, model: &Model) {
    desk.open(cx, model);
    hear(desk, cx, page(model, Vec::new()));
    assert_eq!(asked(desk), [], "nothing is asked for that nobody wants");
}

fn try_now(model: &Model, seen: DefinitionHash, n: usize) -> WorkflowCommand {
    WorkflowCommand::TryNow {
        workflow: model.id(),
        seen,
        press: named("try", n),
        by: PersonAt::ThisComputer,
    }
}

fn open_run(run: &str) -> WorkflowCommand {
    WorkflowCommand::OpenRun {
        run: RunId::from(run),
    }
}

/// The service's answer to the press called `press`: it started `run`.
fn started(model: &Model, press: &str, run: &str) -> WorkflowEvent {
    let (workflow, run) = (model.id(), RunId::from(run));
    if press.starts_with("try") {
        WorkflowEvent::TryAnswered {
            workflow,
            press: press.to_owned(),
            answer: TryAnswer::Started { run },
        }
    } else {
        WorkflowEvent::StartAnswered {
            workflow,
            press: press.to_owned(),
            answer: StartAnswer::Started { run },
        }
    }
}

fn turn_on(model: &Model) -> DeskCommand {
    DeskCommand::TurnOn {
        id: model.id(),
        seen: model.definition.hash(),
        by: PersonAt::ThisComputer,
        agreed: true,
    }
}

fn disabled(window: &Window, id: &'static str) -> bool {
    window.find(id).disabled() == Some(true)
}

/// Starts looking at `run`, as opening its workflow does for one that is going.
pub(super) fn look_at(desk: &Desk, cx: &mut TestAppContext, model: &Model, run: RunWatch) {
    let going = RunRow {
        trial: run.trial,
        ..row(run.run.as_str(), 100)
    };
    desk.open(cx, model);
    hear(desk, cx, page(model, vec![going]));
    assert_eq!(
        asked(desk),
        [WorkflowCommand::OpenRun {
            run: run.run.clone()
        }]
    );
    hear(desk, cx, opened(model, run));
}

fn news(desk: &Desk, cx: &mut TestAppContext, run: RunWatch) {
    hear(
        desk,
        cx,
        WorkflowEvent::Run {
            run: Box::new(run),
            made_from: None,
        },
    );
}

// ---------------------------------------------------------------------------
// Run
// ---------------------------------------------------------------------------

/// "Good morning" in the chat: nothing a person has to agree to.
fn greets() -> Model {
    Model::new(
        "w1",
        "Morning summary",
        &[add(0, say("hello", "Good morning"))],
    )
}

/// A workflow that moves a file, which is said once before its first run.
fn moves_a_file() -> Model {
    let mut model = Model::new(
        "w1",
        "Morning summary",
        &[add(0, tidy("keep", "invoice.pdf", PAID))],
    );
    model.tried = false;
    model
}

/// The one run that was asked for, and nothing else.
fn the_run(desk: &Desk) -> (String, bool, bool, DefinitionHash) {
    let sent = asked(desk);
    let [
        WorkflowCommand::RunNow {
            press,
            agreed,
            scheduled_too,
            seen,
            by: PersonAt::ThisComputer,
            ..
        },
    ] = sent.as_slice()
    else {
        panic!("one run is asked for: {sent:?}");
    };
    (press.clone(), *agreed, *scheduled_too, *seen)
}

#[gpui_kit::test]
fn one_press_on_run_runs_and_a_double_click_does_no_more(cx: &mut TestAppContext) {
    let desk = desk(cx, WIDE, ThemeMode::Dark);
    let model = greets();
    open(&desk, cx, &model);
    desk.with(cx, |window, cx| {
        assert_eq!(label(window, "workflow-status"), "Ready");
        window.click("workflow-run", cx);
        second_press(window, "workflow-run", cx);
    });
    let (press, agreed, scheduled_too, seen) = the_run(&desk);
    assert!(!agreed && !scheduled_too, "nothing was asked");
    assert_eq!(seen, model.definition.hash());
    desk.with(cx, |window, _| {
        assert!(!there(window, "workflow-asking"));
        assert!(disabled(window, "workflow-run"), "it is on its way");
    });
    hear(&desk, cx, started(&model, &press, "r1"));
    assert_eq!(asked(&desk), [open_run("r1")]);
    hear(&desk, cx, opened(&model, watch(&model, "r1", false)));
    desk.with(cx, |window, _| {
        assert!(there(window, "workflow-stop"), "Run is Stop while it goes");
        assert!(!there(window, "workflow-run"));
    });
    let mut over = watch(&model, "r1", false);
    over.in_progress = false;
    over.status = "It went through.".to_owned();
    over.ended_at = Some(Timestamp(100));
    over.steps[0].state = StepState::Done;
    news(&desk, cx, over);
    desk.with(cx, |window, _| {
        assert!(there(window, "workflow-run"));
        assert!(
            label(window, "workflow-status").starts_with("It went through"),
            "{}",
            label(window, "workflow-status")
        );
        // How it went stays on the card until the next change or run.
        assert!(there(window, "workflow-state-hello"));
    });
}

/// In the smallest window with the largest text, both answers are in sight all the time and
/// the words over them scroll, for **Run** and for a first test run.
#[gpui_kit::test]
fn the_answers_under_run_stay_in_sight_while_the_words_are_read(cx: &mut TestAppContext) {
    for presses in [&["workflow-run"][..], &["workflow-more", "workflow-try"]] {
        let desk = desk(cx, SIZES[2], ThemeMode::Light);
        let model = moves_a_file();
        let mut view = model.view();
        view.ask_before_try = vec![
            "Read the folder \"Inbox\".".to_owned(),
            "Look for tasks in Notion that are due this week.".to_owned(),
        ];
        open(&desk, cx, &model);
        desk.tell(cx, DeskEvent::Opened { view });
        for press in presses {
            desk.press(cx, *press);
        }
        assert_eq!(asked(&desk), [], "{presses:?}: it asks first");
        desk.with(cx, |window, cx| {
            frames(window, cx);
            let last = [
                "workflow-asking-also".into(),
                "workflow-asking-places".into(),
                ElementId::from(("workflow-asking-line", 0_usize)),
            ]
            .into_iter()
            .find(|id| there(window, id.clone()))
            .expect("it says what it will do");
            buttons_stay(
                window,
                "workflow-asking-words",
                last,
                &["workflow-asking-yes".into(), "workflow-asking-no".into()],
                &format!("{presses:?}"),
                cx,
            );
        });
        everything(&desk);
        desk.press(cx, "workflow-asking-yes");
        // Leave to read comes before the test run itself.
        assert_eq!(everything(&desk).len(), 1, "{presses:?}");
        desk.with(cx, |window, _| window.remove_window());
        cx.update(|cx| design::set_interface_scale(InterfaceScale::default(), cx));
    }
}

#[gpui_kit::test]
fn what_is_new_is_said_once_under_run_and_a_yes_runs_it(cx: &mut TestAppContext) {
    for size in SIZES {
        for mode in MODES {
            let where_ = format!("{size:?} {mode:?}");
            let desk = desk(cx, size, mode);
            let model = moves_a_file();
            let new = model.view().new_to_agree.clone().expect("it moves a file");
            open(&desk, cx, &model);
            // The second half of a double click agrees to nothing.
            desk.with(cx, |window, cx| {
                window.click("workflow-run", cx);
                second_press(window, "workflow-run", cx);
            });
            assert_eq!(asked(&desk), [], "{where_}: it asks first");
            desk.with(cx, |window, _| {
                assert_eq!(
                    label(window, "workflow-asking-title"),
                    new.lead(),
                    "{where_}"
                );
                for (at, line) in new.sentences.iter().enumerate() {
                    assert_eq!(
                        label(window, ("workflow-asking-line", at)),
                        *line,
                        "{where_}"
                    );
                }
                let (dialog, pane) = (
                    window.find("workflow-asking").bounds(),
                    window.find("workflow-pane").bounds(),
                );
                assert!(
                    dialog.left() >= pane.left()
                        && dialog.right() <= pane.right() + px(1.)
                        && dialog.top() >= pane.top()
                        && dialog.bottom() <= pane.bottom() + px(1.),
                    "{where_}: {dialog:?} in {pane:?}"
                );
            });
            // **Not now** and Escape leave everything as it is.
            desk.press(cx, "workflow-asking-no");
            desk.with(cx, |window, cx| {
                assert!(!there(window, "workflow-asking"), "{where_}");
                window.click("workflow-run", cx);
            });
            desk.with(cx, |window, cx| {
                assert!(there(window, "workflow-asking"), "{where_}");
                window.press("escape", cx);
            });
            desk.with(cx, |window, _| {
                assert!(!there(window, "workflow-asking"), "{where_}");
                assert!(there(window, "workflow-pane"), "{where_}");
            });
            assert_eq!(asked(&desk), [], "{where_}");

            desk.press(cx, "workflow-run");
            desk.press(cx, "workflow-asking-yes");
            let (_, agreed, _, seen) = the_run(&desk);
            assert!(agreed, "{where_}: the yes goes with it");
            assert_eq!(seen, model.definition.hash(), "{where_}");
            desk.with(cx, |window, _| {
                assert!(!there(window, "workflow-asking"), "{where_}");
                window.remove_window();
            });
            cx.update(|cx| design::set_interface_scale(InterfaceScale::default(), cx));
        }
    }
}

#[gpui_kit::test]
fn what_was_read_is_all_a_yes_is_for(cx: &mut TestAppContext) {
    let desk = desk(cx, WIDE, ThemeMode::Dark);
    let mut model = moves_a_file();
    open(&desk, cx, &model);
    desk.press(cx, "workflow-run");
    // The helper changes it while the person reads.
    let changed = model.edit(&[add(1, tidy("more", "bill.pdf", "/home/sam/Bills"))]);
    desk.tell(cx, changed);
    desk.with(cx, |window, cx| {
        if window.try_find("workflow-asking-yes").is_some() {
            window.click("workflow-asking-yes", cx);
        }
    });
    let sent = asked(&desk);
    assert!(
        !sent
            .iter()
            .any(|command| matches!(command, WorkflowCommand::RunNow { agreed: true, .. })),
        "nobody read what it does now: {sent:?}"
    );
}

#[gpui_kit::test]
fn run_leads_to_what_is_left_to_fill_in(cx: &mut TestAppContext) {
    for size in SIZES {
        let desk = desk(cx, size, ThemeMode::Light);
        let model = Model::new(
            "w1",
            "Morning summary",
            &[
                add(0, say("hello", "Good morning")),
                add(1, unfinished("tell")),
            ],
        );
        open(&desk, cx, &model);
        desk.with(cx, |window, _| {
            assert_eq!(label(window, "workflow-status"), "2 things to fill in");
        });
        desk.press(cx, "workflow-run");
        assert_eq!(asked(&desk), [], "{size:?}: it would stop there");
        desk.with(cx, |window, _| {
            let card = window.find("workflow-card-tell");
            assert_eq!(card.expanded(), Some(true), "{size:?}: its card opens");
            window.remove_window();
        });
        cx.update(|cx| design::set_interface_scale(InterfaceScale::default(), cx));
    }
}

#[gpui_kit::test]
fn what_is_typed_is_saved_before_it_runs(cx: &mut TestAppContext) {
    let desk = desk(cx, WIDE, ThemeMode::Dark);
    let mut model = greets();
    open(&desk, cx, &model);
    desk.press(cx, "workflow-card-hello");
    desk.with(cx, |window, cx| {
        type_into(window, cx, "workflow-step-part-text", "Hello Sam");
    });
    everything(&desk);
    desk.press(cx, "workflow-run");
    let sent = everything(&desk);
    let [Command::WorkflowDesk(DeskCommand::ApplyEdits { edits, .. })] = sent.as_slice() else {
        panic!("what was typed goes first, and the run waits: {sent:?}");
    };
    let changed = model.edit(edits);
    desk.tell(cx, changed);
    let (_, _, _, seen) = the_run(&desk);
    assert_eq!(seen, model.definition.hash(), "with what was typed");
}

#[gpui_kit::test]
fn why_nothing_started_is_said_beside_the_button(cx: &mut TestAppContext) {
    for size in SIZES {
        let desk = desk(cx, size, ThemeMode::Dark);
        let model = greets();
        open(&desk, cx, &model);
        desk.press(cx, "workflow-run");
        let (press, ..) = the_run(&desk);
        let refused = WorkflowCommand::RunNow {
            workflow: model.id(),
            seen: model.definition.hash(),
            press,
            by: PersonAt::ThisComputer,
            scheduled_too: false,
            agreed: false,
            chat: None,
        }
        .refused(WhyNot::NotNow, "Sovra is still starting up.");
        hear(&desk, cx, WorkflowEvent::Refused(refused));
        desk.with(cx, |window, cx| {
            assert!(
                label(window, "workflow-run-refused").contains("Sovra is still starting up."),
                "{size:?}"
            );
            assert!(
                !disabled(window, "workflow-run"),
                "{size:?}: it can be pressed again"
            );
            bring(window, "workflow-run-refused", cx);
            window.remove_window();
        });
        cx.update(|cx| design::set_interface_scale(InterfaceScale::default(), cx));
    }
}

#[gpui_kit::test]
fn a_run_the_desk_knows_more_about_asks_with_its_words(cx: &mut TestAppContext) {
    let desk = desk(cx, WIDE, ThemeMode::Dark);
    let model = greets();
    open(&desk, cx, &model);
    desk.press(cx, "workflow-run");
    let (press, ..) = the_run(&desk);
    let new = moves_a_file().view().new_to_agree.clone().unwrap();
    let mut refused = WorkflowCommand::RunNow {
        workflow: model.id(),
        seen: model.definition.hash(),
        press,
        by: PersonAt::ThisComputer,
        scheduled_too: false,
        agreed: false,
        chat: None,
    }
    .refused(WhyNot::NotNow, new.words());
    refused.new_to_agree = Some(new.clone());
    hear(&desk, cx, WorkflowEvent::Refused(refused));
    desk.with(cx, |window, _| {
        assert_eq!(label(window, "workflow-asking-title"), new.lead());
        assert!(
            !there(window, "workflow-run-refused"),
            "it is asked, not refused"
        );
    });
    desk.press(cx, "workflow-asking-yes");
    let (press, agreed, ..) = the_run(&desk);
    assert!(agreed);
    assert_eq!(press, named("run", 2), "a yes is another press");
}

// ---------------------------------------------------------------------------
// Stop
// ---------------------------------------------------------------------------

#[gpui_kit::test]
fn stop_stops_the_run_on_the_board_or_all_of_them(cx: &mut TestAppContext) {
    let desk = desk(cx, WIDE, ThemeMode::Dark);
    let model = greets();
    look_at(&desk, cx, &model, watch(&model, "r1", false));
    desk.press(cx, "workflow-stop");
    assert_eq!(
        asked(&desk),
        [WorkflowCommand::StopRun {
            run: RunId::from("r1"),
            by: PersonAt::ThisComputer
        }]
    );
    // It says that it is stopping until the answer is here.
    desk.with(cx, |window, _| {
        assert!(there(window, "workflow-stop"));
    });
    let mut over = watch(&model, "r1", false);
    over.in_progress = false;
    over.status = "You stopped it.".to_owned();
    news(&desk, cx, over);
    let mut listed = row("r1", 100);
    listed.in_progress = false;
    listed.status = "You stopped it.".to_owned();
    hear(&desk, cx, page(&model, vec![listed]));
    desk.with(cx, |window, _| {
        assert!(there(window, "workflow-run"), "Stop is Run again");
        let status = label(window, "workflow-status");
        assert!(status.starts_with("You stopped it"), "{status}");
    });
}

// ---------------------------------------------------------------------------
// A workflow that starts by itself
// ---------------------------------------------------------------------------

pub(super) fn every_morning() -> Model {
    Model::new(
        "w1",
        "Morning summary",
        &[
            add(0, tidy("keep", "invoice.pdf", PAID)),
            Edit::SetWhen {
                when: When::AtATime {
                    cadence: StartTime::Daily { hour: 9, minute: 0 },
                },
            },
        ],
    )
}

#[gpui_kit::test]
fn only_a_workflow_that_starts_by_itself_has_a_switch(cx: &mut TestAppContext) {
    for size in SIZES {
        let desk = desk(cx, size, ThemeMode::Dark);
        open(&desk, cx, &greets());
        desk.with(cx, |window, _| {
            assert!(
                !there(window, "workflow-on"),
                "{size:?}: there is nothing to switch"
            );
            window.remove_window();
        });
        let desk = super::workflow_building::desk(cx, size, ThemeMode::Dark);
        let mut model = every_morning();
        let new = model.view().new_to_agree.clone().expect("it moves a file");
        open(&desk, cx, &model);
        desk.press(cx, "workflow-on");
        assert_eq!(everything(&desk), [], "{size:?}: it asks first");
        desk.with(cx, |window, _| {
            assert_eq!(
                label(window, "workflow-asking-title"),
                new.lead_of_the_switch(),
                "{size:?}"
            );
        });
        desk.press(cx, "workflow-asking-yes");
        assert_eq!(everything(&desk), [Command::WorkflowDesk(turn_on(&model))]);
        let on = model.turned_on();
        desk.tell(cx, on);
        desk.with(cx, |window, _| {
            assert_eq!(window.find("workflow-on").checked(), Some(true), "{size:?}");
        });
        // Off is one press, and asks nothing.
        desk.press(cx, "workflow-on");
        assert_eq!(
            everything(&desk),
            [Command::WorkflowDesk(DeskCommand::TurnOff {
                id: model.id(),
                by: PersonAt::ThisComputer
            })]
        );
        desk.with(cx, |window, _| window.remove_window());
        cx.update(|cx| design::set_interface_scale(InterfaceScale::default(), cx));
    }
}

#[gpui_kit::test]
fn changes_to_one_that_starts_by_itself_wait_until_they_are_made_live(cx: &mut TestAppContext) {
    for size in SIZES {
        let desk = desk(cx, size, ThemeMode::Dark);
        let mut model = every_morning();
        model.turned_on();
        open(&desk, cx, &model);
        let changed = model.edit(&[add(1, tidy("more", "bill.pdf", "/home/sam/Bills"))]);
        desk.tell(cx, changed);
        everything(&desk);
        let view = model.view();
        assert!(view.waits_to_go_live);
        let new = view.new_to_agree.clone().expect("it moves another file");
        desk.with(cx, |window, _| {
            assert_eq!(
                label(window, "workflow-live-bar"),
                "Your changes are not live yet",
                "{size:?}"
            );
            assert_eq!(
                label(window, "workflow-live-bar-line-0"),
                new.sentences[0],
                "{size:?}"
            );
        });
        desk.with(cx, |window, cx| {
            press(window, "workflow-make-live", cx);
            second_press(window, "workflow-make-live", cx);
        });
        assert_eq!(
            everything(&desk),
            [Command::WorkflowDesk(DeskCommand::PutToUse {
                id: model.id(),
                seen: model.definition.hash(),
                agreed: true,
                chat: None,
                by: PersonAt::ThisComputer,
            })],
            "{size:?}"
        );
        desk.with(cx, |window, _| window.remove_window());
        cx.update(|cx| design::set_interface_scale(InterfaceScale::default(), cx));
    }
}

// ---------------------------------------------------------------------------
// Test run
// ---------------------------------------------------------------------------

/// It changes nothing, and yet it reads. That is asked under **Run**, in the same
/// look as what a run would do, and the yes is written down before it starts.
#[gpui_kit::test]
fn a_test_run_says_what_it_would_really_read_and_a_yes_starts_it(cx: &mut TestAppContext) {
    for size in SIZES {
        let desk = desk(cx, size, ThemeMode::Light);
        let inbox = [("folder", text("/home/sam/Inbox"))];
        let model = never_tried(&[add(0, act("look", BuiltinAction::FilesList, &inbox))]);
        let lines = model.view().ask_before_try.clone();
        assert!(lines[0].contains("/home/sam/Inbox"), "{lines:?}");
        open(&desk, cx, &model);
        for answer in ["workflow-asking-no", "workflow-asking-yes"] {
            desk.press(cx, "workflow-more");
            desk.press(cx, "workflow-try");
            assert_eq!(asked(&desk), [], "{size:?}: it asks first");
            desk.with(cx, |window, _| {
                assert_eq!(
                    label(window, "workflow-asking-title"),
                    TEST_RUN_WILL,
                    "{size:?}"
                );
                for (at, line) in lines.iter().enumerate() {
                    let said = label(window, ("workflow-asking-line", at));
                    assert_eq!(said, *line, "{size:?}");
                }
                // It is not only the helper who can have chosen it, and it does
                // send what it looks for.
                assert!(!there(window, "workflow-asking-also"), "{size:?}");
                assert!(!there(window, ("workflow-asking-whole", 0usize)));
            });
            desk.press(cx, answer);
        }
        let seen = model.definition.hash();
        let sent = everything(&desk);
        assert!(
            matches!(
                sent.as_slice(),
                [Command::WorkflowDesk(DeskCommand::LetTryRead { id, seen: read })]
                    if *id == model.id() && *read == seen
            ),
            "{size:?}: {sent:?}"
        );
        desk.with(cx, |window, _| window.remove_window());
        cx.update(|cx| design::set_interface_scale(InterfaceScale::default(), cx));
    }
}

/// Nobody says yes to words they could not read: a line that is cut for its length leads
/// to the card that has all of them, from the question before a run and before a test run.
#[gpui_kit::test]
fn a_line_that_is_cut_for_its_length_leads_to_the_card_with_all_of_it(cx: &mut TestAppContext) {
    for size in SIZES {
        for presses in [&["workflow-run"][..], &["workflow-more", "workflow-try"]] {
            let where_ = format!("{size:?} {presses:?}");
            let desk = desk(cx, size, ThemeMode::Dark);
            let model = never_tried(&[
                add(0, note("first", "Today", "All is well")),
                add(1, tidy("keep", "invoice.pdf", PAID)),
            ]);
            let mut view = model.view();
            let new = NewToAgree {
                first: true,
                goes_live: false,
                sentences: vec![
                    "Read the folder \"Inbox\".".to_owned(),
                    "Look for \"rent\" and 900 more letters in Notion.".to_owned(),
                ],
                places: Vec::new(),
                shortened: true,
                whole_in: [(1, StepId::from("keep"))].into(),
            };
            view.ask_before_try.clone_from(&new.sentences);
            view.whole_before_try.clone_from(&new.whole_in);
            view.new_to_agree = Some(new);
            open(&desk, cx, &model);
            desk.tell(cx, DeskEvent::Opened { view });
            for press in presses {
                desk.press(cx, *press);
            }
            desk.with(cx, |window, cx| {
                assert!(there(window, "workflow-asking"), "{where_}");
                assert!(!there(window, ("workflow-asking-whole", 0usize)));
                bring(window, ("workflow-asking-whole", 1usize), cx);
                window.click(("workflow-asking-whole", 1usize), cx);
            });
            for _ in 0..4 {
                desk.with(cx, TestWindowExt::render_frame);
            }
            desk.with(cx, |window, _| {
                assert!(!there(window, "workflow-asking"), "{where_}");
                assert!(there(window, "workflow-step-editor"), "{where_}");
                assert!(window.find("workflow-card-keep").visible(), "{where_}");
            });
            // To look at it is no yes.
            assert_eq!(asked(&desk), [], "{where_}");
            for press in ["workflow-step-close"].iter().chain(presses) {
                desk.press(cx, *press);
            }
            desk.with(cx, |window, _| {
                assert!(there(window, "workflow-asking"), "{where_}: it asks again");
                window.remove_window();
            });
            cx.update(|cx| design::set_interface_scale(InterfaceScale::default(), cx));
        }
    }
}

#[gpui_kit::test]
fn a_test_run_is_behind_the_dots_and_shows_what_each_step_would_do(cx: &mut TestAppContext) {
    let desk = desk(cx, WIDE, ThemeMode::Dark);
    let model = never_tried(&[add(0, note("keep", "Today", "All is well"))]);
    open(&desk, cx, &model);
    desk.press(cx, "workflow-more");
    desk.press(cx, "workflow-try");
    assert_eq!(
        asked(&desk),
        [try_now(&model, model.definition.hash(), 1)],
        "a test run changes nothing, so nothing is asked"
    );
    hear(&desk, cx, started(&model, &named("try", 1), "t1"));
    assert_eq!(asked(&desk), [open_run("t1")]);
    let mut over = watch(&model, "t1", true);
    over.in_progress = false;
    over.trial_result = Some(TrialResult {
        definition: model.definition.hash(),
        worked: true,
        ended_early: None,
        problems: Vec::new(),
    });
    over.steps[0].state = StepState::Done;
    over.steps[0].would = Some(WouldView {
        kind: WouldKind::Do,
        sentence: "Would save a note called “Today”.".to_owned(),
        because: String::new(),
        assuming: Vec::new(),
        given: Vec::new(),
        put_back: None,
        covers: None,
        marks: Vec::new(),
        shortened: false,
    });
    let mut going = over.clone();
    (going.in_progress, going.trial_result) = (true, None);
    hear(&desk, cx, opened(&model, going));
    desk.with(cx, |window, _| {
        assert_eq!(
            label(window, "workflow-run-simulated"),
            "This is a test run. Nothing is changed and nothing is sent."
        );
    });
    news(&desk, cx, over);
    desk.with(cx, |window, _| {
        assert_eq!(
            label(window, "workflow-would-keep"),
            "Would save a note called “Today”."
        );
        assert!(!there(window, "workflow-run-simulated"));
    });
}
