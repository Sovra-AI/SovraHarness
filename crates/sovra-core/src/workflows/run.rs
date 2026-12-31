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
//! Every entry carries its own place in the journal, the run it belongs to and
//! the hash of the entry before it. The database under the journal repairs a
//! damaged log by cutting it short without saying so, so a journal with a
//! missing, repeated, foreign or altered entry is never acted on: the fold
//! stops there and [`next`] refuses to go on.

use std::cell::OnceCell;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::sync::Arc;

use serde::{Deserialize, Serialize};

mod answered;
mod said;
pub use answered::{OwnAnswer, own_answer};
// What only a trial run has: see `trial.rs`.
mod trial;

pub use said::PersonSaid;
pub(super) use trial::WouldRecord;
pub use trial::{
    Assumed, Assumption, NotDone, StandIn, TrialAction, TrialFacts, Would, WouldAsk, WouldDo,
    WouldEnd, WouldStep, WouldWait,
};

use super::WorkflowError;
use super::acted_from::ActedFrom;
use super::builtin::{AI_ANSWER_MS, BuiltinAction};
use super::check::{check, place_noun};
use super::connected::only_looks;
use super::definition::{
    ANSWERED, APPROVED, AskKind, AskStep, CHOICE, Comparison, ConnectionKind, Definition,
    DefinitionHash, DoStep, IfStep, Input, Limits, MAX_ENTRY_BYTES, MAX_REASON_BYTES,
    MAX_RESULT_BYTES, MAX_SAID_BYTES, OnExpiry, Overlap, Part, Reference, Step, StepId, StepPath,
    StopStep, Template, Value, WaitFor, WaitStep, Who, WorkflowId, canonical_json, carried_out,
    text_id, unique_map,
};
use super::effects::{ActionCatalogue, ActionFacts, ActionName, EffectClass, UndoDeclaration};
use super::instruction::told_what_was_read;
use super::seen::FilesSeen;
use super::shown::{in_quotes, on_one_line};
use super::summary::{
    Called, MadeBy, REMOVED_STEP, capitalised, input_name_in, named_in, reference_words,
};
use super::timetable::{HeldUp, started_by_itself_words};
use crate::Timestamp;
use crate::group::ContentHash;
use crate::time_zone::LocalZone;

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
    /// One press of **Run**.
    ///
    /// `press` is a press id the caller mints **once, where the button is
    /// pressed** (on the screen or the phone that showed it), and carries
    /// unchanged through every hop and every retry. A press that is delivered
    /// twice is then still one press and starts one run. A press id minted
    /// where the press is *received* is new on every delivery, and the same
    /// press starts a run each time.
    pub fn by_hand(press: &str) -> Self {
        Self(format!("hand:{press}"))
    }

    /// The slot of a schedule: the moment the run was due.
    pub fn at_a_time(due_at: Timestamp) -> Self {
        Self(format!("slot:{}", due_at.0))
    }

    /// Whether this is the slot of a schedule.
    pub fn is_a_time(&self) -> bool {
        self.0.starts_with("slot:")
    }

    /// One press of **Try it**. `press` is minted once where the button is
    /// pressed, as for [`Self::by_hand`].
    ///
    /// A trial has names of its own, so the claim a store keeps for one is
    /// apart from every real run's: trying a workflow never uses up the
    /// event a real run would start on, and a real run never blocks a trial.
    /// The keys of a trial's steps are made from this name too, so no step
    /// of a trial carries the key a real run's step would.
    pub fn trying(press: &str) -> Self {
        Self(format!("{TRYING}{press}"))
    }

    /// Whether this is the name of a press of **Try it**. The journal takes
    /// such a name only from a trial run, and a trial run takes no other.
    pub fn is_trying(&self) -> bool {
        self.0.starts_with(TRYING)
    }
}

/// How the name of every press of **Try it** starts.
const TRYING: &str = "try:";

/// Which pass of the repeats around a step this is: one index for each
/// **For each** the step sits in, outermost first.
///
/// No kind of step repeats yet, so this is always empty today, and the fold
/// refuses an entry that says otherwise. It is in the stored form now so that
/// the history written today reads the same once **For each** exists. An
/// empty one is left out of the saved form.
#[derive(Debug, Clone, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Occurrence(pub Vec<u32>);

impl Occurrence {
    /// Not inside any repeat.
    pub fn is_top(&self) -> bool {
        self.0.is_empty()
    }

    /// Refuses a place inside a repeat, which no step has yet.
    fn must_be_top(&self) -> Result<(), WorkflowError> {
        if self.is_top() {
            Ok(())
        } else {
            Err(WorkflowError::NotInARepeat)
        }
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
/// It is made from the event, the workflow, the step and its place in any
/// repeat, and not from the run: if the same event ever starts a second run,
/// that run's steps carry the same keys and a service that honours keys still
/// acts once.
///
/// `fresh_starts` counts the tries that are known not to have happened **before
/// the first try that may have happened**. From that try on the key is frozen:
/// if it did get through, every later try must show the service the key it
/// already saw, or the action is done twice. Before it, a definite "this did
/// not happen" is followed by a new action with a new key, because some
/// services answer an old key with its old failure.
pub fn repeat_key(
    workflow: &WorkflowId,
    trigger: &TriggerEventId,
    path: &StepPath,
    occurrence: &Occurrence,
    fresh_starts: u32,
) -> RepeatKey {
    derive_key(
        "sovra workflow step key v3",
        workflow,
        trigger,
        path,
        occurrence,
        fresh_starts,
    )
}

/// The key the undo of a step carries. One per step and pass: putting a step
/// back is tried once, and a second delivery of it must count as the same
/// action.
pub fn undo_key(
    workflow: &WorkflowId,
    trigger: &TriggerEventId,
    path: &StepPath,
    occurrence: &Occurrence,
) -> RepeatKey {
    derive_key(
        "sovra workflow undo key v2",
        workflow,
        trigger,
        path,
        occurrence,
        0,
    )
}

fn derive_key(
    context: &str,
    workflow: &WorkflowId,
    trigger: &TriggerEventId,
    path: &StepPath,
    occurrence: &Occurrence,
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
    feed(&length(occurrence.0.len()));
    for index in &occurrence.0 {
        feed(&index.to_le_bytes());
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
    ByHand {
        by: Who,
        /// Where they pressed it. Left out of the saved form at this computer.
        #[serde(default, skip_serializing_if = "ActedFrom::is_this_computer")]
        from: ActedFrom,
        /// The chat they pressed it in, which is where the run talks. Left out
        /// of the saved form when there is none, so a run started before this
        /// was written down keeps the hash it has.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        chat: Option<String>,
    },
    AtATime {
        due_at: Timestamp,
        /// What kept Sovra from starting it then. Left out of the saved form
        /// when nothing did.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        held: Option<HeldUp>,
    },
}

/// The longest name a chat a run is started from may have.
const MAX_CHAT_NAME_BYTES: usize = 256;

impl StartedBy {
    /// The chat the run was started from. A name that no chat of Sovra's could
    /// have is read as none, whatever wrote it down.
    pub fn chat(&self) -> Option<&str> {
        match self {
            Self::ByHand { chat, .. } => chat.as_deref().filter(|chat| {
                !chat.is_empty()
                    && chat.len() <= MAX_CHAT_NAME_BYTES
                    && !chat.chars().any(char::is_control)
            }),
            Self::AtATime { .. } => None,
        }
    }

    /// Who or what started the run, and from where, in a sentence on one
    /// line: `You started it, from "Sam's phone".`
    pub fn words(&self) -> String {
        let said = match self {
            Self::ByHand { by, from, .. } => {
                let from = from
                    .words()
                    .map_or_else(String::new, |from| format!(", {from}"));
                match by {
                    Who::Me => format!("You started it{from}."),
                    Who::Person { .. } => format!("{} started it{from}.", named_in(by, "you")),
                }
            }
            Self::AtATime { .. } => "It started by itself.".to_owned(),
        };
        on_one_line(&said)
    }

    /// The same for a run that started at `started_at`, with the time on the
    /// person's clock. One that started by itself later than it was due says
    /// both times, and for one that is much later the likely reason.
    pub fn words_at(&self, started_at: Timestamp, zone: &LocalZone) -> String {
        match self {
            Self::ByHand { .. } => self.words(),
            Self::AtATime { due_at, held } => {
                started_by_itself_words(*due_at, *held, started_at, zone)
            }
        }
    }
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
    /// Which pass of the repeats around the step. Empty today.
    #[serde(default, skip_serializing_if = "Occurrence::is_top")]
    pub occurrence: Occurrence,
    pub about: WaitAbout,
}

impl WaitId {
    pub fn question(step: &StepId, round: u32) -> Self {
        Self {
            step: step.clone(),
            occurrence: Occurrence::default(),
            about: WaitAbout::Question { round },
        }
    }

    pub fn trouble(step: &StepId, attempt: u32) -> Self {
        Self {
            step: step.clone(),
            occurrence: Occurrence::default(),
            about: WaitAbout::Trouble { attempt },
        }
    }

    /// One line of text for a store to keep this under.
    pub fn key(&self) -> String {
        let mut place = self.step.to_string();
        // A step's name never holds "@", so a pass cannot be mistaken for one.
        for (index, pass) in self.occurrence.0.iter().enumerate() {
            place.push(if index == 0 { '@' } else { '.' });
            place.push_str(&pass.to_string());
        }
        match self.about {
            WaitAbout::Question { round } => format!("{place}/ask/{round}"),
            WaitAbout::Trouble { attempt } => format!("{place}/trouble/{attempt}"),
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
    /// The words on the button when nothing more needs saying. A question
    /// shows [`Asked::label_of`], which adds a warning where one is due.
    pub fn label(self) -> &'static str {
        match self {
            Self::TryAgain => "Try again from here",
            Self::CarryOn => "It did happen: carry on",
            Self::LeaveIt => "Leave it",
        }
    }
}

/// Why Sovra cannot tell whether a step happened.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Lost {
    /// The action was started and did not answer, and nobody said why. An
    /// earlier Sovra wrote this for every lost answer.
    NoAnswer,
    /// Sovra stopped while the action was running, and nobody could be asked
    /// about it.
    CutOff,
    /// It was started, and `reason` is why nobody can tell how it went: what
    /// the action answered, or what the runner found when it was asked.
    Unclear { reason: String },
    /// The latest try is known not to have happened, and an earlier try may
    /// have. `reason` is why the latest one did not work.
    EarlierTry { reason: String },
}

/// The exact action a question is about, with every input already looked up:
/// what a yes to it lets through, or, for a step that went wrong, what that
/// step was going to do and what trying again does.
///
/// It is written into the question, so a screen can show the person the real
/// thing (this message, to this person) beside the question's own words. It is
/// part of what the question's hash covers, and the step is compared with it
/// again at the moment it is started.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Covered {
    pub step: StepId,
    #[serde(default, skip_serializing_if = "Occurrence::is_top")]
    pub occurrence: Occurrence,
    pub action: ActionName,
    pub connection: Option<ConnectionKind>,
    #[serde(deserialize_with = "unique_map")]
    pub inputs: BTreeMap<String, Value>,
    /// The class of this call.
    pub class: EffectClass,
    pub leaves_computer: bool,
    /// The way back the action declares for this call.
    pub undo: Option<UndoDeclaration>,
    /// Only in a trial run: the inputs that rest on a step that was not
    /// really done, by name. What `inputs` holds for one of these is a
    /// stand-in and never real data. Empty in every real run, and left out
    /// of the saved form then.
    #[serde(
        default,
        skip_serializing_if = "BTreeMap::is_empty",
        deserialize_with = "unique_map"
    )]
    pub stand_ins: BTreeMap<String, StandIn>,
}

impl Covered {
    /// What `planned` would have had to be approved as.
    pub fn of(planned: &StepPlanned) -> Self {
        Self {
            step: planned.step.clone(),
            occurrence: planned.occurrence.clone(),
            action: planned.action.clone(),
            connection: planned.connection,
            inputs: planned.inputs.clone(),
            class: planned.class,
            leaves_computer: planned.leaves_computer,
            undo: planned.undo.clone(),
            // A step is only ever started on real values.
            stand_ins: BTreeMap::new(),
        }
    }
}

/// Exactly what a person is shown and asked.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Asked {
    /// An **Ask me first** step, with its text already filled in.
    Question { text: String, answer: AskKind },
    /// Sovra does not know whether the action happened, and it is not an
    /// action that is safe to do twice.
    CannotTell {
        action: ActionName,
        why: Lost,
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
            Self::CannotTell { why, .. } => {
                // Only a step that is not safe to do twice is asked about so.
                let cannot_tell = "Sovra cannot tell whether this happened.";
                let twice = "Trying again may do it twice.";
                match why {
                    Lost::NoAnswer => {
                        format!("{cannot_tell} It was started, and no answer came back. {twice}")
                    }
                    Lost::CutOff => format!(
                        "{cannot_tell} It was started, and Sovra stopped before it heard back. \
                         {twice}"
                    ),
                    Lost::Unclear { reason } => {
                        format!("{cannot_tell} {} {twice}", ended(reason))
                    }
                    Lost::EarlierTry { reason } => format!(
                        "{cannot_tell} An earlier try may have gone through. {twice} The last \
                         try did not work. {reason}"
                    ),
                }
            }
            Self::Failed { reason, .. } => format!("This step did not work. {reason}"),
        }
    }

    /// The words on the button for `choice` under this question. Trying again
    /// when the step may already have happened says what that risks.
    pub fn label_of(&self, choice: Choice) -> &'static str {
        match (self, choice) {
            (Self::CannotTell { .. }, Choice::TryAgain) => {
                "Try again. If it did happen, it may happen twice"
            }
            (Self::CannotTell { .. }, Choice::CarryOn | Choice::LeaveIt)
            | (
                Self::Question { .. } | Self::Failed { .. },
                Choice::TryAgain | Choice::CarryOn | Choice::LeaveIt,
            ) => choice.label(),
        }
    }

    fn choices(&self) -> &[Choice] {
        match self {
            Self::Question { .. } => &[],
            Self::CannotTell { choices, .. } | Self::Failed { choices, .. } => choices,
        }
    }
}

