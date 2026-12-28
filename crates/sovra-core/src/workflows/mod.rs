//! Workflows: a repeatable task kept as data, and the pure engine that runs it.
//!
//! This module owns, file by file:
//!
//! - `definition.rs`: the stored form of a workflow ([`Definition`]): one
//!   **When**, a tree of steps, limits, a canonical form and the BLAKE3 hash
//!   that is its identity. Values, their shapes, and the limits every other
//!   file shares;
//! - `acted_from.rs`: where a person was when they answered, stopped a run or
//!   started one ([`ActedFrom`]): at this computer, or on a paired phone;
//! - `address.rs`: where a step can go ([`Slot`]): a list of steps and a gap
//!   in it, named the same way by the picture, the step list and every edit;
//! - `shown.rs`: text as a person sees it: what a workflow's words may not
//!   hold, and how a sentence writes them on one line;
//! - `start_time.rs`: when a workflow starts by the clock, in a stored form
//!   of its own ([`StartTime`]);
//! - `timetable.rs`: when a workflow that is on starts next, which of its times
//!   were missed, and whether the clock can be gone by ([`Timetable`]);
//! - `effects.rs`: what an action declares about itself ([`ActionSpec`],
//!   [`EffectClass`]): its sentence, its inputs and which of them are places
//!   ([`PlaceKind`]), its result, its class and its undo. What text with a
//!   meaning must be ([`TextRule`]), how an undo is filled in, and the
//!   catalogue of actions ([`ActionCatalogue`]);
//! - `builtin.rs`: the first actions a **Do** step can use, declared as data
//!   ([`builtin_actions`]), and which of them a person may pick;
//! - `ask_ai.rs`: what the AI is told when a step asks it about a text, and
//!   what its answer means ([`AiQuestion`]). `days_in_text.rs` writes beside each
//!   date which day that is, so that "this week" is right;
//! - `connected.rs`: what a connected app can do, as actions a step can use
//!   ([`connected_action`], [`with_connected`]), and what a step gives turned
//!   back into what the app is asked ([`arguments_from`]);
//! - `gate.rs`: whether one call may go out now ([`decide`]), asked right
//!   before it is made;
//! - `check.rs`: the checker that decides whether a workflow may be turned on
//!   ([`check`]);
//! - `earlier.rs`: what a step may use from the steps before it, for a picker
//!   ([`earlier_results`]), read off the checker's own walk;
//! - `run.rs`: a run as a journal of entries, the fold that turns a journal
//!   into a [`RunState`], [`next`], which says what a driver must do now, and
//!   the bounds on everything an entry holds;
//! - `run/trial.rs`: what only a trial run has, the run behind **Try it**
//!   ([`start_trial`]): what a step would do ([`WouldStep`]), stand-ins for
//!   what was not done, and the walk that follows an **If** both ways;
//! - `seen.rs`: what was in a step's files when a person was asked about it
//!   ([`FilesSeen`]), and why a step then leaves another file alone;
//! - `actions.rs`: the port a driver asks through to have one action carried
//!   out ([`ActionRunner`]);
//! - `store.rs`: the storage port a driver appends to ([`WorkflowStore`]),
//!   and what a list of a workflow's runs holds ([`RunListing`]);
//! - `history.rs`: how many runs of a workflow are kept, and which go
//!   ([`runs_to_forget`]);
//! - `summary.rs`: the one writer of every sentence about a workflow, and
//!   the "What this can do" card ([`sentences`], [`can_do_card`]);
//! - `board.rs`: a workflow as cards one under the other, with where a step
//!   can be added and where the way divides ([`board`]);
//! - `gave.rs`: what a step gave, so that a person can read it ([`Gave`]);
//! - `view.rs`: a run read back step by step for a person ([`run_view`]);
//! - `trial_report.rs`: whether a trial run worked ([`trial_result`]) and
//!   what it could not show ([`trial_notes`]);
//! - `flow.rs`: where everything in a picture of a workflow goes
//!   ([`layout`]);
//! - `newest.rs`: which step a change was about, for a person who watches a
//!   workflow being built ([`newest`]);
//! - `edit.rs`: the small checked edits a workflow is built and changed
//!   through ([`apply_edits`]), the way back from each, and what a change
//!   widens ([`widenings`]);
//! - `testing.rs` and `regressions.rs`: workflows and made-up actions the
//!   tests share, and one test for each fault a review found. Tests only.
//!
//! `sovra-app` puts the parts together: the driver in `sovra-runtime` walks
//! runs through [`next`], the adapter in `sovra-store-surreal` keeps their
//! journals, and the Workflows page in `sovra-ui` shows and edits workflows.
//! Not everything here has a button on a screen yet.
//! `docs/workflow-internals.md` describes how the pieces fit and what is
//! still missing.
//!
//! Pure: every function takes the instant it needs. There is no clock, no IO and
//! no expression language. A step uses an earlier result through a stored
//! [`Reference`] (which step, which field), and a [`Template`] only substitutes
//! such references into text.

