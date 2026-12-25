//! Running a workflow from the app: the commands a person sends, the events
//! that answer them, and what a screen reads.
//!
//! [`crate::workflows`] says what a run must do next and
//! [`crate::workflow_desk`] keeps the workflows. This module is the contract
//! between a screen and the service that runs them:
//!
//! - the commands ([`WorkflowCommand`]): run a workflow now, stop a run, a
//!   workflow or everything, let workflows run again, answer a question, look
//!   at a run, list a workflow's runs, list every open question;
//! - when a workflow may be run by hand ([`may_run_now`]);
//! - the events ([`WorkflowEvent`]) and the state folded from them
//!   ([`RunsState`]): the runs of one workflow, the run being watched, the
//!   questions waiting for an answer, and whether everything is stopped.
//!
//! Every command here is a person's. Sovra's helper holds a
//! [`HelperRequest`](crate::workflow_desk::HelperRequest), which turns into a
//! desk command and never into one of these: it cannot start, stop or answer.
//!
//! Pure. What a question or a step holds is never copied here beyond the
//! sentences a person is shown.

use crate::Timestamp;
use crate::group::ContentHash;
use crate::workflow_desk::{PersonAt, WorkflowStanding};
use crate::workflows::{
    ActionCatalogue, Answer, AskKind, Asked, Choice, DefinitionHash, EffectClass, FormField,
    OpenWait, RunId, StepView, WaitId, When, WhenExpired, Who, WorkflowId,
};

/// What a person is told when they ask for something before the part of
/// Sovra that runs workflows has read back what an earlier Sovra left.
pub const STARTING_UP: &str = "Sovra is still starting up. Try again in a moment.";
/// What a screen shows for a run that waits behind another of its workflow.
pub const WAITING_ITS_TURN: &str = "Waiting for its turn.";
/// How many of a workflow's runs in progress a screen is given.
pub const MAX_RUNS_SHOWN: usize = 50;
/// How many starts that did not happen a screen is given, newest first.
pub const MAX_NOT_RUN_SHOWN: usize = 50;
/// How many open questions a screen is given.
pub const MAX_QUESTIONS_SHOWN: usize = 100;
/// The longest name one press of **Run** may carry.
pub const MAX_PRESS_BYTES: usize = 128;

// ---------------------------------------------------------------------------
// Commands
// ---------------------------------------------------------------------------

/// A request about running workflows. Every one of these is a person's.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WorkflowCommand {
    /// Run a workflow now.
    RunNow {
        workflow: WorkflowId,
        /// The version the person is looking at. The run is refused unless it
        /// is the version in use.
        seen: DefinitionHash,
        /// Made up once where **Run** is pressed, and carried unchanged, so
        /// one press delivered twice is still one run.
        press: String,
        by: PersonAt,
        /// The person chose to run now a workflow that starts by itself at a
        /// time. Without this, such a workflow is not started by hand.
        scheduled_too: bool,
    },
    /// Stop one run.
    StopRun { run: RunId, by: PersonAt },
    /// Stop every run of one workflow that is in progress.
    StopWorkflow { workflow: WorkflowId, by: PersonAt },
    /// Stop every run and refuse every start, until told otherwise.
    StopEverything { by: PersonAt },
    /// Let workflows start again. Runs that were stopped stay stopped.
    ResumeEverything,
    /// Answer an open question.
    Answer {
        run: RunId,
        wait: WaitId,
        answer: Answer,
        /// The hash of the question the person was shown
        /// ([`QuestionRow::content`]). An answer to anything else is refused.
        content: ContentHash,
        by: PersonAt,
    },
    /// Ask for one run as it stands, and to be told when it changes.
    OpenRun { run: RunId },
    /// Ask for a workflow's runs in progress and the starts that did not
    /// happen, and to be told when they change.
    ListRuns { workflow: WorkflowId },
    /// Ask for every open question.
    ListQuestions,
}

/// What was asked for, when it was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum RunAsked {
    Run,
    StopRun,
    StopWorkflow,
    StopEverything,
    ResumeEverything,
    Answer,
    OpenRun,
    ListRuns,
    ListQuestions,
}

impl WorkflowCommand {
    pub const fn asked(&self) -> RunAsked {
        match self {
            Self::RunNow { .. } => RunAsked::Run,
            Self::StopRun { .. } => RunAsked::StopRun,
            Self::StopWorkflow { .. } => RunAsked::StopWorkflow,
            Self::StopEverything { .. } => RunAsked::StopEverything,
            Self::ResumeEverything => RunAsked::ResumeEverything,
            Self::Answer { .. } => RunAsked::Answer,
            Self::OpenRun { .. } => RunAsked::OpenRun,
            Self::ListRuns { .. } => RunAsked::ListRuns,
            Self::ListQuestions => RunAsked::ListQuestions,
        }
    }

