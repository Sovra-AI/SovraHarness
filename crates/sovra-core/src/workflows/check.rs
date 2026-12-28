//! The checker: whether a workflow may be turned on, and why not.
//!
//! Every finding is a sentence a person with no technical knowledge can act on.
//! It names the step by the number the person sees and says what to change.
//!
//! The checker also orders the risk. A step that cannot be put back must have
//! an **Ask me first** that asks yes or no directly before it, with nothing in
//! between, and after it nothing may follow that can end the run early: only
//! steps that read or are safe to repeat, and waits that run their full time.
//! A run that has done something final then always gets to its end.

use std::collections::{BTreeMap, BTreeSet};

use serde::Serialize;

use super::connected::connected_tool;
use super::definition::{
    ANSWERED, APPROVED, AskKind, AskStep, Comparison, Definition, DoStep, IfStep, Input,
    MAX_ACTION_CALLS, MAX_DEPTH, MAX_QUEUE, MAX_READ_DEPTH, MAX_RUN_TIME_MS, MAX_RUNS_PER_DAY,
    MAX_SENDS, MAX_STEP_NAME_CHARS, MAX_STEP_TIME_MS, MAX_STEPS, MAX_TRIES, MAX_WAIT_MS, OnExpiry,
    Part, Reference, SCHEMA_VERSION, Shape, Step, StepId, StopStep, Template, WaitFor, WaitStep,
    When, Who, carried_out, references_of, takes_from,
};
use super::effects::{ActionCatalogue, ActionName, ActionSpec, EffectClass, InputSpec, TextRule};
use super::instruction::{ToldTheAi, WasRead};
use super::shown::{Unseen, in_quotes, on_one_line, unseen_in};
use super::summary::{Called, MadeBy, REMOVED_STEP, input_name, span_words};
use texts::{Place, Places, Reader};

mod passwords;
mod texts;

/// The most choices or boxes one question may hold.
const MAX_ANSWER_PARTS: usize = 10;
/// The most letters the name of one box of a form may have.
const MAX_FIELD_NAME_CHARS: usize = 40;
const MAX_ID_CHARS: usize = 64;
const MAX_TITLE_CHARS: usize = 80;
const MAX_DESCRIPTION_CHARS: usize = 500;

/// How much a finding matters.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    /// The workflow may be turned on, and the person should know this first.
    Warning,
    /// The workflow may not be turned on until this is fixed.
    Error,
}

/// What a finding is about, for grouping and for tests. The message is what a
/// person reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FindingKind {
    Format,
    Names,
    Limits,
    StartTime,
    NoSteps,
    TooManySteps,
    TooDeep,
    StepName,
    UnknownAction,
    /// A step uses an action that exists only to put another step back.
    UndoOnlyAction,
    UndeclaredClass,
    Connection,
    Input,
    /// A place a step reads from, changes or sends to is taken from an
    /// earlier step, where it must be written in the workflow.
    PlaceFromEarlierStep,
    /// What a step tells the AI to do holds something that was read in a file, a
    /// folder or an app, or was made of that.
    ReadAsInstruction,
    /// A value nobody has filled in yet. The message holds the question to
    /// put to the person.
    Blank,
    Reference,
    Comparison,
    Question,
    Waiting,
    SecretLooking,
    /// Text holds characters that do not show, so what a person reads is
    /// not all there is.
    HiddenCharacters,
    /// Text that Sovra shows on one line goes on to another. What came after
    /// the break could be taken for Sovra's own words.
    LineBreak,
    /// A step that cannot be put back has no **Ask me first** that asks yes or
    /// no directly before it.
    NeedsAskFirst,
    /// A step uses the answer to the very question that asks whether it may
    /// go ahead, so what a yes covers would depend on the yes.
    UsesOwnApproval,
    /// A step sends what an earlier step gave back to an app it did not come
    /// from, and no **Ask me first** that asks yes or no is directly before it.
    CarriesOut,
    /// A step uses something of a connected app that a workflow may not use now.
    NotAllowed,
    /// Something that can end the run early comes after a step that cannot be
    /// put back.
    AfterFinal,
    NeverRuns,
    EmptyIf,
}

/// One thing the checker found.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Finding {
    pub severity: Severity,
    pub kind: FindingKind,
    /// The step it is about, when it is about one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub step: Option<StepId>,
    /// A second step it is about, when the fault lies between two: the step
    /// that cannot be put back, for [`FindingKind::AfterFinal`], and the
    /// question, for [`FindingKind::UsesOwnApproval`]. Whoever words the
    /// finding again reads the step from here and never from `message`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub other: Option<StepId>,
    /// The input of that step it is about, by the name it is saved under, when
    /// it is about one. Whoever shows a finding beside its field reads the
    /// field from here and never from `message`, which may quote a word of the
    /// person's own that is spelled like a field's label.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub input: Option<String>,
    pub message: String,
}

/// Everything the checker found, in reading order.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Report {
    pub findings: Vec<Finding>,
}

impl Report {
    /// What blocks turning the workflow on.
    pub fn errors(&self) -> impl Iterator<Item = &Finding> {
        self.findings
            .iter()
            .filter(|finding| finding.severity == Severity::Error)
    }

    /// Whether something is wrong that whoever built it has to put right. A choice left
    /// open for the person is none, and neither is a workflow with no step yet.
    pub fn needs_mending(&self) -> bool {
        self.errors()
            .any(|finding| !matches!(finding.kind, FindingKind::Blank | FindingKind::NoSteps))
    }

    /// What the person should know and may leave as it is.
    pub fn warnings(&self) -> impl Iterator<Item = &Finding> {
        self.findings
            .iter()
            .filter(|finding| finding.severity == Severity::Warning)
    }

    /// Whether the workflow may be turned on.
    pub fn is_ready(&self) -> bool {
        self.errors().next().is_none()
    }
}

/// The findings to show where there is room for only `room` of them, in the
/// order they came in.
///
/// One step can have the same fault in every field it has. Cut off at the
/// end, a short list would say that fault again and again and never name the
/// other kinds. So a kind that a step has already been named for waits until
/// every other step and kind has its place, and among those each kind is
/// named once before one is named twice.
pub fn that_fit<'a>(
    findings: impl IntoIterator<Item = &'a Finding>,
    room: usize,
) -> Vec<&'a Finding> {
    let mut on_the_step: BTreeMap<(FindingKind, Option<&StepId>), usize> = BTreeMap::new();
    let mut of_the_kind: BTreeMap<(FindingKind, usize), usize> = BTreeMap::new();
    let mut ranked: Vec<((usize, usize, usize), &Finding)> = findings
        .into_iter()
        .enumerate()
        .map(|(at, finding)| {
            let alike = one_more(&mut on_the_step, (finding.kind, finding.step.as_ref()));
            let kind = one_more(&mut of_the_kind, (finding.kind, alike));
            ((alike, kind, at), finding)
        })
        .collect();
    if ranked.len() > room {
        ranked.sort_unstable_by_key(|(rank, _)| *rank);
        ranked.truncate(room);
        ranked.sort_unstable_by_key(|((_, _, at), _)| *at);
    }
    ranked.into_iter().map(|(_, finding)| finding).collect()
}

/// How often `key` was counted before, and counts it.
fn one_more<K: Ord>(counts: &mut BTreeMap<K, usize>, key: K) -> usize {
    let count = counts.entry(key).or_default();
    *count += 1;
    *count - 1
}

/// Checks `definition` against the actions this Sovra has.
pub fn check(definition: &Definition, catalogue: &ActionCatalogue) -> Report {
    let mut checker = Checker::new(definition, catalogue);
    checker.format_and_names();
    checker.texts();
    checker.limits();
    checker.start_time();
    checker.size();
    checker.walk();
    checker.fits_its_own_limits();
    let mut findings = checker.findings;
    for finding in &mut findings {
        // It can hold words of the workflow.
        finding.message = on_one_line(&finding.message);
    }
    Report { findings }
}

/// What is true where one step stands, read off the walk that checks the
/// workflow. A picker offers what this lets the step use, so it offers what
/// the checker accepts.
pub(super) struct Standing<'a> {
    pub(super) step: &'a Step,
    /// The step directly before it in its own list.
    pub(super) previous: Option<&'a Step>,
    /// Steps that have certainly run by then, with what each gives back.
    sure: BTreeMap<&'a StepId, Gives>,
}

impl Standing<'_> {
    /// Everything `step` gives back, when it has certainly run by here.
    pub(super) fn gives(&self, step: &StepId) -> Option<&Shape> {
        match self.sure.get(step)? {
            Gives::Nothing => None,
            Gives::Result(shape) | Gives::Answer { shape, .. } => Some(shape),
        }
    }

    /// The kind of value `reference` is, when a step that stands here may use
    /// it.
    pub(super) fn may_use(&self, reference: &Reference) -> Option<&Shape> {
        match self.sure.get(&reference.step)?.part(&reference.field) {
            Looked::There {
                shape,
                gone_when_unanswered: false,
            } => Some(shape),
            Looked::There {
                gone_when_unanswered: true,
                ..
            }
            | Looked::GivesNothing
            | Looked::NoSuchPart => None,
        }
    }
}

/// What is true where the step called `user` stands. `None` when `definition`
/// has no such step.
pub(super) fn standing_at<'a>(
    definition: &'a Definition,
    catalogue: &'a ActionCatalogue,
    user: &StepId,
) -> Option<Standing<'a>> {
    let mut checker = Checker::new(definition, catalogue);
    checker.looked_for = Some(user.clone());
    checker.walk();
    checker.standing
}

/// The question directly before a step that asks for a yes or a no: the one
/// whose yes covers the step, when the step changes something. That step may
/// not use the answer.
pub(super) fn own_question(previous: Option<&Step>) -> Option<&AskStep> {
    match previous {
        Some(Step::AskMeFirst(asked)) => match asked.answer {
            AskKind::Approval => Some(asked),
            AskKind::Choice { .. } | AskKind::Form { .. } => None,
        },
        Some(Step::Do(_) | Step::If(_) | Step::Wait(_) | Step::Stop(_)) | None => None,
    }
}

/// The one input `step` takes from what `asked` gives back. `None` when it is
/// no single input that does.
fn only_input_using(step: &Step, asked: &StepId) -> Option<String> {
    let Step::Do(step) = step else {
        return None;
    };
    let mut using = step
        .inputs
        .iter()
        .filter(|(_, input)| takes_from(input, asked))
        .map(|(name, _)| name);
    match (using.next(), using.next()) {
        (Some(name), None) => Some(name.clone()),
        (Some(_) | None, _) => None,
    }
}

/// How far a step reaches as it is written: the most it could do. An action
/// nobody knows is judged as the strictest case.
pub(super) fn class_as_written(
    spec: Option<&ActionSpec>,
    inputs: &BTreeMap<String, Input>,
) -> EffectClass {
    spec.map_or(EffectClass::Final, |spec| {
        spec.facts().strictest_class(inputs)
    })
}

/// Which branch of which **If** each step sits in, outermost first. `true` is
/// the branch taken when the **If** holds.
type Branches<'a> = BTreeMap<&'a StepId, Vec<(&'a StepId, bool)>>;

fn branches_into<'a>(
    steps: &'a [Step],
    around: &mut Vec<(&'a StepId, bool)>,
    found: &mut Branches<'a>,
) {
    for step in steps {
        // The first step keeps a name that is used twice, as everywhere else.
        found.entry(step.id()).or_insert_with(|| around.clone());
        if let Step::If(inner) = step
            && around.len() < MAX_READ_DEPTH
        {
            for (branch, taken) in [(&inner.then, true), (&inner.otherwise, false)] {
                around.push((&inner.id, taken));
                branches_into(branch, around, found);
                around.pop();
            }
        }
    }
}

/// What a step hands to the steps after it.
#[derive(Debug, Clone)]
enum Gives {
    Nothing,
    Result(Shape),
    /// An answer. `unanswered` is what is still there when nobody replied and
    /// the run carried on, for a question that allows that.
    Answer {
        shape: Shape,
        unanswered: Option<Shape>,
    },
}

/// One part of what a step gives back, looked up.
enum Looked<'g> {
    /// The step gives nothing back at all.
    GivesNothing,
    NoSuchPart,
    There {
        shape: &'g Shape,
        /// The run may have carried on with no answer, and then it is not.
        gone_when_unanswered: bool,
    },
}

impl Gives {
    fn part(&self, field: &[String]) -> Looked<'_> {
        let (whole, unanswered) = match self {
            Self::Nothing => return Looked::GivesNothing,
            Self::Result(shape) => (shape, None),
            Self::Answer { shape, unanswered } => (shape, unanswered.as_ref()),
        };
        let Some(shape) = whole.at(field) else {
            return Looked::NoSuchPart;
        };
        Looked::There {
            shape,
            gone_when_unanswered: unanswered
                .is_some_and(|left| field.is_empty() || left.at(field).is_none()),
        }
    }
}

/// What is true at one point of the walk.
///
/// One scope is carried through the whole walk. A branch adds to it and its
/// additions are taken out again when the branch ends, so nothing is copied
/// for each **If**: a file with thousands of them is still checked in a blink.
#[derive(Debug, Default)]
struct Scope<'a> {
    /// Steps that have certainly run by now, with what each gives back.
    sure: BTreeMap<&'a StepId, Gives>,
    /// What was put into `sure`, in order, with what it replaced.
    added: Vec<(&'a StepId, Option<Gives>)>,
    /// A step before this point that cannot be put back, with its number.
    after_final: Option<(&'a StepId, String)>,
}

impl<'a> Scope<'a> {
    fn give(&mut self, step: &'a StepId, gives: Gives) {
        let before = self.sure.insert(step, gives);
        self.added.push((step, before));
    }

    /// Takes out everything given since `mark`, newest first.
    fn leave(&mut self, mark: usize) {
        while self.added.len() > mark {
            match self.added.pop() {
                Some((step, Some(before))) => {
                    self.sure.insert(step, before);
                }
                Some((step, None)) => {
                    self.sure.remove(step);
                }
                None => {}
            }
        }
    }
}

struct Checker<'a> {
    definition: &'a Definition,
    catalogue: &'a ActionCatalogue,
    findings: Vec<Finding>,
    /// Every step's number, the first one winning when a name is used twice.
    everywhere: BTreeMap<&'a StepId, String>,
    /// The step behind each of those numbers. A large workflow is full of
    /// earlier results, and looking through all its steps for each of them
    /// took seconds.
    steps: BTreeMap<&'a StepId, &'a Step>,
    branches: Branches<'a>,
    /// Steps the walk has passed, whether or not they always run.
    seen: BTreeSet<&'a StepId>,
    /// One wait alone outlasts the run, and has been reported.
    a_wait_is_too_long: bool,
    /// The steps whose result was read somewhere.
    was_read: WasRead<'a>,
    /// The input being looked at, for the findings made meanwhile.
    input: Option<String>,
    /// The step whose standing is wanted, when the walk is made for that.
    looked_for: Option<StepId>,
    standing: Option<Standing<'a>>,
}

impl<'a> Checker<'a> {
    fn new(definition: &'a Definition, catalogue: &'a ActionCatalogue) -> Self {
        let mut branches = BTreeMap::new();
        branches_into(&definition.steps, &mut Vec::new(), &mut branches);
        // The first step keeps a name that is used twice.
        let mut everywhere = BTreeMap::new();
        let mut steps = BTreeMap::new();
        for row in definition.outline().into_iter().rev() {
            everywhere.insert(row.step.id(), row.number);
            steps.insert(row.step.id(), row.step);
        }
        Self {
            definition,
            catalogue,
            findings: Vec::new(),
            everywhere,
            steps,
            branches,
            seen: BTreeSet::new(),
            a_wait_is_too_long: false,
            was_read: WasRead::of(definition),
            input: None,
            looked_for: None,
            standing: None,
        }
    }

