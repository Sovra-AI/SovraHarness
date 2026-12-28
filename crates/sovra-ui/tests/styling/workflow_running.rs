//! Trying, running and stopping a workflow from its pane.
//!
//! The runtime is a loopback. Each test reads the exact commands the pane
//! sends and scripts what the service that runs workflows would answer.

#![allow(
    clippy::unwrap_used,
    reason = "headless UI fixtures fail loudly when the scripted runtime is gone"
)]

use gpui_kit::component::ThemeMode;
use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{Role, TestAppContext, Window, px};
use sovra_core::models::InterfaceScale;
use sovra_core::workflow_builder::{BuildReply, PlanEvent, PlanId, PlanStanding};
use sovra_core::workflow_desk::{
    Asked, DeskCommand, DeskEvent, DeskRefusal, KeptWhy, NextStep, PersonAt, Proposer, StaysOff,
    Tried,
};
use sovra_core::workflow_runs::{
    MadeFrom, NotTried, RunRow, RunWatch, RunsStanding, STARTING_UP, StartAnswer, StopWhat,
    TryAnswer, WhyNot, WorkflowCommand, WorkflowEvent, WorkflowRuns, may_try_now,
};
use sovra_core::workflows::{
    BuiltinAction, DefinitionHash, Edit, EndedEarly, Mark, RunId, StartTime, StartedBy, StepState,
    StepView, TrialNote, TrialNoteKind, TrialResult, When, WhyEarly, WouldInput, WouldKind,
    WouldView, builtin_actions, check,
};
use sovra_core::{Command, Event, Timestamp};
use sovra_ui::design;

use super::notifications::hold_enter;
use super::workflow_building::{
    Desk, MODES, Model, SIZES, add, check_fits, desk, frames, label, notify, press, second_press,
    settle, step, stop, tab_reaches, there, unfinished, wait, wheel,
};
use super::workflow_editing::{connect_phone, phone_sends};
use super::workflow_sample::{INBOX, PAID, act, ask, say, text};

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

#[gpui_kit::test]
fn a_workflow_is_tried_then_turned_on_then_run_each_with_one_press(cx: &mut TestAppContext) {
    let desk = desk(cx, WIDE, ThemeMode::Dark);
    let mut model = never_tried(&[add(0, say("hello", "Good morning"))]);
    open(&desk, cx, &model);
    let hash = model.definition.hash();

    // Nothing has been tried: Try it is what there is to press.
    desk.with(cx, |window, cx| {
        assert_eq!(
            label(window, "workflow-try"),
            "Try it. Nothing is changed or sent"
        );
        assert!(!there(window, "workflow-turn-on"));
        assert!(!there(window, "workflow-run-card"));
        assert!(!there(window, "workflow-run-bar"));
        window.click("workflow-try", cx);
    });
    assert_eq!(asked(&desk), [try_now(&model, hash, 1)]);
    // The same press is not made twice while it has no answer.
    desk.with(cx, |window, cx| {
        assert!(disabled(window, "workflow-try"));
        window.click("workflow-try", cx);
    });
    assert_eq!(asked(&desk), []);

    // An answer to some other press changes nothing here.
    hear(
        &desk,
        cx,
        WorkflowEvent::TryAnswered {
            workflow: model.id(),
            press: named("try", 7),
            answer: TryAnswer::Started {
                run: RunId::from("other"),
            },
        },
    );
    desk.with(cx, |window, _| assert!(!there(window, "workflow-run-bar")));

    // The try has started. The word over the pane is there at once, before
    // anything is known of the try itself, and nothing more is asked for.
    hear(
        &desk,
        cx,
        WorkflowEvent::TryAnswered {
            workflow: model.id(),
            press: named("try", 1),
            answer: TryAnswer::Started {
                run: RunId::from("t1"),
            },
        },
    );
    desk.with(cx, |window, _| {
        assert_eq!(label(window, "workflow-run-bar-words"), "Simulated");
        assert_eq!(
            label(window, "workflow-happened"),
            "The try has started. Nothing will be changed."
        );
        assert!(!there(window, "workflow-stop"));
    });
    hear(&desk, cx, opened(&model, watch(&model, "t1", true)));
    desk.with(cx, |window, _| {
        assert_eq!(label(window, "workflow-run-bar-words"), "Simulated");
        assert_eq!(label(window, "workflow-stop"), "Stop this try");
        assert!(disabled(window, "workflow-try"));
        // It is being tried, so nothing here asks for a try.
        assert_eq!(label(window, "workflow-status"), "Being tried now");
        assert!(!there(window, "workflow-blockers"));
    });
    assert_eq!(asked(&desk), [open_run("t1")]);

    // It ended and worked: turning on is what comes next. The word stays for
    // as long as the try is looked at.
    let ended = RunWatch {
        in_progress: false,
        status: "The try went through.".to_owned(),
        ..watch(&model, "t1", true)
    };
    hear(
        &desk,
        cx,
        WorkflowEvent::Run {
            run: Box::new(ended),
            made_from: None,
        },
    );
    desk.tell(cx, tried(&mut model, true));
    desk.with(cx, |window, cx| {
        assert_eq!(label(window, "workflow-run-bar-words"), "Simulated");
        assert!(!there(window, "workflow-stop"));
        assert_eq!(label(window, "workflow-status"), "Ready to turn on");
        assert!(!there(window, "workflow-happened"), "it is over");
        assert!(!there(window, "workflow-run-simulated"), "said once");
        assert!(!there(window, "workflow-saved-as-you-go"), "not here");
        assert_eq!(label(window, "workflow-turn-on"), "Turn on this workflow");
        window.click("workflow-turn-on", cx);
    });
    assert_eq!(desk.sent(), [turn_on(&model)]);

    // On and started by hand: Run is what comes next.
    desk.tell(cx, model.turned_on());
    click(&desk, cx, "workflow-run-close");
    desk.with(cx, |window, cx| {
        assert!(!there(window, "workflow-run-bar"));
        assert!(!there(window, "workflow-turn-on"));
        assert_eq!(label(window, "workflow-run"), "Run this workflow");
        window.click("workflow-run", cx);
    });
    assert_eq!(asked(&desk), [run_now(&model, 2, false)]);
    hear(
        &desk,
        cx,
        WorkflowEvent::StartAnswered {
            workflow: model.id(),
            press: named("run", 2),
            answer: StartAnswer::Started {
                run: RunId::from("r1"),
            },
        },
    );
    hear(&desk, cx, opened(&model, watch(&model, "r1", false)));
    desk.with(cx, |window, _| {
        assert_eq!(label(window, "workflow-happened"), "It has started.");
        assert_eq!(label(window, "workflow-run-bar-words"), "Running");
        assert_eq!(label(window, "workflow-stop"), "Stop this run");
    });
    // While it only waits for a time, the bar does not say that it works.
    let mut waits = watch(&model, "r1", false);
    waits.steps[0].state = StepState::Waiting;
    news(&desk, cx, waits.clone());
    desk.with(cx, |window, _| {
        assert_eq!(label(window, "workflow-run-bar-words"), "Waiting");
    });
    waits.steps[0].state = StepState::Running;
    news(&desk, cx, waits);
    desk.with(cx, |window, _| {
        assert_eq!(label(window, "workflow-run-bar-words"), "Running");
    });
    // How it ended is said on its card, and nothing says any more that it has
    // started.
    let ended = RunWatch {
        in_progress: false,
        status: "It ran to its end.".to_owned(),
        ..watch(&model, "r1", false)
    };
    news(&desk, cx, ended);
    desk.with(cx, |window, _| {
        assert!(!there(window, "workflow-happened"));
        assert_eq!(label(window, "workflow-run-status"), "It ran to its end.");
    });
    click(&desk, cx, "workflow-run-close");
    desk.with(cx, |window, _| {
        assert!(there(window, "workflow-saved-as-you-go"));
    });
}

#[gpui_kit::test]
fn enter_held_or_pressed_twice_on_turn_on_does_only_that(cx: &mut TestAppContext) {
    let desk = desk(cx, (1100., 760., 100), ThemeMode::Light);
    let mut model = Model::new("w1", "Morning summary", &[add(0, wait("pause"))]);
    open(&desk, cx, &model);
    desk.tell(cx, tried(&mut model, true));
    everything(&desk);
    let to_turn_on = |desk: &Desk, cx: &mut TestAppContext| {
        for _ in 0..80 {
            let there = desk.with(cx, |window, cx| {
                window.press("tab", cx);
                frames(window, cx);
                window.find("workflow-turn-on").focused() == Some(true)
            });
            if there {
                return;
            }
        }
        panic!("Tab reaches Turn on");
    };
    to_turn_on(&desk, cx);
    desk.sent();
    desk.with(cx, hold_enter);
    assert_eq!(desk.sent(), [turn_on(&model)]);
    desk.tell(cx, model.turned_on());
    everything(&desk);
    desk.with(cx, |window, cx| {
        frames(window, cx);
        assert!(!there(window, "workflow-turn-on"));
        // Not on the switch, which turns it off, and not on Run.
        assert_eq!(window.find("workflow-pane").focused(), Some(true));
        hold_enter(window, cx);
    });
    assert_eq!(everything(&desk), []);
    // Tab goes on from there: to the next button, not to the top of the pane.
    desk.with(cx, |window, cx| {
        window.press("tab", cx);
        frames(window, cx);
        assert_eq!(window.find("workflow-run").focused(), Some(true));
    });
}

