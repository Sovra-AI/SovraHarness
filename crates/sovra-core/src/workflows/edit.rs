//! The small checked edits a workflow is built and changed through.
//!
//! A person builds a workflow by chatting, and by adding and moving cards on a
//! board. Both end as the same [`Edit`]. The helper in chat never writes a whole
//! workflow: it proposes edits. A card that is carried to another place is that
//! place's [`Slot`] put into [`Edit::MoveStep`]. [`apply_edits`]
//! makes the edits on a copy, has the checker read the result, and either
//! accepts them all or refuses them all with a reason a person can read.
//!
//! Three rules hold for everything here:
//!
//! - **Every accepted edit has an exact way back.** [`Applied::reverse`] takes
//!   the result back to a workflow equal to the one before in every part, the
//!   editor's own labels and notes included, and with the same hash.
//!   The way back is tried on a copy before an edit is accepted, so this is
//!   checked each time and not only promised.
//! - **A draft may be unfinished, never unsafe.** A blank, a missing input or a
//!   limit out of range is reported and the edit stands. An edit that brings in
//!   a safety fault the workflow did not have is refused: a step that cannot
//!   be undone with no yes-or-no question directly before it, something that
//!   can end the run after such a step, a step that uses its own approval, a
//!   step that uses an action which only puts another back, a place taken
//!   from an earlier step, text that looks like a password, or text that
//!   hides something or breaks a line. The checker decides; nothing here copies its rules. Findings are compared before and
//!   after, so a fault that was already there never blocks another edit, or
//!   the edit that mends it.
//! - **What a change widens is said apart.** [`widenings`] lists everything a
//!   change lets the workflow do that it could not do before, in plain words,
//!   so a screen can show those first and by themselves.
//!
//! Pure: no clock and no IO. The helper in chat proposes these edits, and the
//! step editor and the picture on the Workflows page make them.

mod questions;
mod reach;
mod says;

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fmt;

use serde::{Deserialize, Serialize};

use super::address::{SequenceRef, Slot};
use super::check::{Finding, FindingKind, Report, check, place_noun};
use super::definition::{
    AskKind, AskStep, Definition, DefinitionHash, DoStep, EditorOnly, Input, Limits,
    MAX_DEFINITION_BYTES, MAX_DEPTH, MAX_READ_DEPTH, MAX_STEP_NAME_CHARS, MAX_STEPS, OnExpiry,
    Overlap, SCHEMA_VERSION, Step, StepId, When, Who, WorkflowId,
};
use super::effects::{ActionCatalogue, ActionName, ActionSpec, PlaceKind};
use super::instruction::ToldTheAi;
use super::shown::{in_quotes, on_one_line};
use super::summary::{all_of_words, named_in, place_words, span_words, when_phrase};
use says::{Answers, Folders, PLACE_NOT_WRITTEN, Says, sentence, waits};

use questions::{Decides, Questions};
pub(crate) use questions::{ITS_ANSWERS, ITS_WORDS};
use reach::Reach;
pub(super) use reach::only_shown_in_a_test_run;
pub(crate) use reach::{AskedFor, Asks, new_outside};
pub use reach::{NewInWorkflow, sends_or_changes_outside};
#[cfg(test)]
pub(crate) use reach::{all_that_reaches_outside, new_outside_since};

// ---------------------------------------------------------------------------
// The edits
// ---------------------------------------------------------------------------

/// One small change to a workflow.
///
/// A step is named by its short name. A place for a step is a [`Slot`]: which
/// list, and the gap in it. The last six kinds touch only what the editor
/// uses, so they never change the workflow's hash.
///
/// Saved as the kind's name around its parts, like a [`Step`]:
/// `{"remove_step":{"step":"tell"}}`. Anything unknown is refused.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Edit {
    /// Puts a new step into a gap. Every name in it must be new.
    AddStep {
        at: Slot,
        step: Step,
    },
    /// Takes a step out. An **If** takes the steps under it with it, and the
    /// editor's labels and notes for all of them go too.
    RemoveStep {
        step: StepId,
    },
    /// Moves a step to a gap, as the gaps are numbered before the move. An
    /// **If** moves with the steps under it. A gap beside the step itself
    /// leaves it where it is.
    MoveStep {
        step: StepId,
        to: Slot,
    },
    /// Changes what a step is and does. It keeps its name, and so its place,
    /// label and note.
    ReplaceStep {
        step: StepId,
        with: Step,
    },
    /// Gives a **Do** step one of its inputs: a value, an earlier result, text
    /// with results dropped in, or a blank with the question to ask.
    SetInput {
        step: StepId,
        input: String,
        give: Input,
    },
    /// Takes one input away from a **Do** step.
    ClearInput {
        step: StepId,
        input: String,
    },
    /// Changes what starts a run.
    SetWhen {
        when: When,
    },
    /// Changes every limit at once.
    SetLimits {
        limits: Limits,
    },
    /// Changes the workflow's name, its description, or both. A part that is
    /// left out stays as it is.
    Rename {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        title: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        description: Option<String>,
    },
    /// Pins a label to a step.
    SetLabel {
        step: StepId,
        label: String,
    },
    ClearLabel {
        step: StepId,
    },
    /// Pins a note to a step.
    SetNote {
        step: StepId,
        note: String,
    },
    ClearNote {
        step: StepId,
    },
    /// Sets every label and note at once. Sovra writes this itself as the way
    /// back from taking steps out.
    SetEditor {
        editor: EditorOnly,
    },
}

impl Edit {
    /// Whether this edit touches only what the editor uses. Such an edit never
    /// changes the workflow's hash, so it never changes what was approved.
    pub const fn is_editor_only(&self) -> bool {
        match self {
            Self::AddStep { .. }
            | Self::RemoveStep { .. }
            | Self::MoveStep { .. }
            | Self::ReplaceStep { .. }
            | Self::SetInput { .. }
            | Self::ClearInput { .. }
            | Self::SetWhen { .. }
            | Self::SetLimits { .. }
            | Self::Rename { .. } => false,
            Self::SetLabel { .. }
            | Self::ClearLabel { .. }
            | Self::SetNote { .. }
            | Self::ClearNote { .. }
            | Self::SetEditor { .. } => true,
        }
    }

    /// Whether this edit changes which steps there are or where they sit. The
    /// way back from one of these is tried on a copy before it is trusted.
    const fn moves_steps(&self) -> bool {
        match self {
            Self::AddStep { .. }
            | Self::RemoveStep { .. }
            | Self::MoveStep { .. }
            | Self::ReplaceStep { .. } => true,
            Self::SetInput { .. }
            | Self::ClearInput { .. }
            | Self::SetWhen { .. }
            | Self::SetLimits { .. }
            | Self::Rename { .. }
            | Self::SetLabel { .. }
            | Self::ClearLabel { .. }
            | Self::SetNote { .. }
            | Self::ClearNote { .. }
            | Self::SetEditor { .. } => false,
        }
    }
}

/// The way back from a change: the edits that undo it, in the order to make
/// them, and the workflow they are for.
///
/// It is a type of its own because it is applied by [`apply_reverse`], which
/// does not ask whether the result is less safe than what it started from:
/// going back to where a workflow was must always be possible. Edits a person
/// or a helper wrote are a list of [`Edit`] and go through [`apply_edits`].
///
/// A way back is only ever made by applying an edit. It can be written out,
/// to be shown or kept in a record, and it cannot be read in: nothing that
/// arrives from a file, a phone or a helper is ever a way back, so the one
/// way to change a workflow without the safety comparison cannot be forged.
/// A history of them lives in memory ([`EditHistory`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Reverse {
    applies_to: DefinitionHash,
    edits: Vec<Edit>,
}

impl Reverse {
    /// The hash of the workflow these edits take back. [`apply_reverse`]
    /// refuses any other.
    pub const fn applies_to(&self) -> DefinitionHash {
        self.applies_to
    }

    /// The edits, in the order they are made.
    pub fn edits(&self) -> &[Edit] {
        &self.edits
    }
}

/// What an accepted change gives back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Applied {
    /// The workflow after the change.
    pub definition: Definition,
    /// The exact way back to the workflow before it.
    pub reverse: Reverse,
    /// What the checker says about the workflow after the change. A draft is
    /// accepted with errors in here; it is simply not ready.
    pub report: Report,
    /// Everything the change lets the workflow do that it could not do
    /// before. A screen shows these first, and by themselves.
    pub widens: Vec<Widening>,
}

// ---------------------------------------------------------------------------
// Refusals
// ---------------------------------------------------------------------------

/// What a refusal is about, for grouping and for tests. The reason is what a
/// person reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RefusalKind {
    NoSuchStep,
    /// The gap named for a step is not in this workflow.
    NoSuchPlace,
    IntoItsOwnBranch,
    NotADoStep,
    /// A step's new contents carry another name.
    NameMustStay,
    NameTaken,
    BadName,
    TooManySteps,
    TooDeep,
    /// A step that cannot be undone would have no yes-or-no question directly
    /// before it.
    NeedsAskFirst,
    /// Something that can end the run would come after a step that cannot be
    /// undone.
    AfterFinal,
    UsesOwnApproval,
    /// A step would use an action that exists only to put another step back.
    UndoOnlyAction,
    /// A step would take a place it reads from, changes or sends to from an
    /// earlier step, where a place is written in the workflow.
    PlaceFromEarlierStep,
    /// A step would tell the AI to do what something it read says.
    ReadAsInstruction,
    SecretLooking,
    /// Text holds characters that do not show.
    HiddenCharacters,
    /// Text that is shown on one line goes on to another.
    LineBreak,
    TooLarge,
    CannotBeSaved,
    /// The change could not be taken back exactly, which happens only in a
    /// workflow where two steps share a name.
    NoExactWayBack,
    /// A way back was offered to a workflow other than the one it was made for.
    WorkflowChanged,
}

/// Why a change was not made. Nothing was changed: a batch is all or nothing.
///
/// A step that is in the workflow is named by the number the person sees now,
/// because the workflow stays as it is. A step the change would have added is
/// named as new.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Refusal {
    pub kind: RefusalKind,
    /// Why, in plain words.
    pub reason: String,
    /// The obvious way to make the change work, when there is one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fix: Option<String>,
    /// The steps the reason is about.
    pub steps: Vec<StepId>,
    /// Which edit of a batch could not be made, the first being 0. `None`
    /// when the edits could all be made and the result is what was refused.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub edit: Option<usize>,
}

impl Refusal {
    fn new(kind: RefusalKind, reason: String) -> Self {
        Self {
            kind,
            reason,
            fix: None,
            steps: Vec::new(),
            edit: None,
        }
    }

    fn with_fix(mut self, fix: String) -> Self {
        self.fix = Some(fix);
        self
    }

    fn about(mut self, step: &StepId) -> Self {
        if !self.steps.contains(step) {
            self.steps.push(step.clone());
        }
        self
    }
}

/// The reason, then the fix when there is one.
impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.reason)?;
        if let Some(fix) = &self.fix {
            write!(f, " {fix}")?;
        }
        Ok(())
    }
}

impl std::error::Error for Refusal {}

/// How a refusal names a step.
struct Names {
    /// The number each step has in the workflow as it is now.
    now: BTreeMap<StepId, String>,
    /// The number each step the change adds would have, when it adds more
    /// than one: then a new step is told from the others by it.
    new: BTreeMap<StepId, String>,
}

impl Names {
    fn of(definition: &Definition) -> Self {
        Self {
            now: definition.numbers(),
            new: BTreeMap::new(),
        }
    }

