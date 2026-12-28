//! **Past runs**, behind **⋯**: every run and every test run of the workflow,
//! the newest first, and the starts that did not happen with the reason.
//!
//! The list is `sovra_core::workflow_runs::RunsState::listed`. It comes a page
//! at a time, and says how many older ones there are. A run that is pressed is
//! shown on the board as it was (`run_view.rs`).

use gpui_kit::component::{ActiveTheme as _, Disableable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, Context, InteractiveElement as _, IntoElement as _, ParentElement as _, Role,
    SharedString, StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, div,
};
use sovra_core::LocalZone;
use sovra_core::workflow_runs::{NotRunRow, RunRow, STARTING_UP, WorkflowCommand, WorkflowRuns};
use sovra_core::workflows::RunCursor;

use super::running::{Shown, When};
use super::{Sheet, WorkflowPane};
use crate::design::{self, SovraStyled as _, Surface, TextRole};
use crate::workflow_panel::parts::{self, Sign, Tone};
use crate::workflow_panel::words;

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

/// Who or what started a run, when, and how long it took.
fn about(row: &RunRow, zone: &LocalZone) -> String {
    words::run_words(row.started_by.as_ref(), row.started_at, row.ended_at, zone)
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
        let t = design::tokens(cx);
        let tab = v_flex()
            .id("workflow-runs")
            .test_support()
            .role(Role::Group)
            .aria_label("Runs of this workflow, newest first")
            .w_full()
            .min_w_0()
            .gap(t.space.small);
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

    /// One run: how it stands or ended in a sentence, and under that who
    /// started it, when, and how long it took. The whole row opens it.
    fn run_row(&self, at: usize, row: &RunRow, shown: bool, cx: &Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        let marks = marks(row);
        let about = about(row, &self.zone);
        let status = parts::shown(row.status.clone());
        let mut name = String::new();
        for mark in &marks {
            name.push_str(mark);
            name.push_str(". ");
        }
        name.push_str(&status);
        name.push(' ');
        name.push_str(&about);
        name.push_str(if shown {
            " This one is on the board"
        } else {
            " Show this run on the board"
        });
        let opens = Shown {
            run: row.run.clone(),
            trial: row.trial,
            when: if row.in_progress {
                When::Now
            } else {
                When::Before
            },
        };
        design::button(("workflow-run-row", at), "", cx)
            .w_full()
            .h_auto()
            .p(t.space.small)
            .items_start()
            .justify_start()
            .whitespace_normal()
            .accessibility_label(SharedString::from(name))
            .sovra_surface(
                if shown {
                    Surface::NavActive
                } else {
                    Surface::Matte
                },
                cx,
            )
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .items_start()
                    .gap(t.space.hair)
                    .child(
                        h_flex()
                            .w_full()
                            .min_w_0()
                            .flex_wrap()
                            .items_center()
                            .gap(t.space.compact)
                            .children(marks.into_iter().enumerate().map(|(n, mark)| {
                                parts::tag(
                                    SharedString::from(format!("workflow-run-row-{at}-mark-{n}")),
                                    mark,
                                    true,
                                    cx,
                                )
                            }))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_left()
                                    .whitespace_normal()
                                    .sovra_text(TextRole::Body, cx)
                                    .child(status),
                            ),
                    )
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .text_left()
                            .whitespace_normal()
                            .sovra_text(TextRole::Caption, cx)
                            .text_color(cx.theme().muted_foreground)
                            .child(parts::shown(about)),
                    ),
            )
            .on_click(cx.listener(move |pane, _, _, cx| pane.open_past_run(opens.clone(), cx)))
            .map(design::in_sight)
            .into_any_element()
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
                .gap(t.space.compact)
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
                    design::button(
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
                .into_any_element(),
            // A press is not kept on the disk, unlike a set time and the runs
            // above. A list without it after a restart would say that all went
            // well.
            parts::words(
                "workflow-not-run-kept",
                "A set time stays in this list. A start you pressed is listed until Sovra is \
                 closed.",
                Role::Note,
                TextRole::Caption,
                Tone::Quiet,
                cx,
            )
            .into_any_element(),
        ];
        lines.extend(not_run.iter().enumerate().map(|(at, one)| {
            parts::signed(
                ("workflow-not-run", at),
                Sign::WorthKnowing,
                format!("{}. {}", words::when_words(zone, one.at), one.why),
                cx,
            )
            .into_any_element()
        }));
        lines
    }
}

#[cfg(test)]
mod tests {
    use sovra_core::Timestamp;
    use sovra_core::workflows::{RunId, StartedBy};

    use super::*;

    #[test]
    fn a_run_in_a_list_says_what_it_is_who_started_it_and_how_long_it_took() {
        let mut row = RunRow {
            run: RunId::from("r"),
            status: "It ran to its end.".to_owned(),
            started_by: Some(StartedBy::AtATime {
                due_at: Timestamp(0),
            }),
            started_at: Some(Timestamp(0)),
            ended_at: Some(Timestamp(65_000)),
            in_progress: false,
            trial: false,
            waiting_its_turn: false,
            needs_you: false,
        };
        assert_eq!(marks(&row), [""; 0]);
        assert_eq!(
            about(&row, &LocalZone::utc()),
            "Started by itself at 0:00. 1 January 1970 · 0:00. It took 1 minute and 5 seconds."
        );
        (row.trial, row.in_progress, row.needs_you) = (true, true, true);
        assert_eq!(marks(&row), ["Test run", "Needs you"]);
        (row.needs_you, row.waiting_its_turn) = (false, true);
        assert_eq!(marks(&row), ["Test run", "Waiting its turn"]);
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
