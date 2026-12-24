//! What the step list and the step editor both need to know about a step:
//! its kind and icon, what an earlier step gives back that it may use, how a
//! length of time is typed, and what a new step starts as.
//!
//! Nothing here changes a workflow. Every sentence about a step still comes
//! from `sovra_core::workflows::sentences`, and whether a workflow is right is
//! still the checker's business: [`sources_for`] only keeps a picker from
//! offering what the checker would then refuse.

use std::collections::BTreeMap;

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::{App, ElementId, ParentElement as _, SharedString, Styled as _, div};
use sovra_core::workflows::{
    ActionCatalogue, ActionName, ActionSpec, AskKind, AskStep, BoxKind, BuiltinAction, Comparison,
    Definition, DoStep, Edit, IfStep, Input, MAX_READ_DEPTH, Mark, OnExpiry, PickableAction,
    Reference, Severity, Shape, Slot, Step, StepId, StopStep, Template, WaitFor, WaitStep, Who,
    apply_edit,
};

/// The name an **If** looks at before a person has chosen what it looks at.
/// No step can have it: a step's name never holds a capital letter.
pub(super) const NOTHING_YET: &str = "Nothing-chosen-yet";

/// The fields every answered question gives back, as `sovra_core` saves them.
const ANSWERED: &str = "answered";
const APPROVED: &str = "approved";
const CHOICE: &str = "choice";

pub(super) const fn kind_of(step: &Step) -> BoxKind {
    match step {
        Step::Do(_) => BoxKind::Do,
        Step::AskMeFirst(_) => BoxKind::AskMeFirst,
        Step::If(_) => BoxKind::If,
        Step::Wait(_) => BoxKind::Wait,
        Step::Stop(_) => BoxKind::Stop,
    }
}

/// The same icons the picture gives each kind of box.
pub(super) const fn kind_icon(kind: BoxKind) -> IconName {
    match kind {
        BoxKind::When => IconName::Zap,
        BoxKind::Do => IconName::Play,
        BoxKind::AskMeFirst => IconName::MessageCircleQuestionMark,
        BoxKind::If => IconName::Split,
        BoxKind::Wait => IconName::Hourglass,
        BoxKind::Stop => IconName::CircleStop,
    }
}

/// The same icons the picture gives each mark.
pub(super) const fn mark_icon(mark: Mark) -> IconName {
    match mark {
        Mark::CannotBeUndone => IconName::TriangleAlert,
        Mark::LeavesThisComputer => IconName::Globe,
        Mark::AsksYouFirst => IconName::UserCheck,
    }
}

/// How a finding is told apart from another without colour: an icon and a word.
pub(super) const fn finding_look(severity: Severity) -> (IconName, &'static str) {
    match severity {
        Severity::Error => (IconName::CircleX, "Needs fixing"),
        Severity::Warning => (IconName::Info, "Worth knowing"),
    }
}

/// A button whose words go on to a second line where one line has no room, so
/// that nothing is cut off in a narrow pane at a large text size.
pub(super) fn wrapping_button(
    id: impl Into<ElementId>,
    icon: IconName,
    words: impl Into<SharedString>,
    cx: &App,
) -> Button {
    let t = crate::design::tokens(cx);
    let words = words.into();
    crate::design::button(id, "", cx)
        .ghost()
        .h_auto()
        .justify_start()
        .py(t.space.compact)
        .icon(icon)
        .accessibility_label(words.clone())
        .child(div().min_w_0().whitespace_normal().child(words))
}

/// The words a picker shows for an action, when it is one a person may pick.
pub(super) fn action_words(name: &ActionName) -> Option<PickableAction> {
    BuiltinAction::named(name).and_then(BuiltinAction::pick)
}

// ---------------------------------------------------------------------------
// Blanks
// ---------------------------------------------------------------------------

/// The question of every blank a step still holds, in the order of its inputs.
/// A blank with no question reads as what it is.
pub(super) fn blanks_of(step: &Step) -> Vec<String> {
    let question = |input: &Input| match input {
        Input::Blank { ask } => Some(match ask.trim() {
            "" => "Something to fill in".to_owned(),
            ask => ask.to_owned(),
        }),
        Input::Value(_) | Input::From(_) | Input::Template(_) => None,
    };
    match step {
        Step::Do(step) => step.inputs.values().filter_map(question).collect(),
        Step::If(step) => match &step.test {
            Comparison::Equals { value }
            | Comparison::Contains { value }
            | Comparison::IsMoreThan { value } => question(value).into_iter().collect(),
            Comparison::IsEmpty | Comparison::IsOneOf { .. } => Vec::new(),
        },
        Step::AskMeFirst(_) | Step::Wait(_) | Step::Stop(_) => Vec::new(),
    }
}