mod acted_from;
mod actions;
mod address;
mod answered;
mod ask_ai;
mod board;
mod builtin;
mod check;
mod connected;
mod dates;
mod days_in_text;
mod definition;
mod details;
mod earlier;
mod edit;
mod effects;
mod flow;
mod gate;
mod gave;
mod history;
mod newest;
mod run;
mod seen;
mod shown;
mod start_time;
mod store;
mod summary;
#[cfg(test)]
mod testing;
mod timetable;
mod trial_report;
mod typed_time;
mod view;

// What a workflow's own words could do to what Sovra says of it.
#[cfg(test)]
mod hostile_words;

// The tests a review of this module left behind, one for each fault it found.
#[cfg(test)]
mod regressions;

pub use crate::schedules::clock;
pub use acted_from::{ActedFrom, MAX_PHONE_NAME_CHARS, PhoneName};
pub use actions::{ActionCall, ActionOutcome, ActionRunner, RunnerGap, runner_gaps};
pub use address::{SequenceRef, Slot};
pub use answered::answer_goes_to;
pub use ask_ai::{AiAnswers, AiQuestion, answer_in_words, answer_yes_or_no};
pub use board::{
    AnswerWith, Board, Card, CardApp, CardKind, Fork, Hue, Lane, NO, Names, Piece, Start, YES,
    board, line_words, start_words, two_paths,
};
pub use builtin::{
    BuiltinAction, MAX_FILES_LISTED, MAX_TEXT_READ_BYTES, OutputLabel, PickableAction,
    builtin_actions, pickable_actions, shared_builtin_actions,
};
pub use check::{Finding, FindingKind, Report, Severity, check, that_fit};
#[cfg(test)]
pub(crate) use connected::tests::services as connected_services;
pub use connected::{
    ANSWER, MAX_ANSWER_BYTES, arguments_from, connected_action, connected_app, connected_app_name,
    connected_name, connected_result, connected_tool, connected_tool_words, connected_words,
    may_leave, with_connected,
};
pub use dates::date_findings;
pub use definition::{
    AskKind, AskStep, Budgets, Comparison, ConnectionKind, Definition, DefinitionHash, DoStep,
    EditorOnly, FieldKind, FormField, IfStep, Input, Limits, MAX_ACTION_CALLS,
    MAX_DEFINITION_BYTES, MAX_DEPTH, MAX_ENTRY_BYTES, MAX_QUEUE, MAX_READ_DEPTH, MAX_REASON_BYTES,
    MAX_RESULT_BYTES, MAX_RESULT_DEPTH, MAX_RUN_TIME_MS, MAX_RUNS_PER_DAY, MAX_SAID_BYTES,
    MAX_SENDS, MAX_STEP_NAME_CHARS, MAX_STEP_TIME_MS, MAX_STEPS, MAX_TRIES, MAX_WAIT_MS, Number,
    OnExpiry, OutlineRow, Overlap, Part, Place, Reference, SCHEMA_VERSION, Shape, Step, StepId,
    StepPath, StopStep, Template, Value, WaitFor, WaitStep, When, Who, WorkflowId, unused_results,
};
pub use earlier::{EarlierResult, EarlierStep, Wanted, earlier_results};
pub use edit::{
    Applied, Edit, EditHistory, NewInWorkflow, Refusal, RefusalKind, Reverse, Widening,
    WideningKind, apply_edit, apply_edits, apply_reverse, as_edited, edit_widens,
    sends_or_changes_outside, widenings,
};
pub(crate) use edit::{AskedFor, Asks, ITS_ANSWERS, ITS_WORDS, new_outside, widenings_and_words};
#[cfg(test)]
pub(crate) use edit::{all_that_reaches_outside, new_outside_since};
pub use effects::{
    ActionCatalogue, ActionFacts, ActionName, ActionSpec, CallTest, EffectClass, InputSpec,
    MAX_FOLDER_LOCATION_BYTES, Phrase, PlaceKind, StricterCall, TextRule, UndoDeclaration,
    UndoSource,
};
pub use flow::{
    BoxKind, DropTarget, FLOW_BOX_HEIGHT, FLOW_BOX_WIDTH, FLOW_DROP_REACH, FlowBox, FlowColumn,
    FlowJoin, FlowLine, FlowPoint, FlowRect, FlowScene, FlowShape, FlowTail, LineEnd, Mark, Moves,
    Neighbours, StepApp, UndoItem, UndoLane, layout, layout_as, slot_at,
};
pub use gate::{GateAnswer, REACHES_SOMETHING_ELSE, decide};
pub use gave::{Gave, readable_answer};
pub use history::{MAX_RUNS_KEPT, runs_to_forget};
pub use newest::{Came, Newest, newest};
pub use run::{
    Answer, Asked, Assumed, Assumption, Attempt, AttemptOutcome, Choice, Covered, Effect, Expiry,
    JournalEntry, JournalHead, KnownVersion, LimitHit, Lost, NotDone, NotRunReason, Occurrence,
    Outcome, Rejected, RepeatKey, RunEvent, RunId, RunState, RunStatus, StandIn, StartDecision,
    StartLoad, StartedBy, StepPlanned, StopReason, TRIAL_COPY_GONE, TimerRef, TimerSet,
    TrialAction, TrialFacts, TriggerEventId, Undo, UndoEnd, UndoStarted, WaitAbout, WaitId,
    WaitOpened, WhenExpired, Would, WouldAsk, WouldDo, WouldEnd, WouldStep, WouldWait, fold, load,
    may_start, next, next_in, repeat_key, start, start_trial, undo_key, wake_at,
};
pub use seen::{FileSeen, FilesSeen};
pub use shown::in_quotes;
pub(crate) use shown::inside_quotes;
pub use start_time::{ClockTime, MAX_START_GAP_MS, StartDay, StartTime};
pub use store::{
    DueTimer, EndedRun, Forget, Forgotten, MAX_LISTED_WORDS_BYTES, MAX_RUNS_LISTED, OpenWait,
    RunCursor, RunEnding, RunIndex, RunListing, RunProgress, RunSummary, StartClaim, StoredJournal,
    WorkflowStore,
};
pub use summary::{
    CanDo, CanDoCard, CardPart, Sentence, YOUR_ANSWER, can_do_card, in_short, people_words,
    result_words, sentences, step_in_short,
};
pub use timetable::{
    CLOCK_SETTLES, ClockIs, ClockWatch, EVERYTHING_WAS_STOPPED, Look, MAX_NOT_STARTED_KEPT,
    NextStart, NotStarted, SetTime, TIMETABLE_RECORD, Timetable, TurnWent, WhyNotStarted, look,
    started_by_itself_words, time_on_the_clock,
};
pub(crate) use trial_report::try_end;
pub use trial_report::{
    EndedEarly, TrialNote, TrialNoteKind, TrialResult, TryEnd, WhyEarly, trial_notes, trial_result,
};
pub use typed_time::{MomentFault, typed_clock, typed_moment};
pub use view::{
    AppExchange, MAX_CAME_BACK_BYTES, MAX_WHY_BYTES, MAX_WOULD_INPUTS, MAX_WOULD_TEXT_BYTES,
    MAX_WOULD_VALUE_BYTES, RunView, StepState, StepView, WouldInput, WouldKind, WouldView,
    run_view,
};

