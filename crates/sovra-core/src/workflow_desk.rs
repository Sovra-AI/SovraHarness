//! The workflow desk: where workflows are kept, changed and turned on.
//!
//! [`crate::workflows`] says what a workflow is and how one edit is checked.
//! This module says what happens around that, and decides it without any IO:
//!
//! - the commands a screen or Sovra's helper sends and the events that answer
//!   them ([`DeskCommand`], [`DeskEvent`]);
//! - who may change what: a change the person makes is made at once, and a
//!   change the helper proposes waits for the person when it lets the workflow
//!   do more ([`decide`]);
//! - what is kept beside the saved workflow: whether it is on, which version
//!   is in use, who changed it and what waits for an answer ([`DeskRecord`]);
//! - when a workflow may be turned on ([`turn_on_blockers`]);
//! - what a person says yes to before a workflow runs, starts by itself or goes
//!   live, and before a test run ([`WorkflowView::new_to_agree`],
//!   [`WorkflowView::ask_before_try`]);
//! - what a screen reads, folded from events ([`DeskState`], [`WorkflowView`]).
//!
//! Two rules hold everywhere here. A workflow changes only through a list of
//! [`Edit`] given to [`apply_edits`]: no command carries a whole workflow. And
//! only a person turns a workflow on: [`HelperRequest`] is everything the
//! helper may ask, and turning on is not in it.
//!
//! Pure: every function is given the time and the time zone it needs.

mod agreed;
mod first_try;
mod own_words;

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::Timestamp;
use crate::artifacts::ArtifactVersion;
use crate::records::RecordRow;
use crate::time_zone::LocalZone;
use crate::workflows::{
    ActionCatalogue, ActionName, Applied, CanDoCard, Definition, DefinitionHash, Edit, EndedEarly,
    FindingKind, MAX_DEFINITION_BYTES, PhoneName, Refusal, RefusalKind, Report, Sentence, SetTime,
    Step, StepId, TrialResult, TryEnd, When, Widening, WorkflowId, apply_edits, can_do_card, check,
    date_findings, sends_or_changes_outside, sentences, that_fit, try_end, widenings,
    widenings_and_words,
};

use agreed::{Agreed, new_to_agree};
pub use agreed::{NewToAgree, TOO_LONG_FOR_A_PHONE, starts_by_itself};
pub use first_try::{TEST_RUN_WILL, waits_for_a_yes};
use own_words::WordsTyped;

/// The kind the desk's own record is saved under, beside company records.
pub const DESK_RECORD: &str = "workflow_desk";
/// How many of the helper's suggestions may wait for an answer on one workflow.
pub const MAX_PROPOSALS: usize = 3;
/// How many paired phones are named beside who changed a workflow.
pub const MAX_PHONES_NAMED: usize = 5;
/// How many edits one change may hold.
pub const MAX_EDITS_PER_CHANGE: usize = 200;
/// How many workflows one person keeps.
pub const MAX_WORKFLOWS: usize = 500;
/// How many kept versions a screen is given, newest first.
pub const VERSIONS_SHOWN: usize = 50;
/// The name a workflow has until it is given one.
pub const UNTITLED: &str = "Untitled workflow";
/// Said of a workflow that was deleted.
pub const GONE: &str = "That workflow is no longer here.";
/// How many of the checker's findings a refusal to turn on spells out.
const BLOCKERS_SHOWN: usize = 5;

// ---------------------------------------------------------------------------
// Who
// ---------------------------------------------------------------------------

/// Who proposes a change.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Proposer {
    /// The person, by a click, a drag or a pick.
    Person,
    /// Sovra's helper, in chat.
    Helper,
}

/// Where the person was when they turned a workflow on. There is no helper
/// here: a helper cannot be the one who turns a workflow on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PersonAt {
    ThisComputer,
    /// A paired phone, by the name the person gave it.
    Phone {
        device: String,
    },
}

/// Who has changed a workflow since its last kept version.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Authors {
    #[serde(default)]
    pub person: bool,
    #[serde(default)]
    pub helper: bool,
}

impl Authors {
    fn with(mut self, by: Proposer) -> Self {
        match by {
            Proposer::Person => self.person = true,
            Proposer::Helper => self.helper = true,
        }
        self
    }

    /// Who it was, for a line such as "Changed by you and Sovra's helper".
    pub const fn words(self) -> &'static str {
        match (self.person, self.helper) {
            (true, true) => "you and Sovra's helper",
            (true, false) => "you",
            (false, true) => "Sovra's helper",
            (false, false) => "nobody",
        }
    }
}

// ---------------------------------------------------------------------------
// Commands
// ---------------------------------------------------------------------------

/// The name of one waiting suggestion, unique in its workflow.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ProposalId(pub u64);

/// A request about workflows.
///
/// There is no command that replaces a whole workflow. Every change is a list
/// of [`Edit`], whoever makes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeskCommand {
    /// Ask for every workflow, as rows.
    List,
    /// Ask for everything a screen shows about one workflow.
    Open {
        id: WorkflowId,
    },
    /// Start a new, empty workflow. It is off.
    CreateDraft {
        /// Given back with the answer, so the asker knows which one is theirs.
        request_id: u64,
        title: String,
        description: String,
        by: Proposer,
        /// The chat it is made from, which is where it talks until it is run
        /// from another one ([`DeskRecord::home_chat`]).
        chat: Option<String>,
    },
    /// Make these edits as one change: all of them or none.
    ApplyEdits {
        id: WorkflowId,
        edits: Vec<Edit>,
        by: Proposer,
        /// Where the person was when they made the change. This computer for
        /// a change of the helper's.
        from: PersonAt,
    },
    /// The person says yes to a waiting suggestion.
    AcceptProposal {
        id: WorkflowId,
        proposal: ProposalId,
        /// The workflow the person was looking at when they read the
        /// suggestion. It is refused when the workflow has changed since: the
        /// same edits on top of another workflow are another change than the
        /// one they read.
        seen: DefinitionHash,
        by: PersonAt,
    },
    /// The person says no to a waiting suggestion.
    DeclineProposal {
        id: WorkflowId,
        proposal: ProposalId,
    },
    Undo {
        id: WorkflowId,
    },
    Redo {
        id: WorkflowId,
    },
    /// Keep the workflow as it is now as a version.
    KeepVersion {
        id: WorkflowId,
    },
    /// Make a kept version the working copy again. What is in use stays.
    RestoreVersion {
        id: WorkflowId,
        version: u32,
    },
    /// Put the workflow as it is now into use, and let it start by itself.
    TurnOn {
        id: WorkflowId,
        /// The workflow the person was looking at. Turning on is refused when
        /// it has changed since, so nobody turns on what they have not seen.
        seen: DefinitionHash,
        /// The person was shown what is new in it ([`NewToAgree`]) and said
        /// yes.
        agreed: bool,
        by: PersonAt,
    },
    /// Put the workflow as it is now to use, so that a run can start with it.
    /// It is what **Run** does before it runs, and what **Make it live** does.
    /// It never lets a workflow start by itself that did not before, and it
    /// never moves the times of one that does.
    ///
    /// Refused with [`DeskRefusal::new_to_agree`] while something in it is new
    /// to the person and they have not said yes.
    PutToUse {
        id: WorkflowId,
        /// The workflow the person was looking at.
        seen: DefinitionHash,
        /// The person was shown what is new in it ([`NewToAgree`]) and said
        /// yes.
        agreed: bool,
        /// The chat they pressed it in, which is where it talks from now on.
        /// `None` leaves that as it is.
        chat: Option<String>,
        by: PersonAt,
    },
    TurnOff {
        id: WorkflowId,
        by: PersonAt,
    },
    /// The person says yes to what a test run of this workflow will do
    /// ([`WorkflowView::ask_before_try`]). Answered with
    /// [`DeskEvent::TryAllowed`]. It starts nothing, and it is no yes to a run.
    LetTryRead {
        id: WorkflowId,
        /// The workflow the person was looking at. It is refused when it has
        /// changed since: a yes is for what they read.
        seen: DefinitionHash,
    },
    /// Move the workflow out of sight. It must be off.
    Delete {
        id: WorkflowId,
        by: PersonAt,
    },
    /// Find where a folder the person just picked really is on this
    /// computer, with every shortcut on the way to it followed, so that a
    /// step is pointed at the place itself. A step pointed at a shortcut is
    /// refused when it runs. Nothing is changed and no workflow is named.
    /// Answered with [`DeskEvent::FolderResolved`].
    ResolveFolder {
        /// Given back with the answer.
        request_id: u64,
        /// The location the folder picker gave.
        location: String,
    },
}

