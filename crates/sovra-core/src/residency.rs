//! Whether Sovra stays when its window closes, and what it says about it.
//!
//! Closing the window ends Sovra unless something is still running for the person.
//! [`Tracker`] folds the events the runtime already sends into a [`Residency`], a
//! handful of counts; every sentence about staying, quitting and what will stop is
//! written from those counts, so the window, the notices and `sovra --status` never
//! disagree. Counts only: an agent's title comes from the person's own request, and
//! these travel over the local channel between two copies of Sovra.
//!
//! Pure: the moment is passed in.

use std::collections::BTreeSet;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::Event;
use crate::code::board::{AgentBoard, AgentState};
use crate::code::goal::GoalStatus;
use crate::code::{CallState, CodeEvent};
use crate::remote_control::RemoteEvent;
use crate::training::tune::TunePhase;
use crate::training::{TrainingPhase, TrainingState};
use crate::workflow_runs::WorkflowEvent;

/// How long Sovra waits with no window and nothing left to do before it quits.
pub const LINGER: Duration = Duration::from_mins(10);

/// The one limit on stopping in order: saving, ending agents and closing services.
/// Everything that waits for Sovra to finish counts from the same start.
pub const STOP_LIMIT: Duration = Duration::from_secs(45);

/// What is running that closing the window must not end.
///
/// Unknown fields are ignored and missing ones are zero, so two versions of Sovra
/// can still tell each other what they are doing.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Residency {
    /// Agents in the middle of their work.
    pub working: usize,
    /// Agents waiting for the person's answer.
    pub waiting: usize,
    /// Active goals whose agent is between turns, so it is in neither count above.
    pub goals: usize,
    /// Commands an agent left running in the background.
    pub commands: usize,
    /// Code terminals that are open.
    pub terminals: usize,
    /// Chat and team replies being written.
    pub replies: usize,
    /// Workflow runs in progress that are not waiting for the person: working,
    /// or waiting for a time or for their turn.
    pub workflows: usize,
    /// Workflow runs waiting for the person's answer.
    pub workflow_questions: usize,
    /// Workflows that are on and start by themselves at a time that is still to
    /// come. None does while everything is stopped. Unlike a schedule, a
    /// workflow is turned on by a person who then expects it at its time with
    /// the window closed.
    pub set_times: usize,
    pub training: bool,
    /// The person left phone access on, whether or not a phone can get in right now.
    pub phone_access: bool,
}

impl Residency {
    /// Whether Sovra stays when its window closes. `false` quits completely.
    pub fn stays(&self) -> bool {
        *self != Self::default()
    }

    /// Whether stopping now would interrupt a coding agent: what an update asks
    /// about before it closes Sovra.
    pub fn interrupts_agents(&self) -> bool {
        self.working + self.waiting + self.goals + self.commands > 0
    }

    /// What is running, as one sentence: "2 agents are working and 1 terminal is
    /// open."
    pub fn sentence(&self) -> String {
        let mut parts = Vec::new();
        let mut counted = |count: usize, one: &str, many: &str| match count {
            0 => {}
            1 => parts.push(format!("1 {one}")),
            _ => parts.push(format!("{count} {many}")),
        };
        counted(self.working, "session is working", "sessions are working");
        counted(self.waiting, "session needs you", "sessions need you");
        counted(self.goals, "goal is active", "goals are active");
        counted(
            self.commands,
            "background command is running",
            "background commands are running",
        );
        counted(self.terminals, "terminal is open", "terminals are open");
        counted(
            self.replies,
            "reply is being written",
            "replies are being written",
        );
        counted(
            self.workflows,
            "workflow is running",
            "workflows are running",
        );
        counted(
            self.workflow_questions,
            "workflow needs you",
            "workflows need you",
        );
        counted(
            self.set_times,
            "workflow starts at a set time",
            "workflows start at a set time",
        );
        if self.training {
            parts.push("training is running".to_owned());
        }
        if self.phone_access {
            parts.push("phone access is on".to_owned());
        }
        let Some(last) = parts.pop() else {
            return "Nothing is running.".to_owned();
        };
        let mut sentence = if parts.is_empty() {
            last
        } else {
            format!("{} and {last}", parts.join(", "))
        };
        if let Some(first) = sentence.get_mut(..1) {
            first.make_ascii_uppercase();
        }
        sentence.push('.');
        sentence
    }

    /// Everything that stops when Sovra quits, one line each. Empty when nothing
    /// does. An update stops the same things, and asks first when there are any.
    /// What only rests meanwhile is in [`Self::will_go_on`].
    pub fn will_stop(&self) -> Vec<String> {
        let mut lines = Vec::new();
        let mut counted = |count, one, many| lines.extend(how_many(count, one, many));
        counted(
            self.working,
            "session that is working",
            "sessions that are working",
        );
        counted(
            self.waiting,
            "session that is waiting for you",
            "sessions that are waiting for you",
        );
        counted(self.goals, "active goal", "active goals");
        counted(self.commands, "background command", "background commands");
        counted(self.terminals, "open terminal", "open terminals");
        counted(
            self.replies,
            "reply that is being written",
            "replies that are being written",
        );
        if self.training {
            lines.push("Training".to_owned());
        }
        lines
    }

