//! The line in a chat where a workflow's name was sent: who writes it, when it
//! changes, and that it goes to no other chat. What it says is in
//! [`crate::workflow_chat`].

use std::collections::{BTreeMap, BTreeSet};

use super::{ChatMessage, WorkspaceState};
use crate::MessageRole;
use crate::workflow_chat::{RunByName, WorkflowLine, is_workflow_line, line_of_a_press};
use crate::workflow_runs::{RunRow, StartAnswer, WAITING_ITS_TURN, WorkflowEvent};
use crate::workflows::{RunId, WorkflowId};

/// How many names that were sent and not answered yet are remembered. Each is
/// answered within moments; the oldest go first.
const MAX_UNANSWERED: usize = 32;

/// Whose lines are still to be written or may still change.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct WorkflowLines {
    unanswered: Vec<Sent>,
    /// The chat that holds the line about each run that is not over.
    going: BTreeMap<RunId, String>,
    /// Runs in `going` that nobody has asked to be told about yet.
    to_follow: BTreeSet<RunId>,
    /// Chats a line was written or changed in since they were last saved.
    changed: BTreeSet<String>,
}

/// A workflow's name that was sent in a chat.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Sent {
    press: String,
    chat: String,
    workflow: WorkflowId,
    title: String,
}

impl WorkflowLines {
    fn answered(&mut self, press: &str) -> Option<Sent> {
        let at = self
            .unanswered
            .iter()
            .position(|sent| sent.press == press)?;
        Some(self.unanswered.remove(at))
    }

    fn follow(&mut self, run: RunId, chat: &str) {
        self.to_follow.insert(run.clone());
        self.going.insert(run, chat.to_owned());
    }
}

impl WorkspaceState {
    /// A workflow's name was sent in `chat`, and `press` is the press of
    /// **Run** that came of it. What comes of that is said there in one line.
    pub fn workflow_named_in(
        &mut self,
        chat: &str,
        press: String,
        workflow: WorkflowId,
        title: String,
    ) {
        let sent = &mut self.workflow_lines.unanswered;
        if sent.len() >= MAX_UNANSWERED {
            sent.remove(0);
        }
        sent.push(Sent {
            press,
            chat: chat.to_owned(),
            workflow,
            title,
        });
    }

    /// The chats in which a line about a workflow was written or has changed
    /// since this was last asked. Each has to be saved.
    pub fn take_chats_with_workflow_news(&mut self) -> BTreeSet<String> {
        std::mem::take(&mut self.workflow_lines.changed)
    }

    /// The runs a line in some chat is about, that are not over and that this
    /// has not named before: whoever asks has to ask for news of them.
    pub fn take_runs_to_follow(&mut self) -> Vec<RunId> {
        std::mem::take(&mut self.workflow_lines.to_follow)
            .into_iter()
            .collect()
    }

    /// The reply at the end of the open chat, when there is one there. A line
    /// that a workflow wrote is nobody's reply, and nothing is added to it.
    pub fn last_reply(&self) -> Option<&ChatMessage> {
        self.messages.last().filter(|last| is_a_reply(last))
    }

    /// [`Self::last_reply`], to be written on.
    pub(super) fn last_reply_mut(&mut self) -> Option<&mut ChatMessage> {
        self.messages.last_mut().filter(|last| is_a_reply(last))
    }

    /// Says what happened in the chat where a workflow's name was sent.
    pub(super) fn tell_chats_of_workflows(&mut self, event: &WorkflowEvent) {
        match event {
            WorkflowEvent::StartAnswered { press, answer, .. } => {
                if let Some(sent) = self.workflow_lines.answered(press) {
                    self.write_answer(&sent, answer.run(), |run| match answer {
                        StartAnswer::Started { .. } | StartAnswer::AlreadyStarted { .. } => {
                            run.has_started()
                        }
                        StartAnswer::Queued { .. } => run.has_to_wait(WAITING_ITS_TURN),
                        StartAnswer::Skipped | StartAnswer::NotRun { .. } => {
                            run.not_started(&answer.words())
                        }
                    });
                }
            }
            WorkflowEvent::Refused(refusal) => {
                if let Some(press) = &refusal.press
                    && let Some(sent) = self.workflow_lines.answered(press)
                {
                    // One that began and was stopped at once says so itself.
                    self.write_answer(&sent, refusal.run.as_ref(), |run| {
                        if run.run.is_some() {
                            run.has_started()
                        } else {
                            run.not_started(&refusal.reason)
                        }
                    });
                }
            }
            WorkflowEvent::Followed { rows, gone } => {
                for row in rows {
                    self.change_line(&row.run, Some(row));
                }
                for run in gone {
                    self.change_line(run, None);
                }
            }
            WorkflowEvent::TryAnswered { .. }
            | WorkflowEvent::Run { .. }
            | WorkflowEvent::Latest { .. }
            | WorkflowEvent::SetTimes { .. }
            | WorkflowEvent::Runs { .. }
            | WorkflowEvent::MoreRuns { .. }
            | WorkflowEvent::Questions { .. }
            | WorkflowEvent::Standing(_)
            | WorkflowEvent::Stopped { .. }
            | WorkflowEvent::Resumed
            | WorkflowEvent::Answered { .. }
            | WorkflowEvent::FinishedNow { .. }
            | WorkflowEvent::Failed { .. } => {}
        }
    }

