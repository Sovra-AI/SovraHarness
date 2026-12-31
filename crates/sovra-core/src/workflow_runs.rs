//! Running a workflow from the app: the commands a person sends, the events
//! that answer them, and what a screen reads.
//!
//! [`crate::workflows`] says what a run must do next and
//! [`crate::workflow_desk`] keeps the workflows. This module is the contract
//! between a screen and the service that runs them:
//!
//! - the commands ([`WorkflowCommand`]): run a workflow now, try it, stop a
//!   run, a workflow or everything, let workflows run again, answer a
//!   question, move a try past a question, look at a run, list a workflow's
//!   runs a page at a time, list every open question;
//! - when a workflow may be run by hand ([`may_run_now`]) and when it may be
//!   tried ([`may_try_now`]);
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

use std::collections::BTreeMap;
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::Timestamp;
use crate::group::ContentHash;
use crate::time_zone::LocalZone;
use crate::workflow_desk::{DeskFailure, NewToAgree, PersonAt, StaysOff, waits_for_a_yes};
use crate::workflow_files::told_of_its_file;
use crate::workflows::{
    ActedFrom, ActionCatalogue, Answer, AskKind, Asked, Choice, Definition, DefinitionHash,
    EffectClass, FormField, NextStart, NotStarted, OpenWait, Report, RunCursor, RunId, StartedBy,
    StepView, TrialNote, TrialResult, WaitId, When, WhenExpired, Who, WorkflowId, answer_goes_to,
    people_words, that_fit,
};

/// What a person is told when they ask for something before the part of
/// Sovra that runs workflows has read back what an earlier Sovra left.
pub const STARTING_UP: &str = "Sovra is still starting up. Try again in a moment.";

/// Why no workflow runs just now, although nothing is wrong with any.
///
/// None starts, goes on or is answered then. What waits goes on from where it
/// was once the reason is gone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WhyWaiting {
    /// The person's data is locked, and the key to it is not in memory.
    Locked,
    /// This computer has accounts, and nobody is signed in to one.
    SignedOut,
    /// Local encryption is being turned on or off, or was a moment ago.
    MovingData,
    /// It is not known yet whether anybody is signed in: the saved sign-in is
    /// still being read.
    StartingUp,
}

impl WhyWaiting {
    /// What a person who asks for something is told, on a page, on a phone and
    /// by the helper in a chat.
    pub const fn words(self) -> &'static str {
        match self {
            Self::Locked => "Sovra is locked, so workflows wait. Unlock Sovra, then try again.",
            Self::SignedOut => {
                "Nobody is signed in to Sovra, so workflows wait. Sign in, then try again."
            }
            Self::MovingData => {
                "Sovra is turning local encryption on or off, so workflows wait. Try again in a \
                 moment."
            }
            Self::StartingUp => STARTING_UP,
        }
    }
}
/// What a screen shows for a run that waits behind another of its workflow.
pub const WAITING_ITS_TURN: &str = "Waiting for its turn.";
/// Said when a workflow was changed after the person looked at it and before
/// they pressed **Run**.
pub const CHANGED_BEFORE_THE_RUN: &str =
    "This workflow changed while you were looking at it. Look at it again, then press Run.";
/// Asked before a workflow that starts by itself is run by hand.
pub const ASK_RUN_NOW_TOO: &str =
    "This workflow starts by itself at its time. Do you want to run it now as well?";
const NOT_READY_TO_RUN: &str = "This workflow is not ready to run. Fix what is listed here first.";
/// What a screen shows for a run that waits only for runs that were stopped
/// and have not finished their last step.
pub const WAITS_FOR_A_STOPPED_RUN: &str =
    "It starts when the run that was stopped has finished its last step.";
/// How many of a workflow's runs one page of its list holds.
pub const MAX_RUNS_SHOWN: usize = 50;
/// How many of a workflow's runs a screen keeps at once, however many pages
/// it asked for. Older ones are counted and not kept.
pub const MAX_RUNS_KEPT: usize = 200;
/// How many things to fix a refusal lists before it only counts the rest.
pub const MAX_TO_FIX_SHOWN: usize = 5;
/// How many starts that did not happen a screen is given, newest first.
pub const MAX_NOT_RUN_SHOWN: usize = 50;
/// How many open questions a screen is given.
pub const MAX_QUESTIONS_SHOWN: usize = 100;
/// How many workflows a screen is given a row about the latest run of: as
/// many as there can be.
pub const MAX_LATEST_SHOWN: usize = crate::workflow_desk::MAX_WORKFLOWS;
/// The longest name one press of **Run** may carry.
pub const MAX_PRESS_BYTES: usize = 128;
/// How many tries of one workflow may be going at once.
pub const MAX_TRIES_AT_ONCE: usize = 3;
/// How many tries of one workflow are started in one day.
pub const MAX_TRIES_A_DAY: usize = 100;

// ---------------------------------------------------------------------------
// Commands
// ---------------------------------------------------------------------------

