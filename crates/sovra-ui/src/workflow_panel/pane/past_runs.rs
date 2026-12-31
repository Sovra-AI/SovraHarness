//! **Past runs**, behind **⋯**: every run and every test run of the workflow,
//! the newest first, and the starts that did not happen with the reason.
//!
//! The list is `sovra_core::workflow_runs::RunsState::listed`. It comes a page
//! at a time, and says how many older ones there are. A run that is pressed is
//! shown on the board as it was (`run_view.rs`).

use gpui_kit::assets::IconName;
use gpui_kit::component::{Disableable as _, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, Context, InteractiveElement as _, IntoElement as _, ParentElement as _, Role,
    SharedString, StatefulInteractiveElement as _, Styled as _, TestSupportExt as _,
};
use sovra_core::workflow_runs::{NotRunRow, RunRow, STARTING_UP, WorkflowCommand, WorkflowRuns};
use sovra_core::workflows::RunCursor;
use sovra_core::{LocalZone, Timestamp};

use super::running::{Shown, When};
use super::sheets::{parted, sheet_line, sheet_row};
use super::status::{Ended, Mark};
use super::{Sheet, WorkflowPane};
use crate::design::{self, TextRole};
use crate::shell::wall_time;
use crate::workflow_panel::look::{self, Meaning};
use crate::workflow_panel::parts::{self, Sign, Tone};
use crate::workflow_panel::words::{self, visible};

/// The marks of a run in a list, in words: that it is a try first, then where
/// it is while it is going.
fn marks(row: &RunRow) -> Vec<&'static str> {
    let mut marks = Vec::new();
    if row.trial {
        marks.push("Test run");
    }
    if row.needs_you {
        marks.push("Needs you");
    } else if row.waiting_its_turn {
        marks.push("Waiting its turn");
    } else if row.in_progress {
        marks.push("Running");
    }
    marks
}

/// What a row says first: that it is a test run or still going, or what became
/// of it.
fn title(row: &RunRow) -> String {
    let marks = marks(row);
    if marks.is_empty() {
        visible(&Ended::of(&row.status).what).into_owned()
    } else {
        marks.join(" · ")
    }
}

/// What it says under that: the reason when it did not finish, that it started
/// by itself, when, and how long it took.
fn about(row: &RunRow, zone: &LocalZone, now: Timestamp) -> String {
    let mut said: Vec<String> = Vec::new();
    if row.trial && !row.in_progress {
        said.push(row.status.clone());
    } else if !row.in_progress {
        said.extend(Ended::of(&row.status).why);
    }
    said.extend(
        row.started_by
            .as_ref()
            .and_then(|by| words::started_words(by, row.started_at, zone)),
    );
    said.extend(
        row.started_at
            .map(|started| words::ran_words(started, row.ended_at, zone, now)),
    );
    let said: Vec<&str> = said.iter().map(|one| one.trim_end_matches('.')).collect();
    visible(&said.join(". ")).into_owned()
}

/// The sign in front of a run: how it stands, or how it ended.
fn sign(row: &RunRow) -> (IconName, Meaning) {
    if row.needs_you {
        return (IconName::Hand, Meaning::You);
    }
    if row.waiting_its_turn {
        return (IconName::Clock, Meaning::Quiet);
    }
    if row.in_progress {
        return (IconName::LoaderCircle, Meaning::Active);
    }
    if row.trial {
        return (IconName::FlaskConical, Meaning::Quiet);
    }
    match Ended::of(&row.status).mark {
        Mark::Good => (IconName::Check, Meaning::Good),
        Mark::Bad => (IconName::X, Meaning::Bad),
        Mark::Nothing | Mark::Busy | Mark::You | Mark::Clock => {
            (IconName::CircleStop, Meaning::Quiet)
        }
    }
}

fn older_words(older: u64, all_kept: bool) -> String {
    let runs = if older == 1 { "run" } else { "runs" };
    if all_kept {
        format!("and {older} older {runs}, which are not shown here")
    } else {
        format!("and {older} older {runs}")
    }
}