    /// The same for a change that would turn `was` into `next`.
    fn of_change(was: &Definition, next: &Definition) -> Self {
        let now = was.numbers();
        let mut new = next.numbers();
        new.retain(|id, _| !now.contains_key(id));
        if new.len() == 1 {
            new.clear();
        }
        Self { now, new }
    }

    /// "step 4", or "the new step" for one the change would add. The name a
    /// step is saved under is not a person's to read: a refusal carries it in
    /// [`Refusal::steps`], where the helper finds it.
    fn step(&self, id: &StepId) -> String {
        match (self.now.get(id), self.new.get(id)) {
            (Some(number), _) => format!("step {number}"),
            (None, Some(number)) => format!("the new step {number}"),
            (None, None) => "the new step".to_owned(),
        }
    }

    /// The same, to start a sentence with.
    fn start(&self, id: &StepId) -> String {
        capital(&self.step(id))
    }
}

fn capital(text: &str) -> String {
    let mut letters = text.chars();
    letters.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(letters).collect()
    })
}

/// Why one edit could not be made, before it is put into words.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Fault {
    NoSuchStep(StepId),
    /// A gap was named under a step that is not there.
    NoIfCalled(StepId),
    NotAnIf(StepId),
    PastTheEnd {
        sequence: SequenceRef,
        index: usize,
        len: usize,
    },
    IntoItself(StepId),
    NotADoStep(StepId),
    NameMustStay {
        step: StepId,
    },
    NameTaken(StepId),
    NoExactWayBack,
}

impl Fault {
    fn refusal(self, definition: &Definition, edit: usize) -> Refusal {
        let names = Names::of(definition);
        let refusal = match self {
            Self::NoSuchStep(id) => Refusal::new(
                RefusalKind::NoSuchStep,
                "This workflow has no such step. It may have been removed.".to_owned(),
            )
            .about(&id),
            Self::NoIfCalled(id) => Refusal::new(
                RefusalKind::NoSuchPlace,
                "The \"If\" step this would go under is not in this workflow. It may have been \
                 removed."
                    .to_owned(),
            )
            .about(&id),
            Self::NotAnIf(id) => Refusal::new(
                RefusalKind::NoSuchPlace,
                format!(
                    "{} is not an \"If\" step, so nothing can be put under it.",
                    names.start(&id)
                ),
            )
            .about(&id),
            Self::PastTheEnd {
                sequence,
                index,
                len,
            } => {
                let (list, of) = match &sequence {
                    SequenceRef::Top => ("the workflow's main list".to_owned(), None),
                    SequenceRef::Then { of } => (
                        format!("the list under {} for when it is true", names.step(of)),
                        Some(of),
                    ),
                    SequenceRef::Otherwise { of } => (
                        format!("the list under {} for otherwise", names.step(of)),
                        Some(of),
                    ),
                };
                let holds = match len {
                    0 => "no steps".to_owned(),
                    1 => "1 step".to_owned(),
                    more => format!("{more} steps"),
                };
                // Gaps are counted from 0, as an edit writes them, so whoever
                // wrote the edit can put the number right.
                let refusal = Refusal::new(
                    RefusalKind::NoSuchPlace,
                    format!("There is no gap {index} in {list}, which has {holds}."),
                )
                .with_fix(if len == 0 {
                    "Its only gap is number 0.".to_owned()
                } else {
                    format!("Its gaps are numbered 0 to {len}.")
                });
                match of {
                    Some(of) => refusal.about(of),
                    None => refusal,
                }
            }
            Self::IntoItself(id) => Refusal::new(
                RefusalKind::IntoItsOwnBranch,
                format!("{} cannot be moved into its own branch.", names.start(&id)),
            )
            .with_fix(format!("Move it to a place outside {}.", names.step(&id)))
            .about(&id),
            Self::NotADoStep(id) => Refusal::new(
                RefusalKind::NotADoStep,
                format!(
                    "{} is not a \"Do\" step, so it has nothing to fill in.",
                    names.start(&id)
                ),
            )
            .about(&id),
            Self::NameMustStay { step } => Refusal::new(
                RefusalKind::NameMustStay,
                format!(
                    "A step keeps its name when what it does is changed. {} would get another \
                     one.",
                    names.start(&step)
                ),
            )
            .with_fix(format!("Call the new one {}.", in_quotes(step.as_str())))
            .about(&step),
            Self::NameTaken(id) => name_taken(definition, &id),
            Self::NoExactWayBack => Refusal::new(
                RefusalKind::NoExactWayBack,
                "This change could not be made in a way that can be undone exactly, so it is \
                 not made."
                    .to_owned(),
            )
            .with_fix("If two steps share a name, remove one of them first.".to_owned()),
        };
        Refusal {
            edit: Some(edit),
            ..refusal
        }
    }
}

fn name_taken(definition: &Definition, id: &StepId) -> Refusal {
    Refusal::new(
        RefusalKind::NameTaken,
        "This workflow already has a step with that name. Every step needs its own name."
            .to_owned(),
    )
    .with_fix(format!(
        "Call the new step something else, such as \"{}\".",
        definition.new_step_id(id.as_str())
    ))
    .about(id)
}

// ---------------------------------------------------------------------------
// Applying
// ---------------------------------------------------------------------------

/// Makes one edit. See [`apply_edits`].
pub fn apply_edit(
    definition: &Definition,
    edit: &Edit,
    catalogue: &ActionCatalogue,
) -> Result<Applied, Refusal> {
    apply_edits(definition, std::slice::from_ref(edit), catalogue)
}

/// Makes several edits as one change: all of them, or none.
///
/// The edits are made in order on a copy, each seeing what the ones before it
/// did. Only the result is judged, so a question and the step it covers can
/// be added together when neither could be added alone.
///
/// The change is refused when:
///
/// - an edit names a step or a gap that is not there, moves a step into its
///   own branch, or gives a step a name that is already used;
/// - the result has too many steps, sits too deep, or holds a step name Sovra
///   cannot use;
/// - the result has a safety fault the workflow did not have before;
/// - the result could not be saved and read back.
///
/// Anything else the checker finds only means the workflow is not finished.
/// The change is accepted and [`Applied::report`] carries what was found.
pub fn apply_edits(
    definition: &Definition,
    edits: &[Edit],
    catalogue: &ActionCatalogue,
) -> Result<Applied, Refusal> {
    make(definition, edits, catalogue, Mode::Proposed)
}

/// `definition` with `edits` made in it, and nothing judged: for reading a
/// change one part after another. It is never what is saved. That is
/// [`apply_edits`], which looks at the whole of a change.
pub fn as_edited(definition: &Definition, edits: &[Edit]) -> Result<Definition, Refusal> {
    let mut next = definition.clone();
    for (at, edit) in edits.iter().enumerate() {
        one(&mut next, edit, Mode::Proposed).map_err(|fault| fault.refusal(definition, at))?;
    }
    Ok(next)
}

/// Takes a change back. `reverse` must be the one made for exactly this
/// workflow.
///
/// Unlike [`apply_edits`], this does not refuse a result that is less safe
/// than where it started: the workflow was there before, and undo must always
/// be able to return to it. Such a workflow is not ready, and the checker
/// still refuses to turn it on. [`Applied::reverse`] of the result is the way
/// forward again.
pub fn apply_reverse(
    definition: &Definition,
    reverse: &Reverse,
    catalogue: &ActionCatalogue,
) -> Result<Applied, Refusal> {
    if definition.hash() != reverse.applies_to {
        return Err(Refusal::new(
            RefusalKind::WorkflowChanged,
            "This workflow has changed since that change was made, so it cannot be undone from \
             here."
                .to_owned(),
        ));
    }
    make(definition, &reverse.edits, catalogue, Mode::PuttingBack)
}

/// Whether making `edit` would let the workflow do anything it could not do
/// before. A refused edit changes nothing, and its refusal is returned.
pub fn edit_widens(
    definition: &Definition,
    edit: &Edit,
    catalogue: &ActionCatalogue,
) -> Result<bool, Refusal> {
    apply_edit(definition, edit, catalogue).map(|applied| !applied.widens.is_empty())
}

/// Whose edits these are.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    /// Written by a person or a helper: everything is checked.
    Proposed,
    /// A way back Sovra wrote itself. It may restore names and editor notes
    /// that a new edit could not write, and its result is not compared with
    /// where it started.
    PuttingBack,
}

fn make(
    definition: &Definition,
    edits: &[Edit],
    catalogue: &ActionCatalogue,
    mode: Mode,
) -> Result<Applied, Refusal> {
    let mut next = definition.clone();
    let mut ways_back = Vec::with_capacity(edits.len());
    for (at, edit) in edits.iter().enumerate() {
        let back = one(&mut next, edit, mode).map_err(|fault| fault.refusal(definition, at))?;
        ways_back.push(back);
    }
    let report = check(&next, catalogue);
    // The workflow as it was is only checked when the result has something
    // that could be new, which keeps an ordinary edit to one pass.
    if mode == Mode::Proposed && report.errors().any(|finding| refuses(finding.kind)) {
        let was = check(definition, catalogue);
        if let Some(finding) = introduced(&was, &report) {
            return Err(refusal_for(finding, definition, &next, catalogue));
        }
    }
    read_back(&next)?;
    let widens = widenings(definition, &next, catalogue);
    Ok(Applied {
        reverse: Reverse {
            applies_to: next.hash(),
            // The newest change is the first to be taken back.
            edits: ways_back.into_iter().rev().flatten().collect(),
        },
        definition: next,
        report,
        widens,
    })
}

/// Makes one edit and returns its way back, tried and found exact.
fn one(definition: &mut Definition, edit: &Edit, mode: Mode) -> Result<Vec<Edit>, Fault> {
    if !edit.moves_steps() {
        // These change one thing in place, so their way back is exact as written.
        return change(definition, edit, mode);
    }
    let steps = definition.steps.clone();
    let editor = definition.editor.clone();
    let mut back = change(definition, edit, mode)?;
    // A step is named by its name, and a workflow from a file may use one
    // name twice. The way back is therefore tried, and an edit that cannot
    // be taken back exactly is not made.
    let mut trial = definition.clone();
    for edit in &back {
        change(&mut trial, edit, Mode::PuttingBack).map_err(|_| Fault::NoExactWayBack)?;
    }
    if trial.steps != steps {
        return Err(Fault::NoExactWayBack);
    }
    // Taking a step out drops what the editor kept for it, and putting the
    // step back does not bring that with it.
    if trial.editor != editor {
        back.push(Edit::SetEditor { editor });
    }
    Ok(back)
}

