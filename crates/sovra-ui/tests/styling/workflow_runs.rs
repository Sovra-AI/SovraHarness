//! The list of a workflow's runs, the way back into one of them, and a stop of
//! everything as the pane and the Workflows page say it.

#![allow(
    clippy::unwrap_used,
    reason = "headless UI fixtures fail loudly when the scripted runtime is gone"
)]

use gpui_kit::component::ThemeMode;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{Bounds, Pixels, Role, TestAppContext, Window, px};
use sovra_core::Timestamp;
use sovra_core::models::InterfaceScale;
use sovra_core::workflow_desk::PersonAt;
use sovra_core::workflow_runs::{
    EverythingStopped, LatestRun, NotRunRow, RunRow, RunsStanding, SetTimeRow, StopWhat, TryAnswer,
    WhyNot, WorkflowCommand, WorkflowEvent, WorkflowRuns,
};
use sovra_core::workflows::{
    ActedFrom, Edit, NextStart, NotStarted, Outcome, PhoneName, RunCursor, RunId, StartTime,
    StartedBy, When, Who, WhyNotStarted,
};
use sovra_ui::design;

use super::workflow_building::{
    Desk, MODES, Model, SIZES, add, check_fits, desk, label, press, reveal, there, wait,
};
use super::workflow_running::{asked, hear, look_at, open, opened, row, watch};

const WIDE: (f32, f32, u16) = (1600., 1000., 100);

fn morning() -> Model {
    let mut model = Model::new("w1", "Morning summary", &[add(0, wait("pause"))]);
    model.turned_on();
    model
}

fn ended(run: &str, at: i64) -> RunRow {
    RunRow {
        status: Outcome::Done.words(),
        started_by: Some(StartedBy::AtATime {
            due_at: Timestamp(at),
        }),
        ended_at: Some(Timestamp(at + 3_000)),
        in_progress: false,
        ..row(run, at)
    }
}

fn list(model: &Model, runs: Vec<RunRow>, older: u64, not_run: Vec<NotRunRow>) -> WorkflowEvent {
    WorkflowEvent::Runs {
        runs: Box::new(WorkflowRuns {
            workflow: model.id(),
            runs,
            older,
            not_run,
        }),
    }
}

fn click(desk: &Desk, cx: &mut TestAppContext, id: &'static str) {
    desk.with(cx, |window, cx| press(window, id, cx));
}

/// The list of its runs, behind **⋯**.
fn past_runs(desk: &Desk, cx: &mut TestAppContext) {
    click(desk, cx, "workflow-more");
    click(desk, cx, "workflow-past-runs");
}

/// Monday 14 September 2020 at 8:00: long gone, so it is said with its year.
const DAY: i64 = 1_600_070_400_000;