/// A request about running workflows. Every one of these is a person's.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WorkflowCommand {
    /// Run a workflow now.
    RunNow {
        workflow: WorkflowId,
        /// The workflow the person is looking at, which is what runs. It is
        /// put to use first when it is not in use already
        /// ([`DeskCommand::PutToUse`](crate::workflow_desk::DeskCommand::PutToUse)).
        seen: DefinitionHash,
        /// The person was shown what is new in it
        /// ([`RunRefusal::new_to_agree`]) and said yes.
        agreed: bool,
        /// The chat they pressed it in. The run talks there. `None` for a press
        /// on a page or a phone: it then talks where the workflow last did.
        chat: Option<String>,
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
    ResumeEverything {
        /// The stop the person was shown ([`EverythingStopped::stop`]).
        /// Refused when everything was stopped again since: that stop is not
        /// one they decided about.
        stop: RunId,
        by: PersonAt,
        /// The person was told that what Sovra kept of this stop cannot be
        /// read any more ([`WhyNot::Confirm`]), and chose to go on without
        /// it. Without this, such a stop stays in force. From a phone it is
        /// refused either way.
        unreadable_too: bool,
    },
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
    /// Try a workflow as the person has it open, on or off: a trial run,
    /// which shows what each step would do and changes and sends nothing.
    TryNow {
        workflow: WorkflowId,
        /// The workflow the person is looking at. The try is refused unless
        /// it is the workflow as it is now.
        seen: DefinitionHash,
        /// Made up once where **Try it** is pressed, and carried unchanged,
        /// so one press delivered twice is still one try.
        press: String,
        by: PersonAt,
    },
    /// Treat an open question of a try as unanswered now, without waiting
    /// out its time, so the person sees what silence does. Refused for a
    /// real run, where every question gets its full time.
    FinishWaitNow { run: RunId, wait: WaitId },
    /// Ask for one run as it stands, and to be told when it changes.
    OpenRun { run: RunId },
    /// Ask for the newest of a workflow's runs, tries included, and the
    /// starts that did not happen, and to be told when they change.
    ListRuns { workflow: WorkflowId },
    /// Ask for the page of a workflow's runs that comes after `after`, the
    /// last run a screen already has ([`WorkflowRuns::cursor`]).
    MoreRuns {
        workflow: WorkflowId,
        after: RunCursor,
    },
    /// Ask for every open question.
    ListQuestions,
}

/// Why something was not done, as a kind a screen or a phone can act on. The
/// sentence beside it says the rest and is what a person reads.
///
/// They are written as the phone's page spells them (`not_ready`), and that
/// page says what each asks of whoever shows it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WhyNot {
    /// What the person was looking at is not what is there now.
    Changed,
    /// Something is still to be filled in or fixed.
    NotReady,
    /// It has to be tried first. Nothing asks for that any more.
    NotTried,
    /// A change Sovra's helper suggests waits for an answer.
    SuggestionWaiting,
    Off,
    /// There is nothing to turn on: it is on as it is, or no clock starts it.
    AlreadyOn,
    /// The person has to say yes to it first.
    Confirm,
    /// Everything is stopped.
    Stopped,
    /// Too many at once, or too many today.
    Limit,
    /// The workflow, the run or the question is not there any more, or is
    /// over: ended, answered, out of time.
    Gone,
    /// Someone else has to answer it.
    NotYours,
    /// What was given cannot be used as the answer to this question, such as
    /// letters where a number is wanted.
    NotFitting,
    /// The press was used for something else.
    PressUsed,
    /// Sovra is starting up or shutting down, or could not take, read or save
    /// it just now. Pressing again may work.
    NotNow,
}

impl From<&StaysOff> for WhyNot {
    /// What a reason a workflow stays off asks of whoever shows it.
    fn from(reason: &StaysOff) -> Self {
        match reason {
            StaysOff::Changed => Self::Changed,
            StaysOff::ToFix { .. } | StaysOff::MoreToFix => Self::NotReady,
            StaysOff::NotTried
            | StaysOff::TryFailed
            | StaysOff::TryEndedEarly
            | StaysOff::CannotTry => Self::NotTried,
            StaysOff::SuggestionWaiting => Self::SuggestionWaiting,
        }
    }
}

impl From<DeskFailure> for WhyNot {
    fn from(failure: DeskFailure) -> Self {
        match failure {
            DeskFailure::Gone => Self::Gone,
            DeskFailure::NotDone => Self::NotNow,
        }
    }
}

/// Why something was not done, with nothing more to say about it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refused {
    pub kind: WhyNot,
    /// Why, in plain words.
    pub reason: String,
}

impl Refused {
    pub fn new(kind: WhyNot, reason: impl Into<String>) -> Self {
        Self {
            kind,
            reason: reason.into(),
        }
    }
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
    Try,
    FinishWait,
    OpenRun,
    ListRuns,
    MoreRuns,
    ListQuestions,
}

impl WorkflowCommand {
    pub const fn asked(&self) -> RunAsked {
        match self {
            Self::RunNow { .. } => RunAsked::Run,
            Self::StopRun { .. } => RunAsked::StopRun,
            Self::StopWorkflow { .. } => RunAsked::StopWorkflow,
            Self::StopEverything { .. } => RunAsked::StopEverything,
            Self::ResumeEverything { .. } => RunAsked::ResumeEverything,
            Self::Answer { .. } => RunAsked::Answer,
            Self::TryNow { .. } => RunAsked::Try,
            Self::FinishWaitNow { .. } => RunAsked::FinishWait,
            Self::OpenRun { .. } => RunAsked::OpenRun,
            Self::ListRuns { .. } => RunAsked::ListRuns,
            Self::MoreRuns { .. } => RunAsked::MoreRuns,
            Self::ListQuestions => RunAsked::ListQuestions,
        }
    }

