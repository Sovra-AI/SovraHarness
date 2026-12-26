//! The one line a chat holds about a workflow whose name was sent in it: that
//! it was started, that it needs the person, how it ended, or why nothing was
//! started.
//!
//! The line is written once, by the workflow, and changes in place. What it
//! has to keep for that is saved with it ([`RunByName`]), so after a restart
//! it is the same line that goes on changing.

use serde::{Deserialize, Serialize};

use super::workflow_chat_line;
use crate::workflow_runs::RunRow;
use crate::workflows::{RunId, WorkflowId, in_quotes};
use crate::{AgUiWidget, ChatMessage, Timestamp};

/// What the line about a workflow whose name was sent keeps beside its words.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunByName {
    pub workflow: WorkflowId,
    /// What the workflow was called when its name was sent.
    pub title: String,
    /// The run that came of it, which the line leads to. `None` when nothing
    /// was started, or when Sovra no longer has the run.
    pub run: Option<RunId>,
    /// The line says how it ended, and does not change any more.
    pub over: bool,
}

impl RunByName {
    /// What `line` keeps about a run, when it is a line about one.
    pub fn of(line: &ChatMessage) -> Option<&Self> {
        line.widgets.iter().find_map(|widget| {
            if let AgUiWidget::WorkflowRun(run) = widget {
                Some(run)
            } else {
                None
            }
        })
    }

    /// The same, to be changed.
    pub(crate) fn of_mut(line: &mut ChatMessage) -> Option<&mut Self> {
        line.widgets.iter_mut().find_map(|widget| {
            if let AgUiWidget::WorkflowRun(run) = widget {
                Some(run)
            } else {
                None
            }
        })
    }

    /// That its run has begun, while no more is known of it.
    pub(crate) fn has_started(&self) -> String {
        format!("Started {}.", in_quotes(&self.title))
    }

    /// That its run waits, and what for.
    pub(crate) fn has_to_wait(&self, status: &str) -> String {
        format!("{} has not started yet. {status}", in_quotes(&self.title))
    }

    /// That nothing was started, and why.
    pub(crate) fn not_started(&self, why: &str) -> String {
        format!("{} was not started. {why}", in_quotes(&self.title))
    }

    /// Where the run stands, as `row` has it.
    pub(crate) fn stands(&self, row: &RunRow) -> String {
        let status = &row.status;
        if row.waiting_its_turn {
            self.has_to_wait(status)
        } else if row.needs_you && !status.starts_with(NEEDS_YOU) {
            format!("{} {NEEDS_YOU}. {status}", self.has_started())
        } else {
            format!("{} {status}", self.has_started())
        }
    }

    /// That Sovra no longer has the run.
    pub(crate) fn gone(&self) -> String {
        format!("{} Sovra no longer has this run.", self.has_started())
    }
}

/// How a run's own sentence begins when a step of it needs the person.
const NEEDS_YOU: &str = "Needs you";

/// The line about what came of `press`, a workflow's name sent in a chat.
///
/// Its id is made of the press, so the same press has one line, however often
/// it is answered.
pub(crate) fn line_of_a_press(
    press: &str,
    run: RunByName,
    text: String,
    at: Timestamp,
) -> ChatMessage {
    let mut line = workflow_chat_line(&run.workflow, format!("workflow-press:{press}"), text, at);
    line.widgets = vec![AgUiWidget::WorkflowRun(run)];
    line
}