#[gpui_kit::test]
fn runs_are_listed_newest_first_a_page_at_a_time_and_opened_as_they_were(cx: &mut TestAppContext) {
    let desk = desk(cx, WIDE, ThemeMode::Dark);
    let model = morning();
    desk.open(cx, &model);
    past_runs(&desk, cx);
    desk.with(cx, |window, _| {
        assert_eq!(
            label(window, "workflow-runs-loading"),
            "Looking for its runs…"
        );
    });
    let try_ = RunRow {
        trial: true,
        started_by: None,
        status: "Ended because a step could not be done. Nothing was changed.".to_owned(),
        ..ended("t1", DAY + 60_000)
    };
    let not_run = NotRunRow {
        at: Timestamp(DAY),
        why: "Sovra was closed at that time.".to_owned(),
    };
    hear(
        &desk,
        cx,
        list(&model, vec![try_, ended("r1", DAY)], 240, vec![not_run]),
    );
    // Nothing is going, so nothing is opened without being asked for.
    assert_eq!(asked(&desk), []);
    desk.with(cx, |window, _| {
        assert_eq!(
            label(window, ("workflow-run-row", 0usize)),
            "Test run. Ended because a step could not be done. Nothing was changed. 14 September \
             2020, 8:01, 3 seconds. Show this run on the board"
        );
        assert_eq!(
            label(window, ("workflow-run-row", 1usize)),
            "Finished. Started by itself. 14 September 2020, 8:00, 3 seconds. Show this run on \
             the board"
        );
        assert_eq!(label(window, "workflow-runs-older"), "and 240 older runs");
        assert_eq!(
            label(window, "workflow-not-run-title"),
            "Starts that did not happen"
        );
        assert_eq!(
            label(window, ("workflow-not-run", 0usize)),
            "Worth knowing: 14 September 2020, 8:00. Sovra was closed at that time."
        );
        assert_eq!(
            label(window, "workflow-not-run-kept"),
            "A set time stays in this list. A start you pressed is listed until Sovra is closed."
        );
    });

    // The next page is asked for from the last row here, once.
    let after = |run: &str, at: i64| RunCursor {
        started_at: Timestamp(at),
        run: RunId::from(run),
    };
    let more = WorkflowCommand::MoreRuns {
        workflow: model.id(),
        after: after("r1", DAY),
    };
    click(&desk, cx, "workflow-runs-more");
    desk.with(cx, |window, cx| {
        assert_eq!(window.find("workflow-runs-more").disabled(), Some(true));
        window.click("workflow-runs-more", cx);
    });
    assert_eq!(asked(&desk), std::slice::from_ref(&more));
    hear(
        &desk,
        cx,
        WorkflowEvent::Refused(more.refused(WhyNot::NotNow, "Try again in a moment.")),
    );
    desk.with(cx, |window, _| {
        assert_eq!(
            label(window, "workflow-runs-older-problem"),
            "Try again in a moment."
        );
        // It is about the list, not about the last press in the header.
        assert!(!there(window, "workflow-run-refused"));
    });
    click(&desk, cx, "workflow-runs-more");
    assert_eq!(asked(&desk), [more]);
    hear(
        &desk,
        cx,
        WorkflowEvent::MoreRuns {
            workflow: model.id(),
            after: after("r1", DAY),
            runs: vec![ended("r0", DAY - 60_000)],
            last: true,
        },
    );
    desk.with(cx, |window, _| {
        assert!(there(window, ("workflow-run-row", 2usize)));
        assert!(!there(window, "workflow-runs-older"));
        assert!(!there(window, "workflow-runs-more"));
    });

    // An old run is shown on the board, as it was.
    desk.with(cx, |window, cx| {
        press(window, ("workflow-run-row", 2usize), cx);
    });
    assert_eq!(
        asked(&desk),
        [WorkflowCommand::OpenRun {
            run: RunId::from("r0")
        }]
    );
    let mut old = watch(&model, "r0", false);
    old.in_progress = false;
    old.status = Outcome::Done.words();
    hear(&desk, cx, opened(&model, old));
    desk.with(cx, |window, _| {
        assert!(!there(window, "workflow-runs"));
        assert!(there(window, "workflow-board"));
        let status = label(window, "workflow-status");
        assert!(status.ends_with(": Finished"), "{status}");
        assert!(there(window, "workflow-back-to-now"));
        assert!(!there(window, "workflow-run"));
    });
    // The list says which one is on screen.
    past_runs(&desk, cx);
    desk.with(cx, |window, _| {
        let row = label(window, ("workflow-run-row", 2usize));
        assert!(row.ends_with(" This one is on the board"), "{row}");
        assert!(there(window, ("workflow-run-row-shown", 2usize)));
    });
}

