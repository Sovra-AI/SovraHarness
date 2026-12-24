//! The checker: whether a workflow may be turned on, and why not.
//!
//! Every finding is a sentence a person with no technical knowledge can act on.
//! It names the step by the number the person sees and says what to change.
//!
//! The checker also orders the risk. A step that cannot be put back must have
//! an **Ask me first** directly before it, with nothing in between, and after
//! it only steps that read or are safe to repeat may follow. A run that fails
//! late then never leaves behind something that should have been undone first.

use std::collections::{BTreeMap, BTreeSet};

use super::definition::{
    ANSWERED, APPROVED, AskKind, AskStep, Comparison, Definition, DoStep, IfStep, Input,
    MAX_ACTION_CALLS, MAX_DEPTH, MAX_QUEUE, MAX_RUN_TIME_MS, MAX_RUNS_PER_DAY, MAX_SENDS,
    MAX_STEP_TIME_MS, MAX_STEPS, MAX_TRIES, MAX_WAIT_MS, OnExpiry, Part, Reference, SCHEMA_VERSION,
    Shape, Step, StepId, StopStep, Template, Value, WaitFor, WaitStep, When, Who,
};
use super::effects::{ActionCatalogue, ActionSpec, EffectClass};
use super::summary::{field_words, span_words};
use crate::ScheduleCadence;

/// The most choices or boxes one question may hold.
const MAX_ANSWER_PARTS: usize = 10;
const MAX_NAME_CHARS: usize = 40;
const MAX_ID_CHARS: usize = 64;
const MAX_TITLE_CHARS: usize = 80;
const MAX_DESCRIPTION_CHARS: usize = 500;

/// How much a finding matters.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Severity {
    /// The workflow may be turned on, and the person should know this first.
    Warning,
    /// The workflow may not be turned on until this is fixed.
    Error,
}

/// What a finding is about, for grouping and for tests. The message is what a
/// person reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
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
    UndeclaredClass,
    Connection,
    Input,
    Reference,
    Comparison,
    Question,
    Waiting,
    SecretLooking,
    /// A step that cannot be put back has no **Ask me first** directly before it.
    NeedsAskFirst,
    /// A step that can fail for good comes after one that cannot be put back.
    AfterFinal,
    NeverRuns,
    EmptyIf,
}

/// One thing the checker found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finding {
    pub severity: Severity,
    pub kind: FindingKind,
    /// The step it is about, when it is about one.
    pub step: Option<StepId>,
    pub message: String,
}

/// Everything the checker found, in reading order.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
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

/// Checks `definition` against the actions this Sovra has.
pub fn check(definition: &Definition, catalogue: &ActionCatalogue) -> Report {
    let mut checker = Checker {
        definition,
        catalogue,
        findings: Vec::new(),
        everywhere: definition
            .outline()
            .into_iter()
            .map(|row| (row.step.id(), row.number))
            .rev()
            .collect(),
        seen: BTreeSet::new(),
    };
    checker.format_and_names();
    checker.limits();
    checker.start_time();
    checker.size();
    let mut scope = Scope::default();
    checker.sequence(&definition.steps, None, 0, 0, &mut scope);
    Report {
        findings: checker.findings,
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

/// What is true at one point of the walk.
#[derive(Debug, Clone, Default)]
struct Scope<'a> {
    /// Steps that have certainly run by now, with what each gives back.
    sure: BTreeMap<&'a StepId, Gives>,
    /// The number of a step before this point that cannot be put back.
    after_final: Option<String>,
}

struct Checker<'a> {
    definition: &'a Definition,
    catalogue: &'a ActionCatalogue,
    findings: Vec<Finding>,
    /// Every step's number, the first one winning when a name is used twice.
    everywhere: BTreeMap<&'a StepId, String>,
    /// Steps the walk has passed, whether or not they always run.
    seen: BTreeSet<&'a StepId>,
}