#[gpui_kit::test]
fn a_double_click_starts_one_run_however_soon_it_ends(cx: &mut TestAppContext) {
    let desk = desk(cx, WIDE, ThemeMode::Light);
    let mut model = Model::new("w1", "Morning summary", &[add(0, wait("pause"))]);
    model.turned_on();
    open(&desk, cx, &model);
    click(&desk, cx, "workflow-run");
    assert_eq!(asked(&desk), [run_now(&model, 1, false)]);
    hear(&desk, cx, started(&model, &named("run", 1), "r1"));
    let ended = RunWatch {
        in_progress: false,
        status: "It ran to its end.".to_owned(),
        ..watch(&model, "r1", false)
    };
    hear(&desk, cx, opened(&model, ended));
    asked(&desk);
    desk.with(cx, |window, cx| {
        assert!(!disabled(window, "workflow-run"));
        second_press(window, "workflow-run", cx);
    });
    assert_eq!(asked(&desk), []);
}

#[gpui_kit::test]
fn a_workflow_that_starts_at_a_time_is_run_now_only_when_that_is_pressed(cx: &mut TestAppContext) {
    let desk = desk(cx, WIDE, ThemeMode::Light);
    let mut model = Model::new(
        "w1",
        "Morning summary",
        &[
            add(0, wait("pause")),
            Edit::SetWhen {
                when: When::AtATime {
                    cadence: StartTime::Weekdays { hour: 9, minute: 0 },
                },
            },
        ],
    );
    model.turned_on();
    open(&desk, cx, &model);
    desk.with(cx, |window, cx| {
        assert_eq!(label(window, "workflow-run"), "Run this workflow now");
        window.click("workflow-run", cx);
    });
    assert_eq!(asked(&desk), [run_now(&model, 1, true)]);
}

#[gpui_kit::test]
fn run_waits_while_there_are_changes_that_are_not_in_use(cx: &mut TestAppContext) {
    let desk = desk(cx, WIDE, ThemeMode::Dark);
    let mut model = Model::new("w1", "Morning summary", &[add(0, wait("pause"))]);
    model.turned_on();
    open(&desk, cx, &model);
    desk.with(cx, |window, _| {
        assert!(!disabled(window, "workflow-run"));
        assert!(!there(window, "workflow-run-why"));
    });
    desk.tell(cx, model.edit(&[add(1, wait("again"))]));
    desk.with(cx, |window, cx| {
        assert!(disabled(window, "workflow-run"));
        assert_eq!(
            label(window, "workflow-run-why"),
            "Run starts the version in use. Use your changes first, or undo them."
        );
        window.click("workflow-run", cx);
        // The changes can still be tried.
        window.click("workflow-try", cx);
    });
    assert_eq!(asked(&desk), [try_now(&model, model.definition.hash(), 1)]);
}

/// Bringing a version back, or closing Sovra, leaves nothing to undo. What is
/// said then is what works.
#[gpui_kit::test]
fn what_run_waits_for_names_a_way_that_there_is(cx: &mut TestAppContext) {
    let desk = desk(cx, WIDE, ThemeMode::Light);
    let mut model = Model::new("w1", "Morning summary", &[add(0, wait("pause"))]);
    model.keep(KeptWhy::Asked);
    model.edit(&[add(1, wait("again"))]);
    model.turned_on();
    model.edit(&[add(2, wait("more"))]);
    model.undo = false;
    open(&desk, cx, &model);
    desk.with(cx, |window, _| {
        assert!(disabled(window, "workflow-run"));
        assert!(disabled(window, "workflow-undo"));
        assert_eq!(
            label(window, "workflow-run-why"),
            "Run starts the version in use. Use your changes first, or restore Version 2 under \
             Versions."
        );
        // And there it is under that name.
        assert!(!disabled(window, "workflow-versions"));
    });
    click(&desk, cx, "workflow-versions");
    desk.with(cx, |window, _| {
        assert!(there(window, ("workflow-version-restore", 0usize)));
        assert!(there(window, ("workflow-version-in-use", 0usize)));
    });
}

#[gpui_kit::test]
fn changes_that_were_tried_lead_to_where_they_are_put_into_use(cx: &mut TestAppContext) {
    // Too short for the run and the changes under it.
    let desk = desk(cx, (1600., 420., 100), ThemeMode::Dark);
    let mut model = Model::new("w1", "Morning summary", &[add(0, wait("pause"))]);
    model.turned_on();
    model.tried = false;
    open(&desk, cx, &model);
    desk.tell(cx, model.edit(&[add(1, wait("again"))]));
    desk.with(cx, |window, _| {
        assert!(disabled(window, "workflow-use-version"));
        assert_eq!(
            label(window, "workflow-changes-blocked"),
            "Try it once before you use this version. Press Try it."
        );
        assert!(!there(window, "workflow-see-changes"));
    });
    // A try that did not work says so in the same place.
    desk.tell(cx, tried(&mut model, false));
    desk.with(cx, |window, _| {
        assert!(
            label(window, "workflow-changes-blocked").starts_with("The last try did not work"),
        );
    });

    click(&desk, cx, "workflow-try");
    hear(&desk, cx, started(&model, &named("try", 1), "t1"));
    let ended = RunWatch {
        in_progress: false,
        status: "The try went through.".to_owned(),
        trial_notes: (0..12)
            .map(|n| TrialNote {
                kind: TrialNoteKind::NotDone,
                steps: Vec::new(),
                text: format!("Note {n}."),
            })
            .collect(),
        ..watch(&model, "t1", true)
    };
    hear(&desk, cx, opened(&model, ended));
    desk.tell(cx, tried(&mut model, true));
    desk.with(cx, |window, cx| {
        assert_eq!(
            label(window, "workflow-see-changes"),
            "See your changes, and use them"
        );
        window.click("workflow-see-changes", cx);
    });
    desk.with(cx, |window, cx| {
        frames(window, cx);
        assert!(!there(window, "workflow-run-card"), "the try is put away");
        assert!(!there(window, "workflow-see-changes"));
        assert!(!disabled(window, "workflow-use-version"));
        let pane = window.find("workflow-pane").bounds();
        let title = window.find("workflow-changes-title").bounds();
        assert!(
            title.top() >= pane.top() - px(1.) && title.bottom() <= pane.bottom() + px(1.),
            "{title:?} in {pane:?}"
        );
    });
}

#[gpui_kit::test]
fn what_is_typed_is_saved_before_it_is_tried(cx: &mut TestAppContext) {
    let desk = desk(cx, (2560., 2000., 100), ThemeMode::Light);
    let mut model = never_tried(&[add(0, say("hello", "Good morning"))]);
    open(&desk, cx, &model);
    let before = model.definition.hash();
    let type_and_try = |desk: &Desk, cx: &mut TestAppContext, words: &'static str| {
        desk.with(cx, |window, cx| {
            window.click("workflow-steps-sentence-hello", cx);
        });
        desk.with(cx, |window, cx| {
            window.click("workflow-step-input-text", cx);
            window.press("ctrl-a", cx);
            window.input(words, cx);
        });
        click(desk, cx, "workflow-try");
    };
    click(&desk, cx, "workflow-tab-steps");
    type_and_try(&desk, cx, "Good evening");
    // What was typed goes first, and the try waits for it.
    let edit = Edit::SetInput {
        step: step("hello"),
        input: "text".to_owned(),
        give: text("Good evening"),
    };
    assert_eq!(
        everything(&desk),
        [Command::WorkflowDesk(DeskCommand::ApplyEdits {
            id: model.id(),
            edits: vec![edit.clone()],
            by: Proposer::Person,
            from: PersonAt::ThisComputer,
        })]
    );
    desk.tell(cx, model.edit(&[edit]));
    assert_ne!(model.definition.hash(), before);
    // Now it is tried, exactly once, as it was typed.
    assert_eq!(
        everything(&desk),
        [Command::Workflow(try_now(
            &model,
            model.definition.hash(),
            1
        ))]
    );
    hear(
        &desk,
        cx,
        WorkflowEvent::Refused(
            try_now(&model, before, 1).refused(WhyNot::Limit, "Try again tomorrow."),
        ),
    );

    // A change that is refused is not tried behind the person's back.
    type_and_try(&desk, cx, "Good night");
    assert_eq!(everything(&desk).len(), 1, "the change alone");
    desk.tell(
        cx,
        DeskEvent::Refused {
            id: Some(model.id()),
            request_id: None,
            refusal: DeskRefusal::plain(Asked::Edit, Proposer::Person, "That cannot be used."),
        },
    );
    assert_eq!(everything(&desk), []);
    desk.with(cx, |window, _| assert!(!disabled(window, "workflow-try")));
}