    /// Checks every step in order.
    fn walk(&mut self) {
        self.sequence(
            &self.definition.steps,
            None,
            0,
            0,
            &mut Scope::default(),
            true,
        );
    }

    fn find(
        &mut self,
        severity: Severity,
        kind: FindingKind,
        step: Option<&StepId>,
        message: String,
    ) {
        self.findings.push(Finding {
            severity,
            kind,
            step: step.cloned(),
            other: None,
            input: self.input.clone(),
            message,
        });
    }

    fn error(&mut self, kind: FindingKind, step: Option<&StepId>, message: String) {
        self.find(Severity::Error, kind, step, message);
    }

    /// An error that lies between two steps: `step`, and `other`.
    fn error_between(&mut self, kind: FindingKind, step: &StepId, other: &StepId, message: String) {
        self.findings.push(Finding {
            severity: Severity::Error,
            kind,
            step: Some(step.clone()),
            other: Some(other.clone()),
            input: self.input.clone(),
            message,
        });
    }

    fn warn(&mut self, kind: FindingKind, step: Option<&StepId>, message: String) {
        self.find(Severity::Warning, kind, step, message);
    }

    fn format_and_names(&mut self) {
        let definition = self.definition;
        let version = definition.schema_version;
        if version > SCHEMA_VERSION {
            self.error(
                FindingKind::Format,
                None,
                format!(
                    "This workflow was made with a newer Sovra (format {version}). This Sovra \
                     reads format {SCHEMA_VERSION}."
                ),
            );
        } else if version < SCHEMA_VERSION {
            self.error(
                FindingKind::Format,
                None,
                format!("This workflow uses format {version}, which this Sovra does not read."),
            );
        }
        if !is_short_name(definition.id.as_str(), MAX_ID_CHARS) {
            self.error(
                FindingKind::Names,
                None,
                "Sovra cannot use the name this workflow is saved under. Make a new workflow in \
                 its place."
                    .to_owned(),
            );
        }
        if definition.title.trim().is_empty() {
            self.error(
                FindingKind::Names,
                None,
                "Give this workflow a name.".to_owned(),
            );
        } else if definition.title.chars().count() > MAX_TITLE_CHARS {
            self.error(
                FindingKind::Names,
                None,
                format!("This workflow's name is too long. Keep it to {MAX_TITLE_CHARS} letters."),
            );
        }
        if definition.description.chars().count() > MAX_DESCRIPTION_CHARS {
            self.error(
                FindingKind::Names,
                None,
                format!(
                    "This workflow's description is too long. Keep it to \
                     {MAX_DESCRIPTION_CHARS} letters."
                ),
            );
        }
    }

    /// Looks at every piece of text the file holds for what may not stand in
    /// one: a password or a key, characters that do not show, and a line
    /// break where Sovra shows the words on one line.
    fn texts(&mut self) {
        let Ok(saved) = serde_json::to_value(self.definition) else {
            return;
        };
        let (mut secret, mut hidden, mut broken) =
            (Places::default(), Places::default(), Places::default());
        let catalogue = self.catalogue;
        let mut reader = Reader {
            several_lines: &|action, input| {
                catalogue
                    .get(&ActionName::from(action))
                    .and_then(|spec| spec.inputs.get(input))
                    .is_some_and(|input| input.several_lines)
            },
            look: &mut |piece| {
                if looks_like_a_secret(piece.text) {
                    secret.add(piece.place);
                }
                match unseen_in(piece.text, piece.several_lines) {
                    None => {}
                    Some(Unseen::Hidden) => hidden.add(piece.place),
                    Some(Unseen::LineBreak) => broken.add(piece.place),
                }
            },
        };
        reader.workflow(&saved);
        let faults = [
            (
                FindingKind::SecretLooking,
                secret,
                "holds text that looks like a password or a key. A workflow never holds one. \
                 Link the account instead.",
            ),
            (
                FindingKind::HiddenCharacters,
                hidden,
                "holds characters that do not show, so what you read is not all there is. Type \
                 those words again.",
            ),
            (
                FindingKind::LineBreak,
                broken,
                "holds a line break, and those words are shown on one line. Write them on one \
                 line.",
            ),
        ];
        for (kind, places, says) in faults {
            for place in places.order {
                let (step, what) = self.whose(place);
                self.input = match place {
                    Place::Input(_, input) => Some(input.to_owned()),
                    Place::Title
                    | Place::Description
                    | Place::Step(_)
                    | Place::Note(_)
                    | Place::Label(_)
                    | Place::Elsewhere => None,
                };
                self.error(kind, step.as_ref(), format!("{what} {says}"));
            }
        }
        self.input = None;
    }

    /// The step a piece of text belongs to, and what to call where it sits.
    fn whose(&self, place: Place<'_>) -> (Option<StepId>, String) {
        let numbered = |step: &str| self.everywhere.get(&StepId::from(step)).cloned();
        let (step, what) = match place {
            Place::Title => (None, "This workflow's name".to_owned()),
            Place::Description => (None, "This workflow's description".to_owned()),
            Place::Elsewhere => (None, "This workflow".to_owned()),
            Place::Step(step) => (
                Some(step),
                numbered(step).map_or_else(
                    || "This workflow".to_owned(),
                    |number| format!("Step {number}"),
                ),
            ),
            Place::Input(step, input) => (
                Some(step),
                numbered(step).map_or_else(
                    || "This workflow".to_owned(),
                    |number| match self.label_of(step, input) {
                        Some(label) => format!("The {} of step {number}", in_quotes(&label)),
                        None => format!("Step {number}"),
                    },
                ),
            ),
            Place::Note(step) => (
                Some(step),
                numbered(step).map_or_else(
                    || "A note in this workflow".to_owned(),
                    |number| format!("The note on step {number}"),
                ),
            ),
            Place::Label(step) => (
                Some(step),
                numbered(step).map_or_else(
                    || "A label in this workflow".to_owned(),
                    |number| format!("The label on step {number}"),
                ),
            ),
        };
        (step.map(StepId::from), what)
    }

    /// What the editor calls an input of a step, when the step's action takes
    /// it. Any other name is somebody's own words, and those may be the very
    /// thing that was found.
    fn label_of(&self, step: &str, input: &str) -> Option<String> {
        let Step::Do(step) = self.steps.get(&StepId::from(step))? else {
            return None;
        };
        let wanted = self.catalogue.get(&step.action)?.inputs.get(input)?;
        Some(input_name(input, Some(wanted)))
    }

    fn limits(&mut self) {
        let limits = self.definition.limits;
        let mut wrong = Vec::new();
        if !(1..=MAX_STEPS).contains(&limits.max_steps) {
            wrong.push(format!(
                "The limit on steps in one run must be between 1 and {MAX_STEPS}."
            ));
        }
        if !(1_000..=MAX_STEP_TIME_MS).contains(&limits.step_time_ms) {
            wrong.push(format!(
                "The time allowed for one step must be between 1 second and {}.",
                span_words(MAX_STEP_TIME_MS)
            ));
        }
        if limits.run_time_ms > MAX_RUN_TIME_MS {
            wrong.push(format!(
                "The time allowed for one run must be no more than {}.",
                span_words(MAX_RUN_TIME_MS)
            ));
        } else if limits.run_time_ms < limits.step_time_ms {
            wrong.push(
                "The time allowed for one run must be at least the time allowed for one step."
                    .to_owned(),
            );
        }
        if !(1..=MAX_TRIES).contains(&limits.tries_per_step) {
            wrong.push(format!(
                "The number of tries for one step must be between 1 and {MAX_TRIES}."
            ));
        }
        if !(1..=MAX_ACTION_CALLS).contains(&limits.budgets.calls_per_action) {
            wrong.push(format!(
                "The limit on how often one action may be used must be between 1 and \
                 {MAX_ACTION_CALLS}."
            ));
        }
        if limits.budgets.sends_per_run > MAX_SENDS {
            wrong.push(format!(
                "The limit on how many times one run may send something out must be no more \
                 than {MAX_SENDS}."
            ));
        }
        if !(1..=MAX_RUNS_PER_DAY).contains(&limits.runs_per_day) {
            wrong.push(format!(
                "The limit on runs in one day must be between 1 and {MAX_RUNS_PER_DAY}."
            ));
        }
        if limits.queue_at_most > MAX_QUEUE {
            wrong.push(format!(
                "The number of runs that may wait their turn must be no more than {MAX_QUEUE}."
            ));
        }
        for message in wrong {
            self.error(FindingKind::Limits, None, message);
        }
    }

    /// A start by the clock is bounded here, the one-off kind included: a
    /// date that does not exist, or one too far off to do arithmetic with, is
    /// refused before anything tries to turn it into a moment.
    fn start_time(&mut self) {
        let cadence = match self.definition.when {
            When::ByHand => return,
            When::AtATime { cadence } => cadence,
        };
        if let Some(fault) = cadence.fault() {
            self.error(
                FindingKind::StartTime,
                None,
                format!("This workflow's start time cannot be used: {fault}."),
            );
            return;
        }
        let starts = cadence.most_starts_in_a_day();
        let lets = self.definition.limits.runs_per_day;
        if starts > u64::from(lets) {
            let way_out = if starts > u64::from(MAX_RUNS_PER_DAY) {
                format!("Start it less often. The limit can be {MAX_RUNS_PER_DAY} at the most.")
            } else {
                "Start it less often, or raise the limit.".to_owned()
            };
            self.warn(
                FindingKind::StartTime,
                None,
                format!(
                    "This start time comes up to {starts} times a day, and the limit on runs in \
                     one day is {lets}. After {lets} runs the workflow starts no more until the \
                     next day. {way_out}"
                ),
            );
        }
    }

    fn size(&mut self) {
        let rows = self.definition.outline();
        if rows.is_empty() {
            self.error(
                FindingKind::NoSteps,
                None,
                "This workflow has no steps yet. Add at least one.".to_owned(),
            );
        }
        let most = usize::try_from(MAX_STEPS).unwrap_or(usize::MAX);
        if rows.len() > most {
            self.error(
                FindingKind::TooManySteps,
                None,
                format!(
                    "This workflow has {} steps. The most Sovra allows is {MAX_STEPS}.",
                    rows.len()
                ),
            );
        }
        // Report the first step that sits too deep, not every step under it.
        if let Some(row) = rows.iter().find(|row| row.depth > MAX_DEPTH) {
            self.error(
                FindingKind::TooDeep,
                Some(row.step.id()),
                format!(
                    "Step {} sits inside too many \"If\" steps. The most Sovra allows inside \
                     one another is {MAX_DEPTH}.",
                    row.number
                ),
            );
        }
    }

    /// What every run must spend, set against what the workflow allows itself.
    /// A workflow that cannot fit never finishes: each run does its first
    /// steps, which may be the ones that cannot be put back, and is then
    /// stopped by a limit.
    fn fits_its_own_limits(&mut self) {
        let limits = self.definition.limits;
        let steps = &self.definition.steps;
        // Each try, question and wait starts one "step" of the limit.
        let started = span(steps, 0, &|step| match step {
            Step::Do(_) | Step::AskMeFirst(_) | Step::Wait(_) => (1, 1),
            Step::If(_) | Step::Stop(_) => (0, 0),
        });
        if started.least > u64::from(limits.max_steps) && limits.max_steps > 0 {
            self.error(
                FindingKind::Limits,
                None,
                format!(
                    "Every run of this workflow starts at least {} steps, and its limit on \
                     steps is {}, so no run can finish. Raise the limit, or take steps out.",
                    started.least, limits.max_steps
                ),
            );
        }
        // A wait for a length of time always takes that long. A wait until a
        // moment and a question may take anything up to their limit. One until
        // a moment that has no shorter limit than the run says nothing about
        // the others: the day decides (`dates.rs`).
        let waited = span(steps, 0, &|step| match step {
            Step::Wait(wait) => match wait.wait {
                WaitFor::Duration { ms } => (ms, ms),
                WaitFor::Until { at_most_ms, .. } if at_most_ms == limits.run_time_ms => (0, 0),
                WaitFor::Until { at_most_ms, .. } => (0, at_most_ms),
            },
            Step::AskMeFirst(ask) => (0, longest_answer_ms(ask)),
            Step::Do(_) | Step::If(_) | Step::Stop(_) => (0, 0),
        });
        if self.a_wait_is_too_long {
            // Already reported at the step, which is where to fix it.
        } else if waited.least > limits.run_time_ms {
            self.error(
                FindingKind::Waiting,
                None,
                format!(
                    "Every run of this workflow waits at least {}, longer than the {} one run \
                     may take, so no run can finish. Give the workflow more time, or its \
                     waits less.",
                    span_words(waited.least),
                    span_words(limits.run_time_ms)
                ),
            );
        } else if waited.most > limits.run_time_ms {
            self.warn(
                FindingKind::Waiting,
                None,
                format!(
                    "The waits in this workflow can add up to {}, longer than the {} one run \
                     may take. A run that waits that long is stopped by its time limit. Give \
                     the workflow more time, or its waits less.",
                    span_words(waited.most),
                    span_words(limits.run_time_ms)
                ),
            );
        }
    }

    /// Checks the steps of one sequence in order, and says whether the
    /// sequence always ends the run. `last` is true when nothing can run after
    /// this sequence: it is the workflow's own, or a branch of an **If** that
    /// is itself the last thing to run.
    fn sequence(
        &mut self,
        steps: &'a [Step],
        parent: Option<&str>,
        offset: usize,
        depth: usize,
        scope: &mut Scope<'a>,
        last: bool,
    ) -> bool {
        let mut ended_by: Option<String> = None;
        for (index, step) in steps.iter().enumerate() {
            let position = offset + index + 1;
            let number = parent.map_or_else(
                || position.to_string(),
                |parent| format!("{parent}.{position}"),
            );
            if let Some(stopper) = &ended_by {
                self.warn(
                    FindingKind::NeverRuns,
                    Some(step.id()),
                    format!(
                        "Step {number} can never run, because step {stopper} always ends the \
                         workflow first."
                    ),
                );
            }
            self.step_name(step.id(), &number);
            let previous = index.checked_sub(1).and_then(|before| steps.get(before));
            // The first step keeps a name that is used twice.
            if self.looked_for.as_ref() == Some(step.id()) && self.standing.is_none() {
                self.standing = Some(Standing {
                    step,
                    previous,
                    sure: scope.sure.clone(),
                });
            }
            let nothing_follows = last && index + 1 == steps.len();
            let (ends, gives) = match step {
                Step::Do(inner) => (false, self.do_step(inner, step, &number, previous, scope)),
                Step::AskMeFirst(inner) => {
                    self.ends_early_after_final(
                        scope,
                        &inner.id,
                        &number,
                        "a no, or no answer, at",
                        "Ask before",
                    );
                    (false, self.ask_step(inner, &number, scope))
                }
                Step::If(inner) => {
                    // An If gives nothing back, and the steps inside it may say so.
                    scope.give(&inner.id, Gives::Nothing);
                    self.seen.insert(&inner.id);
                    let ends = self.if_step(inner, &number, depth, scope, nothing_follows);
                    (ends, Gives::Nothing)
                }
                Step::Wait(inner) => {
                    match inner.wait {
                        WaitFor::Duration { .. } => {}
                        // A wait until a moment stops the run when its own
                        // limit comes first.
                        WaitFor::Until { .. } => self.ends_early_after_final(
                            scope,
                            &inner.id,
                            &number,
                            "a wait that runs out at",
                            "Wait for a length of time instead, or move the wait before",
                        ),
                    }
                    self.wait_step(inner, &number);
                    (false, Gives::Nothing)
                }
                Step::Stop(inner) => {
                    // A Stop with nothing after it ends nothing early.
                    if !nothing_follows {
                        self.ends_early_after_final(
                            scope,
                            &inner.id,
                            &number,
                            "the stop at",
                            "Move the stop before",
                        );
                    }
                    self.stop_step(inner, &number, scope);
                    (true, Gives::Nothing)
                }
            };
            if ends && ended_by.is_none() {
                ended_by = Some(number);
            }
            self.seen.insert(step.id());
            scope.give(step.id(), gives);
        }
        ended_by.is_some()
    }