    /// The refusal of this command, naming what it was about.
    pub fn refused(&self, kind: WhyNot, reason: impl Into<String>) -> RunRefusal {
        let (workflow, run, press) = match self {
            Self::RunNow {
                workflow, press, ..
            }
            | Self::TryNow {
                workflow, press, ..
            } => (Some(workflow.clone()), None, Some(press.clone())),
            Self::StopWorkflow { workflow, .. }
            | Self::ListRuns { workflow }
            | Self::MoreRuns { workflow, .. } => (Some(workflow.clone()), None, None),
            Self::StopRun { run, .. }
            | Self::Answer { run, .. }
            | Self::FinishWaitNow { run, .. }
            | Self::OpenRun { run } => (None, Some(run.clone()), None),
            Self::StopEverything { .. } | Self::ResumeEverything { .. } | Self::ListQuestions => {
                (None, None, None)
            }
        };
        RunRefusal {
            asked: self.asked(),
            kind,
            workflow,
            run,
            press,
            reason: reason.into(),
            to_fix: Vec::new(),
            new_to_agree: None,
        }
    }

    /// The refusal of a press of **Run** that starts nothing yet.
    pub fn not_yet(&self, not_yet: NotYet) -> RunRefusal {
        RunRefusal {
            to_fix: not_yet.to_fix,
            new_to_agree: not_yet.new_to_agree.map(|new| *new),
            ..self.refused(not_yet.kind, not_yet.reason)
        }
    }

    /// The refusal of this command for something a person can put right
    /// first, with what to fix.
    pub fn refused_until(&self, not_yet: NotTried) -> RunRefusal {
        RunRefusal {
            to_fix: not_yet.to_fix,
            ..self.refused(not_yet.kind, not_yet.reason)
        }
    }
}

/// Why something was not done. Nothing was started, stopped or answered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunRefusal {
    pub asked: RunAsked,
    pub kind: WhyNot,
    pub workflow: Option<WorkflowId>,
    /// The run it is about. For a press of **Run**, the one that had begun
    /// when a stop came, and was stopped at once.
    pub run: Option<RunId>,
    /// The press of **Run** or **Try it** it answers, when it answers one.
    pub press: Option<String>,
    /// Why, in plain words.
    pub reason: String,
    /// What to put right first, one sentence each, when the refusal is for
    /// something the person can fix. Empty otherwise.
    pub to_fix: Vec<String>,
    /// Set when all that is missing is the person's yes to what is new. The
    /// button asks with it, and sends the same press again with `agreed`.
    pub new_to_agree: Option<NewToAgree>,
}

// ---------------------------------------------------------------------------
// When a workflow may be run by hand
// ---------------------------------------------------------------------------

/// Why a press of **Run** starts nothing yet. Nothing was changed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotYet {
    pub kind: WhyNot,
    /// Why, in plain words.
    pub reason: String,
    /// What to fix, in the checker's words, at most [`MAX_TO_FIX_SHOWN`] and
    /// then a count of the rest.
    pub to_fix: Vec<String>,
    /// What the person has to say yes to first.
    pub new_to_agree: Option<Box<NewToAgree>>,
}

impl NotYet {
    pub fn plain(kind: WhyNot, reason: impl Into<String>) -> Self {
        Self {
            kind,
            reason: reason.into(),
            to_fix: Vec::new(),
            new_to_agree: None,
        }
    }
}

/// What a press of **Run** is judged by.
#[derive(Debug, Clone, Copy)]
pub struct RunFacts<'a> {
    /// The workflow the person is looking at.
    pub definition: &'a Definition,
    /// The checker's report on it. `None` for a version that is in use
    /// already: it was checked when it was put to use, and what is missing
    /// since then its run asks for when it gets there.
    pub report: Option<&'a Report>,
    /// What in it the person has not agreed to
    /// ([`WorkflowView::new_to_agree`](crate::workflow_desk::WorkflowView::new_to_agree)).
    pub new_to_agree: Option<&'a NewToAgree>,
    /// They were shown that, and said yes.
    pub agreed: bool,
    /// They chose to run now a workflow that starts by itself at a time.
    pub scheduled_too: bool,
}

/// Whether the person may run what they are looking at, now.
///
/// It is refused while the checker has something to fix, and asked about when
/// something in it is new to the person or when it also starts by itself. The
/// two questions are never both asked: what is new is the one that matters, and
/// a yes to it says that it is run now.
pub fn may_run_now(facts: &RunFacts<'_>) -> Result<(), NotYet> {
    let to_fix = facts.report.map(things_to_fix).unwrap_or_default();
    if !to_fix.is_empty() {
        return Err(NotYet {
            to_fix,
            ..NotYet::plain(WhyNot::NotReady, NOT_READY_TO_RUN)
        });
    }
    if let Some(new) = facts.new_to_agree {
        if facts.agreed {
            return Ok(());
        }
        return Err(NotYet {
            new_to_agree: Some(Box::new(new.clone())),
            ..NotYet::plain(WhyNot::Confirm, new.words())
        });
    }
    match facts.definition.when {
        When::AtATime { .. } if !facts.scheduled_too => {
            Err(NotYet::plain(WhyNot::Confirm, ASK_RUN_NOW_TOO))
        }
        When::AtATime { .. } | When::ByHand => Ok(()),
    }
}

/// What the checker wants fixed, in its own words: the first few, and then how
/// many more there are.
fn things_to_fix(report: &Report) -> Vec<String> {
    let errors = report.errors().count();
    let mut to_fix: Vec<String> = that_fit(report.errors(), MAX_TO_FIX_SHOWN)
        .into_iter()
        .map(|finding| finding.message.clone())
        .collect();
    match errors.saturating_sub(MAX_TO_FIX_SHOWN) {
        0 => {}
        1 => to_fix.push("There is 1 more thing to fix.".to_owned()),
        more => to_fix.push(format!("There are {more} more things to fix.")),
    }
    to_fix
}

/// Whether `press` can name one press of **Run** or of **Try it**.
pub fn press_is_sound(press: &str) -> bool {
    !press.trim().is_empty() && press.len() <= MAX_PRESS_BYTES
}

