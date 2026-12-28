//! What the step list and the step editor both need to know about a step:
//! its kind and icon, what an earlier step gives back that it may use, how a
//! length of time is typed, and what a new step starts as.
//!
//! Nothing here changes a workflow. Every sentence about a step comes from
//! `sovra_core::workflows::sentences`, whether a workflow is right is the
//! checker's business, and what a step may use from the steps before it is
//! `sovra_core::workflows::earlier_results`, which asks the checker's own
//! rules.

use std::collections::BTreeMap;

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::{App, ElementId, ParentElement as _, SharedString, Styled as _, div};
use sovra_core::workflows::{
    ActionCatalogue, ActionName, ActionSpec, BoxKind, BuiltinAction, Comparison, Definition,
    DoStep, Input, MAX_READ_DEPTH, Reference, Severity, Shape, Slot, Step, StepId, Wanted,
    earlier_results,
};

use super::apps::WorkflowApps;
use super::new_step::{StepKind, cannot_add, new_step as started};

pub(super) const fn kind_of(step: &Step) -> BoxKind {
    match step {
        Step::Do(_) => BoxKind::Do,
        Step::AskMeFirst(_) => BoxKind::AskMeFirst,
        Step::If(_) => BoxKind::If,
        Step::Wait(_) => BoxKind::Wait,
        Step::Stop(_) => BoxKind::Stop,
    }
}

/// The icons of each kind of box and of each mark are the picture's own: one
/// table, so a step looks the same in the picture, the list and the editor.
pub(super) use super::flow_canvas::{app_icon, kind_icon, mark_icon};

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

/// The words a list shows for an action.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct ActionWords {
    pub(super) title: String,
    /// What it does. In the words of its app, and maybe none, for a connected one.
    pub(super) about: String,
}

/// The words a list shows for an action, when it is one a person may pick.
pub(super) fn action_words(apps: &WorkflowApps, name: &ActionName) -> Option<ActionWords> {
    if let Some(thing) = apps.thing(name) {
        return Some(ActionWords {
            title: thing.title.clone(),
            about: thing.about.clone(),
        });
    }
    BuiltinAction::named(name)
        .and_then(BuiltinAction::pick)
        .map(|pick| ActionWords {
            title: pick.title.to_owned(),
            about: pick.description.to_owned(),
        })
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

/// The kind of value `reference` gives, when it is one `user` may use.
pub(super) fn shape_of(
    definition: &Definition,
    catalogue: &ActionCatalogue,
    user: &StepId,
    reference: &Reference,
) -> Option<Shape> {
    earlier_results(definition, catalogue, user, None, Wanted::LookAt)
        .into_iter()
        .flat_map(|step| step.fields)
        .find(|result| result.reference == *reference)
        .map(|result| result.shape)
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
    /// The kinds that are not an action, in the order a chooser shows them.
    pub(super) const OTHERS: [Self; 4] = [Self::AskMeFirst, Self::If, Self::Wait, Self::Stop];

    /// The kind of step this is, as the pane's own chooser names it. Its
    /// title, the line about it and the step it starts as are that chooser's
    /// (`new_step`), so a step added from here and one added from the
    /// picture are the same step.
    pub(super) const fn kind(&self) -> StepKind {
        match self {
            Self::Do(_) => StepKind::Do,
            Self::AskMeFirst => StepKind::AskMeFirst,
            Self::If => StepKind::If,
            Self::Wait => StepKind::Wait,
            Self::Stop => StepKind::Stop,
        }
    }

    pub(super) const fn icon(&self) -> IconName {
        kind_icon(match self {
            Self::Do(_) => BoxKind::Do,
            Self::AskMeFirst => BoxKind::AskMeFirst,
            Self::If => BoxKind::If,
            Self::Wait => BoxKind::Wait,
            Self::Stop => BoxKind::Stop,
        })
    }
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

/// A new step of the kind a person picked, for the gap `at`: the step the
/// pane's own chooser would add there. When that kind cannot go there, the
/// reason in plain words.
pub(super) fn new_step(
    definition: &Definition,
    apps: &WorkflowApps,
    at: &Slot,
    picked: &NewStep,
) -> Result<Step, String> {
    let kind = picked.kind();
    if let Some(why) = cannot_add(definition, kind, at) {
        return Err(why.to_owned());
    }
    let action = match picked {
        NewStep::Do(action) => action_words(apps, action).map(|words| (action, words.title)),
        NewStep::AskMeFirst | NewStep::If | NewStep::Wait | NewStep::Stop => None,
    };
    let action = action
        .as_ref()
        .map(|(action, title)| ((*action).clone(), title.as_str()));
    started(definition, apps.actions(), kind, action, at)
        .ok_or_else(|| "This Sovra does not have that action.".to_owned())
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
    /// The step after one that was found. `None` at the end of its list.
    struct Beside<'a>(Option<&'a Step>);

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

/// Whether the step that stands at `slot` now cannot be undone, so that a
/// question put there is what lets it go on.
pub(super) fn is_final_at(definition: &Definition, catalogue: &ActionCatalogue, slot: &Slot) -> bool {
    match definition
        .sequence(&slot.sequence)
        .and_then(|steps| steps.get(slot.index))
    {
        Some(Step::Do(step)) => {
            catalogue.facts(&step.action).strictest_class(&step.inputs)
                == sovra_core::workflows::EffectClass::Final
        }
        Some(Step::AskMeFirst(_) | Step::If(_) | Step::Wait(_) | Step::Stop(_)) | None => false,
    }
}

/// The inputs of an action in the order its sentence names them, then any
/// its sentence does not name. Where one of them is a file, the folder it is in
/// stands before it: that is how a person looks for one.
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
    if let Some((file, folder)) =
        BuiltinAction::named(&spec.name).and_then(BuiltinAction::file_and_folder)
        && let Some(file) = order.iter().position(|name| *name == file)
        && let Some(folder) = order.iter().position(|name| *name == folder)
        && file < folder
    {
        let folder = order.remove(folder);
        order.insert(file, folder);
    }
    order
}