    /// Reports a step that can end the run when a step that cannot be put
    /// back has already been done. `how` finishes "…and {how} step N would
    /// end the workflow there"; `fix` starts the way out.
    fn ends_early_after_final(
        &mut self,
        scope: &Scope<'a>,
        id: &StepId,
        number: &str,
        how: &str,
        fix: &str,
    ) {
        let Some((earlier_id, earlier)) = &scope.after_final else {
            return;
        };
        self.error_between(
            FindingKind::AfterFinal,
            id,
            earlier_id,
            format!(
                "Step {number} comes after step {earlier}, which cannot be put back, and {how} \
                 step {number} would end the workflow there with step {earlier} already done. \
                 {fix} step {earlier}, or split this into two workflows."
            ),
        );
    }

    fn step_name(&mut self, id: &'a StepId, number: &str) {
        if !is_short_name(id.as_str(), MAX_STEP_NAME_CHARS) {
            self.error(
                FindingKind::StepName,
                Some(id),
                format!(
                    "Sovra cannot use the name step {number} is saved under. Remove the step and \
                     add it again."
                ),
            );
        }
        if let Some(first) = self.everywhere.get(id).filter(|first| *first != number) {
            self.error(
                FindingKind::StepName,
                Some(id),
                format!(
                    "Step {number} is saved under the same name as step {first}, so Sovra cannot \
                     tell them apart. Remove step {number} and add it again."
                ),
            );
        }
    }

    fn do_step(
        &mut self,
        step: &'a DoStep,
        whole: &'a Step,
        number: &str,
        previous: Option<&'a Step>,
        scope: &mut Scope<'a>,
    ) -> Gives {
        let id = Some(&step.id);
        let spec = self.catalogue.get(&step.action);
        if spec.is_none() {
            let message = if connected_tool(&step.action).is_some() {
                format!(
                    "Step {number} uses an app that is not connected here, or something that app \
                     does not offer any more. Connect the app under Connections, or change step \
                     {number}."
                )
            } else {
                format!(
                    "Step {number} uses {}, which this Sovra does not have.",
                    in_quotes(step.action.as_str())
                )
            };
            self.error(FindingKind::UnknownAction, id, message);
        }
        if let Some(why) = self.catalogue.why_closed(&step.action) {
            self.error(
                FindingKind::NotAllowed,
                id,
                format!("Step {number} cannot run now. {why}"),
            );
        }
        if spec.is_some() && self.catalogue.is_undo_only(&step.action) {
            // It would be handed whatever this workflow says, where the step
            // it puts back hands it exactly what that step made.
            self.error(
                FindingKind::UndoOnlyAction,
                id,
                format!(
                    "Step {number} uses {}, which exists only to put another step back \
                     and cannot be a step of its own. Pick another action for step {number}, \
                     or remove it.",
                    in_quotes(step.action.as_str())
                ),
            );
        }
        if spec.is_some_and(|spec| spec.declared_class.is_none()) {
            self.warn(
                FindingKind::UndeclaredClass,
                id,
                format!(
                    "Sovra has not been told what {} does (step {number}), so it treats it \
                     as something that cannot be put back and that sends information out.",
                    in_quotes(step.action.as_str())
                ),
            );
        }
        if let Some(spec) = spec {
            self.connection(step, spec, number);
        }
        self.inputs(step, spec, number, scope);

        let class = class_as_written(spec, &step.inputs);
        if !class.may_repeat()
            && let Some((earlier_id, earlier)) = &scope.after_final
        {
            self.error_between(
                FindingKind::AfterFinal,
                &step.id,
                earlier_id,
                format!(
                    "Step {number} comes after step {earlier}, which cannot be put back. Only \
                     steps that read, or that are safe to repeat, may follow it. Move step \
                     {earlier} later, or split this into two workflows."
                ),
            );
        }
        let leaves = spec.is_some_and(ActionSpec::leaves_computer);
        let carried = if class == EffectClass::Final {
            Vec::new()
        } else {
            carried_out(self.definition, step)
        };
        if class.changes() || !carried.is_empty() {
            self.covered_by_its_own_answer(whole, number, previous);
        }
        if !carried.is_empty() {
            self.ask_shows_what_goes_out(step, spec, &carried, number, previous);
        }
        if class == EffectClass::Final {
            self.ask_comes_first(step, number, previous);
            scope
                .after_final
                .get_or_insert_with(|| (&step.id, number.to_owned()));
        }
        if leaves && self.definition.limits.budgets.sends_per_run == 0 {
            self.error(
                FindingKind::Limits,
                id,
                format!(
                    "Step {number} sends something out or looks something up on another \
                     computer, and this workflow's limit on that is 0, so step {number} can \
                     never run. Raise the limit, or remove the step."
                ),
            );
        }
        Gives::Result(spec.map_or_else(|| Shape::Record(BTreeMap::new()), ActionSpec::output_shape))
    }

    /// A yes covers exactly what the step after it will do, inputs and all.
    /// A step that takes one of its inputs from that same yes would make what
    /// was approved depend on the approval.
    fn covered_by_its_own_answer(&mut self, step: &Step, number: &str, previous: Option<&Step>) {
        let Some(asked) = own_question(previous) else {
            return;
        };
        if references_of(step)
            .iter()
            .any(|reference| reference.step == asked.id)
        {
            let theirs = self.everywhere.get(&asked.id).map_or_else(
                || REMOVED_STEP.to_owned(),
                |theirs| format!("step {theirs}"),
            );
            self.input = only_input_using(step, &asked.id);
            self.error_between(
                FindingKind::UsesOwnApproval,
                step.id(),
                &asked.id,
                format!(
                    "Step {number} uses the answer to {theirs}, the question that asks whether \
                     step {number} may go ahead. A yes covers exactly what step {number} will \
                     do, so that cannot depend on the answer. Take the answer out of step \
                     {number}."
                ),
            );
            self.input = None;
        }
    }

    /// A step that cannot be put back needs a yes-or-no question directly
    /// before it, and one that silence cannot get past. A choice or a form
    /// does not do: none of its answers is a yes.
    fn ask_comes_first(&mut self, step: &DoStep, number: &str, previous: Option<&Step>) {
        let id = Some(&step.id);
        let asked = match previous {
            Some(Step::AskMeFirst(asked)) => asked,
            Some(Step::Do(_) | Step::If(_) | Step::Wait(_) | Step::Stop(_)) | None => {
                self.error(
                    FindingKind::NeedsAskFirst,
                    id,
                    format!(
                        "Step {number} cannot be put back once it is done, so the step right \
                         before it must be an \"Ask me first\". Add one directly before step \
                         {number}."
                    ),
                );
                return;
            }
        };
        let asks_for = match asked.answer {
            AskKind::Approval => None,
            AskKind::Choice { .. } => Some("a choice"),
            AskKind::Form { .. } => Some("something to fill in"),
        };
        if let Some(asks_for) = asks_for {
            self.error(
                FindingKind::NeedsAskFirst,
                id,
                format!(
                    "Step {number} cannot be put back once it is done, so the step right before \
                     it must ask for a yes or a no. The step before it asks for {asks_for}, and \
                     no answer to that is a yes. Add an \"Ask me first\" that asks yes or no \
                     directly before step {number}."
                ),
            );
            return;
        }
        match asked.on_expiry {
            OnExpiry::Refuse | OnExpiry::AskSomeoneElse { .. } => {}
            OnExpiry::Skip => self.error(
                FindingKind::NeedsAskFirst,
                id,
                format!(
                    "Step {number} cannot be put back once it is done, and the question before \
                     it carries on when nobody answers. Set that question to stop the workflow \
                     when nobody answers."
                ),
            ),
        }
    }

    /// A look-up hands over what it asks for. One that asks for something an
    /// earlier step read goes out only after a yes to exactly that, so a letter
    /// that was read cannot decide what is sent on to somebody else.
    fn ask_shows_what_goes_out(
        &mut self,
        step: &DoStep,
        spec: Option<&ActionSpec>,
        carried: &[&StepId],
        number: &str,
        previous: Option<&Step>,
    ) {
        let asks = own_question(previous).is_some_and(|asked| match asked.on_expiry {
            OnExpiry::Refuse | OnExpiry::AskSomeoneElse { .. } => true,
            OnExpiry::Skip => false,
        });
        if asks {
            return;
        }
        let from: Vec<String> = carried
            .iter()
            .map(|earlier| {
                self.everywhere.get(earlier).map_or_else(
                    || REMOVED_STEP.to_owned(),
                    |number| format!("step {number}"),
                )
            })
            .collect();
        let to = spec
            .and_then(|spec| spec.sends_to.clone())
            .unwrap_or_else(|| "another computer".to_owned());
        self.error(
            FindingKind::CarriesOut,
            Some(&step.id),
            format!(
                "Step {number} gives {to} something from {}, so you have to see it before it \
                 goes out. Add an \"Ask me first\" that asks yes or no, and that stops the \
                 workflow when nobody answers, directly before step {number}.",
                from.join(" and "),
            ),
        );
    }

    fn connection(&mut self, step: &DoStep, spec: &ActionSpec, number: &str) {
        let message = match (spec.connection, step.connection) {
            (Some(needs), Some(names)) if needs != names => format!(
                "Step {number} works through {}, and the step names {}.",
                needs.words(),
                names.words()
            ),
            (Some(needs), None) => format!(
                "Step {number} works through {}, and the step does not say so.",
                needs.words()
            ),
            (None, Some(names)) => format!(
                "Step {number} names {}, and its action does not use one.",
                names.words()
            ),
            (Some(_), Some(_)) | (None, None) => return,
        };
        self.error(FindingKind::Connection, Some(&step.id), message);
    }

    fn inputs(
        &mut self,
        step: &'a DoStep,
        spec: Option<&ActionSpec>,
        number: &str,
        scope: &Scope<'a>,
    ) {
        let id = &step.id;
        for (name, input) in &step.inputs {
            self.input = Some(name.clone());
            self.one_input(id, name, input, spec, number, scope);
        }
        for (name, wanted) in spec.into_iter().flat_map(|spec| &spec.inputs) {
            if wanted.required && !step.inputs.contains_key(name) {
                self.input = Some(name.clone());
                self.error(
                    FindingKind::Input,
                    Some(id),
                    format!(
                        "Step {number} is missing its {}.",
                        in_quotes(&input_name(name, Some(wanted)))
                    ),
                );
            }
        }
        self.input = None;
    }

    /// Checks what a step gives for one input.
    fn one_input(
        &mut self,
        id: &StepId,
        name: &str,
        input: &Input,
        spec: Option<&ActionSpec>,
        number: &str,
        scope: &Scope<'a>,
    ) {
        if looks_like_a_secret_name(name) {
            self.error(
                FindingKind::SecretLooking,
                Some(id),
                format!(
                    "Step {number} is given something called {}. A workflow never \
                     holds a password or a key. Link the account instead.",
                    in_quotes(name)
                ),
            );
        }
        let given = self.input_shape(input, id, number, scope);
        let Some(spec) = spec else { return };
        let Some(wanted) = spec.inputs.get(name) else {
            self.error(
                FindingKind::Input,
                Some(id),
                format!(
                    "Step {number} gives {}, which its action does not take.",
                    in_quotes(name)
                ),
            );
            return;
        };
        // A place is written in the workflow. One that an earlier step
        // hands over could be set by whatever that step read.
        let worked_out = match input {
            Input::From(_) | Input::Template(_) => true,
            Input::Value(_) | Input::Blank { .. } => false,
        };
        if wanted.place.is_some() && worked_out {
            let what = place_noun(wanted);
            self.error(
                FindingKind::PlaceFromEarlierStep,
                Some(id),
                format!(
                    "Step {number} is given its {what} ({}) by an earlier step. Type \
                     or pick the {what} for step {number}; a {what} cannot come from an \
                     earlier step.",
                    in_quotes(&input_name(name, Some(wanted)))
                ),
            );
            return;
        }
        if wanted.rule == Some(TextRule::OwnForm) && worked_out {
            self.error(
                FindingKind::Input,
                Some(id),
                format!(
                    "Step {number} is given its {} by an earlier step. That is written in the \
                     app's own form, so write it in step {number} itself.",
                    in_quotes(&input_name(name, Some(wanted)))
                ),
            );
            return;
        }
        // What the AI is told to do is followed as it stands, and whoever wrote what a
        // step read may have written orders into it.
        if let Some(told) = ToldTheAi::by(&spec.name)
            && told.order == name
            && self.was_read.is_in(input)
        {
            self.error(
                FindingKind::ReadAsInstruction,
                Some(id),
                format!(
                    "Step {number} gives the AI something from a file, a folder or an app as \
                     its {}. {}",
                    told.order_words(spec),
                    told.instead(spec)
                ),
            );
            return;
        }
        let refusal = match (input, given) {
            (Input::Value(value), _) => wanted.refuses(value),
            (Input::From(_) | Input::Template(_), Some(given)) if given != wanted.shape => {
                Some(format!(
                    "it must be {} and it is {}",
                    wanted.shape.words(),
                    given.words()
                ))
            }
            // A blank is reported for what it is; what fills it in is
            // checked when it is filled in.
            (Input::From(_) | Input::Template(_) | Input::Blank { .. }, Some(_) | None) => None,
        };
        if let Some(why) = refusal {
            self.error(
                FindingKind::Input,
                Some(id),
                format!(
                    "Step {number} cannot use what it is given for {}: {why}.",
                    in_quotes(&input_name(name, Some(wanted)))
                ),
            );
        }
    }

    /// The kind of value an input will hold, when that can be told.
    fn input_shape(
        &mut self,
        input: &Input,
        id: &StepId,
        number: &str,
        scope: &Scope<'a>,
    ) -> Option<Shape> {
        match input {
            Input::Value(value) => Some(value.shape()),
            Input::From(reference) => self.reference(reference, id, number, scope),
            Input::Template(template) => {
                self.template(template, id, number, scope);
                Some(Shape::Text)
            }
            Input::Blank { ask } => {
                let ask = ask.trim();
                self.error(
                    FindingKind::Blank,
                    Some(id),
                    if ask.is_empty() {
                        format!("Step {number} still has a blank. Fill it in first.")
                    } else {
                        format!(
                            "Step {number} still has a blank: {} Fill it in first.",
                            in_quotes(ask)
                        )
                    },
                );
                None
            }
        }
    }