#[gpui_kit::test]
fn a_try_that_is_refused_says_why_and_what_to_fix_once(cx: &mut TestAppContext) {
    let desk = desk(cx, WIDE, ThemeMode::Dark);
    let mut model = never_tried(&[add(0, unfinished("tell"))]);
    open(&desk, cx, &model);
    let hash = model.definition.hash();
    click(&desk, cx, "workflow-try");
    let command = try_now(&model, hash, 1);
    assert_eq!(asked(&desk), std::slice::from_ref(&command));
    let report = check(&model.definition, &builtin_actions());
    let why = may_try_now(hash, hash, &report, &[]).unwrap_err();
    assert_eq!(why.to_fix.len(), 2, "one for each blank");
    hear(
        &desk,
        cx,
        WorkflowEvent::Refused(command.refused_until(why.clone())),
    );
    desk.with(cx, |window, _| {
        let refused = window.find("workflow-run-refused");
        assert_eq!(refused.role(), Some(Role::Alert));
        assert_eq!(refused.label(), Some(why.reason.as_str()));
        // Both are listed under the switch already, and are not said twice.
        assert_eq!(
            label(window, ("workflow-blocker", 0usize)),
            format!("To fix: {}", why.to_fix[0])
        );
        assert!(!there(window, ("workflow-run-fix", 0usize)));
        assert!(!disabled(window, "workflow-try"));
    });

    // A reason that is nowhere else on screen is listed with the refusal.
    click(&desk, cx, "workflow-try");
    hear(
        &desk,
        cx,
        WorkflowEvent::Refused(try_now(&model, hash, 2).refused_until(NotTried {
            kind: WhyNot::NotReady,
            reason: "This workflow is not ready to be tried.".to_owned(),
            to_fix: vec!["Step 9 is upside down.".to_owned()],
        })),
    );
    desk.with(cx, |window, _| {
        assert_eq!(
            label(window, ("workflow-run-fix", 0usize)),
            "To fix: Step 9 is upside down."
        );
    });
    // Once the workflow changes, that refusal is over.
    desk.tell(
        cx,
        model.edit(&[
            Edit::RemoveStep { step: step("tell") },
            add(0, notify("say")),
        ]),
    );
    desk.with(cx, |window, _| {
        assert!(!there(window, "workflow-run-refused"));
        assert!(!there(window, ("workflow-run-fix", 0usize)));
    });
}

#[gpui_kit::test]
fn a_run_that_did_not_start_says_so_beside_the_button(cx: &mut TestAppContext) {
    let desk = desk(cx, WIDE, ThemeMode::Light);
    let mut model = Model::new("w1", "Morning summary", &[add(0, wait("pause"))]);
    model.turned_on();
    open(&desk, cx, &model);
    for (n, answer) in [
        StartAnswer::Skipped,
        StartAnswer::NotRun {
            kind: WhyNot::Limit,
            why: "It has run 50 times today, which is its limit.".to_owned(),
        },
    ]
    .into_iter()
    .enumerate()
    {
        let words = answer.words();
        click(&desk, cx, "workflow-run");
        assert_eq!(asked(&desk), [run_now(&model, n + 1, false)]);
        hear(
            &desk,
            cx,
            WorkflowEvent::StartAnswered {
                workflow: model.id(),
                press: named("run", n + 1),
                answer,
            },
        );
        desk.with(cx, |window, _| {
            assert_eq!(label(window, "workflow-run-refused"), words);
            assert!(!there(window, "workflow-run-bar"));
            // As wide as its words. A button across the whole pane reads as a heading.
            let limits = window.find("workflow-run-limits").bounds().size.width;
            let line = window.find("workflow-run-refused").bounds().size.width;
            assert!(limits < line * 0.5, "{limits:?} of {line:?}");
            assert!(!disabled(window, "workflow-run"));
        });
    }
    // The service could not answer at all: the press is over.
    click(&desk, cx, "workflow-run");
    hear(
        &desk,
        cx,
        WorkflowEvent::Failed {
            message: "Sovra could not read its runs.".to_owned(),
        },
    );
    desk.with(cx, |window, _| {
        assert_eq!(
            label(window, "workflow-run-refused"),
            "Sovra could not read its runs."
        );
        assert!(!disabled(window, "workflow-run"));
    });
}