// ---------------------------------------------------------------------------
// When a workflow may be tried
// ---------------------------------------------------------------------------

/// Why a workflow was not tried, and what to put right first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotTried {
    pub kind: WhyNot,
    /// Why, in plain words.
    pub reason: String,
    /// What to fix, in the checker's words, at most [`MAX_TO_FIX_SHOWN`] and
    /// then a count of the rest.
    pub to_fix: Vec<String>,
}

/// Whether a test run of the workflow as it is now may start.
///
/// It is tried whether it is on or off. It is refused when what the person
/// is looking at (`seen`) is not the workflow as it is now (`working`), and
/// when the checker's `report` on it has errors: a workflow that is not
/// ready cannot be tried, and the refusal lists what to fix. It is refused as
/// well while `ask_first` holds anything ([`WorkflowView::ask_before_try`]): the
/// person has not said yes to that part of what the test run would do.
///
/// [`WorkflowView::ask_before_try`]: crate::workflow_desk::WorkflowView::ask_before_try
pub fn may_try_now(
    working: DefinitionHash,
    seen: DefinitionHash,
    report: &Report,
    ask_first: &[String],
) -> Result<(), NotTried> {
    if seen != working {
        return Err(NotTried {
            kind: WhyNot::Changed,
            reason: "This workflow has changed since you last looked at it. Look at it again, \
                     then start the test run."
                .to_owned(),
            to_fix: Vec::new(),
        });
    }
    let to_fix = things_to_fix(report);
    if to_fix.is_empty() {
        return match waits_for_a_yes(ask_first) {
            None => Ok(()),
            Some(reason) => Err(NotTried {
                kind: WhyNot::Confirm,
                reason,
                to_fix: Vec::new(),
            }),
        };
    }
    Err(NotTried {
        kind: WhyNot::NotReady,
        reason: "This workflow is not ready for a test run. Fix what is listed here first."
            .to_owned(),
        to_fix,
    })
}

/// The tries of one workflow there are already.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TriesSoFar {
    /// Started and not ended.
    pub going: usize,
    /// Started since the person's day began, ended or not.
    pub today: usize,
}

/// Whether one more try of a workflow may start beside those there are.
///
/// A try counts toward none of the workflow's own limits, so it has these of
/// its own: a button that is stuck, or a phone that sends the same thing over
/// and over, does not start them without end.
pub fn room_for_a_try(so_far: TriesSoFar) -> Result<(), Refused> {
    if so_far.going >= MAX_TRIES_AT_ONCE {
        return Err(Refused::new(
            WhyNot::Limit,
            format!(
                "{MAX_TRIES_AT_ONCE} test runs of this workflow are still going. Finish or stop \
                 one of them first."
            ),
        ));
    }
    if so_far.today >= MAX_TRIES_A_DAY {
        return Err(Refused::new(
            WhyNot::Limit,
            format!(
                "This workflow had {MAX_TRIES_A_DAY} test runs today, and that is the most in \
                 one day. Start one again tomorrow."
            ),
        ));
    }
    Ok(())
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
    /// A run is going and the workflow skips a new one meanwhile. It is on
    /// the list of starts that did not happen.
    Skipped,
    /// It did not start, and is on the list of starts that did not happen.
    NotRun {
        kind: WhyNot,
        /// Why, in plain words.
        why: String,
    },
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

    /// Why no run belongs to this press, as a kind. `None` when one does.
    pub const fn why_not(&self) -> Option<WhyNot> {
        match self {
            Self::Started { .. } | Self::Queued { .. } | Self::AlreadyStarted { .. } => None,
            Self::Skipped => Some(WhyNot::Limit),
            Self::NotRun { kind, .. } => Some(*kind),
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
            Self::NotRun { why, .. } => why.clone(),
        }
    }
}

/// What came of pressing **Try it**.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TryAnswer {
    /// The try has started.
    Started { run: RunId },
    /// This press already started a try. Nothing new was started.
    AlreadyStarted { run: RunId },
}

impl TryAnswer {
    /// The trial run this press belongs to.
    pub const fn run(&self) -> &RunId {
        match self {
            Self::Started { run } | Self::AlreadyStarted { run } => run,
        }
    }

    /// What happened, as the sentence a screen shows.
    pub fn words(&self) -> String {
        match self {
            Self::Started { .. } => "The test run has started. Nothing will be changed.".to_owned(),
            Self::AlreadyStarted { .. } => "This test run had already started.".to_owned(),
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

/// One run of the listed workflow, as a row.
#[expect(
    clippy::struct_excessive_bools,
    reason = "independent marks on a list row; one enum would mix unrelated states"
)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunRow {
    pub run: RunId,
    /// Where it stands or how it ended, in one sentence. For a try, the
    /// sentence reads rightly under the word "Simulated".
    pub status: String,
    /// Who or what started it, and from where; [`StartedBy::words_at`] says it.
    /// `None` only when the start of its history can no longer be read.
    pub started_by: Option<StartedBy>,
    pub started_at: Option<Timestamp>,
    /// When it ended, once it has. With `started_at` it says how long the
    /// run took, the time it waited for a person or its turn included.
    pub ended_at: Option<Timestamp>,
    /// Started and not ended.
    pub in_progress: bool,
    /// A try: a screen marks the row **Simulated**. It changed nothing.
    pub trial: bool,
    pub waiting_its_turn: bool,
    /// A question of this run waits for an answer.
    pub needs_you: bool,
}

impl RunRow {
    /// Where a list that ends with this row is carried on from.
    pub fn cursor(&self) -> Option<RunCursor> {
        Some(RunCursor {
            started_at: self.started_at?,
            run: self.run.clone(),
        })
    }

    /// Whether this row comes after `other` in a list: it started earlier,
    /// or at the same instant under a name that sorts first.
    fn is_after(&self, other: &Self) -> bool {
        (self.started_at, &self.run) < (other.started_at, &other.run)
    }
}

/// How the runs of one workflow stand, in one small row, so a list of
/// workflows can say it beside each of them. It is worked out from what is
/// kept beside each run. Only a newest run in progress that has more to say
/// of itself is read for it, so that one run has one sentence.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LatestRun {
    pub workflow: WorkflowId,
    /// Its newest run, a try included and marked: when it started, who or
    /// what started it, and where it stands or how it ended.
    pub last: RunRow,
    /// How many of its runs have started and not ended, tries and runs that
    /// wait their turn included. One is running now when this is not 0.
    pub going: usize,
    /// One of its runs waits for a person, which need not be the newest.
    pub needs_you: bool,
}

/// When one workflow starts by itself, in one small row. Only a workflow that
/// is on and starts at a set time has one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SetTimeRow {
    /// When it starts next; [`NextStart::words`] says it.
    pub next: NextStart,
    /// The newest start that did not happen; [`NotStarted::words`] says it.
    /// All that are kept are in [`WorkflowRuns::not_run`].
    pub not_started: Option<NotStarted>,
}