/// Everything in this module that can be refused: a workflow that cannot be read,
/// a journal entry that does not fit the run, a wrong version handed to [`next`],
/// and what a store reports. Written for a person to read.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum WorkflowError {
    #[error("{0}")]
    Unreadable(String),
    /// The checker found something that blocks turning the workflow on. The
    /// text is the first finding, as the checker worded it.
    #[error("{0}")]
    NotReady(String),
    #[error(
        "this run started with another version of the workflow, and it finishes on that version"
    )]
    WrongDefinition {
        expected: DefinitionHash,
        got: DefinitionHash,
    },
    #[error("another copy of Sovra has taken over this run")]
    StaleOwner,
    #[error("this run has not started")]
    NotStarted,
    #[error("this run has already started")]
    AlreadyStarted,
    #[error("this run has already finished")]
    RunFinished,
    #[error("this run has been stopped, and a stopped run starts nothing more")]
    Stopped,
    #[error("this is not the next try of that step")]
    OutOfTurn,
    #[error("that step is still running")]
    StepStillRunning,
    #[error("that step already has its result, and a finished step is never run again")]
    AlreadyHasResult,
    #[error(
        "Sovra cannot tell whether that step happened, so a person decides before it runs again"
    )]
    NeedsPerson,
    #[error("that step is waiting for a person's answer")]
    WaitingForPerson,
    #[error("that try must carry the key Sovra worked out for it")]
    WrongKey,
    #[error("that try is written as safer than its action says it is")]
    ClassTooMild,
    #[error("that try must name the way back its action declares, and no other")]
    WrongUndo,
    /// A step cannot be put back because a part its undo needs is missing or
    /// cannot be used. The text is the whole reason, for a person to read.
    #[error("{0}")]
    CannotPutBack(String),
    #[error(
        "putting that step back must be given exactly what the step itself recorded, and \
         nothing else"
    )]
    UndoNotAsRecorded,
    #[error("there is no step with that name in this run")]
    UnknownStep,
    #[error("there is no question with that name in this run")]
    UnknownWait,
    #[error("this question has already been asked")]
    AlreadyAsked,
    #[error("this question was already answered, and an answer is used once")]
    AlreadyAnswered,
    #[error("this question has run out of time")]
    QuestionExpired,
    #[error("what was asked is not what this answer was given to")]
    ContentChanged,
    #[error("that person may not answer this question")]
    NotAllowedToAnswer,
    #[error("that answer does not fit the question")]
    AnswerDoesNotFit,
    #[error("that step is already waiting")]
    TimerAlreadySet,
    #[error("nothing is waiting for that time")]
    UnknownTimer,
    #[error("it is not that time yet")]
    TimerNotDue,
    #[error("this run is already being stopped")]
    AlreadyStopping,
    #[error("that step has nothing recorded that can be put back")]
    NothingToPutBack,
    #[error("putting that step back has already been tried, and it is tried once")]
    AlreadyPutBack,
    #[error("that step cannot start until a person has said yes to it")]
    NotApproved,
    #[error("that step is not exactly what the person said yes to, so it does not start")]
    NotWhatWasApproved,
    #[error("a person has already decided what to do about that step, and their answer stands")]
    PersonDecided,
    #[error("this question no longer needs an answer: Sovra has since learnt what happened")]
    NoLongerAsked,
    #[error("what that step gave back is too large for Sovra to keep")]
    ResultTooLarge,
    #[error("what that step is given is too large for Sovra to keep")]
    InputTooLarge,
    #[error("what this run was started with is too large for Sovra to keep")]
    RunInputTooLarge,
    #[error("that is too much for Sovra to keep as one entry of a run's history")]
    EntryTooLarge,
    #[error("that step is not inside a repeat, so it has no place in one")]
    NotInARepeat,
    #[error(
        "a trial run is started by hand under a name of its own, and no other run is started \
         that way"
    )]
    NotATrialStart,
    #[error("a trial run ends as a trial run, and no other run does")]
    NotATrialEnding,
    #[error(
        "this is a trial run: it never carries out a step that would change or send anything, \
         and it puts nothing back"
    )]
    TrialChangesNothing,
    #[error("a trial run does not wait: it notes how long a real run would wait and goes on")]
    TrialDoesNotWait,
    #[error("that can only be written in a trial run, and this is a real run")]
    OnlyInATrial,
    #[error("that step already has its place in this trial run, and a step is shown once")]
    AlreadyTried,
    #[error(
        "what that step is said to give back in a trial is not what its action says it gives back"
    )]
    StandInDoesNotFit,
    #[error("that entry belongs to another run")]
    WrongRun,
    #[error(
        "part of this run's history is missing: entry {expected} should come next, and entry \
         {found} was found. Sovra does nothing more with this run"
    )]
    JournalGap { expected: u64, found: u64 },
    #[error(
        "part of this run's history is there twice: entry {expected} should come next, and \
         entry {found} was found again. Sovra does nothing more with this run"
    )]
    JournalRepeat { expected: u64, found: u64 },
    #[error(
        "entry {at} of this run's history belongs to another run. Sovra does nothing more with \
         this run"
    )]
    JournalWrongRun { at: u64 },
    #[error(
        "this run's history does not hold together at entry {at}: that entry or the one before \
         it was changed after it was written. Sovra does nothing more with this run"
    )]
    JournalChanged { at: u64 },
    #[error(
        "this run's history does not match its record: {recorded} entries were written and \
         {found} were found. Sovra does nothing more with this run"
    )]
    JournalCutShort { recorded: u64, found: u64 },
    #[error("the run's history has moved on: expected {expected} entries, found {found}")]
    Conflict { expected: u64, found: u64 },
    #[error("the workflow history is not available: {0}")]
    Unavailable(String),
    #[error("the workflow history could not be read or written: {0}")]
    Backend(String),
    #[error("not found: {0}")]
    NotFound(String),
}