/// Two things of the same kind to fill in, in one step. Each reason has its own way there,
/// found by the field it is about and never by how the sentence is worded.
#[gpui_kit::test]
fn two_blanks_in_one_step_each_have_the_way_there(cx: &mut TestAppContext) {
    let desk = desk(cx, WIDE, ThemeMode::Light);
    let model = never_tried(&[
        add(0, say("hello", "Good morning")),
        add(1, unfinished("tell")),
    ]);
    open(&desk, cx, &model);
    let mut view = model.view();
    let inputs: Vec<Option<String>> = view
        .turn_on_blockers
        .iter()
        .filter_map(|reason| match &reason.kind {
            StaysOff::ToFix { input, .. } => Some(input.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(inputs, [Some("text".to_owned()), Some("title".to_owned())]);
    let ways = |cx: &mut TestAppContext| {
        desk.with(cx, |window, _| {
            ["workflow-blocker-go-0-0", "workflow-blocker-go-1-0"]
                .map(|way| there(window, way).then(|| label(window, way)))
        })
    };
    let there_is = Some("Open step 2".to_owned());
    assert_eq!(ways(cx), [there_is.clone(), there_is.clone()]);

    for (reason, words) in view.turn_on_blockers.iter_mut().zip(["One.", "Two."]) {
        words.clone_into(&mut reason.text);
    }
    desk.tell(cx, DeskEvent::Opened { view: view.clone() });
    assert_eq!(ways(cx), [there_is.clone(), there_is.clone()]);
    // A field nothing is wrong with leads nowhere.
    if let StaysOff::ToFix { input, .. } = &mut view.turn_on_blockers[1].kind {
        *input = Some("sound".to_owned());
    }
    desk.tell(cx, DeskEvent::Opened { view });
    assert_eq!(ways(cx), [there_is, None]);
}

#[gpui_kit::test]
fn each_reason_a_workflow_stays_off_has_the_way_to_put_it_right(cx: &mut TestAppContext) {
    let desk = desk(cx, WIDE, ThemeMode::Light);
    let mut model = never_tried(&[
        add(0, say("hello", "Good morning")),
        add(1, unfinished("tell")),
    ]);
    open(&desk, cx, &model);
    // Something is left to fill in: the line that says so opens the step.
    desk.with(cx, |window, cx| {
        assert_eq!(label(window, "workflow-blocker-go-0-0"), "Open step 2");
        window.click("workflow-blocker-go-0-0", cx);
    });
    desk.with(cx, |window, cx| {
        assert!(there(window, "workflow-step-editor"));
        // The editor has the way to everything that is left in it.
        assert!(there(window, ("workflow-blocker", 0usize)));
        assert!(!there(window, "workflow-blocker-go-0-0"));
        press(window, "workflow-step-close", cx);
    });
    assert_eq!(asked(&desk), []);

    // Finished and never tried: the reason is that alone, and Try it is
    // pressed for it, not a second button under the line.
    desk.tell(cx, model.edit(&[Edit::RemoveStep { step: step("tell") }]));
    desk.with(cx, |window, _| {
        assert_eq!(
            label(window, "workflow-status"),
            NextStep::Try.words(),
            "the line, the list and the phones say the same"
        );
        assert!(there(window, ("workflow-blocker", 0usize)));
        assert!(!there(window, "workflow-blocker-go-0-0"));
        assert!(!there(window, "workflow-see-change"));
    });
}

#[gpui_kit::test]
fn a_change_that_waits_is_what_there_is_to_press_never_turn_on(cx: &mut TestAppContext) {
    // So low that the change is out of sight under the header.
    let desk = desk(cx, (640., 420., 100), ThemeMode::Dark);
    let mut model = never_tried(&[add(0, say("hello", "Good morning")), add(1, stop("end"))]);
    tried(&mut model, true);
    let waiting = model.proposed(vec![Edit::RemoveStep { step: step("end") }]);
    open(&desk, cx, &model);
    desk.tell(cx, waiting);
    desk.with(cx, |window, cx| {
        assert!(!there(window, "workflow-turn-on"));
        press(window, "workflow-see-change", cx);
    });
    desk.with(cx, |window, cx| {
        frames(window, cx);
        let pane = window.find("workflow-pane").bounds();
        let title = window.find("workflow-proposal-title").bounds();
        assert!(
            title.top() >= pane.top() && title.bottom() <= pane.bottom(),
            "{title:?} in {pane:?}"
        );
    });
    // Looking at it answers nothing.
    assert_eq!(desk.sent(), []);

    // With something else left as well, that is what comes first, and the way
    // to the change stands under its own line.
    desk.tell(cx, model.edit(&[add(2, unfinished("tell"))]));
    desk.with(cx, |window, _| {
        assert_eq!(label(window, "workflow-blocker-go-0-0"), "Open step 3");
        assert_eq!(
            label(window, "workflow-see-change"),
            "See the change Sovra's helper suggests"
        );
    });
}

#[gpui_kit::test]
fn a_run_that_a_limit_stops_leads_to_the_limits(cx: &mut TestAppContext) {
    let desk = desk(cx, WIDE, ThemeMode::Light);
    let mut model = never_tried(&[add(0, say("hello", "Good morning"))]);
    tried(&mut model, true);
    model.turned_on();
    open(&desk, cx, &model);
    click(&desk, cx, "workflow-run");
    assert_eq!(asked(&desk), [run_now(&model, 1, false)]);
    hear(
        &desk,
        cx,
        WorkflowEvent::StartAnswered {
            workflow: model.id(),
            press: named("run", 1),
            answer: StartAnswer::Skipped,
        },
    );
    desk.with(cx, |window, cx| {
        assert_eq!(
            label(window, "workflow-run-refused"),
            StartAnswer::Skipped.words()
        );
        assert_eq!(label(window, "workflow-run-limits"), "Open its limits");
        window.click("workflow-run-limits", cx);
    });
    desk.with(cx, |window, _| {
        assert!(there(window, "workflow-step-editor"));
    });
}

// ---------------------------------------------------------------------------
// A run on screen
// ---------------------------------------------------------------------------

/// Lists a folder, asks, moves a file, and says so.
fn mover() -> Model {
    never_tried(&[
        add(
            0,
            act("look", BuiltinAction::FilesList, &[("folder", text(INBOX))]),
        ),
        add(1, ask("sure", "Move it?")),
        add(
            2,
            act(
                "move",
                BuiltinAction::FilesMove,
                &[
                    ("file", text("a.pdf")),
                    ("from", text(INBOX)),
                    ("into", text(PAID)),
                ],
            ),
        ),
        add(3, say("tell", "All moved")),
    ])
}

/// The try of [`mover`] once its question was answered: the folder was really
/// listed, and the move was shown.
fn tried_mover(model: &Model) -> RunWatch {
    let mut run = watch(model, "t1", true);
    run.steps[0].state = StepState::Done;
    run.steps[0].tries = 1;
    run.steps[0].started_at = Some(Timestamp(1_800_000_000_000));
    run.steps[0].ended_at = Some(Timestamp(1_800_000_002_000));
    run.steps[1].state = StepState::Done;
    run.steps[2].state = StepState::WouldDo;
    run.steps[2].would = Some(WouldView {
        kind: WouldKind::Do,
        sentence: "Would move \"a.pdf\" from \"Inbox\" into \"Paid\".".to_owned(),
        because: "A try changes nothing.".to_owned(),
        assuming: vec!["If the answer to step 2 is yes.".to_owned()],
        given: vec![
            WouldInput {
                name: "file".to_owned(),
                shown: "[a stand-in]".to_owned(),
                comes_from: Some("The real one will come from step 1.".to_owned()),
            },
            WouldInput {
                name: "into".to_owned(),
                shown: PAID.to_owned(),
                comes_from: None,
            },
        ],
        put_back: Some(
            "The way back: move \"a.pdf\" back out of \"Paid\" into \"Inbox\".".to_owned(),
        ),
        covers: None,
        marks: vec![Mark::AsksYouFirst],
        shortened: true,
    });
    run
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

#[gpui_kit::test]
fn a_try_shows_what_each_step_would_do_in_the_list_and_beside_the_picture(cx: &mut TestAppContext) {
    // Wide enough for a step beside the picture, and tall enough for the
    // whole of any step.
    let desk = desk(cx, (2560., 3000., 100), ThemeMode::Dark);
    let model = mover();
    let mut run = watch(&model, "t1", true);
    run.steps[0].state = StepState::Running;
    look_at(&desk, cx, &model, run);
    click(&desk, cx, "workflow-tab-steps");
    let states = |window: &Window| {
        ["look", "sure", "move", "tell"]
            .map(|step| label(window, format!("workflow-steps-state-{step}")))
    };
    desk.with(cx, |window, _| {
        assert_eq!(label(window, "workflow-run-card"), "Simulated");
        assert_eq!(label(window, "workflow-run-status"), "Running.");
        assert_eq!(
            label(window, "workflow-run-simulated"),
            "This is a try. Nothing is changed and nothing is sent."
        );
        assert_eq!(states(window), ["Running", "Not yet", "Not yet", "Not yet"]);
        // It is looked at and not worked on.
        assert!(!there(window, "workflow-steps-handle-look"));
        assert!(!there(window, "workflow-steps-actions-look"));
        assert!(disabled(window, "workflow-undo"));
    });

    // It goes on, and every line follows.
    let run = tried_mover(&model);
    news(&desk, cx, run.clone());
    let detail = |window: &Window, prefix: &str| {
        [
            "would",
            "because",
            "assumes-0",
            "given-0",
            "given-0-from",
            "given-1",
            "way-back",
            "cut",
        ]
        .map(|part| label(window, format!("{prefix}-{part}")))
    };
    let would = [
        "Would move \"a.pdf\" from \"Inbox\" into \"Paid\".",
        "A try changes nothing.",
        "Assumes: If the answer to step 2 is yes.",
        "File: [a stand-in]",
        "The real one will come from step 1.",
        "Into: /home/sam/Paid",
        "The way back: move \"a.pdf\" back out of \"Paid\" into \"Inbox\".",
        "Some of this is too long to show here, so it was cut.",
    ];
    desk.with(cx, |window, _| {
        assert_eq!(states(window), ["Done", "Done", "Would do", "Not yet"]);
        assert_eq!(detail(window, "workflow-steps-run-move"), would);
        assert!(label(window, "workflow-steps-run-look-time").ends_with(" and took 2 seconds."));
        // A step the try has not come to says no more than that.
        assert!(!there(window, "workflow-steps-run-tell-time"));
        // The row says all of it by one name for a screen reader.
        let row = window.find("workflow-steps-step-move");
        assert!(row.label().unwrap().starts_with("Step 3."), "{row:?}");
    });

    // The picture has the same states, and a step that is pressed says the
    // same beside it.
    click(&desk, cx, "workflow-tab-flow");
    let at = super::workflow_building::box_of(&model.scene(), "move");
    desk.with(cx, |window, cx| {
        assert_eq!(label(window, ("workflow-flow-state", at)), "Would do");
        assert_eq!(
            label(window, "workflow-run-hint"),
            "Press a step to see what it would do."
        );
        super::workflow_building::press_box(window, at, cx);
    });
    desk.with(cx, |window, _| {
        assert_eq!(label(window, "workflow-run-step-state"), "Would do");
        assert!(label(window, "workflow-run-step-title").starts_with("3. "));
        assert_eq!(detail(window, "workflow-run-step"), would);
        // Nothing was opened to be changed.
        assert!(!there(window, "workflow-step-editor"));
    });
    assert_eq!(everything(&desk), []);

    // The end of a try: whether it worked, why not, and what it did not check.
    let mut ended = run;
    ended.in_progress = false;
    ended.status = "It came to its end.".to_owned();
    ended.trial_result = Some(TrialResult {
        definition: model.definition.hash(),
        worked: false,
        ended_early: None,
        problems: vec!["Step 3 could not be shown.".to_owned()],
    });
    ended.trial_notes = vec![TrialNote {
        kind: TrialNoteKind::NotDone,
        steps: vec![step("move")],
        text: "Step 3 would change something, so it was only shown.".to_owned(),
    }];
    news(&desk, cx, ended.clone());
    desk.with(cx, |window, _| {
        assert_eq!(label(window, "workflow-run-status"), "It came to its end.");
        assert_eq!(label(window, "workflow-run-result"), "The try did not work");
        assert_eq!(
            label(window, ("workflow-run-problem", 0usize)),
            "To fix: Step 3 could not be shown."
        );
        assert_eq!(
            label(window, ("workflow-run-note", 0usize)),
            "Step 3 would change something, so it was only shown."
        );
    });
    ended.trial_result = Some(TrialResult {
        definition: model.definition.hash(),
        worked: true,
        ended_early: None,
        problems: Vec::new(),
    });
    news(&desk, cx, ended.clone());
    desk.with(cx, |window, _| {
        assert_eq!(label(window, "workflow-run-result"), "The try worked");
        assert_eq!(label(window, "workflow-run-bar-words"), "Simulated");
        assert!(!there(window, "workflow-run-ended-early"));
    });
    // What a person did, or did not do, is no fault: the heading is calm, and
    // the one line under it says why it ended and what to do.
    for (why, words) in [
        (
            WhyEarly::NobodyAnswered,
            "The try ended early, because nobody answered \"Move it?\". Try it again and answer, \
             to see the rest.",
        ),
        (
            WhyEarly::SaidNo,
            "The try ended early, because you said no to \"Move it?\". Try it again and answer \
             yes, to see the rest.",
        ),
        (
            WhyEarly::Stopped,
            "The try ended early, because you stopped it. Try it again, to see the rest.",
        ),
    ] {
        ended.trial_result = Some(TrialResult {
            definition: model.definition.hash(),
            worked: false,
            ended_early: Some(EndedEarly {
                why,
                words: words.to_owned(),
            }),
            problems: Vec::new(),
        });
        news(&desk, cx, ended.clone());
        desk.with(cx, |window, _| {
            assert_eq!(label(window, "workflow-run-result"), "The try ended early");
            assert_eq!(label(window, "workflow-run-ended-early"), words);
            assert!(!there(window, ("workflow-run-problem", 0usize)));
        });
    }
}

#[gpui_kit::test]
fn a_run_is_shown_on_the_version_it_was_made_from_and_editing_comes_back(cx: &mut TestAppContext) {
    let desk = desk(cx, (2560., 3000., 100), ThemeMode::Light);
    let then = mover();
    // Since that run started, two steps were taken out.
    let mut now = mover();
    now.edit(&[
        Edit::RemoveStep { step: step("sure") },
        Edit::RemoveStep { step: step("tell") },
    ]);
    let mut run = watch(&then, "r1", false);
    run.started_by = Some(StartedBy::AtATime {
        due_at: Timestamp(1_800_000_000_000),
    });
    run.steps[0].state = StepState::Done;
    run.steps[1].state = StepState::SaidNo;
    run.steps[2].state = StepState::Failed;
    run.steps[2].why = Some("There is no file called \"a.pdf\" there.".to_owned());
    run.steps[2].tries = 2;
    run.steps[2].started_at = Some(Timestamp(1_800_000_000_000));
    run.steps[2].ended_at = Some(Timestamp(1_800_000_065_000));
    look_at(&desk, cx, &then, run.clone());
    desk.tell(cx, now.opened());
    click(&desk, cx, "workflow-tab-steps");
    desk.with(cx, |window, _| {
        assert_eq!(label(window, "workflow-run-card"), "This run");
        assert!(!there(window, "workflow-run-simulated"));
        assert!(label(window, "workflow-run-about").starts_with("Started by itself at 8:00. "));
        assert_eq!(
            label(window, "workflow-run-other-version"),
            "The workflow is not the same any more. The steps of this run are shown as they \
             were when it started."
        );
        // A step that is gone from the workflow is still in the run.
        assert_eq!(label(window, "workflow-steps-state-sure"), "Said no");
        assert_eq!(label(window, "workflow-steps-state-move"), "Did not work");
        assert_eq!(
            label(window, "workflow-steps-run-move-why"),
            "There is no file called \"a.pdf\" there."
        );
        let time = label(window, "workflow-steps-run-move-time");
        assert!(
            time.ends_with(" and took 1 minute and 5 seconds. Tried 2 times."),
            "{time}"
        );
    });
    // A change by Sovra's helper meanwhile does not move the run off screen.
    let mut later = now.edit(&[add(2, wait("pause"))]);
    if let DeskEvent::Changed { by, .. } = &mut later {
        *by = Proposer::Helper;
    }
    desk.tell(cx, later);
    desk.with(cx, |window, _| {
        assert!(there(window, "workflow-steps-state-sure"));
        assert!(!there(window, "workflow-steps-step-pause"));
    });

    // Back to editing shows the workflow as it is now, to be changed.
    click(&desk, cx, "workflow-run-close");
    desk.with(cx, |window, _| {
        assert!(!there(window, "workflow-steps-step-sure"));
        assert!(there(window, "workflow-steps-step-pause"));
        assert!(!there(window, "workflow-steps-state-look"));
        assert!(there(window, "workflow-steps-handle-look"));
        assert!(!there(window, "workflow-run-card"));
    });
    // News of a run that was put away does not bring it back.
    news(&desk, cx, run);
    desk.with(cx, |window, _| {
        assert!(!there(window, "workflow-run-card"));
        assert!(!there(window, "workflow-steps-state-look"));
    });
}

#[gpui_kit::test]
fn a_run_whose_workflow_is_no_longer_kept_says_how_it_ended_and_no_more(cx: &mut TestAppContext) {
    let desk = desk(cx, WIDE, ThemeMode::Dark);
    let model = mover();
    desk.open(cx, &model);
    hear(&desk, cx, page(&model, vec![row("old", 100)]));
    let mut old = watch(&model, "old", false);
    old.steps = Vec::new();
    old.in_progress = false;
    old.status = "It ran to its end.".to_owned();
    old.damage = Some("Part of this run's history is missing.".to_owned());
    hear(
        &desk,
        cx,
        WorkflowEvent::Run {
            run: Box::new(old),
            made_from: Some(MadeFrom::of(None, false)),
        },
    );
    desk.with(cx, |window, _| {
        assert_eq!(label(window, "workflow-run-status"), "It ran to its end.");
        assert_eq!(
            label(window, "workflow-run-damage"),
            "Part of this run's history is missing."
        );
        assert!(label(window, "workflow-run-not-kept").starts_with("Sovra no longer has"));
        // The workflow as it is now is not passed off as that run's.
        assert!(!there(window, "workflow-tabs"));
        assert!(!there(window, "workflow-tab-body"));
    });
    click(&desk, cx, "workflow-run-close");
    desk.with(cx, |window, _| assert!(there(window, "workflow-tab-body")));
    // And it can be worked on again.
    click(&desk, cx, "workflow-tab-steps");
    desk.with(cx, |window, _| {
        assert!(there(window, "workflow-steps-handle-look"));
    });
}

#[gpui_kit::test]
fn a_run_on_screen_fits_every_size_in_both_themes(cx: &mut TestAppContext) {
    for size in SIZES {
        for mode in MODES {
            let where_ = format!("{size:?} {mode:?}");
            let desk = desk(cx, size, mode);
            let model = mover();
            look_at(&desk, cx, &model, tried_mover(&model));
            for tab in ["workflow-tab-flow", "workflow-tab-steps"] {
                desk.with(cx, |window, cx| press(window, tab, cx));
                desk.with(cx, |window, _| {
                    check_fits(window, &["workflow-run-card", "workflow-tab-body"], &where_);
                });
            }
            // On the picture, the step that is pressed is brought into sight.
            desk.with(cx, |window, cx| press(window, "workflow-tab-flow", cx));
            desk.with(cx, |window, cx| {
                let at = super::workflow_building::box_of(&model.scene(), "move");
                super::workflow_building::press_box(window, at, cx);
            });
            desk.with(cx, |window, _| {
                let pane = window.find("workflow-pane").bounds();
                let title = window.find("workflow-run-step-title").bounds();
                assert!(
                    title.top() >= pane.top() - px(1.) && title.top() < pane.bottom(),
                    "{where_}: {title:?} in {pane:?}"
                );
                check_fits(window, &["workflow-tab-body"], &where_);
                window.remove_window();
            });
            cx.update(|cx| design::set_interface_scale(InterfaceScale::default(), cx));
        }
    }
}

/// What a run did stands beside the picture, which leaves the picture less
/// room. The steps and how each went are then still in sight.
#[gpui_kit::test]
fn no_step_is_cut_off_when_a_run_opens_beside_the_picture(cx: &mut TestAppContext) {
    let desk = desk(cx, (2560., 1440., 100), ThemeMode::Light);
    // Nothing stands beside these steps, so they are in the middle.
    let model = never_tried(&[add(0, ask("sure", "Go on?")), add(1, say("tell", "Done"))]);
    desk.open(cx, &model);
    let ended = RunRow {
        in_progress: false,
        ended_at: Some(Timestamp(200)),
        ..row("r1", 100)
    };
    hear(&desk, cx, page(&model, vec![ended]));
    let places = |desk: &Desk, cx: &mut TestAppContext| {
        desk.with(cx, frames);
        desk.with(cx, |window, _| {
            let canvas = window.find("workflow-flow-canvas").bounds();
            let boxes: Vec<_> = (0_usize..)
                .map_while(|at| window.try_find(("workflow-flow-box", at)))
                .map(|one| one.bounds())
                .collect();
            assert!(boxes.len() > 2, "{boxes:?}");
            for one in &boxes {
                assert!(
                    one.left() >= canvas.left() && one.right() <= canvas.right(),
                    "{one:?} in {canvas:?}"
                );
            }
            (canvas, boxes)
        })
    };
    let (wide, at_first) = places(&desk, cx);
    asked(&desk);
    click(&desk, cx, "workflow-tab-runs");
    desk.with(cx, |window, cx| {
        window.click(("workflow-run-row", 0_usize), cx);
    });
    let mut run = watch(&model, "r1", false);
    run.in_progress = false;
    hear(&desk, cx, opened(&model, run));
    let (narrow, _) = places(&desk, cx);
    assert!(narrow.size.width < wide.size.width, "{narrow:?} {wide:?}");
    // Back to editing, the picture is where it was.
    click(&desk, cx, "workflow-run-close");
    let (again, boxes) = places(&desk, cx);
    assert_eq!(again.size.width, wide.size.width);
    assert_eq!(boxes[0].left(), at_first[0].left());
}

// ---------------------------------------------------------------------------
// While something runs
// ---------------------------------------------------------------------------

#[gpui_kit::test]
fn a_run_that_is_going_is_shown_when_its_workflow_is_opened(cx: &mut TestAppContext) {
    let desk = desk(cx, WIDE, ThemeMode::Dark);
    let mut model = Model::new("w1", "Morning summary", &[add(0, wait("pause"))]);
    model.turned_on();
    desk.list(cx, vec![model.row()]);
    desk.with(cx, |window, cx| {
        window.click(("workflows-row", 0usize), cx);
    });
    assert_eq!(
        everything(&desk),
        [
            Command::WorkflowDesk(DeskCommand::Open { id: model.id() }),
            Command::Workflow(WorkflowCommand::ListRuns {
                workflow: model.id()
            }),
        ]
    );
    desk.tell(cx, model.opened());
    // The one that needs the person comes before a newer one that does not.
    let waits = RunRow {
        needs_you: true,
        ..row("waits", 100)
    };
    let over = RunRow {
        in_progress: false,
        ..row("over", 300)
    };
    hear(
        &desk,
        cx,
        page(&model, vec![over, row("newer", 200), waits.clone()]),
    );
    assert_eq!(
        asked(&desk),
        [WorkflowCommand::OpenRun {
            run: RunId::from("waits")
        }]
    );
    hear(&desk, cx, opened(&model, watch(&model, "waits", false)));

    // Going back to editing leaves it going, and Stop stays in reach.
    click(&desk, cx, "workflow-run-close");
    desk.with(cx, |window, _| {
        assert_eq!(label(window, "workflow-run-bar-words"), "2 runs are going");
        assert_eq!(label(window, "workflow-stop"), "Stop all 2 runs");
        assert!(!there(window, "workflow-run-close"));
    });
    // The list coming again does not take the person back to the run.
    hear(&desk, cx, page(&model, vec![waits]));
    assert_eq!(asked(&desk), []);
    desk.with(cx, |window, cx| {
        assert_eq!(label(window, "workflow-run-bar-words"), "Needs you");
        window.click("workflow-run-show", cx);
    });
    assert_eq!(
        asked(&desk),
        [WorkflowCommand::OpenRun {
            run: RunId::from("waits")
        }]
    );
}

#[gpui_kit::test]
fn stop_stops_the_run_on_screen_or_all_of_them_and_says_what_came_of_it(cx: &mut TestAppContext) {
    let desk = desk(cx, WIDE, ThemeMode::Light);
    let mut model = Model::new("w1", "Morning summary", &[add(0, wait("pause"))]);
    model.turned_on();
    desk.open(cx, &model);
    hear(&desk, cx, page(&model, vec![row("b", 200), row("a", 100)]));
    hear(&desk, cx, opened(&model, watch(&model, "b", false)));
    asked(&desk);
    desk.with(cx, |window, cx| {
        assert_eq!(label(window, "workflow-stop"), "Stop this run");
        assert_eq!(label(window, "workflow-stop-all"), "Stop all 2 runs");
        window.click("workflow-stop", cx);
    });
    let stop = WorkflowCommand::StopRun {
        run: RunId::from("b"),
        by: PersonAt::ThisComputer,
    };
    assert_eq!(asked(&desk), std::slice::from_ref(&stop));
    hear(
        &desk,
        cx,
        WorkflowEvent::Refused(stop.refused(WhyNot::Gone, "This run has ended already.")),
    );
    desk.with(cx, |window, cx| {
        assert_eq!(
            label(window, "workflow-run-refused"),
            "This run has ended already."
        );
        window.click("workflow-stop-all", cx);
    });
    assert_eq!(
        asked(&desk),
        [WorkflowCommand::StopWorkflow {
            workflow: model.id(),
            by: PersonAt::ThisComputer,
        }]
    );
    hear(
        &desk,
        cx,
        WorkflowEvent::Stopped {
            what: StopWhat::Workflow(model.id()),
            stopped: vec![RunId::from("b")],
            not_stopped: vec![(
                RunId::from("a"),
                "Sovra could not write down that it stopped.".to_owned(),
            )],
            not_remembered: None,
        },
    );
    desk.with(cx, |window, _| {
        assert_eq!(label(window, "workflow-happened"), "Stopped.");
        assert_eq!(
            label(window, "workflow-run-refused"),
            "Sovra could not write down that it stopped."
        );
    });
    // It was about the run on screen. Another one was not stopped.
    click(&desk, cx, "workflow-tab-runs");
    desk.with(cx, |window, cx| {
        window.click(("workflow-run-row", 1usize), cx);
    });
    assert_eq!(asked(&desk), [open_run("a")]);
    desk.with(cx, |window, _| assert!(!there(window, "workflow-happened")));
    hear(&desk, cx, opened(&model, watch(&model, "a", false)));
    // It ends by itself.
    let mut ended = watch(&model, "a", false);
    ended.in_progress = false;
    hear(
        &desk,
        cx,
        WorkflowEvent::Run {
            run: Box::new(ended),
            made_from: None,
        },
    );
    desk.with(cx, |window, _| {
        assert_eq!(
            label(window, "workflow-run-bar-words"),
            "A run that has ended"
        );
        // The other one is still going, and is stopped by itself.
        assert_eq!(label(window, "workflow-stop"), "Stop the run that is going");
        assert!(!there(window, "workflow-stop-all"));
    });
}

#[gpui_kit::test]
fn what_a_press_started_is_shown_only_when_nothing_else_was_opened_since(cx: &mut TestAppContext) {
    for (button, what) in [("workflow-run", "run"), ("workflow-try", "try")] {
        let desk = desk(cx, WIDE, ThemeMode::Dark);
        let mut model = Model::new("w1", "Morning summary", &[add(0, wait("pause"))]);
        model.turned_on();
        desk.open(cx, &model);
        let over = |run: &str, at| RunRow {
            in_progress: false,
            status: "It ran to its end.".to_owned(),
            ..row(run, at)
        };
        let before = vec![over("b", 200), over("a", 100)];
        hear(&desk, cx, page(&model, before.clone()));

        // Pressed, then a run from before is opened, then the answer comes.
        click(&desk, cx, button);
        assert_eq!(asked(&desk).len(), 1, "{what}");
        click(&desk, cx, "workflow-tab-runs");
        desk.with(cx, |window, cx| {
            window.click(("workflow-run-row", 0usize), cx);
        });
        assert_eq!(asked(&desk), [open_run("b")], "{what}");
        let ended = RunWatch {
            in_progress: false,
            status: "It ran to its end.".to_owned(),
            ..watch(&model, "b", false)
        };
        hear(&desk, cx, opened(&model, ended));
        hear(&desk, cx, started(&model, &named(what, 1), "new"));
        assert_eq!(asked(&desk), [], "{what}: nothing moves");
        desk.with(cx, |window, _| {
            assert_eq!(
                label(window, "workflow-run-bar-words"),
                "A run that has ended",
                "{what}"
            );
            assert!(there(window, "workflow-run-card"), "{what}");
        });
        // It is in the list, and one press away.
        let new = RunRow {
            trial: what == "try",
            ..row("new", 300)
        };
        let now: Vec<RunRow> = std::iter::once(new).chain(before).collect();
        hear(&desk, cx, page(&model, now));
        assert_eq!(asked(&desk), [], "{what}");
        click(&desk, cx, "workflow-run-show");
        assert_eq!(asked(&desk), [open_run("new")], "{what}");
        desk.with(cx, |window, _| window.remove_window());
    }
}

#[gpui_kit::test]
fn a_start_does_not_take_the_person_from_the_list_the_editor_or_a_sheet(cx: &mut TestAppContext) {
    let opens: [(&'static str, &'static str); 4] = [
        ("workflow-tab-runs", "workflow-runs"),
        ("workflow-steps-sentence-pause", "workflow-step-editor"),
        ("workflow-versions", "workflow-versions-sheet"),
        ("workflow-more", "workflow-more-actions"),
    ];
    for (opens, shows) in opens {
        let desk = desk(cx, WIDE, ThemeMode::Light);
        let mut model = Model::new("w1", "Morning summary", &[add(0, wait("pause"))]);
        model.turned_on();
        open(&desk, cx, &model);
        click(&desk, cx, "workflow-tab-steps");
        click(&desk, cx, "workflow-run");
        assert_eq!(asked(&desk), [run_now(&model, 1, false)]);
        click(&desk, cx, opens);
        hear(&desk, cx, started(&model, &named("run", 1), "r1"));
        assert_eq!(asked(&desk), [], "{opens}");
        desk.with(cx, |window, _| {
            assert!(there(window, shows), "{opens} stays on screen");
            assert!(!there(window, "workflow-run-card"), "{opens}");
            window.remove_window();
        });
    }
}

#[gpui_kit::test]
fn of_two_presses_the_last_one_is_shown_whichever_is_answered_first(cx: &mut TestAppContext) {
    for last_is_answered_first in [true, false] {
        let desk = desk(cx, WIDE, ThemeMode::Dark);
        let mut model = Model::new("w1", "Morning summary", &[add(0, wait("pause"))]);
        model.turned_on();
        let other = Model::new("w2", "Evening summary", &[add(0, wait("pause"))]);
        open(&desk, cx, &model);
        // Run, away before it is answered, back, and Try it.
        click(&desk, cx, "workflow-run");
        open(&desk, cx, &other);
        open(&desk, cx, &model);
        click(&desk, cx, "workflow-try");
        assert_eq!(asked(&desk).len(), 1);
        let (first, last) = (
            started(&model, &named("run", 1), "first"),
            started(&model, &named("try", 2), "last"),
        );
        let answers = if last_is_answered_first {
            [last, first]
        } else {
            [first, last]
        };
        for answer in answers {
            hear(&desk, cx, answer);
        }
        assert_eq!(asked(&desk), [open_run("last")], "{last_is_answered_first}");
        hear(&desk, cx, opened(&model, watch(&model, "last", true)));
        desk.with(cx, |window, _| {
            assert_eq!(label(window, "workflow-run-bar-words"), "Simulated");
            window.remove_window();
        });
    }
}

#[gpui_kit::test]
fn only_the_run_on_screen_is_put_away_when_it_cannot_be_opened(cx: &mut TestAppContext) {
    let desk = desk(cx, WIDE, ThemeMode::Dark);
    let mut model = Model::new("w1", "Morning summary", &[add(0, wait("pause"))]);
    model.turned_on();
    desk.open(cx, &model);
    let over = |run: &str, at| RunRow {
        in_progress: false,
        ..row(run, at)
    };
    hear(
        &desk,
        cx,
        page(&model, vec![over("b", 200), over("a", 100)]),
    );
    let pick = |desk: &Desk, cx: &mut TestAppContext, n: usize| {
        click(desk, cx, "workflow-tab-runs");
        desk.with(cx, |window, cx| {
            window.click(("workflow-run-row", n), cx);
        });
    };
    pick(&desk, cx, 1);
    pick(&desk, cx, 0);
    assert_eq!(asked(&desk), [open_run("a"), open_run("b")]);
    let gone = |run| {
        WorkflowEvent::Refused(open_run(run).refused(WhyNot::Gone, "Sovra no longer has this run."))
    };
    // The one that was left already: nobody is told, and nothing moves.
    hear(&desk, cx, gone("a"));
    desk.with(cx, |window, _| {
        assert!(there(window, "workflow-run-bar"));
        assert!(!there(window, "workflow-run-refused"));
    });
    hear(&desk, cx, gone("b"));
    desk.with(cx, |window, _| {
        assert!(!there(window, "workflow-run-bar"));
        assert_eq!(
            label(window, "workflow-run-refused"),
            "Sovra no longer has this run."
        );
    });
}

#[gpui_kit::test]
fn the_list_of_runs_is_asked_for_again_once_sovra_has_started_up(cx: &mut TestAppContext) {
    let desk = desk(cx, WIDE, ThemeMode::Dark);
    let model = Model::new("w1", "Morning summary", &[add(0, wait("pause"))]);
    desk.open(cx, &model);
    let list = WorkflowCommand::ListRuns {
        workflow: model.id(),
    };
    hear(
        &desk,
        cx,
        WorkflowEvent::Refused(list.refused(WhyNot::NotNow, STARTING_UP)),
    );
    // Nobody pressed anything, so nothing is said.
    desk.with(cx, |window, _| {
        assert!(!there(window, "workflow-run-refused"));
    });
    hear(&desk, cx, WorkflowEvent::Standing(RunsStanding::default()));
    assert_eq!(asked(&desk), [list]);
    hear(&desk, cx, page(&model, vec![row("a", 100)]));
    assert_eq!(
        asked(&desk),
        [WorkflowCommand::OpenRun {
            run: RunId::from("a")
        }]
    );
}

#[gpui_kit::test]
fn a_press_on_a_phone_is_the_phones(cx: &mut TestAppContext) {
    let desk = desk(cx, (2560., 3000., 100), ThemeMode::Light);
    connect_phone(&desk, cx);
    let mut model = Model::new("w1", "Morning summary", &[add(0, wait("pause"))]);
    model.turned_on();
    open(&desk, cx, &model);
    let phone = PersonAt::Phone {
        device: "Test phone".to_owned(),
    };
    let runs = |sent: Vec<Command>| -> Vec<WorkflowCommand> {
        sent.into_iter()
            .filter_map(|command| match command {
                Command::Workflow(command) => Some(command),
                _ => None,
            })
            .collect()
    };
    assert_eq!(
        runs(phone_sends(&desk, cx, "Run this workflow")),
        [WorkflowCommand::RunNow {
            workflow: model.id(),
            seen: model.definition.hash(),
            press: named("run", 1),
            by: phone.clone(),
            scheduled_too: false,
            agreed: false,
            chat: None,
        }]
    );
    hear(
        &desk,
        cx,
        WorkflowEvent::StartAnswered {
            workflow: model.id(),
            press: named("run", 1),
            answer: StartAnswer::Started {
                run: RunId::from("r"),
            },
        },
    );
    hear(&desk, cx, opened(&model, watch(&model, "r", false)));
    assert_eq!(
        runs(phone_sends(&desk, cx, "Stop this run")),
        [WorkflowCommand::StopRun {
            run: RunId::from("r"),
            by: phone,
        }]
    );
}

#[gpui_kit::test]
fn the_bar_stays_in_sight_and_every_button_is_reached_at_every_size(cx: &mut TestAppContext) {
    for size in SIZES {
        for mode in MODES {
            let where_ = format!("{size:?} {mode:?}");
            let desk = desk(cx, size, mode);
            let mut model = Model::new(
                "w1",
                "File my invoices when they arrive in the folder",
                &[add(0, wait("pause")), add(1, unfinished("tell"))],
            );
            model.edit(&[Edit::RemoveStep { step: step("tell") }]);
            model.turned_on();
            desk.open(cx, &model);
            let runs = [row("b", 200), row("a", 100)].map(|row| RunRow { trial: true, ..row });
            hear(&desk, cx, page(&model, runs.to_vec()));
            hear(&desk, cx, opened(&model, watch(&model, "b", true)));
            let bar = [
                "workflow-stop",
                "workflow-run-close",
                "workflow-run-bar-words",
            ];
            desk.with(cx, |window, cx| {
                let slot = window.find("side-pane").bounds();
                let over = window.find("workflow-run-bar").bounds();
                for id in bar {
                    let part = window.find(id).bounds();
                    assert!(
                        part.left() >= over.left() - px(1.)
                            && part.right() <= over.right() + px(1.)
                            && part.top() >= over.top() - px(1.)
                            && part.bottom() <= over.bottom() + px(1.),
                        "{id} leaves the bar at {where_}: {part:?} in {over:?}"
                    );
                }
                assert!(
                    over.bottom() <= window.find("workflow-pane").bounds().top() + px(1.),
                    "{where_}"
                );
                assert!(
                    over.size.height <= slot.size.height / 3.,
                    "the bar leaves room for the pane at {where_}: {over:?}"
                );
                check_fits(
                    window,
                    &["workflow-on", "workflow-try", "workflow-run"],
                    &where_,
                );
                // However far the pane is scrolled, the bar is where it was.
                for _ in 0..10 {
                    wheel(window, "workflow-pane", px(-400.), cx);
                }
                assert_eq!(window.find("workflow-run-bar").bounds(), over, "{where_}");
                let wanted = ["workflow-stop", "workflow-run-close", "workflow-stop-all"];
                let reached = tab_reaches(window, &wanted, cx);
                assert_eq!(reached.len(), 3, "{where_}: {reached:?}");
                // Escape goes back to editing, from the bar as well.
                window.press("escape", cx);
                frames(window, cx);
                assert!(!there(window, "workflow-run-close"), "{where_}");
            });
            // The buttons are pressed where they are after scrolling to them.
            asked(&desk);
            desk.with(cx, |window, cx| press(window, "workflow-run", cx));
            assert_eq!(asked(&desk).len(), 1, "{where_}");
            desk.with(cx, |window, _| window.remove_window());
            cx.update(|cx| design::set_interface_scale(InterfaceScale::default(), cx));
        }
    }
}

// ---------------------------------------------------------------------------
// The question before the first try, and a workflow that is being built
// ---------------------------------------------------------------------------

/// Sovra's helper filled in the folders, and nobody was asked about them.
fn built_by_the_helper(edits: &[Edit]) -> Model {
    let mut model = never_tried(edits);
    model
        .record
        .note_change(Proposer::Helper, &PersonAt::ThisComputer);
    model
}

fn looks_in(at: usize, name: &str, folder: &str) -> Edit {
    add(
        at,
        act(name, BuiltinAction::FilesList, &[("folder", text(folder))]),
    )
}

/// The person's yes, as the desk writes it down.
fn allowed(model: &mut Model) -> DeskEvent {
    let definition = model.definition.clone();
    assert!(
        model
            .record
            .let_try_read(&definition, None, &builtin_actions())
    );
    DeskEvent::TryAllowed { view: model.view() }
}

#[gpui_kit::test]
fn a_try_asks_once_before_it_reads_what_the_helper_chose(cx: &mut TestAppContext) {
    const LONG: &str = "/home/sam/Documents/Everything I was ever sent/2026/December/Invoices \
                        still to be paid/From the garage/And its copies";
    for (size, mode) in SIZES
        .into_iter()
        .chain([WIDE])
        .flat_map(|size| MODES.map(|mode| (size, mode)))
    {
        let where_ = format!("{size:?} {mode:?}");
        let desk = desk(cx, size, mode);
        let mut model =
            built_by_the_helper(&[looks_in(0, "look", "/etc"), looks_in(1, "too", LONG)]);
        open(&desk, cx, &model);
        desk.with(cx, |window, cx| press(window, "workflow-try", cx));
        assert_eq!(everything(&desk), [], "asked first at {where_}");
        desk.with(cx, |window, cx| {
            let sheet = window.find("workflow-try-sheet");
            assert_eq!(
                sheet.label(),
                Some("May a try read these folders?"),
                "{where_}"
            );
            // Each one in full, whatever its length.
            assert_eq!(label(window, ("workflow-try-folder", 0usize)), "/etc");
            assert_eq!(label(window, ("workflow-try-folder", 1usize)), LONG);
            assert!(label(window, "workflow-try-does").contains("changes nothing"));
            check_fits(window, &["workflow-try-yes", "workflow-try-no"], &where_);
            press(window, "workflow-try-no", cx);
        });
        assert_eq!(everything(&desk), [], "Not now does nothing at {where_}");
        desk.with(cx, |window, cx| {
            assert!(!there(window, "workflow-try-sheet"), "{where_}");
            assert!(!disabled(window, "workflow-try"), "{where_}");
            press(window, "workflow-try", cx);
        });
        desk.with(cx, |window, cx| press(window, "workflow-try-yes", cx));
        let seen = model.definition.hash();
        assert_eq!(
            everything(&desk),
            [Command::WorkflowDesk(DeskCommand::LetTryRead {
                id: model.id(),
                seen,
            })],
            "the yes goes first, and the try waits for it at {where_}"
        );
        desk.with(cx, |window, _| {
            assert!(!there(window, "workflow-try-sheet"), "{where_}");
            assert!(disabled(window, "workflow-try"), "{where_}");
        });
        desk.tell(cx, allowed(&mut model));
        let sent = asked(&desk);
        assert!(
            matches!(&sent[..], [WorkflowCommand::TryNow { seen: tried, .. }] if *tried == seen),
            "{where_}: {sent:?}"
        );
        desk.with(cx, |window, _| window.remove_window());
    }

    // The helper enters one more: only that one is asked about.
    let desk = desk(cx, WIDE, ThemeMode::Light);
    let mut model = built_by_the_helper(&[looks_in(0, "look", "/etc")]);
    allowed(&mut model);
    model.edit(&[looks_in(1, "too", "/home/sam/Letters")]);
    model
        .record
        .note_change(Proposer::Helper, &PersonAt::ThisComputer);
    open(&desk, cx, &model);
    click(&desk, cx, "workflow-try");
    desk.with(cx, |window, _| {
        assert_eq!(
            window.find("workflow-try-sheet").label(),
            Some("May a try read this folder?")
        );
        assert_eq!(
            label(window, ("workflow-try-folder", 0usize)),
            "/home/sam/Letters"
        );
        assert!(!there(window, ("workflow-try-folder", 1usize)));
    });
}

#[gpui_kit::test]
fn a_yes_to_folders_counts_only_for_what_was_read(cx: &mut TestAppContext) {
    let desk = desk(cx, WIDE, ThemeMode::Dark);
    let mut model = built_by_the_helper(&[looks_in(0, "look", "/etc")]);
    open(&desk, cx, &model);
    click(&desk, cx, "workflow-try");
    // The helper changes the workflow behind the question.
    let change = model.edit(&[looks_in(1, "too", "/home/sam/Letters")]);
    model
        .record
        .note_change(Proposer::Helper, &PersonAt::ThisComputer);
    desk.tell(cx, change);
    desk.with(cx, |window, cx| press(window, "workflow-try-yes", cx));
    assert_eq!(everything(&desk), [], "it is read again first");
    desk.with(cx, |window, _| {
        assert!(!there(window, "workflow-try-sheet"));
        assert!(!disabled(window, "workflow-try"));
    });

    // The desk found it changed: no try is sent, and it says why.
    click(&desk, cx, "workflow-try");
    desk.with(cx, |window, cx| press(window, "workflow-try-yes", cx));
    assert_eq!(everything(&desk).len(), 1);
    desk.tell(
        cx,
        DeskEvent::Refused {
            id: Some(model.id()),
            request_id: None,
            refusal: DeskRefusal::plain(
                Asked::LetTryRead,
                Proposer::Person,
                "The workflow changed while you were reading. Try it again.",
            ),
        },
    );
    assert_eq!(everything(&desk), []);
    desk.with(cx, |window, _| {
        assert!(!disabled(window, "workflow-try"));
        assert!(label(window, "workflow-refused").contains("changed while you were reading"));
    });
    // A yes that arrives later is not taken for a press.
    desk.tell(cx, allowed(&mut model));
    assert_eq!(everything(&desk), []);
}

#[gpui_kit::test]
fn a_folder_the_person_chose_is_not_asked_about(cx: &mut TestAppContext) {
    let desk = desk(cx, WIDE, ThemeMode::Dark);
    let mut model = built_by_the_helper(&[looks_in(0, "look", INBOX)]);
    let before = sovra_core::workflows::Definition::draft(model.id(), "");
    let after = model.definition.clone();
    model
        .record
        .note_folders_chosen(&before, &after, &builtin_actions());
    open(&desk, cx, &model);
    click(&desk, cx, "workflow-try");
    assert_eq!(asked(&desk), [try_now(&model, model.definition.hash(), 1)]);
    desk.with(cx, |window, _| {
        assert!(!there(window, "workflow-try-sheet"));
    });
}

/// Nothing is agreed to by a press that began before the question was there.
#[gpui_kit::test]
fn a_double_click_or_enter_held_on_try_it_agrees_to_nothing(cx: &mut TestAppContext) {
    let desk = desk(cx, WIDE, ThemeMode::Light);
    let model = built_by_the_helper(&[looks_in(0, "look", "/etc")]);
    open(&desk, cx, &model);
    desk.with(cx, |window, cx| {
        window.click("workflow-try", cx);
        frames(window, cx);
        // Wherever its button is, the second half of the click is no yes.
        second_press(window, "workflow-try-yes", cx);
    });
    assert_eq!(everything(&desk), []);
    desk.with(cx, |window, cx| {
        assert!(there(window, "workflow-try-sheet"));
        hold_enter(window, cx);
    });
    assert_eq!(everything(&desk), [], "the keyboard is on the sheet itself");
    // By keyboard the yes is one Tab after another away, like any button.
    for _ in 0..8 {
        let there = desk.with(cx, |window, cx| {
            window.press("tab", cx);
            frames(window, cx);
            window.find("workflow-try-yes").focused() == Some(true)
        });
        if there {
            desk.with(cx, |window, cx| window.press("enter", cx));
            assert_eq!(everything(&desk).len(), 1);
            return;
        }
    }
    panic!("Tab reaches Try it on the sheet");
}

/// Nobody has to put right what the helper is still doing. When its reply is
/// over, what is missing is said again.
#[gpui_kit::test]
fn a_workflow_without_steps_is_no_fault_while_it_is_being_built(cx: &mut TestAppContext) {
    const NO_STEPS: &str = "no steps yet";
    let desk = desk(cx, WIDE, ThemeMode::Dark);
    let model = built_by_the_helper(&[]);
    let stands = |cx: &mut TestAppContext, reply: BuildReply| {
        let standing = PlanStanding::Built {
            workflow: model.id(),
            reply,
        };
        desk.events
            .send_blocking(Event::WorkflowPlan(PlanEvent {
                session_id: "elsewhere".to_owned(),
                plan: PlanId::new("a"),
                standing,
                assumptions: None,
            }))
            .unwrap();
        settle(cx);
        desk.with(cx, |_, _| ());
        while desk.commands.try_recv().is_ok() {}
    };
    let faults = |cx: &mut TestAppContext| {
        desk.with(cx, |window, _| {
            window
                .elements()
                .iter()
                .filter_map(|element| element.label())
                .filter(|label| label.contains(NO_STEPS))
                .map(str::to_owned)
                .collect::<Vec<_>>()
        })
    };
    open(&desk, cx, &model);
    let before = faults(cx);
    assert!(!before.is_empty(), "a person's own empty workflow says so");
    stands(cx, BuildReply::Going);
    desk.with(cx, |window, _| {
        assert_eq!(
            label(window, "workflow-build-says"),
            "Sovra's helper is building it."
        );
        // Beside another chat than the one it is built in, that one's Stop is
        // not here.
        assert!(!there(window, "workflow-build-stop"));
    });
    assert_eq!(faults(cx), [""; 0], "it is being built");
    for ended in [BuildReply::BrokeOff, BuildReply::Ended] {
        stands(cx, BuildReply::Going);
        assert_eq!(faults(cx), [""; 0]);
        stands(cx, ended);
        assert_eq!(faults(cx), before, "{ended:?}");
    }
}