/// `reason` so that a sentence can follow it, however whoever gave it ended
/// it.
fn ended(reason: &str) -> String {
    let reason = reason.trim();
    if reason.ends_with(['.', '!', '?', '\u{2026}']) {
        reason.to_owned()
    } else {
        format!("{reason}.")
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
        #[serde(deserialize_with = "unique_map")]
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

/// A question, as it is written to the journal: what is asked, the action it
/// covers, the hash of exactly that, who may answer, when it runs out of time
/// and what happens then. It is the whole record; nothing about a question is
/// kept in memory.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WaitOpened {
    pub wait: WaitId,
    pub asked: Asked,
    /// The action a yes to this question lets through, when the question
    /// stands directly before a step that changes something. For a step that
    /// went wrong, the action that was tried, which is what **Try again** does
    /// once more. Show it to the person as it is: it is the real thing, not a
    /// description of it. A question about such a step that was asked before
    /// this was recorded has none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub covers: Option<Covered>,
    /// What was in the files of the step `covers` shows when the question was
    /// asked, for a step that is held to it ([`RunState::to_look_at`]). The
    /// step is handed it with the yes ([`ActionCall`](super::ActionCall)) and
    /// leaves any other file alone. A question that was asked before this was
    /// recorded has none, and holds its step to nothing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub files: Option<FilesSeen>,
    /// The hash of everything else in this entry, of the run it was asked in
    /// and of the workflow version that run keeps to. An answer names it, so
    /// an answer given to one question can never be used for another, in this
    /// run or in any other.
    pub content: ContentHash,
    pub who: Vec<Who>,
    /// `None` only for a step that went wrong, which waits for a person
    /// however long that takes.
    pub expiry: Option<Expiry>,
}

impl WaitOpened {
    /// A question asked in `run`, which keeps to the workflow version
    /// `definition`.
    pub fn new(
        run: &RunId,
        definition: DefinitionHash,
        wait: WaitId,
        asked: Asked,
        who: Vec<Who>,
        expiry: Option<Expiry>,
        covers: Option<Covered>,
    ) -> Self {
        Self::hashed(run, definition, wait, asked, who, expiry, covers, false)
    }

    /// A question asked in the trial run `run`.
    ///
    /// It is hashed apart from every question of a real run, whatever the
    /// two runs are called: an answer names the hash, so a yes given while
    /// trying a workflow can never be written into a real run, nor the other
    /// way round. The journal of a trial takes only questions made here, and
    /// the journal of a real run takes none of them.
    pub fn in_trial(
        run: &RunId,
        definition: DefinitionHash,
        wait: WaitId,
        asked: Asked,
        who: Vec<Who>,
        expiry: Option<Expiry>,
        covers: Option<Covered>,
    ) -> Self {
        Self::hashed(run, definition, wait, asked, who, expiry, covers, true)
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "every part of a question, as its two public makers take them"
    )]
    fn hashed(
        run: &RunId,
        definition: DefinitionHash,
        wait: WaitId,
        asked: Asked,
        who: Vec<Who>,
        expiry: Option<Expiry>,
        covers: Option<Covered>,
        trial: bool,
    ) -> Self {
        let mut opened = Self {
            wait,
            asked,
            covers,
            files: None,
            content: ContentHash([0; 32]),
            who,
            expiry,
        };
        opened.content = opened.content_in(run, definition, trial);
        opened
    }

    /// When the question runs out of time, if it does.
    pub fn expires_at(&self) -> Option<Timestamp> {
        self.expiry.map(|expiry| expiry.at)
    }

    fn content_in(&self, run: &RunId, definition: DefinitionHash, trial: bool) -> ContentHash {
        let shown = canonical_json(&(
            run,
            definition,
            &self.wait,
            &self.asked,
            &self.covers,
            &self.who,
            self.expiry,
        ));
        // Two contexts, so no question of a trial can hash as a question of
        // a real run does, even when everything written above is the same.
        let context = if trial {
            "sovra workflow trial question v1"
        } else {
            "sovra workflow question v2"
        };
        let mut hasher = blake3::Hasher::new_derive_key(context);
        hasher.update(shown.as_bytes());
        // After the end of the text above, so a question without this hashes
        // as it did before there was any.
        if let Some(files) = &self.files {
            hasher.update(canonical_json(files).as_bytes());
        }
        ContentHash(*hasher.finalize().as_bytes())
    }

    fn is_sound(&self, run: &RunId, definition: DefinitionHash, trial: bool) -> bool {
        self.content == self.content_in(run, definition, trial)
    }
}

/// A **Wait** step's timer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TimerSet {
    pub step: StepId,
    #[serde(default, skip_serializing_if = "Occurrence::is_top")]
    pub occurrence: Occurrence,
    pub due_at: Timestamp,
    /// The wait's own limit comes before the moment it was waiting for. When
    /// this timer fires the run stops and says so.
    pub cut_short: bool,
}

/// A moment a run is waiting for. A store keeps every one of them, so the run
/// is looked at again exactly when [`next`] has something new to say.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TimerRef {
    /// A **Wait** step.
    Step {
        step: StepId,
        #[serde(default, skip_serializing_if = "Occurrence::is_top")]
        occurrence: Occurrence,
    },
    /// A question's time limit.
    Wait { wait: WaitId },
    /// The moment a running action is given up on.
    StepDeadline {
        step: StepId,
        #[serde(default, skip_serializing_if = "Occurrence::is_top")]
        occurrence: Occurrence,
        attempt: u32,
    },
    /// The run's own time limit.
    RunTime,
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
    /// Which pass of the repeats around the step. Empty today.
    #[serde(default, skip_serializing_if = "Occurrence::is_top")]
    pub occurrence: Occurrence,
    /// 1 for the first try.
    pub attempt: u32,
    pub key: RepeatKey,
    pub action: ActionName,
    pub connection: Option<ConnectionKind>,
    /// The inputs with every reference already looked up.
    #[serde(deserialize_with = "unique_map")]
    pub inputs: BTreeMap<String, Value>,
    /// The class of this call, which can be stricter than its action's. A
    /// class a driver wrote for one try is kept by every later try.
    pub class: EffectClass,
    pub leaves_computer: bool,
    pub undo: Option<UndoDeclaration>,
    /// The answered question this try relies on, when a yes was needed. The
    /// fold checks that it was a yes, and a yes to exactly this.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approved_by: Option<WaitId>,
    /// When the driver stops waiting for the action.
    pub deadline: Timestamp,
}

/// Putting one step back, written before the undo action is called.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UndoStarted {
    pub step: StepId,
    #[serde(default, skip_serializing_if = "Occurrence::is_top")]
    pub occurrence: Occurrence,
    pub key: RepeatKey,
    /// The undo action the step's own entry declared.
    pub action: ActionName,
    #[serde(deserialize_with = "unique_map")]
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
            // The limit counts calls that leave this computer, look-ups
            // included, and not how much any one of them carries.
            Self::Sends => "It reached its limit on how many times it may send something out or \
                            look something up on another computer."
                .to_owned(),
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
        /// Where they pressed it.
        #[serde(default, skip_serializing_if = "ActedFrom::is_this_computer")]
        from: ActedFrom,
    },
    Limit {
        limit: LimitHit,
    },
}

impl StopReason {
    /// Why it was stopped, in a sentence on one line.
    pub fn words(&self) -> String {
        on_one_line(&self.said())
    }

    fn said(&self) -> String {
        match self {
            Self::ByPerson { by, from } => {
                let from = from
                    .words()
                    .map_or_else(String::new, |from| format!(", {from}"));
                match by {
                    Who::Me => format!("You stopped it{from}."),
                    Who::Person { .. } => {
                        format!("It was stopped by {}{from}.", named_in(by, "you"))
                    }
                }
            }
            Self::Limit { limit } => limit.words(),
        }
    }
}

/// Why a trial could not go on after Sovra was closed: the copy of the
/// workflow it was run on is kept in memory and nowhere else. Two sentences,
/// to stand after what became of the trial.
pub const TRIAL_COPY_GONE: &str = "Sovra was closed during this test run, and the copy of the \
                                   workflow it was made from was not kept. Start it again.";

/// The same as an earlier Sovra wrote it into the history of a trial.
const TRIAL_COPY_GONE_BEFORE: &str = "Sovra was closed while this was being tried, and the copy \
                                      of the workflow it was trying was not kept. Try it again.";

/// That a person said no, and that the run ended with it.
fn said_no_words(by: &Who, from: &ActedFrom) -> String {
    let from = from.words();
    match by {
        Who::Me => {
            let from = from.map_or_else(String::new, |from| format!(" {from}"));
            format!("You said no{from}, so it ended.")
        }
        Who::Person { .. } => {
            let from = from.map_or_else(String::new, |from| format!(", {from}"));
            format!("It ended because {} said no{from}.", named_in(by, "you"))
        }
    }
}

/// That a person said that `what` was done: "this", or one or more of the
/// steps of a run. Whoever reads it is told next that Sovra did not see it.
pub(super) fn said_done_words(by: &Who, from: Option<&ActedFrom>, what: &str) -> String {
    let from = from.and_then(ActedFrom::words);
    match by {
        Who::Me => {
            let from = from.map_or_else(String::new, |from| format!(" {from}"));
            format!("You said{from} that {what} done.")
        }
        Who::Person { .. } => {
            let from = from.map_or_else(String::new, |from| format!(", {from},"));
            format!("{} said{from} that {what} done.", named_in(by, "you"))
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
        /// Where they answered.
        #[serde(default, skip_serializing_if = "ActedFrom::is_this_computer")]
        from: ActedFrom,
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
    /// Sovra no longer has the version of the workflow this run keeps to, so
    /// it could not go on. No step is at fault.
    WorkflowGone,
    /// How a trial run ended. A trial ends as this and as nothing else, and
    /// no real run ever does, so whoever reads an outcome cannot take a
    /// trial for a run that did something.
    Trial {
        /// How it ended, as one of the outcomes above.
        end: Box<Self>,
        /// At how many steps a real run would have stopped for a fault or a
        /// limit, on any of the ways through that the trial showed.
        #[serde(default, skip_serializing_if = "is_zero")]
        would_stop_at: u32,
    },
}

#[expect(
    clippy::trivially_copy_pass_by_ref,
    reason = "serde hands a field to `skip_serializing_if` by reference"
)]
fn is_zero(count: &u32) -> bool {
    *count == 0
}

impl Outcome {
    /// A trial's outcome with the trial taken off, and any other outcome as
    /// it is: for whoever needs to know only how the walk ended.
    pub fn without_trial(&self) -> &Self {
        match self {
            Self::Trial { end, .. } => end,
            Self::Done
            | Self::StoppedByStep { .. }
            | Self::Stopped { .. }
            | Self::Refused { .. }
            | Self::NobodyAnswered { .. }
            | Self::RefusedByGate { .. }
            | Self::Failed { .. }
            | Self::WorkflowGone => self,
        }
    }

    /// Whether the run ended because its workflow was gone.
    ///
    /// Before there was an ending for that, a trial whose copy was not kept
    /// was written down as a step that could not be done, with no step named
    /// and [`TRIAL_COPY_GONE_BEFORE`] as the reason. A history that holds that says
    /// the same thing today.
    pub(super) fn is_workflow_gone(&self) -> bool {
        match self {
            Self::WorkflowGone => true,
            Self::Failed { step, reason } => {
                step.as_str().is_empty() && reason == TRIAL_COPY_GONE_BEFORE
            }
            Self::Trial { end, .. } => end.is_workflow_gone(),
            Self::Done
            | Self::StoppedByStep { .. }
            | Self::Stopped { .. }
            | Self::Refused { .. }
            | Self::NobodyAnswered { .. }
            | Self::RefusedByGate { .. } => false,
        }
    }

    /// Whether this is how a trial run ended.
    pub fn is_trial(&self) -> bool {
        matches!(self, Self::Trial { .. })
    }

    /// How a trial ended, in sentences that stand under the word
    /// "Simulated": each says that nothing was changed, and none says that
    /// a step ran. Who said no, or that nobody answered, is said once, by
    /// what the trial adds up to ([`trial_result`](super::trial_result)).
    fn trial_words(end: &Self, would_stop_at: u32) -> String {
        let nothing = "Nothing was changed.";
        let mut words = match end {
            Self::Done => format!("Finished. {nothing}"),
            Self::StoppedByStep { message, .. } => {
                format!("Finished. {nothing} It would say: {}.", in_quotes(message))
            }
            Self::Stopped { why } => match why {
                StopReason::ByPerson { .. } => format!("Stopped. {nothing}"),
                StopReason::Limit { limit } => format!(
                    "Stopped. {nothing} {} A real run would stop here too.",
                    limit.words()
                ),
            },
            Self::Refused { .. } | Self::NobodyAnswered { .. } => {
                format!("Ended early. {nothing}")
            }
            Self::RefusedByGate { reason, .. } => {
                format!("Ended because a step was not allowed. {reason} {nothing}")
            }
            Self::Failed { reason, .. } if !end.is_workflow_gone() => {
                format!("Ended because a step could not be done. {reason} {nothing}")
            }
            Self::Failed { .. } | Self::WorkflowGone => {
                format!("Ended before it was finished. {TRIAL_COPY_GONE} {nothing}")
            }
            // The journal never takes one trial ending inside another.
            Self::Trial {
                end,
                would_stop_at: inner,
            } => return Self::trial_words(end, would_stop_at.max(*inner)),
        };
        match would_stop_at {
            0 => {}
            1 => words.push_str(" A real run would stop at 1 step."),
            many => {
                words.push_str(" A real run would stop at ");
                words.push_str(&many.to_string());
                words.push_str(" steps.");
            }
        }
        words
    }

    /// How the run ended, in one or two sentences a person can read, on one
    /// line. The message of a **Stop** and the reason a step gave can hold
    /// what a step read; the whole of either is in the outcome itself.
    pub fn words(&self) -> String {
        on_one_line(&self.said())
    }

    fn said(&self) -> String {
        match self {
            Self::Trial { end, would_stop_at } => Self::trial_words(end, *would_stop_at),
            Self::Done => "It finished. Every step that should run has run.".to_owned(),
            Self::StoppedByStep { message, .. } => {
                format!("It finished and said: {}.", in_quotes(message))
            }
            Self::Stopped { why } => match why {
                // Who stopped it already says that it was stopped.
                StopReason::ByPerson { .. } => why.words(),
                StopReason::Limit { .. } => format!("It was stopped. {}", why.words()),
            },
            Self::Refused { by, from, .. } => said_no_words(by, from),
            Self::NobodyAnswered { .. } => {
                "It ended because nobody answered in time, and no answer counts as a no.".to_owned()
            }
            Self::RefusedByGate { reason, .. } => {
                format!("It ended because a step was not allowed. {reason}")
            }
            Self::Failed { reason, .. } => {
                format!("It ended because a step could not be done. {reason}")
            }
            Self::WorkflowGone => {
                "It ended because Sovra no longer has the version of the workflow it started with."
                    .to_owned()
            }
        }
    }
}