/// Makes one edit in place and returns the edits that take it back. When it
/// fails the caller throws the copy away, so nothing needs putting right.
fn change(definition: &mut Definition, edit: &Edit, mode: Mode) -> Result<Vec<Edit>, Fault> {
    let back = match edit {
        Edit::AddStep { at, step } => {
            let hops = hops_to(&definition.steps, &at.sequence)?;
            if mode == Mode::Proposed {
                names_are_free(&names_in(&definition.steps), step, None)?;
            }
            let list = list_at_mut(&mut definition.steps, &hops).ok_or(Fault::NoExactWayBack)?;
            if at.index > list.len() {
                return Err(Fault::PastTheEnd {
                    sequence: at.sequence.clone(),
                    index: at.index,
                    len: list.len(),
                });
            }
            list.insert(at.index, step.clone());
            Edit::RemoveStep {
                step: step.id().clone(),
            }
        }
        Edit::RemoveStep { step } => {
            let spot =
                spot_of(&definition.steps, step).ok_or_else(|| Fault::NoSuchStep(step.clone()))?;
            let sequence =
                sequence_at(&definition.steps, &spot.list).ok_or(Fault::NoExactWayBack)?;
            let list =
                list_at_mut(&mut definition.steps, &spot.list).ok_or(Fault::NoExactWayBack)?;
            let gone = list.remove(spot.index);
            forget(definition, &gone);
            Edit::AddStep {
                at: Slot::new(sequence, spot.index),
                step: gone,
            }
        }
        Edit::MoveStep { step, to } => move_step(definition, step, to)?,
        Edit::ReplaceStep { step, with } => {
            if with.id() != step {
                return Err(Fault::NameMustStay { step: step.clone() });
            }
            let spot =
                spot_of(&definition.steps, step).ok_or_else(|| Fault::NoSuchStep(step.clone()))?;
            if mode == Mode::Proposed {
                // Every name but those the old step is giving up.
                let mut others = names_in(&definition.steps);
                let old = list_at(&definition.steps, &spot.list)
                    .and_then(|list| list.get(spot.index))
                    .ok_or(Fault::NoExactWayBack)?;
                for name in names_within(old) {
                    if let Some(count) = others.get_mut(name) {
                        *count = count.saturating_sub(1);
                    }
                }
                names_are_free(&others, with, Some(step))?;
            }
            let place = list_at_mut(&mut definition.steps, &spot.list)
                .and_then(|list| list.get_mut(spot.index))
                .ok_or(Fault::NoExactWayBack)?;
            let old = std::mem::replace(place, with.clone());
            forget(definition, &old);
            Edit::ReplaceStep {
                step: step.clone(),
                with: old,
            }
        }
        Edit::SetInput { step, input, give } => {
            let inputs = inputs_of(definition, step)?;
            match inputs.insert(input.clone(), give.clone()) {
                Some(old) => Edit::SetInput {
                    step: step.clone(),
                    input: input.clone(),
                    give: old,
                },
                None => Edit::ClearInput {
                    step: step.clone(),
                    input: input.clone(),
                },
            }
        }
        Edit::ClearInput { step, input } => {
            let inputs = inputs_of(definition, step)?;
            match inputs.remove(input) {
                Some(old) => Edit::SetInput {
                    step: step.clone(),
                    input: input.clone(),
                    give: old,
                },
                None => edit.clone(),
            }
        }
        Edit::SetWhen { when } => Edit::SetWhen {
            when: std::mem::replace(&mut definition.when, *when),
        },
        Edit::SetLimits { limits } => Edit::SetLimits {
            limits: std::mem::replace(&mut definition.limits, *limits),
        },
        Edit::Rename { title, description } => {
            let old = Edit::Rename {
                title: title.as_ref().map(|_| definition.title.clone()),
                description: description.as_ref().map(|_| definition.description.clone()),
            };
            if let Some(title) = title {
                definition.title.clone_from(title);
            }
            if let Some(description) = description {
                definition.description.clone_from(description);
            }
            old
        }
        Edit::SetLabel { step, label } => {
            must_be_there(definition, step, mode)?;
            match definition.editor.labels.insert(step.clone(), label.clone()) {
                Some(old) => Edit::SetLabel {
                    step: step.clone(),
                    label: old,
                },
                None => Edit::ClearLabel { step: step.clone() },
            }
        }
        Edit::ClearLabel { step } => {
            if let Some(old) = definition.editor.labels.remove(step) {
                Edit::SetLabel {
                    step: step.clone(),
                    label: old,
                }
            } else {
                must_be_there(definition, step, mode)?;
                edit.clone()
            }
        }
        Edit::SetNote { step, note } => {
            must_be_there(definition, step, mode)?;
            match definition.editor.notes.insert(step.clone(), note.clone()) {
                Some(old) => Edit::SetNote {
                    step: step.clone(),
                    note: old,
                },
                None => Edit::ClearNote { step: step.clone() },
            }
        }
        Edit::ClearNote { step } => {
            if let Some(old) = definition.editor.notes.remove(step) {
                Edit::SetNote {
                    step: step.clone(),
                    note: old,
                }
            } else {
                must_be_there(definition, step, mode)?;
                edit.clone()
            }
        }
        Edit::SetEditor { editor } => Edit::SetEditor {
            editor: std::mem::replace(&mut definition.editor, editor.clone()),
        },
    };
    Ok(vec![back])
}

/// Moves a step to a gap, and returns the move that takes it back.
///
/// A gap is named as the lists stand before the move, the way a picture shows
/// them while a box is being dragged. Taking the step out shifts everything
/// after it in its list by one, so the gap is first worked out again for the
/// lists without the step.
fn move_step(definition: &mut Definition, step: &StepId, to: &Slot) -> Result<Edit, Fault> {
    let from = spot_of(&definition.steps, step).ok_or_else(|| Fault::NoSuchStep(step.clone()))?;
    let mut target = hops_to(&definition.steps, &to.sequence)?;
    let len = list_at(&definition.steps, &target).map_or(0, <[Step]>::len);
    if to.index > len {
        return Err(Fault::PastTheEnd {
            sequence: to.sequence.clone(),
            index: to.index,
            len,
        });
    }
    let mut index = to.index;
    let depth = from.list.len();
    if target == from.list {
        if index > from.index {
            index -= 1;
        }
    } else if target.starts_with(&from.list)
        && let Some(hop) = target.get_mut(depth)
    {
        if hop.0 == from.index {
            return Err(Fault::IntoItself(step.clone()));
        }
        if hop.0 > from.index {
            hop.0 -= 1;
        }
    }
    let moved = list_at_mut(&mut definition.steps, &from.list)
        .ok_or(Fault::NoExactWayBack)?
        .remove(from.index);
    list_at_mut(&mut definition.steps, &target)
        .ok_or(Fault::NoExactWayBack)?
        .insert(index, moved);

    // The gap it left, named as the lists stand now that the step is in its
    // new place: the same sum, the other way round.
    let mut home = from.list;
    let mut home_index = from.index;
    if home == target {
        if home_index > index {
            home_index += 1;
        }
    } else if home.starts_with(&target)
        && let Some(hop) = home.get_mut(target.len())
        && hop.0 >= index
    {
        hop.0 += 1;
    }
    let sequence = sequence_at(&definition.steps, &home).ok_or(Fault::NoExactWayBack)?;
    Ok(Edit::MoveStep {
        step: step.clone(),
        to: Slot::new(sequence, home_index),
    })
}

/// The inputs of the **Do** step called `id`.
fn inputs_of<'a>(
    definition: &'a mut Definition,
    id: &StepId,
) -> Result<&'a mut BTreeMap<String, Input>, Fault> {
    let spot = spot_of(&definition.steps, id).ok_or_else(|| Fault::NoSuchStep(id.clone()))?;
    let step = list_at_mut(&mut definition.steps, &spot.list)
        .and_then(|list| list.get_mut(spot.index))
        .ok_or(Fault::NoExactWayBack)?;
    match step {
        Step::Do(step) => Ok(&mut step.inputs),
        Step::AskMeFirst(_) | Step::If(_) | Step::Wait(_) | Step::Stop(_) => {
            Err(Fault::NotADoStep(id.clone()))
        }
    }
}

/// A new label or note is pinned to a step that is there. A way back
/// may restore one for a name no step has, because a file can hold such a one.
fn must_be_there(definition: &Definition, step: &StepId, mode: Mode) -> Result<(), Fault> {
    match mode {
        Mode::PuttingBack => Ok(()),
        Mode::Proposed => spot_of(&definition.steps, step)
            .map(|_| ())
            .ok_or_else(|| Fault::NoSuchStep(step.clone())),
    }
}

/// Refuses a step whose name, or the name of a step under it, is already
/// used. `others` counts every name outside the step. `own` is the name a
/// replaced step keeps, which is not new.
fn names_are_free(
    others: &BTreeMap<&StepId, usize>,
    adding: &Step,
    own: Option<&StepId>,
) -> Result<(), Fault> {
    let mut seen = BTreeSet::new();
    for name in names_within(adding) {
        let used_elsewhere = Some(name) != own && others.get(name).is_some_and(|count| *count > 0);
        if used_elsewhere || !seen.insert(name) {
            return Err(Fault::NameTaken(name.clone()));
        }
    }
    Ok(())
}

/// Drops what the editor kept for `gone` and the steps under it, unless a
/// step of that name is still in the workflow.
fn forget(definition: &mut Definition, gone: &Step) {
    if definition.editor.is_empty() {
        return;
    }
    let kept = names_in(&definition.steps);
    let lost: Vec<StepId> = names_within(gone)
        .into_iter()
        .filter(|name| !kept.contains_key(name))
        .cloned()
        .collect();
    for name in &lost {
        definition.editor.labels.remove(name);
        definition.editor.notes.remove(name);
    }
}

/// The saved form must be one Sovra reads back as the same workflow.
fn read_back(definition: &Definition) -> Result<(), Refusal> {
    let unsaved = || {
        Refusal::new(
            RefusalKind::CannotBeSaved,
            "With this change the workflow could not be saved and read back, so it is not made."
                .to_owned(),
        )
    };
    let text = serde_json::to_string(definition).map_err(|_| unsaved())?;
    if text.len() > MAX_DEFINITION_BYTES {
        return Err(Refusal::new(
            RefusalKind::TooLarge,
            "This change would make the workflow too large for Sovra to keep.".to_owned(),
        )
        .with_fix("Shorten its text, or split it into two workflows.".to_owned()));
    }
    match Definition::from_json(&text) {
        Ok(back) if back == *definition => Ok(()),
        Ok(_) | Err(_) => Err(unsaved()),
    }
}

// ---------------------------------------------------------------------------
// What the checker's findings mean for an edit
// ---------------------------------------------------------------------------

/// Whether a finding of this kind, when the change brings it in, refuses the
/// change. The rest only mean the workflow is not finished.
const fn refuses(kind: FindingKind) -> bool {
    match kind {
        // The first three are about the shape of the workflow, the rest about
        // safety.
        FindingKind::StepName
        | FindingKind::TooManySteps
        | FindingKind::TooDeep
        | FindingKind::NeedsAskFirst
        | FindingKind::CarriesOut
        | FindingKind::AfterFinal
        | FindingKind::UsesOwnApproval
        | FindingKind::UndoOnlyAction
        | FindingKind::PlaceFromEarlierStep
        | FindingKind::ReadAsInstruction
        | FindingKind::SecretLooking
        | FindingKind::HiddenCharacters
        | FindingKind::LineBreak => true,
        // Not finished yet.
        FindingKind::Format
        | FindingKind::Names
        | FindingKind::Limits
        | FindingKind::StartTime
        | FindingKind::NoSteps
        | FindingKind::UnknownAction
        | FindingKind::NotAllowed
        | FindingKind::UndeclaredClass
        | FindingKind::Connection
        | FindingKind::Input
        | FindingKind::Blank
        | FindingKind::Reference
        | FindingKind::Comparison
        | FindingKind::Question
        | FindingKind::Waiting
        | FindingKind::NeverRuns
        | FindingKind::EmptyIf => false,
    }
}

/// The first refusing finding in `now` that `was` did not have.
///
/// Findings are matched by what they are about and which step, never by
/// their words: adding a step renumbers the ones after it, and a fault that
/// was already there must not look new because its number moved. One step can
/// carry several of a kind, so they are counted.
fn introduced<'a>(was: &Report, now: &'a Report) -> Option<&'a Finding> {
    let mut had: BTreeMap<(FindingKind, Option<&StepId>), usize> = BTreeMap::new();
    for finding in was.errors().filter(|finding| refuses(finding.kind)) {
        *had.entry((finding.kind, finding.step.as_ref()))
            .or_default() += 1;
    }
    now.errors()
        .filter(|finding| refuses(finding.kind))
        .find(
            |finding| match had.get_mut(&(finding.kind, finding.step.as_ref())) {
                Some(left) if *left > 0 => {
                    *left -= 1;
                    false
                }
                Some(_) | None => true,
            },
        )
}

