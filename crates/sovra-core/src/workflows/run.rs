//! A run: a journal of what happened, the fold that reads it, and what to do next.
//!
//! A run is a list of [`JournalEntry`] values and nothing else. [`fold`] turns the
//! list into a [`RunState`]; [`next`] takes that state, the workflow and the
//! instant, and says what a driver must do now. Neither reads a clock or touches
//! storage, so a run can be stopped anywhere and picked up from its journal.
//!
//! No engine can promise that an outside effect happens exactly once: a crash can
//! land between the action and the saved result. What is safe then depends on the
//! call's [`EffectClass`], and the rule is enforced twice. [`next`] never asks
//! for a step that cannot be safely repeated to run again by itself, and the fold
//! refuses a journal entry that tries to.
//!
//! Every entry carries its own place in the journal. The database under the
//! journal repairs a damaged log by cutting it short without saying so, so a
//! journal with a missing entry is never acted on: the fold stops at the gap
//! and [`next`] refuses to go on.

use std::collections::BTreeMap;
use std::fmt;

use serde::{Deserialize, Serialize};

use super::WorkflowError;
use super::check::check;
use super::definition::{
    ANSWERED, APPROVED, AskKind, AskStep, CHOICE, Comparison, ConnectionKind, Definition,
    DefinitionHash, DoStep, IfStep, Input, Limits, OnExpiry, Overlap, Part, Reference, Step,
    StepId, StepPath, StopStep, Template, Value, WaitFor, WaitStep, Who, WorkflowId,
    canonical_json, text_id,
};
use super::effects::{ActionCatalogue, ActionFacts, ActionName, EffectClass, UndoDeclaration};
use super::summary::field_words;
use crate::Timestamp;
use crate::group::ContentHash;

text_id!(
    /// One run of a workflow. The driver makes it up; it must never be reused.
    RunId
);

text_id!(
    /// The stable name of the event that started a run: a message's own ID, a
    /// file's path and hash, a schedule's slot, one press of **Run**. The same
    /// event delivered twice has the same name, so it starts at most one run
    /// and its steps carry the same keys.
    TriggerEventId
);

impl TriggerEventId {
    /// One press of **Run**. `press` is made up once where the button is
    /// pressed, so a press that is delivered twice is still one press.
    pub fn by_hand(press: &str) -> Self {
        Self(format!("hand:{press}"))
    }

    /// The slot of a schedule: the moment the run was due.
    pub fn at_a_time(due_at: Timestamp) -> Self {
        Self(format!("slot:{}", due_at.0))
    }
}

/// The key a step's action carries so that doing it twice counts once. Every
/// try that might be the same action carries the same key.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct RepeatKey(pub ContentHash);

impl fmt::Debug for RepeatKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "RepeatKey({})", self.0.to_hex())
    }
}

impl fmt::Display for RepeatKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0.to_hex())
    }
}

/// The key for one step of the run that `trigger` started.
///
/// It is made from the event, the workflow and the step, and not from the run:
/// if the same event ever starts a second run, that run's steps carry the same
/// keys and a service that honours keys still acts once.
///
/// `fresh_starts` counts the earlier tries that are known not to have happened.
/// A try that follows a crash or silence keeps the count, and so the key: if the
/// first one did get through, the service sees the same key and does it once. A
/// try that follows a definite "this did not happen" is a new action and takes
/// a new key, because some services answer an old key with its old failure.
pub fn repeat_key(
    workflow: &WorkflowId,
    trigger: &TriggerEventId,
    path: &StepPath,
    fresh_starts: u32,
) -> RepeatKey {
    derive_key(
        "sovra workflow step key v2",
        workflow,
        trigger,
        path,
        fresh_starts,
    )
}

/// The key the undo of a step carries. One per step: putting a step back is
/// tried once, and a second delivery of it must count as the same action.
pub fn undo_key(workflow: &WorkflowId, trigger: &TriggerEventId, path: &StepPath) -> RepeatKey {
    derive_key("sovra workflow undo key v1", workflow, trigger, path, 0)
}

fn derive_key(
    context: &str,
    workflow: &WorkflowId,
    trigger: &TriggerEventId,
    path: &StepPath,
    fresh_starts: u32,
) -> RepeatKey {
    let mut hasher = blake3::Hasher::new_derive_key(context);
    // Each part is written with its length, so no two splits hash alike.
    let mut feed = |bytes: &[u8]| {
        hasher.update(&length(bytes.len()));
        hasher.update(bytes);
    };
    feed(workflow.as_str().as_bytes());
    feed(trigger.as_str().as_bytes());
    feed(&length(path.0.len()));
    for id in &path.0 {
        feed(id.as_str().as_bytes());
    }
    feed(&fresh_starts.to_le_bytes());
    RepeatKey(ContentHash(*hasher.finalize().as_bytes()))
}

fn length(count: usize) -> [u8; 8] {
    u64::try_from(count).unwrap_or(u64::MAX).to_le_bytes()
}

/// How a run came to start.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StartedBy {
    ByHand { by: Who },
    AtATime { due_at: Timestamp },
}

/// What a question is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WaitAbout {
    /// An **Ask me first** step. Round 2 is the question passed to someone else.
    Question { round: u32 },
    /// A try of a step that went wrong, and what to do about it.
    Trouble { attempt: u32 },
}

/// The name of one question in a run. Made from the step, so asking again after
/// a crash asks the same question and not a second one.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct WaitId {
    pub step: StepId,
    pub about: WaitAbout,
}

impl WaitId {
    pub fn question(step: &StepId, round: u32) -> Self {
        Self {
            step: step.clone(),
            about: WaitAbout::Question { round },
        }
    }

    pub fn trouble(step: &StepId, attempt: u32) -> Self {
        Self {
            step: step.clone(),
            about: WaitAbout::Trouble { attempt },
        }
    }

    /// One line of text for a store to keep this under.
    pub fn key(&self) -> String {
        match self.about {
            WaitAbout::Question { round } => format!("{}/ask/{round}", self.step),
            WaitAbout::Trouble { attempt } => format!("{}/trouble/{attempt}", self.step),
        }
    }
}

/// What a person can choose when a step went wrong.
///
/// **Put it back** joins these when running an undo is built; a step's declared
/// undo is already in its [`StepPlanned`] entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Choice {
    /// Run the step again.
    TryAgain,
    /// It did happen: go on to the next step. Offered only when no later step
    /// needs what this one would have given back.
    CarryOn,
    /// End the run as it is.
    LeaveIt,
}

impl Choice {
    pub fn label(self) -> &'static str {
        match self {
            Self::TryAgain => "Try again from here",
            Self::CarryOn => "It did happen: carry on",
            Self::LeaveIt => "Leave it",
        }
    }
}

/// Exactly what a person is shown and asked.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Asked {
    /// An **Ask me first** step, with its text already filled in.
    Question { text: String, answer: AskKind },
    /// Sovra started the action and never heard back, and it is not an action
    /// that is safe to do twice.
    CannotTell {
        action: ActionName,
        choices: Vec<Choice>,
    },
    /// The step did not work.
    Failed {
        action: ActionName,
        reason: String,
        choices: Vec<Choice>,
    },
}

impl Asked {
    /// The question in words.
    pub fn words(&self) -> String {
        match self {
            Self::Question { text, .. } => text.clone(),
            Self::CannotTell { .. } => {
                "Sovra cannot tell whether this happened. It was started, and no answer came back."
                    .to_owned()
            }
            Self::Failed { reason, .. } => format!("This step did not work. {reason}"),
        }
    }

    fn choices(&self) -> &[Choice] {
        match self {
            Self::Question { .. } => &[],
            Self::CannotTell { choices, .. } | Self::Failed { choices, .. } => choices,
        }
    }
}

/// A person's answer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Answer {
    Yes,
    /// No. The run stops, whatever kind of question it was.
    No,
    Choice {
        option: String,
    },
    Form {
        values: BTreeMap<String, Value>,
    },
    /// What to do about a step that went wrong.
    Decision {
        choice: Choice,
    },
}

/// What happens when a question runs out of time. Silence never counts as yes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WhenExpired {
    /// The answer is no and the run ends.
    Refuse,
    /// The run carries on without an answer.
    CarryOn,
    /// The question is passed to someone else, once.
    AskSomeoneElse,
}

/// When a question runs out of time, and what happens then.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Expiry {
    pub at: Timestamp,
    pub then: WhenExpired,
}

/// A question, as it is written to the journal: what is asked, the hash of
/// exactly that, who may answer, when it runs out of time and what happens
/// then. It is the whole record; nothing about a question is kept in memory.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WaitOpened {
    pub wait: WaitId,
    pub asked: Asked,
    /// The hash of everything else in this entry. An answer names it, so an
    /// answer given to one question can never be used for another.
    pub content: ContentHash,
    pub who: Vec<Who>,
    /// `None` only for a step that went wrong, which waits for a person
    /// however long that takes.
    pub expiry: Option<Expiry>,
}