/// One thing that happened in a run.
///
/// Every event that names a step also says which pass of the repeats around
/// that step it belongs to (see [`Occurrence`]). It is empty today and left
/// out of the saved form when it is.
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
        #[serde(deserialize_with = "unique_map")]
        input: BTreeMap<String, Value>,
        started_by: StartedBy,
        /// How long the run may take, from the workflow's own limits. It is
        /// written here so that when the run's time is over can be read from
        /// the journal alone, which is all a store has when it builds the
        /// index that wakes the run.
        run_time_ms: u64,
        /// What each action the workflow names declared when the run started,
        /// and each action one of those declares as its way back. An action
        /// missing here is treated as [`ActionFacts::UNKNOWN`].
        #[serde(deserialize_with = "unique_map")]
        actions: BTreeMap<ActionName, ActionFacts>,
        /// What makes this run a trial: there for a trial run and left out
        /// for a real one, so every journal written before trials existed
        /// reads as the real run it is. It is in the first entry and nowhere
        /// else, so a run cannot become a trial, or stop being one, later.
        /// Build a trial's first entry with [`start_trial`].
        #[serde(default, skip_serializing_if = "Option::is_none")]
        trial: Option<TrialFacts>,
    },
    /// A newer driver took the run over. Tries left open by the old one are
    /// now known to be interrupted.
    Resumed,
    StepPlanned(StepPlanned),
    StepFinished {
        step: StepId,
        #[serde(default, skip_serializing_if = "Occurrence::is_top")]
        occurrence: Occurrence,
        attempt: u32,
        result: Value,
    },
    /// The action answered: nothing was done.
    StepFailed {
        step: StepId,
        #[serde(default, skip_serializing_if = "Occurrence::is_top")]
        occurrence: Occurrence,
        attempt: u32,
        reason: String,
    },
    /// No answer came back in time. It may or may not have happened.
    OutcomeUnknown {
        step: StepId,
        #[serde(default, skip_serializing_if = "Occurrence::is_top")]
        occurrence: Occurrence,
        attempt: u32,
        reason: String,
    },
    /// The gate did not allow this try. The action was not called.
    RefusedByGate {
        step: StepId,
        #[serde(default, skip_serializing_if = "Occurrence::is_top")]
        occurrence: Occurrence,
        attempt: u32,
        reason: String,
    },
    WaitOpened(WaitOpened),
    WaitAnswered {
        wait: WaitId,
        by: Who,
        /// Where they answered: at this computer, or on a paired phone.
        /// Who may answer is a matter of `by` alone.
        #[serde(default, skip_serializing_if = "ActedFrom::is_this_computer")]
        from: ActedFrom,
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
        #[serde(default, skip_serializing_if = "Occurrence::is_top")]
        occurrence: Occurrence,
    },
    UndoStarted(UndoStarted),
    /// The step was put back.
    UndoFinished {
        step: StepId,
        #[serde(default, skip_serializing_if = "Occurrence::is_top")]
        occurrence: Occurrence,
    },
    /// The step could not be put back. It needs fixing by hand.
    UndoFailed {
        step: StepId,
        #[serde(default, skip_serializing_if = "Occurrence::is_top")]
        occurrence: Occurrence,
        reason: String,
    },
    /// The run reached one of its limits and starts nothing more.
    LimitReached {
        limit: LimitHit,
    },
    /// A person pressed **Stop** and the run starts nothing more.
    Stopped {
        by: Who,
        /// Where they pressed it.
        #[serde(default, skip_serializing_if = "ActedFrom::is_this_computer")]
        from: ActedFrom,
    },
    Finished {
        outcome: Outcome,
    },
    /// Only in a trial run: what one step would do, written down in place
    /// of doing it. Nothing is carried out for it, by anyone.
    Would(WouldStep),
    /// Only in a trial run: a question is treated as having run out of time
    /// now, without waiting for its limit. What follows is what follows a
    /// question nobody answered.
    WaitCutShort {
        wait: WaitId,
    },
}

/// `text` cut to at most `most` bytes, on a whole letter, ending in "…" when
/// anything was cut off.
///
/// A reason comes from outside: a service's own error can be any length. It
/// is cut and never refused, because how a try ended must always be able to
/// be written down.
pub(super) fn cut_to(text: impl Into<String>, most: usize) -> String {
    const ELLIPSIS: &str = "…";
    let mut text = text.into();
    if text.len() <= most {
        return text;
    }
    let mut end = most.saturating_sub(ELLIPSIS.len());
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text.truncate(end);
    text.push_str(ELLIPSIS);
    text
}

impl RunEvent {
    /// The try `planned` started gave `result` back.
    pub fn finished(planned: &StepPlanned, result: Value) -> Self {
        Self::StepFinished {
            step: planned.step.clone(),
            occurrence: planned.occurrence.clone(),
            attempt: planned.attempt,
            result,
        }
    }

    /// The try `planned` started is known not to have happened. A reason
    /// longer than [`MAX_REASON_BYTES`] is cut there and ends in "…".
    pub fn failed(planned: &StepPlanned, reason: impl Into<String>) -> Self {
        Self::StepFailed {
            step: planned.step.clone(),
            occurrence: planned.occurrence.clone(),
            attempt: planned.attempt,
            reason: cut_to(reason, MAX_REASON_BYTES),
        }
    }

    /// Nobody knows how the try `planned` started ended. The reason is cut
    /// as for [`Self::failed`].
    pub fn unknown(planned: &StepPlanned, reason: impl Into<String>) -> Self {
        Self::OutcomeUnknown {
            step: planned.step.clone(),
            occurrence: planned.occurrence.clone(),
            attempt: planned.attempt,
            reason: cut_to(reason, MAX_REASON_BYTES),
        }
    }

    /// The gate did not allow the try `planned` started. The reason is cut
    /// as for [`Self::failed`].
    pub fn refused_by_gate(planned: &StepPlanned, reason: impl Into<String>) -> Self {
        Self::RefusedByGate {
            step: planned.step.clone(),
            occurrence: planned.occurrence.clone(),
            attempt: planned.attempt,
            reason: cut_to(reason, MAX_REASON_BYTES),
        }
    }

    /// The undo `undo` started did not put its step back. The reason is cut
    /// as for [`Self::failed`].
    pub fn undo_failed(undo: &UndoStarted, reason: impl Into<String>) -> Self {
        Self::UndoFailed {
            step: undo.step.clone(),
            occurrence: undo.occurrence.clone(),
            reason: cut_to(reason, MAX_REASON_BYTES),
        }
    }

    /// Which pass of a repeat this event names, when it names a step.
    fn occurrence(&self) -> Option<&Occurrence> {
        match self {
            Self::Started { .. }
            | Self::Resumed
            | Self::LimitReached { .. }
            | Self::Stopped { .. }
            | Self::Finished { .. } => None,
            Self::StepPlanned(planned) => Some(&planned.occurrence),
            Self::StepFinished { occurrence, .. }
            | Self::StepFailed { occurrence, .. }
            | Self::OutcomeUnknown { occurrence, .. }
            | Self::RefusedByGate { occurrence, .. }
            | Self::TimerFired { occurrence, .. }
            | Self::UndoFinished { occurrence, .. }
            | Self::UndoFailed { occurrence, .. } => Some(occurrence),
            Self::WaitOpened(opened) => Some(&opened.wait.occurrence),
            Self::WaitAnswered { wait, .. }
            | Self::WaitExpired { wait }
            | Self::WaitCutShort { wait } => Some(&wait.occurrence),
            Self::TimerSet(timer) => Some(&timer.occurrence),
            Self::UndoStarted(undo) => Some(&undo.occurrence),
            Self::Would(would) => Some(&would.occurrence),
        }
    }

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
            | Self::Finished { .. }
            | Self::Would(_)
            | Self::WaitCutShort { .. } => false,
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
            | Self::TimerFired { .. }
            | Self::Would(_)
            | Self::WaitCutShort { .. } => Some(WorkflowError::Stopped),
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
///
/// Build one with [`RunState::entry`], which fills in the run, the number and
/// the hash of the entry before.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JournalEntry {
    /// The run this entry belongs to. An entry that finds its way into another
    /// run's journal is seen for what it is.
    pub run: RunId,
    /// Where this entry sits in its run's journal, counting from 0. Each entry
    /// carries its own number, so a journal that lost one is seen to be damaged.
    pub seq: u64,
    /// The hash of the entry before this one, and `None` for the first. An
    /// entry that was changed, swapped or put in from elsewhere breaks the
    /// chain at the entry after it, or at the journal's recorded head.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prev: Option<ContentHash>,
    /// The owner counter of the driver that wrote it. A driver that starts
    /// takes a higher number than any before it, and an entry with a lower
    /// number than the run has already seen is refused.
    pub owner: u64,
    pub at: Timestamp,
    pub event: RunEvent,
}

impl JournalEntry {
    /// The hash of this whole entry: what the next entry names as the one
    /// before it.
    pub fn hash(&self) -> ContentHash {
        Self::hash_of(&canonical_json(self))
    }

    /// How many bytes this entry takes in its saved form: its JSON text with
    /// no spacing, which is what a store keeps. The journal takes in no
    /// entry over [`MAX_ENTRY_BYTES`], and a store can count on that.
    pub fn saved_size(&self) -> usize {
        // The canonical form has the same letters as the saved form, with
        // the names in another order, so it is exactly as long.
        canonical_json(self).len()
    }

    /// The hash of an entry whose canonical form is `canonical`.
    fn hash_of(canonical: &str) -> ContentHash {
        let mut hasher = blake3::Hasher::new_derive_key("sovra workflow journal entry v1");
        hasher.update(canonical.as_bytes());
        ContentHash(*hasher.finalize().as_bytes())
    }
}

/// Where a journal ends: how many entries it holds and the hash of the last.
///
/// A store keeps this apart from the entries and writes both in one
/// transaction. A journal that was cut short, or whose last entry was changed,
/// then no longer matches its head.
///
/// It does not show a database that was put back whole to an earlier moment:
/// the head goes back with the entries, and the two still agree. Seeing that
/// needs a witness kept outside the database, which is a later piece.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct JournalHead {
    pub count: u64,
    /// `None` for a journal with no entries.
    pub last: Option<ContentHash>,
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
    /// When the journal last heard how it ended.
    pub ended_at: Option<Timestamp>,
}