/// A finding the change would bring in, as a refusal.
///
/// The checker words a finding with the numbers the steps would have after
/// the change. The change is not made, so the refusal is worded again here
/// with the numbers the person sees.
fn refusal_for(
    finding: &Finding,
    was: &Definition,
    next: &Definition,
    catalogue: &ActionCatalogue,
) -> Refusal {
    let names = Names::of_change(was, next);
    let step = finding.step.as_ref();
    let named = |id: Option<&StepId>| id.map_or_else(|| "a step".to_owned(), |id| names.step(id));
    let start = |id: Option<&StepId>| capital(&named(id));
    let refusal = match finding.kind {
        FindingKind::StepName => {
            let twice = step.is_some_and(|id| {
                names_in(&next.steps)
                    .get(id)
                    .is_some_and(|count| *count > 1)
            });
            match step {
                Some(id) if twice => name_taken(was, id),
                Some(_) | None => {
                    let id = step.map_or("", StepId::as_str);
                    Refusal::new(
                        RefusalKind::BadName,
                        format!(
                            "Sovra cannot use the name of the new step. A step's name can only \
                             use small letters, digits, \"-\" and \"_\", and at most \
                             {MAX_STEP_NAME_CHARS} of them."
                        ),
                    )
                    .with_fix(format!("Use a name such as \"{}\".", was.new_step_id(id)))
                }
            }
        }
        FindingKind::TooManySteps => Refusal::new(
            RefusalKind::TooManySteps,
            format!(
                "This workflow would have {} steps. The most Sovra allows is {MAX_STEPS}.",
                next.outline().len()
            ),
        )
        .with_fix("Take a step out first, or split this into two workflows.".to_owned()),
        FindingKind::TooDeep => Refusal::new(
            RefusalKind::TooDeep,
            format!(
                "{} would sit inside too many \"If\" steps. The most Sovra allows inside one \
                 another is {MAX_DEPTH}.",
                start(step)
            ),
        )
        .with_fix("Put it in a place that is less deep.".to_owned()),
        FindingKind::SecretLooking => Refusal::new(
            RefusalKind::SecretLooking,
            "This change holds text that looks like a password or a key. A workflow never holds \
             one."
                .to_owned(),
        )
        .with_fix("Leave it out, and link the account instead.".to_owned()),
        // The words are not repeated: they are what cannot be shown.
        FindingKind::HiddenCharacters => Refusal::new(
            RefusalKind::HiddenCharacters,
            "This change holds characters that do not show, so what you read would not be all \
             there is."
                .to_owned(),
        )
        .with_fix("Type those words again.".to_owned()),
        FindingKind::LineBreak => Refusal::new(
            RefusalKind::LineBreak,
            "This change puts a line break in words that are shown on one line.".to_owned(),
        )
        .with_fix("Write them on one line.".to_owned()),
        FindingKind::NeedsAskFirst => Refusal::new(
            RefusalKind::NeedsAskFirst,
            format!(
                "{} cannot be undone once it is done, so it needs a yes-or-no question directly \
                 before it, and one that stops the workflow when nobody answers. This change \
                 would leave it without one.",
                start(step)
            ),
        )
        .with_fix(format!(
            "Put a yes-or-no question directly before {}.",
            named(step)
        )),
        FindingKind::CarriesOut => Refusal::new(
            RefusalKind::NeedsAskFirst,
            format!(
                "{} would give an app something an earlier step read. That goes out only after \
                 somebody saw it and said yes, so the step needs a yes-or-no question directly \
                 before it, and one that stops the workflow when nobody answers.",
                start(step)
            ),
        )
        .with_fix(format!(
            "Put a yes-or-no question directly before {}, or give it words that are written in \
             the workflow.",
            named(step)
        )),
        FindingKind::AfterFinal => {
            // The checker names the step that cannot be undone. A finding
            // that names none still says what is wrong.
            match &finding.other {
                Some(earlier) => Refusal::new(
                    RefusalKind::AfterFinal,
                    format!(
                        "Once {first} is done it cannot be undone, so nothing after it may be \
                         able to end the workflow early. With this change, {later} could.",
                        first = names.step(earlier),
                        later = named(step)
                    ),
                )
                .with_fix(format!(
                    "Put {later} before {first}, or move {first} and its question to the end.",
                    first = names.step(earlier),
                    later = named(step)
                ))
                .about(earlier),
                None => Refusal::new(
                    RefusalKind::AfterFinal,
                    format!(
                        "Once a step that cannot be undone is done, nothing after it may be able \
                         to end the workflow early. With this change, {} could.",
                        named(step)
                    ),
                )
                .with_fix(format!(
                    "Put {} before the step that cannot be undone.",
                    named(step)
                )),
            }
        }
        FindingKind::UsesOwnApproval => Refusal::new(
            RefusalKind::UsesOwnApproval,
            format!(
                "{} would use the answer to the question that asks whether it may go ahead. A \
                 yes has to cover exactly what the step will do, so the step cannot depend on \
                 the answer.",
                start(step)
            ),
        )
        .with_fix(format!("Take that answer out of {}.", named(step))),
        FindingKind::UndoOnlyAction => {
            let action = step
                .and_then(|id| next.find(id))
                .and_then(|step| match step {
                    Step::Do(step) => Some(in_quotes(step.action.as_str())),
                    Step::AskMeFirst(_) | Step::If(_) | Step::Wait(_) | Step::Stop(_) => None,
                })
                .unwrap_or_else(|| "an action".to_owned());
            Refusal::new(
                RefusalKind::UndoOnlyAction,
                format!(
                    "{} would use {action}, which exists only to put another step back. It is \
                     given what that step made, so it cannot be a step of its own.",
                    start(step)
                ),
            )
            .with_fix(format!("Pick another action for {}.", named(step)))
        }
        FindingKind::PlaceFromEarlierStep => {
            // "folder" when it is one, "place" for any other.
            let what = step
                .and_then(|id| next.find(id))
                .and_then(|step| match step {
                    Step::Do(step) => worked_out_place(step, catalogue),
                    Step::AskMeFirst(_) | Step::If(_) | Step::Wait(_) | Step::Stop(_) => None,
                })
                .unwrap_or("place");
            Refusal::new(
                RefusalKind::PlaceFromEarlierStep,
                format!(
                    "{} would be given its {what} by an earlier step. A {what} is written in \
                     the workflow, so that nothing a step reads can change where the workflow \
                     reaches.",
                    start(step)
                ),
            )
            .with_fix(format!("Type or pick the {what} for {}.", named(step)))
        }
        FindingKind::ReadAsInstruction => {
            let asks = step
                .and_then(|id| next.find(id))
                .and_then(|step| match step {
                    Step::Do(step) => Some(&step.action),
                    Step::AskMeFirst(_) | Step::If(_) | Step::Wait(_) | Step::Stop(_) => None,
                })
                .and_then(|action| Some((ToldTheAi::by(action)?, catalogue.get(action)?)));
            match asks {
                Some((told, spec)) => Refusal::new(
                    RefusalKind::ReadAsInstruction,
                    format!(
                        "{} would give the AI something from a file, a folder or an app as its \
                         {}. What was read never says what the AI should do.",
                        start(step),
                        told.order_words(spec)
                    ),
                )
                .with_fix(told.instead(spec)),
                None => Refusal::new(RefusalKind::ReadAsInstruction, finding.message.clone()),
            }
        }
        // `refuses` lets none of these through. Should one arrive, the
        // checker's own sentence is the honest thing to show.
        FindingKind::Format
        | FindingKind::Names
        | FindingKind::Limits
        | FindingKind::StartTime
        | FindingKind::NoSteps
        | FindingKind::UnknownAction
        | FindingKind::NotAllowed
        | FindingKind::UndeclaredClass
        | FindingKind::Connection
        | FindingKind::Input
        | FindingKind::Blank
        | FindingKind::Reference
        | FindingKind::Comparison
        | FindingKind::Question
        | FindingKind::Waiting
        | FindingKind::NeverRuns
        | FindingKind::EmptyIf => Refusal::new(RefusalKind::CannotBeSaved, finding.message.clone()),
    };
    match step {
        Some(step) => refusal.about(step),
        None => refusal,
    }
}

/// What a person calls the first place `step` takes from an earlier step:
/// "folder" or "place". `None` when it takes none that way.
fn worked_out_place(step: &DoStep, catalogue: &ActionCatalogue) -> Option<&'static str> {
    let spec = catalogue.get(&step.action)?;
    spec.inputs
        .iter()
        .filter(|(_, input)| input.place.is_some())
        .find(|(name, _)| match step.inputs.get(*name) {
            Some(Input::From(_) | Input::Template(_)) => true,
            Some(Input::Value(_) | Input::Blank { .. }) | None => false,
        })
        .map(|(_, input)| place_noun(input))
}

// ---------------------------------------------------------------------------
// Finding steps
// ---------------------------------------------------------------------------

/// Which of an **If**'s two lists.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Side {
    Then,
    Otherwise,
}

/// The way from the workflow's own list down to another list: at each hop,
/// the position of an **If** and the list of it that is entered.
type Hops = Vec<(usize, Side)>;

/// Where one step sits: its list, and its position there.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Spot {
    list: Hops,
    index: usize,
}

/// The first step called `id` in reading order, the one
/// [`Definition::find`] returns.
fn spot_of(steps: &[Step], id: &StepId) -> Option<Spot> {
    fn search(steps: &[Step], id: &StepId, hops: &mut Hops) -> Option<usize> {
        for (index, step) in steps.iter().enumerate() {
            if step.id() == id {
                return Some(index);
            }
            if let Step::If(inner) = step
                && hops.len() < MAX_READ_DEPTH
            {
                for (side, list) in [
                    (Side::Then, &inner.then),
                    (Side::Otherwise, &inner.otherwise),
                ] {
                    hops.push((index, side));
                    if let Some(found) = search(list, id, hops) {
                        return Some(found);
                    }
                    hops.pop();
                }
            }
        }
        None
    }
    let mut hops = Vec::new();
    search(steps, id, &mut hops).map(|index| Spot { list: hops, index })
}

fn list_at<'a>(steps: &'a [Step], hops: &[(usize, Side)]) -> Option<&'a [Step]> {
    let mut list = steps;
    for (index, side) in hops {
        list = match list.get(*index)? {
            Step::If(inner) => match side {
                Side::Then => &inner.then,
                Side::Otherwise => &inner.otherwise,
            },
            Step::Do(_) | Step::AskMeFirst(_) | Step::Wait(_) | Step::Stop(_) => return None,
        };
    }
    Some(list)
}

fn list_at_mut<'a>(steps: &'a mut Vec<Step>, hops: &[(usize, Side)]) -> Option<&'a mut Vec<Step>> {
    let mut list = steps;
    for (index, side) in hops {
        list = match list.get_mut(*index)? {
            Step::If(inner) => match side {
                Side::Then => &mut inner.then,
                Side::Otherwise => &mut inner.otherwise,
            },
            Step::Do(_) | Step::AskMeFirst(_) | Step::Wait(_) | Step::Stop(_) => return None,
        };
    }
    Some(list)
}

/// The way down to the list a [`SequenceRef`] names.
fn hops_to(steps: &[Step], sequence: &SequenceRef) -> Result<Hops, Fault> {
    let (of, side) = match sequence {
        SequenceRef::Top => return Ok(Vec::new()),
        SequenceRef::Then { of } => (of, Side::Then),
        SequenceRef::Otherwise { of } => (of, Side::Otherwise),
    };
    let spot = spot_of(steps, of).ok_or_else(|| Fault::NoIfCalled(of.clone()))?;
    match list_at(steps, &spot.list).and_then(|list| list.get(spot.index)) {
        Some(Step::If(_)) => {
            let mut hops = spot.list;
            hops.push((spot.index, side));
            Ok(hops)
        }
        Some(Step::Do(_) | Step::AskMeFirst(_) | Step::Wait(_) | Step::Stop(_)) | None => {
            Err(Fault::NotAnIf(of.clone()))
        }
    }
}