    /// The refusal of this command for `reason`, naming what it was about.
    pub fn refused(&self, reason: impl Into<String>) -> RunRefusal {
        let (workflow, run, press) = match self {
            Self::RunNow {
                workflow, press, ..
            } => (Some(workflow.clone()), None, Some(press.clone())),
            Self::StopWorkflow { workflow, .. } | Self::ListRuns { workflow } => {
                (Some(workflow.clone()), None, None)
            }
            Self::StopRun { run, .. } | Self::Answer { run, .. } | Self::OpenRun { run } => {
                (None, Some(run.clone()), None)
            }
            Self::StopEverything { .. } | Self::ResumeEverything | Self::ListQuestions => {
                (None, None, None)
            }
        };
        RunRefusal {
            asked: self.asked(),
            workflow,
            run,
            press,
            reason: reason.into(),
        }
    }
}

/// Why something was not done. Nothing was started, stopped or answered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunRefusal {
    pub asked: RunAsked,
    pub workflow: Option<WorkflowId>,
    pub run: Option<RunId>,
    /// The press of **Run** it answers, when it answers one.
    pub press: Option<String>,
    /// Why, in plain words.
    pub reason: String,
}

// ---------------------------------------------------------------------------
// When a workflow may be run by hand
// ---------------------------------------------------------------------------

/// Whether the person may run this workflow now, and which version starts.
///
/// Refused, with the reason, unless the workflow is on, the version the
/// person is looking at (`seen`) is the one in use, and the workflow either
/// starts by hand or the person chose to run a scheduled one now.
pub fn may_run_now(
    standing: &WorkflowStanding,
    seen: DefinitionHash,
    scheduled_too: bool,
) -> Result<DefinitionHash, String> {
    if !standing.on {
        return Err("This workflow is off. Turn it on before you run it.".to_owned());
    }
    let Some(version) = &standing.in_use else {
        return Err("This workflow has no version that can be run. Turn it on again.".to_owned());
    };
    if version.in_use.hash != seen {
        return Err(
            "What you are looking at is not the version of this workflow that is in use. Turn \
             it on as it is now, then run it."
                .to_owned(),
        );
    }
    match version.definition.when {
        When::ByHand => {}
        When::AtATime { .. } if scheduled_too => {}
        When::AtATime { .. } => {
            return Err(
                "This workflow starts by itself at its time. To run it now as well, choose Run \
                 now."
                    .to_owned(),
            );
        }
    }
    Ok(version.in_use.hash)
}

/// Whether `press` can name one press of **Run**.
pub fn press_is_sound(press: &str) -> bool {
    !press.trim().is_empty() && press.len() <= MAX_PRESS_BYTES
}

// ---------------------------------------------------------------------------
// Events
// ---------------------------------------------------------------------------

/// What came of pressing **Run**.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StartAnswer {
    /// The run has started.
    Started { run: RunId },
    /// The run is recorded and waits behind the one that is going.
    Queued { run: RunId },
    /// This press already started a run. Nothing new was started.
    AlreadyStarted { run: RunId },
    /// A run is going and the workflow skips a new one meanwhile.
    Skipped,
    /// It did not start, and is on the list of starts that did not happen.
    NotRun { why: String },
}

impl StartAnswer {
    /// The run this press belongs to, when it has one.
    pub const fn run(&self) -> Option<&RunId> {
        match self {
            Self::Started { run } | Self::Queued { run } | Self::AlreadyStarted { run } => {
                Some(run)
            }
            Self::Skipped | Self::NotRun { .. } => None,
        }
    }

    /// What happened, as the sentence a screen shows.
    pub fn words(&self) -> String {
        match self {
            Self::Started { .. } => "It has started.".to_owned(),
            Self::Queued { .. } => WAITING_ITS_TURN.to_owned(),
            Self::AlreadyStarted { .. } => "This run had already started.".to_owned(),
            Self::Skipped => {
                "A run of this workflow is still going, so this one was skipped.".to_owned()
            }
            Self::NotRun { why } => why.clone(),
        }
    }
}

/// What a stop was aimed at.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StopWhat {
    Run(RunId),
    Workflow(WorkflowId),
    Everything,
    /// The workflow was turned off, which stops its runs.
    TurnedOff(WorkflowId),
}

/// One run of the watched workflow, as a row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunRow {
    pub run: RunId,
    /// Where it stands, in one sentence.
    pub status: String,
    pub started_at: Option<Timestamp>,
    pub waiting_its_turn: bool,
    /// A question of this run waits for an answer.
    pub needs_you: bool,
}

/// A start that did not happen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotRunRow {
    pub at: Timestamp,
    /// Why, in plain words.
    pub why: String,
}

