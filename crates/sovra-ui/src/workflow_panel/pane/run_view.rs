//! What the board shows: the workflow as it is now, the same with a change
//! that waits for an answer, or an older run on the workflow it was made from.
//!
//! A run that is going, or has just ended, is shown on the cards of the
//! workflow as it is now, which can go on being changed: the run keeps the
//! version it was started with. Only an older run that the person opened, and
//! a change they have not answered, take the board's place, and the line under
//! the workflow's name says which.

use std::collections::HashMap;
use std::rc::Rc;

use gpui_kit::{App, Context};
use sovra_core::workflow_desk::{ProposalId, WorkflowView};
use sovra_core::workflow_runs::{MadeFrom, RunsState};
use sovra_core::workflows::{Definition, Report, RunId, Step, StepId};

use super::WorkflowPane;
use super::running::{Shown, When};
use crate::workflow_panel::board::{Changes, Fresh, RunOnBoard, lay_out};

/// What the board shows.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) enum Drawn {
    /// The workflow as it is now, to be worked on.
    #[default]
    Working,
    /// How it would be with this change, until the person answers.
    Suggested(ProposalId),
    /// The workflow an older run was made from.
    Past { run: RunId },
}

impl Drawn {
    pub(super) const fn is_working(&self) -> bool {
        matches!(self, Self::Working)
    }
}

/// Whether the two say the same, whatever is on the paths of an If.
fn same_card(one: &Step, other: &Step) -> bool {
    match (one, other) {
        (Step::If(one), Step::If(other)) => one.left == other.left && one.test == other.test,
        (one, other) => one == other,
    }
}

/// The steps of `now` that `before` does not have, or has in other words.
pub(super) fn what_is_new(before: &Definition, now: &Definition) -> HashMap<StepId, Fresh> {
    let mut new = HashMap::new();
    for row in now.outline() {
        let id = row.step.id();
        let changed = before.find(id).is_some_and(|was| {
            !same_card(was, row.step)
                || before.editor.labels.get(id) != now.editor.labels.get(id)
                || before.editor.notes.get(id) != now.editor.notes.get(id)
        });
        if before.find(id).is_none() {
            new.insert(id.clone(), Fresh::New);
        } else if changed {
            new.insert(id.clone(), Fresh::Changed);
        }
    }
    new
}

impl WorkflowPane {
    /// Whether an older run is on the board, in place of the workflow as it is.
    pub(super) const fn looking_at_the_past(&self) -> bool {
        matches!(
            &self.running.shown,
            Some(Shown {
                when: When::Before,
                ..
            })
        )
    }

    /// The apps a test run of the workflow on screen really looks in.
    pub(super) fn run_looks_in(&self, runs: &RunsState) -> Vec<String> {
        runs.made_from()
            .and_then(MadeFrom::definition)
            .map(|definition| self.apps.a_try_looks_in(definition))
            .unwrap_or_default()
    }

    /// Shows the run that is looked at: what each step did, on its card.
    /// Nothing changes while the run has not arrived.
    pub(super) fn draw_run(&mut self, runs: &RunsState, cx: &mut Context<Self>) {
        let Some(watched) = self.shown_in(runs) else {
            return;
        };
        if let Some(shown) = &mut self.running.shown
            && shown.when == When::ToBeSeen
        {
            shown.when = if watched.in_progress {
                When::Now
            } else {
                When::Before
            };
        }
        let made_from = runs.made_from().and_then(MadeFrom::definition);
        let in_apps = made_from.map(|definition| self.apps.of_steps(definition));
        let on_board = RunOnBoard::new(
            &watched.steps,
            self.zone.clone(),
            Rc::new(in_apps.unwrap_or_default()),
            watched.trial,
        );
        let run = watched.run.clone();
        if self.looking_at_the_past() {
            let there = matches!(&self.drawn, Drawn::Past { run: on } if *on == run);
            if !there {
                // Sovra may no longer have the workflow this run was made from.
                // There is nothing to show its steps on then, and it is said.
                let Some(definition) = made_from else {
                    return;
                };
                // What the checker finds is about working on it.
                let board = lay_out(
                    definition,
                    self.apps.actions(),
                    &Report::default(),
                    &self.zone,
                );
                self.board.update(cx, |view, cx| {
                    view.set_changes(Changes::Shown, cx);
                    view.set_fresh(HashMap::new(), cx);
                    view.set_board(board, cx);
                });
                self.drawn = Drawn::Past { run };
            }
        }
        self.board
            .update(cx, |board, cx| board.set_run(Some(on_board), cx));
    }