fn next_start(
    standing: &RunsStanding,
    set_times: &BTreeMap<WorkflowId, SetTimeRow>,
    workflow: &WorkflowId,
) -> Option<NextStart> {
    if standing.everything_stopped.is_some() {
        return None;
    }
    set_times.get(workflow).map(|row| row.next)
}

/// When each of these workflows starts next, in one sentence, for a screen
/// that has no clock of the person's to say it by. Empty while everything is
/// stopped, as [`RunsState::next_start`] is.
pub fn next_starts(
    standing: &RunsStanding,
    set_times: &BTreeMap<WorkflowId, SetTimeRow>,
    zone: &LocalZone,
    now: Timestamp,
) -> BTreeMap<WorkflowId, String> {
    set_times
        .keys()
        .filter_map(|workflow| {
            let next = next_start(standing, set_times, workflow)?;
            Some((workflow.clone(), next.words(zone, now)))
        })
        .collect()
}

/// A start that did not happen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotRunRow {
    /// When it was asked for. For a set time, when it was due.
    pub at: Timestamp,
    /// Why, in plain words.
    pub why: String,
}

/// The runs of one workflow.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkflowRuns {
    pub workflow: WorkflowId,
    /// Its runs, the newest first, tries included and marked, ended ones
    /// too. One page as it is sent, at most [`MAX_RUNS_SHOWN`]; as a screen
    /// keeps it, every page asked for, at most [`MAX_RUNS_KEPT`].
    pub runs: Vec<RunRow>,
    /// How many older runs there are after the last one in `runs`: "and 240
    /// older".
    pub older: u64,
    /// Starts that did not happen, the newest first, at most
    /// [`MAX_NOT_RUN_SHOWN`].
    pub not_run: Vec<NotRunRow>,
}

impl WorkflowRuns {
    /// What [`WorkflowCommand::MoreRuns`] is asked with for the next page.
    /// `None` when there is nothing more to ask for: nothing is older, or
    /// the list already holds the [`MAX_RUNS_KEPT`] it can, and `older` then
    /// only counts the rest.
    pub fn cursor(&self) -> Option<RunCursor> {
        if self.older == 0 || self.runs.len() >= MAX_RUNS_KEPT {
            return None;
        }
        self.runs.last().and_then(RunRow::cursor)
    }

    /// Takes in the newest page again, sent because something changed, and
    /// keeps the older pages a screen had already asked for.
    ///
    /// They are kept only when the two lists meet: a run of the new page was
    /// already here. When none was, more runs have started since than a page
    /// holds, and the ones between would be left out without a word, so the
    /// list starts again from the new page.
    fn refresh(&mut self, mut newest: Self) {
        newest.runs.truncate(MAX_RUNS_SHOWN);
        newest.not_run.truncate(MAX_NOT_RUN_SHOWN);
        if newest.workflow != self.workflow {
            *self = newest;
            return;
        }
        let meet = self
            .runs
            .first()
            .is_some_and(|first| newest.runs.iter().any(|row| row.run == first.run));
        // Everything that comes after the new page's last row was on a later
        // page, and is still what it was.
        let kept: Vec<RunRow> = match newest.runs.last() {
            Some(last) if meet => std::mem::take(&mut self.runs)
                .into_iter()
                .filter(|row| row.is_after(last))
                .collect(),
            Some(_) | None => Vec::new(),
        };
        let had = u64::try_from(kept.len()).unwrap_or(u64::MAX);
        newest.older = newest.older.saturating_sub(had);
        newest.runs.extend(kept);
        *self = newest;
        self.bound();
    }

    /// Adds the page that comes after `after`. `last` says nothing older is
    /// left after it. A page that does not carry on from the last row here,
    /// because it came twice or the list started again meanwhile, adds
    /// nothing.
    fn add_page(&mut self, after: &RunCursor, rows: &[RunRow], last: bool) {
        if self.runs.last().and_then(RunRow::cursor).as_ref() != Some(after) {
            return;
        }
        self.runs.extend(rows.iter().take(MAX_RUNS_SHOWN).cloned());
        let added = u64::try_from(rows.len().min(MAX_RUNS_SHOWN)).unwrap_or(u64::MAX);
        // No run is ever taken out of the list, so what is older than this
        // page is what was older before, less the page.
        self.older = if last {
            0
        } else {
            self.older.saturating_sub(added).max(1)
        };
        self.bound();
    }