impl DeskCommand {
    /// Whether only a person may send this. Everything that decides, puts into
    /// use or takes away is a person's: a helper proposes edits and reads.
    pub const fn person_only(&self) -> bool {
        match self {
            Self::List | Self::Open { .. } => false,
            Self::CreateDraft { by, .. } | Self::ApplyEdits { by, .. } => {
                matches!(by, Proposer::Person)
            }
            Self::AcceptProposal { .. }
            | Self::DeclineProposal { .. }
            | Self::Undo { .. }
            | Self::Redo { .. }
            | Self::KeepVersion { .. }
            | Self::RestoreVersion { .. }
            | Self::TurnOn { .. }
            | Self::PutToUse { .. }
            | Self::TurnOff { .. }
            | Self::LetTryRead { .. }
            | Self::Delete { .. }
            // It looks at the person's disk, where they pointed.
            | Self::ResolveFolder { .. } => true,
        }
    }
}

/// The mark on the number of every request the helper makes.
///
/// A screen numbers its own requests, counting up from zero, and knows the
/// answer to one by its number. The helper's requests go through the same
/// desk and are answered with the same events, so their numbers carry this
/// bit, which a count from zero never reaches. [`HelperRequest::into_command`]
/// sets it whatever number it was given, and [`DeskState`] never takes an
/// answer that carries it for the answer to a person's request.
pub const HELPER_REQUEST_MARK: u64 = 1 << 63;

/// The number the helper's request `number` is sent under.
pub const fn helper_request_id(number: u64) -> u64 {
    number | HELPER_REQUEST_MARK
}

/// Whether `request_id` is the number of a request the helper made.
pub const fn is_helper_request(request_id: u64) -> bool {
    request_id & HELPER_REQUEST_MARK != 0
}

/// Everything Sovra's helper may ask of the desk, and nothing else.
///
/// Code that acts for the helper holds one of these and turns it into a
/// command with [`Self::into_command`]. There is no kind here for turning a
/// workflow on, putting one to use, accepting a suggestion, restoring or
/// deleting, so no helper can ask for one: the type has no way to say it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HelperRequest {
    List,
    Open {
        id: WorkflowId,
    },
    CreateDraft {
        /// Any number the asker likes. It is sent, and comes back, as
        /// [`helper_request_id`] of it.
        request_id: u64,
        title: String,
        description: String,
        /// The chat the helper builds it in. Sovra fills this in: it is
        /// nothing a model says.
        chat: Option<String>,
    },
    ApplyEdits {
        id: WorkflowId,
        edits: Vec<Edit>,
    },
}

impl HelperRequest {
    /// The command for this request, marked as the helper's: who it is by,
    /// and the number it carries.
    pub fn into_command(self) -> DeskCommand {
        match self {
            Self::List => DeskCommand::List,
            Self::Open { id } => DeskCommand::Open { id },
            Self::CreateDraft {
                request_id,
                title,
                description,
                chat,
            } => DeskCommand::CreateDraft {
                request_id: helper_request_id(request_id),
                title,
                description,
                by: Proposer::Helper,
                chat,
            },
            Self::ApplyEdits { id, edits } => DeskCommand::ApplyEdits {
                id,
                edits,
                by: Proposer::Helper,
                from: PersonAt::ThisComputer,
            },
        }
    }
}

// ---------------------------------------------------------------------------
// Refusals
// ---------------------------------------------------------------------------

/// What was asked for when something was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Asked {
    Create,
    Edit,
    AcceptProposal,
    DeclineProposal,
    Undo,
    Redo,
    KeepVersion,
    RestoreVersion,
    TurnOn,
    PutToUse,
    LetTryRead,
    Delete,
}

/// Why something was not done. Nothing was changed.
///
/// A refusal is an answer, not a fault: a screen shows the reasons beside what
/// was tried, and the helper reads them and tries something else.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeskRefusal {
    pub asked: Asked,
    pub by: Proposer,
    /// Why, in plain words. Never empty.
    pub reasons: Vec<String>,
    /// The obvious way to make it work, when there is one.
    pub fix: Option<String>,
    /// The steps the reasons are about.
    pub steps: Vec<StepId>,
    /// Which edit of the change could not be made, the first being 0.
    pub edit: Option<usize>,
    /// The checker's own kind, when the refusal is its.
    pub kind: Option<RefusalKind>,
    /// Set when all that is missing is the person's yes to what is new. A
    /// screen asks with it, and sends the same again with `agreed`.
    pub new_to_agree: Option<NewToAgree>,
}

/// Why a step the person added or changed could not be saved under the name
/// their screen gave it.
const CHANGED_MEANWHILE: &str =
    "This workflow changed at the same moment, so this was not done. Try it again.";

impl DeskRefusal {
    /// A refusal the desk itself gives.
    pub fn plain(asked: Asked, by: Proposer, reason: impl Into<String>) -> Self {
        Self {
            asked,
            by,
            reasons: vec![reason.into()],
            fix: None,
            steps: Vec::new(),
            edit: None,
            kind: None,
            new_to_agree: None,
        }
    }

    /// The refusal that asks the person to say yes to `new` first.
    pub fn until_agreed(asked: Asked, new: NewToAgree) -> Self {
        let words = match asked {
            Asked::TurnOn => new.words_of_the_switch(),
            Asked::Create
            | Asked::Edit
            | Asked::AcceptProposal
            | Asked::DeclineProposal
            | Asked::Undo
            | Asked::Redo
            | Asked::KeepVersion
            | Asked::RestoreVersion
            | Asked::PutToUse
            | Asked::LetTryRead
            | Asked::Delete => new.words(),
        };
        Self {
            new_to_agree: Some(new),
            ..Self::plain(asked, Proposer::Person, words)
        }
    }

    #[must_use]
    pub fn with_fix(mut self, fix: impl Into<String>) -> Self {
        self.fix = Some(fix.into());
        self
    }

    /// A refusal from the checked edits, in the same words.
    ///
    /// The helper names the steps it adds. For the person their screen does,
    /// from the workflow it shows, so a name that does not fit means that the
    /// workflow changed under it. They are told that, and not about names
    /// they never see.
    pub fn from_core(asked: Asked, by: Proposer, refusal: Refusal) -> Self {
        let about_a_name = matches!(
            refusal.kind,
            RefusalKind::NameTaken | RefusalKind::NameMustStay | RefusalKind::BadName
        );
        let refusal = match by {
            Proposer::Person if about_a_name => Refusal {
                reason: CHANGED_MEANWHILE.to_owned(),
                fix: None,
                ..refusal
            },
            Proposer::Person | Proposer::Helper => refusal,
        };
        Self {
            asked,
            by,
            reasons: vec![refusal.reason],
            fix: refusal.fix,
            steps: refusal.steps,
            edit: refusal.edit,
            kind: Some(refusal.kind),
            new_to_agree: None,
        }
    }

    /// The reasons and the fix as one line, for a status line or a helper.
    pub fn words(&self) -> String {
        let mut words = self.reasons.join(" ");
        if let Some(fix) = &self.fix {
            words.push(' ');
            words.push_str(fix);
        }
        words
    }
}

// ---------------------------------------------------------------------------
// Who may change what
// ---------------------------------------------------------------------------

/// What happens to a proposed change.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Decision {
    /// It is made now.
    Apply(Box<Applied>),
    /// It is the helper's, for a workflow that starts by itself and reaches
    /// outside Sovra, so it is not made. It waits for the person, with what it
    /// would give.
    Wait(Box<Applied>),
    /// It is not made, and nothing waits.
    Refuse(DeskRefusal),
}

/// Decides what happens to `edits` proposed by `by` for `working`. `on` says
/// whether the workflow starts by itself now.
///
/// - The person's change is made when the checked edits accept it, even when
///   it lets the workflow do more: they did it themselves.
/// - The helper's change to a workflow that is run by hand, or is off, is made
///   when it is accepted. Nothing runs it until a person presses **Run** or
///   the switch, and each of them asks about what is new
///   ([`WorkflowView::new_to_agree`]).
/// - The helper's change to a workflow that starts by itself waits for the
///   person when the workflow sends or changes anything outside Sovra, before
///   the change or after it: its words would go out with nobody there to read
///   them. It is refused when [`MAX_PROPOSALS`] already wait (`waiting`).
/// - What the checked edits refuse is refused for both, in the same words.
pub fn decide(
    working: &Definition,
    edits: &[Edit],
    by: Proposer,
    on: bool,
    waiting: usize,
    catalogue: &ActionCatalogue,
) -> Decision {
    if edits.is_empty() {
        return Decision::Refuse(DeskRefusal::plain(
            Asked::Edit,
            by,
            "There is nothing to change.",
        ));
    }
    if edits.len() > MAX_EDITS_PER_CHANGE {
        return Decision::Refuse(
            DeskRefusal::plain(
                Asked::Edit,
                by,
                format!(
                    "That is {} changes at once, and Sovra makes at most \
                     {MAX_EDITS_PER_CHANGE} together.",
                    edits.len()
                ),
            )
            .with_fix("Make them a few at a time."),
        );
    }
    let applied = match apply_edits(working, edits, catalogue) {
        Ok(applied) => Box::new(applied),
        Err(refusal) => {
            return Decision::Refuse(DeskRefusal::from_core(Asked::Edit, by, refusal));
        }
    };
    let waits = by == Proposer::Helper
        && on
        && applied.definition.hash() != working.hash()
        && [working, &applied.definition]
            .into_iter()
            .any(|one| sends_or_changes_outside(one, catalogue));
    if !waits {
        return Decision::Apply(applied);
    }
    if waiting >= MAX_PROPOSALS {
        return Decision::Refuse(
            DeskRefusal::plain(
                Asked::Edit,
                by,
                format!(
                    "{MAX_PROPOSALS} suggestions from Sovra's helper are already waiting for an \
                     answer on this workflow."
                ),
            )
            .with_fix("Press Keep or Undo on one of the waiting suggestions first."),
        );
    }
    Decision::Wait(applied)
}