/// The question a new blank starts with: the input's own label, asked.
pub(super) fn blank_question(name: &str, spec: Option<&ActionSpec>) -> String {
    let label = spec
        .and_then(|spec| spec.inputs.get(name))
        .map(|input| input.label.trim())
        .filter(|label| !label.is_empty())
        .map_or_else(|| name.replace('_', " "), str::to_owned);
    format!("{}?", label.trim_end_matches('?'))
}

// ---------------------------------------------------------------------------
// What an earlier step gives back
// ---------------------------------------------------------------------------

/// What a result is wanted for, which decides the kinds of value that fit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Wanted<'a> {
    /// To be given whole to an input of this kind.
    Fill(&'a Shape),
    /// To be put into a sentence.
    InText,
    /// To be looked at by an **If**.
    LookAt,
}

/// One thing an earlier step gives back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Source {
    pub(super) reference: Reference,
    pub(super) shape: Shape,
    /// "the count from step 1".
    pub(super) words: String,
}

/// An earlier step, with everything it gives back that fits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct SourceStep {
    pub(super) step: StepId,
    pub(super) number: String,
    pub(super) fields: Vec<Source>,
}

/// "the count from step 1". What an **Ask me first** gives back is named for
/// what it is: the answer, the choice.
///
/// `sovra_core` writes the same words into a step's sentence and does not
/// offer them by themselves, so they are written again here. The tests hold
/// the two together: each result a picker offers is put into a step, and the
/// step's sentence must then hold these exact words.
pub(super) fn reference_words(definition: &Definition, reference: &Reference) -> String {
    let from = definition.numbers().get(&reference.step).map_or_else(
        || format!("\"{}\"", reference.step),
        |number| format!("step {number}"),
    );
    let asked = matches!(definition.find(&reference.step), Some(Step::AskMeFirst(_)));
    match reference.field.as_slice() {
        [field] if asked && field == APPROVED => format!("the answer from {from}"),
        [field] if asked && field == CHOICE => format!("the choice from {from}"),
        [field] if asked && field == ANSWERED => format!("whether {from} was answered"),
        [] => format!("the result from {from}"),
        field => {
            let names: Vec<String> = field.iter().map(|name| name.replace('_', " ")).collect();
            format!("the {} from {from}", names.join(" "))
        }
    }
}

/// The step that stands beside a step that was found: the one before it, or
/// the one after it. `None` at that end of its list.
struct Beside<'a>(Option<&'a Step>);

/// The steps that have certainly run by the time `user` does, in order, and
/// the step directly before `user` in its own list. `None` when `user` is not
/// in the workflow.
///
/// A step inside a branch of an earlier **If** is left out: it may not have
/// run. The steps before an **If** that `user` sits under are kept.
fn sure_before<'a>(
    steps: &'a [Step],
    user: &StepId,
    sure: &mut Vec<&'a Step>,
    depth: usize,
) -> Option<Beside<'a>> {
    let mut previous = None;
    for step in steps {
        if step.id() == user {
            return Some(Beside(previous));
        }
        if let Step::If(inner) = step
            && depth < MAX_READ_DEPTH
        {
            let mark = sure.len();
            for branch in [&inner.then, &inner.otherwise] {
                if let Some(found) = sure_before(branch, user, sure, depth + 1) {
                    return Some(found);
                }
                sure.truncate(mark);
            }
        }
        sure.push(step);
        previous = Some(step);
    }
    None
}

/// Every named part of `shape`, with the path to it. A group of details is
/// walked into; the group itself is not offered, because no input takes one.
fn parts_of(shape: &Shape, path: &mut Vec<String>, found: &mut Vec<(Vec<String>, Shape)>) {
    let Shape::Record(fields) = shape else {
        return;
    };
    for (name, inner) in fields {
        path.push(name.clone());
        match inner {
            Shape::Record(_) if path.len() < MAX_READ_DEPTH => parts_of(inner, path, found),
            Shape::Record(_) => {}
            Shape::Text | Shape::Number | Shape::YesNo | Shape::List(_) => {
                found.push((path.clone(), inner.clone()));
            }
        }
        path.pop();
    }
}