    /// Everything that rests while Sovra is closed and goes on by itself when it
    /// is opened again, one line each. A workflow run is kept step by step, so
    /// quitting does not end it: until then it does nothing, and a question's
    /// time keeps running. A workflow with a set time starts once for the times
    /// it missed. Phone access that was left on is remembered.
    pub fn will_go_on(&self) -> Vec<String> {
        let mut lines = Vec::new();
        let mut counted = |count, one, many| lines.extend(how_many(count, one, many));
        counted(
            self.workflows,
            "workflow that is running",
            "workflows that are running",
        );
        counted(
            self.workflow_questions,
            "workflow that needs you",
            "workflows that need you",
        );
        counted(
            self.set_times,
            "workflow starts at a set time. A start that is missed meanwhile is made up for once.",
            "workflows start at a set time. A start that is missed meanwhile is made up for once.",
        );
        if self.phone_access {
            lines.push("Phone access".to_owned());
        }
        lines
    }

    /// The heading and text of the question asked the first time the window closes
    /// while something runs.
    pub fn keep_question(&self) -> (&'static str, String) {
        let heading = if self.interrupts_agents() {
            "Keep your sessions working?"
        } else {
            "Keep Sovra running?"
        };
        (
            heading,
            format!(
                "{} This can carry on with the window closed. To see it again, open Sovra.",
                self.sentence()
            ),
        )
    }

    /// What a notice says each later time the window closes while something runs.
    pub fn closed_notice(&self) -> String {
        format!("{} Open Sovra to see it or to stop it.", self.sentence())
    }
}

/// "1 open terminal", "3 open terminals", and nothing for none.
fn how_many(count: usize, one: &str, many: &str) -> Option<String> {
    match count {
        0 => None,
        1 => Some(format!("1 {one}")),
        _ => Some(format!("{count} {many}")),
    }
}

/// Said once when the last thing finishes and no window is open.
pub const FINISHED_NOTICE: &str =
    "Everything has finished. Sovra closes in 10 minutes. Open it to see the results.";

/// What to do now that no window is open. Made when the window closes and Sovra
/// stays; dropped when a window opens again.
#[derive(Debug, Clone, Default)]
pub struct AfterClose {
    finished_at: Option<Instant>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AfterCloseStep {
    /// Something is still running.
    Stay,
    /// The last thing just ended: save, say [`FINISHED_NOTICE`], look again then.
    JustFinished {
        quit_in: Duration,
    },
    /// Already said; look again after this long.
    Waiting {
        quit_in: Duration,
    },
    Quit,
}

impl AfterClose {
    /// Call on every change of `residency` and when the last `quit_in` has passed.
    /// Work that starts again (a schedule, a message) cancels the wait, and its end
    /// is told again.
    pub fn step(&mut self, residency: &Residency, now: Instant) -> AfterCloseStep {
        if residency.stays() {
            self.finished_at = None;
            return AfterCloseStep::Stay;
        }
        let Some(finished_at) = self.finished_at else {
            self.finished_at = Some(now);
            return AfterCloseStep::JustFinished { quit_in: LINGER };
        };
        match LINGER.checked_sub(now.saturating_duration_since(finished_at)) {
            None | Some(Duration::ZERO) => AfterCloseStep::Quit,
            Some(quit_in) => AfterCloseStep::Waiting { quit_in },
        }
    }
}

/// Folds runtime events into a [`Residency`].
#[derive(Debug, Default)]
pub struct Tracker {
    board: AgentBoard,
    goals: BTreeSet<String>,
    /// Session and call id of each command running in the background.
    commands: BTreeSet<(String, String)>,
    terminals: BTreeSet<(String, u32)>,
    replies: usize,
    /// Workflow runs in progress, and how many of them wait for the person.
    workflow_runs: usize,
    workflow_questions: usize,
    /// Workflows with a start at a set time that is still to come, and whether
    /// a person has stopped every workflow, so that none of them starts.
    set_times: usize,
    everything_stopped: bool,
    training: bool,
    phone_access: bool,
    last: Residency,
}

impl Tracker {
    pub fn now(&self) -> Residency {
        self.last
    }

    /// The new counts when `event` changed them.
    pub fn observe(&mut self, event: &Event) -> Option<Residency> {
        match event {
            // Streamed words and terminal pictures arrive many times a second.
            Event::Code(CodeEvent::Delta { .. }) => return None,
            Event::Code(event) => self.code(event),
            Event::Training(event) => self.training = teaches(&event.0),
            Event::Workflow(WorkflowEvent::Standing(standing)) => {
                self.workflow_runs = standing.in_progress;
                self.workflow_questions = standing.needs_you;
                self.everything_stopped = standing.everything_stopped.is_some();
            }
            Event::Workflow(WorkflowEvent::SetTimes { rows }) => {
                self.set_times = rows.values().filter(|row| row.next.is_to_come()).count();
            }
            Event::RemoteControl(event) => {
                if let RemoteEvent::State(state) = event.as_ref() {
                    self.phone_access = state.generation.is_some() || state.coming_back;
                }
            }
            _ => return None,
        }
        self.changed()
    }