// ---------------------------------------------------------------------------
// When a workflow may be turned on
// ---------------------------------------------------------------------------

/// What a person is told when they accept a suggestion for a workflow that
/// has changed since they read it.
pub const CHANGED_WHILE_READING: &str = "This workflow changed while you were reading. Look again.";

/// What a person is told who switches on a workflow that no clock starts.
pub const RUNS_WHEN_PRESSED: &str =
    "This workflow runs when you press Run. There is nothing to turn on.";
/// The most letters of a try's first problem the desk keeps.
pub const MAX_TRY_PROBLEM_CHARS: usize = 300;

/// The try of a workflow that counts, as the desk keeps it: which workflow
/// was tried, and whether the try worked. It is a try that worked when there
/// was one, and the last that ended when there was none
/// ([`DeskRecord::note_try`]).
///
/// It is kept only for the workflow as it was tried. Any change that makes
/// the workflow another one takes it away
/// ([`DeskRecord::keep_try_only_of`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tried {
    /// The workflow that was tried, exactly.
    pub hash: DefinitionHash,
    /// When the try ended.
    pub at: Timestamp,
    /// It was shown to its end with nothing a real run could not do.
    pub worked: bool,
    /// The first thing that went wrong, in one sentence, when it did not
    /// work. At most [`MAX_TRY_PROBLEM_CHARS`] letters.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
    /// Set when nothing went wrong and it still did not show the whole
    /// workflow: nobody answered its question, or a person said no or
    /// stopped it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ended_early: Option<EndedEarly>,
}

impl Tried {
    /// A try that ended, with its first problem cut to what is kept.
    pub fn new(hash: DefinitionHash, at: Timestamp, worked: bool, problem: Option<&str>) -> Self {
        let problem = problem
            .map(str::trim)
            .filter(|problem| !worked && !problem.is_empty())
            .map(|problem| problem.chars().take(MAX_TRY_PROBLEM_CHARS).collect());
        Self {
            hash,
            at,
            worked,
            problem,
            ended_early: None,
        }
    }

    /// The try that ended at `at` and added up to `result`.
    pub fn of(result: &TrialResult, at: Timestamp) -> Self {
        let problem = result.problems.first().map(String::as_str);
        Self {
            ended_early: result
                .ended_early
                .clone()
                .filter(|_| result.problems.is_empty()),
            ..Self::new(result.definition, at, result.worked, problem)
        }
    }

    /// How it ended, in one word.
    pub fn end(&self) -> TryEnd {
        try_end(
            self.worked,
            self.problem.is_some(),
            self.ended_early.as_ref(),
        )
    }
}

/// What kind of thing stops a workflow being turned on. A screen reads this
/// to offer the way to put it right, and never the sentence.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StaysOff {
    /// The workflow is not what the person was looking at any more.
    Changed,
    /// The checker found something to fill in or fix: which kind of thing,
    /// the step it is about when it is about one, and the input of that step,
    /// by the name it is saved under
    /// ([`Finding::input`](crate::workflows::Finding::input)).
    ToFix {
        finding: FindingKind,
        step: Option<StepId>,
        input: Option<String>,
    },
    /// There are more things to fix than are spelled out.
    MoreToFix,
    /// It has not been tried as it is now. Nothing gives this or the three
    /// below any more: no try is needed before a workflow is put to use.
    NotTried,
    TryFailed,
    TryEndedEarly,
    CannotTry,
    /// A suggestion of the helper's waits for an answer.
    SuggestionWaiting,
}

/// One thing that stops a workflow being turned on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TurnOnReason {
    pub kind: StaysOff,
    /// The sentence a person reads.
    pub text: String,
}

impl TurnOnReason {
    fn new(kind: StaysOff, text: impl Into<String>) -> Self {
        Self {
            kind,
            text: text.into(),
        }
    }
}

/// What is left to do before a workflow can be used as it is now.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum NextStep {
    /// Something is still to fill in or fix.
    Finish,
    /// Nothing gives this any more: no try is needed.
    Try,
    /// It starts by itself, and all it waits for is the switch, or **Make it
    /// live** when it is on already.
    TurnOn,
}

impl NextStep {
    pub const fn words(self) -> &'static str {
        match self {
            Self::Finish => "Not ready yet",
            Self::Try => "Ready to try",
            Self::TurnOn => "Ready to turn on",
        }
    }

    /// The next step for the workflow in `view`. `None` when there is nothing
    /// left to do: it is run by hand and is ready, or it is on and what it is
    /// now is live or goes live by itself. Also `None` when all that is left is
    /// a suggestion to answer, which has a mark of its own.
    pub fn of(view: &WorkflowView) -> Option<Self> {
        let next = Self::after(&view.turn_on_blockers)?;
        let waits_for_a_press = if view.on {
            view.waits_to_go_live
        } else {
            view.starts_by_itself
        };
        match next {
            Self::Finish | Self::Try => Some(next),
            Self::TurnOn => waits_for_a_press.then_some(next),
        }
    }

    /// The next step for a workflow that these things keep off. `TurnOn` only
    /// when there are none: a workflow is never called ready to turn on while
    /// anything keeps it off. Finishing it can be done beside a suggestion that
    /// waits.
    fn after(reasons: &[TurnOnReason]) -> Option<Self> {
        if reasons.is_empty() {
            return Some(Self::TurnOn);
        }
        let mut next = None;
        for reason in reasons {
            match reason.kind {
                StaysOff::ToFix { .. } | StaysOff::MoreToFix => return Some(Self::Finish),
                StaysOff::NotTried
                | StaysOff::TryFailed
                | StaysOff::TryEndedEarly
                | StaysOff::CannotTry => {
                    next = Some(Self::Try);
                }
                StaysOff::Changed | StaysOff::SuggestionWaiting => {}
            }
        }
        next
    }
}

/// What turning on is judged by. A later condition is one more field here and
/// one more line in [`turn_on_blockers`].
#[derive(Debug, Clone, Copy)]
pub struct TurnOnFacts<'a> {
    /// The checker's report on the workflow as it is now.
    pub report: &'a Report,
    /// How many of the helper's suggestions wait for an answer.
    pub proposals_waiting: usize,
    /// The workflow as it is now.
    pub working: DefinitionHash,
    /// The workflow the person was looking at when they pressed **Turn on**.
    /// `None` when nobody has pressed it and a screen only asks whether it
    /// could be.
    pub seen: Option<DefinitionHash>,
}

/// Everything that stops this workflow being turned on, each with its kind and
/// in plain words. When it is empty the workflow may be turned on.
///
/// This is the one place the conditions live. What a person has not agreed to
/// yet is not among them: that is one question, asked by the button they press
/// ([`WorkflowView::new_to_agree`]).
pub fn turn_on_blockers(facts: &TurnOnFacts<'_>) -> Vec<TurnOnReason> {
    let mut blockers = Vec::new();
    if facts.seen.is_some_and(|seen| seen != facts.working) {
        blockers.push(TurnOnReason::new(
            StaysOff::Changed,
            "This workflow has changed since you last looked at it. Look at it again first.",
        ));
    }
    let errors = facts.report.errors().count();
    let shown = that_fit(facts.report.errors(), BLOCKERS_SHOWN);
    blockers.extend(shown.into_iter().map(|finding| {
        let kind = StaysOff::ToFix {
            finding: finding.kind,
            step: finding.step.clone(),
            input: finding.input.clone(),
        };
        TurnOnReason::new(kind, finding.message.as_str())
    }));
    match errors.saturating_sub(BLOCKERS_SHOWN) {
        0 => {}
        1 => blockers.push(TurnOnReason::new(
            StaysOff::MoreToFix,
            "There is 1 more thing to fix.",
        )),
        more => blockers.push(TurnOnReason::new(
            StaysOff::MoreToFix,
            format!("There are {more} more things to fix."),
        )),
    }
    match facts.proposals_waiting {
        0 => {}
        1 => blockers.push(TurnOnReason::new(
            StaysOff::SuggestionWaiting,
            "A suggestion from Sovra's helper is waiting for your answer. Press Keep or Undo on \
             it first.",
        )),
        more => blockers.push(TurnOnReason::new(
            StaysOff::SuggestionWaiting,
            format!(
                "{more} suggestions from Sovra's helper are waiting for your answer. Press Keep \
                 or Undo on each of them first."
            ),
        )),
    }
    blockers
}

// ---------------------------------------------------------------------------
// What is kept beside the saved workflow
// ---------------------------------------------------------------------------