    /// Keeps at most [`MAX_RUNS_KEPT`] rows, and counts the rest as older.
    fn bound(&mut self) {
        let over = self.runs.len().saturating_sub(MAX_RUNS_KEPT);
        self.runs.truncate(MAX_RUNS_KEPT);
        self.older = self
            .older
            .saturating_add(u64::try_from(over).unwrap_or(u64::MAX));
    }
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
    /// Who or what started it, and from where; [`StartedBy::words_at`] says it.
    /// `None` only when the start of its history can no longer be read.
    pub started_by: Option<StartedBy>,
    pub started_at: Option<Timestamp>,
    /// When it ended, once it has. With `started_at` it says how long the
    /// run took, the time it waited for a person or its turn included.
    pub ended_at: Option<Timestamp>,
    pub waiting_its_turn: bool,
    /// Why the run's history cannot be trusted, when it cannot.
    pub damage: Option<String>,
    /// Why Sovra is doing nothing more with this run, when it is not.
    pub set_aside: Option<String>,
    /// A try: a screen heads the whole run **Simulated**, from its first
    /// step to its end. It changed nothing and sent nothing. A step that was
    /// shown and not done has the state `would_do`, and what it would do is
    /// in its [`StepView::would`]: the sentence, what it would be given and
    /// where each value will come from, what putting it back would do, and
    /// the answers it assumes. All of it is bounded by the core.
    pub trial: bool,
    /// For a try that has ended: whether it worked, and why not, one
    /// sentence each. `None` for a real run, a try still going, and a try
    /// whose copy of the workflow is gone.
    pub trial_result: Option<TrialResult>,
    /// For a try that has ended: what it did and did not check, one sentence
    /// of each kind, in the order to show them. Empty otherwise.
    pub trial_notes: Vec<TrialNote>,
}

/// The workflow a run was made from: the version it started with and keeps
/// to, whatever is changed later, or for a try the copy it is run on. A
/// screen draws an opened run from this and never from the workflow as it is
/// now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MadeFrom {
    Kept(Arc<Definition>),
    /// Sovra no longer has it, so the run has no picture and no steps to
    /// show, only how it ended. Why, in plain words.
    NotKept {
        words: String,
    },
}

impl MadeFrom {
    /// `definition` when it is still kept. `trial` says the run is a try,
    /// whose copy is kept for a while only.
    pub fn of(definition: Option<Arc<Definition>>, trial: bool) -> Self {
        definition.map_or_else(
            || Self::NotKept {
                words: if trial {
                    "Sovra no longer has the copy of the workflow this test run was made \
                     from, so it cannot show its steps. Start a test run again to see them."
                } else {
                    "Sovra no longer has the version of the workflow this run was made from, so \
                     it cannot show its steps."
                }
                .to_owned(),
            },
            Self::Kept,
        )
    }

    /// The workflow, when it is still kept.
    pub fn definition(&self) -> Option<&Definition> {
        match self {
            Self::Kept(definition) => Some(definition),
            Self::NotKept { .. } => None,
        }
    }
}

/// The action a question is about: what a yes lets through, or what the step
/// that went wrong was going to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CoveredRow {
    /// The action as a sentence with the real values in it. When there was
    /// no file to look at as this was asked, a full stop and a second
    /// sentence that says so.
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
    /// Which app is handed the answer, as a sentence to show beside the choices or the
    /// boxes: `Your answer goes to Notion.` `None` when none is, and for a yes or a no.
    pub answer_goes_to: Option<String>,
    /// Who may answer. A screen offers the buttons only when
    /// [`Who::Me`] is among them.
    pub who: Vec<Who>,
    /// Who is asked next when nobody answers in time. Empty when nobody is.
    pub asked_next: Vec<Who>,
    /// The hash an answer must name ([`WorkflowCommand::Answer`]).
    pub content: ContentHash,
    /// Asked while the workflow is being tried. A card and the bell say so
    /// ("Trying <title>"): the answer counts only for the try, and nothing
    /// is changed whatever it is.
    pub trial: bool,
    /// The chat its run talks in, where the question stands as a line
    /// ([`question_line_id`](crate::workflow_chat::question_line_id)). `None`
    /// when it stands in no chat, as in a try started from a page.
    pub chat: Option<String>,
}

/// What helps a person decide about a step that went wrong. It stands under
/// the question on every screen, a phone's included, in these words.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Advice {
    /// Nobody knows whether the step was done. The person can look, and then
    /// knows which answer is right: the one whose button reads `choose`.
    LookFirst { choose: String },
    /// The step is known not to have been done, and what it was going to do is
    /// shown beside the question.
    SameAgain,
}

impl Advice {
    pub fn words(&self) -> String {
        match self {
            Self::LookFirst { choose } => format!(
                "If you can, check whether it was done before you answer. If it was, choose \
                 \u{201c}{choose}\u{201d}."
            ),
            Self::SameAgain => "Trying again does exactly this once more.".to_owned(),
        }
    }
}

impl QuestionRow {
    /// The row for an open question of the workflow called `title`. `trial`
    /// says the run that asks is a try.
    pub fn of(open: &OpenWait, title: String, trial: bool, catalogue: &ActionCatalogue) -> Self {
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
        let went_wrong = matches!(kind, QuestionKind::Decision { .. });
        Self {
            run: open.run.clone(),
            workflow: open.workflow.clone(),
            title,
            wait: open.wait.wait.clone(),
            words: asked.words(),
            kind,
            covers: open.wait.covers.as_ref().map(|covered| CoveredRow {
                words: match open
                    .wait
                    .files
                    .as_ref()
                    .and_then(|files| told_of_its_file(covered, files, went_wrong))
                {
                    Some(told) => format!("{}. {told}", covered.words(catalogue)),
                    None => covered.words(catalogue),
                },
                places: covered.places(catalogue),
                cannot_be_undone: covered.class == EffectClass::Final,
                leaves_computer: covered.leaves_computer,
            }),
            expires_at: open.wait.expiry.map(|expiry| expiry.at),
            when_expired: open.wait.expiry.map(|expiry| expiry.then),
            answer_goes_to: None,
            who: open.wait.who.clone(),
            asked_next: Vec::new(),
            content: open.wait.content,
            trial,
            chat: None,
        }
    }