    /// Replies being written come from the runtime's own tasks, not from events: a
    /// reply that ends without a word would otherwise count for ever.
    pub fn replies(&mut self, running: usize) -> Option<Residency> {
        self.replies = running;
        self.changed()
    }

    fn code(&mut self, event: &CodeEvent) {
        // Nothing here reads a card's times.
        self.board.apply(event, crate::Timestamp(0));
        match event {
            CodeEvent::Loaded { sessions, .. } => {
                let known = |id: &str| sessions.iter().any(|session| session.id == id);
                self.goals.retain(|id| known(id));
                self.commands.retain(|(id, _)| known(id));
                self.terminals.retain(|(id, _)| known(id));
            }
            CodeEvent::GoalChanged { session_id, goal } => {
                if goal
                    .as_ref()
                    .is_some_and(|goal| goal.status == GoalStatus::Active)
                {
                    self.goals.insert(session_id.clone());
                } else {
                    self.goals.remove(session_id);
                }
            }
            CodeEvent::Call { session_id, call } => {
                let key = (session_id.clone(), call.call_id.clone());
                if call.state == CallState::Background {
                    self.commands.insert(key);
                } else if call.state.settled() {
                    self.commands.remove(&key);
                }
            }
            CodeEvent::Console {
                session_id,
                console,
                screen,
            } => {
                let key = (session_id.clone(), *console);
                // A shell that has ended leaves its last picture behind.
                if screen.as_ref().is_some_and(|screen| screen.ended.is_none()) {
                    self.terminals.insert(key);
                } else {
                    self.terminals.remove(&key);
                }
            }
            // Every command of the session has ended, however it ended.
            CodeEvent::SessionIdle { session_id } => {
                self.commands.retain(|(id, _)| id != session_id);
            }
            CodeEvent::Archived { session_id } => {
                self.goals.remove(session_id);
                self.commands.retain(|(id, _)| id != session_id);
                self.terminals.retain(|(id, _)| id != session_id);
            }
            _ => {}
        }
    }

    fn changed(&mut self) -> Option<Residency> {
        let busy = |id: &str| {
            self.board.get(id).is_some_and(|card| {
                matches!(card.state, AgentState::Working | AgentState::NeedsYou)
            })
        };
        let now = Residency {
            working: self.board.count(AgentState::Working),
            waiting: self.board.count(AgentState::NeedsYou),
            goals: self.goals.iter().filter(|id| !busy(id)).count(),
            commands: self.commands.len(),
            terminals: self.terminals.len(),
            replies: self.replies,
            // A run that waits for the person is counted once, as a question.
            workflows: self.workflow_runs.saturating_sub(self.workflow_questions),
            workflow_questions: self.workflow_questions.min(self.workflow_runs),
            set_times: if self.everything_stopped {
                0
            } else {
                self.set_times
            },
            training: self.training,
            phone_access: self.phone_access,
        };
        (now != std::mem::replace(&mut self.last, now)).then_some(now)
    }
}

/// Whether this computer is teaching a model of the person's own. Looking at what is
/// saved (`Loading`) and a run that is paused or only waits for a download nobody
/// started are not work.
fn teaches(state: &TrainingState) -> bool {
    let own = matches!(
        state.phase,
        TrainingPhase::Preparing | TrainingPhase::Running | TrainingPhase::Pausing
    );
    let real = state.tune.run.as_ref().is_some_and(|run| {
        run.phase.busy() && (run.phase != TunePhase::Downloading || state.tune.busy())
    });
    own || real
}

/// Whether this copy of Sovra shows a window.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WindowState {
    /// The first window is not up yet.
    #[default]
    Starting,
    Open,
    Closed,
}

/// The window tells the runtime.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PresenceCommand {
    /// The window opened or closed. The first one ends [`WindowState::Starting`].
    Window(WindowState),
    /// The answer to [`PresenceEvent::Show`]: whether a window is in front now.
    Shown { request_id: u64, shown: bool },
}

/// The runtime tells the window.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PresenceEvent {
    /// What is running changed.
    Residency(Residency),
    /// The person opened Sovra again: bring the window forward, or open one. Answer
    /// with [`PresenceCommand::Shown`] within a few seconds.
    Show { request_id: u64 },
    /// Sovra is saving and stopping; [`Event::Stopped`] follows. Nothing to confirm.
    Stopping(StopReason),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StopReason {
    /// `sovra --stop-agents`, or another copy that was told to take over.
    Asked,
    /// The computer, a terminal or a service manager ended it (SIGTERM, SIGINT).
    Signal,
}

#[cfg(test)]
mod tests;