/// The version of a workflow that is in use: the one a run starts with.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InUse {
    pub hash: DefinitionHash,
    /// Its place among the kept versions, the oldest being 0.
    pub version: u32,
    pub by: PersonAt,
    pub at: Timestamp,
}

/// Where and when a workflow was last turned off.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TurnedOff {
    pub by: PersonAt,
    pub at: Timestamp,
}

/// Where and when a workflow was deleted.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Deleted {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by: Option<PersonAt>,
    pub at: Timestamp,
}

/// Why a version was kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KeptWhy {
    /// The person asked for it.
    Asked,
    /// The workflow was put to use as it was then: it was run, switched on or
    /// made live.
    TurnedOn,
    /// An earlier version was about to take its place as the working copy.
    BeforeRestore,
    /// Sovra's helper was about to change what a person had made or changed.
    BeforeHelper,
}

/// What the desk remembers about one kept version. The version's text is kept
/// with the workflow itself; this says who changed it and what it widened.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VersionNote {
    /// Its place among the kept versions, the oldest being 0.
    pub version: u32,
    /// When it was kept, which is also how a note is matched to its version.
    pub kept_at: Timestamp,
    pub hash: DefinitionHash,
    /// Who changed the workflow between the version before and this one.
    pub by: Authors,
    /// The paired phones the person changed it from, or accepted a change of
    /// the helper's on, by the names they gave them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub phones: Vec<String>,
    /// What this version can do that the one before it could not, in plain
    /// words. For the first version, what it can do that an empty one cannot.
    #[serde(default)]
    pub widened: Vec<String>,
    pub why: KeptWhy,
}

/// A suggestion of the helper's as it is saved: only the edits. What they
/// would widen is worked out again from the workflow as it is when shown.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredProposal {
    pub id: ProposalId,
    pub edits: Vec<Edit>,
    pub made_at: Timestamp,
}

/// Everything the desk keeps about one workflow besides the workflow itself.
///
/// Being on is here and not in the workflow: it is no part of what the
/// workflow does, so it is no part of its hash. Unknown parts are skipped on
/// reading, so a record a later Sovra wrote still says whether the workflow
/// is on.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeskRecord {
    /// Counts saves, so a stale copy is never written over a newer one.
    #[serde(default)]
    pub revision: u64,
    /// Whether the workflow is on. It is off until a person turns it on.
    #[serde(default)]
    pub on: bool,
    /// Since when it starts by itself, while it is on. The times it starts at
    /// are counted from here, and not from [`InUse::at`]: a person who runs it
    /// by hand puts a version to use, and that moves no time. `None` for a
    /// record from before this was written down ([`Self::starts_since`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on_since: Option<Timestamp>,
    /// The version a person last agreed to. It stays after turning off, so a
    /// screen can still say what has changed since.
    #[serde(default)]
    pub in_use: Option<InUse>,
    /// The chat it was built in or last run from. It talks there when a run
    /// was started from no chat of its own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub home_chat: Option<String>,
    /// Where it was turned off, while it is off. `None` for a workflow that
    /// was never on, and for one turned off before this was written down.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turned_off: Option<TurnedOff>,
    /// Who has changed the working copy since the last kept version.
    #[serde(default)]
    pub since_version: Authors,
    /// The paired phones the person has changed it from since then, or
    /// accepted a change of the helper's on, at most [`MAX_PHONES_NAMED`].
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub phones_since_version: Vec<String>,
    /// Where and when it was deleted, once it is. Its place is not known for
    /// one that was deleted from the Artifacts page.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deleted: Option<Deleted>,
    #[serde(default)]
    pub notes: Vec<VersionNote>,
    #[serde(default)]
    pub proposals: Vec<StoredProposal>,
    #[serde(default)]
    next_proposal: u64,
    /// The try of the workflow as it is now that counts: one that worked, or
    /// else the last that ended. Taken away by any change that makes the
    /// workflow another one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tried: Option<Tried>,
    /// The workflow, exactly, that the person said a test run may look things
    /// up for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    test_allowed: Option<DefinitionHash>,
    /// What the person typed into it themselves since they last put it to use.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    words_typed: WordsTyped,
    /// What it is called under `/`, now and before.
    #[serde(default, skip_serializing_if = "crate::skills::Shortcuts::is_empty")]
    pub shortcuts: crate::skills::Shortcuts,
}

impl DeskRecord {
    /// The record of a workflow that is made now, from this chat when it is
    /// made in one.
    pub fn made_in(chat: Option<String>) -> Self {
        Self {
            home_chat: chat,
            ..Self::default()
        }
    }

    /// Notes a try that ended. Returns whether that is news.
    ///
    /// Two tries of one workflow may go at once, and are heard of in any
    /// order. So the order they arrive in decides nothing: a try that worked
    /// is never replaced by one of the same workflow that did not, because
    /// the workflow has worked once exactly as it is, and between two alike
    /// the one that ended last is kept.
    pub fn note_try(&mut self, tried: Tried) -> bool {
        if let Some(kept) = self.tried.as_ref().filter(|kept| kept.hash == tried.hash) {
            let counts_more = match (kept.worked, tried.worked) {
                (true, false) => false,
                (false, true) => true,
                (true, true) | (false, false) => tried.at > kept.at,
            };
            if !counts_more {
                return false;
            }
        }
        self.tried = Some(tried);
        true
    }

    /// Takes the try away unless it was of the workflow with this hash: a
    /// try says nothing about a workflow that has changed since. Returns
    /// whether anything was taken away.
    pub fn keep_try_only_of(&mut self, hash: DefinitionHash) -> bool {
        if self.tried.as_ref().is_some_and(|tried| tried.hash != hash) {
            self.tried = None;
            return true;
        }
        false
    }

    /// Whether Sovra's helper ever changed this workflow: since its last kept
    /// version, or in a version kept before that.
    fn helper_had_a_hand(&self) -> bool {
        self.since_version.helper || self.notes.iter().any(|note| note.by.helper)
    }

    /// Whether Sovra's helper changed this workflow before it was ever put to
    /// use.
    pub fn helper_built(&self) -> bool {
        self.in_use.is_none() && self.helper_had_a_hand()
    }

    /// Notes that `by` changed the working copy, and where the person was who
    /// made the change or said yes to it. Returns whether that is news, which
    /// is when the record has to be saved again.
    pub fn note_change(&mut self, by: Proposer, from: &PersonAt) -> bool {
        let before = self.since_version;
        self.since_version = before.with(by);
        let mut news = self.since_version != before;
        match from {
            PersonAt::ThisComputer => {}
            PersonAt::Phone { device } => {
                let name = PhoneName::new(device).as_str().to_owned();
                if !self.phones_since_version.contains(&name)
                    && self.phones_since_version.len() < MAX_PHONES_NAMED
                {
                    self.phones_since_version.push(name);
                    news = true;
                }
            }
        }
        news
    }

    /// Starts "who changed it since the last version" afresh.
    pub fn start_afresh(&mut self) {
        self.since_version = Authors::default();
        self.phones_since_version.clear();
    }

    /// Whether `working` has to be kept as a version before `by` changes it.
    ///
    /// It has when the helper is about to change a workflow a person has made
    /// or changed since the last version. A helper may take steps out of a
    /// workflow that is not on without asking, and **Undo** does not
    /// outlive Sovra, so without a version nothing would hold what the person
    /// made. The version starts "who changed it since" afresh, so the changes
    /// a helper makes one after the other bring one version and not one each.
    ///
    /// A workflow that has nothing in it but its name is not kept.
    pub fn keeps_before(&self, by: Proposer, working: &Definition) -> bool {
        match by {
            Proposer::Person => false,
            Proposer::Helper => {
                self.since_version.person
                    && working.hash()
                        != Definition::draft(working.id.clone(), working.title.clone()).hash()
            }
        }
    }

    /// Notes a version that was just kept as number `version`.
    pub fn note_version(
        &mut self,
        version: u32,
        kept_at: Timestamp,
        hash: DefinitionHash,
        widened: Vec<String>,
        why: KeptWhy,
    ) {
        self.notes.push(VersionNote {
            version,
            kept_at,
            hash,
            by: self.since_version,
            phones: self.phones_since_version.clone(),
            widened,
            why,
        });
        self.start_afresh();
    }

    /// Since when it starts by itself, while it is on. A record from before
    /// that had a place of its own has the moment its version was put to use.
    pub fn starts_since(&self) -> Option<Timestamp> {
        self.on
            .then(|| self.on_since.or_else(|| Some(self.in_use.as_ref()?.at)))
            .flatten()
    }