#[gpui_kit::test]
fn a_new_run_and_another_workflow_are_never_hidden_behind_the_list_of_runs(
    cx: &mut TestAppContext,
) {
    let desk = desk(cx, WIDE, ThemeMode::Dark);
    let model = morning();
    open(&desk, cx, &model);
    // A test run that is started over the list is shown on the board.
    past_runs(&desk, cx);
    desk.with(cx, |window, _| assert!(there(window, "workflow-runs")));
    click(&desk, cx, "workflow-more");
    click(&desk, cx, "workflow-try");
    let sent = asked(&desk);
    let [WorkflowCommand::TryNow { press, .. }] = sent.as_slice() else {
        panic!("one try is asked for: {sent:?}");
    };
    hear(
        &desk,
        cx,
        WorkflowEvent::TryAnswered {
            workflow: model.id(),
            press: press.clone(),
            answer: TryAnswer::Started {
                run: RunId::from("t1"),
            },
        },
    );
    hear(&desk, cx, opened(&model, watch(&model, "t1", true)));
    desk.with(cx, |window, _| {
        assert!(!there(window, "workflow-runs"));
        assert!(there(window, "workflow-board"));
        assert_eq!(
            label(window, "workflow-status"),
            "Test run. Nothing changes"
        );
    });
    // Another workflow opens on its steps, not on its runs.
    past_runs(&desk, cx);
    desk.with(cx, |window, _| assert!(there(window, "workflow-runs")));
    let mut other = Model::new("w2", "Evening summary", &[add(0, wait("pause"))]);
    other.turned_on();
    desk.open(cx, &other);
    desk.with(cx, |window, _| {
        assert!(!there(window, "workflow-runs"));
        assert!(there(window, "workflow-board"));
        assert_eq!(label(window, "workflow-status"), "Ready");
    });
}

#[gpui_kit::test]
fn a_workflow_that_never_ran_says_so(cx: &mut TestAppContext) {
    let desk = desk(cx, WIDE, ThemeMode::Light);
    let model = morning();
    open(&desk, cx, &model);
    past_runs(&desk, cx);
    desk.with(cx, |window, _| {
        assert_eq!(label(window, "workflow-runs-none"), "It has not run yet.");
    });
}

/// How a run went stays on the board until the next one goes, whoever starts it.
#[gpui_kit::test]
fn the_board_goes_on_to_the_next_run_when_the_one_on_it_is_over(cx: &mut TestAppContext) {
    let desk = desk(cx, WIDE, ThemeMode::Light);
    let model = morning();
    look_at(&desk, cx, &model, watch(&model, "r1", false));
    let mut over = watch(&model, "r1", false);
    over.in_progress = false;
    over.status = Outcome::Done.words();
    hear(&desk, cx, opened(&model, over));
    hear(
        &desk,
        cx,
        list(&model, vec![ended("r1", DAY)], 0, Vec::new()),
    );
    assert_eq!(asked(&desk), [], "it stays");
    let both = vec![row("r2", DAY + 1), ended("r1", DAY)];
    hear(&desk, cx, list(&model, both, 0, Vec::new()));
    assert_eq!(
        asked(&desk),
        [WorkflowCommand::OpenRun {
            run: RunId::from("r2")
        }]
    );
    hear(&desk, cx, opened(&model, watch(&model, "r2", false)));
    desk.with(cx, |window, _| {
        assert_eq!(label(window, "workflow-status"), "Running");
    });
}

fn stopped() -> EverythingStopped {
    EverythingStopped {
        stop: RunId::from("stop-1"),
        by: Who::Me,
        from: Some(ActedFrom::Phone {
            device: PhoneName::new("Sam's phone"),
        }),
    }
}

/// Lets workflows run again after the stop called `stop`.
fn resume(stop: &str, unreadable_too: bool) -> WorkflowCommand {
    WorkflowCommand::ResumeEverything {
        stop: RunId::from(stop),
        by: PersonAt::ThisComputer,
        unreadable_too,
    }
}

fn standing(everything_stopped: Option<EverythingStopped>) -> WorkflowEvent {
    WorkflowEvent::Standing(RunsStanding {
        everything_stopped,
        ..RunsStanding::default()
    })
}