    /// Says which chat its run talks in.
    #[must_use]
    pub fn asked_in(mut self, chat: Option<String>) -> Self {
        self.chat = chat;
        self
    }

    /// Says where the answer goes in `definition`, the version its run keeps to.
    #[must_use]
    pub fn asked_by(mut self, definition: &Definition, catalogue: &ActionCatalogue) -> Self {
        let yours = self.who.contains(&Who::Me);
        self.answer_goes_to =
            answer_goes_to(definition, &self.wait.step, self.trial, yours, catalogue);
        self
    }

    /// Says who the workflow asks next when nobody answers this in time.
    #[must_use]
    pub fn then_asks(mut self, next: Vec<Who>) -> Self {
        self.asked_next = next;
        self
    }

    /// What helps to decide about a step that went wrong. `None` for a
    /// question of the workflow's own, and where there is nothing to say.
    pub fn advice(&self) -> Option<Advice> {
        let QuestionKind::Decision { choices } = &self.kind else {
            return None;
        };
        let offered = |wanted| choices.iter().find(|one| one.choice == wanted);
        match (offered(Choice::CarryOn), offered(Choice::TryAgain)) {
            (Some(carry_on), Some(_) | None) => Some(Advice::LookFirst {
                choose: carry_on.label.clone(),
            }),
            (None, Some(_)) => self.covers.is_some().then_some(Advice::SameAgain),
            (None, None) => None,
        }
    }

    /// Who may answer, in a sentence: `You or "Sam" can answer.`
    pub fn who_words(&self) -> String {
        let people = people_words(&self.who);
        match people.strip_prefix("you") {
            Some(rest) if self.who.first() == Some(&Who::Me) => format!("You{rest} can answer."),
            Some(_) | None => format!("{people} can answer."),
        }
    }

    /// What happens when nobody answers in time, in a sentence. `None` for a
    /// question that waits however long it takes.
    pub fn if_nobody_words(&self) -> Option<String> {
        Some(match self.when_expired? {
            WhenExpired::Refuse => "If nobody answers in time, the workflow stops.".to_owned(),
            WhenExpired::CarryOn => {
                "If nobody answers in time, it carries on without an answer.".to_owned()
            }
            WhenExpired::AskSomeoneElse => {
                let next = if self.asked_next.is_empty() {
                    "someone else".to_owned()
                } else {
                    people_words(&self.asked_next)
                };
                format!(
                    "If nobody answers in time, it asks {next}. If there is still no answer, the \
                     workflow stops."
                )
            }
        })
    }

    /// The name this question is kept under wherever one is needed: a bell
    /// item, a card. The same question read again has the same name.
    pub fn key(&self) -> String {
        format!("{}:{}", self.run, self.wait.key())
    }
}

/// One time a person stopped everything, while it is in force.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EverythingStopped {
    /// This stop's own name. It holds after a restart, and no other stop
    /// ever has it, so letting workflows run again names the stop it lifts
    /// ([`WorkflowCommand::ResumeEverything`]).
    pub stop: RunId,
    /// Who stopped everything. Only the person this Sovra belongs to can.
    pub by: Who,
    /// Where they were. `None` when what Sovra kept of this stop can no
    /// longer be read. It is in force all the same.
    pub from: Option<ActedFrom>,
}