impl<'a> Checker<'a> {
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
            message,
        });
    }

    fn error(&mut self, kind: FindingKind, step: Option<&StepId>, message: String) {
        self.find(Severity::Error, kind, step, message);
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
                format!(
                    "This workflow's short name (\"{}\") can only use small letters, digits, \
                     \"-\" and \"_\", and at most {MAX_ID_CHARS} of them.",
                    definition.id
                ),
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
        self.secrets(&definition.title, None, "This workflow's name");
        self.secrets(&definition.description, None, "This workflow's description");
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
                "The limit on how much one run may send must be no more than {MAX_SENDS}."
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

    fn start_time(&mut self) {
        let cadence = match self.definition.when {
            When::ByHand => return,
            When::AtATime { cadence } => cadence,
        };
        let on_the_clock = |hour: u8, minute: u8| hour <= 23 && minute <= 59;
        let fault = match cadence {
            ScheduleCadence::Daily { hour, minute }
            | ScheduleCadence::Weekdays { hour, minute }
            | ScheduleCadence::Weekly { hour, minute, .. } => {
                (!on_the_clock(hour, minute)).then_some("that is not a time on the clock")
            }
            ScheduleCadence::EveryHours { hours } => {
                (hours == 0).then_some("it must repeat at least an hour apart")
            }
            ScheduleCadence::EveryMinutes { minutes } => {
                (minutes == 0).then_some("it must repeat at least a minute apart")
            }
            ScheduleCadence::EveryFor {
                every_ms,
                window_ms,
            } => (every_ms < 60_000 || window_ms < every_ms)
                .then_some("it must repeat at least a minute apart, for at least that long"),
            ScheduleCadence::Once { delay_ms } => {
                (delay_ms < 0).then_some("it cannot start in the past")
            }
            ScheduleCadence::OnceAt { .. } => None,
        };
        if let Some(fault) = fault {
            self.error(
                FindingKind::StartTime,
                None,
                format!("This workflow's start time cannot be used: {fault}."),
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

    /// Checks the steps of one sequence in order, and says whether the
    /// sequence always ends the run.
    fn sequence(
        &mut self,
        steps: &'a [Step],
        parent: Option<&str>,
        offset: usize,
        depth: usize,
        scope: &mut Scope<'a>,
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
            let (ends, gives) = match step {
                Step::Do(inner) => (false, self.do_step(inner, &number, previous, scope)),
                Step::AskMeFirst(inner) => (false, self.ask_step(inner, &number, scope)),
                Step::If(inner) => {
                    // An If gives nothing back, and the steps inside it may say so.
                    scope.sure.insert(&inner.id, Gives::Nothing);
                    self.seen.insert(&inner.id);
                    (self.if_step(inner, &number, depth, scope), Gives::Nothing)
                }
                Step::Wait(inner) => {
                    self.wait_step(inner, &number);
                    (false, Gives::Nothing)
                }
                Step::Stop(inner) => {
                    self.stop_step(inner, &number, scope);
                    (true, Gives::Nothing)
                }
            };
            if ends && ended_by.is_none() {
                ended_by = Some(number);
            }
            self.seen.insert(step.id());
            scope.sure.insert(step.id(), gives);
        }
        ended_by.is_some()
    }

    fn step_name(&mut self, id: &'a StepId, number: &str) {
        if !is_short_name(id.as_str(), MAX_NAME_CHARS) {
            self.error(
                FindingKind::StepName,
                Some(id),
                format!(
                    "Step {number} has a name Sovra cannot use (\"{id}\"). A step's name can \
                     only use small letters, digits, \"-\" and \"_\", and at most \
                     {MAX_NAME_CHARS} of them."
                ),
            );
        }
        if let Some(first) = self.everywhere.get(id).filter(|first| *first != number) {
            self.error(
                FindingKind::StepName,
                Some(id),
                format!(
                    "Step {number} has the same name as step {first} (\"{id}\"). Every step \
                     needs its own name."
                ),
            );
        }
    }

    fn do_step(
        &mut self,
        step: &'a DoStep,
        number: &str,
        previous: Option<&'a Step>,
        scope: &mut Scope<'a>,
    ) -> Gives {
        let id = Some(&step.id);
        let spec = self.catalogue.get(&step.action);
        if spec.is_none() {
            self.error(
                FindingKind::UnknownAction,
                id,
                format!(
                    "Step {number} uses \"{}\", which this Sovra does not have.",
                    step.action
                ),
            );
        }
        if spec.is_some_and(|spec| spec.declared_class.is_none()) {
            self.warn(
                FindingKind::UndeclaredClass,
                id,
                format!(
                    "Sovra has not been told what \"{}\" does (step {number}), so it treats it \
                     as something that cannot be put back and that sends information out.",
                    step.action
                ),
            );
        }
        if let Some(spec) = spec {
            self.connection(step, spec, number);
        }
        self.inputs(step, spec, number, scope);

        // An action nobody knows is judged as the strictest case.
        let class = spec.map_or(EffectClass::Final, |spec| {
            spec.facts().strictest_class(&step.inputs)
        });
        if !class.may_repeat()
            && let Some(earlier) = &scope.after_final
        {
            self.error(
                FindingKind::AfterFinal,
                id,
                format!(
                    "Step {number} comes after step {earlier}, which cannot be put back. Only \
                     steps that read, or that are safe to repeat, may follow it. Move step \
                     {earlier} later, or split this into two workflows."
                ),
            );
        }
        if class == EffectClass::Final {
            self.ask_comes_first(step, number, previous);
            scope.after_final.get_or_insert_with(|| number.to_owned());
        }
        Gives::Result(spec.map_or_else(|| Shape::Record(BTreeMap::new()), ActionSpec::output_shape))
    }

    /// A step that cannot be put back needs a question directly before it, and
    /// one that silence cannot get past.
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
        let id = Some(&step.id);
        for (name, input) in &step.inputs {
            if looks_like_a_secret_name(name) {
                self.error(
                    FindingKind::SecretLooking,
                    id,
                    format!(
                        "Step {number} is given something called \"{name}\". A workflow never \
                         holds a password or a key. Link the account instead."
                    ),
                );
            }
            let given = self.input_shape(input, &step.id, number, scope);
            let Some(spec) = spec else { continue };
            let Some(wanted) = spec.inputs.get(name) else {
                self.error(
                    FindingKind::Input,
                    id,
                    format!("Step {number} gives \"{name}\", which its action does not take."),
                );
                continue;
            };
            let refusal = match (input, given) {
                (Input::Value(value), _) => wanted.refuses(value),
                (Input::From(_) | Input::Template(_), Some(given)) if given != wanted.shape => {
                    Some(format!(
                        "it must be {} and it is {}",
                        wanted.shape.words(),
                        given.words()
                    ))
                }
                (Input::From(_) | Input::Template(_), Some(_) | None) => None,
            };
            if let Some(why) = refusal {
                self.error(
                    FindingKind::Input,
                    id,
                    format!("Step {number} cannot use what it is given for \"{name}\": {why}."),
                );
            }
        }
        for (name, wanted) in spec.into_iter().flat_map(|spec| &spec.inputs) {
            if wanted.required && !step.inputs.contains_key(name) {
                self.error(
                    FindingKind::Input,
                    id,
                    format!("Step {number} is missing its \"{name}\"."),
                );
            }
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
            Input::Value(value) => {
                self.secrets_in_value(value, id, number);
                Some(value.shape())
            }
            Input::From(reference) => self.reference(reference, id, number, scope),
            Input::Template(template) => {
                self.template(template, id, number, scope);
                Some(Shape::Text)
            }
        }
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
            let message = match self.everywhere.get(from) {
                Some(theirs) if self.seen.contains(from) => format!(
                    "Step {number} uses a result of step {theirs}, which only runs sometimes. \
                     Use a step that always runs before step {number}."
                ),
                Some(theirs) if theirs == number => {
                    format!("Step {number} uses its own result, which it does not have yet.")
                }
                Some(theirs) => format!(
                    "Step {number} uses a result of step {theirs}, which has not run yet at \
                     that point."
                ),
                None => format!(
                    "Step {number} uses a result of \"{from}\", and there is no step with \
                     that name."
                ),
            };
            self.error(FindingKind::Reference, Some(id), message);
            return None;
        };
        let theirs = self
            .everywhere
            .get(from)
            .map_or_else(|| format!("\"{from}\""), |theirs| format!("step {theirs}"));
        let (shape, unanswered) = match gives {
            Gives::Nothing => {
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
            Gives::Result(shape) => (shape, None),
            Gives::Answer { shape, unanswered } => (shape, unanswered.as_ref()),
        };
        let Some(found) = shape.at(&reference.field) else {
            self.error(
                FindingKind::Reference,
                Some(id),
                format!(
                    "Step {number} uses {} from {theirs}, and {theirs} does not give that back.",
                    field_words(&reference.field)
                ),
            );
            return None;
        };
        let gone_when_unanswered = unanswered
            .is_some_and(|left| reference.field.is_empty() || left.at(&reference.field).is_none());
        if gone_when_unanswered {
            self.error(
                FindingKind::Reference,
                Some(id),
                format!(
                    "Step {number} uses {} from {theirs}, but {theirs} carries on when nobody \
                     answers, and then there is nothing to use.",
                    field_words(&reference.field)
                ),
            );
        }
        Some(found.clone())
    }

    fn template(&mut self, template: &Template, id: &StepId, number: &str, scope: &Scope<'a>) {
        for part in &template.0 {
            match part {
                Part::Text(words) => self.secrets(words, Some(id), &format!("Step {number}")),
                Part::From(reference) => {
                    let shape = self.reference(reference, id, number, scope);
                    if let Some(shape) = shape.filter(|shape| !shape.is_plain()) {
                        self.error(
                            FindingKind::Reference,
                            Some(id),
                            format!(
                                "Step {number} puts {} into a sentence, and it is {}, not one \
                                 piece of text.",
                                field_words(&reference.field),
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
        let says_nothing = step.question.0.iter().all(|part| match part {
            Part::Text(words) => words.trim().is_empty(),
            Part::From(_) => false,
        });
        if says_nothing {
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
                        "Step {number} offers the same choice twice (\"{twice}\")."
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
                    if !is_short_name(&field.name, MAX_NAME_CHARS) || field.name == ANSWERED {
                        wrong.push(format!(
                            "Step {number} has a box with a name Sovra cannot use (\"{}\"). Use \
                             small letters, digits, \"-\" and \"_\".",
                            field.name
                        ));
                    }
                    if field.label.trim().is_empty() {
                        wrong.push(format!("Step {number} has a box with no words beside it."));
                    }
                }
                if let Some(twice) = first_repeat(fields.iter().map(|field| field.name.as_str())) {
                    wrong.push(format!(
                        "Step {number} has two boxes with the same name (\"{twice}\")."
                    ));
                }
            }
        }
        wrong.extend(who_faults(&step.who, number));
        if let OnExpiry::AskSomeoneElse { who, .. } = &step.on_expiry {
            wrong.extend(who_faults(who, number));
        }
        for message in wrong {
            self.error(FindingKind::Question, id, message);
        }
        self.template(&step.question, &step.id, number, scope);
        if let AskKind::Choice { options } = &step.answer {
            for option in options {
                self.secrets(option, id, &format!("Step {number}"));
            }
        }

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
            self.fits_in_the_run(step.expires_after_ms.saturating_add(second), id, number);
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
            Comparison::IsOneOf { values } => {
                for value in values {
                    self.secrets_in_value(value, id, number);
                }
                match &left {
                    _ if values.is_empty() => {
                        Some("it has nothing to compare with. Add at least one value".to_owned())
                    }
                    Some(left) if values.iter().any(|value| !value.fits(left)) => Some(format!(
                        "it compares {} with a list that holds another kind of thing",
                        left.words()
                    )),
                    Some(_) | None => None,
                }
            }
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
        if depth >= MAX_DEPTH * 4 {
            return false;
        }
        let mut then = scope.clone();
        let then_ends = self.sequence(&step.then, Some(number), 0, depth + 1, &mut then);
        let mut otherwise = scope.clone();
        let otherwise_ends = self.sequence(
            &step.otherwise,
            Some(number),
            step.then.len(),
            depth + 1,
            &mut otherwise,
        );
        // What happened inside a branch is not certain afterwards, except
        // that a step that cannot be put back may have run.
        if scope.after_final.is_none() {
            scope.after_final = then.after_final.or(otherwise.after_final);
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

    fn secrets_in_value(&mut self, value: &Value, id: &StepId, number: &str) {
        match value {
            Value::Text(text) => self.secrets(text, Some(id), &format!("Step {number}")),
            Value::Number(_) | Value::YesNo(_) => {}
            Value::List(items) => {
                for item in items {
                    self.secrets_in_value(item, id, number);
                }
            }
            Value::Record(fields) => {
                for field in fields.values() {
                    self.secrets_in_value(field, id, number);
                }
            }
        }
    }

    fn secrets(&mut self, text: &str, id: Option<&StepId>, place: &str) {
        if looks_like_a_secret(text) {
            self.error(
                FindingKind::SecretLooking,
                id,
                format!(
                    "{place} holds text that looks like a password or a key. A workflow never \
                     holds one. Link the account instead."
                ),
            );
        }
    }
}

fn who_faults(who: &[Who], number: &str) -> Vec<String> {
    let mut wrong = Vec::new();
    if who.is_empty() {
        wrong.push(format!("Step {number} does not say who may answer."));
    }
    let nameless = who.iter().any(|who| match who {
        Who::Me => false,
        Who::Person { name } => name.trim().is_empty(),
    });
    if nameless {
        wrong.push(format!(
            "Step {number} names someone to answer and leaves the name empty."
        ));
    }
    if let Some(twice) = first_repeat(who.iter().map(Who::words)) {
        wrong.push(format!(
            "Step {number} names the same person twice (\"{twice}\")."
        ));
    }
    wrong
}

/// The first item that appears a second time.
fn first_repeat<'t>(items: impl Iterator<Item = &'t str>) -> Option<&'t str> {
    let mut seen = BTreeSet::new();
    items.into_iter().find(|item| !seen.insert(*item))
}

/// Small letters, digits, "-" and "_", between one and `most` of them.
fn is_short_name(name: &str, most: usize) -> bool {
    !name.is_empty()
        && name.len() <= most
        && name
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || b"-_".contains(&byte))
}

fn looks_like_a_secret_name(name: &str) -> bool {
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

/// Whether `text` holds something shaped like a key a service hands out. A
/// workflow names the kind of connection it needs and never the key itself.
fn looks_like_a_secret(text: &str) -> bool {
    const STARTS: [&str; 10] = [
        "sk-",
        "ghp_",
        "gho_",
        "github_pat_",
        "xoxb-",
        "xoxp-",
        "AKIA",
        "AIza",
        "eyJ",
        "glpat-",
    ];
    if text.contains("-----BEGIN") {
        return true;
    }
    let mut words = text.split_whitespace().peekable();
    while let Some(word) = words.next() {
        let long_enough = word.len() >= 16;
        if long_enough && STARTS.iter().any(|start| word.starts_with(start)) {
            return true;
        }
        if word == "Bearer" && words.peek().is_some_and(|next| next.len() >= 16) {
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::connection_catalogue::CatalogueKind;
    use crate::workflows::definition::{ConnectionKind, FieldKind, FormField, Number, WorkflowId};
    use crate::workflows::effects::ActionName;
    use crate::workflows::testing::{
        approval, asked_first, catalogue, invoices, morning, one_step, only_step,
    };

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
            "This workflow's short name (\"My Invoices\") can only use small letters, digits, \
             \"-\" and \"_\", and at most 64 of them.",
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
            "Step 3 has the same name as step 1 (\"read\"). Every step needs its own name.",
        );

        let mut definition = invoices();
        do_step(&mut definition, 2).id = StepId::from("File It!");
        add(
            "a step name with spaces",
            definition,
            FindingKind::StepName,
            "Step 3 has a name Sovra cannot use (\"File It!\"). A step's name can only use \
             small letters, digits, \"-\" and \"_\", and at most 40 of them.",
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
            "Step 3 uses a result of \"ghost\", and there is no step with that name.",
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

        let mut definition = morning();
        definition.steps.push(Step::Stop(StopStep {
            id: StepId::from("end"),
            message: Template(vec![Part::From(Reference::new("weather", []))]),
        }));
        add(
            "a whole result put into a sentence",
            definition,
            FindingKind::Reference,
            "Step 5 puts the result into a sentence, and it is a group of details, not one \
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
            "Step 1 holds text that looks like a password or a key. A workflow never holds \
             one. Link the account instead.",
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
            "Step 1 has two boxes with the same name (\"amount\").",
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
            cadence: ScheduleCadence::Daily {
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
            "two messages in one workflow",
            definition,
            FindingKind::AfterFinal,
            "Step 4 comes after step 2, which cannot be put back. Only steps that read, or \
             that are safe to repeat, may follow it. Move step 2 later, or split this into two \
             workflows.",
        );

        let mut definition = morning();
        definition
            .steps
            .insert(2, renamed(only_step("mail.move"), "file"));
        add(
            "a step that can fail for good after an If that may have sent",
            definition,
            FindingKind::AfterFinal,
            "Step 3 comes after step 2.2, which cannot be put back. Only steps that read, or \
             that are safe to repeat, may follow it. Move step 2.2 later, or split this into \
             two workflows.",
        );

        corpus
    }

    #[test]
    fn the_examples_may_be_turned_on() {
        for definition in [
            invoices(),
            morning(),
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
        assert!(corpus.len() >= 40, "only {} cases", corpus.len());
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
        assert!(check(&morning(), &catalogue()).is_ready());
        // The other branch is not "after" the message.
        let mut definition = morning();
        let Step::If(step) = &mut definition.steps[1] else {
            panic!("expected an If");
        };
        step.otherwise = vec![renamed(only_step("mail.move"), "file")];
        assert_eq!(messages(&definition), [] as [&str; 0]);
        // Reading and repeat-safe steps may follow a message; so may waiting,
        // asking and stopping.
        let mut definition = asked_first("message.send");
        definition
            .steps
            .push(renamed(only_step("weather.today"), "look"));
        definition
            .steps
            .push(renamed(only_step("notify.show"), "tell"));
        definition.steps.push(approval("more"));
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
        assert_eq!(messages(&definition), [] as [&str; 0]);
        // With the question taken away it is refused.
        definition.steps.remove(0);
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