#[gpui_kit::test]
fn a_stop_of_everything_says_who_and_is_lifted_by_its_own_name(cx: &mut TestAppContext) {
    let desk = desk(cx, WIDE, ThemeMode::Dark);
    let model = morning();
    open(&desk, cx, &model);
    hear(&desk, cx, standing(Some(stopped())));
    let resume = resume("stop-1", false);
    desk.with(cx, |window, cx| {
        assert_eq!(
            label(window, "workflow-everything-stopped"),
            format!("Worth knowing: {}", stopped().words())
        );
        window.click("workflow-run-again", cx);
    });
    assert_eq!(asked(&desk), std::slice::from_ref(&resume));
    // Someone stopped everything again meanwhile: that stop holds.
    hear(
        &desk,
        cx,
        WorkflowEvent::Refused(resume.refused(WhyNot::Changed, "Everything was stopped again.")),
    );
    desk.with(cx, |window, _| {
        assert_eq!(
            label(window, "workflow-run-refused"),
            "Everything was stopped again."
        );
        // Looking at that stop is what helps. This one is not lifted anyway.
        assert!(!there(window, "workflow-run-again-anyway"));
    });
    let pressed = desk.with(cx, |window, cx| {
        let at = window.find("workflow-run-again").bounds();
        window.click("workflow-run-again", cx);
        at
    });
    hear(&desk, cx, WorkflowEvent::Resumed);
    hear(&desk, cx, standing(None));
    asked(&desk);
    desk.with(cx, |window, cx| {
        assert!(!there(window, "workflow-everything-stopped"));
        assert_eq!(
            label(window, "workflow-resumed"),
            "Workflows may run again. Runs that were stopped stay stopped."
        );
        // It stays where it was pressed, so a second press lands on nothing.
        let again = window.find("workflow-run-again");
        assert_eq!(again.bounds().origin, pressed.origin);
        assert_eq!(again.disabled(), Some(true));
        window.click("workflow-run-again", cx);
        window.click("workflow-run", cx);
    });
    assert_eq!(asked(&desk).len(), 1, "only the run");
    desk.with(cx, |window, _| assert!(!there(window, "workflow-resumed")));
}

#[gpui_kit::test]
fn a_stop_that_cannot_be_read_is_lifted_by_a_second_press_only(cx: &mut TestAppContext) {
    const WHY: &str = "Sovra can no longer read what it kept of this stop.";
    let damaged = |stop: &str| EverythingStopped {
        stop: RunId::from(stop),
        by: Who::Me,
        from: None,
    };
    // In the workflow, and on the Workflows page.
    for (again, anyway, why, in_pane) in [
        (
            "workflow-run-again",
            "workflow-run-again-anyway",
            "workflow-run-refused",
            true,
        ),
        (
            "workflows-run-again",
            "workflows-run-again-anyway",
            "workflows-stop-problem",
            false,
        ),
    ] {
        let desk = desk(cx, WIDE, ThemeMode::Dark);
        let model = morning();
        if in_pane {
            open(&desk, cx, &model);
        } else {
            desk.list(cx, vec![model.row()]);
        }
        hear(&desk, cx, standing(Some(damaged("stop-1"))));
        desk.with(cx, |window, cx| {
            assert!(!there(window, anyway), "nothing was refused yet");
            window.click(again, cx);
        });
        assert_eq!(asked(&desk), [resume("stop-1", false)]);
        let refused =
            || WorkflowEvent::Refused(resume("stop-1", false).refused(WhyNot::Confirm, WHY));
        hear(&desk, cx, refused());
        desk.with(cx, |window, cx| {
            assert_eq!(label(window, why), WHY);
            assert_eq!(
                label(window, anyway),
                "Let workflows run again, although this stop cannot be read"
            );
            // The first button is where it was, and asks the first question.
            window.click(again, cx);
        });
        assert_eq!(asked(&desk), [resume("stop-1", false)]);
        hear(&desk, cx, refused());
        desk.with(cx, |window, cx| window.click(anyway, cx));
        assert_eq!(asked(&desk), [resume("stop-1", true)]);
        desk.with(cx, |window, _| {
            assert!(!there(window, anyway), "it was pressed");
        });

        // Everything was stopped again since: that stop was not refused.
        hear(&desk, cx, refused());
        desk.with(cx, |window, _| assert!(there(window, anyway)));
        hear(&desk, cx, standing(Some(damaged("stop-2"))));
        desk.with(cx, |window, _| assert!(!there(window, anyway)));
        hear(&desk, cx, WorkflowEvent::Resumed);
        hear(&desk, cx, standing(None));
        desk.with(cx, |window, _| {
            assert!(!there(window, anyway) && !there(window, why));
            window.remove_window();
        });
    }
}