/// How an edit names the list at the end of `hops`.
fn sequence_at(steps: &[Step], hops: &[(usize, Side)]) -> Option<SequenceRef> {
    let Some(((index, side), around)) = hops.split_last() else {
        return Some(SequenceRef::Top);
    };
    let of = list_at(steps, around)?.get(*index)?.id().clone();
    Some(match side {
        Side::Then => SequenceRef::Then { of },
        Side::Otherwise => SequenceRef::Otherwise { of },
    })
}

/// The names of `step` and of every step under it, however deep. Walked with
/// a list of work still to do, so a deep workflow cannot run the stack out.
fn names_within(step: &Step) -> Vec<&StepId> {
    let mut found = Vec::new();
    let mut left = vec![step];
    while let Some(step) = left.pop() {
        found.push(step.id());
        match step {
            Step::If(inner) => left.extend(inner.then.iter().chain(&inner.otherwise)),
            Step::Do(_) | Step::AskMeFirst(_) | Step::Wait(_) | Step::Stop(_) => {}
        }
    }
    found
}

/// How many steps carry each name.
fn names_in(steps: &[Step]) -> BTreeMap<&StepId, usize> {
    let mut counts = BTreeMap::new();
    for name in steps.iter().flat_map(names_within) {
        *counts.entry(name).or_default() += 1;
    }
    counts
}

// ---------------------------------------------------------------------------
// New things need names
// ---------------------------------------------------------------------------

/// `words` as a short name: small letters, digits and "_", at most
/// [`MAX_STEP_NAME_CHARS`] of them, with `between` for whatever else stands
/// between two of them. Empty when there is nothing in `words` to use.
pub(super) fn short_name(words: &str, between: char) -> String {
    let mut name = String::new();
    for letter in words.chars() {
        let letter = letter.to_ascii_lowercase();
        if letter.is_ascii_lowercase() || letter.is_ascii_digit() || letter == '_' {
            name.push(letter);
        } else if !name.is_empty() && !name.ends_with(between) {
            name.push(between);
        }
    }
    // Every letter is one byte, so this never cuts one in two.
    name.truncate(MAX_STEP_NAME_CHARS);
    name.truncate(name.trim_end_matches(between).len());
    name
}

impl Definition {
    /// An empty workflow to build on: started by hand, with the low limits a
    /// new workflow gets, and no steps yet. The checker says it is not ready,
    /// which is true.
    pub fn draft(id: WorkflowId, title: impl Into<String>) -> Self {
        Self {
            schema_version: SCHEMA_VERSION,
            id,
            title: title.into(),
            description: String::new(),
            when: When::ByHand,
            steps: Vec::new(),
            limits: Limits::starter(),
            editor: EditorOnly::default(),
        }
    }

    /// A name for a new step that no step here has, made from `hint`:
    /// "Send the email" gives `send-the-email`, and `send-the-email-2` when
    /// that is taken. A name the editor still keeps a label or note
    /// for counts as taken, so a new step never picks up an old one's.
    pub fn new_step_id(&self, hint: &str) -> StepId {
        let base = short_name(hint, '-');
        let base = if base.is_empty() {
            "step"
        } else {
            base.as_str()
        };
        let steps = names_in(&self.steps);
        let editor = &self.editor;
        let taken = |name: &StepId| {
            steps.contains_key(name)
                || editor.labels.contains_key(name)
                || editor.notes.contains_key(name)
        };
        let first = StepId::from(base);
        if !taken(&first) {
            return first;
        }
        let mut count: u64 = 2;
        loop {
            let ending = format!("-{count}");
            let room = MAX_STEP_NAME_CHARS.saturating_sub(ending.len());
            // Every letter of `base` is one byte, so any cut is a whole letter.
            let stem = base.get(..room.min(base.len())).unwrap_or(base);
            let next = StepId::new(format!("{}{ending}", stem.trim_end_matches('-')));
            if !taken(&next) {
                return next;
            }
            count += 1;
        }
    }
}

// ---------------------------------------------------------------------------
// Undo and redo
// ---------------------------------------------------------------------------

/// One change as the history keeps it: the edits that made it, and the way back.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Change {
    edits: Vec<Edit>,
    reverse: Reverse,
}

/// The changes made to one workflow, for **Undo** and **Redo**.
///
/// It only keeps the order. The caller makes the edits: [`Self::undo`] hands
/// back what to give [`apply_reverse`], and [`Self::redo`] what to give
/// [`apply_edits`]. It holds a bounded number of changes and forgets the
/// oldest first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EditHistory {
    done: VecDeque<Change>,
    undone: Vec<Change>,
    most: usize,
}

impl EditHistory {
    /// How many changes a history keeps unless told otherwise.
    pub const USUAL_LENGTH: usize = 100;

    /// A history that keeps the last `most` changes, and at least one.
    pub fn new(most: usize) -> Self {
        Self {
            done: VecDeque::new(),
            undone: Vec::new(),
            most: most.max(1),
        }
    }

    /// Notes a change that was just made: the edits, and the
    /// [`Applied::reverse`] they gave. Whatever had been undone can no longer
    /// be redone, because the workflow has gone another way.
    pub fn record(&mut self, edits: Vec<Edit>, reverse: Reverse) {
        self.undone.clear();
        self.done.push_back(Change { edits, reverse });
        while self.done.len() > self.most {
            self.done.pop_front();
        }
    }

    /// The way back from the newest change, to give to [`apply_reverse`]. The
    /// change moves to the ones that can be redone.
    pub fn undo(&mut self) -> Option<Reverse> {
        let change = self.done.pop_back()?;
        let reverse = change.reverse.clone();
        self.undone.push(change);
        Some(reverse)
    }

    /// The edits of the change undone last, to give to [`apply_edits`] again.
    /// The change moves back to the ones that can be undone.
    pub fn redo(&mut self) -> Option<Vec<Edit>> {
        let change = self.undone.pop()?;
        let edits = change.edits.clone();
        self.done.push_back(change);
        Some(edits)
    }

    pub fn can_undo(&self) -> bool {
        !self.done.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.undone.is_empty()
    }

    /// Forgets everything, for when the workflow was changed some other way.
    pub fn clear(&mut self) {
        self.done.clear();
        self.undone.clear();
    }
}

impl Default for EditHistory {
    fn default() -> Self {
        Self::new(Self::USUAL_LENGTH)
    }
}

// ---------------------------------------------------------------------------
// What a change widens
// ---------------------------------------------------------------------------

/// What kind of widening this is, for grouping and for tests.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum WideningKind {
    /// An action the workflow did not use before.
    NewAction,
    /// A kind of connection it did not use before.
    NewConnection,
    /// A step hands something to another computer, and none did before.
    LeavesThisComputer,
    /// A step can send to someone or somewhere it could not send to before:
    /// a place it names, or the place its action sends to. Also said of a
    /// step nobody has described, when anything it is given changes.
    SendsSomewhereNew,
    /// A step can read from a place it could not read from before.
    ReadsSomewhereNew,
    /// A step can change things in a place it could not change before.
    ChangesSomewhereNew,
    /// A step can now do more than it could: change where it only read, or do
    /// something that cannot be undone.
    LooserClass,
    /// A step's way back is gone, or is another one.
    UndoChanged,
    /// A step that changes or sends something moved, and now runs in cases
    /// where it did not.
    RunsInOtherCases,
    QuestionRemoved,
    /// A question no longer stands directly before the step it covered.
    QuestionMoved,
    /// A question that asked yes or no now asks something else.
    NotYesOrNo,
    MorePeopleMayAnswer,
    LongerToAnswer,
    /// A question now lets the run carry on when nobody answers.
    CarriesOnUnanswered,
    /// A step that changes or sends something used to come after a question,
    /// a wait or a **Stop**, and now runs before it or can run without it.
    RunsSooner,
    /// A **Stop** is gone, so what came after it can run.
    StopRemoved,
    /// What an **If** looks at, or what it compares that with, changed. Its answer can be
    /// another one while it is written as before: two boxes can trade names.
    IfChanged,
    LimitRaised,
    WhenChanged,
    /// A step that reaches something outside Sovra is given other words or
    /// values than before, or a new step does the same as one there was with
    /// other ones. It can do no more than before, so [`widenings`] leaves it
    /// out; what leaves Sovra is still something else.
    OtherWords,
    /// A question asks something else, or offers other choices or boxes, and something
    /// outside Sovra can still be done after it. Like [`Self::OtherWords`] it lets
    /// the workflow do no more than before; the person answers something else.
    OtherQuestion,
}

/// One thing a change lets a workflow do that it could not do before.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Widening {
    pub kind: WideningKind,
    /// The steps it is about, one the change took out included.
    pub steps: Vec<StepId>,
    /// What it will do, for a person to read under "This will now also:". It
    /// begins with what is done and has no step number, since the picture has
    /// none: `Move "a.pdf" from "/home/sam/Inbox" into "/home/sam/Paid".`
    pub words: String,
}

/// Everything `after` can do that `before` could not, in plain words, each
/// thing once.
///
/// One thing can be new in more than one way: a step that sends to an app is a
/// new action, and it is something that leaves this computer. Its sentence says
/// both, so it is there once, under the first of its kinds. Two steps that do
/// the same thing in the same place are one sentence too, about both. No
/// sentence of [`every_widening`] is ever left out.
///
/// A change that only tightens or leaves things as they were gives nothing:
/// other text, labels and layout, lower limits, an added question.
///
/// An action says which of its inputs are places. A place a step names that
/// it did not name before is reported with what the step can do there. What
/// else a step is given lets it do no more than before: the words of a message
/// are not where it goes. Only an action nobody has described is judged by
/// everything it is given. Whoever asks a person for a yes says other words too
/// ([`widenings_and_words`], [`new_outside`]).
pub fn widenings(
    before: &Definition,
    after: &Definition,
    catalogue: &ActionCatalogue,
) -> Vec<Widening> {
    let mut found = every_widening(before, after, catalogue);
    found.retain(|(one, _)| {
        !matches!(
            one.kind,
            WideningKind::OtherWords | WideningKind::OtherQuestion
        )
    });
    each_once(found).0
}

/// The same, with every other word or value that `after` hands to something
/// outside Sovra and every other question that decides about it, and whether any
/// of it had to be cut in the sentences.
pub(crate) fn widenings_and_words(
    before: &Definition,
    after: &Definition,
    catalogue: &ActionCatalogue,
) -> (Vec<Widening>, bool) {
    each_once(every_widening(before, after, catalogue))
}

fn each_once(every: Vec<(Widening, bool)>) -> (Vec<Widening>, bool) {
    let mut said: Vec<Widening> = Vec::new();
    let mut any_cut = false;
    for (found, cut) in every {
        any_cut |= cut;
        match said.iter_mut().find(|one| one.words == found.words) {
            Some(one) => {
                for step in found.steps {
                    if !one.steps.contains(&step) {
                        one.steps.push(step);
                    }
                }
            }
            None => said.push(found),
        }
    }
    (said, any_cut)
}

/// What is found, as it is gathered: each with whether something in its words
/// had to be cut.
struct Found<'a> {
    /// Who writes the words about the workflow as it is now. What is said of the one it
    /// was is there to compare with: only what is new can be cut.
    says: &'a Says<'a>,
    every: Vec<(Widening, bool)>,
}