impl WaitOpened {
    pub fn new(wait: WaitId, asked: Asked, who: Vec<Who>, expiry: Option<Expiry>) -> Self {
        let content = Self::content_of(&wait, &asked, &who, expiry);
        Self {
            wait,
            asked,
            content,
            who,
            expiry,
        }
    }

    /// When the question runs out of time, if it does.
    pub fn expires_at(&self) -> Option<Timestamp> {
        self.expiry.map(|expiry| expiry.at)
    }

    fn content_of(
        wait: &WaitId,
        asked: &Asked,
        who: &[Who],
        expiry: Option<Expiry>,
    ) -> ContentHash {
        let shown = canonical_json(&(wait, asked, who, expiry));
        let mut hasher = blake3::Hasher::new_derive_key("sovra workflow question v1");
        hasher.update(shown.as_bytes());
        ContentHash(*hasher.finalize().as_bytes())
    }

    fn is_sound(&self) -> bool {
        self.content == Self::content_of(&self.wait, &self.asked, &self.who, self.expiry)
    }
}

/// A **Wait** step's timer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TimerSet {
    pub step: StepId,
    pub due_at: Timestamp,
    /// The wait's own limit comes before the moment it was waiting for. When
    /// this timer fires the run stops and says so.
    pub cut_short: bool,
}

/// A moment a run is waiting for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TimerRef {
    /// A **Wait** step.
    Step { step: StepId },
    /// A question's time limit.
    Wait { wait: WaitId },
}

/// One try of a **Do** step, written before the action is called: what it is
/// about to do, with what, and under which key.
///
/// It already names the undo the action declares, so a crash straight after
/// the action cannot leave an effect with no recorded way back.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StepPlanned {
    pub step: StepId,
    pub path: StepPath,
    /// 1 for the first try.
    pub attempt: u32,
    pub key: RepeatKey,
    pub action: ActionName,
    pub connection: Option<ConnectionKind>,
    /// The inputs with every reference already looked up.
    pub inputs: BTreeMap<String, Value>,
    /// The class of this call, which can be stricter than its action's.
    pub class: EffectClass,
    pub leaves_computer: bool,
    pub undo: Option<UndoDeclaration>,
    /// When the driver stops waiting for the action.
    pub deadline: Timestamp,
}

/// Putting one step back, written before the undo action is called.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UndoStarted {
    pub step: StepId,
    pub key: RepeatKey,
    /// The undo action the step's own entry declared.
    pub action: ActionName,
    pub inputs: BTreeMap<String, Value>,
}

/// Which limit a run reached.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LimitHit {
    Steps,
    RunTime,
    Wait { step: StepId },
    CallsPerAction { action: ActionName },
    Sends,
}

impl LimitHit {
    pub fn words(&self) -> String {
        match self {
            Self::Steps => "It reached its limit on steps.".to_owned(),
            Self::RunTime => "It reached its time limit.".to_owned(),
            Self::Wait { .. } => "A wait reached its limit before its time came.".to_owned(),
            Self::CallsPerAction { .. } => {
                "It reached its limit on how often one action may be used.".to_owned()
            }
            Self::Sends => "It reached its limit on how much it may send.".to_owned(),
        }
    }
}

/// Why a run was stopped before its steps were done. A limit stops a run
/// exactly as a person does: nothing more is started, nothing is put back by
/// itself, and the run says which of the two it was.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StopReason {
    /// A person pressed **Stop**.
    ByPerson {
        by: Who,
    },
    Limit {
        limit: LimitHit,
    },
}

impl StopReason {
    pub fn words(&self) -> String {
        match self {
            Self::ByPerson { by } => format!("It was stopped by {}.", by.words()),
            Self::Limit { limit } => limit.words(),
        }
    }
}

/// How a run ended.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    /// Every step that should run has run.
    Done,
    /// A **Stop** step ended it.
    StoppedByStep {
        step: StepId,
        message: String,
    },
    /// A person pressed **Stop**, or a limit was reached.
    Stopped {
        why: StopReason,
    },
    /// A person answered no.
    Refused {
        step: StepId,
        by: Who,
    },
    /// Nobody answered in time, and silence counts as no.
    NobodyAnswered {
        step: StepId,
    },
    RefusedByGate {
        step: StepId,
        reason: String,
    },
    /// A step could not be done and the run was left as it is.
    Failed {
        step: StepId,
        reason: String,
    },
}

/// One thing that happened in a run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunEvent {
    Started {
        run: RunId,
        workflow: WorkflowId,
        /// The version the run keeps to, whatever is edited later.
        definition: DefinitionHash,
        /// The event that started it. A store lets one event start one run.
        trigger: TriggerEventId,
        input: BTreeMap<String, Value>,
        started_by: StartedBy,
        /// What each action the workflow names declared when the run started.
        /// An action missing here is treated as [`ActionFacts::UNKNOWN`].
        actions: BTreeMap<ActionName, ActionFacts>,
    },
    /// A newer driver took the run over. Tries left open by the old one are
    /// now known to be interrupted.
    Resumed,
    StepPlanned(StepPlanned),
    StepFinished {
        step: StepId,
        attempt: u32,
        result: Value,
    },
    /// The action answered: nothing was done.
    StepFailed {
        step: StepId,
        attempt: u32,
        reason: String,
    },
    /// No answer came back in time. It may or may not have happened.
    OutcomeUnknown {
        step: StepId,
        attempt: u32,
        reason: String,
    },
    /// The gate did not allow this try. The action was not called.
    RefusedByGate {
        step: StepId,
        attempt: u32,
        reason: String,
    },
    WaitOpened(WaitOpened),
    WaitAnswered {
        wait: WaitId,
        by: Who,
        answer: Answer,
        /// The [`WaitOpened::content`] the person was shown.
        content: ContentHash,
    },
    /// A question ran out of time.
    WaitExpired {
        wait: WaitId,
    },
    TimerSet(TimerSet),
    /// A **Wait** step's time has come.
    TimerFired {
        step: StepId,
    },
    UndoStarted(UndoStarted),
    /// The step was put back.
    UndoFinished {
        step: StepId,
    },
    /// The step could not be put back. It needs fixing by hand.
    UndoFailed {
        step: StepId,
        reason: String,
    },
    /// The run reached one of its limits and starts nothing more.
    LimitReached {
        limit: LimitHit,
    },
    /// A person pressed **Stop** and the run starts nothing more.
    Stopped {
        by: Who,
    },
    Finished {
        outcome: Outcome,
    },
}

impl RunEvent {
    /// Whether this may still be written once the run has ended: a take-over,
    /// and putting things back.
    fn may_follow_the_end(&self) -> bool {
        match self {
            Self::Resumed
            | Self::UndoStarted(_)
            | Self::UndoFinished { .. }
            | Self::UndoFailed { .. } => true,
            Self::Started { .. }
            | Self::StepPlanned(_)
            | Self::StepFinished { .. }
            | Self::StepFailed { .. }
            | Self::OutcomeUnknown { .. }
            | Self::RefusedByGate { .. }
            | Self::WaitOpened(_)
            | Self::WaitAnswered { .. }
            | Self::WaitExpired { .. }
            | Self::TimerSet(_)
            | Self::TimerFired { .. }
            | Self::LimitReached { .. }
            | Self::Stopped { .. }
            | Self::Finished { .. } => false,
        }
    }

    /// Why this may not be written once the run has been stopped, if it may
    /// not. A stopped run still takes in how an action already running ended.
    fn refused_once_stopped(&self) -> Option<WorkflowError> {
        match self {
            Self::LimitReached { .. } | Self::Stopped { .. } => {
                Some(WorkflowError::AlreadyStopping)
            }
            Self::StepPlanned(_)
            | Self::WaitOpened(_)
            | Self::WaitAnswered { .. }
            | Self::WaitExpired { .. }
            | Self::TimerSet(_)
            | Self::TimerFired { .. } => Some(WorkflowError::Stopped),
            Self::Started { .. }
            | Self::Resumed
            | Self::StepFinished { .. }
            | Self::StepFailed { .. }
            | Self::OutcomeUnknown { .. }
            | Self::RefusedByGate { .. }
            | Self::UndoStarted(_)
            | Self::UndoFinished { .. }
            | Self::UndoFailed { .. }
            | Self::Finished { .. } => None,
        }
    }
}

/// One line of a run's journal.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JournalEntry {
    /// Where this entry sits in its run's journal, counting from 0. Each entry
    /// carries its own number, so a journal that lost one is seen to be damaged.
    pub seq: u64,
    /// The owner counter of the driver that wrote it. A driver that starts
    /// takes a higher number than any before it, and an entry with a lower
    /// number than the run has already seen is refused.
    pub owner: u64,
    pub at: Timestamp,
    pub event: RunEvent,
}