#[gpui_kit::test]
fn the_words_about_a_stop_are_whole_in_the_smallest_window(cx: &mut TestAppContext) {
    let height = |window: &Window, name: &'static str| window.find(name).bounds().size.height;
    // How tall one line of each is at this text size, where there is room.
    let mut one_line = Vec::new();
    for size in [(2560., 1600., 200), (640., 420., 200)] {
        let desk = desk(cx, size, ThemeMode::Light);
        desk.list(cx, vec![morning().row()]);
        hear(&desk, cx, standing(Some(stopped())));
        desk.with(cx, |window, _| {
            let title = height(window, "workflows-list-title");
            let again = height(window, "workflows-run-again");
            if one_line.is_empty() {
                one_line = vec![title, again];
            } else {
                assert_eq!(
                    title, one_line[0],
                    "the heading is not broken inside a word"
                );
                assert!(again > one_line[1], "the words go on to a second line");
            }
            window.remove_window();
        });
    }
}

#[gpui_kit::test]
fn the_page_says_how_each_workflow_stands_and_stops_them_all(cx: &mut TestAppContext) {
    let desk = desk(cx, WIDE, ThemeMode::Light);
    let mut models: Vec<Model> = ["a-ran", "b-runs", "c-asks", "d-tried", "e-never"]
        .map(|id| Model::new(id, id, &[add(0, wait("pause"))]))
        .into_iter()
        .collect();
    for model in &mut models {
        model.turned_on();
    }
    desk.list(cx, models.iter().map(Model::row).collect());
    // Nothing is known of any run yet, so nothing is said of one.
    desk.with(cx, |window, _| {
        assert!(!there(window, ("workflows-row-result", 0usize)));
        assert_eq!(
            label(window, ("workflows-row-when", 0usize)),
            "Runs when you press it"
        );
    });
    let latest = |at: usize, last: RunRow, going: usize, needs_you: bool| LatestRun {
        workflow: models[at].id(),
        last,
        going,
        needs_you,
    };
    let trial = |row: RunRow| RunRow { trial: true, ..row };
    hear(
        &desk,
        cx,
        WorkflowEvent::Latest {
            rows: vec![
                latest(0, ended("a", DAY), 0, false),
                latest(1, row("b", DAY), 1, false),
                latest(2, row("c", DAY), 2, true),
                latest(3, trial(ended("d", DAY)), 0, false),
            ],
            all: true,
        },
    );
    desk.with(cx, |window, _| {
        let result = |at: usize| label(window, ("workflows-row-result", at));
        assert_eq!(result(0), "Finished on 14 September 2020");
        assert_eq!(result(1), "Running");
        assert_eq!(result(2), "Needs you");
        assert_eq!(
            label(window, ("workflows-row-answer", 2usize)),
            "Answer c-asks"
        );
        assert_eq!(result(3), "Test run on 14 September 2020");
        assert!(!there(window, ("workflows-row-result", 4usize)));
        assert_eq!(label(window, ("workflows-row-run", 4usize)), "Run e-never");
        // The row says it all by one name.
        let name = label(window, ("workflows-row", 2usize));
        assert!(name.contains("Needs you."), "{name}");
    });

    // One press stops everything. What came of it is said, with what could
    // not be stopped.
    let stops_at = place(&desk, cx, "workflows-stop-everything");
    click_on_page(&desk, cx, "workflows-stop-everything");
    assert_eq!(
        asked(&desk),
        [WorkflowCommand::StopEverything {
            by: PersonAt::ThisComputer
        }]
    );
    hear(
        &desk,
        cx,
        WorkflowEvent::Stopped {
            what: StopWhat::Everything,
            stopped: vec![RunId::from("b")],
            not_stopped: vec![(RunId::from("c"), "It would not stop.".to_owned())],
            not_remembered: Some("Sovra could not write this down yet.".to_owned()),
        },
    );
    hear(&desk, cx, standing(Some(stopped())));
    desk.with(cx, |window, _| {
        assert_eq!(label(window, "workflows-notice"), "1 run was stopped.");
        assert_eq!(
            label(window, "workflows-stop-problem"),
            "1 run could not be stopped. It would not stop. Sovra could not write this down yet."
        );
        assert_eq!(label(window, "workflows-stopped"), stopped().words());
        // It keeps its place and cannot be pressed again.
        let stop = window.find("workflows-stop-everything");
        assert_eq!(stop.disabled(), Some(true));
        assert_eq!(stop.bounds().origin, stops_at.origin);
    });

    // Letting them run again names the stop that was on screen.
    let again_at = place(&desk, cx, "workflows-run-again");
    assert!(
        !again_at.intersects(&stops_at),
        "{again_at:?} {stops_at:?}: neither is under the pointer of the other"
    );
    click_on_page(&desk, cx, "workflows-run-again");
    assert_eq!(asked(&desk), [resume("stop-1", false)]);
    hear(&desk, cx, WorkflowEvent::Resumed);
    hear(&desk, cx, standing(None));
    desk.with(cx, |window, cx| {
        assert_eq!(
            label(window, "workflows-resumed"),
            "Workflows may run again. Runs that were stopped stay stopped."
        );
        assert!(!there(window, "workflows-stop-problem"));
        // Both are where they were: a second press lands on nothing.
        let again = window.find("workflows-run-again");
        assert_eq!(again.disabled(), Some(true));
        assert_eq!(again.bounds().origin, again_at.origin);
        let stop = window.find("workflows-stop-everything");
        assert_ne!(stop.disabled(), Some(true));
        assert_eq!(stop.bounds().origin, stops_at.origin);
        window.click("workflows-run-again", cx);
    });
    assert_eq!(asked(&desk), []);
}