    /// Finds the lines in `chats`, just read back, that may still change.
    pub(super) fn find_workflow_lines<'a>(&mut self, chats: impl Iterator<Item = &'a str>) {
        for chat in chats {
            let Some(thread) = self
                .threads
                .iter()
                .find(|thread| thread.id == chat && thread.is_active())
            else {
                continue;
            };
            for line in thread.messages.iter().filter(|line| is_workflow_line(line)) {
                if let Some(RunByName {
                    run: Some(run),
                    over: false,
                    ..
                }) = RunByName::of(line)
                    && !self.workflow_lines.going.contains_key(run)
                {
                    self.workflow_lines.follow(run.clone(), chat);
                }
            }
        }
    }

    /// Writes the one line about `sent` into the chat it was sent in, and
    /// nowhere when that chat is deleted.
    fn write_answer(
        &mut self,
        sent: &Sent,
        run: Option<&RunId>,
        words: impl FnOnce(&RunByName) -> String,
    ) {
        let about = RunByName {
            workflow: sent.workflow.clone(),
            title: sent.title.clone(),
            run: run.cloned(),
            over: run.is_none(),
        };
        let text = words(&about);
        let written = self.in_conversation(&sent.chat, |state| {
            let line = line_of_a_press(&sent.press, about, text, state.observed_at);
            state.put_line(line, None)
        });
        if written == Some(true) {
            self.workflow_lines.changed.insert(sent.chat.clone());
            if let Some(run) = run {
                self.workflow_lines.follow(run.clone(), &sent.chat);
            }
        }
    }

    /// Shows a line a workflow wrote, in the chat it stands in and nowhere when
    /// that chat is not there. It is saved already, so nothing is kept for it.
    pub(super) fn write_workflow_line(&mut self, written: &WorkflowLine) {
        self.in_conversation(&written.chat, |state| {
            state.put_line(written.line.clone(), written.after.as_deref())
        });
    }

    /// Puts a line of a workflow's into the open chat, once: under the line
    /// `after` when that is there, and else at the end. Returns whether it was
    /// put there now.
    fn put_line(&mut self, line: ChatMessage, after: Option<&str>) -> bool {
        if self.messages.iter().any(|message| message.id == line.id) {
            return false;
        }
        let under = after.and_then(|after| self.messages.iter().position(|line| line.id == after));
        // A reply that is being written goes on at the end of the chat.
        let at = if let Some(under) = under {
            under + 1
        } else if self.is_generating && self.last_reply().is_some() {
            self.messages.len() - 1
        } else {
            self.messages.len()
        };
        self.messages.insert(at, line);
        self.sync_active_thread();
        true
    }

    /// Has the line about `run` say how it stands: as `row` has it, or that
    /// the run is not there any more.
    fn change_line(&mut self, run: &RunId, row: Option<&RunRow>) {
        let Some(chat) = self.workflow_lines.going.get(run).cloned() else {
            return;
        };
        let over = row.is_none_or(|row| !row.in_progress);
        let line = self.in_conversation(&chat, |state| {
            let line = state.messages.iter_mut().rev().find(|line| {
                RunByName::of(line).is_some_and(|about| about.run.as_ref() == Some(run))
            })?;
            let about = RunByName::of(line)?;
            let text = row.map_or_else(|| about.gone(), |row| about.stands(row));
            if line.text == text && about.over == over {
                return Some(Line::AsItWas);
            }
            line.text = text;
            if let Some(about) = RunByName::of_mut(line) {
                about.over = over;
                // There is nothing left to lead to.
                about.run = about.run.take().filter(|_| row.is_some());
            }
            state.sync_active_thread();
            Some(Line::Changed)
        });
        let line = line.flatten();
        if over || line.is_none() {
            self.workflow_lines.going.remove(run);
        }
        if line == Some(Line::Changed) {
            self.workflow_lines.changed.insert(chat);
        }
    }
}

/// What came of looking for the line about a run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Line {
    AsItWas,
    Changed,
}

/// Whether `message` is somebody's reply, and no line of a workflow.
pub(super) fn is_a_reply(message: &ChatMessage) -> bool {
    message.role == MessageRole::Assistant && !is_workflow_line(message)
}

#[cfg(test)]
mod tests;