/// How one try of a step ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AttemptOutcome {
    Finished {
        result: Value,
    },
    /// The action answered: nothing was done.
    Failed {
        reason: String,
    },
    /// No answer came back. It may or may not have happened.
    Unknown {
        reason: String,
    },
    /// The gate did not allow it. The action was not called.
    Refused {
        reason: String,
    },
}

/// One try of a step, as the journal has it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Attempt {
    pub planned: StepPlanned,
    /// The driver that planned it.
    pub owner: u64,
    pub at: Timestamp,
    /// `None` while the action is running, and for good if the driver died
    /// before it could write what happened.
    pub outcome: Option<AttemptOutcome>,
}

impl Attempt {
    /// Whether this try may have changed something: it finished, or nobody
    /// knows how it ended.
    fn may_have_happened(&self) -> bool {
        match &self.outcome {
            Some(AttemptOutcome::Finished { .. } | AttemptOutcome::Unknown { .. }) | None => true,
            Some(AttemptOutcome::Failed { .. } | AttemptOutcome::Refused { .. }) => false,
        }
    }
}

/// How putting a step back ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UndoEnd {
    PutBack,
    Failed { reason: String },
}

/// Putting one step back, as the journal has it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Undo {
    pub started: UndoStarted,
    /// The driver that started it.
    pub owner: u64,
    pub at: Timestamp,
    /// `None` while the undo is running, and for good if the driver died
    /// before it could write what happened.
    pub end: Option<UndoEnd>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum WaitEnd {
    Answered { by: Who, answer: Answer },
    Expired,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct WaitState {
    opened: WaitOpened,
    end: Option<WaitEnd>,
}

impl WaitState {
    fn decision(&self) -> Option<Choice> {
        match &self.end {
            Some(WaitEnd::Answered {
                answer: Answer::Decision { choice },
                ..
            }) => Some(*choice),
            Some(WaitEnd::Answered { .. } | WaitEnd::Expired) | None => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct TimerState {
    set: TimerSet,
    fired: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct RunHead {
    run: RunId,
    workflow: WorkflowId,
    definition: DefinitionHash,
    trigger: TriggerEventId,
    input: BTreeMap<String, Value>,
    started_by: StartedBy,
    started_at: Timestamp,
    actions: BTreeMap<ActionName, ActionFacts>,
}

/// A journal entry the fold did not accept, and why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rejected {
    /// Where the entry sits in the journal, counting from 0.
    pub position: u64,
    pub why: WorkflowError,
}

/// Where a run stands, for a person.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RunStatus {
    NotStarted,
    Running,
    /// An **Ask me first** is waiting for its answer.
    WaitingForAnswer {
        wait: WaitId,
    },
    /// A **Wait** step is waiting for its time.
    WaitingForTime {
        until: Timestamp,
    },
    /// A step went wrong and the run is parked until a person decides.
    /// `cannot_tell` is the case where Sovra does not know whether the step
    /// happened.
    NeedsPerson {
        wait: WaitId,
        cannot_tell: bool,
    },
    /// The run was stopped, by a person or by a limit, and is winding up.
    Stopping {
        why: StopReason,
    },
    Finished {
        outcome: Outcome,
    },
    /// Part of the run's history is missing. Sovra does nothing more with it.
    Damaged,
}

/// What a journal adds up to.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RunState {
    position: u64,
    owner: u64,
    head: Option<RunHead>,
    steps: BTreeMap<StepId, Vec<Attempt>>,
    waits: BTreeMap<WaitId, WaitState>,
    timers: BTreeMap<StepId, TimerState>,
    results: BTreeMap<StepId, Value>,
    undos: BTreeMap<StepId, Undo>,
    /// Tries, questions and waits started so far: what the step limit counts.
    activity: u32,
    sends: u32,
    halted: Option<StopReason>,
    finished: Option<Outcome>,
    rejected: Vec<Rejected>,
    damage: Option<WorkflowError>,
}

/// The state a journal adds up to. An entry that does not fit is left out and
/// listed in [`RunState::rejected`]; it never stops the fold. An entry that is
/// not the next one in the journal does stop it: see [`RunState::damage`].
pub fn fold(entries: &[JournalEntry]) -> RunState {
    let mut state = RunState::default();
    for entry in entries {
        // A refused entry is recorded in the state; nothing else is needed here.
        let _refused = state.apply(entry);
    }
    state
}

/// Reads a journal back from a store. `recorded` is how many entries the
/// store's own record of the run says were written.
///
/// Refuses a journal with a gap, and one that is shorter or longer than its
/// record: a run is never carried on from a history that lost an entry.
pub fn load(entries: &[JournalEntry], recorded: u64) -> Result<RunState, WorkflowError> {
    let state = fold(entries);
    if let Some(damage) = &state.damage {
        return Err(damage.clone());
    }
    if state.position != recorded {
        return Err(WorkflowError::JournalCutShort {
            recorded,
            found: state.position,
        });
    }
    Ok(state)
}

impl RunState {
    /// Takes in the next journal entry. An entry that does not fit changes
    /// nothing but [`Self::rejected`] and [`Self::position`]. An entry that is
    /// not numbered as the next one marks the journal as damaged, and nothing
    /// after it is taken in.
    pub fn apply(&mut self, entry: &JournalEntry) -> Result<(), WorkflowError> {
        if let Some(damage) = &self.damage {
            return Err(damage.clone());
        }
        if entry.seq != self.position {
            let damage = WorkflowError::JournalGap {
                expected: self.position,
                found: entry.seq,
            };
            self.damage = Some(damage.clone());
            return Err(damage);
        }
        let outcome = self.accept(entry);
        if let Err(why) = &outcome {
            self.rejected.push(Rejected {
                position: self.position,
                why: why.clone(),
            });
        }
        self.position += 1;
        outcome
    }

    /// Whether `entry` would be accepted as the next one. A driver or a store
    /// asks before it appends.
    pub fn check(&self, entry: &JournalEntry) -> Result<(), WorkflowError> {
        self.clone().apply(entry)
    }

    /// How many entries the journal holds, refused ones included: the number
    /// the next entry must carry.
    pub fn position(&self) -> u64 {
        self.position
    }

    /// The highest owner counter that has written to this run.
    pub fn owner(&self) -> u64 {
        self.owner
    }

    /// Why this journal cannot be trusted, when an entry is missing from it.
    pub fn damage(&self) -> Option<&WorkflowError> {
        self.damage.as_ref()
    }

    pub fn run_id(&self) -> Option<&RunId> {
        self.head.as_ref().map(|head| &head.run)
    }

    pub fn workflow(&self) -> Option<&WorkflowId> {
        self.head.as_ref().map(|head| &head.workflow)
    }

    /// The version of the workflow this run started with and keeps to.
    pub fn definition_hash(&self) -> Option<DefinitionHash> {
        self.head.as_ref().map(|head| head.definition)
    }

    /// The event that started this run.
    pub fn trigger(&self) -> Option<&TriggerEventId> {
        self.head.as_ref().map(|head| &head.trigger)
    }

    pub fn started_by(&self) -> Option<&StartedBy> {
        self.head.as_ref().map(|head| &head.started_by)
    }

    pub fn started_at(&self) -> Option<Timestamp> {
        self.head.as_ref().map(|head| head.started_at)
    }

    pub fn input(&self) -> Option<&BTreeMap<String, Value>> {
        self.head.as_ref().map(|head| &head.input)
    }

    pub fn outcome(&self) -> Option<&Outcome> {
        self.finished.as_ref()
    }

    /// Why the run was stopped, once a person or a limit has stopped it.
    pub fn stopped(&self) -> Option<&StopReason> {
        self.halted.as_ref()
    }

    /// Started and not finished: what a driver resumes when it starts.
    pub fn is_in_progress(&self) -> bool {
        self.head.is_some() && self.finished.is_none()
    }

    /// What `step` gave back, once it has.
    pub fn result_of(&self, step: &StepId) -> Option<&Value> {
        self.results.get(step)
    }

    /// Every try of `step`, oldest first.
    pub fn attempts(&self, step: &StepId) -> &[Attempt] {
        self.steps.get(step).map_or(&[], Vec::as_slice)
    }

    /// Questions waiting for an answer. A run that has ended waits for none.
    pub fn open_waits(&self) -> Vec<&WaitOpened> {
        if !self.is_in_progress() {
            return Vec::new();
        }
        self.waits
            .values()
            .filter(|wait| wait.end.is_none())
            .map(|wait| &wait.opened)
            .collect()
    }

    /// Every moment this run is waiting for: **Wait** steps and the time limits
    /// of open questions. A run that was stopped or has ended waits for none.
    pub fn pending_timers(&self) -> Vec<(TimerRef, Timestamp)> {
        if !self.is_in_progress() || self.halted.is_some() {
            return Vec::new();
        }
        let steps = self
            .timers
            .values()
            .filter(|timer| !timer.fired)
            .map(|timer| {
                (
                    TimerRef::Step {
                        step: timer.set.step.clone(),
                    },
                    timer.set.due_at,
                )
            });
        let questions = self.open_waits().into_iter().filter_map(|wait| {
            Some((
                TimerRef::Wait {
                    wait: wait.wait.clone(),
                },
                wait.expires_at()?,
            ))
        });
        steps.chain(questions).collect()
    }

    /// Entries the fold refused, in journal order.
    pub fn rejected(&self) -> &[Rejected] {
        &self.rejected
    }

    /// Steps Sovra cannot vouch for: the action was started, no result was ever
    /// written, it is not safe to repeat, and nobody has decided yet. True of a
    /// finished run too, so its history can say so.
    pub fn cannot_tell(&self) -> Vec<&StepId> {
        self.steps
            .iter()
            .filter(|(step, attempts)| {
                attempts.last().is_some_and(|last| {
                    self.is_lost(last)
                        && !last.planned.class.may_repeat()
                        && self.decision_on(step, last.planned.attempt).is_none()
                })
            })
            .map(|(step, _)| step)
            .collect()
    }

    /// How putting `step` back went, once it was started.
    pub fn undo_of(&self, step: &StepId) -> Option<&Undo> {
        self.undos.get(step)
    }

    /// Steps that were put back.
    pub fn put_back(&self) -> Vec<&StepId> {
        self.undos
            .iter()
            .filter(|(_, undo)| undo.end == Some(UndoEnd::PutBack))
            .map(|(step, _)| step)
            .collect()
    }

    /// Steps that need fixing by hand: putting them back failed, or was cut
    /// off by a crash so that nobody knows whether it happened.
    pub fn needs_fixing_by_hand(&self) -> Vec<&StepId> {
        self.undos
            .iter()
            .filter(|(_, undo)| match &undo.end {
                Some(UndoEnd::Failed { .. }) => true,
                Some(UndoEnd::PutBack) => false,
                None => undo.owner < self.owner,
            })
            .map(|(step, _)| step)
            .collect()
    }

    pub fn status(&self) -> RunStatus {
        if self.damage.is_some() {
            return RunStatus::Damaged;
        }
        if let Some(outcome) = &self.finished {
            return RunStatus::Finished {
                outcome: outcome.clone(),
            };
        }
        if self.head.is_none() {
            return RunStatus::NotStarted;
        }
        if let Some(why) = &self.halted {
            return RunStatus::Stopping { why: why.clone() };
        }
        if let Some(wait) = self.open_trouble() {
            return RunStatus::NeedsPerson {
                wait: wait.wait.clone(),
                cannot_tell: matches!(wait.asked, Asked::CannotTell { .. }),
            };
        }
        if let Some(wait) = self.open_waits().first() {
            return RunStatus::WaitingForAnswer {
                wait: wait.wait.clone(),
            };
        }
        self.timers
            .values()
            .find(|timer| !timer.fired)
            .map_or(RunStatus::Running, |timer| RunStatus::WaitingForTime {
                until: timer.set.due_at,
            })
    }

    fn open_trouble(&self) -> Option<&WaitOpened> {
        self.open_waits()
            .into_iter()
            .find(|wait| matches!(wait.wait.about, WaitAbout::Trouble { .. }))
    }

    /// A try the driver numbered `owner` planned and has not written the end
    /// of: the action may be running right now.
    fn in_flight_under(&self, owner: u64) -> Option<&Attempt> {
        self.steps
            .values()
            .filter_map(|attempts| attempts.last())
            .find(|last| last.outcome.is_none() && last.owner == owner)
    }

    fn in_flight(&self) -> Option<&Attempt> {
        self.in_flight_under(self.owner)
    }

    /// Whether Sovra never learnt how this try ended: an older driver planned
    /// it and wrote nothing more, or the action never answered.
    fn is_lost(&self, attempt: &Attempt) -> bool {
        match &attempt.outcome {
            None => attempt.owner < self.owner,
            Some(AttemptOutcome::Unknown { .. }) => true,
            Some(
                AttemptOutcome::Failed { .. }
                | AttemptOutcome::Finished { .. }
                | AttemptOutcome::Refused { .. },
            ) => false,
        }
    }

    fn decision_on(&self, step: &StepId, attempt: u32) -> Option<Choice> {
        self.waits
            .get(&WaitId::trouble(step, attempt))
            .and_then(WaitState::decision)
    }

    fn calls_of(&self, action: &ActionName) -> usize {
        self.steps
            .values()
            .flatten()
            .filter(|attempt| &attempt.planned.action == action)
            .count()
    }

    fn accept(&mut self, entry: &JournalEntry) -> Result<(), WorkflowError> {
        if entry.owner < self.owner {
            return Err(WorkflowError::StaleOwner);
        }
        let event = &entry.event;
        if self.head.is_none() {
            let RunEvent::Started {
                run,
                workflow,
                definition,
                trigger,
                input,
                started_by,
                actions,
            } = event
            else {
                return Err(WorkflowError::NotStarted);
            };
            self.head = Some(RunHead {
                run: run.clone(),
                workflow: workflow.clone(),
                definition: *definition,
                trigger: trigger.clone(),
                input: input.clone(),
                started_by: started_by.clone(),
                started_at: entry.at,
                actions: actions.clone(),
            });
            self.owner = entry.owner;
            return Ok(());
        }
        if self.finished.is_some() && !event.may_follow_the_end() {
            return Err(WorkflowError::RunFinished);
        }
        if self.halted.is_some()
            && let Some(why) = event.refused_once_stopped()
        {
            return Err(why);
        }
        match event {
            RunEvent::Started { .. } => return Err(WorkflowError::AlreadyStarted),
            RunEvent::Resumed => {
                // Taking over means a higher number; the same number is the
                // same driver and marks nothing.
                if entry.owner == self.owner {
                    return Err(WorkflowError::StaleOwner);
                }
            }
            RunEvent::StepPlanned(planned) => self.on_planned(planned, entry)?,
            RunEvent::StepFinished {
                step,
                attempt,
                result,
            } => {
                self.end_attempt(
                    step,
                    *attempt,
                    AttemptOutcome::Finished {
                        result: result.clone(),
                    },
                )?;
                self.results.insert(step.clone(), result.clone());
            }
            RunEvent::StepFailed {
                step,
                attempt,
                reason,
            } => self.end_attempt(
                step,
                *attempt,
                AttemptOutcome::Failed {
                    reason: reason.clone(),
                },
            )?,
            RunEvent::OutcomeUnknown {
                step,
                attempt,
                reason,
            } => self.end_attempt(
                step,
                *attempt,
                AttemptOutcome::Unknown {
                    reason: reason.clone(),
                },
            )?,
            RunEvent::RefusedByGate {
                step,
                attempt,
                reason,
            } => self.end_attempt(
                step,
                *attempt,
                AttemptOutcome::Refused {
                    reason: reason.clone(),
                },
            )?,
            RunEvent::WaitOpened(opened) => self.on_wait_opened(opened)?,
            RunEvent::WaitAnswered {
                wait,
                by,
                answer,
                content,
            } => self.on_answered(wait, by, answer, content, entry.at)?,
            RunEvent::WaitExpired { wait } => self.on_wait_expired(wait, entry.at)?,
            RunEvent::TimerSet(timer) => {
                if self.timers.contains_key(&timer.step) {
                    return Err(WorkflowError::TimerAlreadySet);
                }
                self.timers.insert(
                    timer.step.clone(),
                    TimerState {
                        set: timer.clone(),
                        fired: false,
                    },
                );
                self.activity = self.activity.saturating_add(1);
            }
            RunEvent::TimerFired { step } => {
                let timer = self
                    .timers
                    .get_mut(step)
                    .filter(|timer| !timer.fired)
                    .ok_or(WorkflowError::UnknownTimer)?;
                if entry.at < timer.set.due_at {
                    return Err(WorkflowError::TimerNotDue);
                }
                timer.fired = true;
            }
            RunEvent::UndoStarted(undo) => self.on_undo_started(undo, entry)?,
            RunEvent::UndoFinished { step } => self.end_undo(step, UndoEnd::PutBack)?,
            RunEvent::UndoFailed { step, reason } => self.end_undo(
                step,
                UndoEnd::Failed {
                    reason: reason.clone(),
                },
            )?,
            RunEvent::LimitReached { limit } => {
                self.halted = Some(StopReason::Limit {
                    limit: limit.clone(),
                });
            }
            RunEvent::Stopped { by } => {
                self.halted = Some(StopReason::ByPerson { by: by.clone() });
            }
            RunEvent::Finished { outcome } => {
                // A run does not end while its own driver is in the middle of
                // an action: how that action ended belongs in the history.
                if self.in_flight_under(entry.owner).is_some() {
                    return Err(WorkflowError::StepStillRunning);
                }
                // A stopped run ends as stopped, for the reason it was stopped,
                // and no other run does.
                let said = match outcome {
                    Outcome::Stopped { why } => Some(why),
                    Outcome::Done
                    | Outcome::StoppedByStep { .. }
                    | Outcome::Refused { .. }
                    | Outcome::NobodyAnswered { .. }
                    | Outcome::RefusedByGate { .. }
                    | Outcome::Failed { .. } => None,
                };
                if said != self.halted.as_ref() {
                    return Err(WorkflowError::OutOfTurn);
                }
                self.finished = Some(outcome.clone());
            }
        }
        self.owner = entry.owner;
        Ok(())
    }

    fn on_planned(
        &mut self,
        planned: &StepPlanned,
        entry: &JournalEntry,
    ) -> Result<(), WorkflowError> {
        let Some(head) = &self.head else {
            return Err(WorkflowError::NotStarted);
        };
        if planned.path.0.last() != Some(&planned.step) {
            return Err(WorkflowError::UnknownStep);
        }
        let attempts = self.attempts(&planned.step);
        if let Some(last) = attempts.last() {
            match &last.outcome {
                Some(AttemptOutcome::Finished { .. }) => {
                    return Err(WorkflowError::AlreadyHasResult);
                }
                // What the gate refused is not tried again in this run.
                Some(AttemptOutcome::Refused { .. }) => return Err(WorkflowError::OutOfTurn),
                None if last.owner == entry.owner => return Err(WorkflowError::StepStillRunning),
                Some(AttemptOutcome::Failed { .. } | AttemptOutcome::Unknown { .. }) | None => {}
            }
            let trouble = self
                .waits
                .get(&WaitId::trouble(&planned.step, last.planned.attempt));
            match trouble.map(|wait| (wait.end.is_none(), wait.decision())) {
                Some((true, _)) => return Err(WorkflowError::WaitingForPerson),
                Some((false, Some(Choice::TryAgain))) => {}
                Some((false, Some(Choice::CarryOn | Choice::LeaveIt) | None)) => {
                    return Err(WorkflowError::OutOfTurn);
                }
                // Nobody was asked. Only an action that is safe to do twice
                // may run again by itself.
                None if last.planned.class.may_repeat() => {}
                None => return Err(WorkflowError::NeedsPerson),
            }
        }
        let expected = u32::try_from(attempts.len())
            .unwrap_or(u32::MAX)
            .saturating_add(1);
        if planned.attempt != expected {
            return Err(WorkflowError::OutOfTurn);
        }
        let key = repeat_key(
            &head.workflow,
            &head.trigger,
            &planned.path,
            fresh_starts(attempts),
        );
        if planned.key != key {
            return Err(WorkflowError::WrongKey);
        }
        // A try may be written as stricter than its action declared, when the
        // driver has learnt something about this call. Never as milder.
        let unknown = ActionFacts::UNKNOWN;
        let facts = head.actions.get(&planned.action).unwrap_or(&unknown);
        if planned.class < facts.class_of_call(&planned.inputs)
            || (facts.leaves_computer && !planned.leaves_computer)
        {
            return Err(WorkflowError::ClassTooMild);
        }
        if planned.undo != facts.undo_of_call(planned.class) {
            return Err(WorkflowError::WrongUndo);
        }
        self.steps
            .entry(planned.step.clone())
            .or_default()
            .push(Attempt {
                planned: planned.clone(),
                owner: entry.owner,
                at: entry.at,
                outcome: None,
            });
        self.activity = self.activity.saturating_add(1);
        if planned.leaves_computer {
            self.sends = self.sends.saturating_add(1);
        }
        Ok(())
    }

    fn end_attempt(
        &mut self,
        step: &StepId,
        attempt: u32,
        outcome: AttemptOutcome,
    ) -> Result<(), WorkflowError> {
        if self.waits.contains_key(&WaitId::trouble(step, attempt)) {
            return Err(WorkflowError::WaitingForPerson);
        }
        let last = self
            .steps
            .get_mut(step)
            .and_then(|attempts| attempts.last_mut())
            .ok_or(WorkflowError::UnknownStep)?;
        if last.planned.attempt != attempt {
            return Err(WorkflowError::OutOfTurn);
        }
        if last.outcome.is_some() {
            return Err(WorkflowError::AlreadyHasResult);
        }
        last.outcome = Some(outcome);
        Ok(())
    }

    fn on_wait_opened(&mut self, opened: &WaitOpened) -> Result<(), WorkflowError> {
        if self.waits.contains_key(&opened.wait) {
            return Err(WorkflowError::AlreadyAsked);
        }
        if !opened.is_sound() {
            return Err(WorkflowError::ContentChanged);
        }
        let step = &opened.wait.step;
        match (opened.wait.about, &opened.asked) {
            (WaitAbout::Question { round }, Asked::Question { .. }) => {
                // A round follows the one before it running out of time.
                let earlier = round.checked_sub(1).ok_or(WorkflowError::OutOfTurn)?;
                let follows = earlier == 0
                    || self
                        .waits
                        .get(&WaitId::question(step, earlier))
                        .is_some_and(|wait| wait.end == Some(WaitEnd::Expired));
                // Every question a workflow asks has a time limit.
                if !follows || opened.expiry.is_none() {
                    return Err(WorkflowError::OutOfTurn);
                }
                self.activity = self.activity.saturating_add(1);
            }
            (WaitAbout::Trouble { attempt }, Asked::CannotTell { .. } | Asked::Failed { .. }) => {
                // Only a person can say what happened: this one never times out.
                if opened.expiry.is_some() {
                    return Err(WorkflowError::OutOfTurn);
                }
                let last = self
                    .attempts(step)
                    .last()
                    .ok_or(WorkflowError::UnknownStep)?;
                let went_wrong = match &last.outcome {
                    None => last.owner < self.owner,
                    Some(AttemptOutcome::Failed { .. } | AttemptOutcome::Unknown { .. }) => true,
                    Some(AttemptOutcome::Finished { .. } | AttemptOutcome::Refused { .. }) => false,
                };
                if last.planned.attempt != attempt || !went_wrong {
                    return Err(WorkflowError::OutOfTurn);
                }
            }
            (WaitAbout::Question { .. }, Asked::CannotTell { .. } | Asked::Failed { .. })
            | (WaitAbout::Trouble { .. }, Asked::Question { .. }) => {
                return Err(WorkflowError::OutOfTurn);
            }
        }
        self.waits.insert(
            opened.wait.clone(),
            WaitState {
                opened: opened.clone(),
                end: None,
            },
        );
        Ok(())
    }

    fn on_answered(
        &mut self,
        wait: &WaitId,
        by: &Who,
        answer: &Answer,
        content: &ContentHash,
        at: Timestamp,
    ) -> Result<(), WorkflowError> {
        let state = self.waits.get_mut(wait).ok_or(WorkflowError::UnknownWait)?;
        match state.end {
            Some(WaitEnd::Answered { .. }) => return Err(WorkflowError::AlreadyAnswered),
            Some(WaitEnd::Expired) => return Err(WorkflowError::QuestionExpired),
            None => {}
        }
        let opened = &state.opened;
        if opened.expires_at().is_some_and(|expires| at >= expires) {
            return Err(WorkflowError::QuestionExpired);
        }
        if *content != opened.content {
            return Err(WorkflowError::ContentChanged);
        }
        if !opened.who.contains(by) {
            return Err(WorkflowError::NotAllowedToAnswer);
        }
        let result = answer_result(&opened.asked, answer).ok_or(WorkflowError::AnswerDoesNotFit)?;
        state.end = Some(WaitEnd::Answered {
            by: by.clone(),
            answer: answer.clone(),
        });
        match result {
            Given::Result(result) => {
                self.results.insert(wait.step.clone(), result);
            }
            Given::Nothing => {}
        }
        Ok(())
    }

    fn on_wait_expired(&mut self, wait: &WaitId, at: Timestamp) -> Result<(), WorkflowError> {
        let state = self.waits.get_mut(wait).ok_or(WorkflowError::UnknownWait)?;
        match state.end {
            Some(WaitEnd::Answered { .. }) => return Err(WorkflowError::AlreadyAnswered),
            Some(WaitEnd::Expired) => return Err(WorkflowError::QuestionExpired),
            None => {}
        }
        // A step that went wrong waits for a person however long that takes.
        let expires = state
            .opened
            .expires_at()
            .ok_or(WorkflowError::UnknownTimer)?;
        if at < expires {
            return Err(WorkflowError::TimerNotDue);
        }
        state.end = Some(WaitEnd::Expired);
        if let Asked::Question { answer, .. } = &state.opened.asked {
            self.results
                .insert(wait.step.clone(), unanswered_result(answer));
        }
        Ok(())
    }

    /// Putting a step back is written before the undo is called, as a step is.
    /// The fold checks that it is the undo the step's own entry declared, that
    /// the step may have happened, and that it is tried once.
    fn on_undo_started(
        &mut self,
        undo: &UndoStarted,
        entry: &JournalEntry,
    ) -> Result<(), WorkflowError> {
        let Some(head) = &self.head else {
            return Err(WorkflowError::NotStarted);
        };
        if self.undos.contains_key(&undo.step) {
            return Err(WorkflowError::AlreadyPutBack);
        }
        let attempts = self.attempts(&undo.step);
        let last = attempts.last().ok_or(WorkflowError::UnknownStep)?;
        if last.outcome.is_none() && last.owner == entry.owner {
            return Err(WorkflowError::StepStillRunning);
        }
        let declared = last
            .planned
            .undo
            .as_ref()
            .is_some_and(|declared| declared.action == undo.action);
        if !declared || !attempts.iter().any(Attempt::may_have_happened) {
            return Err(WorkflowError::NothingToPutBack);
        }
        if undo.key != undo_key(&head.workflow, &head.trigger, &last.planned.path) {
            return Err(WorkflowError::WrongKey);
        }
        self.undos.insert(
            undo.step.clone(),
            Undo {
                started: undo.clone(),
                owner: entry.owner,
                at: entry.at,
                end: None,
            },
        );
        Ok(())
    }

    fn end_undo(&mut self, step: &StepId, end: UndoEnd) -> Result<(), WorkflowError> {
        let undo = self
            .undos
            .get_mut(step)
            .ok_or(WorkflowError::NothingToPutBack)?;
        if undo.end.is_some() {
            return Err(WorkflowError::AlreadyPutBack);
        }
        undo.end = Some(end);
        Ok(())
    }
}

/// How many of these tries are known not to have happened: what the next
/// try's key is made from.
fn fresh_starts(attempts: &[Attempt]) -> u32 {
    let count = attempts
        .iter()
        .filter(|attempt| matches!(attempt.outcome, Some(AttemptOutcome::Failed { .. })))
        .count();
    u32::try_from(count).unwrap_or(u32::MAX)
}

/// What an answer that fits its question hands to the steps after it.
enum Given {
    Result(Value),
    /// A no, or a decision about a step that went wrong.
    Nothing,
}

/// What an answered question gives back to later steps, or `None` when the
/// answer does not fit what was asked. `Some(Given::Nothing)` is an answer that fits and
/// gives nothing back: a no, or a decision about a step.
fn answer_result(asked: &Asked, answer: &Answer) -> Option<Given> {
    let answered = (ANSWERED.to_owned(), Value::YesNo(true));
    match (asked, answer) {
        (Asked::Question { .. }, Answer::No) => Some(Given::Nothing),
        (
            Asked::Question {
                answer: AskKind::Approval,
                ..
            },
            Answer::Yes,
        ) => Some(Given::Result(Value::Record(BTreeMap::from([
            answered,
            (APPROVED.to_owned(), Value::YesNo(true)),
        ])))),
        (
            Asked::Question {
                answer: AskKind::Choice { options },
                ..
            },
            Answer::Choice { option },
        ) if options.contains(option) => Some(Given::Result(Value::Record(BTreeMap::from([
            answered,
            (CHOICE.to_owned(), Value::Text(option.clone())),
        ])))),
        (
            Asked::Question {
                answer: AskKind::Form { fields },
                ..
            },
            Answer::Form { values },
        ) if values.len() == fields.len()
            && fields.iter().all(|field| {
                values
                    .get(&field.name)
                    .is_some_and(|value| value.fits(&field.kind.shape()))
            }) =>
        {
            let mut record = values.clone();
            record.insert(answered.0, answered.1);
            Some(Given::Result(Value::Record(record)))
        }
        (
            asked @ (Asked::CannotTell { .. } | Asked::Failed { .. }),
            Answer::Decision { choice },
        ) if asked.choices().contains(choice) => Some(Given::Nothing),
        (
            Asked::Question { .. } | Asked::CannotTell { .. } | Asked::Failed { .. },
            Answer::Yes
            | Answer::No
            | Answer::Choice { .. }
            | Answer::Form { .. }
            | Answer::Decision { .. },
        ) => None,
    }
}

/// What a question gives back when it ran out of time: `answered` is "no".
fn unanswered_result(kind: &AskKind) -> Value {
    let mut record = BTreeMap::from([(ANSWERED.to_owned(), Value::YesNo(false))]);
    match kind {
        AskKind::Approval => {
            record.insert(APPROVED.to_owned(), Value::YesNo(false));
        }
        AskKind::Choice { .. } | AskKind::Form { .. } => {}
    }
    Value::Record(record)
}

/// `at` plus `ms`, never wrapping.
fn after(at: Timestamp, ms: u64) -> Timestamp {
    Timestamp(at.0.saturating_add(i64::try_from(ms).unwrap_or(i64::MAX)))
}

/// What a driver must do for a run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Effect {
    /// Append the entry, ask the gate, run the action with `planned.key`, then
    /// append `StepFinished`, `StepFailed` when it is known not to have
    /// happened, `OutcomeUnknown` when it is not known, or `RefusedByGate`.
    /// Give up waiting at `planned.deadline`.
    RunStep { planned: StepPlanned },
    /// Append the entry, then show the question wherever questions show.
    OpenWait { wait: WaitOpened },
    /// Append the entry and come back when it is due.
    SetTimer { timer: TimerSet },
    /// The time has come: append `TimerFired`.
    FireTimer { step: StepId },
    /// The question ran out of time: append `WaitExpired`.
    ExpireWait { wait: WaitId },
    /// The run reached a limit: append `LimitReached`. It then stops as if a
    /// person had pressed **Stop**.
    ReachLimit { limit: LimitHit },
    /// Append `Finished`.
    Finish { outcome: Outcome },
}

impl Effect {
    /// The journal entry this effect starts with.
    pub fn event(&self) -> RunEvent {
        match self {
            Self::RunStep { planned } => RunEvent::StepPlanned(planned.clone()),
            Self::OpenWait { wait } => RunEvent::WaitOpened(wait.clone()),
            Self::SetTimer { timer } => RunEvent::TimerSet(timer.clone()),
            Self::FireTimer { step } => RunEvent::TimerFired { step: step.clone() },
            Self::ExpireWait { wait } => RunEvent::WaitExpired { wait: wait.clone() },
            Self::ReachLimit { limit } => RunEvent::LimitReached {
                limit: limit.clone(),
            },
            Self::Finish { outcome } => RunEvent::Finished {
                outcome: outcome.clone(),
            },
        }
    }
}

/// The entry that starts a run of `definition`, for the event `trigger`.
/// Refused when the checker finds anything that blocks turning the workflow on.
pub fn start(
    definition: &Definition,
    catalogue: &ActionCatalogue,
    run: RunId,
    trigger: TriggerEventId,
    input: BTreeMap<String, Value>,
    started_by: StartedBy,
) -> Result<RunEvent, WorkflowError> {
    if let Some(finding) = check(definition, catalogue).errors().next() {
        return Err(WorkflowError::NotReady(finding.message.clone()));
    }
    Ok(RunEvent::Started {
        run,
        workflow: definition.id.clone(),
        definition: definition.hash(),
        trigger,
        input,
        started_by,
        actions: definition
            .actions()
            .into_iter()
            .map(|name| (name.clone(), catalogue.facts(name)))
            .collect(),
    })
}

/// What a driver counts before it starts a run that is due.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct StartLoad {
    /// Runs of this workflow that have started and not ended.
    pub in_progress: u32,
    /// Runs of this workflow already waiting their turn.
    pub queued: u32,
    /// Runs of this workflow started today, on the person's own calendar.
    pub started_today: u32,
}