impl WorkflowPane {
    /// The runs of this pane's workflow, once they are here.
    pub(super) fn listed_runs<'a>(&self, cx: &'a gpui_kit::App) -> Option<&'a WorkflowRuns> {
        self.runs(cx)?
            .listed
            .as_deref()
            .filter(|listed| Some(&listed.workflow) == self.wanted.as_ref())
    }

    pub(super) fn open_past_runs(&mut self, cx: &mut Context<Self>) {
        // It was refused while Sovra was starting up.
        if self.running.is_unlisted() {
            self.list_runs(cx);
        }
        self.open_sheet(Sheet::PastRuns, cx);
    }

    /// Shows a run from the list on the board, as it was.
    fn open_past_run(&mut self, run: Shown, cx: &mut Context<Self>) {
        self.running.stay();
        // Also when it is on the board already.
        self.close_sheet(cx);
        if self.running.shown.as_ref() != Some(&run) {
            self.show_run(run, cx);
        }
        cx.notify();
    }

    fn older_runs(&mut self, after: RunCursor, cx: &mut Context<Self>) {
        let Some(workflow) = self.wanted.clone() else {
            return;
        };
        self.running.ask_for_older(after.clone());
        if !Self::send_run(WorkflowCommand::MoreRuns { workflow, after }, cx) {
            self.running.older_not_read(super::NOT_READY);
        }
    }

    pub(super) fn past_runs(&self, cx: &Context<Self>) -> AnyElement {
        let tab = v_flex()
            .id("workflow-runs")
            .test_support()
            .role(Role::Group)
            .aria_label("Runs of this workflow, newest first")
            .w_full()
            .min_w_0();
        let quiet =
            |id: &'static str, words: String| parts::said(id, words, Role::Status, Tone::Quiet, cx);
        let Some(listed) = self.listed_runs(cx) else {
            return tab
                .child(quiet(
                    "workflow-runs-loading",
                    if self.running.is_unlisted() {
                        STARTING_UP.to_owned()
                    } else {
                        "Looking for its runs…".to_owned()
                    },
                ))
                .into_any_element();
        };
        let shown = self.running.shown.as_ref().map(|shown| &shown.run);
        tab.children(
            listed
                .runs
                .is_empty()
                .then(|| quiet("workflow-runs-none", "It has not run yet.".to_owned())),
        )
        .children(
            listed
                .runs
                .iter()
                .enumerate()
                .map(|(at, row)| self.run_row(at, row, shown == Some(&row.run), cx)),
        )
        .children(self.older(listed, cx))
        .children(Self::not_run(&listed.not_run, &self.zone, cx))
        .into_any_element()
    }

    /// One run: how it stands or ended in a few words, and under that why, when
    /// and for how long. The whole row opens it.
    fn run_row(&self, at: usize, row: &RunRow, shown: bool, cx: &Context<Self>) -> AnyElement {
        let title = title(row);
        let about = about(row, &self.zone, wall_time());
        let name = format!(
            "{title}. {about}. {}",
            if shown {
                "This one is on the board"
            } else {
                "Show this run on the board"
            }
        );
        let run = Shown {
            run: row.run.clone(),
            trial: row.trial,
            when: if row.in_progress {
                When::Now
            } else {
                When::Before
            },
        };
        let (icon, meaning) = sign(row);
        let opens =
            sheet_row(("workflow-run-row", at), cx)
                .accessibility_label(SharedString::from(name))
                .child(
                    sheet_line(
                        look::round_sign(icon, meaning, cx),
                        SharedString::from(title),
                        SharedString::from(about),
                        cx,
                    )
                    .children(shown.then(|| {
                        parts::tag(("workflow-run-row-shown", at), "On the board", true, cx)
                    })),
                )
                .on_click(cx.listener(move |pane, _, _, cx| pane.open_past_run(run.clone(), cx)))
                .map(design::in_sight);
        parted(at > 0, cx).child(opens).into_any_element()
    }

    /// "and 240 older runs", with the way to the next of them.
    fn older(&self, listed: &WorkflowRuns, cx: &Context<Self>) -> Option<AnyElement> {
        if listed.older == 0 {
            return None;
        }
        let t = design::tokens(cx);
        let cursor = listed.cursor();
        let asked = self.running.older_asked(cursor.as_ref());
        Some(
            v_flex()
                .w_full()
                .min_w_0()
                .items_start()
                .pt(t.space.medium)
                .gap(t.space.small)
                .child(parts::words(
                    "workflow-runs-older",
                    older_words(listed.older, cursor.is_none()),
                    Role::Note,
                    TextRole::Body,
                    Tone::Quiet,
                    cx,
                ))
                .children(self.running.older_problem().map(|why| {
                    parts::said(
                        "workflow-runs-older-problem",
                        why.to_owned(),
                        Role::Alert,
                        Tone::Plain,
                        cx,
                    )
                }))
                .children(cursor.map(|after| {
                    design::calm_button(
                        "workflow-runs-more",
                        if asked {
                            "Looking…"
                        } else {
                            "Show older runs"
                        },
                        cx,
                    )
                    .disabled(asked)
                    .on_click(cx.listener(move |pane, _, _, cx| pane.older_runs(after.clone(), cx)))
                    .map(design::in_sight)
                }))
                .into_any_element(),
        )
    }

    /// Starts that did not happen, and why.
    fn not_run(not_run: &[NotRunRow], zone: &LocalZone, cx: &Context<Self>) -> Vec<AnyElement> {
        if not_run.is_empty() {
            return Vec::new();
        }
        let mut lines = vec![
            parts::heading("workflow-not-run-title", "Starts that did not happen", cx)
                .pt(design::tokens(cx).space.large)
                .into_any_element(),
            // A press is not kept on the disk, unlike a set time and the runs
            // above. A list without it after a restart would say that all went
            // well.
            parts::words(
                "workflow-not-run-kept",
                "A set time stays in this list. A start you pressed is listed until Sovra is \
                 closed.",
                Role::Note,
                TextRole::Detail,
                Tone::Quiet,
                cx,
            )
            .pb(design::tokens(cx).space.small)
            .into_any_element(),
        ];
        lines.extend(not_run.iter().enumerate().map(|(at, one)| {
            parts::signed(
                ("workflow-not-run", at),
                Sign::WorthKnowing,
                format!(
                    "{}. {}",
                    words::when_words(zone, one.at, wall_time()),
                    one.why
                ),
                cx,
            )
            .into_any_element()
        }));
        lines
    }
}