/// What `step` gives back, as the checker sees it. A question that carries on
/// when nobody answers only surely gives back whether it was answered, and
/// its yes or no when it asks for one.
fn gives(step: &Step, catalogue: &ActionCatalogue) -> Vec<(Vec<String>, Shape)> {
    let mut found = Vec::new();
    match step {
        Step::Do(step) => {
            if let Some(spec) = catalogue.get(&step.action) {
                parts_of(&spec.output_shape(), &mut Vec::new(), &mut found);
            }
        }
        Step::AskMeFirst(step) => {
            parts_of(&step.answer.result_shape(), &mut Vec::new(), &mut found);
            match step.on_expiry {
                OnExpiry::Refuse | OnExpiry::AskSomeoneElse { .. } => {}
                OnExpiry::Skip => found.retain(|(path, _)| {
                    matches!(path.as_slice(), [only] if only == ANSWERED || only == APPROVED)
                }),
            }
        }
        Step::If(_) | Step::Wait(_) | Step::Stop(_) => {}
    }
    found
}

/// Whether `user` is a step that changes something and stands directly after
/// the yes-or-no question `previous`. Such a step may not use that answer:
/// what a yes covers would then depend on the yes.
fn covered_by(
    user: &Step,
    previous: Option<&Step>,
    input: Option<&str>,
    catalogue: &ActionCatalogue,
) -> Option<StepId> {
    let Step::Do(step) = user else {
        return None;
    };
    let Some(Step::AskMeFirst(asked)) = previous else {
        return None;
    };
    match asked.answer {
        AskKind::Approval => {}
        AskKind::Choice { .. } | AskKind::Form { .. } => return None,
    }
    // Judged as the checker will judge the step once the input is given an
    // earlier result, which can only make the step stricter.
    let mut inputs = step.inputs.clone();
    if let Some(input) = input {
        inputs.insert(
            input.to_owned(),
            Input::From(Reference {
                step: asked.id.clone(),
                field: Vec::new(),
            }),
        );
    }
    catalogue
        .facts(&step.action)
        .strictest_class(&inputs)
        .changes()
        .then(|| asked.id.clone())
}

/// What the step called `user` may use from earlier steps, for `wanted`.
///
/// `input` is the input being filled in, when `user` is a **Do** step.
pub(super) fn sources_for(
    definition: &Definition,
    catalogue: &ActionCatalogue,
    user: &StepId,
    input: Option<&str>,
    wanted: Wanted<'_>,
) -> Vec<SourceStep> {
    let mut sure = Vec::new();
    let Some(Beside(previous)) = sure_before(&definition.steps, user, &mut sure, 0) else {
        return Vec::new();
    };
    let own_question = definition
        .find(user)
        .and_then(|step| covered_by(step, previous, input, catalogue));
    let numbers = definition.numbers();
    let mut steps = Vec::new();
    for step in sure {
        if own_question.as_ref() == Some(step.id()) {
            continue;
        }
        let fields: Vec<Source> = gives(step, catalogue)
            .into_iter()
            .filter(|(_, shape)| match wanted {
                Wanted::Fill(wanted) => shape == wanted,
                Wanted::InText => shape.is_plain(),
                Wanted::LookAt => true,
            })
            .map(|(field, shape)| {
                let reference = Reference {
                    step: step.id().clone(),
                    field,
                };
                Source {
                    words: reference_words(definition, &reference),
                    reference,
                    shape,
                }
            })
            .collect();
        if fields.is_empty() {
            continue;
        }
        steps.push(SourceStep {
            step: step.id().clone(),
            number: numbers.get(step.id()).cloned().unwrap_or_default(),
            fields,
        });
    }
    steps
}

/// The kind of value `reference` gives, when it is one `user` may use.
pub(super) fn shape_of(
    definition: &Definition,
    catalogue: &ActionCatalogue,
    user: &StepId,
    reference: &Reference,
) -> Option<Shape> {
    sources_for(definition, catalogue, user, None, Wanted::LookAt)
        .into_iter()
        .flat_map(|step| step.fields)
        .find(|source| source.reference == *reference)
        .map(|source| source.shape)
}

// ---------------------------------------------------------------------------
// Lengths of time
// ---------------------------------------------------------------------------

/// A unit a length of time is typed in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum SpanUnit {
    Seconds,
    Minutes,
    Hours,
    Days,
}

impl SpanUnit {
    pub(super) const ALL: [Self; 4] = [Self::Seconds, Self::Minutes, Self::Hours, Self::Days];