    /// The **If** two steps sit in opposite branches of, when they do: one of
    /// them never runs when the other does.
    fn apart_at(&self, one: &StepId, other: &StepId) -> Option<&'a StepId> {
        let (one, other) = (self.branches.get(one)?, self.branches.get(other)?);
        one.iter()
            .zip(other)
            .find(|(here, there)| here != there)
            .and_then(|((here, _), (there, _))| (here == there).then_some(*here))
    }

    /// Checks one use of an earlier result and returns its kind of value.
    fn reference(
        &mut self,
        reference: &Reference,
        id: &StepId,
        number: &str,
        scope: &Scope<'a>,
    ) -> Option<Shape> {
        let from = &reference.step;
        let Some(gives) = scope.sure.get(from) else {
            let other_branch = self
                .apart_at(id, from)
                .and_then(|branch| self.everywhere.get(branch));
            let message = match (self.everywhere.get(from), other_branch) {
                (Some(theirs), Some(branch)) => format!(
                    "Step {number} uses a result of step {theirs}, which is in the other \
                     branch of step {branch} and never runs when step {number} does. Use a \
                     step that runs before step {branch}."
                ),
                (Some(theirs), None) if self.seen.contains(from) => format!(
                    "Step {number} uses a result of step {theirs}, which only runs sometimes. \
                     Use a step that always runs before step {number}."
                ),
                (Some(theirs), None) if theirs == number => {
                    format!("Step {number} uses its own result, which it does not have yet.")
                }
                (Some(theirs), None) => format!(
                    "Step {number} uses a result of step {theirs}, which has not run yet at \
                     that point."
                ),
                (None, Some(_) | None) => format!(
                    "Step {number} uses a result of {REMOVED_STEP}. Use a step that runs before \
                     step {number}, or take it out."
                ),
            };
            self.error(FindingKind::Reference, Some(id), message);
            return None;
        };
        let theirs = self.everywhere.get(from).map_or_else(
            || REMOVED_STEP.to_owned(),
            |theirs| format!("step {theirs}"),
        );
        let called = self.called(reference).with_step(&theirs);
        let (found, gone_when_unanswered) = match gives.part(&reference.field) {
            Looked::GivesNothing => {
                self.error(
                    FindingKind::Reference,
                    Some(id),
                    format!(
                        "Step {number} uses a result of {theirs}, and that step gives nothing \
                         back."
                    ),
                );
                return None;
            }
            Looked::NoSuchPart => {
                self.error(
                    FindingKind::Reference,
                    Some(id),
                    format!("Step {number} uses {called}, and {theirs} does not give that back."),
                );
                return None;
            }
            Looked::There {
                shape,
                gone_when_unanswered,
            } => (shape, gone_when_unanswered),
        };
        if gone_when_unanswered {
            self.error(
                FindingKind::Reference,
                Some(id),
                format!(
                    "Step {number} uses {called}, but {theirs} carries on when nobody answers, \
                     and then there is nothing to use."
                ),
            );
        }
        Some(found.clone())
    }

    /// What the earlier result `reference` names is called.
    fn called(&self, reference: &Reference) -> Called {
        Called::of(
            MadeBy::step(self.steps.get(&reference.step).copied()),
            &reference.field,
        )
    }

    fn template(&mut self, template: &Template, id: &StepId, number: &str, scope: &Scope<'a>) {
        for part in &template.0 {
            match part {
                Part::Text(_) => {}
                Part::From(reference) => {
                    let shape = self.reference(reference, id, number, scope);
                    if let Some(shape) = shape.filter(|shape| !shape.is_plain()) {
                        self.error(
                            FindingKind::Reference,
                            Some(id),
                            format!(
                                "Step {number} puts {} into a sentence, and it is {}, not one \
                                 piece of text.",
                                self.called(reference).alone(),
                                shape.words()
                            ),
                        );
                    }
                }
            }
        }
    }

    fn ask_step(&mut self, step: &'a AskStep, number: &str, scope: &Scope<'a>) -> Gives {
        let id = Some(&step.id);
        let mut wrong = Vec::new();
        if step.question.says_nothing() {
            wrong.push(format!("Step {number} asks nothing. Write the question."));
        }
        match &step.answer {
            AskKind::Approval => {}
            AskKind::Choice { options } => {
                if options.len() < 2 {
                    wrong.push(format!(
                        "Step {number} needs at least two choices to pick from."
                    ));
                }
                if options.len() > MAX_ANSWER_PARTS {
                    wrong.push(format!(
                        "Step {number} offers {} choices. The most Sovra allows is \
                         {MAX_ANSWER_PARTS}.",
                        options.len()
                    ));
                }
                if options.iter().any(|option| option.trim().is_empty()) {
                    wrong.push(format!("Step {number} has a choice with no words."));
                }
                if let Some(twice) = first_repeat(options.iter().map(String::as_str)) {
                    wrong.push(format!(
                        "Step {number} offers the same choice twice ({}).",
                        in_quotes(twice)
                    ));
                }
            }
            AskKind::Form { fields } => {
                if fields.is_empty() {
                    wrong.push(format!("Step {number} asks for nothing to fill in."));
                }
                if fields.len() > MAX_ANSWER_PARTS {
                    wrong.push(format!(
                        "Step {number} asks for {} things. The most Sovra allows is \
                         {MAX_ANSWER_PARTS}.",
                        fields.len()
                    ));
                }
                for field in fields {
                    if !is_field_name(&field.name) {
                        // A person is never asked for the name: the step
                        // editor makes it. A file can hold one like this.
                        wrong.push(format!(
                            "Step {number} has a box Sovra cannot save an answer under, because \
                             of its name ({}). Change the words beside that box, and Sovra names \
                             it again. A name has small letters, digits, \"-\" and \"_\".",
                            in_quotes(&field.name)
                        ));
                    }
                    if field.label.trim().is_empty() {
                        wrong.push(format!("Step {number} has a box with no words beside it."));
                    }
                }
                if let Some(twice) = first_repeat(fields.iter().map(|field| field.name.as_str())) {
                    wrong.push(format!(
                        "Step {number} has two boxes with the same name ({}). Change the words \
                         beside one of them, and Sovra names it again.",
                        in_quotes(twice)
                    ));
                }
            }
        }
        wrong.extend(who_faults(&step.who, number, Asked::First));
        if let OnExpiry::AskSomeoneElse { who, .. } = &step.on_expiry {
            wrong.extend(who_faults(who, number, Asked::Instead));
        }
        for message in wrong {
            self.error(FindingKind::Question, id, message);
        }
        self.template(&step.question, &step.id, number, scope);

        let (second, passed_on) = match &step.on_expiry {
            OnExpiry::Refuse | OnExpiry::Skip => (0, false),
            OnExpiry::AskSomeoneElse {
                expires_after_ms, ..
            } => (*expires_after_ms, true),
        };
        let too_short = step.expires_after_ms == 0 || (passed_on && second == 0);
        let longest = step.expires_after_ms.max(second);
        if too_short {
            self.error(
                FindingKind::Waiting,
                id,
                format!("Step {number} gives no time to answer. Say how long to wait."),
            );
        } else if longest > MAX_WAIT_MS {
            self.error(
                FindingKind::Waiting,
                id,
                format!(
                    "Step {number} waits {} for an answer. The longest Sovra waits is {}.",
                    span_words(longest),
                    span_words(MAX_WAIT_MS)
                ),
            );
        } else {
            self.fits_in_the_run(longest_answer_ms(step), id, number);
        }

        let shape = step.answer.result_shape();
        let unanswered = match step.on_expiry {
            OnExpiry::Refuse | OnExpiry::AskSomeoneElse { .. } => None,
            OnExpiry::Skip => {
                let mut left = BTreeMap::from([(ANSWERED.to_owned(), Shape::YesNo)]);
                match step.answer {
                    AskKind::Approval => {
                        left.insert(APPROVED.to_owned(), Shape::YesNo);
                    }
                    AskKind::Choice { .. } | AskKind::Form { .. } => {}
                }
                Some(Shape::Record(left))
            }
        };
        Gives::Answer { shape, unanswered }
    }

    fn fits_in_the_run(&mut self, wait_ms: u64, id: Option<&StepId>, number: &str) {
        let run_ms = self.definition.limits.run_time_ms;
        if wait_ms > run_ms {
            self.a_wait_is_too_long = true;
            self.error(
                FindingKind::Waiting,
                id,
                format!(
                    "Step {number} may wait {}, longer than the {} one run of this workflow \
                     may take. Give the workflow more time, or the step less.",
                    span_words(wait_ms),
                    span_words(run_ms)
                ),
            );
        }
    }

    fn if_step(
        &mut self,
        step: &'a IfStep,
        number: &str,
        depth: usize,
        scope: &mut Scope<'a>,
        last: bool,
    ) -> bool {
        let id = &step.id;
        let left = self.reference(&step.left, id, number, scope);
        let right =
            |checker: &mut Self, value: &Input| checker.input_shape(value, id, number, scope);
        let fault = match &step.test {
            Comparison::IsEmpty => None,
            Comparison::Equals { value } => {
                let right = right(self, value);
                match (&left, &right) {
                    (Some(left), Some(right)) if left != right => Some(format!(
                        "it compares {} with {}, and both sides must be the same kind of thing",
                        left.words(),
                        right.words()
                    )),
                    (Some(_) | None, Some(_) | None) => None,
                }
            }
            Comparison::Contains { value } => {
                let right = right(self, value);
                match (&left, &right) {
                    (Some(Shape::Text), Some(Shape::Text)) => None,
                    (Some(Shape::List(of)), Some(right)) if **of == *right => None,
                    (Some(left), Some(right)) => Some(format!(
                        "it asks whether {} contains {}, which Sovra cannot look for. Text can \
                         contain text, and a list can contain one of its own kind of item",
                        left.words(),
                        right.words()
                    )),
                    (Some(_) | None, Some(_) | None) => None,
                }
            }
            Comparison::IsMoreThan { value } => {
                let right = right(self, value);
                match (&left, &right) {
                    (Some(Shape::Number), Some(Shape::Number)) => None,
                    (Some(left), Some(right)) => Some(format!(
                        "it asks whether {} is more than {}, and both sides must be numbers",
                        left.words(),
                        right.words()
                    )),
                    (Some(_) | None, Some(_) | None) => None,
                }
            }
            Comparison::IsOneOf { values } => match &left {
                _ if values.is_empty() => {
                    Some("it has nothing to compare with. Add at least one value".to_owned())
                }
                Some(left) if values.iter().any(|value| !value.fits(left)) => Some(format!(
                    "it compares {} with a list that holds another kind of thing",
                    left.words()
                )),
                Some(_) | None => None,
            },
        };
        if let Some(fault) = fault {
            self.error(
                FindingKind::Comparison,
                Some(id),
                format!("Step {number} cannot be checked: {fault}."),
            );
        }
        if step.then.is_empty() && step.otherwise.is_empty() {
            self.warn(
                FindingKind::EmptyIf,
                Some(id),
                format!(
                    "Step {number} does nothing whichever way it goes. Add a step under it, or \
                     remove it."
                ),
            );
        }
        // Past any depth Sovra accepts, which `size` has already reported.
        if depth >= MAX_READ_DEPTH {
            return false;
        }
        // Each branch starts from what was true before the If and leaves the
        // scope as it found it. What happened inside a branch is not certain
        // afterwards, except that a step that cannot be put back may have run.
        let before = scope.after_final.clone();
        let mark = scope.added.len();
        let then_ends = self.sequence(&step.then, Some(number), 0, depth + 1, scope, last);
        let then_final = std::mem::replace(&mut scope.after_final, before.clone());
        scope.leave(mark);
        let otherwise_ends = self.sequence(
            &step.otherwise,
            Some(number),
            step.then.len(),
            depth + 1,
            scope,
            last,
        );
        let otherwise_final = std::mem::replace(&mut scope.after_final, before);
        scope.leave(mark);
        if scope.after_final.is_none() {
            scope.after_final = then_final.or(otherwise_final);
        }
        then_ends && otherwise_ends
    }

    fn wait_step(&mut self, step: &WaitStep, number: &str) {
        let id = Some(&step.id);
        let longest = match step.wait {
            WaitFor::Duration { ms } => ms,
            WaitFor::Until { at_most_ms, .. } => at_most_ms,
        };
        if longest == 0 {
            self.error(
                FindingKind::Waiting,
                id,
                format!("Step {number} waits no time at all. Say how long to wait."),
            );
        } else if longest > MAX_WAIT_MS {
            self.error(
                FindingKind::Waiting,
                id,
                format!(
                    "Step {number} waits {}. The longest Sovra waits is {}.",
                    span_words(longest),
                    span_words(MAX_WAIT_MS)
                ),
            );
        } else {
            self.fits_in_the_run(longest, id, number);
        }
    }

    fn stop_step(&mut self, step: &StopStep, number: &str, scope: &Scope<'a>) {
        self.template(&step.message, &step.id, number, scope);
    }
}

/// What a person calls the place an input names: "folder" for the location
/// of one, "place" for any other.
pub(super) fn place_noun(input: &InputSpec) -> &'static str {
    match input.rule {
        Some(TextRule::FolderLocation) => "folder",
        Some(TextRule::FileName | TextRule::EmailAddress | TextRule::OwnForm) | None => "place",
    }
}

/// The longest a question may wait for its answer, a second round included.
fn longest_answer_ms(step: &AskStep) -> u64 {
    let second = match &step.on_expiry {
        OnExpiry::Refuse | OnExpiry::Skip => 0,
        OnExpiry::AskSomeoneElse {
            expires_after_ms, ..
        } => *expires_after_ms,
    };
    step.expires_after_ms.saturating_add(second)
}

/// The least and the most a run can spend of something on its way through.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Spent {
    least: u64,
    most: u64,
}

impl Spent {
    const NOTHING: Self = Self { least: 0, most: 0 };

    fn then(self, (least, most): (u64, u64)) -> Self {
        Self {
            least: self.least.saturating_add(least),
            most: self.most.saturating_add(most),
        }
    }

    fn after(self, earlier: Self) -> Self {
        earlier.then((self.least, self.most))
    }

    /// Either of two ways through.
    fn or(one: Option<Self>, other: Option<Self>) -> Option<Self> {
        match (one, other) {
            (Some(one), Some(other)) => Some(Self {
                least: one.least.min(other.least),
                most: one.most.max(other.most),
            }),
            (Some(only), None) | (None, Some(only)) => Some(only),
            (None, None) => None,
        }
    }
}

/// What the ways through one list of steps spend.
struct Ways {
    /// The ways that come out at the end of the list. `None` when every way
    /// ends the run inside it.
    through: Option<Spent>,
    /// The ways that end the run at a **Stop** inside the list.
    stopped: Option<Spent>,
}

/// What a run spends of `cost` over every way through `steps`. A way ends
/// where the list ends or at a **Stop**, whichever it meets first.
fn span(steps: &[Step], depth: usize, cost: &impl Fn(&Step) -> (u64, u64)) -> Spent {
    let ways = ways(steps, depth, cost);
    Spent::or(ways.through, ways.stopped).unwrap_or(Spent::NOTHING)
}

fn ways(steps: &[Step], depth: usize, cost: &impl Fn(&Step) -> (u64, u64)) -> Ways {
    let mut through = Some(Spent::NOTHING);
    let mut stopped = None;
    for step in steps {
        // Nothing after an unavoidable Stop is ever reached.
        let Some(so_far) = through else { break };
        match step {
            Step::Do(_) | Step::AskMeFirst(_) | Step::Wait(_) => {
                through = Some(so_far.then(cost(step)));
            }
            Step::Stop(_) => {
                stopped = Spent::or(stopped, Some(so_far));
                through = None;
            }
            // Past the depth the checker follows, an If is left out.
            Step::If(_) if depth >= MAX_READ_DEPTH => {}
            Step::If(inner) => {
                let then = ways(&inner.then, depth + 1, cost);
                let otherwise = ways(&inner.otherwise, depth + 1, cost);
                let from_here = |spent: Option<Spent>| spent.map(|spent| spent.after(so_far));
                stopped = Spent::or(
                    stopped,
                    Spent::or(from_here(then.stopped), from_here(otherwise.stopped)),
                );
                through = Spent::or(from_here(then.through), from_here(otherwise.through));
            }
        }
    }
    Ways { through, stopped }
}

/// When the people of one list are asked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Asked {
    First,
    /// When nobody has answered in time.
    Instead,
}

fn who_faults(who: &[Who], number: &str, asked: Asked) -> Vec<String> {
    let mut wrong = Vec::new();
    if who.is_empty() {
        wrong.push(match asked {
            Asked::First => format!("Step {number} does not say who may answer."),
            Asked::Instead => format!("Step {number} does not say who to ask instead."),
        });
    }
    let nameless = who.iter().any(|who| match who {
        Who::Me => false,
        Who::Person { name } => name.trim().is_empty(),
    });
    if nameless {
        wrong.push(match asked {
            Asked::First => {
                format!("Step {number} names someone to answer and leaves the name empty.")
            }
            Asked::Instead => format!(
                "Step {number} asks someone else instead and leaves the name of that person empty."
            ),
        });
    }
    if let Some(twice) = first_repeat(who.iter().map(Who::words)) {
        wrong.push(format!(
            "Step {number} names the same person twice{} ({}).",
            match asked {
                Asked::First => "",
                Asked::Instead => " to ask instead",
            },
            in_quotes(twice)
        ));
    }
    wrong
}