/// The runs of one workflow.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkflowRuns {
    pub workflow: WorkflowId,
    /// Runs in progress, the newest first, at most [`MAX_RUNS_SHOWN`].
    pub runs: Vec<RunRow>,
    /// How many more are in progress and not listed.
    pub more_runs: usize,
    /// Starts that did not happen, the newest first, at most
    /// [`MAX_NOT_RUN_SHOWN`].
    pub not_run: Vec<NotRunRow>,
}

/// One run, step by step, as a screen shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunWatch {
    pub run: RunId,
    pub workflow: Option<WorkflowId>,
    /// The title of the version the run keeps to. Empty when Sovra no longer
    /// has that version.
    pub title: String,
    /// The version the run keeps to.
    pub definition: Option<DefinitionHash>,
    /// Where the run stands, in one sentence.
    pub status: String,
    pub in_progress: bool,
    /// Every step of the workflow in reading order, with its state. Empty
    /// when Sovra no longer has the version the run keeps to.
    pub steps: Vec<StepView>,
    /// How many entries the run's history holds.
    pub entries: u64,
    pub started_at: Option<Timestamp>,
    pub waiting_its_turn: bool,
    /// Why the run's history cannot be trusted, when it cannot.
    pub damage: Option<String>,
    /// Why Sovra is doing nothing more with this run, when it is not.
    pub set_aside: Option<String>,
}

/// The action a question is about: what a yes lets through, or what the step
/// that went wrong was going to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CoveredRow {
    /// The action as a sentence with the real values in it.
    pub words: String,
    /// Every place the action can reach, in full, one sentence each.
    pub places: Vec<String>,
    pub cannot_be_undone: bool,
    pub leaves_computer: bool,
}

/// One button under a question about a step that went wrong.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecisionChoice {
    pub choice: Choice,
    /// The words on the button.
    pub label: String,
}

/// What kind of answer a question takes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QuestionKind {
    YesOrNo,
    Choice {
        options: Vec<String>,
    },
    Form {
        fields: Vec<FormField>,
    },
    /// A step went wrong, or Sovra cannot tell whether it happened.
    Decision {
        choices: Vec<DecisionChoice>,
    },
}

/// One question waiting for an answer: small enough for a bell and a card.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuestionRow {
    pub run: RunId,
    pub workflow: WorkflowId,
    /// The workflow's title.
    pub title: String,
    pub wait: WaitId,
    /// The question in words.
    pub words: String,
    pub kind: QuestionKind,
    /// The action a yes lets through, when the question stands before one. For
    /// a step that went wrong, the action that was tried.
    pub covers: Option<CoveredRow>,
    /// When it runs out of time. `None` for a step that went wrong, which
    /// waits however long that takes.
    pub expires_at: Option<Timestamp>,
    /// What happens when it runs out of time.
    pub when_expired: Option<WhenExpired>,
    /// The hash an answer must name ([`WorkflowCommand::Answer`]).
    pub content: ContentHash,
}

impl QuestionRow {
    /// The row for an open question of the workflow called `title`.
    pub fn of(open: &OpenWait, title: String, catalogue: &ActionCatalogue) -> Self {
        let asked = &open.wait.asked;
        let kind = match asked {
            Asked::Question { answer, .. } => match answer {
                AskKind::Approval => QuestionKind::YesOrNo,
                AskKind::Choice { options } => QuestionKind::Choice {
                    options: options.clone(),
                },
                AskKind::Form { fields } => QuestionKind::Form {
                    fields: fields.clone(),
                },
            },
            Asked::CannotTell { choices, .. } | Asked::Failed { choices, .. } => {
                QuestionKind::Decision {
                    choices: choices
                        .iter()
                        .map(|choice| DecisionChoice {
                            choice: *choice,
                            label: asked.label_of(*choice).to_owned(),
                        })
                        .collect(),
                }
            }
        };
        Self {
            run: open.run.clone(),
            workflow: open.workflow.clone(),
            title,
            wait: open.wait.wait.clone(),
            words: asked.words(),
            kind,
            covers: open.wait.covers.as_ref().map(|covered| CoveredRow {
                words: covered.words(catalogue),
                places: covered.places(catalogue),
                cannot_be_undone: covered.class == EffectClass::Final,
                leaves_computer: covered.leaves_computer,
            }),
            expires_at: open.wait.expiry.map(|expiry| expiry.at),
            when_expired: open.wait.expiry.map(|expiry| expiry.then),
            content: open.wait.content,
        }
    }

    /// The name this question is kept under wherever one is needed: a bell
    /// item, a card. The same question read again has the same name.
    pub fn key(&self) -> String {
        format!("{}:{}", self.run, self.wait.key())
    }
}