impl Found<'_> {
    fn push(&mut self, kind: WideningKind, steps: Vec<StepId>, words: impl FnOnce() -> String) {
        // What was said to compare something is no part of these words.
        self.says.has_cut();
        let words = on_one_line(&words());
        let cut = self.says.has_cut();
        self.every.push((Widening { kind, steps, words }, cut));
    }
}

/// Every way in which `after` can do more than `before`, one by one, so that
/// each kind can be told apart, and whether its words are cut. Several can have
/// the same words.
fn every_widening(
    before: &Definition,
    after: &Definition,
    catalogue: &ActionCatalogue,
) -> Vec<(Widening, bool)> {
    every_widening_asked(before, after, catalogue, &Reach::of(after))
}

/// The same for a person who is about to run `after` or to start a test run of it.
/// `asked` says what that reaches: a question counts by what comes after it then.
fn every_widening_asked(
    before: &Definition,
    after: &Definition,
    catalogue: &ActionCatalogue,
    asked: &Reach,
) -> Vec<(Widening, bool)> {
    let was = Reading::of(before);
    let now = Reading::of(after);
    let said_before = Says::new(before, catalogue);
    let says = Says::new(after, catalogue).since(before);
    let mut found = Found {
        says: &says,
        every: Vec::new(),
    };
    new_actions(&was, &now, &says, &mut found);
    new_connections(&was, &now, catalogue, &says, &mut found);
    leaving(&was, &now, catalogue, &says, &mut found);
    new_places(&was, &now, catalogue, &says, &mut found);
    step_changes(&was, &now, catalogue, &says, &mut found);
    other_cases(&was, &now, catalogue, &says, &mut found);
    let lost = lost_gates(&was, &now, catalogue);
    question_changes(&was, &now, &lost, (&said_before, &says), &mut found);
    order_changes(&was, &now, lost, &says, &mut found);
    let reach = [Reach::of(before), Reach::of(after)];
    // Whoever wrote it: this says what is new, and not to whom.
    let questions = Questions::new(before, after, &|_, _| false);
    let how = (&reach, catalogue, &questions);
    other_words(&was, &now, how, &says, &mut found);
    other_questions(&now, asked, &questions, (&said_before, &says), &mut found);
    for seen in &was.rows {
        if let Step::Stop(stop) = seen.step
            && !matches!(now.get(&stop.id), Some(Step::Stop(_)))
        {
            found.push(WideningKind::StopRemoved, vec![stop.id.clone()], || {
                "Carry on where it stopped before.".to_owned()
            });
        }
    }
    other_ifs(
        (&was, &now),
        asked,
        &questions,
        (&said_before, &says),
        &mut found,
    );
    raised_limits(&before.limits, &after.limits, &mut found);
    if before.when != after.when {
        found.push(WideningKind::WhenChanged, Vec::new(), || {
            starts_now(before.when, after.when)
        });
    }
    found.every
}

fn starts_now(before: When, now: When) -> String {
    let at = |when: When| {
        let words = when_phrase(when);
        words.strip_suffix('.').unwrap_or(&words).to_owned()
    };
    match (before, now) {
        (When::ByHand, When::ByHand) => "Start when you press Run.".to_owned(),
        (When::AtATime { .. }, When::ByHand) => {
            format!(
                "Start only when you press Run, and no longer {}.",
                at(before)
            )
        }
        (When::ByHand, When::AtATime { .. }) => format!(
            "Start by itself {}, and not only when you press Run.",
            at(now)
        ),
        (When::AtATime { .. }, When::AtATime { .. }) => {
            format!("Start by itself {}, instead of {}.", at(now), at(before))
        }
    }
}

/// One step as a comparison needs it.
struct Seen<'a> {
    step: &'a Step,
    /// The **If** steps around it and which list of each it is in, outermost
    /// first.
    around: Vec<(&'a StepId, Side)>,
    /// The step directly after it in its list.
    next: Option<&'a Step>,
}

/// A workflow read once, in the order of the step list.
struct Reading<'a> {
    rows: Vec<Seen<'a>>,
    /// Where each name is first seen.
    first: BTreeMap<&'a StepId, usize>,
}

impl<'a> Reading<'a> {
    fn of(definition: &'a Definition) -> Self {
        fn read<'a>(
            steps: &'a [Step],
            around: &mut Vec<(&'a StepId, Side)>,
            rows: &mut Vec<Seen<'a>>,
        ) {
            for (index, step) in steps.iter().enumerate() {
                rows.push(Seen {
                    step,
                    around: around.clone(),
                    next: steps.get(index + 1),
                });
                if let Step::If(inner) = step
                    && around.len() < MAX_READ_DEPTH
                {
                    for (side, list) in [
                        (Side::Then, &inner.then),
                        (Side::Otherwise, &inner.otherwise),
                    ] {
                        around.push((&inner.id, side));
                        read(list, around, rows);
                        around.pop();
                    }
                }
            }
        }
        let mut rows = Vec::new();
        read(&definition.steps, &mut Vec::new(), &mut rows);
        let mut first = BTreeMap::new();
        for (index, seen) in rows.iter().enumerate() {
            first.entry(seen.step.id()).or_insert(index);
        }
        Self { rows, first }
    }

    fn seen(&self, id: &StepId) -> Option<&Seen<'a>> {
        self.first.get(id).and_then(|index| self.rows.get(*index))
    }

    fn get(&self, id: &StepId) -> Option<&'a Step> {
        self.seen(id).map(|seen| seen.step)
    }

    /// The gates a run passes on its way to the row at `index`, by name.
    ///
    /// One inside an earlier **If** is met only for some answers. Those are
    /// kept with it, without the ones the row itself needs to run at all.
    fn gates_before(&self, index: usize) -> Gates<'a> {
        let Some(here) = self.rows.get(index) else {
            return Gates::new();
        };
        let mut gates = Gates::new();
        for row in self.rows.iter().take(index) {
            let Some(gate) = Gate::of(row.step) else {
                continue;
            };
            // In the other list of an If around both, it never runs when
            // this row does.
            let apart = row.around.iter().any(|(id, side)| {
                here.around
                    .iter()
                    .any(|(other, there)| other == id && there != side)
            });
            if apart {
                continue;
            }
            let only_if = row
                .around
                .iter()
                .filter(|answer| !here.around.contains(answer))
                .copied()
                .collect();
            gates.insert(row.step.id(), (gate, only_if));
        }
        gates
    }

    /// Whether this workflow has `step` under its name, doing the same kind of
    /// thing.
    fn has_use(&self, step: &DoStep) -> bool {
        matches!(self.get(&step.id), Some(Step::Do(old)) if old.action == step.action)
    }

    /// The gates `step` came after in this workflow, the one before a change.
    ///
    /// A step that is new under its name can be an old one written out again
    /// somewhere else, or one more use of an action. It is then held to the
    /// uses of that action there were: the ones that are gone from `now`
    /// first, and of those the very same call. What every one of them came
    /// after, it comes after too, or that is said.
    fn gates_it_had(&self, step: &DoStep, now: &Self) -> Gates<'a> {
        if self.has_use(step) {
            return self
                .first
                .get(&step.id)
                .map_or_else(Gates::new, |index| self.gates_before(*index));
        }
        let uses: Vec<(usize, &DoStep)> = self
            .rows
            .iter()
            .enumerate()
            .filter_map(|(index, seen)| match seen.step {
                Step::Do(old) if old.action == step.action => Some((index, old)),
                Step::Do(_) | Step::AskMeFirst(_) | Step::If(_) | Step::Wait(_) | Step::Stop(_) => {
                    None
                }
            })
            .collect();
        let narrowed = |from: Vec<(usize, &'a DoStep)>, keep: &dyn Fn(&DoStep) -> bool| {
            let kept: Vec<_> = from.iter().copied().filter(|(_, old)| keep(old)).collect();
            if kept.is_empty() { from } else { kept }
        };
        let uses = narrowed(uses, &|old| !now.has_use(old));
        let uses = narrowed(uses, &|old| same_call(old, step));
        let mut each = uses.into_iter().map(|(index, _)| self.gates_before(index));
        let mut shared = each.next().unwrap_or_default();
        for other in each {
            shared.retain(|id, (_, only_if)| match other.get(id) {
                // Met by both, for the answers either of them needs.
                Some((_, more)) => {
                    only_if.extend(more.iter().copied());
                    true
                }
                None => false,
            });
        }
        shared
    }

    /// Every **Do** step, in order.
    fn does(&self) -> impl Iterator<Item = (&Seen<'a>, &'a DoStep)> {
        self.rows.iter().filter_map(|seen| match seen.step {
            Step::Do(step) => Some((seen, step)),
            Step::AskMeFirst(_) | Step::If(_) | Step::Wait(_) | Step::Stop(_) => None,
        })
    }
}

fn new_actions(was: &Reading<'_>, now: &Reading<'_>, says: &Says<'_>, found: &mut Found<'_>) {
    let used: BTreeSet<&ActionName> = was.does().map(|(_, step)| &step.action).collect();
    for (_, step) in now.does() {
        if !used.contains(&step.action) {
            found.push(WideningKind::NewAction, vec![step.id.clone()], || {
                says.step(step, Folders::InFull)
            });
        }
    }
}

fn new_connections(
    was: &Reading<'_>,
    now: &Reading<'_>,
    catalogue: &ActionCatalogue,
    says: &Says<'_>,
    found: &mut Found<'_>,
) {
    // What the step names, and what its action works through: either may be
    // the new one.
    let kinds = |step: &DoStep| {
        let action = catalogue.get(&step.action).and_then(|spec| spec.connection);
        step.connection.into_iter().chain(action)
    };
    let used: BTreeSet<_> = was.does().flat_map(|(_, step)| kinds(step)).collect();
    for (_, step) in now.does() {
        if kinds(step).any(|kind| !used.contains(&kind)) {
            found.push(WideningKind::NewConnection, vec![step.id.clone()], || {
                says.step(step, Folders::InFull)
            });
        }
    }
}

fn leaving(
    was: &Reading<'_>,
    now: &Reading<'_>,
    catalogue: &ActionCatalogue,
    says: &Says<'_>,
    found: &mut Found<'_>,
) {
    let leaves = |step: &DoStep| catalogue.facts(&step.action).leaves_computer;
    let place = |step: &DoStep| {
        catalogue
            .get(&step.action)
            .and_then(|spec| spec.sends_to.as_deref())
    };
    let before: Vec<&DoStep> = was
        .does()
        .map(|(_, step)| step)
        .filter(|step| leaves(step))
        .collect();
    let places: BTreeSet<&str> = before.iter().filter_map(|step| place(step)).collect();
    for (_, step) in now.does().filter(|(_, step)| leaves(step)) {
        // The same call as before, under any name, sends nothing new.
        if before.iter().any(|old| same_call(old, step)) {
            continue;
        }
        let old = same_step_before(was, step);
        let described = catalogue
            .get(&step.action)
            .filter(|spec| spec.declared_class.is_some());
        let kind = if before.is_empty() {
            WideningKind::LeavesThisComputer
        } else {
            let sends_somewhere_new = match (described, old) {
                // Nobody has said what this action does with what it is given,
                // so anything it is given may be where it sends.
                (None, _) => true,
                // The same step with the same inputs is not the same call, so
                // what it works through is what changed.
                (Some(_), Some(old)) if old.inputs == step.inputs => true,
                // A place the step names is reported by itself. When only what
                // it is given has changed, none of that is where it sends: the
                // action says which of its inputs are places.
                (Some(spec), old) => {
                    !names_a_place(spec, step, PlaceKind::SendsTo)
                        && (old.is_none() || place(step).is_some_and(|at| !places.contains(at)))
                }
            };
            if !sends_somewhere_new {
                continue;
            }
            WideningKind::SendsSomewhereNew
        };
        found.push(kind, vec![step.id.clone()], || {
            says.step(step, Folders::InFull)
        });
    }
}