/// Why a run that was due did not start and was not queued. It goes on a list
/// the person can see and run by hand; it is never dropped silently.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotRunReason {
    DailyLimit,
    QueueFull,
}

impl NotRunReason {
    pub fn words(self) -> &'static str {
        match self {
            Self::DailyLimit => "This workflow has reached its limit on runs for today.",
            Self::QueueFull => "Too many runs of this workflow are already waiting their turn.",
        }
    }
}

/// Whether a run that is due may start while others of the same workflow are
/// still going.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StartDecision {
    Start,
    /// It does not happen this time: the workflow is set to skip a run while
    /// one is going.
    Skip,
    /// It waits its turn.
    Queue,
    /// It is kept on the "not run" list.
    NotRun {
        why: NotRunReason,
    },
}

/// A workflow runs one at a time. What a second run does is the workflow's
/// own setting, inside the limits on runs per day and on how many may wait.
pub fn may_start(limits: &Limits, load: StartLoad) -> StartDecision {
    if load.started_today >= limits.runs_per_day {
        return StartDecision::NotRun {
            why: NotRunReason::DailyLimit,
        };
    }
    match (load.in_progress, limits.overlap) {
        (0, Overlap::Skip | Overlap::Queue) => StartDecision::Start,
        (_, Overlap::Skip) => StartDecision::Skip,
        (_, Overlap::Queue) if load.queued >= limits.queue_at_most => StartDecision::NotRun {
            why: NotRunReason::QueueFull,
        },
        (_, Overlap::Queue) => StartDecision::Queue,
    }
}