    /// Puts the kept version `version`, which is `now`, to use: runs start with
    /// it from here on. `before` is the version that was in use, when it can be
    /// read, and `switch` says that the person switched the workflow on with
    /// it.
    ///
    /// A workflow that is off stays off without the switch. One that is on
    /// keeps the moment its times are counted from, unless the times themselves
    /// changed: counted from before, a time that had passed when the person
    /// chose it would be taken for one that was missed. One that no clock
    /// starts any more is not on.
    pub fn put_to_use(
        &mut self,
        version: InUse,
        before: Option<&Definition>,
        now: &Definition,
        switch: bool,
    ) {
        // Putting it to use is a yes to all of it.
        self.words_typed.clear();
        let on = starts_by_itself(now) && (self.on || switch);
        if on {
            let same_times = before.is_some_and(|before| before.when == now.when);
            let since = self.starts_since().filter(|_| same_times);
            self.turn_on(version.hash, version.version, version.by, version.at);
            self.on_since = since.or(self.on_since);
        } else {
            self.on = false;
            self.on_since = None;
            self.in_use = Some(version);
        }
    }

    /// Says of a workflow whose version in use is `in_use` that it is not on,
    /// when no clock starts it. A Sovra from before kept every workflow that
    /// could be run as on. Returns whether that is news.
    pub fn is_not_on_by_hand(&mut self, in_use: &Definition) -> bool {
        let news = self.on && !starts_by_itself(in_use);
        if news {
            self.on = false;
            self.on_since = None;
        }
        news
    }

    /// Puts kept version `version` to use and lets it start by itself from
    /// `at` on.
    pub fn turn_on(&mut self, hash: DefinitionHash, version: u32, by: PersonAt, at: Timestamp) {
        self.on = true;
        self.on_since = Some(at);
        self.turned_off = None;
        self.in_use = Some(InUse {
            hash,
            version,
            by,
            at,
        });
    }

    pub fn turn_off(&mut self, by: PersonAt, at: Timestamp) {
        self.on = false;
        self.on_since = None;
        self.turned_off = Some(TurnedOff { by, at });
    }

    /// Keeps a suggestion for the person and gives it its name.
    pub fn add_proposal(&mut self, edits: Vec<Edit>, made_at: Timestamp) -> ProposalId {
        let id = ProposalId(self.next_proposal);
        self.next_proposal = self.next_proposal.saturating_add(1);
        self.proposals.push(StoredProposal { id, edits, made_at });
        id
    }

    /// Takes a waiting suggestion out, whether it was accepted or declined.
    pub fn take_proposal(&mut self, id: ProposalId) -> Option<StoredProposal> {
        let at = self.proposals.iter().position(|kept| kept.id == id)?;
        Some(self.proposals.remove(at))
    }

    /// The note for kept version `version`, when the desk wrote one for the
    /// version kept at that moment.
    pub fn note_for(&self, version: u32, kept_at: Timestamp) -> Option<&VersionNote> {
        self.notes
            .iter()
            .find(|note| note.version == version && note.kept_at == kept_at)
    }

    /// The row this record is saved as.
    pub fn row(&self, id: &WorkflowId) -> Result<RecordRow, String> {
        let record_json = serde_json::to_string(self).map_err(|error| error.to_string())?;
        Ok(RecordRow {
            kind: DESK_RECORD.to_owned(),
            id: id.as_str().to_owned(),
            revision: self.revision,
            sort: id.as_str().to_owned(),
            summary_json: if self.on {
                "{\"on\":true}"
            } else {
                "{\"on\":false}"
            }
            .to_owned(),
            record_json,
        })
    }

    /// Reads a saved record.
    pub fn from_json(json: &str) -> Result<Self, String> {
        serde_json::from_str(json).map_err(|error| error.to_string())
    }
}

/// The text a workflow is saved as: the whole of it, the editor's own places,
/// labels and notes included, set out in lines so it reads as source.
///
/// A workflow near the largest size Sovra reads is saved without the line
/// breaks, because the spacing alone would take it past that size and it
/// could not be read back.
pub fn saved_text(definition: &Definition) -> Result<String, String> {
    let in_lines = serde_json::to_string_pretty(definition).map_err(|error| error.to_string())?;
    if in_lines.len() <= MAX_DEFINITION_BYTES {
        return Ok(in_lines);
    }
    serde_json::to_string(definition).map_err(|error| error.to_string())
}

/// What `after` can do that `before` could not, as the sentences alone. This
/// is what is saved with a version: the sentences, not the checker's own type.
pub fn widened_words(
    before: &Definition,
    after: &Definition,
    catalogue: &ActionCatalogue,
) -> Vec<String> {
    widenings(before, after, catalogue)
        .into_iter()
        .map(|widening| widening.words)
        .collect()
}

// ---------------------------------------------------------------------------
// What a screen reads
// ---------------------------------------------------------------------------

/// A waiting suggestion as a screen shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Proposal {
    pub id: ProposalId,
    pub edits: Vec<Edit>,
    /// What accepting it would let the workflow do that it cannot do now, and
    /// what it would hand to something outside Sovra that it does not now. Shown
    /// first, and by itself.
    pub widens: Vec<Widening>,
    /// The workflow in sentences as it is now.
    pub before: Vec<Sentence>,
    /// The workflow in sentences as it would be.
    pub after: Vec<Sentence>,
    /// The workflow as it would be, for the picture of it.
    pub would_be: Definition,
    pub made_at: Timestamp,
}

/// Works out what a saved suggestion would do to `working` as it is now. A
/// suggestion that no longer fits the workflow is refused, with the reason.
pub fn evaluate_proposal(
    stored: &StoredProposal,
    working: &Definition,
    catalogue: &ActionCatalogue,
    zone: &LocalZone,
) -> Result<Proposal, Refusal> {
    let applied = apply_edits(working, &stored.edits, catalogue)?;
    Ok(Proposal {
        id: stored.id,
        edits: stored.edits.clone(),
        // A workflow that starts by itself goes live with it at once, so other
        // words that leave Sovra are told as well.
        widens: widenings_and_words(working, &applied.definition, catalogue).0,
        before: sentences(working, catalogue, zone),
        after: sentences(&applied.definition, catalogue, zone),
        would_be: applied.definition,
        made_at: stored.made_at,
    })
}

/// One kept version in the list a screen shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VersionRow {
    /// Its place among the kept versions, the oldest being 0. This is what
    /// [`DeskCommand::RestoreVersion`] names.
    pub version: u32,
    pub kept_at: Timestamp,
    /// `None` for these three when the desk has no note for this version.
    pub hash: Option<DefinitionHash>,
    pub proposed_by: Option<Authors>,
    /// The paired phones it was changed from ([`VersionNote::phones`]).
    pub phones: Vec<String>,
    pub why: Option<KeptWhy>,
    pub widened: Vec<String>,
    /// Whether this is the version runs start with now.
    pub in_use: bool,
}

/// Everything a screen shows about one open workflow.
///
/// The board is not here: a screen calls
/// [`board`](crate::workflows::board()) on `definition` itself.
#[expect(
    clippy::struct_excessive_bools,
    reason = "independent facts a screen reads; one enum would mix unrelated states"
)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkflowView {
    pub id: WorkflowId,
    /// The working copy.
    pub definition: Definition,
    /// The group whose words that can hold, when an AI wrote it for one.
    pub from_group: Option<crate::chat_group::FromGroup>,
    pub hash: DefinitionHash,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
    pub report: Report,
    pub sentences: Vec<Sentence>,
    pub card: CanDoCard,
    /// It starts by itself now. A workflow that is run by hand is never on,
    /// and nothing calls it off.
    pub on: bool,
    /// As it is on the screen, a clock starts it. Only such a workflow has a
    /// switch.
    pub starts_by_itself: bool,
    /// The version the person last agreed to. Still there when the workflow
    /// is off, and `None` until it was put to use for the first time.
    pub in_use: Option<InUse>,
    /// What **Run**, the switch and **Make it live** ask about first, when
    /// there is anything in the workflow as it is now that the person has not
    /// agreed to. With it here a screen can ask at once, and send `agreed`.
    pub new_to_agree: Option<NewToAgree>,
    /// It starts by itself, and a change to it waits for **Make it live**
    /// ([`DeskCommand::PutToUse`]), because something in it is new. Until then
    /// the version in use is what starts. A change with nothing new in it goes
    /// live by itself.
    pub waits_to_go_live: bool,
    /// The chat it was built in or last run from.
    pub home_chat: Option<String>,
    /// Where and when it was turned off, while it is off.
    pub turned_off: Option<TurnedOff>,
    /// On, and the working copy is not the version in use. Either it goes live
    /// by itself in a moment ([`Self::goes_live_by_itself`]), or it waits.
    pub changes_not_in_use: bool,
    /// The version last turned on in sentences, when the working copy is
    /// another one, so a screen can show what differs. An error says why that
    /// version cannot be read. Nothing is then known of what differs, and
    /// `widened_since_on` is empty for that reason alone.
    pub in_use_reads: Option<Result<Vec<Sentence>, String>>,
    /// What the working copy can do that the version last turned on could not.
    pub widened_since_on: Vec<Widening>,
    pub proposals: Vec<Proposal>,
    pub can_undo: bool,
    pub can_redo: bool,
    /// Newest first, at most [`VERSIONS_SHOWN`].
    pub versions: Vec<VersionRow>,
    /// How many older versions are kept and not listed.
    pub older_versions: usize,
    /// Why it cannot be turned on as it is. Empty when it can be.
    pub turn_on_blockers: Vec<TurnOnReason>,
    /// What is left to do before it can be used as it is now. `None` when
    /// there is nothing.
    pub next: Option<NextStep>,
    /// It has never been put to use, and Sovra's helper made or changed some
    /// of it.
    pub helper_built: bool,
    /// What a test run would really do that the person has not agreed to, one
    /// sentence each, with every folder in full: look things up in apps, read
    /// files and folders, and give the AI what was read. While there are any, a
    /// screen shows them under [`TEST_RUN_WILL`] and asks before it sends
    /// **Test run** ([`DeskCommand::LetTryRead`]), and one sent all the same is
    /// refused.
    pub ask_before_try: Vec<String>,
    /// The step in which all of such a sentence can be read when it is cut for
    /// its length, by the place of the sentence in the list.
    pub whole_before_try: BTreeMap<usize, StepId>,
    /// The try that counts of the workflow exactly as it is now: when it
    /// ended, whether it worked, and the first problem when it did not. A try
    /// that worked stays here when a later one did not; how each try went is
    /// in the list of runs. `None` when no try of it as it is now has ended.
    pub tried: Option<Tried>,
}