#[gpui_kit::test]
fn stopping_everything_is_offered_once_something_could_run(cx: &mut TestAppContext) {
    let desk = desk(cx, WIDE, ThemeMode::Dark);
    let mut model = Model::new("w1", "Morning summary", &[add(0, wait("pause"))]);
    desk.list(cx, vec![model.row()]);
    desk.with(cx, |window, _| {
        assert!(!there(window, "workflows-stop-everything"), "it is off");
    });
    // A try can be going while a workflow is off.
    let going = |in_progress| {
        WorkflowEvent::Standing(RunsStanding {
            in_progress,
            ..RunsStanding::default()
        })
    };
    hear(&desk, cx, going(1));
    desk.with(cx, |window, _| {
        assert!(there(window, "workflows-stop-everything"));
    });
    hear(&desk, cx, going(0));
    desk.with(cx, |window, _| {
        assert!(!there(window, "workflows-stop-everything"));
    });
    model.turned_on();
    desk.list(cx, vec![model.row()]);
    desk.with(cx, |window, _| {
        assert!(there(window, "workflows-stop-everything"));
    });
}

/// Wednesday 18 May 2033 at 8:00: the year is said while it is another one.
const LATER: i64 = 2_000_016_000_000;

fn set_time(model: &Model, next: NextStart, not_started: Option<NotStarted>) -> WorkflowEvent {
    WorkflowEvent::SetTimes {
        rows: [(model.id(), SetTimeRow { next, not_started })].into(),
    }
}

fn skipped() -> NotStarted {
    NotStarted {
        due_at: Timestamp(LATER - 86_400_000),
        why: WhyNotStarted::StillGoing,
    }
}