/// How things stand overall.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RunsStanding {
    /// Runs that have started and not ended, waiting ones included.
    pub in_progress: usize,
    /// Runs that wait for a person's answer.
    pub needs_you: usize,
    /// Questions waiting for an answer.
    pub questions: usize,
    /// Who stopped everything, while everything is stopped.
    pub everything_stopped: Option<Who>,
}

/// What happened about running workflows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WorkflowEvent {
    /// How a press of **Run** went.
    StartAnswered {
        workflow: WorkflowId,
        press: String,
        answer: StartAnswer,
    },
    /// The watched run as it stands now: the answer to
    /// [`WorkflowCommand::OpenRun`], and news of it afterwards.
    Run { run: Box<RunWatch> },
    /// The listed workflow's runs: the answer to
    /// [`WorkflowCommand::ListRuns`], and news of them afterwards.
    Runs { runs: Box<WorkflowRuns> },
    /// Every open question, at most [`MAX_QUESTIONS_SHOWN`], and how many
    /// more there are.
    Questions {
        questions: Vec<QuestionRow>,
        more: usize,
    },
    /// How things stand overall.
    Standing(RunsStanding),
    /// A stop was carried out.
    Stopped {
        what: StopWhat,
        stopped: Vec<RunId>,
        /// Runs that could not be stopped, each with why.
        not_stopped: Vec<(RunId, String)>,
        /// Why stopping everything may not hold after Sovra restarts, when it
        /// could not be written down. It holds for as long as Sovra is open.
        not_remembered: Option<String>,
    },
    /// Workflows may start again.
    Resumed,
    /// The answer was taken.
    Answered { run: RunId, wait: WaitId },
    /// Nothing was done, and this is why.
    Refused(RunRefusal),
    /// Something could not be read or written. In plain words.
    Failed { message: String },
}

// ---------------------------------------------------------------------------
// State
// ---------------------------------------------------------------------------

/// What the screens read about runs, folded from [`WorkflowEvent`]s.
///
/// Bounded: one workflow's runs, one run step by step, and the open
/// questions as small rows. Never what a step was given or gave back.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RunsState {
    pub standing: RunsStanding,
    /// The runs of the workflow that was last listed.
    pub listed: Option<Box<WorkflowRuns>>,
    /// The run being watched.
    pub watched: Option<Box<RunWatch>>,
    pub questions: Vec<QuestionRow>,
    /// How many open questions are not in `questions`.
    pub more_questions: usize,
    /// How the last press of **Run** went.
    pub last_start: Option<(WorkflowId, String, StartAnswer)>,
    /// The last refusal, until something is done.
    pub refusal: Option<RunRefusal>,
    /// The last thing that could not be read or written, in plain words.
    pub notice: Option<String>,
}

impl RunsState {
    pub fn apply(&mut self, event: &WorkflowEvent) {
        match event {
            WorkflowEvent::StartAnswered {
                workflow,
                press,
                answer,
            } => {
                self.last_start = Some((workflow.clone(), press.clone(), answer.clone()));
                self.done();
            }
            WorkflowEvent::Run { run } => self.watched = Some(run.clone()),
            WorkflowEvent::Runs { runs } => {
                let mut runs = runs.clone();
                runs.runs.truncate(MAX_RUNS_SHOWN);
                runs.not_run.truncate(MAX_NOT_RUN_SHOWN);
                self.listed = Some(runs);
            }
            WorkflowEvent::Questions { questions, more } => {
                self.questions = questions
                    .iter()
                    .take(MAX_QUESTIONS_SHOWN)
                    .cloned()
                    .collect();
                self.more_questions =
                    more.saturating_add(questions.len().saturating_sub(MAX_QUESTIONS_SHOWN));
            }
            WorkflowEvent::Standing(standing) => self.standing = standing.clone(),
            WorkflowEvent::Stopped { .. }
            | WorkflowEvent::Resumed
            | WorkflowEvent::Answered { .. } => self.done(),
            WorkflowEvent::Refused(refusal) => self.refusal = Some(refusal.clone()),
            WorkflowEvent::Failed { message } => self.notice = Some(message.clone()),
        }
    }

    /// Stops showing the watched run. Nothing is sent.
    pub fn close_run(&mut self) {
        self.watched = None;
    }

    /// Stops showing the listed workflow's runs. Nothing is sent.
    pub fn close_runs(&mut self) {
        self.listed = None;
    }

    /// The open questions of one workflow.
    pub fn questions_of<'a>(
        &'a self,
        workflow: &'a WorkflowId,
    ) -> impl Iterator<Item = &'a QuestionRow> {
        self.questions
            .iter()
            .filter(move |question| question.workflow == *workflow)
    }

    /// Something was done, so what was refused or failed before is over.
    fn done(&mut self) {
        self.refusal = None;
        self.notice = None;
    }
}

#[cfg(test)]
mod tests;