impl Attempt {
    /// Whether this try may have changed something: it finished, or nobody
    /// knows how it ended.
    pub fn may_have_happened(&self) -> bool {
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
pub(super) enum WaitEnd {
    Answered {
        by: Who,
        from: ActedFrom,
        answer: Answer,
    },
    Expired,
    /// The driver learnt how the try ended before a person answered, so the
    /// question no longer needs one. `happened` is what it learnt.
    Settled {
        happened: bool,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct WaitState {
    pub(super) opened: WaitOpened,
    pub(super) at: Timestamp,
    pub(super) end: Option<WaitEnd>,
    pub(super) ended_at: Option<Timestamp>,
    /// Only in a trial run: the question was treated as unanswered before
    /// its time had come.
    pub(super) cut_short: bool,
}

impl WaitState {
    pub(super) fn decision(&self) -> Option<Choice> {
        match &self.end {
            Some(WaitEnd::Answered {
                answer: Answer::Decision { choice },
                ..
            }) => Some(*choice),
            Some(WaitEnd::Answered { .. } | WaitEnd::Expired | WaitEnd::Settled { .. }) | None => {
                None
            }
        }
    }

    fn is_settled(&self) -> bool {
        matches!(self.end, Some(WaitEnd::Settled { .. }))
    }

    /// Whether a person said yes to it.
    fn is_yes(&self) -> bool {
        matches!(
            self.end,
            Some(WaitEnd::Answered {
                answer: Answer::Yes,
                ..
            })
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct TimerState {
    pub(super) set: TimerSet,
    pub(super) at: Timestamp,
    pub(super) fired_at: Option<Timestamp>,
}

impl TimerState {
    pub(super) fn fired(&self) -> bool {
        self.fired_at.is_some()
    }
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
    /// When the run's own time is over.
    deadline: Timestamp,
    actions: BTreeMap<ActionName, ActionFacts>,
    /// There for a trial run, and for no other.
    trial: Option<TrialFacts>,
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
    /// The hash of the last entry taken in, refused ones included.
    last: Option<ContentHash>,
    /// The run the journal's first entry says it belongs to.
    run: Option<RunId>,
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
    /// When the journal says the run ended.
    finished_at: Option<Timestamp>,
    rejected: Vec<Rejected>,
    damage: Option<WorkflowError>,
    /// Only in a trial run: what each step that was not really done would
    /// do. A step has at most one.
    would: BTreeMap<StepId, WouldRecord>,
    /// Only in a trial run: the steps whose result is a stand-in, because
    /// they were not really done. Whatever is taken from one of these is
    /// never real data.
    stand_ins: BTreeSet<StepId>,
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

/// Reads a journal back from a store. `head` is the store's own record of
/// where the journal ends, kept apart from the entries.
///
/// Refuses a journal with a gap, a repeated or foreign entry or a broken
/// chain, and one that does not end where its record says: a run is never
/// carried on from a history that lost or changed an entry.
pub fn load(entries: &[JournalEntry], head: &JournalHead) -> Result<RunState, WorkflowError> {
    let mut state = RunState::default();
    state.read_on(entries, head)?;
    Ok(state)
}

impl RunState {
    /// Takes in what the run's journal holds after the entries this state was
    /// read from. [`load`] is this from the very beginning, and what `load`
    /// refuses is refused here: `more` must carry on from where this state
    /// ends, and must end where `head` says the journal does.
    ///
    /// Only what `more` holds is looked at again. An entry before it that was
    /// changed since it was read does not show here.
    pub fn read_on(
        &mut self,
        more: &[JournalEntry],
        head: &JournalHead,
    ) -> Result<(), WorkflowError> {
        for entry in more {
            // A refused entry is recorded in the state, as in a fold.
            let _refused = self.apply(entry);
        }
        if let Some(damage) = &self.damage {
            return Err(damage.clone());
        }
        if self.position != head.count {
            return Err(WorkflowError::JournalCutShort {
                recorded: head.count,
                found: self.position,
            });
        }
        if self.last != head.last {
            return Err(WorkflowError::JournalChanged {
                at: self.position.saturating_sub(1),
            });
        }
        Ok(())
    }

    /// Takes in the next journal entry. An entry that does not fit changes
    /// nothing but [`Self::rejected`], [`Self::position`] and, when a newer
    /// driver wrote it, [`Self::owner`]. An entry that is not the next one of
    /// this run (wrong number, another run, or not chained to the entry before
    /// it) marks the journal as damaged, and nothing after it is taken in.
    pub fn apply(&mut self, entry: &JournalEntry) -> Result<(), WorkflowError> {
        if let Some(damage) = &self.damage {
            return Err(damage.clone());
        }
        if let Some(damage) = self.damage_in(entry) {
            self.damage = Some(damage.clone());
            return Err(damage);
        }
        // Written out once, for its size and for its hash.
        let canonical = canonical_json(entry);
        let outcome = if canonical.len() > MAX_ENTRY_BYTES {
            // Nothing the engine writes is this large. An entry that is was
            // made some other way, and nothing in it is acted on.
            Err(WorkflowError::EntryTooLarge)
        } else {
            self.accept(entry)
        };
        if let Err(why) = &outcome {
            self.rejected.push(Rejected {
                position: self.position,
                why: why.clone(),
            });
        }
        // The entry is in the journal whether or not it fitted, so it counts
        // towards who wrote last: a store that looks only at the entries and
        // the fold must name the same owner. A stale entry never lowers it.
        self.owner = self.owner.max(entry.owner);
        self.run.get_or_insert_with(|| entry.run.clone());
        self.last = Some(JournalEntry::hash_of(&canonical));
        self.position += 1;
        outcome
    }

    /// Why `entry` cannot be the next entry of this journal at all.
    fn damage_in(&self, entry: &JournalEntry) -> Option<WorkflowError> {
        if entry.seq > self.position {
            return Some(WorkflowError::JournalGap {
                expected: self.position,
                found: entry.seq,
            });
        }
        if entry.seq < self.position {
            return Some(WorkflowError::JournalRepeat {
                expected: self.position,
                found: entry.seq,
            });
        }
        if self.run.as_ref().is_some_and(|run| *run != entry.run) {
            return Some(WorkflowError::JournalWrongRun { at: entry.seq });
        }
        if entry.prev != self.last {
            return Some(WorkflowError::JournalChanged { at: entry.seq });
        }
        None
    }

    /// Whether `entry` would be accepted as the next one. A driver or a store
    /// asks before it appends.
    pub fn check(&self, entry: &JournalEntry) -> Result<(), WorkflowError> {
        self.clone().apply(entry)
    }

    /// `event` as the next entry of this journal: numbered, chained to the
    /// entry before it and named for this run.
    ///
    /// The first entry takes its run from the `Started` event it holds. Any
    /// other first event has no run to name and is refused by the fold as not
    /// started.
    pub fn entry(&self, owner: u64, at: Timestamp, event: RunEvent) -> JournalEntry {
        let run = match (&self.run, &event) {
            (Some(run), _) | (None, RunEvent::Started { run, .. }) => run.clone(),
            (
                None,
                RunEvent::Resumed
                | RunEvent::StepPlanned(_)
                | RunEvent::StepFinished { .. }
                | RunEvent::StepFailed { .. }
                | RunEvent::OutcomeUnknown { .. }
                | RunEvent::RefusedByGate { .. }
                | RunEvent::WaitOpened(_)
                | RunEvent::WaitAnswered { .. }
                | RunEvent::WaitExpired { .. }
                | RunEvent::TimerSet(_)
                | RunEvent::TimerFired { .. }
                | RunEvent::UndoStarted(_)
                | RunEvent::UndoFinished { .. }
                | RunEvent::UndoFailed { .. }
                | RunEvent::LimitReached { .. }
                | RunEvent::Stopped { .. }
                | RunEvent::Finished { .. }
                | RunEvent::Would(_)
                | RunEvent::WaitCutShort { .. },
            ) => RunId::new(""),
        };
        JournalEntry {
            run,
            seq: self.position,
            prev: self.last,
            owner,
            at,
            event,
        }
    }

    /// How many entries the journal holds, refused ones included: the number
    /// the next entry must carry.
    pub fn position(&self) -> u64 {
        self.position
    }

    /// Where the journal ends: what a store keeps apart from the entries.
    pub fn journal_head(&self) -> JournalHead {
        JournalHead {
            count: self.position,
            last: self.last,
        }
    }

    /// The highest owner counter on any entry in this journal, whether the
    /// entry fitted or not. A store refuses an entry with a lower one, and so
    /// does the fold.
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

    /// The chat the run was started from, when it was started from one.
    pub fn chat(&self) -> Option<&str> {
        self.started_by().and_then(StartedBy::chat)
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

    /// When the run ended, once it has.
    pub fn ended_at(&self) -> Option<Timestamp> {
        self.finished_at
    }

    /// The entry that ends this run as `outcome`: a trial run ends as a
    /// trial ([`Outcome::Trial`]) and a real run as what it is. [`next`]
    /// already gives the right one; this is for a driver that has to end a
    /// run by itself, such as one whose workflow is gone.
    pub fn ending(&self, outcome: Outcome) -> RunEvent {
        RunEvent::Finished {
            outcome: self.as_this_run_ends(outcome),
        }
    }

    /// `outcome` as this run may end with it.
    fn as_this_run_ends(&self, outcome: Outcome) -> Outcome {
        if !self.is_trial() || outcome.is_trial() {
            return outcome;
        }
        Outcome::Trial {
            end: Box::new(outcome),
            would_stop_at: self.would_stop_at(),
        }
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

    /// Every try that is over and did not finish, of all steps. Its action may
    /// have left something of Sovra's own behind
    /// ([`ActionRunner::clear_away`](super::ActionRunner::clear_away)). A try
    /// Sovra refused is not among them: no runner heard of it.
    pub fn unfinished_tries(&self) -> impl Iterator<Item = &Attempt> {
        self.steps
            .values()
            .flatten()
            .filter(|attempt| match &attempt.outcome {
                None => attempt.owner < self.owner,
                Some(AttemptOutcome::Failed { .. } | AttemptOutcome::Unknown { .. }) => true,
                Some(AttemptOutcome::Finished { .. } | AttemptOutcome::Refused { .. }) => false,
            })
    }

    /// The step a yes to `wait` lets through, when the files it uses are to
    /// be looked at before the question is asked. A driver has them looked at
    /// ([`ActionRunner::look_at`](super::ActionRunner::look_at)) and asks with
    /// what was found ([`Self::with_files`]).
    ///
    /// `None` for a question that lets nothing through, and in a trial run,
    /// where a yes changes nothing. A question about a step that went wrong
    /// counts only when a person had said yes to that step: trying again is
    /// then a yes to it as it is now. A step nobody was asked about is held to
    /// no file, whatever became of it.
    pub fn to_look_at<'w>(&self, wait: &'w WaitOpened) -> Option<&'w Covered> {
        if self.is_trial() {
            return None;
        }
        let covers = wait.covers.as_ref()?;
        let said_yes_to = match wait.wait.about {
            WaitAbout::Question { .. } => true,
            WaitAbout::Trouble { attempt } => self.attempts(&covers.step).iter().any(|tried| {
                tried.planned.attempt == attempt && tried.planned.approved_by.is_some()
            }),
        };
        said_yes_to.then_some(covers)
    }

    /// `wait`, with what was found in the files of the step it covers. It is
    /// hashed again, so a yes to it is a yes to exactly these files.
    pub fn with_files(
        &self,
        mut wait: WaitOpened,
        files: FilesSeen,
    ) -> Result<WaitOpened, WorkflowError> {
        let head = self.head.as_ref().ok_or(WorkflowError::NotStarted)?;
        wait.files = Some(files);
        wait.content = wait.content_in(&head.run, head.definition, head.trial.is_some());
        Ok(wait)
    }

    /// What was in the files of the step `planned` starts when a person said
    /// yes to it, or, after that, to trying it again: the last time it was
    /// asked about is the one that counts. `None` when no yes stands behind
    /// the step.
    pub(super) fn asked_about(&self, planned: &StepPlanned) -> Option<FilesSeen> {
        let said_yes_to = self.wait(planned.approved_by.as_ref()?)?;
        self.attempts(&planned.step)
            .iter()
            .rev()
            .filter(|tried| tried.planned.attempt < planned.attempt)
            .filter_map(|tried| self.trouble(&planned.step, tried.planned.attempt))
            .filter(|asked| asked.decision() == Some(Choice::TryAgain))
            .find_map(|asked| asked.opened.files.clone())
            .map(FilesSeen::for_another_try)
            .or_else(|| said_yes_to.opened.files.clone())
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

    /// Every moment at which [`next`] may have something new to say with no
    /// new journal entry: a running action's deadline, **Wait** steps, the
    /// time limits of open questions, and the run's own time limit.
    ///
    /// A store indexes exactly these, and [`wake_at`] is the earliest of them,
    /// so a run is brought back whenever it must be looked at. A run that has
    /// ended or is damaged waits for none. A stopped run waits only for an
    /// action that is still running, and a run parked on a step that went
    /// wrong does not wait for its own time limit: only a person moves it on.
    pub fn pending_timers(&self) -> Vec<(TimerRef, Timestamp)> {
        let Some(head) = &self.head else {
            return Vec::new();
        };
        if self.finished.is_some() || self.damage.is_some() {
            return Vec::new();
        }
        let mut timers = Vec::new();
        if let Some(attempt) = self.in_flight() {
            timers.push((
                TimerRef::StepDeadline {
                    step: attempt.planned.step.clone(),
                    occurrence: attempt.planned.occurrence.clone(),
                    attempt: attempt.planned.attempt,
                },
                attempt.planned.deadline,
            ));
        }
        if self.halted.is_some() {
            return timers;
        }
        timers.extend(
            self.timers
                .values()
                .filter(|timer| !timer.fired())
                .map(|timer| {
                    (
                        TimerRef::Step {
                            step: timer.set.step.clone(),
                            occurrence: timer.set.occurrence.clone(),
                        },
                        timer.set.due_at,
                    )
                }),
        );
        timers.extend(self.open_waits().into_iter().filter_map(|wait| {
            Some((
                TimerRef::Wait {
                    wait: wait.wait.clone(),
                },
                wait.expires_at()?,
            ))
        }));
        if self.open_trouble().is_none() {
            timers.push((TimerRef::RunTime, head.deadline));
        }
        timers
    }

    /// When the run's own time is over.
    pub fn deadline(&self) -> Option<Timestamp> {
        self.head.as_ref().map(|head| head.deadline)
    }

    pub(super) fn wait(&self, wait: &WaitId) -> Option<&WaitState> {
        self.waits.get(wait)
    }

    pub(super) fn timer(&self, step: &StepId) -> Option<&TimerState> {
        self.timers.get(step)
    }

    /// The question about one try that went wrong, unless the driver has
    /// since learnt how the try ended and the question was closed.
    fn trouble(&self, step: &StepId, attempt: u32) -> Option<&WaitState> {
        self.waits
            .get(&WaitId::trouble(step, attempt))
            .filter(|wait| !wait.is_settled())
    }

    /// Entries the fold refused, in journal order.
    pub fn rejected(&self) -> &[Rejected] {
        &self.rejected
    }

    /// Steps Sovra cannot vouch for: a try of the action may have gone through
    /// with no result ever written, it is not safe to repeat, and nobody has
    /// decided yet. That stays true when a later try is known to have failed:
    /// the earlier one still may have happened. True of a finished run too,
    /// so its history can say so.
    pub fn cannot_tell(&self) -> Vec<&StepId> {
        self.steps
            .iter()
            .filter(|(step, attempts)| {
                attempts.last().is_some_and(|last| {
                    let failed_after_a_lost_try =
                        matches!(last.outcome, Some(AttemptOutcome::Failed { .. }))
                            && attempts.iter().any(Attempt::may_have_happened);
                    (self.is_lost(last) || failed_after_a_lost_try)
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

    /// What this run recorded about `action` when it started: for an action
    /// one of its steps uses, and for an action one of its steps declares as
    /// its way back. An action the run recorded nothing about is judged as
    /// every unknown action is.
    ///
    /// A run keeps to these whatever the catalogue says later, so a step is
    /// put back next month under the class it was started with.
    pub fn action_facts(&self, action: &ActionName) -> ActionFacts {
        self.head
            .as_ref()
            .and_then(|head| head.actions.get(action))
            .cloned()
            .unwrap_or(ActionFacts::UNKNOWN)
    }

    /// The entry that starts putting `step` back, filled in from the journal
    /// alone: the undo its last try declared, under the key worked out for
    /// it, with every input taken from what the step was given and gave back
    /// (see [`UndoDeclaration::fill`]).
    ///
    /// A driver writes exactly this entry and then calls
    /// [`ActionCall::for_undo`](super::ActionCall::for_undo). Refused when
    /// the step never ran, declares no way back, is known not to have
    /// happened, or cannot be filled in: its result is missing or does not
    /// hold what the undo needs. The reason is in plain words.
    pub fn undo_for(&self, step: &StepId) -> Result<UndoStarted, WorkflowError> {
        let head = self.head.as_ref().ok_or(WorkflowError::NotStarted)?;
        let attempts = self.attempts(step);
        let last = attempts.last().ok_or(WorkflowError::UnknownStep)?;
        let declared = last
            .planned
            .undo
            .as_ref()
            .ok_or(WorkflowError::NothingToPutBack)?;
        if !attempts.iter().any(Attempt::may_have_happened) {
            return Err(WorkflowError::NothingToPutBack);
        }
        Ok(UndoStarted {
            step: step.clone(),
            occurrence: last.planned.occurrence.clone(),
            key: undo_key(
                &head.workflow,
                &head.trigger,
                &last.planned.path,
                &last.planned.occurrence,
            ),
            action: declared.action.clone(),
            inputs: self.undo_inputs(last, declared)?,
        })
    }

    /// What the undo `declared` by the try `last` is called with.
    fn undo_inputs(
        &self,
        last: &Attempt,
        declared: &UndoDeclaration,
    ) -> Result<BTreeMap<String, Value>, WorkflowError> {
        let facts = self.action_facts(&declared.action);
        declared.fill(
            &last.planned.inputs,
            self.results.get(&last.planned.step),
            &facts.inputs,
        )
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
            .find(|timer| !timer.fired())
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

    pub(super) fn decision_on(&self, step: &StepId, attempt: u32) -> Option<Choice> {
        self.trouble(step, attempt).and_then(WaitState::decision)
    }

    /// Who said, and from where, that the step was done when Sovra could not
    /// tell. `None` when nobody had to. What a person decided is never
    /// overwritten by a late word, so this stays true of the step.
    pub(super) fn said_done(&self, step: &StepId) -> Option<(&Who, &ActedFrom)> {
        let last = self.attempts(step).last()?;
        match self.trouble(step, last.planned.attempt)?.end.as_ref()? {
            WaitEnd::Answered {
                by,
                from,
                answer:
                    Answer::Decision {
                        choice: Choice::CarryOn,
                    },
            } => Some((by, from)),
            WaitEnd::Answered { .. } | WaitEnd::Expired | WaitEnd::Settled { .. } => None,
        }
    }

    /// How the run ended, in words a person can read, on one line. `None`
    /// while it goes on. It is [`Outcome::words`], and for a run that came to
    /// its end it also says when that rests on a person's word: Sovra does
    /// not know then that every step has run.
    pub fn ending_words(&self) -> Option<String> {
        let outcome = self.outcome()?;
        let said: Vec<_> = self
            .steps
            .keys()
            .filter_map(|step| self.said_done(step))
            .collect();
        let Some((by, from)) = said.first().copied() else {
            return Some(outcome.words());
        };
        let and_then = match outcome {
            Outcome::Done => String::new(),
            Outcome::StoppedByStep { message, .. } => format!(" It said: {}.", in_quotes(message)),
            // It ended for another reason, and says that. The step says the
            // rest.
            Outcome::Stopped { .. }
            | Outcome::Refused { .. }
            | Outcome::NobodyAnswered { .. }
            | Outcome::RefusedByGate { .. }
            | Outcome::Failed { .. }
            | Outcome::WorkflowGone
            | Outcome::Trial { .. } => return Some(outcome.words()),
        };
        let from = said.iter().all(|(_, other)| *other == from).then_some(from);
        let what = match said.len() {
            1 => "one of its steps was".to_owned(),
            steps => format!("{steps} of its steps were"),
        };
        Some(on_one_line(&format!(
            "It finished. {} Sovra did not see that happen itself.{and_then}",
            said_done_words(by, from, &what)
        )))
    }

    /// How often `action` has been used: every try of it, and in a trial
    /// every time it was shown as what a step would do.
    fn calls_of(&self, action: &ActionName) -> usize {
        let tried = self
            .steps
            .values()
            .flatten()
            .filter(|attempt| &attempt.planned.action == action)
            .count();
        tried + self.would_calls_of(action)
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
                run_time_ms,
                actions,
                trial,
            } = event
            else {
                return Err(WorkflowError::NotStarted);
            };
            // The entry and the start it holds must name one run.
            if *run != entry.run {
                return Err(WorkflowError::WrongRun);
            }
            // A trial is started by hand, under a name no real run has. So
            // the event a store claims for a trial is never the event of a
            // real run, and no key of a trial is the key of a real step.
            let by_hand = match started_by {
                StartedBy::ByHand { .. } => true,
                StartedBy::AtATime { .. } => false,
            };
            if trial.is_some() != trigger.is_trying() || (trial.is_some() && !by_hand) {
                return Err(WorkflowError::NotATrialStart);
            }
            // What a run is started with comes from whatever started it.
            Value::check_named(input).map_err(|_| WorkflowError::RunInputTooLarge)?;
            self.head = Some(RunHead {
                run: run.clone(),
                workflow: workflow.clone(),
                definition: *definition,
                trigger: trigger.clone(),
                input: input.clone(),
                started_by: started_by.clone(),
                started_at: entry.at,
                deadline: later(entry.at, *run_time_ms),
                actions: actions.clone(),
                trial: trial.clone(),
            });
            self.owner = entry.owner;
            return Ok(());
        }
        // No kind of step repeats yet, so no entry names a pass of a repeat.
        if let Some(occurrence) = event.occurrence() {
            occurrence.must_be_top()?;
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
                occurrence: _,
                attempt,
                result,
            } => {
                // What an action gives back comes from outside, and every
                // later fold reads it again.
                result.check_size()?;
                self.end_attempt(
                    step,
                    *attempt,
                    AttemptOutcome::Finished {
                        result: result.clone(),
                    },
                    entry.at,
                )?;
                self.results.insert(step.clone(), result.clone());
            }
            RunEvent::StepFailed {
                step,
                occurrence: _,
                attempt,
                reason,
            } => self.end_attempt(
                step,
                *attempt,
                AttemptOutcome::Failed {
                    reason: reason.clone(),
                },
                entry.at,
            )?,
            RunEvent::OutcomeUnknown {
                step,
                occurrence: _,
                attempt,
                reason,
            } => self.end_attempt(
                step,
                *attempt,
                AttemptOutcome::Unknown {
                    reason: reason.clone(),
                },
                entry.at,
            )?,
            RunEvent::RefusedByGate {
                step,
                occurrence: _,
                attempt,
                reason,
            } => self.end_attempt(
                step,
                *attempt,
                AttemptOutcome::Refused {
                    reason: reason.clone(),
                },
                entry.at,
            )?,
            RunEvent::WaitOpened(opened) => self.on_wait_opened(opened, entry.at)?,
            RunEvent::WaitAnswered {
                wait,
                by,
                from,
                answer,
                content,
            } => self.on_answered(wait, by, from, answer, content, entry.at)?,
            RunEvent::WaitExpired { wait } => self.on_wait_expired(wait, entry.at, false)?,
            RunEvent::WaitCutShort { wait } => {
                if !self.is_trial() {
                    return Err(WorkflowError::OnlyInATrial);
                }
                self.on_wait_expired(wait, entry.at, true)?;
            }
            RunEvent::Would(would) => self.on_would(would, entry.at)?,
            RunEvent::TimerSet(timer) => {
                // A trial notes how long a real run would wait and goes on.
                if self.is_trial() {
                    return Err(WorkflowError::TrialDoesNotWait);
                }
                if self.timers.contains_key(&timer.step) {
                    return Err(WorkflowError::TimerAlreadySet);
                }
                self.timers.insert(
                    timer.step.clone(),
                    TimerState {
                        set: timer.clone(),
                        at: entry.at,
                        fired_at: None,
                    },
                );
                self.activity = self.activity.saturating_add(1);
            }
            RunEvent::TimerFired {
                step,
                occurrence: _,
            } => {
                if self.is_trial() {
                    return Err(WorkflowError::TrialDoesNotWait);
                }
                let timer = self
                    .timers
                    .get_mut(step)
                    .filter(|timer| !timer.fired())
                    .ok_or(WorkflowError::UnknownTimer)?;
                if entry.at < timer.set.due_at {
                    return Err(WorkflowError::TimerNotDue);
                }
                timer.fired_at = Some(entry.at);
            }
            RunEvent::UndoStarted(undo) => {
                // Putting a step back is itself a change, and a trial
                // changed nothing that could be put back.
                if self.is_trial() {
                    return Err(WorkflowError::TrialChangesNothing);
                }
                self.on_undo_started(undo, entry)?;
            }
            RunEvent::UndoFinished {
                step,
                occurrence: _,
            } => self.end_undo(step, UndoEnd::PutBack)?,
            RunEvent::UndoFailed {
                step,
                occurrence: _,
                reason,
            } => self.end_undo(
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
            RunEvent::Stopped { by, from } => {
                self.halted = Some(StopReason::ByPerson {
                    by: by.clone(),
                    from: from.clone(),
                });
            }
            RunEvent::Finished { outcome } => {
                // A run does not end while its own driver is in the middle of
                // an action: how that action ended belongs in the history.
                if self.in_flight_under(entry.owner).is_some() {
                    return Err(WorkflowError::StepStillRunning);
                }
                // A trial ends as a trial and a real run never does.
                let end = self.how_it_ends(outcome)?;
                // A stopped run ends as stopped, for the reason it was stopped,
                // and no other run does.
                let said = match end {
                    Outcome::Stopped { why } => Some(why),
                    Outcome::Done
                    | Outcome::StoppedByStep { .. }
                    | Outcome::Refused { .. }
                    | Outcome::NobodyAnswered { .. }
                    | Outcome::RefusedByGate { .. }
                    | Outcome::Failed { .. }
                    | Outcome::WorkflowGone => None,
                    Outcome::Trial { .. } => return Err(WorkflowError::NotATrialEnding),
                };
                if said != self.halted.as_ref() {
                    return Err(WorkflowError::OutOfTurn);
                }
                self.finished = Some(outcome.clone());
                self.finished_at = Some(entry.at);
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
        // A trial really does a step only when the call changes nothing.
        // Whatever a driver writes, a trial's journal never holds the start
        // of anything else. The class is held to what the run recorded about
        // the action further down, so a call cannot be written here as a read
        // when it is not one. A look-up in a connected app is one: what it
        // hands over is held to the same yes as in a real run.
        if head.trial.is_some() {
            if !only_looks(&planned.action, planned.class, planned.leaves_computer) {
                return Err(WorkflowError::TrialChangesNothing);
            }
            // What a step would do is shown once and is then not done.
            if self.would.contains_key(&planned.step) {
                return Err(WorkflowError::OutOfTurn);
            }
        }
        // What a step is given may have come from outside, through an
        // earlier result, and every later fold reads it again.
        Value::check_named(&planned.inputs)?;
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
            let trouble = self.trouble(&planned.step, last.planned.attempt);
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
            &planned.occurrence,
            fresh_starts(attempts),
        );
        if planned.key != key {
            return Err(WorkflowError::WrongKey);
        }
        // A try may be written as stricter than its action declared, when the
        // driver has learnt something about this call. Never as milder, and
        // what a driver learnt for one try holds for every later try.
        let unknown = ActionFacts::UNKNOWN;
        let facts = head.actions.get(&planned.action).unwrap_or(&unknown);
        let least = strictest_so_far(attempts, facts.class_of_call(&planned.inputs));
        if planned.class < least || (facts.leaves_computer && !planned.leaves_computer) {
            return Err(WorkflowError::ClassTooMild);
        }
        if planned.undo != facts.undo_of_call(planned.class) {
            return Err(WorkflowError::WrongUndo);
        }
        self.approval_of(planned.approved_by.as_ref(), &Covered::of(planned))?;
        self.steps
            .entry(planned.step.clone())
            .or_default()
            .push(Attempt {
                planned: planned.clone(),
                owner: entry.owner,
                at: entry.at,
                outcome: None,
                ended_at: None,
            });
        self.activity = self.activity.saturating_add(1);
        if planned.leaves_computer {
            self.sends = self.sends.saturating_add(1);
        }
        Ok(())
    }

    /// Whether the yes this try needs was given, and given to exactly this.
    ///
    /// The fold has no workflow to look at, so it goes by the journal: a
    /// question that stands before a step says so in what it covers. A step
    /// such a question covers starts only on a yes to it, and only as the
    /// action that was shown.
    ///
    /// A step no question covers is not judged here. The checker puts a
    /// question before every step a workflow declares as final, and [`next`]
    /// never plans one without its yes. A call a driver has learnt is
    /// stricter than declared has no question to point at; whether that call
    /// may go ahead is the gate's decision, made before the action is called.
    ///
    /// `call` is the step as it is about to be started, or, in a trial, as
    /// it would be: the same rule holds for what is shown as for what is
    /// done.
    fn approval_of(
        &self,
        approved_by: Option<&WaitId>,
        call: &Covered,
    ) -> Result<(), WorkflowError> {
        // The latest round of the question that stands before this step. A
        // question about a try of this very step that went wrong names it
        // too, and is no approval of it.
        let covering = self.waits.values().rfind(|wait| {
            let asks_first = match wait.opened.wait.about {
                WaitAbout::Question { .. } => true,
                WaitAbout::Trouble { .. } => false,
            };
            asks_first
                && wait.opened.covers.as_ref().is_some_and(|covers| {
                    covers.step == call.step && covers.occurrence == call.occurrence
                })
        });
        match (approved_by, covering) {
            (Some(named), Some(wait)) if *named == wait.opened.wait => {
                if !wait.is_yes() {
                    return Err(WorkflowError::NotApproved);
                }
                if wait.opened.covers.as_ref() != Some(call) {
                    return Err(WorkflowError::NotWhatWasApproved);
                }
                Ok(())
            }
            // It names a question that does not stand before it.
            (Some(_), Some(_) | None) => Err(WorkflowError::NotApproved),
            (None, Some(wait)) => {
                // Nobody answered, and the workflow says to carry on then.
                // Silence is never a yes, so this lets through only a step
                // that needed none.
                let carried_on = wait.end == Some(WaitEnd::Expired)
                    && wait
                        .opened
                        .expiry
                        .is_some_and(|expiry| expiry.then == WhenExpired::CarryOn);
                if carried_on && call.class != EffectClass::Final {
                    Ok(())
                } else {
                    Err(WorkflowError::NotApproved)
                }
            }
            (None, None) => Ok(()),
        }
    }

    /// Writes down how a try ended.
    ///
    /// A try gets one word. The exception is a try nobody could vouch for: a
    /// driver that later learns the truth (the service confirms the message
    /// went, or says it never arrived) may write it, as long as no person has
    /// decided in the meantime. The question about that try is then closed as
    /// settled, and how it was settled is kept.
    fn end_attempt(
        &mut self,
        step: &StepId,
        attempt: u32,
        outcome: AttemptOutcome,
        at: Timestamp,
    ) -> Result<(), WorkflowError> {
        let last = self
            .steps
            .get(step)
            .and_then(|attempts| attempts.last())
            .ok_or(WorkflowError::UnknownStep)?;
        if last.planned.attempt != attempt {
            return Err(WorkflowError::OutOfTurn);
        }
        // A definite word: it happened, or it did not.
        let happened = match &outcome {
            AttemptOutcome::Finished { .. } => Some(true),
            AttemptOutcome::Failed { .. } => Some(false),
            AttemptOutcome::Unknown { .. } | AttemptOutcome::Refused { .. } => None,
        };
        match (&last.outcome, happened) {
            // The first word about this try, or the truth about one that was
            // written down as unknown.
            (None, Some(_) | None) | (Some(AttemptOutcome::Unknown { .. }), Some(_)) => {}
            (Some(AttemptOutcome::Unknown { .. }), None)
            | (
                Some(
                    AttemptOutcome::Finished { .. }
                    | AttemptOutcome::Failed { .. }
                    | AttemptOutcome::Refused { .. },
                ),
                Some(_) | None,
            ) => return Err(WorkflowError::AlreadyHasResult),
        }
        let asked = self.trouble(step, attempt).map(|wait| wait.end.is_some());
        let settles = match (asked, happened) {
            (None, Some(_) | None) => false,
            // A person has decided, and what they decided stands.
            (Some(true), Some(_) | None) => return Err(WorkflowError::PersonDecided),
            (Some(false), Some(_)) => true,
            // Still not known: the question stays as it is.
            (Some(false), None) => return Err(WorkflowError::WaitingForPerson),
        };
        if settles && let Some(wait) = self.waits.get_mut(&WaitId::trouble(step, attempt)) {
            wait.end = Some(WaitEnd::Settled {
                happened: happened == Some(true),
            });
            wait.ended_at = Some(at);
        }
        let last = self
            .steps
            .get_mut(step)
            .and_then(|attempts| attempts.last_mut())
            .ok_or(WorkflowError::UnknownStep)?;
        last.outcome = Some(outcome);
        last.ended_at = Some(at);
        Ok(())
    }

    fn on_wait_opened(&mut self, opened: &WaitOpened, at: Timestamp) -> Result<(), WorkflowError> {
        let Some(head) = &self.head else {
            return Err(WorkflowError::NotStarted);
        };
        // A question the driver settled may be asked again about the same
        // try, with what is now known. Any other question is asked once.
        if self
            .waits
            .get(&opened.wait)
            .is_some_and(|earlier| !earlier.is_settled())
        {
            return Err(WorkflowError::AlreadyAsked);
        }
        // In a trial, a question that was shown and not asked is not then
        // asked as well: a step has one place in a trial's history.
        if self.would.contains_key(&opened.wait.step) {
            return Err(WorkflowError::AlreadyTried);
        }
        // A question is hashed for the kind of run it is asked in, so one
        // made for a trial does not fit a real run, nor the other way round.
        if !opened.is_sound(&head.run, head.definition, head.trial.is_some()) {
            return Err(WorkflowError::ContentChanged);
        }
        // What was in a file is only ever recorded for the step a yes lets
        // through, and never in a trial.
        if opened.files.is_some() && self.to_look_at(opened).is_none() {
            return Err(WorkflowError::OutOfTurn);
        }
        let step = &opened.wait.step;
        match (opened.wait.about, &opened.asked) {
            (WaitAbout::Question { round }, Asked::Question { answer, .. }) => {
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
                // Only a yes or no covers an action: no other answer is a yes.
                let covers_a_step = opened.covers.is_some();
                let is_approval = match answer {
                    AskKind::Approval => true,
                    AskKind::Choice { .. } | AskKind::Form { .. } => false,
                };
                if covers_a_step && !is_approval {
                    return Err(WorkflowError::OutOfTurn);
                }
                if let Some(covers) = &opened.covers {
                    covers.occurrence.must_be_top()?;
                    Value::check_named(&covers.inputs)?;
                }
                self.activity = self.activity.saturating_add(1);
            }
            (WaitAbout::Trouble { attempt }, Asked::CannotTell { .. } | Asked::Failed { .. }) => {
                // Only a person can say what happened: this one never times
                // out.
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
                // What it shows is what was tried, and nothing else. An
                // earlier Sovra showed nothing.
                let shows_another = opened
                    .covers
                    .as_ref()
                    .is_some_and(|covers| *covers != Covered::of(&last.planned));
                if last.planned.attempt != attempt || !went_wrong || shows_another {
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
                at,
                end: None,
                ended_at: None,
                cut_short: false,
            },
        );
        Ok(())
    }

    fn on_answered(
        &mut self,
        wait: &WaitId,
        by: &Who,
        from: &ActedFrom,
        answer: &Answer,
        content: &ContentHash,
        at: Timestamp,
    ) -> Result<(), WorkflowError> {
        let state = self.waits.get_mut(wait).ok_or(WorkflowError::UnknownWait)?;
        match state.end {
            Some(WaitEnd::Answered { .. }) => return Err(WorkflowError::AlreadyAnswered),
            Some(WaitEnd::Expired) => return Err(WorkflowError::QuestionExpired),
            Some(WaitEnd::Settled { .. }) => return Err(WorkflowError::NoLongerAsked),
            None => {}
        }
        let opened = &state.opened;
        if opened.expires_at().is_some_and(|expires| at >= expires) {
            return Err(WorkflowError::QuestionExpired);
        }
        if *content != opened.content {
            return Err(WorkflowError::ContentChanged);
        }
        // The person decides this, and never where they were.
        if !opened.who.contains(by) {
            return Err(WorkflowError::NotAllowedToAnswer);
        }
        let result = answer_result(&opened.asked, answer).ok_or(WorkflowError::AnswerDoesNotFit)?;
        // What a person types into a form is kept like any step's result.
        if let Given::Result(result) = &result {
            result.check_size()?;
        }
        state.end = Some(WaitEnd::Answered {
            by: by.clone(),
            from: from.clone(),
            answer: answer.clone(),
        });
        state.ended_at = Some(at);
        match result {
            Given::Result(result) => {
                self.results.insert(wait.step.clone(), result);
            }
            Given::Nothing => {}
        }
        Ok(())
    }

    /// A question ran out of time. `cut_short` is the case only a trial has:
    /// the question is treated as unanswered before its time has come.
    fn on_wait_expired(
        &mut self,
        wait: &WaitId,
        at: Timestamp,
        cut_short: bool,
    ) -> Result<(), WorkflowError> {
        let state = self.waits.get_mut(wait).ok_or(WorkflowError::UnknownWait)?;
        match state.end {
            Some(WaitEnd::Answered { .. }) => return Err(WorkflowError::AlreadyAnswered),
            Some(WaitEnd::Expired) => return Err(WorkflowError::QuestionExpired),
            Some(WaitEnd::Settled { .. }) => return Err(WorkflowError::NoLongerAsked),
            None => {}
        }
        // A step that went wrong waits for a person however long that takes.
        let expires = state
            .opened
            .expires_at()
            .ok_or(WorkflowError::UnknownTimer)?;
        if at < expires && !cut_short {
            return Err(WorkflowError::TimerNotDue);
        }
        state.end = Some(WaitEnd::Expired);
        state.ended_at = Some(at);
        state.cut_short = cut_short && at < expires;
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
        let key = undo_key(
            &head.workflow,
            &head.trigger,
            &last.planned.path,
            &undo.occurrence,
        );
        if undo.key != key {
            return Err(WorkflowError::WrongKey);
        }
        // An undo acts on what its own step made and on nothing else, so it
        // is given exactly what the journal holds for that step. An entry
        // filled in any other way is refused, and so is one for a step whose
        // undo cannot be filled in at all.
        let declared = last
            .planned
            .undo
            .as_ref()
            .ok_or(WorkflowError::NothingToPutBack)?;
        if undo.inputs != self.undo_inputs(last, declared)? {
            return Err(WorkflowError::UndoNotAsRecorded);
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

/// How many of these tries are known not to have happened before the first one
/// that may have: what the next try's key is made from.
///
/// The count stops at the first try that may have gone through. That try
/// showed the service a key, so every later try must show the same one,
/// however the tries in between ended.
fn fresh_starts(attempts: &[Attempt]) -> u32 {
    let count = attempts
        .iter()
        .take_while(|attempt| !attempt.may_have_happened())
        .filter(|attempt| matches!(attempt.outcome, Some(AttemptOutcome::Failed { .. })))
        .count();
    u32::try_from(count).unwrap_or(u32::MAX)
}

/// The class the next try of a step must at least carry: the class of this
/// call, or a stricter one a driver wrote for an earlier try of it.
fn strictest_so_far(attempts: &[Attempt], class: EffectClass) -> EffectClass {
    attempts
        .iter()
        .map(|attempt| attempt.planned.class)
        .fold(class, EffectClass::max)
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
fn later(at: Timestamp, ms: u64) -> Timestamp {
    Timestamp(at.0.saturating_add(i64::try_from(ms).unwrap_or(i64::MAX)))
}

/// What happens when round `round` of the question `step` asks runs out of
/// time. The question passed to someone else is the last one: after it,
/// silence is a no.
fn when_unanswered(step: &AskStep, round: u32) -> WhenExpired {
    match (&step.on_expiry, round) {
        (OnExpiry::Skip, _) => WhenExpired::CarryOn,
        (OnExpiry::AskSomeoneElse { .. }, 1) => WhenExpired::AskSomeoneElse,
        (OnExpiry::Refuse | OnExpiry::AskSomeoneElse { .. }, _) => WhenExpired::Refuse,
    }
}

/// What a driver must do for a run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Effect {
    /// Append the entry, ask the gate, run the action with `planned.key`, then
    /// append `StepFinished`, `StepFailed` when it is known not to have
    /// happened, `OutcomeUnknown` when it is not known, or `RefusedByGate`.
    /// Give up waiting at `planned.deadline`.
    RunStep { planned: StepPlanned },
    /// The action a step started has not answered by its deadline: stop
    /// waiting for it and append `OutcomeUnknown`. It may or may not have
    /// happened.
    GiveUpWaiting {
        step: StepId,
        occurrence: Occurrence,
        attempt: u32,
    },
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
    /// Only for a trial run: append the entry and do nothing else. It says
    /// what the step would do. **No action is called for it, no gate is
    /// asked and no runner hears of it**: this is how a trial changes
    /// nothing.
    WouldDo { would: WouldStep },
}

impl Effect {
    /// The journal entry this effect starts with.
    pub fn event(&self) -> RunEvent {
        match self {
            Self::RunStep { planned } => RunEvent::StepPlanned(planned.clone()),
            Self::GiveUpWaiting {
                step,
                occurrence,
                attempt,
            } => RunEvent::OutcomeUnknown {
                step: step.clone(),
                occurrence: occurrence.clone(),
                attempt: *attempt,
                reason: "No answer came back in the time this step was given.".to_owned(),
            },
            Self::OpenWait { wait } => RunEvent::WaitOpened(wait.clone()),
            Self::SetTimer { timer } => RunEvent::TimerSet(timer.clone()),
            Self::FireTimer { step } => RunEvent::TimerFired {
                step: step.clone(),
                occurrence: Occurrence::default(),
            },
            Self::ExpireWait { wait } => RunEvent::WaitExpired { wait: wait.clone() },
            Self::ReachLimit { limit } => RunEvent::LimitReached {
                limit: limit.clone(),
            },
            Self::Finish { outcome } => RunEvent::Finished {
                outcome: outcome.clone(),
            },
            Self::WouldDo { would } => RunEvent::Would(would.clone()),
        }
    }

    /// Whether this is still due once the run's time is over. A run that is
    /// already over ends as what it is, and a step nobody can vouch for is
    /// asked about, whatever the clock says.
    fn outlasts_the_run(&self) -> bool {
        match self {
            Self::Finish { .. } => true,
            Self::OpenWait { wait } => match wait.asked {
                Asked::CannotTell { .. } => true,
                Asked::Question { .. } | Asked::Failed { .. } => false,
            },
            Self::RunStep { .. }
            | Self::GiveUpWaiting { .. }
            | Self::SetTimer { .. }
            | Self::FireTimer { .. }
            | Self::ExpireWait { .. }
            | Self::ReachLimit { .. }
            | Self::WouldDo { .. } => false,
        }
    }
}

/// The entry that starts a run of `definition`, for the event `trigger`.
/// Refused when the checker finds anything that blocks turning the workflow
/// on, a blank that is not filled in included.
pub fn start(
    definition: &Definition,
    catalogue: &ActionCatalogue,
    run: RunId,
    trigger: TriggerEventId,
    input: BTreeMap<String, Value>,
    started_by: StartedBy,
) -> Result<RunEvent, WorkflowError> {
    // A real run never takes the name of a press of **Try it**: the journal
    // would refuse its first entry, and a store would have claimed it.
    if trigger.is_trying() {
        return Err(WorkflowError::NotATrialStart);
    }
    first_entry(definition, catalogue, run, trigger, input, started_by, None)
}

/// The entry that starts a **trial run** of `definition`: the run behind
/// **Try it**, which shows what the workflow would do before it is turned on.
///
/// A trial is a run with a journal like any other, and it is a trial from
/// its first entry to its last. What makes it one:
///
/// - **Nothing is changed or sent.** A step is really carried out only when
///   the call reads and stays on this computer. Every other step is written
///   down as what it would do ([`RunEvent::Would`]) and is carried out by
///   nobody. [`next`] never asks for more, and the journal refuses the start
///   of anything else, whoever writes it.
/// - **A step that was not done gives a stand-in** in place of its result,
///   so the steps after it can still be shown.
/// - **Questions are asked for real**, and an answer counts only here.
/// - **It waits for nothing** but a person and a read.
///
/// `press` is the id of one press of **Try it**, minted where the button is
/// pressed, as for [`TriggerEventId::by_hand`]. A trial is always started by
/// hand, whatever the workflow's own **When** is: `by` whom, and `from` where.
///
/// Refused exactly when [`start`] would refuse: a workflow that may not be
/// turned on cannot be tried either.
pub fn start_trial(
    definition: &Definition,
    catalogue: &ActionCatalogue,
    run: RunId,
    press: &str,
    input: BTreeMap<String, Value>,
    by: Who,
    from: ActedFrom,
) -> Result<RunEvent, WorkflowError> {
    first_entry(
        definition,
        catalogue,
        run,
        TriggerEventId::trying(press),
        input,
        StartedBy::ByHand {
            by,
            from,
            chat: None,
        },
        Some(TrialFacts::of(definition, catalogue)),
    )
}

/// The first entry of a run, real or trial.
fn first_entry(
    definition: &Definition,
    catalogue: &ActionCatalogue,
    run: RunId,
    trigger: TriggerEventId,
    input: BTreeMap<String, Value>,
    started_by: StartedBy,
    trial: Option<TrialFacts>,
) -> Result<RunEvent, WorkflowError> {
    if let Some(finding) = check(definition, catalogue).errors().next() {
        return Err(WorkflowError::NotReady(finding.message.clone()));
    }
    // What a run is started with comes from whatever started it, and is
    // bounded like anything a step is given.
    Value::check_named(&input).map_err(|_| WorkflowError::RunInputTooLarge)?;
    let started = RunEvent::Started {
        run,
        workflow: definition.id.clone(),
        definition: definition.hash(),
        trigger,
        input,
        started_by,
        run_time_ms: definition.limits.run_time_ms,
        actions: facts_to_record(definition, catalogue),
        trial,
    };
    // The first entry also holds what the run records about its actions,
    // which is as large as the catalogue made them. A start that could not
    // be written down is refused here, in plain words, and never by a store.
    let entry = RunState::default().entry(0, Timestamp(0), started);
    if entry.saved_size() > MAX_ENTRY_BYTES - OWNER_AND_TIME_BYTES {
        return Err(WorkflowError::EntryTooLarge);
    }
    Ok(entry.event)
}

/// Room kept in a first entry for the driver's own owner number and the
/// time, which are written when the entry is: two numbers, which never take
/// more than this.
const OWNER_AND_TIME_BYTES: usize = 64;

/// What a run records about actions when it starts: every action a step
/// uses, and every action one of those declares as its way back.
///
/// The second kind is why a step can be put back long after the run started:
/// the class of the undo, and what it must be given, are the ones the run
/// started with, whatever the catalogue has become since.
fn facts_to_record(
    definition: &Definition,
    catalogue: &ActionCatalogue,
) -> BTreeMap<ActionName, ActionFacts> {
    let mut recorded = BTreeMap::new();
    for name in definition.actions() {
        let facts = catalogue.facts(name);
        if let Some(undo) = &facts.undo {
            recorded
                .entry(undo.action.clone())
                .or_insert_with(|| catalogue.facts(&undo.action));
        }
        recorded.insert(name.clone(), facts);
    }
    recorded
}

/// What a driver counts before it starts a run that is due.
///
/// **Trial runs are never counted**, in any of the three: trying a workflow
/// uses up none of its runs for the day, holds no real run back and takes no
/// place among the runs waiting their turn. [`Self::counting`] adds a run up
/// by this rule. A trial itself is not put to [`may_start`] at all: it is
/// started when a person presses **Try it**.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct StartLoad {
    /// Runs of this workflow that have started and not ended.
    pub in_progress: u32,
    /// Runs of this workflow already waiting their turn.
    pub queued: u32,
    /// How many of those two were stopped. Such a run starts nothing more: it
    /// is in the way only until its last step is over.
    pub stopped: u32,
    /// Runs of this workflow started today, on the person's own calendar.
    pub started_today: u32,
}

impl StartLoad {
    /// This load with the run in `run` counted in.
    ///
    /// `waiting_its_turn` is what only a driver knows: the run was claimed
    /// and has not been given its turn yet. `day_start` is when the person's
    /// day began. A trial run, and a run that has not started, add nothing.
    #[must_use]
    pub fn counting(
        mut self,
        run: &RunState,
        waiting_its_turn: bool,
        day_start: Timestamp,
    ) -> Self {
        let Some(started_at) = run.started_at() else {
            return self;
        };
        if run.is_trial() {
            return self;
        }
        if started_at >= day_start {
            self.started_today = self.started_today.saturating_add(1);
        }
        if run.is_in_progress() {
            if waiting_its_turn {
                self.queued = self.queued.saturating_add(1);
            } else {
                self.in_progress = self.in_progress.saturating_add(1);
            }
            if run.stopped().is_some() {
                self.stopped = self.stopped.saturating_add(1);
            }
        }
        self
    }
}

/// Why a run that was due did not start and was not queued. It goes on a list
/// the person can see and run by hand; it is never dropped silently.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotRunReason {
    DailyLimit,
    QueueFull,
}

impl NotRunReason {
    /// As it is said at that moment, to whoever asked for the run.
    pub fn words(self) -> &'static str {
        match self {
            Self::DailyLimit => "This workflow has reached its limit on runs for today.",
            Self::QueueFull => "Too many runs of this workflow are already waiting their turn.",
        }
    }

    /// As a list says it afterwards, when it may no longer be so.
    pub const fn words_then(self) -> &'static str {
        match self {
            Self::DailyLimit => "The workflow had reached its limit on runs for that day.",
            Self::QueueFull => "Too many runs of the workflow were already waiting their turn.",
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
///
/// A run that falls due while others are already waiting goes behind them,
/// even when nothing is running at that moment: the ones that waited go first.
///
/// Someone who stops a run and then presses **Run** means both. So a start by
/// hand waits its turn, whatever the setting is, when every run in its way was
/// stopped and is only finishing its last step. One such start waits at a
/// time: the next press finds a run in the way that was not stopped. A start
/// that comes by itself keeps to the setting.
pub fn may_start(limits: &Limits, load: StartLoad, started_by: &StartedBy) -> StartDecision {
    if load.started_today >= limits.runs_per_day {
        return StartDecision::NotRun {
            why: NotRunReason::DailyLimit,
        };
    }
    let by_hand = match started_by {
        StartedBy::ByHand { .. } => true,
        StartedBy::AtATime { .. } => false,
    };
    let in_the_way = load.in_progress.saturating_add(load.queued);
    if by_hand && in_the_way > 0 && load.stopped >= in_the_way {
        return StartDecision::Queue;
    }
    let busy = load.in_progress > 0;
    let others_waiting = load.queued > 0;
    match limits.overlap {
        // One that waits is as good as going: it begins by itself.
        Overlap::Skip if busy || others_waiting => StartDecision::Skip,
        Overlap::Queue if (busy || others_waiting) && load.queued >= limits.queue_at_most => {
            StartDecision::NotRun {
                why: NotRunReason::QueueFull,
            }
        }
        Overlap::Queue if busy || others_waiting => StartDecision::Queue,
        Overlap::Skip | Overlap::Queue => StartDecision::Start,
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
///
/// For a trial run (see [`start_trial`]) the only step this ever asks to have
/// carried out is a call that reads and stays on this computer. Everything
/// else a step would do comes back as [`Effect::WouldDo`], which is one
/// journal entry and nothing more.
pub fn next(
    state: &RunState,
    definition: &Definition,
    now: Timestamp,
) -> Result<Vec<Effect>, WorkflowError> {
    held_to_its_kind(
        state,
        what_is_next(state, definition, || definition.hash(), now)?,
    )
}

/// How long one step may take: what the workflow says, and never less than
/// [`AI_ANSWER_MS`] for a question to the AI.
fn time_for(action: &ActionName, limits: &Limits) -> u64 {
    let asks_the_ai = BuiltinAction::named(action).is_some_and(BuiltinAction::asks_the_ai);
    if asks_the_ai {
        limits.step_time_ms.max(AI_ANSWER_MS)
    } else {
        limits.step_time_ms
    }
}

/// The version of a workflow a run keeps to, with its identity worked out
/// once.
///
/// [`next`] makes sure that it is handed the version the run started with,
/// and for that it writes the whole workflow out and hashes it. A driver asks
/// after every entry of a run, and a version never changes, so it asks with
/// this instead ([`next_in`]). The identity can only be one that was worked
/// out here from the version beside it.
#[derive(Debug, Clone)]
pub struct KnownVersion {
    definition: Arc<Definition>,
    hash: DefinitionHash,
}

impl KnownVersion {
    pub fn of(definition: Arc<Definition>) -> Self {
        Self {
            hash: definition.hash(),
            definition,
        }
    }

    pub fn definition(&self) -> &Definition {
        &self.definition
    }
}

/// [`next`], for whoever asks again and again about one run.
pub fn next_in(
    state: &RunState,
    version: &KnownVersion,
    now: Timestamp,
) -> Result<Vec<Effect>, WorkflowError> {
    held_to_its_kind(
        state,
        what_is_next(state, &version.definition, || version.hash, now)?,
    )
}

fn held_to_its_kind(state: &RunState, effects: Vec<Effect>) -> Result<Vec<Effect>, WorkflowError> {
    if state.is_trial() {
        // The last look at what a trial is about to ask for, whatever the
        // walk above worked out.
        trial::held_to_a_trial(state, effects)
    } else {
        Ok(effects)
    }
}

fn what_is_next(
    state: &RunState,
    definition: &Definition,
    hash: impl FnOnce() -> DefinitionHash,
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
    let got = hash();
    if got != head.definition {
        return Err(WorkflowError::WrongDefinition {
            expected: head.definition,
            got,
        });
    }
    // The current driver is in the middle of an action. Whatever else is
    // true, the next thing to happen is that action's result, or, once its
    // time is up, the record that none came.
    if let Some(attempt) = state.in_flight() {
        return Ok(if now >= attempt.planned.deadline {
            vec![Effect::GiveUpWaiting {
                step: attempt.planned.step.clone(),
                occurrence: attempt.planned.occurrence.clone(),
                attempt: attempt.planned.attempt,
            }]
        } else {
            Vec::new()
        });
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
    let walk = Walk {
        state,
        head,
        definition,
        numbers: OnceCell::new(),
        now,
    };
    let effects = if head.trial.is_some() {
        // A trial walks the same tree by rules of its own: see `trial.rs`.
        walk.trial()
    } else {
        match walk.sequence(&definition.steps, &[]) {
            Flow::Continue => vec![Effect::Finish {
                outcome: Outcome::Done,
            }],
            Flow::Halt(effects) => effects,
        }
    };
    // The walk comes first, so the clock never hides what the journal already
    // shows: a run with nothing left to do is done, and a step that may have
    // happened is asked about. Anything else stops here once time is up.
    let must_go_on = !effects.is_empty() && effects.iter().all(Effect::outlasts_the_run);
    if now >= head.deadline && !must_go_on {
        return Ok(vec![Effect::ReachLimit {
            limit: LimitHit::RunTime,
        }]);
    }
    Ok(effects)
}

/// The next moment at which [`next`] may have something new to say with no new
/// journal entry: a wait or a question's limit, a running action's deadline,
/// or the run's own time limit. `None` when only a person or a result can move
/// it on.
///
/// It is the earliest of [`RunState::pending_timers`], which is also what a
/// store indexes. The run records its own time limit when it starts, so the
/// workflow is not looked at here; it is taken so that this is called with
/// what [`next`] is called with.
pub fn wake_at(state: &RunState, _definition: &Definition) -> Option<Timestamp> {
    state.pending_timers().into_iter().map(|(_, due)| due).min()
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

/// How the latest try of a step ended, when it did not give a result.
enum WentWrong {
    /// The action answered: nothing was done.
    Failed(String),
    /// No clear answer came back. What is known about why.
    NoAnswer(String),
    /// A driver died while it was running, and nothing is known about it.
    CutOff,
}

/// One call of an action, worked out and not yet started.
struct Prepared {
    inputs: BTreeMap<String, Value>,
    class: EffectClass,
    leaves_computer: bool,
    /// Only in a trial run: the inputs that rest on a step that was not
    /// really done. Always empty in a real run.
    stand_ins: BTreeMap<String, StandIn>,
}

/// Walks the tree from the top against what the journal already holds, and
/// stops at the first thing that is not done.
pub(super) struct Walk<'a> {
    state: &'a RunState,
    head: &'a RunHead,
    definition: &'a Definition,
    /// What [`Self::numbers`] gave, once anything asked.
    numbers: OnceCell<BTreeMap<StepId, String>>,
    now: Timestamp,
}

impl<'a> Walk<'a> {
    /// A walk that only looks things up, for reading a run back. `None` for a
    /// run that has not started.
    pub(super) fn reading(state: &'a RunState, definition: &'a Definition) -> Option<Self> {
        Some(Self {
            state,
            head: state.head.as_ref()?,
            definition,
            numbers: OnceCell::new(),
            now: Timestamp(0),
        })
    }

    /// The number a person sees for each step. Only a sentence about another
    /// step needs them, and most walks say none.
    fn numbers(&self) -> &BTreeMap<StepId, String> {
        self.numbers.get_or_init(|| self.definition.numbers())
    }

    fn sequence(&self, steps: &[Step], around: &[StepId]) -> Flow {
        for (index, step) in steps.iter().enumerate() {
            let mut path = around.to_vec();
            path.push(step.id().clone());
            // "Directly before" and "directly after" mean in the same list of
            // steps, with nothing in between.
            let before = index.checked_sub(1).and_then(|at| steps.get(at));
            let after = steps.get(index + 1);
            let flow = match step {
                Step::Do(step) => self.do_step(step, StepPath(path), before),
                Step::AskMeFirst(step) => self.ask_step(step, after),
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

    fn do_step(&self, step: &DoStep, path: StepPath, before: Option<&Step>) -> Flow {
        let attempts = self.state.attempts(&step.id);
        let Some(last) = attempts.last() else {
            return self.plan(step, path, attempts, before);
        };
        let went = match &last.outcome {
            Some(AttemptOutcome::Finished { .. }) => return Flow::Continue,
            Some(AttemptOutcome::Refused { reason }) => {
                return finish(Outcome::RefusedByGate {
                    step: step.id.clone(),
                    reason: reason.clone(),
                });
            }
            Some(AttemptOutcome::Failed { reason }) => WentWrong::Failed(reason.clone()),
            Some(AttemptOutcome::Unknown { reason }) => WentWrong::NoAnswer(reason.clone()),
            // No word at all: the driver that started it is gone.
            None => WentWrong::CutOff,
        };
        let class = last.planned.class;
        if let Some(asked) = self.state.trouble(&step.id, last.planned.attempt) {
            return match asked.decision() {
                Some(Choice::TryAgain) => self.plan(step, path, attempts, before),
                Some(Choice::CarryOn) => Flow::Continue,
                Some(Choice::LeaveIt) => finish(Outcome::Failed {
                    step: step.id.clone(),
                    reason: match went {
                        WentWrong::Failed(reason) => reason,
                        WentWrong::NoAnswer(_) | WentWrong::CutOff => {
                            "Sovra could not tell whether this step happened, and it was left as \
                             it is."
                                .to_owned()
                        }
                    },
                }),
                None => Flow::Halt(Vec::new()),
            };
        }
        let tries = usize::try_from(self.definition.limits.tries_per_step).unwrap_or(usize::MAX);
        if class.may_repeat() && attempts.len() < tries {
            return self.plan(step, path, attempts, before);
        }
        let action = step.action.clone();
        let try_or_leave = vec![Choice::TryAgain, Choice::LeaveIt];
        let asked = if class.may_repeat() {
            // Trying again is safe here: every try carries the key the
            // service already saw.
            let tried = match attempts.len() {
                1 => "once".to_owned(),
                times => format!("{times} times"),
            };
            Asked::Failed {
                action,
                reason: match went {
                    WentWrong::Failed(reason) => reason,
                    WentWrong::NoAnswer(reason) if reason.trim().is_empty() => {
                        format!("Sovra tried {tried} and no answer came back.")
                    }
                    WentWrong::NoAnswer(reason) => {
                        format!("Sovra tried {tried}. {}", ended(&reason))
                    }
                    WentWrong::CutOff => {
                        format!("Sovra tried {tried} and was stopped before it heard back.")
                    }
                },
                choices: try_or_leave,
            }
        } else {
            // Not safe to do twice. While any try may have gone through, the
            // person is told so, however the latest try ended.
            let earlier_may_have = attempts.iter().any(Attempt::may_have_happened);
            let why = match went {
                WentWrong::Failed(reason) if earlier_may_have => Lost::EarlierTry { reason },
                WentWrong::Failed(reason) => {
                    return Flow::Halt(vec![Effect::OpenWait {
                        wait: self.trouble_question(
                            &last.planned,
                            Asked::Failed {
                                action,
                                reason,
                                choices: try_or_leave,
                            },
                        ),
                    }]);
                }
                WentWrong::NoAnswer(reason) if reason.trim().is_empty() => Lost::NoAnswer,
                WentWrong::NoAnswer(reason) => Lost::Unclear { reason },
                WentWrong::CutOff => Lost::CutOff,
            };
            let mut choices = vec![Choice::TryAgain];
            // Carrying on leaves this step with no result, so it is only
            // offered when nothing later needs one.
            if !self.definition.uses_result_of(&step.id) {
                choices.push(Choice::CarryOn);
            }
            choices.push(Choice::LeaveIt);
            Asked::CannotTell {
                action,
                why,
                choices,
            }
        };
        Flow::Halt(vec![Effect::OpenWait {
            wait: self.trouble_question(&last.planned, asked),
        }])
    }

    /// The question about the try `tried`, which went wrong. It shows what
    /// that try was going to do, as an approval does: a person who decides
    /// whether to try again sees the file and the folders. Only the person
    /// this Sovra belongs to answers it, and it waits however long that takes.
    fn trouble_question(&self, tried: &StepPlanned, asked: Asked) -> WaitOpened {
        self.question(
            WaitId::trouble(&tried.step, tried.attempt),
            asked,
            vec![Who::Me],
            None,
            Some(Covered::of(tried)),
        )
    }

    /// A question of this run, hashed for the kind of run it is: a trial's
    /// questions are never those of a real run.
    fn question(
        &self,
        wait: WaitId,
        asked: Asked,
        who: Vec<Who>,
        expiry: Option<Expiry>,
        covers: Option<Covered>,
    ) -> WaitOpened {
        let make = if self.head.trial.is_some() {
            WaitOpened::in_trial
        } else {
            WaitOpened::new
        };
        make(
            &self.head.run,
            self.head.definition,
            wait,
            asked,
            who,
            expiry,
            covers,
        )
    }

    /// Works out one call of `step`: its inputs with every reference looked
    /// up and checked, and what kind of call that makes it. `Err` ends the
    /// run with the reason.
    fn prepare(&self, step: &DoStep) -> Result<Prepared, Flow> {
        self.prepare_or_say_why(step).map_err(|reason| {
            finish(Outcome::Failed {
                step: step.id.clone(),
                reason,
            })
        })
    }

    /// [`Self::prepare`], with the reason the call cannot be worked out as
    /// a sentence. A real run ends on it; a trial that is following a way
    /// through it only assumed writes it down and goes on elsewhere.
    fn prepare_or_say_why(&self, step: &DoStep) -> Result<Prepared, String> {
        let unknown = ActionFacts::UNKNOWN;
        let facts = self.head.actions.get(&step.action).unwrap_or(&unknown);
        // A place is written in the workflow. The checker refuses a workflow
        // that takes one from an earlier step, and a run that was started
        // some other way is held to the same line here: where a step reaches
        // is never decided by what an earlier step read.
        for (name, spec) in &facts.inputs {
            let worked_out = match step.inputs.get(name) {
                Some(Input::From(_) | Input::Template(_)) => true,
                Some(Input::Value(_) | Input::Blank { .. }) | None => false,
            };
            if spec.place.is_some() && worked_out {
                let what = place_noun(spec);
                return Err(format!(
                    "{} is given its {what} ({}) by an earlier step, and a {what} must be \
                     written in the workflow, so Sovra did not start it.",
                    self.called(&step.id),
                    in_quotes(&input_name_in(&step.action, name, facts))
                ));
            }
        }
        // The same line for what the AI is told to do, by whoever started the run
        // and whenever: a letter that was read before this Sovra knew the rule is
        // no order either.
        if let Some(told) = told_what_was_read(self.definition, step) {
            return Err(format!(
                "{} gives the AI something from a file, a folder or an app as its {}. What was \
                 read never says what the AI should do, so Sovra did not start it.",
                self.called(&step.id),
                in_quotes(&input_name_in(&step.action, told.order, facts))
            ));
        }
        let mut inputs = BTreeMap::new();
        // Only a trial has stand-ins: in a real run no step's result is one.
        let mut stand_ins = BTreeMap::new();
        for (name, input) in &step.inputs {
            let value = self.resolve(input)?;
            if let Some(stand_in) = self.stand_in_in(input) {
                stand_ins.insert(name.clone(), stand_in);
            }
            inputs.insert(name.clone(), value);
        }
        // Everything the step is given is written into the run's history
        // before the action is called, so it is bounded as a result is. Too
        // much ends the run here, before the action, with a reason a person
        // can act on.
        if Value::check_named(&inputs).is_err() {
            return Err(format!(
                "{} is given more than Sovra can keep in a run's history, so Sovra did not \
                 start it. Give it less, or use a smaller part of what an earlier step gave back.",
                self.called(&step.id)
            ));
        }
        // Each value is checked against the input it fills at the moment it is
        // used, so a value that came from outside stops the step before it acts.
        for (name, spec) in &facts.inputs {
            let refusal = match inputs.get(name) {
                // A stand-in is of the right kind and is nothing more: what
                // the text must be (a file name, an address) cannot be
                // judged before the real value exists.
                Some(value) if stand_ins.contains_key(name) => spec.refuses_kind(value),
                Some(value) => spec.refuses(value),
                None if spec.required => Some("it was not given".to_owned()),
                None => None,
            };
            if let Some(why) = refusal {
                return Err(format!(
                    "{} could not use its {}: {why}.",
                    self.called(&step.id),
                    in_quotes(&input_name_in(&step.action, name, facts))
                ));
            }
        }
        // A stand-in could turn out to be anything, so a call that rests on
        // one is judged by the strictest it could be.
        let class = facts.class_of_unsure_call(&inputs, |name| stand_ins.contains_key(name));
        Ok(Prepared {
            inputs,
            class,
            leaves_computer: facts.leaves_computer,
            stand_ins,
        })
    }

    fn plan(
        &self,
        step: &DoStep,
        path: StepPath,
        attempts: &[Attempt],
        before: Option<&Step>,
    ) -> Flow {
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
        let prepared = match self.prepare(step) {
            Ok(prepared) => prepared,
            Err(flow) => return flow,
        };
        let attempt = u32::try_from(attempts.len())
            .unwrap_or(u32::MAX)
            .saturating_add(1);
        let occurrence = Occurrence::default();
        let key = repeat_key(
            &self.head.workflow,
            &self.head.trigger,
            &path,
            &occurrence,
            fresh_starts(attempts),
        );
        // What a driver learnt about an earlier try of this step still holds.
        let class = strictest_so_far(attempts, prepared.class);
        let mut planned = StepPlanned {
            step: step.id.clone(),
            path,
            occurrence,
            attempt,
            key,
            action: step.action.clone(),
            connection: step.connection,
            inputs: prepared.inputs,
            class,
            leaves_computer: prepared.leaves_computer,
            undo: facts.undo_of_call(class),
            approved_by: None,
            deadline: later(self.now, time_for(&step.action, limits)).min(self.head.deadline),
        };
        match self.approval(step, before, &Covered::of(&planned), prepared.class) {
            Ok(approved_by) => planned.approved_by = approved_by,
            Err(flow) => return flow,
        }
        Flow::Halt(vec![Effect::RunStep { planned }])
    }

    /// The yes this call relies on, when it has one. `Err` ends the run: the
    /// call needed a yes and has none, or is no longer what was approved.
    ///
    /// Only a yes to a yes-or-no question standing directly before the step
    /// counts. A choice has no "yes" in it, and silence is never one.
    ///
    /// `declared` is the class of this call as its action declares it. A call
    /// that is final by that needs a yes. One a driver wrote as stricter on
    /// an earlier try was not declared so, and the gate answers for it.
    ///
    /// `call` is the step as it is about to be started or, in a trial, as it
    /// would be: what a yes must have covered.
    fn approval(
        &self,
        step: &DoStep,
        before: Option<&Step>,
        call: &Covered,
        declared: EffectClass,
    ) -> Result<Option<WaitId>, Flow> {
        let called = self.called(&step.id);
        let failed = |reason: String| {
            finish(Outcome::Failed {
                step: step.id.clone(),
                reason,
            })
        };
        let is_final = declared == EffectClass::Final;
        let needs_a_yes = is_final || !carried_out(self.definition, step).is_empty();
        let no_yes = || {
            let why = if is_final {
                "cannot be put back once it is done"
            } else {
                "hands on something an earlier step read"
            };
            failed(format!(
                "{called} {why}, and nobody said yes to it, so Sovra did not start it."
            ))
        };
        let question = match before {
            Some(Step::AskMeFirst(asked)) => match asked.answer {
                AskKind::Approval => self.rounds(&asked.id).pop(),
                AskKind::Choice { .. } | AskKind::Form { .. } => None,
            },
            Some(Step::Do(_) | Step::If(_) | Step::Wait(_) | Step::Stop(_)) | None => None,
        };
        let Some(question) = question.filter(|question| question.is_yes()) else {
            return if needs_a_yes { Err(no_yes()) } else { Ok(None) };
        };
        match &question.opened.covers {
            Some(covers) if covers == call => Ok(Some(question.opened.wait.clone())),
            Some(_) => Err(failed(format!(
                "{called} is no longer exactly what was said yes to, so Sovra did not start it."
            ))),
            // The question was asked when this call changed nothing and handed nothing on.
            None if needs_a_yes => Err(no_yes()),
            None => Ok(None),
        }
    }

    /// Every round of the question `step` asks, oldest first.
    fn rounds(&self, step: &StepId) -> Vec<&'a WaitState> {
        (1..)
            .map_while(|round| self.state.waits.get(&WaitId::question(step, round)))
            .collect()
    }

    fn ask_step(&self, step: &AskStep, after: Option<&Step>) -> Flow {
        let rounds = self.rounds(&step.id);
        let Some(latest) = rounds.last() else {
            return self.ask(step, 1, &step.who, step.expires_after_ms, after);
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
                from,
            }) => finish(Outcome::Refused {
                step: step.id.clone(),
                by: by.clone(),
                from: from.clone(),
            }),
            // A workflow's own question is never settled by a driver; if a
            // journal says so, the step is treated as answered.
            Some(WaitEnd::Answered { .. } | WaitEnd::Settled { .. }) => Flow::Continue,
            Some(WaitEnd::Expired) => match (&step.on_expiry, rounds.len()) {
                (OnExpiry::Skip, _) => Flow::Continue,
                (
                    OnExpiry::AskSomeoneElse {
                        who,
                        expires_after_ms,
                    },
                    1,
                ) => self.ask(step, 2, who, *expires_after_ms, after),
                (OnExpiry::Refuse | OnExpiry::AskSomeoneElse { .. }, _) => {
                    finish(Outcome::NobodyAnswered {
                        step: step.id.clone(),
                    })
                }
            },
        }
    }

    fn ask(
        &self,
        step: &AskStep,
        round: u32,
        who: &[Who],
        expires_after_ms: u64,
        after: Option<&Step>,
    ) -> Flow {
        if self.state.activity >= self.definition.limits.max_steps {
            return reach(LimitHit::Steps);
        }
        let text = match self.question_text(step) {
            Ok(text) => text,
            Err(reason) => {
                return finish(Outcome::Failed {
                    step: step.id.clone(),
                    reason,
                });
            }
        };
        let covers = match self.covered_by(step, after) {
            Ok(covers) => covers,
            Err(flow) => return flow,
        };
        Flow::Halt(vec![Effect::OpenWait {
            wait: self.question(
                WaitId::question(&step.id, round),
                Asked::Question {
                    text,
                    answer: step.answer.clone(),
                },
                who.to_vec(),
                Some(Expiry {
                    at: later(self.now, expires_after_ms),
                    then: when_unanswered(step, round),
                }),
                covers,
            ),
        }])
    }

    /// The words of the question `step` asks, with every earlier result
    /// dropped in, or why it cannot be asked.
    fn question_text(&self, step: &AskStep) -> Result<String, String> {
        match self.render(&step.question) {
            // A person is shown the whole question or none of it: one that
            // came out too long to read is not cut, it ends the run.
            Ok(text) if text.len() > MAX_SAID_BYTES => Err(format!(
                "{} asks a question that came out too long to show. Put less of what earlier \
                 steps gave back into it.",
                self.called(&step.id)
            )),
            Ok(text) => Ok(text),
            Err(reason) => Err(reason),
        }
    }

    /// The action a yes to `step` lets through: the step directly after it,
    /// when that is a **Do** that changes something or hands an app what an earlier
    /// step read, and `step` asks yes or no.
    ///
    /// The call is worked out now, before anyone is asked, so the person is
    /// shown the real thing and the hash of the question covers all of it. A
    /// call that cannot be worked out ends the run here, before it troubles
    /// anyone with a question about a step that cannot run.
    fn covered_by(&self, step: &AskStep, after: Option<&Step>) -> Result<Option<Covered>, Flow> {
        self.covered_or_say_why(step, after)
            .map_err(|(step, reason)| finish(Outcome::Failed { step, reason }))
    }

    /// [`Self::covered_by`], with the step that cannot be worked out and the
    /// reason, for a trial that writes it down where a real run ends.
    fn covered_or_say_why(
        &self,
        step: &AskStep,
        after: Option<&Step>,
    ) -> Result<Option<Covered>, (StepId, String)> {
        let asks_yes_or_no = match step.answer {
            AskKind::Approval => true,
            AskKind::Choice { .. } | AskKind::Form { .. } => false,
        };
        let covered = match after {
            Some(Step::Do(covered)) if asks_yes_or_no => covered,
            Some(
                Step::Do(_) | Step::AskMeFirst(_) | Step::If(_) | Step::Wait(_) | Step::Stop(_),
            )
            | None => return Ok(None),
        };
        let prepared = self
            .prepare_or_say_why(covered)
            .map_err(|reason| (covered.id.clone(), reason))?;
        let hands_on = !carried_out(self.definition, covered).is_empty();
        if !prepared.class.changes() && !hands_on {
            return Ok(None);
        }
        Ok(Some(self.as_covered(covered, prepared)))
    }

    /// The call `prepared` of `step`, as a yes would cover it.
    fn as_covered(&self, step: &DoStep, prepared: Prepared) -> Covered {
        let unknown = ActionFacts::UNKNOWN;
        let facts = self.head.actions.get(&step.action).unwrap_or(&unknown);
        Covered {
            step: step.id.clone(),
            occurrence: Occurrence::default(),
            action: step.action.clone(),
            connection: step.connection,
            inputs: prepared.inputs,
            class: prepared.class,
            leaves_computer: prepared.leaves_computer,
            undo: facts.undo_of_call(prepared.class),
            stand_ins: prepared.stand_ins,
        }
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
                WaitFor::Duration { ms } => (later(self.now, ms), false),
                WaitFor::Until { at, at_most_ms } => {
                    let limit = later(self.now, at_most_ms);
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
                    occurrence: Occurrence::default(),
                    due_at,
                    cut_short,
                },
            }]);
        };
        if !timer.fired() {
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
            // The run ends here whatever the message is, so a message that
            // came out too long is cut and the run still ends as it should.
            Ok(message) => finish(Outcome::StoppedByStep {
                step: step.id.clone(),
                message: cut_to(message, MAX_SAID_BYTES),
            }),
            Err(reason) => finish(Outcome::Failed {
                step: step.id.clone(),
                reason,
            }),
        }
    }

    /// "Step 2.1", or what a step that is not there is called.
    fn called(&self, step: &StepId) -> String {
        self.numbers().get(step).map_or_else(
            || capitalised(REMOVED_STEP),
            |number| format!("Step {number}"),
        )
    }

    fn lookup(&self, reference: &Reference) -> Option<&Value> {
        self.state
            .results
            .get(&reference.step)?
            .at(&reference.field)
    }

    fn found(&self, reference: &Reference) -> Result<&Value, String> {
        self.lookup(reference).ok_or_else(|| {
            format!(
                "Sovra needed {}, and it was not there.",
                reference_words(self.numbers(), self.made_by(&reference.step), reference)
            )
        })
    }

    /// What made the result of `step`, for what that result is called.
    fn made_by(&self, step: &StepId) -> MadeBy<'a> {
        MadeBy::step(self.definition.find(step))
    }

    fn resolve(&self, input: &Input) -> Result<Value, String> {
        match input {
            Input::Value(value) => Ok(value.clone()),
            Input::From(reference) => self.found(reference).cloned(),
            Input::Template(template) => self.render(template).map(Value::Text),
            // The checker refuses a workflow that still has one, so a run
            // never starts with it. A blank is never handed to an action.
            Input::Blank { ask } => Err(format!(
                "This workflow still has a blank to fill in: {}",
                in_quotes(ask)
            )),
        }
    }

    /// Fills a template in. Only text, numbers and yes/no are put into text;
    /// nothing is evaluated.
    fn render(&self, template: &Template) -> Result<String, String> {
        let mut text = String::new();
        for part in &template.0 {
            match part {
                Part::Text(words) => text.push_str(words),
                Part::From(reference) => {
                    let said = match self.found(reference)? {
                        Value::Text(words) => words.clone(),
                        Value::Number(number) => number.words(),
                        Value::YesNo(yes) => if *yes { "yes" } else { "no" }.to_owned(),
                        Value::List(_) | Value::Record(_) => {
                            return Err(format!(
                                "Sovra could not put {} into a sentence, because it is not one \
                                 piece of text.",
                                Called::of(self.made_by(&reference.step), &reference.field).alone()
                            ));
                        }
                    };
                    // Only in a trial: a number or a yes that stands in for
                    // one a step would have given back must never read as a
                    // real one, so its place is taken by words that say so.
                    if self.state.stand_ins.contains(&reference.step) {
                        text.push_str(&self.stand_in_words(reference));
                    } else {
                        text.push_str(&said);
                    }
                }
            }
            // A template can drop the same large result in many times over.
            // It is stopped as soon as it is more than Sovra keeps, and
            // never built to its full length first.
            if text.len() > MAX_RESULT_BYTES {
                return Err(
                    "Sovra could not put that text together, because it came out too long. \
                     Put less of what earlier steps gave back into it."
                        .to_owned(),
                );
            }
        }
        Ok(text)
    }

    /// Whether the **If** `step` is true for this run.
    pub(super) fn holds(&self, step: &IfStep) -> Result<bool, String> {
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