/// What a driver must do now for the run in `state`.
///
/// Empty means there is nothing to do until something changes: an action is
/// still running, a person has not answered, or a time has not come (see
/// [`wake_at`]). A step that has its result is never asked for again.
///
/// `definition` must be the version the run started with; a run ignores later
/// edits, and a different version is refused. A damaged journal is refused too.
pub fn next(
    state: &RunState,
    definition: &Definition,
    now: Timestamp,
) -> Result<Vec<Effect>, WorkflowError> {
    if let Some(damage) = &state.damage {
        return Err(damage.clone());
    }
    let Some(head) = &state.head else {
        return Ok(Vec::new());
    };
    if state.finished.is_some() {
        return Ok(Vec::new());
    }
    let got = definition.hash();
    if got != head.definition {
        return Err(WorkflowError::WrongDefinition {
            expected: head.definition,
            got,
        });
    }
    // The current driver is in the middle of an action. Whatever else is
    // true, the next thing to happen is that action's result.
    if state.in_flight().is_some() {
        return Ok(Vec::new());
    }
    // Stopped, by a person or by a limit: nothing more is started and nothing
    // is put back by itself.
    if let Some(why) = &state.halted {
        return Ok(vec![Effect::Finish {
            outcome: Outcome::Stopped { why: why.clone() },
        }]);
    }
    // Parked on a step that went wrong. The run's time limit does not close
    // it: only a person can say what happened.
    if state.open_trouble().is_some() {
        return Ok(Vec::new());
    }
    let deadline = after(head.started_at, definition.limits.run_time_ms);
    if now >= deadline {
        return Ok(vec![Effect::ReachLimit {
            limit: LimitHit::RunTime,
        }]);
    }
    let walk = Walk {
        state,
        head,
        definition,
        numbers: definition.numbers(),
        now,
        deadline,
    };
    Ok(match walk.sequence(&definition.steps, &[]) {
        Flow::Continue => vec![Effect::Finish {
            outcome: Outcome::Done,
        }],
        Flow::Halt(effects) => effects,
    })
}