    pub(super) const fn ms(self) -> u64 {
        match self {
            Self::Seconds => 1_000,
            Self::Minutes => 60_000,
            Self::Hours => 3_600_000,
            Self::Days => 86_400_000,
        }
    }

    pub(super) const fn words(self) -> &'static str {
        match self {
            Self::Seconds => "seconds",
            Self::Minutes => "minutes",
            Self::Hours => "hours",
            Self::Days => "days",
        }
    }

    pub(super) const fn key(self) -> &'static str {
        self.words()
    }
}

/// A length of time as a whole number of its largest unit: 90 minutes, not
/// 1.5 hours. Less than a second reads as 0 seconds.
pub(super) fn split_span(ms: u64) -> (u64, SpanUnit) {
    for unit in [SpanUnit::Days, SpanUnit::Hours, SpanUnit::Minutes] {
        if ms > 0 && ms.is_multiple_of(unit.ms()) {
            return (ms / unit.ms(), unit);
        }
    }
    (ms / SpanUnit::Seconds.ms(), SpanUnit::Seconds)
}

/// The length of time a typed whole number of `unit` is. `None` when it is
/// not a whole number or is too large to count.
pub(super) fn join_span(typed: &str, unit: SpanUnit) -> Option<u64> {
    typed.trim().parse::<u64>().ok()?.checked_mul(unit.ms())
}

// ---------------------------------------------------------------------------
// New steps
// ---------------------------------------------------------------------------

/// What a person picked for a new step.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum NewStep {
    Do(ActionName),
    AskMeFirst,
    If,
    Wait,
    Stop,
}

impl NewStep {
    /// The kinds that are not an action, with the words a chooser shows.
    pub(super) const OTHERS: [(Self, &'static str, &'static str); 4] = [
        (
            Self::AskMeFirst,
            "Ask me first",
            "Stops and asks you a question before the workflow carries on.",
        ),
        (
            Self::If,
            "If",
            "Looks at what an earlier step found and does one thing or another.",
        ),
        (
            Self::Wait,
            "Wait",
            "Waits for a length of time, or until a date and time.",
        ),
        (Self::Stop, "Stop", "Ends the workflow here and says why."),
    ];
}

/// The inputs a **Do** step starts with for `spec`: what `old` already gives
/// that still fits by name and kind, and a blank for everything else the
/// action must be given. Returns the inputs and the labels of the ones kept.
pub(super) fn starting_inputs(
    spec: &ActionSpec,
    old: Option<(&DoStep, Option<&ActionSpec>)>,
) -> (BTreeMap<String, Input>, Vec<String>) {
    let mut inputs = BTreeMap::new();
    let mut kept = Vec::new();
    for (name, wanted) in &spec.inputs {
        let carried = old.and_then(|(step, old_spec)| {
            let given = step.inputs.get(name)?;
            let was = old_spec?.inputs.get(name)?;
            let same_kind = was.shape == wanted.shape
                && was.place.is_some() == wanted.place.is_some()
                && was.rule == wanted.rule;
            let usable = match given {
                Input::Value(value) => wanted.refuses(value).is_none(),
                Input::From(_) | Input::Template(_) | Input::Blank { .. } => true,
            };
            (same_kind && usable).then(|| given.clone())
        });
        match carried {
            Some(given) => {
                if !matches!(given, Input::Blank { .. }) {
                    kept.push(label_of(name, wanted.label.as_str()));
                }
                inputs.insert(name.clone(), given);
            }
            None if wanted.required => {
                inputs.insert(
                    name.clone(),
                    Input::Blank {
                        ask: blank_question(name, Some(spec)),
                    },
                );
            }
            None => {}
        }
    }
    (inputs, kept)
}

/// An input's label, or its name in words when the action gave it none.
pub(super) fn label_of(name: &str, label: &str) -> String {
    match label.trim() {
        "" => name.replace('_', " "),
        label => label.to_owned(),
    }
}