/// What [`view`] is built from.
#[derive(Debug, Clone, Copy)]
pub struct ViewParts<'a> {
    pub definition: &'a Definition,
    pub record: &'a DeskRecord,
    /// The kept versions, oldest first, as they are saved with the workflow.
    pub versions: &'a [ArtifactVersion],
    pub proposals: &'a [Proposal],
    pub can_undo: bool,
    pub can_redo: bool,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
    /// Whether a date the workflow waits for is over depends on it.
    pub now: Timestamp,
}

/// Builds what a screen shows about one workflow.
pub fn view(parts: &ViewParts<'_>, catalogue: &ActionCatalogue, zone: &LocalZone) -> WorkflowView {
    let definition = parts.definition;
    let record = parts.record;
    let hash = definition.hash();
    let mut report = check(definition, catalogue);
    report
        .findings
        .extend(date_findings(definition, parts.now, zone));
    // The version in use, when it is another one than this. One that cannot be
    // read is not compared, and that is said.
    let in_use = record
        .in_use
        .as_ref()
        .filter(|in_use| in_use.hash != hash)
        .map(|_| version_in_use(&definition.id, record, parts.versions));
    let mut widened_since_on = Vec::new();
    let mut in_use_reads = None;
    let agreed = match (&record.in_use, &in_use) {
        (None, _) => Agreed::Never,
        (Some(_), Some(Err(_) | Ok(None))) => Agreed::NotKnown,
        (Some(_), None) => Agreed::ToThis,
        (Some(_), Some(Ok(Some(version)))) => Agreed::To(&version.definition),
    };
    let before_try = record.asks_before_try(definition, agreed, catalogue);
    let new_to_agree = new_to_agree(agreed, definition, record, catalogue);
    match in_use {
        Some(Ok(Some(version))) => {
            widened_since_on = widenings(&version.definition, definition, catalogue);
            in_use_reads = Some(Ok(sentences(&version.definition, catalogue, zone)));
        }
        Some(Err(why)) => in_use_reads = Some(Err(why)),
        Some(Ok(None)) | None => {}
    }
    let versions = parts
        .versions
        .iter()
        .enumerate()
        .rev()
        .take(VERSIONS_SHOWN)
        .filter_map(|(index, kept)| {
            let version = u32::try_from(index).ok()?;
            let note = record.note_for(version, kept.saved_at);
            Some(VersionRow {
                version,
                kept_at: kept.saved_at,
                hash: note.map(|note| note.hash),
                proposed_by: note.map(|note| note.by),
                phones: note.map(|note| note.phones.clone()).unwrap_or_default(),
                why: note.map(|note| note.why),
                widened: note.map(|note| note.widened.clone()).unwrap_or_default(),
                in_use: record.on
                    && record
                        .in_use
                        .as_ref()
                        .is_some_and(|in_use| in_use.version == version),
            })
        })
        .collect();
    let tried = record.tried.clone().filter(|tried| tried.hash == hash);
    let turn_on_blockers = turn_on_blockers(&TurnOnFacts {
        report: &report,
        proposals_waiting: parts.proposals.len(),
        working: hash,
        seen: None,
    });
    let mut seen = WorkflowView {
        id: definition.id.clone(),
        definition: definition.clone(),
        from_group: None,
        hash,
        created_at: parts.created_at,
        updated_at: parts.updated_at,
        sentences: sentences(definition, catalogue, zone),
        card: can_do_card(definition, catalogue, zone),
        report,
        on: record.on,
        starts_by_itself: starts_by_itself(definition),
        in_use: record.in_use.clone(),
        waits_to_go_live: record.on && new_to_agree.is_some(),
        new_to_agree,
        home_chat: record.home_chat.clone(),
        turned_off: record
            .turned_off
            .clone()
            .filter(|_| starts_by_itself(definition)),
        changes_not_in_use: record.on
            && record
                .in_use
                .as_ref()
                .is_some_and(|in_use| in_use.hash != hash),
        in_use_reads,
        widened_since_on,
        proposals: parts.proposals.to_vec(),
        can_undo: parts.can_undo,
        can_redo: parts.can_redo,
        versions,
        older_versions: parts.versions.len().saturating_sub(VERSIONS_SHOWN),
        turn_on_blockers,
        next: None,
        helper_built: record.helper_built(),
        ask_before_try: before_try.sentences,
        whole_before_try: before_try.whole_in,
        tried,
    };
    seen.next = NextStep::of(&seen);
    seen
}

impl WorkflowView {
    /// Whether a person has ever put it to use, which is when its name works
    /// in a chat.
    pub const fn put_to_use(&self) -> bool {
        self.in_use.is_some()
    }

    /// It is on, and what it is now takes the place of the version in use as
    /// soon as nobody changes it any more: nothing in it is new to the person,
    /// and nothing is left to fix.
    pub fn goes_live_by_itself(&self) -> bool {
        self.on
            && self.changes_not_in_use
            && self.new_to_agree.is_none()
            && self.report.errors().next().is_none()
    }

    /// The sentences of [`Self::turn_on_blockers`].
    pub fn turn_on_words(&self) -> Vec<&str> {
        self.turn_on_blockers
            .iter()
            .map(|reason| reason.text.as_str())
            .collect()
    }
}

/// One workflow in the list.
#[expect(
    clippy::struct_excessive_bools,
    reason = "each says one thing a row shows, and any of them can hold beside any other"
)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkflowRow {
    pub id: WorkflowId,
    pub title: String,
    /// The title, with a number after it when another workflow has the same
    /// one ("Morning summary (2)"), the older workflow coming first.
    pub shown_as: String,
    pub on: bool,
    /// The workflow as it is now, which is what **Run** in a list is pressed
    /// on. `None` for one that cannot be opened.
    pub hash: Option<DefinitionHash>,
    /// What starts it, as it is now. `None` for one that cannot be opened.
    pub when: Option<When>,
    /// Whether a person has ever put it to use.
    pub put_to_use: bool,
    /// How many steps it has as it is now, in every list. `None` while its
    /// saved file has not been read, and for one that cannot be.
    pub steps: Option<usize>,
    /// The kinds of its first steps in the order they stand, at most
    /// [`GLANCE_STEPS`], for a small picture of it in a list.
    pub glance: Vec<StepGlance>,
    /// On, and changed since it was turned on.
    pub changes_not_in_use: bool,
    /// A change to it waits for **Make it live**
    /// ([`WorkflowView::waits_to_go_live`]).
    pub waits_to_go_live: bool,
    /// A suggestion of the helper's waits for an answer.
    pub proposal_waiting: bool,
    /// What is left to do before it can be used as it is now. `None` when
    /// there is nothing, and for one that cannot be opened.
    pub next: Option<NextStep>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
    /// Why this workflow cannot be opened, when its saved file cannot be read.
    pub problem: Option<String>,
}

/// How many steps a row in the list shows the kinds of.
pub const GLANCE_STEPS: usize = 6;

/// What kind of step one is, for a picture too small for words.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StepGlance {
    Do(ActionName),
    AskMeFirst,
    If,
    Wait,
    Stop,
}

/// The kinds of the first steps of `definition`.
fn glance(definition: &Definition) -> Vec<StepGlance> {
    definition
        .outline()
        .into_iter()
        .take(GLANCE_STEPS)
        .map(|row| match row.step {
            Step::Do(step) => StepGlance::Do(step.action.clone()),
            Step::AskMeFirst(_) => StepGlance::AskMeFirst,
            Step::If(_) => StepGlance::If,
            Step::Wait(_) => StepGlance::Wait,
            Step::Stop(_) => StepGlance::Stop,
        })
        .collect()
}