/// The next moment at which [`next`] may have something new to say with no new
/// journal entry: a wait or a question's limit, an action's deadline, or the
/// run's own time limit. `None` when only a person or a result can move it on.
pub fn wake_at(state: &RunState, definition: &Definition) -> Option<Timestamp> {
    let head = state.head.as_ref()?;
    if state.finished.is_some() || state.damage.is_some() {
        return None;
    }
    let action = state.in_flight().map(|attempt| attempt.planned.deadline);
    if state.halted.is_some() {
        return action;
    }
    let timers = state.pending_timers().into_iter().map(|(_, due)| due);
    let run = state
        .open_trouble()
        .is_none()
        .then(|| after(head.started_at, definition.limits.run_time_ms));
    timers.chain(action).chain(run).min()
}

enum Flow {
    /// This part of the workflow is done; go on to what follows it.
    Continue,
    /// Stop walking: do these, or wait if there are none.
    Halt(Vec<Effect>),
}

fn finish(outcome: Outcome) -> Flow {
    Flow::Halt(vec![Effect::Finish { outcome }])
}

fn reach(limit: LimitHit) -> Flow {
    Flow::Halt(vec![Effect::ReachLimit { limit }])
}

/// Walks the tree from the top against what the journal already holds, and
/// stops at the first thing that is not done.
struct Walk<'a> {
    state: &'a RunState,
    head: &'a RunHead,
    definition: &'a Definition,
    numbers: BTreeMap<StepId, String>,
    now: Timestamp,
    deadline: Timestamp,
}