/// The first item that appears a second time.
fn first_repeat<'t>(items: impl Iterator<Item = &'t str>) -> Option<&'t str> {
    let mut seen = BTreeSet::new();
    items.into_iter().find(|item| !seen.insert(*item))
}

/// Whether a thing a question asks for can be saved as `name`.
pub(super) fn is_field_name(name: &str) -> bool {
    is_short_name(name, MAX_FIELD_NAME_CHARS) && name != ANSWERED
}

/// Small letters, digits, "-" and "_", between one and `most` of them.
fn is_short_name(name: &str, most: usize) -> bool {
    !name.is_empty()
        && name.len() <= most
        && name
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || b"-_".contains(&byte))
}

pub(super) fn looks_like_a_secret_name(name: &str) -> bool {
    const WORDS: [&str; 9] = [
        "password",
        "passwd",
        "passphrase",
        "secret",
        "token",
        "apikey",
        "api_key",
        "private_key",
        "credential",
    ];
    let name = name.to_lowercase().replace('-', "_");
    WORDS.iter().any(|word| name.contains(word))
}

/// Whether `text` holds something shaped like a key a service hands out, or a
/// password a person wrote after a word that names one. A workflow names the
/// kind of connection it needs and never the key itself.
///
/// A key is looked for wherever it sits: after "key=", inside brackets or
/// quotes, in any mix of capitals, and inside a web address. A password has
/// no shape, so it is looked for by its name: see `passwords.rs`.
fn looks_like_a_secret(text: &str) -> bool {
    if text.contains("-----BEGIN") {
        return true;
    }
    // ASCII only, so every position in one is the same position in the other.
    let lowered = text.to_ascii_lowercase();
    holds_a_key(text, &lowered)
        || holds_a_bearer(text, &lowered)
        || holds_a_login(&lowered)
        || passwords::holds_a_password(text, &lowered)
}

/// The shortest thing Sovra takes for a key.
const KEY_CHARS: usize = 16;

/// The run of letters, digits, "-", "_" and "." that `text` starts with.
fn token(text: &str) -> &str {
    let end = text
        .find(|letter: char| !(letter.is_ascii_alphanumeric() || "-_.".contains(letter)))
        .unwrap_or(text.len());
    text.get(..end).unwrap_or(text)
}

/// Whether the character before `at` is a letter or a digit: the text there is
/// the middle of a word and not the start of something.
fn mid_word(text: &str, at: usize) -> bool {
    text.get(..at)
        .and_then(|before| before.chars().next_back())
        .is_some_and(char::is_alphanumeric)
}

/// A key by the way it starts. Written exactly as the service writes it, the
/// start is enough. In another mix of capitals it must also hold a digit, so
/// that an ordinary long word is not taken for one.
fn holds_a_key(text: &str, lowered: &str) -> bool {
    /// Each as the service writes it, and in small letters.
    const STARTS: [(&str, &str); 10] = [
        ("sk-", "sk-"),
        ("ghp_", "ghp_"),
        ("gho_", "gho_"),
        ("github_pat_", "github_pat_"),
        ("xoxb-", "xoxb-"),
        ("xoxp-", "xoxp-"),
        ("AKIA", "akia"),
        ("AIza", "aiza"),
        ("eyJ", "eyj"),
        ("glpat-", "glpat-"),
    ];
    // Most of what a workflow holds is a name or a word, too short for a key.
    if text.len() < KEY_CHARS {
        return false;
    }
    STARTS.iter().any(|(start, small)| {
        lowered.match_indices(small).any(|(at, _)| {
            let found = token(text.get(at..).unwrap_or(""));
            !mid_word(lowered, at)
                && found.len() >= KEY_CHARS
                && (found.starts_with(start) || found.bytes().any(|byte| byte.is_ascii_digit()))
        })
    })
}

/// "Bearer" and then a long token, in any mix of capitals.
fn holds_a_bearer(text: &str, lowered: &str) -> bool {
    const WORD: &str = "bearer";
    lowered.match_indices(WORD).any(|(at, _)| {
        let rest = text.get(at + WORD.len()..).unwrap_or("");
        let after = rest.trim_start();
        let found = after.split_whitespace().next().unwrap_or("");
        let as_written = text
            .get(at..)
            .is_some_and(|here| here.starts_with("Bearer"));
        !mid_word(lowered, at)
            && after.len() < rest.len()
            && found.len() >= KEY_CHARS
            && (as_written || found.bytes().any(|byte| byte.is_ascii_digit()))
    })
}