/// A new step of the kind a person picked, unfinished where only they can
/// finish it: an action's inputs are blanks, and a question has no words yet.
pub(super) fn new_step(
    definition: &Definition,
    catalogue: &ActionCatalogue,
    at: &Slot,
    picked: &NewStep,
) -> Step {
    match picked {
        NewStep::Do(action) => {
            let hint = action_words(action)
                .map_or_else(|| action.to_string(), |pick| pick.title.to_owned());
            let inputs = catalogue
                .get(action)
                .map(|spec| starting_inputs(spec, None).0)
                .unwrap_or_default();
            Step::Do(DoStep {
                id: definition.new_step_id(&hint),
                action: action.clone(),
                connection: catalogue.get(action).and_then(|spec| spec.connection),
                inputs,
            })
        }
        NewStep::AskMeFirst => Step::AskMeFirst(AskStep {
            id: definition.new_step_id("ask"),
            question: Template::plain(""),
            answer: AskKind::Approval,
            who: vec![Who::Me],
            // Half an hour, and never longer than one run may take.
            expires_after_ms: definition.limits.run_time_ms.clamp(60_000, 1_800_000),
            on_expiry: OnExpiry::Refuse,
        }),
        NewStep::If => {
            // The first thing an earlier step gives back, when there is one.
            // With nothing to look at yet, the checker says so and the editor
            // asks for it.
            let id = definition.new_step_id("check");
            let unset = Step::If(IfStep {
                id: id.clone(),
                left: Reference {
                    step: StepId::from(NOTHING_YET),
                    field: Vec::new(),
                },
                test: Comparison::IsEmpty,
                then: Vec::new(),
                otherwise: Vec::new(),
            });
            // What it may look at depends on where it goes, so it is put
            // there on a copy first.
            let placed = apply_edit(
                definition,
                &Edit::AddStep {
                    at: at.clone(),
                    step: unset.clone(),
                },
                catalogue,
            );
            let nearest = placed.ok().and_then(|placed| {
                let mut steps =
                    sources_for(&placed.definition, catalogue, &id, None, Wanted::LookAt);
                steps.pop().and_then(|mut step| step.fields.pop())
            });
            match (unset, nearest) {
                (Step::If(inner), Some(source)) => Step::If(IfStep {
                    left: source.reference,
                    ..inner
                }),
                (unset, _) => unset,
            }
        }
        NewStep::Wait => Step::Wait(WaitStep {
            id: definition.new_step_id("wait"),
            wait: WaitFor::Duration { ms: 60_000 },
        }),
        NewStep::Stop => Step::Stop(StopStep {
            id: definition.new_step_id("stop"),
            message: Template::plain("This workflow stopped here."),
        }),
    }
}

/// How many steps sit under `step`, however deep.
pub(super) fn steps_inside(step: &Step) -> usize {
    let mut count = 0;
    let mut left = vec![step];
    while let Some(step) = left.pop() {
        if let Step::If(inner) = step {
            count += inner.then.len() + inner.otherwise.len();
            left.extend(inner.then.iter().chain(&inner.otherwise));
        }
    }
    count
}

/// Whether the question called `ask` stands directly before a step that
/// cannot be undone. The engine then needs it to ask yes or no, and never to
/// carry on when nobody answers.
pub(super) fn guards_final(
    definition: &Definition,
    catalogue: &ActionCatalogue,
    ask: &StepId,
) -> bool {
    fn after<'a>(steps: &'a [Step], id: &StepId, depth: usize) -> Option<Beside<'a>> {
        for (at, step) in steps.iter().enumerate() {
            if step.id() == id {
                return Some(Beside(steps.get(at + 1)));
            }
            if let Step::If(inner) = step
                && depth < MAX_READ_DEPTH
            {
                for branch in [&inner.then, &inner.otherwise] {
                    if let Some(found) = after(branch, id, depth + 1) {
                        return Some(found);
                    }
                }
            }
        }
        None
    }
    match after(&definition.steps, ask, 0) {
        Some(Beside(Some(Step::Do(step)))) => {
            catalogue.facts(&step.action).strictest_class(&step.inputs)
                == sovra_core::workflows::EffectClass::Final
        }
        Some(Beside(
            Some(Step::AskMeFirst(_) | Step::If(_) | Step::Wait(_) | Step::Stop(_)) | None,
        ))
        | None => false,
    }
}

/// The inputs of an action in the order its sentence names them, then any
/// its sentence does not name.
pub(super) fn input_order(spec: &ActionSpec) -> Vec<&String> {
    use sovra_core::workflows::Phrase;
    let mut order: Vec<&String> = Vec::new();
    for phrase in &spec.sentence {
        let named = match phrase {
            Phrase::Input(input)
            | Phrase::WhenGiven { input, .. }
            | Phrase::WhenYes { input, .. } => Some(input),
            Phrase::Words(_) => None,
        };
        if let Some((name, _)) = named.and_then(|input| spec.inputs.get_key_value(input))
            && !order.contains(&name)
        {
            order.push(name);
        }
    }
    for name in spec.inputs.keys() {
        if !order.contains(&name) {
            order.push(name);
        }
    }
    order
}