impl Walk<'_> {
    fn sequence(&self, steps: &[Step], around: &[StepId]) -> Flow {
        for step in steps {
            let mut path = around.to_vec();
            path.push(step.id().clone());
            let flow = match step {
                Step::Do(step) => self.do_step(step, StepPath(path)),
                Step::AskMeFirst(step) => self.ask_step(step),
                Step::If(step) => self.if_step(step, &path),
                Step::Wait(step) => self.wait_step(step),
                Step::Stop(step) => self.stop_step(step),
            };
            match flow {
                Flow::Continue => {}
                Flow::Halt(effects) => return Flow::Halt(effects),
            }
        }
        Flow::Continue
    }

    fn do_step(&self, step: &DoStep, path: StepPath) -> Flow {
        let attempts = self.state.attempts(&step.id);
        let Some(last) = attempts.last() else {
            return self.plan(step, path, attempts);
        };
        let reason = match &last.outcome {
            Some(AttemptOutcome::Finished { .. }) => return Flow::Continue,
            Some(AttemptOutcome::Refused { reason }) => {
                return finish(Outcome::RefusedByGate {
                    step: step.id.clone(),
                    reason: reason.clone(),
                });
            }
            Some(AttemptOutcome::Failed { reason }) => Some(reason.clone()),
            // No word at all, from this try or from a driver that died.
            Some(AttemptOutcome::Unknown { .. }) | None => None,
        };
        let class = last.planned.class;
        let wait = WaitId::trouble(&step.id, last.planned.attempt);
        if let Some(asked) = self.state.waits.get(&wait) {
            return match asked.decision() {
                Some(Choice::TryAgain) => self.plan(step, path, attempts),
                Some(Choice::CarryOn) => Flow::Continue,
                Some(Choice::LeaveIt) => finish(Outcome::Failed {
                    step: step.id.clone(),
                    reason: reason.unwrap_or_else(|| {
                        "Sovra could not tell whether this step happened, and it was left as it \
                         is."
                        .to_owned()
                    }),
                }),
                None => Flow::Halt(Vec::new()),
            };
        }
        let tries = usize::try_from(self.definition.limits.tries_per_step).unwrap_or(usize::MAX);
        if class.may_repeat() && attempts.len() < tries {
            return self.plan(step, path, attempts);
        }
        let action = step.action.clone();
        let asked = match reason {
            Some(reason) => Asked::Failed {
                action,
                reason,
                choices: vec![Choice::TryAgain, Choice::LeaveIt],
            },
            None if class.may_repeat() => Asked::Failed {
                action,
                reason: format!(
                    "Sovra tried {} times and no answer came back.",
                    attempts.len()
                ),
                choices: vec![Choice::TryAgain, Choice::LeaveIt],
            },
            // Not safe to do twice, and nobody knows whether it was done once:
            // it is never started again without a person.
            None => {
                let mut choices = vec![Choice::TryAgain];
                // Carrying on leaves this step with no result, so it is only
                // offered when nothing later needs one.
                if !self.definition.uses_result_of(&step.id) {
                    choices.push(Choice::CarryOn);
                }
                choices.push(Choice::LeaveIt);
                Asked::CannotTell { action, choices }
            }
        };
        Flow::Halt(vec![Effect::OpenWait {
            wait: WaitOpened::new(wait, asked, vec![Who::Me], None),
        }])
    }

    fn plan(&self, step: &DoStep, path: StepPath, attempts: &[Attempt]) -> Flow {
        let limits = &self.definition.limits;
        if self.state.activity >= limits.max_steps {
            return reach(LimitHit::Steps);
        }
        let calls = usize::try_from(limits.budgets.calls_per_action).unwrap_or(usize::MAX);
        if self.state.calls_of(&step.action) >= calls {
            return reach(LimitHit::CallsPerAction {
                action: step.action.clone(),
            });
        }
        let unknown = ActionFacts::UNKNOWN;
        let facts = self.head.actions.get(&step.action).unwrap_or(&unknown);
        if facts.leaves_computer && self.state.sends >= limits.budgets.sends_per_run {
            return reach(LimitHit::Sends);
        }
        let mut inputs = BTreeMap::new();
        for (name, input) in &step.inputs {
            match self.resolve(input) {
                Ok(value) => {
                    inputs.insert(name.clone(), value);
                }
                Err(reason) => {
                    return finish(Outcome::Failed {
                        step: step.id.clone(),
                        reason,
                    });
                }
            }
        }
        // Each value is checked against the input it fills at the moment it is
        // used, so a value that came from outside stops the step before it acts.
        for (name, spec) in &facts.inputs {
            let refusal = match inputs.get(name) {
                Some(value) => spec.refuses(value),
                None if spec.required => Some("it was not given".to_owned()),
                None => None,
            };
            if let Some(why) = refusal {
                return finish(Outcome::Failed {
                    step: step.id.clone(),
                    reason: format!(
                        "{} could not use its \"{}\": {why}.",
                        self.called(&step.id),
                        name.replace('_', " ")
                    ),
                });
            }
        }
        let attempt = u32::try_from(attempts.len())
            .unwrap_or(u32::MAX)
            .saturating_add(1);
        let key = repeat_key(
            &self.head.workflow,
            &self.head.trigger,
            &path,
            fresh_starts(attempts),
        );
        let class = facts.class_of_call(&inputs);
        Flow::Halt(vec![Effect::RunStep {
            planned: StepPlanned {
                step: step.id.clone(),
                path,
                attempt,
                key,
                action: step.action.clone(),
                connection: step.connection,
                inputs,
                class,
                leaves_computer: facts.leaves_computer,
                undo: facts.undo_of_call(class),
                deadline: after(self.now, limits.step_time_ms).min(self.deadline),
            },
        }])
    }

    fn ask_step(&self, step: &AskStep) -> Flow {
        let rounds: Vec<&WaitState> = (1..)
            .map_while(|round| self.state.waits.get(&WaitId::question(&step.id, round)))
            .collect();
        let Some(latest) = rounds.last() else {
            return self.ask(step, 1, &step.who, step.expires_after_ms);
        };
        match &latest.end {
            None => {
                let expired = latest
                    .opened
                    .expires_at()
                    .is_some_and(|expires| self.now >= expires);
                Flow::Halt(if expired {
                    vec![Effect::ExpireWait {
                        wait: latest.opened.wait.clone(),
                    }]
                } else {
                    Vec::new()
                })
            }
            Some(WaitEnd::Answered {
                answer: Answer::No,
                by,
            }) => finish(Outcome::Refused {
                step: step.id.clone(),
                by: by.clone(),
            }),
            Some(WaitEnd::Answered { .. }) => Flow::Continue,
            Some(WaitEnd::Expired) => match (&step.on_expiry, rounds.len()) {
                (OnExpiry::Skip, _) => Flow::Continue,
                (
                    OnExpiry::AskSomeoneElse {
                        who,
                        expires_after_ms,
                    },
                    1,
                ) => self.ask(step, 2, who, *expires_after_ms),
                (OnExpiry::Refuse | OnExpiry::AskSomeoneElse { .. }, _) => {
                    finish(Outcome::NobodyAnswered {
                        step: step.id.clone(),
                    })
                }
            },
        }
    }

    fn ask(&self, step: &AskStep, round: u32, who: &[Who], expires_after_ms: u64) -> Flow {
        if self.state.activity >= self.definition.limits.max_steps {
            return reach(LimitHit::Steps);
        }
        let text = match self.render(&step.question) {
            Ok(text) => text,
            Err(reason) => {
                return finish(Outcome::Failed {
                    step: step.id.clone(),
                    reason,
                });
            }
        };
        // The question passed to someone else is the last one: after it,
        // silence is a no.
        let then = match (&step.on_expiry, round) {
            (OnExpiry::Skip, _) => WhenExpired::CarryOn,
            (OnExpiry::AskSomeoneElse { .. }, 1) => WhenExpired::AskSomeoneElse,
            (OnExpiry::Refuse | OnExpiry::AskSomeoneElse { .. }, _) => WhenExpired::Refuse,
        };
        Flow::Halt(vec![Effect::OpenWait {
            wait: WaitOpened::new(
                WaitId::question(&step.id, round),
                Asked::Question {
                    text,
                    answer: step.answer.clone(),
                },
                who.to_vec(),
                Some(Expiry {
                    at: after(self.now, expires_after_ms),
                    then,
                }),
            ),
        }])
    }

    fn if_step(&self, step: &IfStep, path: &[StepId]) -> Flow {
        match self.holds(step) {
            Ok(true) => self.sequence(&step.then, path),
            Ok(false) => self.sequence(&step.otherwise, path),
            Err(reason) => finish(Outcome::Failed {
                step: step.id.clone(),
                reason,
            }),
        }
    }

    fn wait_step(&self, step: &WaitStep) -> Flow {
        let Some(timer) = self.state.timers.get(&step.id) else {
            if self.state.activity >= self.definition.limits.max_steps {
                return reach(LimitHit::Steps);
            }
            let (due_at, cut_short) = match step.wait {
                WaitFor::Duration { ms } => (after(self.now, ms), false),
                WaitFor::Until { at, at_most_ms } => {
                    let limit = after(self.now, at_most_ms);
                    if at > limit {
                        (limit, true)
                    } else {
                        (at, false)
                    }
                }
            };
            return Flow::Halt(vec![Effect::SetTimer {
                timer: TimerSet {
                    step: step.id.clone(),
                    due_at,
                    cut_short,
                },
            }]);
        };
        if !timer.fired {
            return Flow::Halt(if self.now >= timer.set.due_at {
                vec![Effect::FireTimer {
                    step: step.id.clone(),
                }]
            } else {
                Vec::new()
            });
        }
        if timer.set.cut_short {
            return reach(LimitHit::Wait {
                step: step.id.clone(),
            });
        }
        Flow::Continue
    }

    fn stop_step(&self, step: &StopStep) -> Flow {
        match self.render(&step.message) {
            Ok(message) => finish(Outcome::StoppedByStep {
                step: step.id.clone(),
                message,
            }),
            Err(reason) => finish(Outcome::Failed {
                step: step.id.clone(),
                reason,
            }),
        }
    }

    /// "Step 2.1", or the step's own name when it has no number.
    fn called(&self, step: &StepId) -> String {
        self.numbers
            .get(step)
            .map_or_else(|| format!("\"{step}\""), |number| format!("Step {number}"))
    }

    fn lookup(&self, reference: &Reference) -> Option<&Value> {
        self.state
            .results
            .get(&reference.step)?
            .at(&reference.field)
    }

    fn found(&self, reference: &Reference) -> Result<&Value, String> {
        self.lookup(reference).ok_or_else(|| {
            let from = self.numbers.get(&reference.step).map_or_else(
                || format!("\"{}\"", reference.step),
                |n| format!("step {n}"),
            );
            format!(
                "Sovra needed {} from {from}, and it was not there.",
                field_words(&reference.field)
            )
        })
    }

    fn resolve(&self, input: &Input) -> Result<Value, String> {
        match input {
            Input::Value(value) => Ok(value.clone()),
            Input::From(reference) => self.found(reference).cloned(),
            Input::Template(template) => self.render(template).map(Value::Text),
        }
    }

    /// Fills a template in. Only text, numbers and yes/no are put into text;
    /// nothing is evaluated.
    fn render(&self, template: &Template) -> Result<String, String> {
        let mut text = String::new();
        for part in &template.0 {
            match part {
                Part::Text(words) => text.push_str(words),
                Part::From(reference) => match self.found(reference)? {
                    Value::Text(words) => text.push_str(words),
                    Value::Number(number) => text.push_str(&number.words()),
                    Value::YesNo(yes) => text.push_str(if *yes { "yes" } else { "no" }),
                    Value::List(_) | Value::Record(_) => {
                        return Err(format!(
                            "Sovra could not put {} into a sentence, because it is not one \
                             piece of text.",
                            field_words(&reference.field)
                        ));
                    }
                },
            }
        }
        Ok(text)
    }

    fn holds(&self, step: &IfStep) -> Result<bool, String> {
        let left = self.lookup(&step.left);
        let mismatch = || "This \"If\" compares two different kinds of thing.".to_owned();
        match &step.test {
            // Nothing there counts as empty.
            Comparison::IsEmpty => Ok(match left {
                None => true,
                Some(Value::Text(text)) => text.trim().is_empty(),
                Some(Value::List(items)) => items.is_empty(),
                Some(Value::Record(fields)) => fields.is_empty(),
                Some(Value::Number(_) | Value::YesNo(_)) => false,
            }),
            Comparison::Equals { value } => Ok(*self.found(&step.left)? == self.resolve(value)?),
            Comparison::IsOneOf { values } => Ok(values.contains(self.found(&step.left)?)),
            Comparison::Contains { value } => {
                match (self.found(&step.left)?, self.resolve(value)?) {
                    (Value::Text(whole), Value::Text(part)) => {
                        Ok(whole.to_lowercase().contains(&part.to_lowercase()))
                    }
                    (Value::List(items), item) => Ok(items.contains(&item)),
                    (
                        Value::Text(_) | Value::Number(_) | Value::YesNo(_) | Value::Record(_),
                        Value::Text(_)
                        | Value::Number(_)
                        | Value::YesNo(_)
                        | Value::List(_)
                        | Value::Record(_),
                    ) => Err(mismatch()),
                }
            }
            Comparison::IsMoreThan { value } => {
                match (self.found(&step.left)?, self.resolve(value)?) {
                    (Value::Number(left), Value::Number(right)) => Ok(*left > right),
                    (
                        Value::Text(_)
                        | Value::Number(_)
                        | Value::YesNo(_)
                        | Value::List(_)
                        | Value::Record(_),
                        Value::Text(_)
                        | Value::Number(_)
                        | Value::YesNo(_)
                        | Value::List(_)
                        | Value::Record(_),
                    ) => Err(mismatch()),
                }
            }
        }
    }
}

#[cfg(test)]
mod tests;
