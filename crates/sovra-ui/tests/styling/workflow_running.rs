//! Trying, running and stopping a workflow from its pane.
//!
//! The runtime is a loopback. Each test reads the exact commands the pane
//! sends and scripts what the service that runs workflows would answer.

#![allow(
    clippy::unwrap_used,
    reason = "headless UI fixtures fail loudly when the scripted runtime is gone"
)]

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{TestAppContext, Window};
use sovra_core::workflow_desk::{DeskCommand, DeskEvent, PersonAt, Tried};
use sovra_core::workflow_runs::{
    MadeFrom, RunRow, RunWatch, StartAnswer, TryAnswer, WorkflowCommand, WorkflowEvent,
    WorkflowRuns,
};
use sovra_core::workflows::{DefinitionHash, Edit, RunId, StepState, StepView};
use sovra_core::{Command, Event, Timestamp};

use super::workflow_building::{Desk, Model, settle};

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

/// How the desk keeps a try of the workflow as it is now.
pub(super) fn tried(model: &mut Model, worked: bool) -> DeskEvent {
    let at = model.now();
    model.record.note_try(Tried::new(
        model.definition.hash(),
        at,
        worked,
        Some("Step 1 did not work"),
    ));
    DeskEvent::Tried { view: model.view() }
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

fn click(desk: &Desk, cx: &mut TestAppContext, id: &'static str) {
    desk.with(cx, |window, cx| window.click(id, cx));
}

fn try_now(model: &Model, seen: DefinitionHash, n: usize) -> WorkflowCommand {
    WorkflowCommand::TryNow {
        workflow: model.id(),
        seen,
        press: named("try", n),
        by: PersonAt::ThisComputer,
    }
}

fn run_now(model: &Model, n: usize, scheduled_too: bool) -> WorkflowCommand {
    WorkflowCommand::RunNow {
        workflow: model.id(),
        seen: model.definition.hash(),
        press: named("run", n),
        by: PersonAt::ThisComputer,
        scheduled_too,
        agreed: false,
        chat: None,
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

// ---------------------------------------------------------------------------
// Try it, Turn on, Run
// ---------------------------------------------------------------------------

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