impl WorkflowRow {
    /// The row for a workflow as a screen sees it.
    pub fn of(view: &WorkflowView) -> Self {
        Self {
            id: view.id.clone(),
            title: view.definition.title.clone(),
            shown_as: view.definition.title.clone(),
            on: view.on,
            hash: Some(view.hash),
            when: Some(view.definition.when),
            put_to_use: view.put_to_use(),
            steps: Some(view.definition.outline().len()),
            glance: glance(&view.definition),
            changes_not_in_use: view.changes_not_in_use,
            waits_to_go_live: view.waits_to_go_live,
            proposal_waiting: !view.proposals.is_empty(),
            next: view.next,
            created_at: view.created_at,
            updated_at: view.updated_at,
            problem: None,
        }
    }
}

/// Puts rows in the order a list shows them and tells workflows with the same
/// title apart: by title, then the older first, the second and later of a
/// title getting a number.
pub fn order_rows(rows: &mut [WorkflowRow]) {
    rows.sort_by(|a, b| {
        crate::text_search::cmp_ignore_case(&a.title, &b.title)
            .then(a.title.cmp(&b.title))
            .then(a.created_at.cmp(&b.created_at))
            .then(a.id.cmp(&b.id))
    });
    let mut seen: BTreeMap<String, usize> = BTreeMap::new();
    for row in rows {
        let count = seen.entry(row.title.clone()).or_default();
        *count += 1;
        row.shown_as = if *count == 1 {
            row.title.clone()
        } else {
            format!("{} ({count})", row.title)
        };
    }
}

// ---------------------------------------------------------------------------
// Events
// ---------------------------------------------------------------------------

/// How a workflow was changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChangeKind {
    Edited,
    Undone,
    Redone,
    /// The workflow as it is was kept as this version. The working copy is
    /// the same as before.
    VersionKept {
        version: u32,
    },
    /// This kept version is the working copy again.
    Restored {
        version: u32,
    },
}

/// How a waiting suggestion ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Settled {
    /// The person said yes, and the change is made.
    Accepted,
    /// The person said no. Nothing changed.
    Declined,
    /// The workflow changed in a way the suggestion no longer fits, so it was
    /// taken away. Nothing changed.
    NoLongerFits { reason: String },
}

/// What happened at the desk.
///
/// Every event that follows a change carries the whole of what a screen shows
/// about that workflow, saved before the event was sent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeskEvent {
    /// Every workflow.
    Listed {
        workflows: Vec<WorkflowRow>,
    },
    /// The answer to [`DeskCommand::Open`].
    Opened {
        view: Box<WorkflowView>,
    },
    Created {
        request_id: u64,
        by: Proposer,
        view: Box<WorkflowView>,
    },
    /// The working copy changed, or a version was kept.
    Changed {
        view: Box<WorkflowView>,
        change: ChangeKind,
        by: Proposer,
        /// What this change lets the workflow do that it could not do before.
        widened: Vec<Widening>,
    },
    /// Nothing was changed, and this is why.
    Refused {
        id: Option<WorkflowId>,
        request_id: Option<u64>,
        refusal: DeskRefusal,
    },
    /// The helper proposed something that lets the workflow do more. It is
    /// not made: it waits for the person.
    ProposalWaiting {
        view: Box<WorkflowView>,
        proposal: ProposalId,
    },
    ProposalSettled {
        view: Box<WorkflowView>,
        proposal: ProposalId,
        outcome: Settled,
    },
    TurnedOn {
        view: Box<WorkflowView>,
    },
    TurnedOff {
        view: Box<WorkflowView>,
    },
    /// The answer to [`DeskCommand::PutToUse`]: runs start with the workflow
    /// as it is now. It is also sent when a change went live by itself.
    PutToUse {
        view: Box<WorkflowView>,
    },
    /// A try of the workflow as it is now ended, and the desk noted it. The
    /// view says whether it worked ([`WorkflowView::tried`]) and whether the
    /// workflow may now be turned on. It is not sent for a try that changes
    /// nothing here: one of a workflow that has changed since, or one that
    /// did not work after another had.
    Tried {
        view: Box<WorkflowView>,
    },
    /// What a connected app offers, or lets workflows do, changed, and this
    /// workflow was looked at again. Nobody changed the workflow itself: the
    /// view says what holds it up now, if anything.
    CheckedAgain {
        view: Box<WorkflowView>,
    },
    /// The answer to [`DeskCommand::LetTryRead`]: it may be tried now.
    TryAllowed {
        view: Box<WorkflowView>,
    },
    Deleted {
        id: WorkflowId,
    },
    /// The answer to [`DeskCommand::ResolveFolder`]: where the folder really
    /// is, which is what a step is given, or why a workflow cannot use it,
    /// in plain words.
    FolderResolved {
        request_id: u64,
        folder: Result<String, String>,
    },
    /// Something could not be read or saved, or is not there. In plain words;
    /// nothing here is the checker's.
    Failed {
        id: Option<WorkflowId>,
        request_id: Option<u64>,
        kind: DeskFailure,
        message: String,
    },
}

/// What kept the desk from doing something nobody refused. The sentence
/// beside it is what a person reads; this is for whoever has to decide
/// whether asking again can help.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeskFailure {
    /// The desk does not have that workflow, or not any more.
    Gone,
    /// It could not be read or saved, or the desk could not take the request.
    NotDone,
}

// ---------------------------------------------------------------------------
// State
// ---------------------------------------------------------------------------

/// The last thing that was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RefusedNote {
    pub id: Option<WorkflowId>,
    pub request_id: Option<u64>,
    pub refusal: DeskRefusal,
}

/// What the screens read about workflows, folded from [`DeskEvent`]s.
///
/// It holds the list and one open workflow, never file contents.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DeskState {
    /// Whether the list has arrived.
    pub loaded: bool,
    pub workflows: Vec<WorkflowRow>,
    /// The workflow that is open, as it is now.
    pub open: Option<Box<WorkflowView>>,
    /// The last refusal, until the next change that is made.
    pub refusal: Option<RefusedNote>,
    /// The workflow the last [`DeskCommand::CreateDraft`] made, with the
    /// number that request carried.
    pub created: Option<(u64, WorkflowId)>,
    /// The last thing that could not be read or saved, in plain words.
    pub notice: Option<String>,
    /// The folders that were looked up, the newest last: one answer for each
    /// request number, at most [`MAX_FOLDER_ANSWERS`].
    pub folders: Vec<FolderAnswer>,
}

/// How many answers about picked folders a screen keeps.
pub const MAX_FOLDER_ANSWERS: usize = 8;
/// The longest location of a picked folder Sovra looks up.
pub const MAX_PICKED_FOLDER_BYTES: usize = 4_096;

/// Where a picked folder really is, or why a workflow cannot use it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FolderAnswer {
    /// The number the request carried.
    pub request_id: u64,
    /// The real location, which is what a step is given, or the reason in
    /// plain words.
    pub folder: Result<String, String>,
}

impl DeskState {
    /// The answer to the folder request numbered `request_id`, once it has
    /// come.
    pub fn folder(&self, request_id: u64) -> Option<&Result<String, String>> {
        self.folders
            .iter()
            .find(|answer| answer.request_id == request_id)
            .map(|answer| &answer.folder)
    }

    pub fn apply(&mut self, event: &DeskEvent) {
        match event {
            DeskEvent::Listed { workflows } => {
                self.workflows = workflows.iter().take(MAX_WORKFLOWS).cloned().collect();
                order_rows(&mut self.workflows);
                self.loaded = true;
                if let Some(open) = &self.open
                    && !self.workflows.iter().any(|row| row.id == open.id)
                {
                    self.open = None;
                }
            }
            DeskEvent::Opened { view } => {
                self.put(view);
                self.open = Some(view.clone());
            }
            DeskEvent::Created {
                request_id,
                by,
                view,
            } => {
                self.put(view);
                // A draft the helper made joins the list. It is not the
                // answer to anything the person asked, and it does not take
                // the place of what they have open.
                if *by == Proposer::Person && !is_helper_request(*request_id) {
                    self.open = Some(view.clone());
                    self.created = Some((*request_id, view.id.clone()));
                }
                self.made(&view.id);
            }
            DeskEvent::Changed { view, .. }
            | DeskEvent::ProposalSettled { view, .. }
            | DeskEvent::TurnedOn { view }
            | DeskEvent::TurnedOff { view }
            | DeskEvent::PutToUse { view }
            | DeskEvent::TryAllowed { view } => {
                self.put(view);
                self.follow(view);
                self.made(&view.id);
            }
            // A suggestion that waits, a try that ended and an app that
            // changed are news about the workflow, and the refusal before it,
            // if there was one, still stands.
            DeskEvent::ProposalWaiting { view, .. }
            | DeskEvent::Tried { view }
            | DeskEvent::CheckedAgain { view } => {
                self.put(view);
                self.follow(view);
            }
            // What the helper asked for was refused, or could not be carried
            // out: the helper is told. It is not the person's refusal. The
            // desk does not send these when the helper asks from inside
            // Sovra, which is the only way it has; this holds for any other
            // way one might arrive.
            DeskEvent::Refused { refusal, .. } if refusal.by == Proposer::Helper => {}
            DeskEvent::Refused { request_id, .. } | DeskEvent::Failed { request_id, .. }
                if request_id.is_some_and(is_helper_request) => {}
            DeskEvent::Refused {
                id,
                request_id,
                refusal,
            } => {
                self.refusal = Some(RefusedNote {
                    id: id.clone(),
                    request_id: *request_id,
                    refusal: refusal.clone(),
                });
            }
            DeskEvent::Deleted { id } => {
                self.workflows.retain(|row| row.id != *id);
                order_rows(&mut self.workflows);
                if self.open.as_ref().is_some_and(|open| open.id == *id) {
                    self.open = None;
                }
                self.made(id);
            }
            DeskEvent::FolderResolved { request_id, folder } => {
                // The latest answer for a request number is the one kept.
                self.folders
                    .retain(|answer| answer.request_id != *request_id);
                self.folders.push(FolderAnswer {
                    request_id: *request_id,
                    folder: folder.clone(),
                });
                let over = self.folders.len().saturating_sub(MAX_FOLDER_ANSWERS);
                self.folders.drain(..over);
            }
            DeskEvent::Failed { message, .. } => self.notice = Some(message.clone()),
        }
    }