impl EverythingStopped {
    /// Who stopped everything, and from where, in two sentences on one line.
    pub fn words(&self) -> String {
        let stopped = "Every workflow is stopped.";
        let Some(from) = &self.from else {
            return format!("{stopped} Sovra can no longer read where that was done.");
        };
        let who = match &self.by {
            Who::Me => "You".to_owned(),
            by @ Who::Person { .. } => people_words(std::slice::from_ref(by)),
        };
        let from = from
            .words()
            .map_or_else(String::new, |from| format!(", {from}"));
        format!("{stopped} {who} stopped them{from}.")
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
    /// The stop that is in force, while everything is stopped: the last one
    /// when it was done more than once.
    pub everything_stopped: Option<EverythingStopped>,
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
    /// How a press of **Try it** went.
    TryAnswered {
        workflow: WorkflowId,
        press: String,
        answer: TryAnswer,
    },
    /// The watched run as it stands now: the answer to
    /// [`WorkflowCommand::OpenRun`], and news of it afterwards.
    Run {
        run: Box<RunWatch>,
        /// The workflow the run was made from. It never changes, so it comes
        /// with the first of these for a run that is opened, and is `None`
        /// in the news that follows. [`RunsState`] keeps it meanwhile.
        made_from: Option<MadeFrom>,
    },
    /// How the runs of each workflow stand. Told once for every workflow when
    /// the part of Sovra that runs them is up, and after that only the rows
    /// that changed, a few times a second at most.
    Latest {
        /// At most [`MAX_LATEST_SHOWN`]. A workflow that never ran has none.
        rows: Vec<LatestRun>,
        /// These are the rows of every workflow: a row that is not among
        /// them is gone. Otherwise the others are as they were.
        all: bool,
    },
    /// Every workflow that is on and starts at a set time, and when it starts
    /// next. Told whole, when Sovra has worked it out and whenever something
    /// in it changed: a workflow that is not among them starts at no set
    /// time. At most [`MAX_LATEST_SHOWN`].
    SetTimes {
        rows: BTreeMap<WorkflowId, SetTimeRow>,
    },
    /// How runs stand that lines in chats are about: the answer to
    /// [`crate::Command::FollowWorkflowRuns`], and news of them afterwards.
    /// A run that has ended is not told of again.
    Followed {
        /// Those that changed since they were last told.
        rows: Vec<RunRow>,
        /// Sovra does not have these runs any more.
        gone: Vec<RunId>,
    },
    /// The newest page of the listed workflow's runs: the answer to
    /// [`WorkflowCommand::ListRuns`], and news of it afterwards.
    Runs { runs: Box<WorkflowRuns> },
    /// The page that comes after the one a screen has: the answer to
    /// [`WorkflowCommand::MoreRuns`].
    MoreRuns {
        workflow: WorkflowId,
        /// The run this page comes after, as it was asked for. A list that no
        /// longer ends there has no place for the page.
        after: RunCursor,
        /// At most [`MAX_RUNS_SHOWN`], the newest first.
        runs: Vec<RunRow>,
        /// Nothing older is left after these.
        last: bool,
    },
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
    /// An open question of a try was treated as unanswered, and the try went
    /// on as the workflow says it does when nobody answers.
    FinishedNow { run: RunId, wait: WaitId },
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
    /// The workflow a run was made from, and which run: see
    /// [`Self::made_from`].
    pub watched_from: Option<(RunId, MadeFrom)>,
    /// How the runs of each workflow that ever ran stand, at most
    /// [`MAX_LATEST_SHOWN`] of them.
    pub latest: BTreeMap<WorkflowId, LatestRun>,
    /// When each workflow that is on and starts at a set time starts next, at
    /// most [`MAX_LATEST_SHOWN`] of them.
    pub set_times: BTreeMap<WorkflowId, SetTimeRow>,
    pub questions: Vec<QuestionRow>,
    /// How many open questions are not in `questions`.
    pub more_questions: usize,
    /// How the last press of **Run** went.
    pub last_start: Option<(WorkflowId, String, StartAnswer)>,
    /// How the last press of **Try it** went.
    pub last_try: Option<(WorkflowId, String, TryAnswer)>,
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
            WorkflowEvent::TryAnswered {
                workflow,
                press,
                answer,
            } => {
                self.last_try = Some((workflow.clone(), press.clone(), answer.clone()));
                self.done();
            }
            WorkflowEvent::Run { run, made_from } => {
                if let Some(made_from) = made_from {
                    self.watched_from = Some((run.run.clone(), made_from.clone()));
                } else if self
                    .watched_from
                    .as_ref()
                    .is_some_and(|(of, _)| *of != run.run)
                {
                    // What is kept is another run's, and never shown for this.
                    self.watched_from = None;
                }
                self.watched = Some(run.clone());
            }
            WorkflowEvent::Latest { rows, all } => {
                if *all {
                    self.latest.clear();
                }
                for row in rows {
                    // One that is there already is always brought up to date.
                    if self.latest.len() < MAX_LATEST_SHOWN
                        || self.latest.contains_key(&row.workflow)
                    {
                        self.latest.insert(row.workflow.clone(), row.clone());
                    }
                }
            }
            WorkflowEvent::SetTimes { rows } => {
                self.set_times = rows
                    .iter()
                    .take(MAX_LATEST_SHOWN)
                    .map(|(workflow, row)| (workflow.clone(), *row))
                    .collect();
            }
            WorkflowEvent::Runs { runs } => {
                // The first page there is starts the list. A later one
                // replaces the newest page and keeps the older ones.
                let listed = self.listed.get_or_insert_with(|| {
                    Box::new(WorkflowRuns {
                        workflow: runs.workflow.clone(),
                        runs: Vec::new(),
                        older: 0,
                        not_run: Vec::new(),
                    })
                });
                listed.refresh((**runs).clone());
            }
            WorkflowEvent::MoreRuns {
                workflow,
                after,
                runs,
                last,
            } => {
                if let Some(listed) = &mut self.listed
                    && listed.workflow == *workflow
                {
                    listed.add_page(after, runs, *last);
                }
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
            // Lines in chats say it, and nothing else reads it.
            WorkflowEvent::Followed { .. } => {}
            WorkflowEvent::Stopped { .. }
            | WorkflowEvent::Resumed
            | WorkflowEvent::Answered { .. }
            | WorkflowEvent::FinishedNow { .. } => self.done(),
            WorkflowEvent::Refused(refusal) => self.refusal = Some(refusal.clone()),
            WorkflowEvent::Failed { message } => self.notice = Some(message.clone()),
        }
    }

    /// When `workflow` starts next by itself. `None` for one that starts at no
    /// set time or is off, and while everything is stopped: no time is the
    /// right one to name until workflows are let run again.
    pub fn next_start(&self, workflow: &WorkflowId) -> Option<NextStart> {
        next_start(&self.standing, &self.set_times, workflow)
    }

    /// The workflow the watched run was made from: what a screen draws it
    /// from. `None` while no run is watched.
    pub fn made_from(&self) -> Option<&MadeFrom> {
        let watched = self.watched.as_ref()?;
        self.watched_from
            .as_ref()
            .filter(|(run, _)| *run == watched.run)
            .map(|(_, made_from)| made_from)
    }

    /// Stops showing the watched run. Nothing is sent.
    pub fn close_run(&mut self) {
        self.watched = None;
        self.watched_from = None;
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