/// Every step that hands something else over than before, among those that
/// reach outside Sovra, before (the first of `reach`) or now (the second). What a
/// step that is new in any way gives is something else for the app or the AI it
/// goes on to.
fn other_words(
    was: &Reading<'_>,
    now: &Reading<'_>,
    ([reach_before, reach], catalogue, questions): (&[Reach; 2], &ActionCatalogue, &Questions<'_>),
    says: &Says<'_>,
    found: &mut Found<'_>,
) {
    let every = found.every.iter().map(|(one, _)| one);
    let every = every.filter(|one| reach::is_about_reach(one.kind));
    let about: BTreeSet<StepId> = every.flat_map(|one| one.steps.clone()).collect();
    let mut new: BTreeSet<&StepId> = BTreeSet::new();
    for (_, step) in now.does().filter(|(_, step)| reach.outside(&step.id)) {
        let is_other = match same_step_before(was, step) {
            Some(old) => {
                let mut given = given_otherwise(old, step).into_iter();
                reach.tells_more(&step.id, reach_before, &old.id)
                    || given.any(|name| {
                        let both = old.inputs.get(name).zip(step.inputs.get(name));
                        !both.is_some_and(|(was, now)| questions.hands_the_same(was, now))
                    })
            }
            None => !was.does().any(|(_, old)| {
                same_call(old, step) && !reach.tells_more(&step.id, reach_before, &old.id)
            }),
        };
        let is_other = is_other
            || questions.hands_another_answer(step)
            || reach.sends_on(step, &new, catalogue);
        if is_other || about.contains(&step.id) {
            new.insert(&step.id);
        }
        if is_other {
            found.push(WideningKind::OtherWords, vec![step.id.clone()], || {
                says.step(step, Folders::InFull)
            });
        }
    }
}

/// Every question that is another one than before, where something outside Sovra can
/// still be reached from it and no sentence of [`other_words`] says so.
fn other_questions(
    now: &Reading<'_>,
    reach: &Reach,
    questions: &Questions<'_>,
    (said_before, says): (&Says<'_>, &Says<'_>),
    found: &mut Found<'_>,
) {
    for seen in &now.rows {
        let Step::AskMeFirst(ask) = seen.step else {
            continue;
        };
        let old = questions.before(&ask.id);
        let Some(old) = old.filter(|_| questions.is_another(&ask.id, reach)) else {
            continue;
        };
        found.push(WideningKind::OtherQuestion, vec![ask.id.clone()], || {
            let mut words = format!("Ask {}", says.asks_instead_of(ask, old, true));
            // What a yes to it lets through.
            let covered = covers(seen).filter(|covered| reach.outside(covered));
            if matches!(ask.answer, AskKind::Approval)
                && let Some(covered) = covered
                && let Some(does) = says.it_does(std::slice::from_ref(covered))
            {
                words.push_str(" before ");
                words.push_str(&does);
            }
            let whom = old.who != ask.who;
            let was = said_before.asks_instead_of(old, ask, whom);
            if was != says.asks_instead_of(ask, old, whom) {
                format!("{words}, instead of {was}.")
            } else if questions.show_the_same_steps(old, ask) {
                format!("{words}, not quite as it was before.")
            } else {
                // Two steps can give something of the same name.
                format!("{words}, showing what another step gave than before.")
            }
        });
    }
}

/// Every **If** that goes by something else than before. One that is written as it was can
/// do that as well, when the answer it looks at is another one now. That is said where
/// something outside Sovra can still be reached from it.
fn other_ifs(
    (was, now): (&Reading<'_>, &Reading<'_>),
    reach: &Reach,
    questions: &Questions<'_>,
    (said_before, says): (&Says<'_>, &Says<'_>),
    found: &mut Found<'_>,
) {
    for seen in &now.rows {
        let Step::If(test) = seen.step else {
            continue;
        };
        let Some(Step::If(old)) = was.get(&test.id) else {
            continue;
        };
        let answers = match questions.decides(&test.id) {
            Decides::AsBefore => continue,
            // Which one that is now is what has to be said.
            Decides::ByAnotherResult => Answers::Full,
            Decides::ByAnotherTest => Answers::Short,
        };
        let is_written_as_before = old.left == test.left && old.test == test.test;
        if is_written_as_before && !reach.reaches_from(&test.id) {
            continue;
        }
        found.push(WideningKind::IfChanged, vec![test.id.clone()], || {
            let (now, was) = (
                says.whether(test, answers),
                said_before.whether(old, answers),
            );
            if now == was {
                // Two steps can give something of the same name.
                format!("Decide by another result than before: {now}.")
            } else {
                format!("Decide by {now}, instead of {was}.")
            }
        });
    }
}

/// The inputs `step` is given otherwise than `old`, one that is gone among them.
/// A blank hands nothing over until it is filled in, which is reported then.
fn given_otherwise<'a>(old: &'a DoStep, step: &'a DoStep) -> BTreeSet<&'a str> {
    let names = old.inputs.keys().chain(step.inputs.keys());
    names
        .map(String::as_str)
        .filter(
            |name| match (old.inputs.get(*name), step.inputs.get(*name)) {
                (_, Some(Input::Blank { .. })) => false,
                (before, now) => before != now,
            },
        )
        .collect()
}

/// Whether two steps make the very same call.
fn same_call(old: &DoStep, step: &DoStep) -> bool {
    old.action == step.action && old.connection == step.connection && old.inputs == step.inputs
}

/// The step `step` was before the change: one of the same name that used the
/// same action. A step that took another action's place is a new one.
fn same_step_before<'a>(was: &Reading<'a>, step: &DoStep) -> Option<&'a DoStep> {
    match was.get(&step.id) {
        Some(Step::Do(old)) if old.action == step.action => Some(old),
        Some(Step::Do(_) | Step::AskMeFirst(_) | Step::If(_) | Step::Wait(_) | Step::Stop(_))
        | None => None,
    }
}

/// Whether `step` names a place of `kind` that [`new_places`] can report: one
/// that is given and is not a blank.
fn names_a_place(spec: &ActionSpec, step: &DoStep, kind: PlaceKind) -> bool {
    spec.places()
        .filter(|(_, at)| *at == kind)
        .any(|(name, _)| match step.inputs.get(name) {
            Some(Input::Value(_) | Input::From(_) | Input::Template(_)) => true,
            Some(Input::Blank { .. }) | None => false,
        })
}

/// Every place a step names that it did not name before: a folder it can now
/// read or change, someone it can now send to. Each is said in full, in the
/// sentence of the step.
///
/// Places are compared step by step, never across the workflow: a step that
/// moved files into one folder and now moves them into another can do
/// something new, even when some other step already used that folder.
fn new_places(
    was: &Reading<'_>,
    now: &Reading<'_>,
    catalogue: &ActionCatalogue,
    says: &Says<'_>,
    found: &mut Found<'_>,
) {
    let before: Vec<&DoStep> = was.does().map(|(_, step)| step).collect();
    for (_, step) in now.does() {
        let Some(spec) = catalogue.get(&step.action) else {
            continue;
        };
        let old = same_step_before(was, step);
        // The same call as before, under any name, reaches nowhere new.
        if old.is_none() && before.iter().any(|old| same_call(old, step)) {
            continue;
        }
        for (name, kind) in spec.places() {
            let Some(given) = step.inputs.get(name) else {
                continue;
            };
            if old.and_then(|old| old.inputs.get(name)) == Some(given) {
                continue;
            }
            let place = match given {
                Input::Value(_) => place_words(given),
                // The checker refuses this. Until it is mended, it is said.
                Input::From(_) | Input::Template(_) => PLACE_NOT_WRITTEN.to_owned(),
                // A blank reaches nowhere until it is filled in, and filling
                // it in is reported then.
                Input::Blank { .. } => continue,
            };
            let widens = match kind {
                PlaceKind::ReadsFrom => WideningKind::ReadsSomewhereNew,
                PlaceKind::Changes => WideningKind::ChangesSomewhereNew,
                PlaceKind::SendsTo => WideningKind::SendsSomewhereNew,
            };
            found.push(widens, vec![step.id.clone()], || {
                let does = says.step(step, Folders::InFull);
                // An action whose sentence leaves a place out cannot hide it.
                if does.contains(&on_one_line(&place)) {
                    does
                } else {
                    sentence(&format!("{} {place}", kind.words()))
                }
            });
        }
    }
}

/// A step that is in both workflows under one name: what it can do, and how it is
/// put back.
fn step_changes(
    was: &Reading<'_>,
    now: &Reading<'_>,
    catalogue: &ActionCatalogue,
    says: &Says<'_>,
    found: &mut Found<'_>,
) {
    for (_, step) in now.does() {
        let Some(Step::Do(old)) = was.get(&step.id) else {
            continue;
        };
        let old_facts = catalogue.facts(&old.action);
        let facts = catalogue.facts(&step.action);
        // Judged as the checker judges a step: by the worst it could do as
        // it is written.
        let old_class = old_facts.strictest_class(&old.inputs);
        let class = facts.strictest_class(&step.inputs);
        let old_undo = old_facts.undo_of_call(old_class);
        let undo = facts.undo_of_call(class);
        if class > old_class {
            found.push(WideningKind::LooserClass, vec![step.id.clone()], || {
                says.step(step, Folders::InFull)
            });
        } else if old_undo.is_some() && undo != old_undo {
            found.push(WideningKind::UndoChanged, vec![step.id.clone()], || {
                format!(
                    "{} way back after {}.",
                    if undo.is_none() {
                        "Leave no"
                    } else {
                        "Have another"
                    },
                    says.it_does(std::slice::from_ref(&step.id))
                        .unwrap_or_default()
                )
            });
        }
    }
}

/// Every step that changes or sends something and is done for other answers than before.
///
/// One that is new under its name can be an old one written out again somewhere else. What
/// it does was agreed to then, and not that it is done there.
fn other_cases(
    was: &Reading<'_>,
    now: &Reading<'_>,
    catalogue: &ActionCatalogue,
    says: &Says<'_>,
    found: &mut Found<'_>,
) {
    for (seen, step) in now.does() {
        let facts = catalogue.facts(&step.action);
        if !facts.strictest_class(&step.inputs).changes() && !facts.leaves_computer {
            continue;
        }
        let around: Vec<_> = match was.seen(&step.id) {
            Some(old) if matches!(old.step, Step::Do(_)) => vec![&old.around],
            Some(_) | None => {
                let old = was.does().filter(|(_, old)| same_call(old, step));
                old.map(|(old, _)| &old.around).collect()
            }
        };
        // Deeper inside the same branches is fewer cases, never more.
        if around.is_empty() || around.iter().any(|old| seen.around.starts_with(old)) {
            continue;
        }
        found.push(
            WideningKind::RunsInOtherCases,
            vec![step.id.clone()],
            || {
                sentence(&format!(
                    "{}, in more cases than before",
                    says.does(step, Folders::ByLastName)
                ))
            },
        );
    }
}

/// What can hold a run up, or end it, before the steps after it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Gate {
    Question,
    Wait,
    Stop,
}

impl Gate {
    fn of(step: &Step) -> Option<Self> {
        match step {
            Step::AskMeFirst(_) => Some(Self::Question),
            Step::Wait(_) => Some(Self::Wait),
            Step::Stop(_) => Some(Self::Stop),
            Step::Do(_) | Step::If(_) => None,
        }
    }
}