    /// Stops showing the open workflow. Nothing is sent: the desk keeps no
    /// note of what a screen has open.
    pub fn close(&mut self) {
        self.open = None;
    }

    /// The row for `id`.
    pub fn row(&self, id: &WorkflowId) -> Option<&WorkflowRow> {
        self.workflows.iter().find(|row| row.id == *id)
    }

    /// What `view` is called wherever two workflows could be mixed up: the second of a
    /// name has a number, as in the list ([`order_rows`]).
    pub fn called<'a>(&'a self, view: &'a WorkflowView) -> &'a str {
        let title = &view.definition.title;
        self.row(&view.id)
            // A list from before it was renamed has nothing to say.
            .filter(|row| row.title == *title)
            .map_or(title, |row| &row.shown_as)
    }

    /// The last refusal, when it is about the open workflow.
    pub fn open_refusal(&self) -> Option<&DeskRefusal> {
        let open = self.open.as_ref()?;
        self.refusal
            .as_ref()
            .filter(|note| note.id.as_ref() == Some(&open.id))
            .map(|note| &note.refusal)
    }

    fn put(&mut self, view: &WorkflowView) {
        let row = WorkflowRow::of(view);
        match self.workflows.iter().position(|kept| kept.id == row.id) {
            Some(at) => self.workflows[at] = row,
            None if self.workflows.len() < MAX_WORKFLOWS => self.workflows.push(row),
            None => {}
        }
        order_rows(&mut self.workflows);
    }

    /// Keeps the open workflow current, when `view` is of it.
    fn follow(&mut self, view: &WorkflowView) {
        if let Some(open) = &mut self.open
            && open.id == view.id
        {
            **open = view.clone();
        }
    }

    /// Something was done to `id`, so what was refused before no longer
    /// describes it, and the last thing that failed is over.
    fn made(&mut self, id: &WorkflowId) {
        if self
            .refusal
            .as_ref()
            .is_some_and(|note| note.id.as_ref().is_none_or(|refused| refused == id))
        {
            self.refusal = None;
        }
        self.notice = None;
    }
}

// ---------------------------------------------------------------------------
// Asking the desk from inside Sovra
// ---------------------------------------------------------------------------

/// What Sovra's helper is told when it asks the desk for something: the same
/// things the events carry, handed straight back to whoever asked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HelperAnswer {
    Listed {
        workflows: Vec<WorkflowRow>,
    },
    Opened {
        view: Box<WorkflowView>,
    },
    Created {
        view: Box<WorkflowView>,
    },
    /// The change was made.
    Changed {
        view: Box<WorkflowView>,
        widened: Vec<Widening>,
    },
    /// The change would let the workflow do more, so it was not made. It
    /// waits for the person to say yes or no.
    WaitingForPerson {
        view: Box<WorkflowView>,
        proposal: ProposalId,
    },
    /// Nothing was changed, with the reasons and the fix.
    Refused(DeskRefusal),
    /// Something could not be read or saved, or is not there, in plain words.
    Failed {
        kind: DeskFailure,
        message: String,
    },
}

impl HelperAnswer {
    /// The answer an event is, for the one who asked.
    pub fn from_event(event: DeskEvent) -> Self {
        match event {
            DeskEvent::Listed { workflows } => Self::Listed { workflows },
            DeskEvent::Opened { view } => Self::Opened { view },
            DeskEvent::Created { view, .. } => Self::Created { view },
            DeskEvent::Changed { view, widened, .. } => Self::Changed { view, widened },
            DeskEvent::ProposalWaiting { view, proposal } => {
                Self::WaitingForPerson { view, proposal }
            }
            DeskEvent::Refused { refusal, .. } => Self::Refused(refusal),
            DeskEvent::Failed { kind, message, .. } => Self::Failed { kind, message },
            // None of these follows from anything a helper may ask.
            DeskEvent::ProposalSettled { .. }
            | DeskEvent::TurnedOn { .. }
            | DeskEvent::TurnedOff { .. }
            | DeskEvent::PutToUse { .. }
            | DeskEvent::Tried { .. }
            | DeskEvent::CheckedAgain { .. }
            | DeskEvent::TryAllowed { .. }
            | DeskEvent::Deleted { .. }
            | DeskEvent::FolderResolved { .. } => Self::Failed {
                kind: DeskFailure::NotDone,
                message: "Sovra's helper cannot ask for that.".to_owned(),
            },
        }
    }
}

// ---------------------------------------------------------------------------
// The version in use
// ---------------------------------------------------------------------------

/// The version of a workflow that runs start with, read back and checked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InUseVersion {
    pub in_use: InUse,
    pub definition: Definition,
}

/// Where a workflow stands for whoever wants to run it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkflowStanding {
    pub id: WorkflowId,
    /// What the list calls it, for a sentence about this workflow: the working copy's
    /// title, and a number when it is not the first of that name ([`order_rows`]).
    pub title: String,
    pub on: bool,
    /// Since when it starts by itself, while it is on.
    pub on_since: Option<Timestamp>,
    /// Where it was turned off, while it is off.
    pub turned_off: Option<TurnedOff>,
    /// The version a person last agreed to. `None` when there never was one.
    pub in_use: Option<InUseVersion>,
    /// The chat it was built in or last run from.
    pub home_chat: Option<String>,
}

impl WorkflowStanding {
    /// What starts it by the clock, and since when, for a workflow that is on
    /// and starts at a set time.
    pub fn set_time(&self) -> Option<SetTime> {
        let version = self.in_use.as_ref().filter(|_| self.on)?;
        match version.definition.when {
            When::ByHand => None,
            When::AtATime { cadence } => Some(SetTime {
                start: cadence,
                since: self.on_since.unwrap_or(version.in_use.at),
            }),
        }
    }
}

/// The version of `id` that is in use: the kept version the record names,
/// read back and compared with the hash that was turned on. `Ok(None)` when
/// the workflow was never turned on.
///
/// A kept version that is missing, cannot be read or is not the one that was
/// turned on is an error in plain words. It is never answered with the
/// working copy: what runs is what the person turned on, or nothing.
pub fn version_in_use(
    id: &WorkflowId,
    record: &DeskRecord,
    versions: &[ArtifactVersion],
) -> Result<Option<InUseVersion>, String> {
    let Some(in_use) = &record.in_use else {
        return Ok(None);
    };
    let not_found = || {
        "The version of this workflow you last used can no longer be found, so Sovra will not \
         run it. Open it and press Run to use it as it is now."
            .to_owned()
    };
    let kept = usize::try_from(in_use.version)
        .ok()
        .and_then(|index| versions.get(index))
        .ok_or_else(not_found)?;
    let definition = Definition::from_json(&kept.content).map_err(|_| {
        "The version of this workflow you last used cannot be read, so Sovra will not run it. \
         Open it and press Run to use it as it is now."
            .to_owned()
    })?;
    if definition.id != *id || definition.hash() != in_use.hash {
        return Err(
            "The version of this workflow that is kept is not the one you last used, so Sovra \
             will not run it. Open it and press Run to use it as it is now."
                .to_owned(),
        );
    }
    Ok(Some(InUseVersion {
        in_use: in_use.clone(),
        definition,
    }))
}

/// The kept version of `id` with this hash, the newest first. A run keeps to
/// the version it started with, which may be older than the one in use now.
pub fn version_with_hash(
    id: &WorkflowId,
    versions: &[ArtifactVersion],
    hash: DefinitionHash,
) -> Option<Definition> {
    versions.iter().rev().find_map(|kept| {
        Definition::from_json(&kept.content)
            .ok()
            .filter(|definition| definition.id == *id && definition.hash() == hash)
    })
}

#[cfg(test)]
mod attack_tests;
#[cfg(test)]
mod example_tests;
#[cfg(test)]
mod tests;