    /// What the board should show of the workflow as it is now. A change that
    /// waits is shown on it, but never over a card that is open.
    fn to_draw(&self, view: &WorkflowView, cx: &App) -> Drawn {
        match view.proposals.first() {
            Some(waits) if self.editor.read(cx).subject().is_none() => Drawn::Suggested(waits.id),
            Some(_) | None => Drawn::Working,
        }
    }

    /// Brings the board in line with what is looked at now, however that came
    /// about. Called as the pane is drawn.
    pub(super) fn settle_drawing(&mut self, cx: &mut Context<Self>) {
        if self.looking_at_the_past() {
            return;
        }
        if self.running.shown.is_none() {
            self.board.update(cx, |board, cx| board.set_run(None, cx));
        }
        let Some(view) = self.open_view(cx) else {
            return;
        };
        if self.drawn != self.to_draw(view, cx) {
            let view = view.clone();
            self.draw_working(&view, cx);
        }
        if self.drawn.is_working() {
            let fresh = self.fresh.clone();
            self.board
                .update(cx, |board, cx| board.set_fresh(fresh, cx));
        }
    }

    /// Draws the workflow as it is now, or with the change that waits.
    pub(super) fn draw_working(&mut self, view: &WorkflowView, cx: &mut Context<Self>) {
        self.drawn = self.to_draw(view, cx);
        let waits = view.proposals.first();
        let asked_before = self.suggested.map(|(id, _)| id);
        self.suggested = waits.map(|waits| (waits.id, view.hash));
        if let (Drawn::Suggested(_), Some(waits)) = (&self.drawn, waits) {
            let fresh = what_is_new(&view.definition, &waits.would_be);
            let board = lay_out(
                &waits.would_be,
                self.apps.actions(),
                &Report::default(),
                &self.zone,
            );
            // Nobody can say whether to keep what they do not see. Once, so
            // that a person who looks round the rest is not pulled back.
            let first = (asked_before != Some(waits.id))
                .then(|| {
                    let steps = waits.would_be.outline();
                    let mut ids = steps.iter().map(|row| row.step.id());
                    ids.find(|id| fresh.contains_key(*id)).cloned()
                })
                .flatten();
            self.board.update(cx, |view, cx| {
                view.set_changes(Changes::Shown, cx);
                view.set_board(board, cx);
                view.set_fresh(fresh, cx);
                if let Some(first) = first {
                    view.show_step(&first, cx);
                }
            });
            return;
        }
        self.lay_out(&view.definition, &view.report, cx);
    }

    /// Puts `definition` on the board, to be worked on.
    pub(super) fn lay_out(
        &mut self,
        definition: &Definition,
        report: &Report,
        cx: &mut Context<Self>,
    ) {
        let board = lay_out(definition, self.apps.actions(), report, &self.zone);
        let fresh = self.fresh.clone();
        self.board.update(cx, |view, cx| {
            view.set_changes(Changes::Allowed, cx);
            view.set_board(board, cx);
            view.set_fresh(fresh, cx);
        });
    }

    /// The next change clears the marks of a run that is over: the workflow is
    /// not the one that ran any more. A run that goes keeps them.
    pub(super) fn leave_ended_run(&mut self, cx: &mut Context<Self>) {
        let over = self
            .runs(cx)
            .and_then(|runs| self.shown_in(runs))
            .is_some_and(|run| !run.in_progress);
        if over && !self.looking_at_the_past() {
            self.let_go_of_the_run(cx);
        }
    }
}

#[cfg(test)]
mod tests {
    use sovra_core::workflows::{WaitFor, WaitStep, WorkflowId, two_paths};

    use super::*;

    fn wait(id: &str, minutes: u64) -> Step {
        Step::Wait(WaitStep {
            id: StepId::from(id),
            wait: WaitFor::Duration {
                ms: minutes * 60_000,
            },
        })
    }

    #[test]
    fn a_step_on_a_path_is_new_and_the_card_with_the_paths_is_not_changed() {
        let mut before = Definition::draft(WorkflowId::from("w"), "Mine");
        before.steps = vec![
            wait("a", 1),
            Step::If(two_paths(&StepId::from("a"), StepId::from("b"))),
        ];
        let mut now = before.clone();
        let Step::If(fork) = &mut now.steps[1] else {
            unreachable!("it was made as an If");
        };
        fork.then.push(wait("c", 2));
        now.steps[0] = wait("a", 5);
        let new = what_is_new(&before, &now);
        assert_eq!(new.get(&StepId::from("a")), Some(&Fresh::Changed));
        assert_eq!(new.get(&StepId::from("c")), Some(&Fresh::New));
        assert_eq!(new.len(), 2);
        assert!(what_is_new(&now, &now).is_empty());
    }
}