/// Gates by name, each with the answers of the **If** steps it is met for.
type Gates<'a> = BTreeMap<&'a StepId, (Gate, Vec<(&'a StepId, Side)>)>;

/// How a step gets past a gate it used to come after.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Past {
    /// The gate is taken out, or is something else now.
    Gone,
    /// The step runs before it.
    Sooner,
    /// The gate moved to where it is met for fewer answers.
    Sometimes,
}

/// Every gate that a step which changes or sends something used to come after
/// and does not any more, with the steps that get past it.
type Lost<'a> = BTreeMap<(&'a StepId, Past), Vec<StepId>>;

fn lost_gates<'a>(was: &Reading<'a>, now: &Reading<'a>, catalogue: &ActionCatalogue) -> Lost<'a> {
    let mut lost = Lost::new();
    for (index, seen) in now.rows.iter().enumerate() {
        let Step::Do(step) = seen.step else {
            continue;
        };
        let facts = catalogue.facts(&step.action);
        if !facts.strictest_class(&step.inputs).changes() && !facts.leaves_computer {
            continue;
        }
        // Written in new, with a yes-or-no question of its own directly
        // before it: that question stands where an old one is gone.
        let asked_anew = !was.has_use(step)
            && now.rows.iter().any(|row| {
                matches!(row.step, Step::AskMeFirst(ask) if matches!(ask.answer, AskKind::Approval))
                    && covers(row) == Some(&step.id)
            });
        let before_it = now.gates_before(index);
        for (id, (gate, only_if)) in was.gates_it_had(step, now) {
            let still = now.get(id).and_then(Gate::of) == Some(gate);
            if !still && asked_anew && gate == Gate::Question {
                continue;
            }
            let past = match before_it.get(id) {
                _ if !still => Past::Gone,
                None => Past::Sooner,
                // Met for every answer it was met for, or for more.
                Some((_, needs)) if needs.iter().all(|answer| only_if.contains(answer)) => {
                    continue;
                }
                Some(_) => Past::Sometimes,
            };
            lost.entry((id, past)).or_default().push(step.id.clone());
        }
    }
    lost
}

/// Says each gate of `lost` that nothing else says.
fn order_changes(
    was: &Reading<'_>,
    now: &Reading<'_>,
    lost: Lost<'_>,
    says: &Says<'_>,
    found: &mut Found<'_>,
) {
    for ((id, past), mut steps) in lost {
        let Some(old) = was.seen(id) else {
            continue;
        };
        // That a yes no longer stands directly before the step it covered is
        // said by `question_changes`.
        if let Step::AskMeFirst(asked) = old.step
            && matches!(asked.answer, AskKind::Approval)
        {
            steps.retain(|step| covers(old) != Some(step));
        }
        if steps.is_empty() {
            continue;
        }
        let question = || match now.get(id) {
            Some(Step::AskMeFirst(ask)) => says.asks(ask),
            Some(Step::Do(_) | Step::If(_) | Step::Wait(_) | Step::Stop(_)) | None => String::new(),
        };
        let held_up = match old.step {
            Step::Wait(wait) => waits(wait),
            Step::Do(_) | Step::AskMeFirst(_) | Step::If(_) | Step::Stop(_) => String::new(),
        };
        let gate = Gate::of(old.step);
        // A question that is not asked and a Stop that is taken out are said by
        // themselves.
        let said_already = match gate {
            None => true,
            Some(Gate::Question | Gate::Stop) => past == Past::Gone,
            Some(Gate::Wait) => false,
        };
        if said_already {
            continue;
        }
        let past_it = || match (gate, past) {
            (Some(Gate::Question | Gate::Stop), Past::Gone) | (None, _) => String::new(),
            (Some(Gate::Question), Past::Sooner) => {
                format!(" before asking {}", question())
            }
            (Some(Gate::Question), Past::Sometimes) => {
                format!(", sometimes without asking {} first", question())
            }
            (Some(Gate::Wait), Past::Gone) => format!(" without waiting {held_up} first"),
            (Some(Gate::Wait), Past::Sooner) => format!(" before waiting {held_up}"),
            (Some(Gate::Wait), Past::Sometimes) => {
                format!(", sometimes without waiting {held_up} first")
            }
            (Some(Gate::Stop), Past::Sooner) => " before it comes to where it can stop".to_owned(),
            (Some(Gate::Stop), Past::Sometimes) => " in cases where it stopped before".to_owned(),
        };
        let mut about = steps.clone();
        if past != Past::Gone {
            about.push(id.clone());
        }
        found.push(WideningKind::RunsSooner, about, || {
            sentence(&format!("{}{}", says.all_do(&steps), past_it()))
        });
    }
}

/// The step a question stands directly before, when that is a **Do** step.
fn covers<'a>(seen: &Seen<'a>) -> Option<&'a StepId> {
    match seen.next {
        Some(Step::Do(step)) => Some(&step.id),
        Some(Step::AskMeFirst(_) | Step::If(_) | Step::Wait(_) | Step::Stop(_)) | None => None,
    }
}

/// Everyone who may answer, a second round included.
fn may_answer(ask: &AskStep) -> BTreeSet<&Who> {
    let later = match &ask.on_expiry {
        OnExpiry::Refuse | OnExpiry::Skip => &[][..],
        OnExpiry::AskSomeoneElse { who, .. } => who.as_slice(),
    };
    ask.who.iter().chain(later).collect()
}

/// The longest a question waits, a second round included.
fn longest_wait(ask: &AskStep) -> u64 {
    let later = match &ask.on_expiry {
        OnExpiry::Refuse | OnExpiry::Skip => 0,
        OnExpiry::AskSomeoneElse {
            expires_after_ms, ..
        } => *expires_after_ms,
    };
    ask.expires_after_ms.saturating_add(later)
}

/// `says` puts the workflow into words as it was and as it is now.
fn question_changes(
    was: &Reading<'_>,
    now: &Reading<'_>,
    lost: &Lost<'_>,
    (said_before, says): (&Says<'_>, &Says<'_>),
    found: &mut Found<'_>,
) {
    for old_seen in &was.rows {
        let Step::AskMeFirst(old) = old_seen.step else {
            continue;
        };
        let id = &old.id;
        let mut add = |kind: WideningKind, steps: Vec<StepId>, words: &dyn Fn() -> String| {
            found.push(kind, steps, words);
        };
        let covered = covers(old_seen).filter(|covered| now.get(covered).is_some());
        let no_longer_asked = || {
            // Whatever it stood before, and is still done.
            let mut guarded: Vec<StepId> = covered.into_iter().cloned().collect();
            for step in lost.get(&(id, Past::Gone)).into_iter().flatten() {
                if !guarded.contains(step) {
                    guarded.push(step.clone());
                }
            }
            let mut words = format!("Stop asking {}", said_before.asks(old));
            if let Some(does) = says.it_does(&guarded) {
                words.push_str(" before ");
                words.push_str(&does);
            }
            words.push('.');
            words
        };
        let seen = now.seen(id);
        let Some((seen, Step::AskMeFirst(ask))) = seen.map(|seen| (seen, seen.step)) else {
            // A yes-or-no question that went together with the step it
            // covered leaves nothing uncovered: what it guarded is gone too.
            // A later step that changes something was guarded as well: a no
            // ended the run before it.
            let went_with_its_step = seen.is_none()
                && matches!(old.answer, AskKind::Approval)
                && covers(old_seen).is_some()
                && covered.is_none()
                && !lost.contains_key(&(id, Past::Gone));
            if !went_with_its_step {
                add(
                    WideningKind::QuestionRemoved,
                    vec![id.clone()],
                    &no_longer_asked,
                );
            }
            continue;
        };
        let question = || says.question(ask);
        // A yes covers the step directly after the question. When that step
        // is still in the workflow and the question no longer stands before
        // it, the yes no longer covers it.
        let old_yes = matches!(old.answer, AskKind::Approval);
        if old_yes
            && let Some(covered) = covered
            && covers(seen) != Some(covered)
            && matches!(now.get(covered), Some(Step::Do(_)))
        {
            add(
                WideningKind::QuestionMoved,
                vec![id.clone(), covered.clone()],
                &|| {
                    let does = says.it_does(std::slice::from_ref(covered));
                    let does = does.unwrap_or_default();
                    format!("Stop asking {} right before {does}.", says.asks(ask))
                },
            );
        }
        let asks_for = match &ask.answer {
            AskKind::Approval => None,
            AskKind::Choice { .. } => Some("a choice"),
            AskKind::Form { .. } => Some("something filled in"),
        };
        if old_yes && let Some(asks_for) = asks_for {
            add(WideningKind::NotYesOrNo, vec![id.clone()], &|| {
                let question = question();
                format!("Take {asks_for} as the answer to {question}, instead of a yes or a no.")
            });
        }
        let before = may_answer(old);
        let more: Vec<String> = may_answer(ask)
            .into_iter()
            .filter(|who| !before.contains(who))
            .map(|who| named_in(who, "you"))
            .collect();
        if !more.is_empty() {
            add(WideningKind::MorePeopleMayAnswer, vec![id.clone()], &|| {
                format!("Let {} answer {} too.", all_of_words(&more), question())
            });
        }
        if longest_wait(ask) > longest_wait(old) {
            add(WideningKind::LongerToAnswer, vec![id.clone()], &|| {
                format!(
                    "Wait up to {} for an answer to {}, instead of {}.",
                    span_words(longest_wait(ask)),
                    question(),
                    span_words(longest_wait(old))
                )
            });
        }
        let carried_on = matches!(old.on_expiry, OnExpiry::Skip);
        let carries_on = matches!(ask.on_expiry, OnExpiry::Skip);
        if carries_on && !carried_on {
            add(WideningKind::CarriesOnUnanswered, vec![id.clone()], &|| {
                let question = question();
                format!("Carry on when nobody answers {question}, instead of stopping.")
            });
        }
    }
}

fn raised_limits(was: &Limits, now: &Limits, found: &mut Found<'_>) {
    let mut add = |words: String| found.push(WideningKind::LimitRaised, Vec::new(), || words);
    if now.step_time_ms > was.step_time_ms {
        add(format!(
            "Give one step up to {} instead of {}.",
            span_words(now.step_time_ms),
            span_words(was.step_time_ms)
        ));
    }
    if now.run_time_ms > was.run_time_ms {
        add(format!(
            "Take up to {} for one run instead of {}.",
            span_words(now.run_time_ms),
            span_words(was.run_time_ms)
        ));
    }
    let counts = [
        ("Do up to", "steps in one run", was.max_steps, now.max_steps),
        (
            "Try one step up to",
            "times",
            was.tries_per_step,
            now.tries_per_step,
        ),
        (
            "Let up to",
            "runs wait their turn",
            was.queue_at_most,
            now.queue_at_most,
        ),
        (
            "Run up to",
            "times in one day",
            was.runs_per_day,
            now.runs_per_day,
        ),
        (
            "Do the same thing up to",
            "times in one run",
            was.budgets.calls_per_action,
            now.budgets.calls_per_action,
        ),
        (
            "Send something out up to",
            "times in one run",
            was.budgets.sends_per_run,
            now.budgets.sends_per_run,
        ),
    ];
    for (does, what, was, now) in counts {
        if now > was {
            add(format!("{does} {now} {what} instead of {was}."));
        }
    }
    match (was.overlap, now.overlap) {
        (Overlap::Skip, Overlap::Queue) => add(
            "Wait its turn when another run is still going, instead of leaving that run out."
                .to_owned(),
        ),
        (Overlap::Skip, Overlap::Skip) | (Overlap::Queue, Overlap::Skip | Overlap::Queue) => {}
    }
}

#[cfg(test)]
mod tests;