#[gpui_kit::test]
fn a_workflow_with_a_set_time_says_when_it_starts_next(cx: &mut TestAppContext) {
    const NEXT: &str = "Next: Wednesday 18 May 2033 at 8:00.";
    const SKIPPED: &str = "Did not start on Tuesday 17 May 2033 at 8:00";
    let desk = desk(cx, WIDE, ThemeMode::Dark);
    let mut model = Model::new(
        "w1",
        "Morning summary",
        &[
            add(0, wait("pause")),
            Edit::SetWhen {
                when: When::AtATime {
                    cadence: StartTime::Weekdays { hour: 8, minute: 0 },
                },
            },
        ],
    );
    model.turned_on();
    let at = NextStart::At(Timestamp(LATER));
    desk.list(cx, vec![model.row()]);
    desk.with(cx, |window, _| {
        assert!(!label(window, ("workflows-row", 0usize)).contains("Next"));
    });
    hear(&desk, cx, set_time(&model, at, Some(skipped())));
    desk.with(cx, |window, _| {
        assert_eq!(
            label(window, ("workflows-row-when", 0usize)),
            "Every weekday at 8:00"
        );
        assert_eq!(label(window, ("workflows-row-result", 0usize)), SKIPPED);
        // The row says it all by its one name.
        let name = label(window, ("workflows-row", 0usize));
        assert!(name.contains(NEXT) && name.contains(SKIPPED), "{name}");
    });

    // Held back for a moment, it says so and names no time that has passed.
    let now = cx.update(|cx| desk.shell.read(cx).workspace().now());
    let due = NextStart::Due(now);
    hear(&desk, cx, set_time(&model, due, None));
    desk.with(cx, |window, _| {
        let name = label(window, ("workflows-row", 0usize));
        assert!(
            name.contains(" Due at ") && name.contains(". Starts in a moment."),
            "{name}"
        );
        assert!(!there(window, ("workflows-row-result", 0usize)));
    });

    // Nothing starts while everything is stopped, so no time is named.
    hear(&desk, cx, standing(Some(stopped())));
    desk.with(cx, |window, _| {
        let name = label(window, ("workflows-row", 0usize));
        assert!(!name.contains("Due at") && !name.contains("Next"), "{name}");
    });
    hear(&desk, cx, standing(None));

    // The line under the name of an open workflow says it too.
    desk.with(cx, |window, cx| {
        window.click(("workflows-row", 0usize), cx);
    });
    desk.tell(cx, model.opened());
    let status = |desk: &Desk, cx: &mut TestAppContext| {
        desk.with(cx, |window, _| label(window, "workflow-status"))
    };
    let said = status(&desk, cx);
    assert!(
        said.starts_with("Due at ") && said.ends_with(". Starts in a moment"),
        "{said}"
    );
    hear(&desk, cx, set_time(&model, at, None));
    assert_eq!(status(&desk, cx), NEXT.trim_end_matches('.'));
    // With every start stopped no time is named, and it is said why.
    hear(&desk, cx, standing(Some(stopped())));
    assert_eq!(status(&desk, cx), "Ready");
    desk.with(cx, |window, _| {
        assert!(there(window, "workflow-everything-stopped"));
    });
}

#[gpui_kit::test]
fn a_run_that_started_late_says_when_it_was_due(cx: &mut TestAppContext) {
    let desk = desk(cx, WIDE, ThemeMode::Light);
    let model = morning();
    desk.open(cx, &model);
    past_runs(&desk, cx);
    let late = |run, by_ms| RunRow {
        started_by: Some(StartedBy::AtATime {
            due_at: Timestamp(DAY),
        }),
        ..ended(run, DAY + by_ms)
    };
    let runs = vec![late("r2", 12 * 3_600_000), late("r1", 2 * 60_000)];
    hear(&desk, cx, list(&model, runs, 0, Vec::new()));
    desk.with(cx, |window, _| {
        assert_eq!(
            label(window, ("workflow-run-row", 0usize)),
            "Finished. Started by itself at 20:00. It was due at 8:00. Most likely Sovra was \
             closed or the computer was asleep then. 14 September 2020, 20:00, 3 seconds. Show \
             this run on the board"
        );
        // Two minutes late has no known reason, and both times still agree with the clock.
        assert_eq!(
            label(window, ("workflow-run-row", 1usize)),
            "Finished. Started by itself at 8:02. It was due at 8:00. 14 September 2020, 8:02, \
             3 seconds. Show this run on the board"
        );
    });
}