#[cfg(test)]
mod tests {
    use sovra_core::workflows::{Outcome, RunId, StartedBy, StepId};

    use super::*;

    #[test]
    fn a_run_in_a_list_says_what_became_of_it_and_under_that_why_and_when() {
        let zone = LocalZone::utc();
        let now = Timestamp(86_400_000);
        let mut row = RunRow {
            run: RunId::from("r"),
            status: Outcome::Done.words(),
            started_by: Some(StartedBy::AtATime {
                due_at: Timestamp(0),
                held: None,
            }),
            started_at: Some(Timestamp(0)),
            ended_at: Some(Timestamp(65_000)),
            in_progress: false,
            trial: false,
            waiting_its_turn: false,
            needs_you: false,
        };
        assert_eq!(title(&row), "Finished");
        assert_eq!(
            about(&row, &zone, now),
            "Started by itself. Yesterday, 0:00, 1 minute and 5 seconds"
        );
        row.status = Outcome::Failed {
            step: StepId::from("find"),
            reason: "Notion did not answer.".to_owned(),
        }
        .words();
        row.started_by = None;
        assert_eq!(title(&row), "Did not finish");
        assert_eq!(
            about(&row, &zone, now),
            "Notion did not answer. Yesterday, 0:00, 1 minute and 5 seconds"
        );
        (row.trial, row.in_progress, row.needs_you) = (true, true, true);
        assert_eq!(title(&row), "Test run · Needs you");
        (row.needs_you, row.waiting_its_turn) = (false, true);
        assert_eq!(title(&row), "Test run · Waiting its turn");
    }

    #[test]
    fn older_runs_are_counted_and_said_to_be_out_of_reach_when_they_are() {
        assert_eq!(older_words(1, false), "and 1 older run");
        assert_eq!(older_words(240, false), "and 240 older runs");
        assert_eq!(
            older_words(240, true),
            "and 240 older runs, which are not shown here"
        );
    }
}