/// A web address that carries a login: a name and password before the "@", or
/// a password, key or token among the things after the "?".
fn holds_a_login(lowered: &str) -> bool {
    lowered.match_indices("://").any(|(at, mark)| {
        let address = lowered.get(at + mark.len()..).unwrap_or("");
        let address = address.split_whitespace().next().unwrap_or("");
        let host_end = address.find(['/', '?', '#']).unwrap_or(address.len());
        let (host, rest) = address.split_at(host_end);
        let in_host = host
            .rsplit_once('@')
            .and_then(|(login, _)| login.split_once(':'))
            .is_some_and(|(_, password)| !password.is_empty());
        let in_rest = rest.split(['?', '&', '#', ';']).any(|part| {
            part.split_once('=')
                .is_some_and(|(name, value)| looks_like_a_secret_name(name) && value.len() >= 8)
        });
        in_host || in_rest
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Timestamp;
    use crate::connection_catalogue::CatalogueKind;
    use crate::workflows::definition::{
        ConnectionKind, FieldKind, FormField, Limits, Number, Value, WorkflowId,
    };
    use crate::workflows::start_time::{ClockTime, StartTime};
    use crate::workflows::testing::{
        approval, asked_first, catalogue, invoices, morning, morning_with_a_yes, one_step,
        only_step,
    };

    /// The kind of each finding, the input it is about, and what it says.
    fn about(definition: &Definition) -> Vec<(FindingKind, Option<String>, String)> {
        check(definition, &catalogue())
            .findings
            .into_iter()
            .map(|finding| (finding.kind, finding.input, finding.message))
            .collect()
    }

    #[test]
    fn each_field_with_text_that_may_not_be_there_has_a_finding_of_its_own() {
        let mut definition = one_step("mail.move");
        for (input, words) in [("label", "Pa\u{200B}id"), ("subject", "Invoice\u{200B} 12")] {
            do_step(&mut definition, 0)
                .inputs
                .insert(input.to_owned(), fixed(words));
        }
        let says = |input: &str| {
            (
                FindingKind::HiddenCharacters,
                Some(input.to_owned()),
                format!(
                    "The \"{input}\" of step 1 holds characters that do not show, so what you \
                     read is not all there is. Type those words again."
                ),
            )
        };
        assert_eq!(about(&definition), [says("label"), says("subject")]);
    }

    #[test]
    fn findings_come_step_by_step_and_field_by_field() {
        let mut definition = one_step("mail.move");
        definition
            .steps
            .push(renamed(only_step("mail.move"), "again"));
        for at in 0..2 {
            for input in ["subject", "label"] {
                do_step(&mut definition, at)
                    .inputs
                    .insert(input.to_owned(), fixed("Pa\u{200B}id"));
            }
        }
        let order: Vec<(Option<StepId>, Option<String>)> = check(&definition, &catalogue())
            .findings
            .into_iter()
            .filter(|finding| finding.kind == FindingKind::HiddenCharacters)
            .map(|finding| (finding.step, finding.input))
            .collect();
        let expected = [
            ("only", "label"),
            ("only", "subject"),
            ("again", "label"),
            ("again", "subject"),
        ]
        .map(|(step, input)| (Some(StepId::from(step)), Some(input.to_owned())));
        assert_eq!(order, expected);
    }

    #[test]
    fn a_short_list_names_every_kind_and_every_step_before_it_repeats_one() {
        let of = |kind: FindingKind, step: &str, input: &str| Finding {
            severity: Severity::Error,
            kind,
            step: Some(StepId::from(step)),
            other: None,
            input: Some(input.to_owned()),
            message: format!("{step} {input}"),
        };
        let hidden = |step: &str, input: &str| of(FindingKind::HiddenCharacters, step, input);
        let shown = |findings: &[Finding], room: usize| -> Vec<String> {
            that_fit(findings, room)
                .into_iter()
                .map(|finding| finding.message.clone())
                .collect()
        };
        // One step with one fault in six fields, and what comes after it.
        let mut findings: Vec<Finding> = ["1", "2", "3", "4", "5", "6"]
            .map(|input| hidden("a", input))
            .to_vec();
        findings.push(hidden("b", "1"));
        findings.push(of(FindingKind::Input, "b", "2"));
        findings.push(of(FindingKind::Blank, "c", "1"));
        assert_eq!(shown(&findings, 5), ["a 1", "a 2", "b 1", "b 2", "c 1"]);
        assert_eq!(shown(&findings, 3), ["a 1", "b 2", "c 1"]);
        assert_eq!(shown(&findings, 0), [] as [&str; 0]);
        // One fault on many steps leaves room for another kind as well.
        let mut findings: Vec<Finding> = ["a", "b", "c", "d", "e", "f"]
            .map(|step| hidden(step, "1"))
            .to_vec();
        findings.push(of(FindingKind::Input, "g", "1"));
        assert_eq!(shown(&findings, 3), ["a 1", "b 1", "g 1"]);
        // With room for all of them, all of them come, as they came.
        let all: Vec<String> = findings
            .iter()
            .map(|finding| finding.message.clone())
            .collect();
        assert_eq!(shown(&findings, 7), all);
    }

    #[test]
    fn a_name_the_action_does_not_take_is_never_repeated_as_a_fields_name() {
        let key = "sk-live-4f9a8b7c6d5e4f3a2b1c";
        let mut definition = one_step("mail.move");
        do_step(&mut definition, 0)
            .inputs
            .insert(key.to_owned(), fixed("x"));
        let secret: Vec<_> = about(&definition)
            .into_iter()
            .filter(|(kind, ..)| *kind == FindingKind::SecretLooking)
            .collect();
        assert_eq!(
            secret,
            [(
                FindingKind::SecretLooking,
                Some(key.to_owned()),
                "Step 1 holds text that looks like a password or a key. A workflow never holds \
                 one. Link the account instead."
                    .to_owned()
            )]
        );
    }

    #[test]
    fn a_finding_that_is_about_no_input_names_none() {
        let key = "sk-live-4f9a8b7c6d5e4f3a2b1c";
        let ghost = || Input::From(Reference::new("ghost", ["label"]));
        // In a question, in what an If looks at and compares with, and beside
        // a step that has an input called "label".
        let mut definition = invoices();
        definition.title = key.to_owned();
        definition
            .editor
            .notes
            .insert(StepId::from("read"), key.to_owned());
        let Step::If(branch) = &mut definition.steps[1] else {
            panic!("expected an If");
        };
        branch.test = Comparison::Equals { value: ghost() };
        let Step::AskMeFirst(asks) = &mut branch.then[0] else {
            panic!("expected a question");
        };
        asks.question = Template(vec![Part::From(Reference::new("ghost", ["label"]))]);
        definition.limits.max_steps = 0;
        let found = about(&definition);
        for kind in [
            FindingKind::SecretLooking,
            FindingKind::Reference,
            FindingKind::Limits,
        ] {
            assert!(found.iter().any(|(is, ..)| *is == kind), "{kind:?}");
        }
        for (kind, input, message) in found {
            assert_eq!(input, None, "{kind:?}: {message}");
        }
        // It is left out of the saved form then, and written when it is known.
        let saved = |definition: &Definition| {
            let report = check(definition, &catalogue());
            serde_json::to_value(&report.findings[0]).unwrap()
        };
        assert!(saved(&definition).get("input").is_none());
        let mut definition = one_step("mail.move");
        do_step(&mut definition, 0).inputs.remove("label");
        assert_eq!(saved(&definition)["input"], "label");
    }

    #[test]
    fn a_step_that_uses_the_answer_to_its_own_question_names_the_field_that_does() {
        let own = || Input::From(Reference::new("ask", ["approved"]));
        let inputs = |used: &[&str]| -> Vec<Option<String>> {
            let mut definition = asked_first("message.send");
            for input in used {
                do_step(&mut definition, 1)
                    .inputs
                    .insert((*input).to_owned(), own());
            }
            check(&definition, &catalogue())
                .findings
                .into_iter()
                .filter(|finding| finding.kind == FindingKind::UsesOwnApproval)
                .map(|finding| finding.input)
                .collect()
        };
        assert_eq!(inputs(&["text"]), [Some("text".to_owned())]);
        // One finding for the step, and no one field to send a person to.
        assert_eq!(inputs(&["text", "to"]), [None]);
    }

    fn messages(definition: &Definition) -> Vec<String> {
        check(definition, &catalogue())
            .findings
            .into_iter()
            .map(|finding| finding.message)
            .collect()
    }

    fn do_step(definition: &mut Definition, at: usize) -> &mut DoStep {
        match &mut definition.steps[at] {
            Step::Do(step) => step,
            other => panic!("expected a Do step, got {other:?}"),
        }
    }

    fn ask_step(definition: &mut Definition, at: usize) -> &mut AskStep {
        match &mut definition.steps[at] {
            Step::AskMeFirst(step) => step,
            other => panic!("expected an Ask me first step, got {other:?}"),
        }
    }

    fn renamed(mut step: Step, id: &str) -> Step {
        match &mut step {
            Step::Do(step) => step.id = StepId::from(id),
            Step::AskMeFirst(step) => step.id = StepId::from(id),
            Step::If(step) => step.id = StepId::from(id),
            Step::Wait(step) => step.id = StepId::from(id),
            Step::Stop(step) => step.id = StepId::from(id),
        }
        step
    }

    fn fixed(text: &str) -> Input {
        Input::Value(Value::text(text))
    }

    /// Workflows the checker refuses, each with the kind of the finding and
    /// exactly what the person is told.
    fn refused() -> Vec<(&'static str, Definition, FindingKind, &'static str)> {
        let mut corpus = Vec::new();
        let mut add =
            |what, definition, kind, message| corpus.push((what, definition, kind, message));

        let mut definition = invoices();
        definition.schema_version = 2;
        add(
            "a newer format",
            definition,
            FindingKind::Format,
            "This workflow was made with a newer Sovra (format 2). This Sovra reads format 1.",
        );

        let mut definition = invoices();
        definition.id = WorkflowId::from("My Invoices");
        add(
            "a short name with spaces",
            definition,
            FindingKind::Names,
            "Sovra cannot use the name this workflow is saved under. Make a new workflow in its \
             place.",
        );

        let mut definition = invoices();
        definition.title = "  ".to_owned();
        add(
            "no name",
            definition,
            FindingKind::Names,
            "Give this workflow a name.",
        );

        let mut definition = invoices();
        definition.steps.clear();
        add(
            "no steps",
            definition,
            FindingKind::NoSteps,
            "This workflow has no steps yet. Add at least one.",
        );

        let mut definition = one_step("notify.show");
        for index in 0..200 {
            definition
                .steps
                .push(renamed(only_step("notify.show"), &format!("s{index}")));
        }
        add(
            "too many steps",
            definition,
            FindingKind::TooManySteps,
            "This workflow has 201 steps. The most Sovra allows is 200.",
        );

        let mut definition = invoices();
        let mut inner = vec![renamed(only_step("notify.show"), "deep")];
        for level in 0..6 {
            inner = vec![Step::If(IfStep {
                id: StepId::from(format!("level{level}").as_str()),
                left: Reference::new("read", ["total"]),
                test: Comparison::IsEmpty,
                then: inner,
                otherwise: Vec::new(),
            })];
        }
        definition.steps.extend(inner);
        add(
            "too many Ifs inside one another",
            definition,
            FindingKind::TooDeep,
            "Step 4.1.1.1.1.1.1 sits inside too many \"If\" steps. The most Sovra allows inside \
             one another is 5.",
        );

        let mut definition = invoices();
        do_step(&mut definition, 2).id = StepId::from("read");
        add(
            "two steps with one name",
            definition,
            FindingKind::StepName,
            "Step 3 is saved under the same name as step 1, so Sovra cannot tell them apart. \
             Remove step 3 and add it again.",
        );

        let mut definition = invoices();
        do_step(&mut definition, 2).id = StepId::from("File It!");
        add(
            "a step name with spaces",
            definition,
            FindingKind::StepName,
            "Sovra cannot use the name step 3 is saved under. Remove the step and add it again.",
        );

        let mut definition = one_step("weather.today");
        do_step(&mut definition, 0).action = ActionName::from("nobody.knows");
        add(
            "an action this Sovra does not have",
            definition,
            FindingKind::UnknownAction,
            "Step 1 uses \"nobody.knows\", which this Sovra does not have.",
        );

        let mut definition = invoices();
        do_step(&mut definition, 0).inputs.clear();
        add(
            "a missing input",
            definition,
            FindingKind::Input,
            "Step 1 is missing its \"label\".",
        );

        let mut definition = invoices();
        do_step(&mut definition, 0)
            .inputs
            .insert("colour".to_owned(), fixed("red"));
        add(
            "an input the action does not take",
            definition,
            FindingKind::Input,
            "Step 1 gives \"colour\", which its action does not take.",
        );

        let mut definition = invoices();
        do_step(&mut definition, 0)
            .inputs
            .insert("label".to_owned(), Input::Value(Value::number(7)));
        add(
            "a number where text is wanted",
            definition,
            FindingKind::Input,
            "Step 1 cannot use what it is given for \"label\": it must be text and it is a \
             number.",
        );

        let mut definition = invoices();
        do_step(&mut definition, 2).inputs.insert(
            "label".to_owned(),
            Input::From(Reference::new("read", ["total"])),
        );
        add(
            "an earlier number where text is wanted",
            definition,
            FindingKind::Input,
            "Step 3 cannot use what it is given for \"label\": it must be text and it is a \
             number.",
        );

        let mut definition = one_step("files.move");
        do_step(&mut definition, 0)
            .inputs
            .insert("name".to_owned(), fixed("../../etc/passwd"));
        add(
            "a file name that names a folder",
            definition,
            FindingKind::Input,
            "Step 1 cannot use what it is given for \"name\": a file name may not be empty or \
             name a folder.",
        );

        let mut definition = invoices();
        do_step(&mut definition, 2).inputs.insert(
            "subject".to_owned(),
            Input::From(Reference::new("ghost", ["subject"])),
        );
        add(
            "a result of a step that is not there",
            definition,
            FindingKind::Reference,
            "Step 3 uses a result of a step that was removed. Use a step that runs before step 3, \
             or take it out.",
        );

        // Who a message goes to is a place, and a place is written in the
        // workflow: here it would be whatever the weather service sent back.
        let mut definition = asked_first("message.send");
        definition.steps.insert(0, only_step("weather.today"));
        definition.steps[0] = renamed(definition.steps[0].clone(), "weather");
        do_step(&mut definition, 2).inputs.insert(
            "to".to_owned(),
            Input::From(Reference::new("weather", ["summary"])),
        );
        add(
            "who a message goes to, taken from an earlier step",
            definition,
            FindingKind::PlaceFromEarlierStep,
            "Step 3 is given its place (\"to\") by an earlier step. Type or pick the place for \
             step 3; a place cannot come from an earlier step.",
        );

        // The same in text built round what an earlier step gave back.
        let mut definition = one_step("files.move");
        definition.steps.insert(0, only_step("weather.today"));
        definition.steps[0] = renamed(definition.steps[0].clone(), "weather");
        do_step(&mut definition, 1).inputs.insert(
            "folder".to_owned(),
            Input::Template(Template(vec![
                Part::Text("Archive/".to_owned()),
                Part::From(Reference::new("weather", ["summary"])),
            ])),
        );
        add(
            "a folder built from what an earlier step gave back",
            definition,
            FindingKind::PlaceFromEarlierStep,
            "Step 2 is given its place (\"folder\") by an earlier step. Type or pick the place \
             for step 2; a place cannot come from an earlier step.",
        );

        let mut definition = invoices();
        do_step(&mut definition, 0).inputs.insert(
            "label".to_owned(),
            Input::From(Reference::new("file", ["moved"])),
        );
        add(
            "a result of a later step",
            definition,
            FindingKind::Reference,
            "Step 1 uses a result of step 3, which has not run yet at that point.",
        );

        let mut definition = invoices();
        do_step(&mut definition, 2).inputs.insert(
            "subject".to_owned(),
            Input::From(Reference::new("approve", ["approved"])),
        );
        add(
            "a result of a step inside an If",
            definition,
            FindingKind::Reference,
            "Step 3 uses a result of step 2.1, which only runs sometimes. Use a step that \
             always runs before step 3.",
        );

        let mut definition = invoices();
        do_step(&mut definition, 2).inputs.insert(
            "subject".to_owned(),
            Input::From(Reference::new("large", [])),
        );
        add(
            "a result of a step that gives nothing back",
            definition,
            FindingKind::Reference,
            "Step 3 uses a result of step 2, and that step gives nothing back.",
        );

        let mut definition = invoices();
        do_step(&mut definition, 2).inputs.insert(
            "subject".to_owned(),
            Input::From(Reference::new("read", ["due_date"])),
        );
        add(
            "a part of a result that is not there",
            definition,
            FindingKind::Reference,
            "Step 3 uses the due date from step 1, and step 1 does not give that back.",
        );

        let mut definition = asked_first("notify.show");
        let ask = ask_step(&mut definition, 0);
        ask.answer = AskKind::Choice {
            options: vec!["Red".to_owned(), "Blue".to_owned()],
        };
        ask.on_expiry = OnExpiry::Skip;
        do_step(&mut definition, 1).inputs.insert(
            "message".to_owned(),
            Input::From(Reference::new("ask", ["choice"])),
        );
        add(
            "an answer that may never be given",
            definition,
            FindingKind::Reference,
            "Step 2 uses the choice from step 1, but step 1 carries on when nobody answers, \
             and then there is nothing to use.",
        );

        let mut definition = morning_with_a_yes();
        definition.steps.pop();
        definition.steps.push(Step::Stop(StopStep {
            id: StepId::from("end"),
            message: Template(vec![Part::From(Reference::new("weather", []))]),
        }));
        add(
            "a whole result put into a sentence",
            definition,
            FindingKind::Reference,
            "Step 4 puts the result into a sentence, and it is a group of details, not one \
             piece of text.",
        );

        let mut definition = invoices();
        let Step::If(step) = &mut definition.steps[1] else {
            panic!("expected an If");
        };
        step.left = Reference::new("read", ["sender"]);
        add(
            "text compared as a number",
            definition,
            FindingKind::Comparison,
            "Step 2 cannot be checked: it asks whether text is more than a number, and both \
             sides must be numbers.",
        );

        let mut definition = invoices();
        let Step::If(step) = &mut definition.steps[1] else {
            panic!("expected an If");
        };
        step.test = Comparison::IsOneOf {
            values: vec![Value::Number(Number::from(1)), Value::text("two")],
        };
        add(
            "a list of mixed things to compare with",
            definition,
            FindingKind::Comparison,
            "Step 2 cannot be checked: it compares a number with a list that holds another \
             kind of thing.",
        );

        let mut definition = invoices();
        do_step(&mut definition, 0).connection = Some(ConnectionKind(CatalogueKind::WhatsApp));
        add(
            "the wrong kind of connection",
            definition,
            FindingKind::Connection,
            "Step 1 works through a Google account, and the step names WhatsApp.",
        );

        let mut definition = invoices();
        do_step(&mut definition, 0).connection = None;
        add(
            "no connection named",
            definition,
            FindingKind::Connection,
            "Step 1 works through a Google account, and the step does not say so.",
        );

        let mut definition = invoices();
        do_step(&mut definition, 0)
            .inputs
            .insert("label".to_owned(), fixed("sk-live-4f9a8b7c6d5e4f3a2b1c"));
        add(
            "a key pasted into a step",
            definition,
            FindingKind::SecretLooking,
            "The \"label\" of step 1 holds text that looks like a password or a key. A workflow \
             never holds one. Link the account instead.",
        );

        let mut definition = invoices();
        do_step(&mut definition, 0)
            .inputs
            .insert("api_key".to_owned(), fixed("x"));
        add(
            "an input called a key",
            definition,
            FindingKind::SecretLooking,
            "Step 1 is given something called \"api_key\". A workflow never holds a password \
             or a key. Link the account instead.",
        );

        let mut definition = asked_first("notify.show");
        ask_step(&mut definition, 0).question = Template::plain(" ");
        add(
            "a question with no words",
            definition,
            FindingKind::Question,
            "Step 1 asks nothing. Write the question.",
        );

        let mut definition = asked_first("notify.show");
        ask_step(&mut definition, 0).answer = AskKind::Choice {
            options: vec!["Yes".to_owned()],
        };
        add(
            "one choice",
            definition,
            FindingKind::Question,
            "Step 1 needs at least two choices to pick from.",
        );

        let mut definition = asked_first("notify.show");
        ask_step(&mut definition, 0).answer = AskKind::Form {
            fields: vec![
                FormField {
                    name: "amount".to_owned(),
                    label: "Amount".to_owned(),
                    kind: FieldKind::Number,
                },
                FormField {
                    name: "amount".to_owned(),
                    label: "Amount again".to_owned(),
                    kind: FieldKind::Number,
                },
            ],
        };
        add(
            "two boxes with one name",
            definition,
            FindingKind::Question,
            "Step 1 has two boxes with the same name (\"amount\"). Change the words beside one of \
             them, and Sovra names it again.",
        );

        let mut definition = asked_first("notify.show");
        ask_step(&mut definition, 0).who.clear();
        add(
            "nobody to answer",
            definition,
            FindingKind::Question,
            "Step 1 does not say who may answer.",
        );

        let mut definition = asked_first("notify.show");
        ask_step(&mut definition, 0).expires_after_ms = 0;
        add(
            "no time to answer",
            definition,
            FindingKind::Waiting,
            "Step 1 gives no time to answer. Say how long to wait.",
        );

        let mut definition = asked_first("notify.show");
        ask_step(&mut definition, 0).expires_after_ms = 7_200_000;
        add(
            "a question that outlasts the run",
            definition,
            FindingKind::Waiting,
            "Step 1 may wait 2 hours, longer than the 1 hour one run of this workflow may \
             take. Give the workflow more time, or the step less.",
        );

        let mut definition = one_step("notify.show");
        definition.steps.insert(
            0,
            Step::Wait(WaitStep {
                id: StepId::from("hold"),
                wait: WaitFor::Duration {
                    ms: 40 * 86_400_000,
                },
            }),
        );
        add(
            "a wait longer than Sovra waits",
            definition,
            FindingKind::Waiting,
            "Step 1 waits 40 days. The longest Sovra waits is 30 days.",
        );

        let mut definition = invoices();
        definition.limits.max_steps = 0;
        add(
            "a limit of no steps",
            definition,
            FindingKind::Limits,
            "The limit on steps in one run must be between 1 and 200.",
        );

        let mut definition = invoices();
        definition.limits.tries_per_step = 50;
        add(
            "too many tries",
            definition,
            FindingKind::Limits,
            "The number of tries for one step must be between 1 and 5.",
        );

        let mut definition = invoices();
        definition.limits.runs_per_day = 0;
        add(
            "no runs in a day",
            definition,
            FindingKind::Limits,
            "The limit on runs in one day must be between 1 and 1000.",
        );

        let mut definition = invoices();
        definition.when = When::AtATime {
            cadence: StartTime::Daily {
                hour: 25,
                minute: 0,
            },
        };
        add(
            "a start at 25 o'clock",
            definition,
            FindingKind::StartTime,
            "This workflow's start time cannot be used: that is not a time on the clock.",
        );

        add(
            "a message sent with no question before it",
            one_step("message.send"),
            FindingKind::NeedsAskFirst,
            "Step 1 cannot be put back once it is done, so the step right before it must be \
             an \"Ask me first\". Add one directly before step 1.",
        );

        let mut definition = asked_first("message.send");
        definition
            .steps
            .insert(1, renamed(only_step("weather.today"), "look"));
        add(
            "a step between the question and the message",
            definition,
            FindingKind::NeedsAskFirst,
            "Step 3 cannot be put back once it is done, so the step right before it must be \
             an \"Ask me first\". Add one directly before step 3.",
        );

        let mut definition = asked_first("message.send");
        let send = definition.steps.remove(1);
        definition.steps.push(Step::If(IfStep {
            id: StepId::from("sure"),
            left: Reference::new("ask", ["approved"]),
            test: Comparison::Equals {
                value: Input::Value(Value::YesNo(true)),
            },
            then: vec![send],
            otherwise: Vec::new(),
        }));
        add(
            "an If between the question and the message",
            definition,
            FindingKind::NeedsAskFirst,
            "Step 2.1 cannot be put back once it is done, so the step right before it must be \
             an \"Ask me first\". Add one directly before step 2.1.",
        );

        let mut definition = asked_first("message.send");
        ask_step(&mut definition, 0).on_expiry = OnExpiry::Skip;
        add(
            "a question that silence gets past",
            definition,
            FindingKind::NeedsAskFirst,
            "Step 2 cannot be put back once it is done, and the question before it carries on \
             when nobody answers. Set that question to stop the workflow when nobody answers.",
        );

        add(
            "an action nobody declared, with no question before it",
            one_step("mystery.tool"),
            FindingKind::NeedsAskFirst,
            "Step 1 cannot be put back once it is done, so the step right before it must be \
             an \"Ask me first\". Add one directly before step 1.",
        );

        let mut definition = one_step("files.move");
        do_step(&mut definition, 0)
            .inputs
            .insert("replace".to_owned(), Input::Value(Value::YesNo(true)));
        add(
            "a call that is stricter than its action",
            definition,
            FindingKind::NeedsAskFirst,
            "Step 1 cannot be put back once it is done, so the step right before it must be \
             an \"Ask me first\". Add one directly before step 1.",
        );

        let mut definition = asked_first("message.send");
        definition
            .steps
            .push(renamed(only_step("mail.move"), "file"));
        add(
            "a step that can fail for good after a message",
            definition,
            FindingKind::AfterFinal,
            "Step 3 comes after step 2, which cannot be put back. Only steps that read, or \
             that are safe to repeat, may follow it. Move step 2 later, or split this into two \
             workflows.",
        );

        let mut definition = asked_first("message.send");
        definition.steps.push(approval("again"));
        definition
            .steps
            .push(renamed(only_step("message.send"), "second"));
        add(
            "a question after a message",
            definition,
            FindingKind::AfterFinal,
            "Step 3 comes after step 2, which cannot be put back, and a no, or no answer, at \
             step 3 would end the workflow there with step 2 already done. Ask before step 2, \
             or split this into two workflows.",
        );

        let mut definition = asked_first("message.send");
        definition.steps.push(Step::If(IfStep {
            id: StepId::from("enough"),
            left: Reference::new("ask", ["approved"]),
            test: Comparison::Equals {
                value: Input::Value(Value::YesNo(true)),
            },
            then: vec![Step::Stop(StopStep {
                id: StepId::from("end"),
                message: Template::plain("Sent"),
            })],
            otherwise: Vec::new(),
        }));
        definition
            .steps
            .push(renamed(only_step("notify.show"), "tell"));
        add(
            "a stop that can cut a run short after a message",
            definition,
            FindingKind::AfterFinal,
            "Step 3.1 comes after step 2, which cannot be put back, and the stop at step 3.1 \
             would end the workflow there with step 2 already done. Move the stop before step \
             2, or split this into two workflows.",
        );

        let mut definition = asked_first("message.send");
        definition.steps.push(Step::Wait(WaitStep {
            id: StepId::from("hold"),
            wait: WaitFor::Until {
                at: Timestamp(1_798_189_200_000),
                at_most_ms: 60_000,
            },
        }));
        add(
            "a wait that can run out after a message",
            definition,
            FindingKind::AfterFinal,
            "Step 3 comes after step 2, which cannot be put back, and a wait that runs out at \
             step 3 would end the workflow there with step 2 already done. Wait for a length \
             of time instead, or move the wait before step 2, or split this into two workflows.",
        );

        add(
            "a choice before a message, inside a branch",
            morning(),
            FindingKind::NeedsAskFirst,
            "Step 2.2 cannot be put back once it is done, so the step right before it must ask \
             for a yes or a no. The step before it asks for a choice, and no answer to that is \
             a yes. Add an \"Ask me first\" that asks yes or no directly before step 2.2.",
        );

        let mut definition = asked_first("message.send");
        ask_step(&mut definition, 0).answer = AskKind::Choice {
            options: vec!["Send it".to_owned(), "Do not send it".to_owned()],
        };
        add(
            "a choice where a yes or no is needed",
            definition,
            FindingKind::NeedsAskFirst,
            "Step 2 cannot be put back once it is done, so the step right before it must ask \
             for a yes or a no. The step before it asks for a choice, and no answer to that is \
             a yes. Add an \"Ask me first\" that asks yes or no directly before step 2.",
        );

        let mut definition = asked_first("notify.show");
        do_step(&mut definition, 1).inputs.insert(
            "message".to_owned(),
            Input::Template(Template(vec![
                Part::Text("Approved: ".to_owned()),
                Part::From(Reference::new("ask", ["approved"])),
            ])),
        );
        add(
            "a step that uses the yes that lets it through",
            definition,
            FindingKind::UsesOwnApproval,
            "Step 2 uses the answer to step 1, the question that asks whether step 2 may go \
             ahead. A yes covers exactly what step 2 will do, so that cannot depend on the \
             answer. Take the answer out of step 2.",
        );

        let mut definition = one_step("files.move");
        do_step(&mut definition, 0).inputs.insert(
            "folder".to_owned(),
            Input::Blank {
                ask: "Which folder?".to_owned(),
            },
        );
        add(
            "a blank nobody has filled in",
            definition,
            FindingKind::Blank,
            "Step 1 still has a blank: \"Which folder?\" Fill it in first.",
        );

        let mut definition = one_step("weather.today");
        definition.limits.budgets.sends_per_run = 0;
        add(
            "a look-up with nothing allowed out",
            definition,
            FindingKind::Limits,
            "Step 1 sends something out or looks something up on another computer, and this \
             workflow's limit on that is 0, so step 1 can never run. Raise the limit, or remove \
             the step.",
        );

        let mut definition = asked_first("notify.show");
        definition.limits.max_steps = 1;
        add(
            "more steps than its own limit",
            definition,
            FindingKind::Limits,
            "Every run of this workflow starts at least 2 steps, and its limit on steps is 1, \
             so no run can finish. Raise the limit, or take steps out.",
        );

        let mut definition = one_step("notify.show");
        for id in ["first", "second"] {
            definition.steps.push(Step::Wait(WaitStep {
                id: StepId::from(id),
                wait: WaitFor::Duration { ms: 2_400_000 },
            }));
        }
        add(
            "waits that outlast the run between them",
            definition,
            FindingKind::Waiting,
            "Every run of this workflow waits at least 1 hour and 20 minutes, longer than the \
             1 hour one run may take, so no run can finish. Give the workflow more time, or its \
             waits less.",
        );

        let mut definition = invoices();
        definition.when = When::AtATime {
            cadence: StartTime::OnceAt {
                at: ClockTime::parse("2026-02-30T09:00").unwrap(),
            },
        };
        add(
            "a start on a day that does not exist",
            definition,
            FindingKind::StartTime,
            "This workflow's start time cannot be used: that is not a date Sovra can use.",
        );

        let mut definition = invoices();
        let Step::If(step) = &mut definition.steps[1] else {
            panic!("expected an If");
        };
        let Step::Do(tell) = &mut step.otherwise[0] else {
            panic!("expected a Do step");
        };
        tell.inputs.insert(
            "message".to_owned(),
            Input::Template(Template(vec![Part::From(Reference::new(
                "approve",
                ["approved"],
            ))])),
        );
        add(
            "a result from the other branch",
            definition,
            FindingKind::Reference,
            "Step 2.2 uses a result of step 2.1, which is in the other branch of step 2 and \
             never runs when step 2.2 does. Use a step that runs before step 2.",
        );

        let mut definition = one_step("notify.show");
        definition.editor.notes.insert(
            StepId::from("only"),
            "Sam's key is sk-live-4f9a8b7c6d5e4f3a2b1c".to_owned(),
        );
        add(
            "a key in a note",
            definition,
            FindingKind::SecretLooking,
            "The note on step 1 holds text that looks like a password or a key. A workflow \
             never holds one. Link the account instead.",
        );

        let mut definition = invoices();
        do_step(&mut definition, 0)
            .inputs
            .insert("label".to_owned(), fixed("Inbox (password: hunter2)"));
        add(
            "a password written into a sentence",
            definition,
            FindingKind::SecretLooking,
            "The \"label\" of step 1 holds text that looks like a password or a key. A workflow \
             never holds one. Link the account instead.",
        );

        let mut definition = asked_first("notify.show");
        ask_step(&mut definition, 0).who = vec![Who::Person {
            name: "ghp_0123456789abcdefghij0123456789abcdef".to_owned(),
        }];
        add(
            "a key where a person's name goes",
            definition,
            FindingKind::SecretLooking,
            "Step 1 holds text that looks like a password or a key. A workflow never holds \
             one. Link the account instead.",
        );

        let mut definition = morning_with_a_yes();
        definition
            .steps
            .insert(2, renamed(only_step("mail.move"), "file"));
        add(
            "a step that can fail for good after an If that may have sent",
            definition,
            FindingKind::AfterFinal,
            "Step 3 comes after step 2.3, which cannot be put back. Only steps that read, or \
             that are safe to repeat, may follow it. Move step 2.3 later, or split this into \
             two workflows.",
        );

        corpus
    }

    #[test]
    fn the_examples_may_be_turned_on() {
        for definition in [
            invoices(),
            morning_with_a_yes(),
            one_step("weather.today"),
            one_step("mail.move"),
            one_step("files.move"),
            asked_first("message.send"),
        ] {
            let report = check(&definition, &catalogue());
            assert!(report.findings.is_empty(), "{:#?}", report.findings);
            assert!(report.is_ready());
        }
    }

    #[test]
    fn each_refused_workflow_is_told_exactly_why() {
        let corpus = refused();
        assert!(corpus.len() >= 55, "only {} cases", corpus.len());
        for (what, definition, kind, message) in corpus {
            let report = check(&definition, &catalogue());
            assert!(!report.is_ready(), "{what}: was not refused");
            let found = report
                .errors()
                .find(|finding| finding.kind == kind)
                .unwrap_or_else(|| panic!("{what}: no {kind:?} in {:#?}", report.findings));
            assert_eq!(found.message, message, "{what}");
            // The reason comes first: it is what a person is shown.
            assert_eq!(
                report.errors().next().map(|first| first.kind),
                Some(kind),
                "{what}: {:#?}",
                report.findings
            );
        }
    }

    #[test]
    fn every_finding_is_in_plain_words() {
        const NOT_PLAIN: [&str; 14] = [
            "node",
            "nodes",
            "saga",
            "sagas",
            "payload",
            "payloads",
            "dag",
            "schema",
            "json",
            "idempotent",
            "enum",
            "struct",
            "null",
            "regex",
        ];
        let mut read = 0;
        let warned = [asked_first("mystery.tool"), {
            let mut definition = one_step("notify.show");
            definition.steps.insert(
                0,
                Step::Stop(StopStep {
                    id: StepId::from("end"),
                    message: Template::plain("Done"),
                }),
            );
            definition
        }];
        let refused = refused()
            .into_iter()
            .map(|(_, definition, _, _)| definition);
        for definition in refused.chain(warned) {
            for finding in check(&definition, &catalogue()).findings {
                read += 1;
                let message = &finding.message;
                let lowered = message.to_lowercase();
                for word in lowered.split(|letter: char| !letter.is_alphabetic()) {
                    assert!(!NOT_PLAIN.contains(&word), "\"{word}\" in: {message}");
                }
                assert!(
                    message.ends_with('.') && message.starts_with(char::is_uppercase),
                    "not a sentence: {message}"
                );
                // A person is told about a step by its number, never by its
                // path in the tree.
                assert!(!message.contains('/'), "{message}");
            }
        }
        assert!(read >= 45, "only {read} findings read");
    }

    #[test]
    fn a_step_inside_a_branch_may_follow_its_own_question_only() {
        // Asked inside the branch, directly before the message: allowed.
        assert!(check(&morning_with_a_yes(), &catalogue()).is_ready());
        // The other branch is not "after" the message.
        let mut definition = morning_with_a_yes();
        let Step::If(step) = &mut definition.steps[1] else {
            panic!("expected an If");
        };
        step.otherwise = vec![renamed(only_step("mail.move"), "file")];
        assert_eq!(messages(&definition), [] as [&str; 0]);
        // Reading and repeat-safe steps may follow a message; so may a wait
        // for a length of time, and a stop with nothing after it.
        let mut definition = asked_first("message.send");
        definition
            .steps
            .push(renamed(only_step("weather.today"), "look"));
        definition
            .steps
            .push(renamed(only_step("notify.show"), "tell"));
        definition.steps.push(Step::Wait(WaitStep {
            id: StepId::from("pause"),
            wait: WaitFor::Duration { ms: 60_000 },
        }));
        definition.steps.push(Step::Stop(StopStep {
            id: StepId::from("end"),
            message: Template::plain("Sent"),
        }));
        assert_eq!(messages(&definition), [] as [&str; 0]);
    }

    #[test]
    fn a_step_that_may_be_stricter_when_it_runs_is_judged_at_its_strictest() {
        // Whether the file is replaced is only known from an answer, so the
        // move is treated as one that cannot be put back.
        let mut definition = one_step("files.move");
        definition.steps.insert(
            0,
            Step::AskMeFirst(AskStep {
                id: StepId::from("ask"),
                question: Template::plain("Replace the file that is there?"),
                answer: AskKind::Form {
                    fields: vec![FormField {
                        name: "replace".to_owned(),
                        label: "Replace it".to_owned(),
                        kind: FieldKind::YesNo,
                    }],
                },
                who: vec![Who::Me],
                expires_after_ms: 600_000,
                on_expiry: OnExpiry::Refuse,
            }),
        );
        do_step(&mut definition, 1).inputs.insert(
            "replace".to_owned(),
            Input::From(Reference::new("ask", ["replace"])),
        );
        // Filling in a box is not a yes, so the form alone does not do.
        assert_eq!(
            messages(&definition),
            [
                "Step 2 cannot be put back once it is done, so the step right before it must \
              ask for a yes or a no. The step before it asks for something to fill in, and \
              no answer to that is a yes. Add an \"Ask me first\" that asks yes or no \
              directly before step 2."
            ]
        );
        // A yes or no after the form, directly before the move, does.
        definition.steps.insert(1, approval("go"));
        assert_eq!(messages(&definition), [] as [&str; 0]);
        // With that question taken away it is refused again.
        definition.steps.remove(1);
        let report = check(&definition, &catalogue());
        assert!(
            report
                .errors()
                .any(|finding| finding.kind == FindingKind::NeedsAskFirst),
            "{:#?}",
            report.findings
        );
    }

    #[test]
    fn things_worth_knowing_do_not_block_turning_on() {
        let report = check(&asked_first("mystery.tool"), &catalogue());
        assert!(report.is_ready());
        let warnings: Vec<&Finding> = report.warnings().collect();
        assert_eq!(warnings.len(), 1);
        assert_eq!(warnings[0].kind, FindingKind::UndeclaredClass);
        assert_eq!(warnings[0].step, Some(StepId::from("only")));
        assert_eq!(
            warnings[0].message,
            "Sovra has not been told what \"mystery.tool\" does (step 2), so it treats it as \
             something that cannot be put back and that sends information out."
        );

        let mut definition = one_step("notify.show");
        definition.steps.insert(
            0,
            Step::Stop(StopStep {
                id: StepId::from("end"),
                message: Template::plain("Done"),
            }),
        );
        assert_eq!(
            messages(&definition),
            ["Step 2 can never run, because step 1 always ends the workflow first."]
        );

        let mut definition = invoices();
        let Step::If(step) = &mut definition.steps[1] else {
            panic!("expected an If");
        };
        step.then.clear();
        step.otherwise.clear();
        let report = check(&definition, &catalogue());
        assert!(report.is_ready());
        assert_eq!(
            report.findings[0].message,
            "Step 2 does nothing whichever way it goes. Add a step under it, or remove it."
        );
        assert_eq!(report.findings[0].severity, Severity::Warning);
        assert!(Severity::Error > Severity::Warning);
    }

    #[test]
    fn an_answer_that_is_always_there_may_be_used_after_a_question_that_carries_on() {
        let mut definition = asked_first("notify.show");
        ask_step(&mut definition, 0).on_expiry = OnExpiry::Skip;
        definition.steps.push(Step::If(IfStep {
            id: StepId::from("said-yes"),
            left: Reference::new("ask", ["approved"]),
            test: Comparison::Equals {
                value: Input::Value(Value::YesNo(true)),
            },
            then: vec![renamed(only_step("notify.show"), "thanks")],
            otherwise: Vec::new(),
        }));
        assert_eq!(messages(&definition), [] as [&str; 0]);
    }

    /// Regression: with nobody named in either place the same line stood there twice.
    #[test]
    fn who_is_asked_first_and_who_instead_are_told_apart() {
        let said = |who: Vec<Who>, instead: Vec<Who>| {
            let mut definition = asked_first("notify.show");
            let Step::AskMeFirst(ask) = &mut definition.steps[0] else {
                panic!("it asks first");
            };
            ask.who = who;
            ask.on_expiry = OnExpiry::AskSomeoneElse {
                who: instead,
                expires_after_ms: 60_000,
            };
            messages(&definition)
        };
        let named = |name: &str| Who::Person {
            name: name.to_owned(),
        };
        assert_eq!(
            said(vec![named("")], vec![named(" ")]),
            [
                "Step 1 names someone to answer and leaves the name empty.",
                "Step 1 asks someone else instead and leaves the name of that person empty."
            ]
        );
        assert_eq!(
            said(vec![], vec![]),
            [
                "Step 1 does not say who may answer.",
                "Step 1 does not say who to ask instead."
            ]
        );
        assert_eq!(
            said(vec![Who::Me], vec![named("Sam"), named("Sam")]),
            ["Step 1 names the same person twice to ask instead (\"Sam\")."]
        );
    }

    #[test]
    fn a_new_question_and_a_new_wait_until_a_date_warn_about_nothing() {
        let mut definition = asked_first("notify.show");
        definition.limits = Limits::starter();
        definition.steps.insert(
            0,
            Step::Wait(WaitStep {
                id: StepId::from("pause"),
                wait: WaitFor::Until {
                    at: Timestamp(1_798_189_200_000),
                    at_most_ms: definition.limits.run_time_ms,
                },
            }),
        );
        assert_eq!(messages(&definition), [] as [&str; 0]);
    }

    #[test]
    fn waits_that_may_add_up_past_the_run_are_worth_knowing() {
        // Each wait fits inside the hour a run has. Together they may not: a
        // question opened 55 minutes in can wait 10 more.
        let mut definition = asked_first("notify.show");
        definition.steps.insert(
            0,
            Step::Wait(WaitStep {
                id: StepId::from("pause"),
                wait: WaitFor::Duration { ms: 3_300_000 },
            }),
        );
        let report = check(&definition, &catalogue());
        assert!(report.is_ready(), "{:#?}", report.findings);
        let warnings: Vec<&Finding> = report.warnings().collect();
        assert_eq!(warnings.len(), 1);
        assert_eq!(warnings[0].kind, FindingKind::Waiting);
        assert_eq!(
            warnings[0].message,
            "The waits in this workflow can add up to 1 hour and 5 minutes, longer than the 1 \
             hour one run may take. A run that waits that long is stopped by its time limit. \
             Give the workflow more time, or its waits less."
        );
        // The way through that waits least is what must fit.
        let mut definition = one_step("weather.today");
        let long = |id: &str| {
            Step::Wait(WaitStep {
                id: StepId::from(id),
                wait: WaitFor::Duration { ms: 2_400_000 },
            })
        };
        definition.steps.push(Step::If(IfStep {
            id: StepId::from("wet"),
            left: Reference::new("only", ["rain"]),
            test: Comparison::Equals {
                value: Input::Value(Value::YesNo(true)),
            },
            then: vec![long("first"), long("second")],
            otherwise: Vec::new(),
        }));
        let report = check(&definition, &catalogue());
        assert!(report.is_ready(), "{:#?}", report.findings);
        assert_eq!(report.warnings().count(), 1);
    }

    /// Seen live: one question and any wait, both as Sovra makes them, and the
    /// workflow warned about itself.
    #[test]
    fn a_new_workflow_has_time_for_a_question_and_a_wait() {
        let mut definition = Definition::draft(WorkflowId::from("new"), "New");
        let Step::AskMeFirst(question) = approval("ask") else {
            panic!("an approval is a question");
        };
        definition.steps = vec![
            // An hour is how long a new question waits.
            Step::AskMeFirst(AskStep {
                expires_after_ms: 3_600_000,
                ..question
            }),
            Step::Wait(WaitStep {
                id: StepId::from("pause"),
                wait: WaitFor::Duration { ms: 60_000 },
            }),
            only_step("notify.show"),
        ];
        let report = check(&definition, &catalogue());
        assert!(report.is_ready(), "{:#?}", report.findings);
        assert_eq!(report.warnings().count(), 0, "{:#?}", report.findings);
        // What still ends a workflow that would go on and on.
        assert_eq!(definition.limits.max_steps, 20);
        assert_eq!(definition.limits.step_time_ms, 60_000);
    }

    /// Seen live: "every minute" stopped after 50 minutes every day, and nothing
    /// said so.
    #[test]
    fn a_start_time_that_comes_more_often_than_a_day_lets_it_is_worth_knowing() {
        let said = |cadence: StartTime, runs_per_day: u32| {
            let mut definition = one_step("weather.today");
            definition.when = When::AtATime { cadence };
            definition.limits.runs_per_day = runs_per_day;
            let report = check(&definition, &catalogue());
            assert!(report.is_ready(), "{:#?}", report.findings);
            report
                .warnings()
                .map(|finding| {
                    assert_eq!(finding.kind, FindingKind::StartTime);
                    finding.message.clone()
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(
            said(StartTime::EveryMinutes { minutes: 1 }, 50),
            [
                "This start time comes up to 1440 times a day, and the limit on runs in one day is \
                 50. After 50 runs the workflow starts no more until the next day. Start it less \
                 often. The limit can be 1000 at the most."
            ]
        );
        assert_eq!(
            said(StartTime::EveryMinutes { minutes: 15 }, 50),
            [
                "This start time comes up to 96 times a day, and the limit on runs in one day is \
                 50. After 50 runs the workflow starts no more until the next day. Start it less \
                 often, or raise the limit."
            ]
        );
        let none: [&str; 0] = [];
        for (cadence, lets) in [
            (StartTime::EveryMinutes { minutes: 30 }, 48),
            (StartTime::EveryHours { hours: 1 }, 24),
            (StartTime::EveryHours { hours: 100 }, 1),
            (StartTime::Daily { hour: 9, minute: 0 }, 1),
            // Every ten minutes, for an hour only.
            (
                StartTime::EveryFor {
                    every_ms: 600_000,
                    window_ms: 3_600_000,
                },
                6,
            ),
        ] {
            assert_eq!(said(cadence, lets), none, "{cadence:?}");
        }
        assert_eq!(said(StartTime::EveryHours { hours: 1 }, 23).len(), 1);
    }

    #[test]
    fn a_workflow_is_measured_along_its_shortest_way_through() {
        let step = |id: &str| renamed(only_step("notify.show"), id);
        let mut definition = one_step("weather.today");
        definition.steps.push(Step::If(IfStep {
            id: StepId::from("wet"),
            left: Reference::new("only", ["rain"]),
            test: Comparison::Equals {
                value: Input::Value(Value::YesNo(true)),
            },
            then: vec![step("a"), step("b"), step("c")],
            otherwise: vec![Step::Stop(StopStep {
                id: StepId::from("dry"),
                message: Template::plain("Dry"),
            })],
        }));
        definition.steps.push(step("after"));
        // The dry way starts one step and stops; the wet way starts five.
        definition.limits.max_steps = 1;
        assert_eq!(messages(&definition), [] as [&str; 0]);
        // With no way out through the Stop, every run needs all five.
        let Step::If(inner) = &mut definition.steps[1] else {
            panic!("expected an If");
        };
        inner.otherwise = vec![step("d"), step("e"), step("f")];
        assert_eq!(
            messages(&definition),
            [
                "Every run of this workflow starts at least 5 steps, and its limit on steps is 1, \
              so no run can finish. Raise the limit, or take steps out."
            ]
        );
    }

    #[test]
    fn a_key_is_looked_for_in_every_piece_of_text_the_file_holds() {
        let key = "sk-live-4f9a8b7c6d5e4f3a2b1c";
        let places: Vec<(&str, Definition)> = vec![
            ("the title", {
                let mut definition = one_step("notify.show");
                definition.title = format!("Use {key}");
                definition
            }),
            ("a label", {
                let mut definition = one_step("notify.show");
                definition
                    .editor
                    .labels
                    .insert(StepId::from("only"), key.to_owned());
                definition
            }),
            ("a note on a step that is not there", {
                let mut definition = one_step("notify.show");
                definition
                    .editor
                    .notes
                    .insert(StepId::from("gone"), key.to_owned());
                definition
            }),
            ("the words beside a box", {
                let mut definition = asked_first("notify.show");
                ask_step(&mut definition, 0).answer = AskKind::Form {
                    fields: vec![FormField {
                        name: "amount".to_owned(),
                        label: format!("Amount ({key})"),
                        kind: FieldKind::Number,
                    }],
                };
                definition
            }),
            ("the name of a field", {
                let mut definition = one_step("notify.show");
                do_step(&mut definition, 0).inputs.insert(
                    "message".to_owned(),
                    Input::Value(Value::record([(key, Value::text("x"))])),
                );
                definition
            }),
            ("a blank's question", {
                let mut definition = one_step("notify.show");
                do_step(&mut definition, 0).inputs.insert(
                    "message".to_owned(),
                    Input::Blank {
                        ask: format!("Is it {key}?"),
                    },
                );
                definition
            }),
            ("a step inside an If", {
                let mut definition = invoices();
                let Step::If(step) = &mut definition.steps[1] else {
                    panic!("expected an If");
                };
                let Step::Do(tell) = &mut step.otherwise[0] else {
                    panic!("expected a Do step");
                };
                tell.inputs
                    .insert("message".to_owned(), fixed(&format!("key={key}")));
                definition
            }),
        ];
        for (place, definition) in places {
            let report = check(&definition, &catalogue());
            assert!(
                report
                    .errors()
                    .any(|finding| finding.kind == FindingKind::SecretLooking),
                "{place}: {:#?}",
                report.findings
            );
        }
        // The step inside the If is the one that is named.
        let mut definition = invoices();
        let Step::If(step) = &mut definition.steps[1] else {
            panic!("expected an If");
        };
        let Step::Do(tell) = &mut step.otherwise[0] else {
            panic!("expected a Do step");
        };
        tell.inputs
            .insert("message".to_owned(), fixed(&format!("key={key}")));
        let report = check(&definition, &catalogue());
        let found = report.errors().next().unwrap();
        assert_eq!(found.step, Some(StepId::from("tell")));
        assert!(
            found
                .message
                .starts_with("The \"message\" of step 2.2 holds text")
        );
    }

    #[test]
    fn ordinary_words_are_not_taken_for_keys() {
        for text in [
            "Ask me first before sending anything",
            "risk-assessment-for-the-third-quarter",
            "The bearer of this note is responsible for it",
            "Bearer shares",
            "https://example.com/reports/2026?page=2&sort=newest",
            "https://example.com:8080/a@b",
            "Reads the newest invoice and asks before a large one is paid.",
            "eyjafjallajokull-and-other-volcanoes",
            "task-list-for-the-family-holiday",
        ] {
            assert!(!looks_like_a_secret(text), "{text}");
        }
        for text in [
            "AKIAIOSFODNNEXAMPLEX",
            "akia0123456789abcdef",
            "token: eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9.e30.abc",
            "Bearer abcdefghijklmnopqrstuvwxyz",
            "https://example.com/feed?api_key=4f9a8b7c6d5e",
            "-----BEGIN PRIVATE KEY-----",
        ] {
            assert!(looks_like_a_secret(text), "{text}");
        }
    }

    /// The checker meets files Sovra did not write, so its work must grow in
    /// step with the file and no faster. This builds the largest file Sovra
    /// reads, shaped to be the worst case for a checker that copies what it
    /// knows at every **If**: thousands of them, each after thousands of
    /// steps.
    #[test]
    fn the_largest_file_sovra_reads_is_checked_in_well_under_a_second() {
        use crate::workflows::definition::MAX_DEFINITION_BYTES;

        let mut definition = one_step("weather.today");
        let pair = |index: usize| {
            [
                Step::Wait(WaitStep {
                    id: StepId::from(format!("w{index}").as_str()),
                    wait: WaitFor::Duration { ms: 1_000 },
                }),
                Step::If(IfStep {
                    id: StepId::from(format!("i{index}").as_str()),
                    left: Reference::new("only", ["rain"]),
                    test: Comparison::IsEmpty,
                    then: vec![Step::Wait(WaitStep {
                        id: StepId::from(format!("t{index}").as_str()),
                        wait: WaitFor::Duration { ms: 1_000 },
                    })],
                    otherwise: Vec::new(),
                }),
            ]
        };
        let one = serde_json::to_string(&pair(1_000)).unwrap().len();
        let pairs = (MAX_DEFINITION_BYTES - 2_000) / one;
        for index in 0..pairs {
            definition.steps.extend(pair(index));
        }
        let text = serde_json::to_string(&definition).unwrap();
        assert!(
            text.len() <= MAX_DEFINITION_BYTES && text.len() > MAX_DEFINITION_BYTES * 9 / 10,
            "{} bytes",
            text.len()
        );
        let definition = Definition::from_json(&text).unwrap();
        let steps = definition.outline().len();
        assert!(steps > 3_000, "only {steps} steps");

        let started = std::time::Instant::now();
        let report = check(&definition, &catalogue());
        let took = started.elapsed();
        assert!(!report.is_ready());
        assert!(
            took < std::time::Duration::from_secs(1),
            "checking {steps} steps took {took:?}"
        );
        // Shown with --nocapture, for anyone who wants the number.
        println!("checked {steps} steps in {took:?}");
        // Nothing was skipped to get there: the last step was looked at.
        let last = format!("w{}", pairs - 1);
        let mut broken = definition;
        let Some(Step::If(inner)) = broken.steps.last_mut() else {
            panic!("expected an If");
        };
        inner.left = Reference::new(&last, []);
        let report = check(&broken, &catalogue());
        assert!(
            report
                .errors()
                .any(|finding| finding.kind == FindingKind::Reference),
            "the last step was not checked"
        );
    }

    /// The name a step is saved under is made up by whoever added it, and
    /// nobody sees it. A person knows a step by its number.
    #[test]
    fn no_sentence_names_a_step_or_a_workflow_by_what_it_is_saved_under() {
        fn saved_under(definition: &Definition) -> BTreeSet<String> {
            let mut names = BTreeSet::from([definition.id.to_string()]);
            for row in definition.outline() {
                names.insert(row.step.id().to_string());
                let used = references_of(row.step);
                names.extend(used.iter().map(|reference| reference.step.to_string()));
            }
            names
        }
        let zone = crate::time_zone::LocalZone::utc();
        let mut looked_at = 0;
        for (what, definition, _, _) in refused() {
            let names = saved_under(&definition);
            let mut said: Vec<String> = check(&definition, &catalogue())
                .findings
                .into_iter()
                .map(|finding| finding.message)
                .collect();
            said.extend(
                crate::workflows::sentences(&definition, &catalogue(), &zone)
                    .into_iter()
                    .map(|line| line.text),
            );
            said.push(crate::workflows::can_do_card(&definition, &catalogue(), &zone).text());
            for sentence in said {
                looked_at += 1;
                for name in &names {
                    assert!(
                        !sentence.contains(&format!("\"{name}\"")),
                        "{what}: {sentence}"
                    );
                }
            }
        }
        assert!(looked_at > 100, "{looked_at}");
    }

    #[test]
    fn a_finding_between_two_steps_names_both() {
        let between = |definition: &Definition, kind: FindingKind| -> Vec<(String, String)> {
            check(definition, &catalogue())
                .findings
                .into_iter()
                .filter(|finding| finding.kind == kind)
                .map(|finding| {
                    (
                        finding.step.expect("it is about a step").to_string(),
                        finding.other.expect("and about a second").to_string(),
                    )
                })
                .collect()
        };
        let pair = |step: &str, other: &str| (step.to_owned(), other.to_owned());
        // A question after a step that cannot be put back: the later step,
        // then the step that cannot be put back.
        let mut definition = asked_first("message.send");
        definition.steps.push(approval("again"));
        assert_eq!(
            between(&definition, FindingKind::AfterFinal),
            [pair("again", "only")]
        );
        // A step that is not safe to repeat after one: the same two.
        let mut definition = asked_first("message.send");
        definition
            .steps
            .push(renamed(only_step("mail.move"), "file"));
        assert_eq!(
            between(&definition, FindingKind::AfterFinal),
            [pair("file", "only")]
        );
        // A step that uses its own approval: the step, then the question.
        let mut definition = asked_first("message.send");
        do_step(&mut definition, 1).inputs.insert(
            "text".to_owned(),
            Input::From(Reference::new("ask", ["approved"])),
        );
        assert_eq!(
            between(&definition, FindingKind::UsesOwnApproval),
            [pair("only", "ask")]
        );
        // Every other finding is about one step or none.
        for (what, definition, _, _) in refused() {
            for finding in check(&definition, &catalogue()).findings {
                let two = matches!(
                    finding.kind,
                    FindingKind::AfterFinal | FindingKind::UsesOwnApproval
                );
                assert_eq!(finding.other.is_some(), two, "{what}: {finding:?}");
            }
        }
    }

    #[test]
    fn checking_is_the_same_every_time() {
        for (_, definition, _, _) in refused() {
            assert_eq!(
                check(&definition, &catalogue()),
                check(&definition, &catalogue())
            );
        }
    }
}