#[gpui_kit::test]
fn when_a_workflow_starts_next_fits_every_size_in_both_themes(cx: &mut TestAppContext) {
    for size in SIZES {
        for mode in MODES {
            let where_ = format!("{size:?} {mode:?}");
            let desk = desk(cx, size, mode);
            let mut model = Model::new(
                "w1",
                "Morning summary",
                &[
                    add(0, wait("pause")),
                    Edit::SetWhen {
                        when: When::AtATime {
                            cadence: StartTime::Weekdays { hour: 8, minute: 0 },
                        },
                    },
                ],
            );
            model.turned_on();
            desk.list(cx, vec![model.row()]);
            let next = NextStart::At(Timestamp(LATER));
            hear(&desk, cx, set_time(&model, next, Some(skipped())));
            let lines = ["workflows-row-when", "workflows-row-result"];
            for line in lines {
                desk.with(cx, |window, cx| {
                    reveal(window, "sovra-workflows-view", (line, 0usize), cx);
                    let part = window.find((line, 0usize)).bounds();
                    let row = window.find(("workflows-row", 0usize)).bounds();
                    assert!(
                        part.size.width > px(0.)
                            && part.left() >= row.left()
                            && part.right() <= row.right() + px(1.)
                            && part.bottom() <= row.bottom() + px(1.),
                        "{line} leaves its row at {where_}: {part:?} in {row:?}"
                    );
                });
            }
            desk.with(cx, |window, cx| {
                let row = ("workflows-row", 0usize);
                reveal(window, "sovra-workflows-view", row, cx);
                window.click(row, cx);
            });
            desk.tell(cx, model.opened());
            desk.with(cx, |window, _| {
                check_fits(
                    window,
                    &["workflow-name", "workflow-status", "workflow-actions"],
                    &where_,
                );
                assert!(
                    label(window, "workflow-status").starts_with("Next: "),
                    "{where_}"
                );
                window.remove_window();
            });
            cx.update(|cx| design::set_interface_scale(InterfaceScale::default(), cx));
        }
    }
}

/// Where a part of the page is.
fn place(desk: &Desk, cx: &mut TestAppContext, id: &'static str) -> Bounds<Pixels> {
    desk.with(cx, |window, _| window.find(id).bounds())
}

fn click_on_page(desk: &Desk, cx: &mut TestAppContext, id: &'static str) {
    desk.with(cx, |window, cx| {
        reveal(window, "sovra-workflows-view", id, cx);
        window.click(id, cx);
    });
}

#[gpui_kit::test]
fn the_list_of_runs_fits_every_size_in_both_themes(cx: &mut TestAppContext) {
    for size in SIZES {
        for mode in MODES {
            let where_ = format!("{size:?} {mode:?}");
            let desk = desk(cx, size, mode);
            let model = morning();
            open(&desk, cx, &model);
            hear(&desk, cx, standing(Some(stopped())));
            hear(
                &desk,
                cx,
                list(
                    &model,
                    vec![
                        RunRow {
                            trial: true,
                            waiting_its_turn: true,
                            ..row("b", DAY)
                        },
                        ended("a", DAY - 1),
                    ],
                    7,
                    vec![NotRunRow {
                        at: Timestamp(DAY),
                        why: "Sovra was closed at that time, and the next one is tomorrow."
                            .to_owned(),
                    }],
                ),
            );
            past_runs(&desk, cx);
            desk.with(cx, |window, cx| {
                check_fits(window, &["workflow-actions", "workflow-sheet"], &where_);
                assert_eq!(
                    window.find("workflow-runs").role(),
                    Some(Role::Group),
                    "{where_}"
                );
                reveal(window, "workflow-pane", "workflow-runs-more", cx);
                let more = window.find("workflow-runs-more").bounds();
                let pane = window.find("workflow-pane").bounds();
                assert!(
                    more.bottom() <= pane.bottom() + px(1.),
                    "{where_}: {more:?} in {pane:?}"
                );
                window.remove_window();
            });
            cx.update(|cx| design::set_interface_scale(InterfaceScale::default(), cx));
        }
    }
}
