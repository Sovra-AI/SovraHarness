//! A workflow in plain words: one sentence per step, and the "What this can do"
//! card.
//!
//! Both are written from the definition and the action catalogue by fixed rules.
//! No model is involved, so the words a person reads before turning a workflow
//! on are exactly what the steps say and cannot be talked round.
//!
//! A sentence is one line, whatever is in it. The words a workflow holds, and
//! what a step read, stand in quotes with a mark where a line break was, so
//! nothing in them can start a line that reads as Sovra's own.

use std::collections::BTreeMap;
use std::fmt;

use serde::Serialize;

use super::builtin::{BuiltinAction, OutputLabel};
use super::connected::{ANSWER, connected_tool, input_words, unknown_words};
use super::definition::{
    ANSWERED, APPROVED, AskKind, AskStep, Branch, CHOICE, Comparison, Definition, DoStep,
    FieldKind, FormField, IfStep, Input, OnExpiry, Part, Reference, Step, StepId, Template, Value,
    WaitFor, When, Who,
};
use super::effects::{
    ActionCatalogue, ActionFacts, ActionName, ActionSpec, EffectClass, InputSpec, Phrase,
    PlaceKind, TextRule, UndoDeclaration, UndoSource, folder_name,
};
use super::run::{Covered, StandIn};
use super::shown::{in_quotes, inside_quotes, on_one_line, shortened};
use crate::time_zone::LocalZone;
use crate::{ScheduleCadence, Timestamp, Weekday};

mod in_short;

pub use in_short::{in_short, step_in_short};

/// One line of a workflow read aloud.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Sentence {
    /// The step this line is about. `None` for the **When** line and for an
    /// "Otherwise:" heading.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub step: Option<StepId>,
    /// "1", "2.1": the number shown beside the step.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub number: Option<String>,
    /// How far in the line sits: the number of **If** steps around it.
    pub depth: usize,
    pub text: String,
}

impl fmt::Display for Sentence {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for _ in 0..self.depth {
            f.write_str("  ")?;
        }
        if let Some(number) = &self.number {
            write!(f, "{number}. ")?;
        }
        f.write_str(&self.text)
    }
}

/// What a workflow may read, change and send, and when it asks.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct CanDoCard {
    pub reads: Vec<String>,
    pub changes: Vec<String>,
    pub sends: Vec<String>,
    pub asks: Vec<String>,
}

impl CanDoCard {
    /// The card as text, one heading per part.
    pub fn text(&self) -> String {
        let mut text = String::from("What this can do\n");
        let parts = [
            ("It reads:", &self.reads, "Nothing"),
            ("It can change:", &self.changes, "Nothing"),
            ("It can send to:", &self.sends, "Nowhere"),
            ("It will ask:", &self.asks, "Never"),
        ];
        for (heading, lines, none) in parts {
            text.push('\n');
            text.push_str(heading);
            text.push('\n');
            if lines.is_empty() {
                text.push_str("- ");
                text.push_str(none);
                text.push('\n');
            }
            for line in lines {
                text.push_str("- ");
                text.push_str(line);
                text.push('\n');
            }
        }
        text
    }
}

/// The workflow as sentences: when it starts, then every step in order.
///
/// `zone` is the person's time zone, used only to read out a moment a **Wait**
/// names.
pub fn sentences(
    definition: &Definition,
    catalogue: &ActionCatalogue,
    zone: &LocalZone,
) -> Vec<Sentence> {
    let writer = Writer::new(definition, catalogue, zone);
    let mut lines = vec![Sentence {
        step: None,
        number: None,
        depth: 0,
        text: when_words(definition.when),
    }];
    for row in definition.outline() {
        if row.branch == Branch::Otherwise && row.first_in_branch {
            lines.push(Sentence {
                step: None,
                number: None,
                depth: row.depth.saturating_sub(1),
                text: "Otherwise:".to_owned(),
            });
        }
        lines.push(Sentence {
            step: Some(row.step.id().clone()),
            number: Some(row.number.clone()),
            depth: row.depth,
            text: writer.step(row.step),
        });
    }
    lines
}

/// The "What this can do" card for a workflow.
pub fn can_do_card(
    definition: &Definition,
    catalogue: &ActionCatalogue,
    zone: &LocalZone,
) -> CanDoCard {
    let writer = Writer::new(definition, catalogue, zone);
    let mut card = CanDoCard::default();
    let add = |lines: &mut Vec<String>, line: String| {
        let line = on_one_line(&line);
        if !lines.contains(&line) {
            lines.push(line);
        }
    };
    for row in definition.outline() {
        match row.step {
            Step::Do(step) => {
                let Some(spec) = catalogue
                    .get(&step.action)
                    .filter(|spec| spec.declared_class.is_some())
                else {
                    // Nobody has said what this does, so the card says the
                    // most it could do.
                    let called = unknown_words(&step.action)
                        .unwrap_or_else(|| in_quotes(step.action.as_str()));
                    add(
                        &mut card.changes,
                        format!(
                            "Whatever {called} changes. Sovra does not know what it does, so \
                             it treats it as something that cannot be put back"
                        ),
                    );
                    add(
                        &mut card.sends,
                        format!(
                            "Wherever {called} sends. Sovra does not know what it does, so \
                             it treats it as sending information out"
                        ),
                    );
                    continue;
                };
                // What is touched, and each place the step names for it in
                // full: `Files in a folder: "/home/sam/Paid"`. An
                // action that names no place is listed by what it touches.
                let listed = |what: &str, kind: PlaceKind, ending: &str| -> Vec<String> {
                    let what = capitalised(what);
                    let places = places_named(spec, &step.inputs, kind);
                    if places.is_empty() {
                        return vec![format!("{what}{ending}")];
                    }
                    places
                        .into_iter()
                        .map(|place| format!("{what}: {place}{ending}"))
                        .collect()
                };
                // The card says the most this step could do as it is written.
                let facts = spec.facts();
                let class = facts.strictest_class(&step.inputs);
                let way_back = match class {
                    EffectClass::Reads => None,
                    EffectClass::RepeatSafe | EffectClass::CanBeUndone
                        if facts.undo_of_call(class).is_some() =>
                    {
                        Some(HAS_A_WAY_BACK)
                    }
                    EffectClass::RepeatSafe | EffectClass::CanBeUndone | EffectClass::Final => {
                        Some(HAS_NO_WAY_BACK)
                    }
                };
                match way_back.map(|says| format!(". {says}")) {
                    None => {
                        for line in listed(&spec.touches, PlaceKind::ReadsFrom, "") {
                            add(&mut card.reads, line);
                        }
                    }
                    Some(ending) => {
                        // A step that changes one place may read from
                        // another: a copy reads the folder it copies from.
                        let touches = capitalised(&spec.touches);
                        for place in places_named(spec, &step.inputs, PlaceKind::ReadsFrom) {
                            add(&mut card.reads, format!("{touches}: {place}"));
                        }
                        for line in listed(&spec.touches, PlaceKind::Changes, &ending) {
                            add(&mut card.changes, line);
                        }
                    }
                }
                if let Some(sends_to) = &spec.sends_to {
                    for line in listed(sends_to, PlaceKind::SendsTo, "") {
                        add(&mut card.sends, line);
                    }
                }
            }
            Step::AskMeFirst(step) => add(
                &mut card.asks,
                format!(
                    "At step {}, it asks {}: {} {}",
                    row.number,
                    any_of(&step.who),
                    writer.template(&step.question),
                    expiry_words(step)
                ),
            ),
            Step::If(_) | Step::Wait(_) | Step::Stop(_) => {}
        }
    }
    card
}

// ---------------------------------------------------------------------------
// The way back
// ---------------------------------------------------------------------------
//
// An action declares what would put it back, and every run writes that down.
// Nothing in this version of Sovra does it: there is no **Put it back** yet.
// So no sentence may promise it. Everything the core says about a way back is
// written here, to be changed in this one place when that button exists.

/// What the card says of a change that has a way back, after what is changed.
/// When Sovra can do it: "This can be put back".
pub(super) const HAS_A_WAY_BACK: &str = "There is a way back, but Sovra cannot do it for you yet";
/// And of one that has none.
pub(super) const HAS_NO_WAY_BACK: &str = "This cannot be put back";

/// What would put a step back, as the picture's undo lane and a trial show
/// it. `phrase` is the undo action read out. When Sovra can do it: "Put it
/// back: …".
pub(super) fn way_back_words(phrase: &str) -> String {
    format!("The way back: {phrase}.")
}

/// What a trial says in that place of a step that changes something and
/// declares nothing that would put it back.
pub(super) fn no_way_back_words() -> String {
    format!("{HAS_NO_WAY_BACK}.")
}

/// What a step that is not in the workflow is called. The name it was saved
/// under was never shown to anybody.
pub(super) const REMOVED_STEP: &str = "a step that was removed";

/// What made an earlier result, as far as that decides what the result is
/// called.
#[derive(Debug, Clone, Copy)]
pub(super) enum MadeBy<'a> {
    /// An **Ask me first**, by the kind of answer it takes: its answer, its
    /// choice, or what was put into one of its boxes.
    Question(&'a AskKind),
    /// An action, which names what it gives back.
    Action(&'a ActionName),
    /// A step that gives nothing back, or one that is not there.
    Nothing,
}

impl<'a> MadeBy<'a> {
    pub(super) fn step(step: Option<&'a Step>) -> Self {
        match step {
            Some(Step::AskMeFirst(step)) => Self::Question(&step.answer),
            Some(Step::Do(step)) => Self::Action(&step.action),
            Some(Step::If(_) | Step::Wait(_) | Step::Stop(_)) | None => Self::Nothing,
        }
    }
}

/// The longest a sentence writes out the words beside a box of a form, in
/// letters.
const MAX_BOX_WORDS_CHARS: usize = 60;

/// What an earlier result is called, in every sentence about it.
#[derive(Debug)]
pub(super) struct Called {
    before: String,
    after: &'static str,
}

impl Called {
    /// What `field` of a result made by `made_by` is called. A field nobody
    /// gave a label reads by its own name.
    pub(super) fn of(made_by: MadeBy<'_>, field: &[String]) -> Self {
        let label = match (made_by, field) {
            (MadeBy::Question(asked), [name]) => return Self::answer(asked, name),
            // Not to be taken for what a person answered.
            (MadeBy::Action(action), [name])
                if name == ANSWER && connected_tool(action).is_some() =>
            {
                return Self::thing("the app's answer".to_owned());
            }
            (MadeBy::Action(action), [name]) => {
                BuiltinAction::named(action).and_then(|action| action.output_label(name))
            }
            (MadeBy::Question(_) | MadeBy::Action(_) | MadeBy::Nothing, _) => None,
        };
        match label {
            Some(OutputLabel { before, after }) => Self {
                before: before.to_owned(),
                after,
            },
            None => Self::thing(on_one_line(&field_words(field))),
        }
    }

    /// What the answer `name` of a question is called.
    ///
    /// A box of a form goes by the words beside it, which is all a person
    /// knows it by: the name its answer is saved under is one the editor made
    /// up. That name is said only for a box the form does not have, because
    /// nobody can tell any more what stood beside it.
    fn answer(asked: &AskKind, name: &str) -> Self {
        let in_a_box = match asked {
            AskKind::Form { fields } if is_one_answer(fields) && fields[0].name == name => {
                Some("the answer".to_owned())
            }
            AskKind::Form { fields } => box_words(fields, name),
            AskKind::Approval | AskKind::Choice { .. } => None,
        };
        match (name, in_a_box) {
            (ANSWERED, _) => Self {
                before: "whether it".to_owned(),
                after: "was answered",
            },
            (_, Some(words)) => Self::thing(words),
            (APPROVED, None) => Self::thing("the answer".to_owned()),
            (CHOICE, None) => Self::thing("the choice".to_owned()),
            (name, None) => Self::thing(format!(
                "an answer called {}",
                in_quotes(&shortened(name, MAX_BOX_WORDS_CHARS))
            )),
        }
    }

    /// Something whose name is all said before the step it came from.
    fn thing(before: String) -> Self {
        Self { before, after: "" }
    }

    /// By itself: "the text", "whether the folder was new".
    pub(super) fn alone(&self) -> String {
        self.around("")
    }

    /// With the step it came from, "step 1": "the text from step 1",
    /// "whether the folder from step 1 was new".
    pub(super) fn with_step(&self, step: &str) -> String {
        self.around(&format!(" from {step}"))
    }

    /// Of a step that was not really done: "the text step 1 would give back",
    /// "step 1 would say whether the folder was new".
    pub(super) fn not_given(&self, step: &str) -> String {
        if self.after.is_empty() {
            format!("{} {step} would give back", self.before)
        } else {
            format!("{step} would say {}", self.alone())
        }
    }

    fn around(&self, middle: &str) -> String {
        let mut words = format!("{}{middle}", self.before);
        if !self.after.is_empty() {
            words.push(' ');
            words.push_str(self.after);
        }
        words
    }
}

/// The words beside the box of a question that is answered in one box. They say nothing the
/// question does not, so no sentence repeats them.
pub const YOUR_ANSWER: &str = "Your answer";

/// Whether `fields` are the one box a person writes their answer to the question in.
fn is_one_answer(fields: &[FormField]) -> bool {
    matches!(fields, [only] if only.label.trim() == YOUR_ANSWER)
}

/// What was put into the box of `fields` that is saved as `name`: `the answer to
/// "Who sent it?"`. Of boxes with the same words beside them it says which one,
/// and a box with no words beside it goes by its place in the form. `None` when
/// the form has no such box.
fn box_words(fields: &[FormField], name: &str) -> Option<String> {
    // As a sentence shows them, so two that read the same count as the same.
    let beside: Vec<Option<String>> = fields
        .iter()
        .map(|field| {
            let words = field.label.trim();
            (!words.is_empty()).then(|| in_quotes(&shortened(words, MAX_BOX_WORDS_CHARS)))
        })
        .collect();
    let at = fields.iter().position(|field| field.name == name)?;
    let (before, from_here) = beside.split_at(at);
    let Some(words) = from_here.first()?.as_ref() else {
        return Some(match fields {
            [_] => "the answer".to_owned(),
            _ => format!("the {} answer", which_words(at)),
        });
    };
    let alike = |boxes: &[Option<String>]| {
        boxes
            .iter()
            .filter(|others| others.as_ref() == Some(words))
            .count()
    };
    Some(if alike(&beside) > 1 {
        format!("the answer to the {} {words}", which_words(alike(before)))
    } else {
        format!("the answer to {words}")
    })
}

/// "first" for 0, "second" for 1: a place in a form. A form the checker lets
/// through has no more than ten boxes.
fn which_words(at: usize) -> String {
    const FIRST: [&str; 10] = [
        "first", "second", "third", "fourth", "fifth", "sixth", "seventh", "eighth", "ninth",
        "tenth",
    ];
    FIRST
        .get(at)
        .map_or_else(|| format!("number {}", at + 1), |word| (*word).to_owned())
}

/// "the invoice total": a field of a result, in words made from its name. The
/// whole result is "the result". [`Called`] uses this for a field that has no
/// label of its own.
///
/// A name with anything in it but letters, digits, "_" and "-" is no name a
/// step gives back. The checker refuses it, and until then it stands in quotes.
pub(super) fn field_words(field: &[String]) -> String {
    if field.is_empty() {
        return "the result".to_owned();
    }
    let is_plain = |name: &str| {
        !name.is_empty()
            && name
                .chars()
                .all(|letter| letter.is_alphanumeric() || matches!(letter, '_' | '-'))
    };
    let names: Vec<String> = field
        .iter()
        .map(|name| {
            if is_plain(name) {
                name.replace('_', " ")
            } else {
                in_quotes(name)
            }
        })
        .collect();
    format!("the {}", names.join(" "))
}

/// What every sentence about `definition` calls an earlier result: "the text
/// from step 1". It is named for what it is: the answer and the choice of an
/// **Ask me first**, the words beside a box of its form, and what an action
/// calls each thing it gives back ([`BuiltinAction::output_label`]). A step's
/// sentence puts the same words in
/// square brackets, so a picker that shows these shows what the sentence will
/// say.
pub fn result_words(definition: &Definition, reference: &Reference) -> String {
    let made_by = MadeBy::step(definition.find(&reference.step));
    reference_words(&definition.numbers(), made_by, reference)
}

/// [`result_words`], for whoever has the numbers and the step already.
pub(super) fn reference_words(
    numbers: &BTreeMap<StepId, String>,
    made_by: MadeBy<'_>,
    reference: &Reference,
) -> String {
    let from = numbers.get(&reference.step).map_or_else(
        || REMOVED_STEP.to_owned(),
        |number| format!("step {number}"),
    );
    match (made_by, reference.field.as_slice()) {
        // Here the step is what was answered, and nothing came from it.
        (MadeBy::Question(_), [field]) if field == ANSWERED => {
            format!("whether {from} was answered")
        }
        (made_by, field) => Called::of(made_by, field).with_step(&from),
    }
}

/// "1 day", "2 hours and 30 minutes": a length of time in at most two units.
pub(super) fn span_words(ms: u64) -> String {
    const UNITS: [(u64, &str, &str); 4] = [
        (86_400_000, "day", "days"),
        (3_600_000, "hour", "hours"),
        (60_000, "minute", "minutes"),
        (1_000, "second", "seconds"),
    ];
    let mut left = ms;
    let mut parts = Vec::new();
    for (size, one, many) in UNITS {
        let count = left / size;
        left %= size;
        if count > 0 && parts.len() < 2 {
            parts.push(format!("{count} {}", if count == 1 { one } else { many }));
        }
    }
    if parts.is_empty() {
        "less than a second".to_owned()
    } else {
        parts.join(" and ")
    }
}

/// "25 December 2026 at 9:05": a moment on the clock of someone in `zone`.
pub(super) fn moment_words(at: Timestamp, zone: &LocalZone) -> String {
    let local = zone.local(at);
    format!(
        "{} at {}:{:02}",
        zone.day_words(at),
        local.hour,
        local.minute
    )
}

/// "a", "a or b", "a, b or c".
pub(super) fn any_of_words(items: &[String]) -> String {
    match items {
        [] => String::new(),
        [only] => only.clone(),
        [rest @ .., last] => format!("{} or {last}", rest.join(", ")),
    }
}

pub(super) fn all_of_words(items: &[String]) -> String {
    match items {
        [] => String::new(),
        [only] => only.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

/// `you`, `"Sam"`, `you, "Sam" or "Kim"`: people, in a sentence said to the
/// person this Sovra belongs to, on one line.
pub fn people_words(who: &[Who]) -> String {
    people(who, "you")
}

/// The same in a sentence of the workflow's, where that person is "me".
fn any_of(who: &[Who]) -> String {
    people(who, "me")
}

fn people(who: &[Who], me: &str) -> String {
    let names: Vec<String> = who.iter().map(|who| named_in(who, me)).collect();
    any_of_words(&names)
}

/// How a sentence names `who`: `me`, as that sentence calls the person this
/// Sovra belongs to, or anyone else by name. Who may answer is written in the
/// workflow, so a name is the workflow's own words and stands in quotes.
pub(super) fn named_in(who: &Who, me: &str) -> String {
    match who {
        Who::Me => me.to_owned(),
        Who::Person { name } => own_words(name),
    }
}

/// What stands where the person has not typed anything yet.
const TO_FILL_IN: &str = "(to fill in)";

/// Words the person types, in quotes, or that they are still to be typed.
fn own_words(text: &str) -> String {
    if text.trim().is_empty() {
        TO_FILL_IN.to_owned()
    } else {
        in_quotes(text.trim())
    }
}

fn quoted(items: &[String]) -> Vec<String> {
    items.iter().map(|item| own_words(item)).collect()
}

/// `text` with a capital first letter. Text that starts with anything but a
/// letter (a bracket, a quote, a number) comes back as it is.
pub(super) fn capitalised(text: &str) -> String {
    let mut letters = text.chars();
    match letters.next() {
        Some(first) if first.is_alphabetic() => first.to_uppercase().chain(letters).collect(),
        Some(_) | None => text.to_owned(),
    }
}

fn when_words(when: When) -> String {
    match when {
        When::ByHand => "When: I press Run.".to_owned(),
        // A start time the checker refuses has no schedule to read out.
        When::AtATime { cadence } => cadence.to_cadence().map_or_else(
            || "When: at a time Sovra cannot use.".to_owned(),
            |cadence| format!("When: {}.", cadence_words(cadence)),
        ),
    }
}

/// The schedule's own label, set inside a sentence: only a day's name keeps
/// its capital.
fn cadence_words(cadence: ScheduleCadence) -> String {
    let label = cadence.label();
    match cadence {
        ScheduleCadence::Weekly { weekday, .. } => {
            debug_assert!(label.starts_with(Weekday::label(weekday)));
            label
        }
        ScheduleCadence::Daily { .. }
        | ScheduleCadence::Weekdays { .. }
        | ScheduleCadence::EveryHours { .. }
        | ScheduleCadence::EveryMinutes { .. }
        | ScheduleCadence::EveryFor { .. }
        | ScheduleCadence::Once { .. }
        | ScheduleCadence::OnceAt { .. } => {
            let mut letters = label.chars();
            letters.next().map_or_else(String::new, |first| {
                first.to_lowercase().chain(letters).collect()
            })
        }
    }
}

fn expiry_words(step: &AskStep) -> String {
    let within = span_words(step.expires_after_ms);
    match &step.on_expiry {
        OnExpiry::Refuse => format!("If nobody answers within {within}, the workflow stops."),
        OnExpiry::Skip => {
            format!("If nobody answers within {within}, it carries on without an answer.")
        }
        OnExpiry::AskSomeoneElse {
            who,
            expires_after_ms,
        } => format!(
            "If nobody answers within {within}, it asks {} and waits {} more. If there is still \
             no answer, the workflow stops.",
            any_of(who),
            span_words(*expires_after_ms)
        ),
    }
}

/// What starts the workflow, as the step list words it after "When:", full
/// stop included: "weekdays at 9:00." Whoever has to say when a workflow
/// starts in the middle of a sentence of its own uses this.
pub(super) fn when_phrase(when: When) -> String {
    without_lead(when_words(when), "When: ")
}

/// The **When** line without its leading "When:", for a box whose header
/// already says it: "I press Run.", "Weekdays at 9:00." It stands by itself
/// under that header, so it starts with a capital.
pub(super) fn when_without_kind(when: When) -> String {
    capitalised(&when_phrase(when))
}

fn without_lead(sentence: String, lead: &str) -> String {
    match sentence.strip_prefix(lead) {
        Some(rest) => rest.to_owned(),
        None => sentence,
    }
}

/// Writes the sentences of one workflow. The picture uses it too, for the
/// words in a box and for what an undo would do.
pub(super) struct Writer<'a> {
    catalogue: &'a ActionCatalogue,
    zone: &'a LocalZone,
    numbers: BTreeMap<StepId, String>,
    steps: BTreeMap<&'a StepId, &'a Step>,
    /// The most one run may take.
    run_time_ms: u64,
}

impl<'a> Writer<'a> {
    pub(super) fn new(
        definition: &'a Definition,
        catalogue: &'a ActionCatalogue,
        zone: &'a LocalZone,
    ) -> Self {
        let mut steps = BTreeMap::new();
        for row in definition.outline() {
            steps.entry(row.step.id()).or_insert(row.step);
        }
        Self {
            catalogue,
            zone,
            numbers: definition.numbers(),
            steps,
            run_time_ms: definition.limits.run_time_ms,
        }
    }

    /// A step in one sentence, on one line.
    fn step(&self, step: &Step) -> String {
        on_one_line(&self.said(step))
    }

    fn said(&self, step: &Step) -> String {
        match step {
            Step::Do(step) => self.do_words(step),
            Step::AskMeFirst(step) => self.ask_words(step),
            Step::If(step) => self.if_words(step),
            Step::Wait(step) => match step.wait {
                WaitFor::Duration { ms } => format!("Wait {}.", span_words(ms)),
                // It has as long as the run has, which its limits say.
                WaitFor::Until { at, at_most_ms } if at_most_ms == self.run_time_ms => {
                    format!("Wait until {}.", moment_words(at, self.zone))
                }
                WaitFor::Until { at, at_most_ms } => format!(
                    "Wait until {}, and no longer than {}.",
                    moment_words(at, self.zone),
                    span_words(at_most_ms)
                ),
            },
            Step::Stop(step) => format!("Stop and say: {}.", self.template(&step.message)),
        }
    }

    /// A step's sentence without its leading kind word, for a box whose
    /// header already says the kind: `Move the file "a.pdf" into "Paid".`
    /// under "3 Do". It is [`Self::step`] with its start taken off, so the
    /// step list and the picture cannot disagree.
    ///
    /// Standing by itself under a heading, the line starts with a capital
    /// when it starts with a letter. One that starts with an earlier result
    /// in brackets, a quoted question or a number is left as it is.
    pub(super) fn step_without_kind(&self, step: &Step) -> String {
        let lead = match step {
            Step::Do(_) => "Do: ",
            Step::AskMeFirst(_) => "Ask me first: ",
            Step::If(_) => "If ",
            Step::Wait(_) => "Wait ",
            Step::Stop(_) => "Stop and ",
        };
        capitalised(&without_lead(self.step(step), lead))
    }

    /// An action with these inputs as a phrase, with no kind word before it
    /// and no full stop after: `move the file "a.pdf" into "Paid"`. A **Do**
    /// step reads this way, and so does what would put one back.
    pub(super) fn action_phrase(
        &self,
        action: &ActionName,
        inputs: &BTreeMap<String, Input>,
    ) -> String {
        let Some(spec) = self.catalogue.get(action) else {
            return not_known(action);
        };
        action_words(&spec.sentence, |name| {
            Some(self.given(inputs.get(name)?, spec.inputs.get(name)))
        })
    }

    /// What would put `step` back: the undo it declares, read out with what
    /// the step is given, and with what the step gives back called by name.
    pub(super) fn way_back(&self, step: &DoStep, undo: &UndoDeclaration) -> String {
        let Some(spec) = self.catalogue.get(&undo.action) else {
            return way_back_words(&not_known(&undo.action));
        };
        way_back_words(&action_words(&spec.sentence, |name| {
            Some(match undo.inputs.get(name)? {
                UndoSource::Input(given) => {
                    self.given(step.inputs.get(given)?, spec.inputs.get(name))
                }
                UndoSource::Result(field) => Said::gave_back(self.reference(&Reference {
                    step: step.id.clone(),
                    field: field.clone(),
                })),
            })
        }))
    }

    /// How `input` reads when it fills the input `spec` describes.
    fn given(&self, input: &Input, spec: Option<&InputSpec>) -> Said {
        Said::given(
            match input {
                Input::Value(value) => value_in(value, spec),
                Input::From(_) | Input::Template(_) | Input::Blank { .. } => self.input(input),
            },
            match input {
                Input::Value(Value::YesNo(yes)) => Some(*yes),
                // Anything else is not a plain yes or no, or is only known
                // once the workflow runs.
                Input::Value(
                    Value::Text(_) | Value::Number(_) | Value::List(_) | Value::Record(_),
                )
                | Input::From(_)
                | Input::Template(_)
                | Input::Blank { .. } => None,
            },
        )
    }

    fn do_words(&self, step: &DoStep) -> String {
        format!("Do: {}.", self.action_phrase(&step.action, &step.inputs))
    }

    fn ask_words(&self, step: &AskStep) -> String {
        let answer = match &step.answer {
            AskKind::Approval => "The answer is yes or no.".to_owned(),
            AskKind::Choice { options } => {
                format!("The answer is one of: {}.", any_of_words(&quoted(options)))
            }
            AskKind::Form { fields } if is_one_answer(fields) => match fields[0].kind {
                FieldKind::Text => "The answer is in my own words.".to_owned(),
                FieldKind::Number => "The answer is a number.".to_owned(),
                FieldKind::YesNo => "The answer is yes or no.".to_owned(),
            },
            AskKind::Form { fields } => {
                let labels: Vec<String> =
                    fields.iter().map(|field| own_words(&field.label)).collect();
                format!("The answer fills in: {}.", all_of_words(&labels))
            }
        };
        let who = if step.who == [Who::Me] {
            String::new()
        } else {
            format!(" It can be answered by {}.", any_of(&step.who))
        };
        let question = if step.question.says_nothing() {
            format!("{TO_FILL_IN}.")
        } else {
            self.template(&step.question)
        };
        format!(
            "Ask me first: {question} {answer}{who} {}",
            expiry_words(step)
        )
    }

    fn if_words(&self, step: &IfStep) -> String {
        let left = format!("[{}]", self.reference(&step.left));
        let test = match &step.test {
            Comparison::Equals { value } => format!("is {}", self.input(value)),
            Comparison::Contains { value } => format!("contains {}", self.input(value)),
            Comparison::IsMoreThan { value } => format!("is more than {}", self.input(value)),
            Comparison::IsEmpty => "is empty".to_owned(),
            Comparison::IsOneOf { values } => {
                let values: Vec<String> = values.iter().map(value_words).collect();
                format!("is one of {}", any_of_words(&values))
            }
        };
        format!("If {left} {test}:")
    }

    fn input(&self, input: &Input) -> String {
        match input {
            Input::Value(value) => value_words(value),
            Input::From(reference) => format!("[{}]", self.reference(reference)),
            Input::Template(template) => self.template(template),
            // A blank reads as the question that fills it in. Whoever wrote
            // the workflow worded that question.
            Input::Blank { ask } => format!("(to fill in: {})", in_quotes(ask.trim())),
        }
    }

    /// The text in quotes, with each earlier result shown in square brackets.
    fn template(&self, template: &Template) -> String {
        let mut text = String::from("\"");
        for part in &template.0 {
            match part {
                Part::Text(words) => text.push_str(&inside_quotes(words)),
                Part::From(reference) => {
                    text.push('[');
                    // A name in quotes inside it must not end these.
                    text.push_str(&inside_quotes(&self.reference(reference)));
                    text.push(']');
                }
            }
        }
        text.push('"');
        text
    }

    fn reference(&self, reference: &Reference) -> String {
        let made_by = MadeBy::step(self.steps.get(&reference.step).copied());
        reference_words(&self.numbers, made_by, reference)
    }
}

impl Covered {
    /// The folder the input `name` holds, as [`Self::words`] says it:
    /// `"Invoices"`. `None` when it holds none.
    pub(crate) fn folder_called(&self, name: &str) -> Option<String> {
        match self.inputs.get(name)? {
            Value::Text(location) => Some(in_quotes(folder_name(location))),
            Value::Number(_) | Value::YesNo(_) | Value::List(_) | Value::Record(_) => None,
        }
    }

    /// The action a yes covers, as a sentence with the real values in it:
    /// `send "Stay in" to "Family"`. It is written from the action by the same
    /// fixed rules as the workflow's own sentences, so what a question shows
    /// as the real thing cannot be worded by anything else.
    pub fn words(&self, catalogue: &ActionCatalogue) -> String {
        let Some(spec) = catalogue.get(&self.action) else {
            return not_known(&self.action);
        };
        call_words(&spec.sentence, &self.inputs, &spec.inputs, &self.stand_ins)
    }

    /// Every place the action a yes covers can reach, in full, one sentence
    /// each, with the part it plays: `Folder to move into: it can change
    /// things in "/home/sam/Paid".` The part is the label a picker shows for
    /// that input.
    ///
    /// [`Self::words`] shows a folder by its last name, as every sentence
    /// does. A screen that asks for a yes shows these beside it, so two
    /// folders of one name are never taken for each other, and neither is
    /// the one a file leaves for the one it goes to.
    pub fn places(&self, catalogue: &ActionCatalogue) -> Vec<String> {
        let Some(spec) = catalogue.get(&self.action) else {
            return Vec::new();
        };
        spec.places()
            .filter_map(|(name, kind)| {
                let value = self.inputs.get(name)?;
                let can = format!("can {} {}.", kind.words(), value_words(value));
                let label = spec.inputs.get(name).map_or("", |input| input.label.trim());
                Some(on_one_line(&match label {
                    "" => format!("It {can}"),
                    label => format!("{label}: it {can}"),
                }))
            })
            .collect()
    }
}

/// One call of an action as a phrase with the values it is given in it:
/// `move "a.pdf" from "Inbox" into "Paid"`. `specs` says what each input is,
/// so a folder reads by its last name.
///
/// `stand_ins` is only ever filled in a trial run. An input it names does
/// not hold real data. When the whole input is a stand-in, the words that
/// say so are read out in place of the value, so a stand-in number never
/// reads as a number; and a stand-in yes-or-no is never taken for a yes or
/// a no, so what a yes would do is still said.
pub(super) fn call_words(
    sentence: &[Phrase],
    inputs: &BTreeMap<String, Value>,
    specs: &BTreeMap<String, InputSpec>,
    stand_ins: &BTreeMap<String, StandIn>,
) -> String {
    action_words(sentence, |name| {
        let value = inputs.get(name)?;
        Some(value_said(value, specs.get(name), stand_ins.get(name)))
    })
}

/// How a value a call is given reads in its sentence. A stand-in reads as the
/// words that say so, and is no plain yes or no.
pub(super) fn value_said(
    value: &Value,
    spec: Option<&InputSpec>,
    stand_in: Option<&StandIn>,
) -> Said {
    Said::given(
        stand_in
            .and_then(|stand_in| stand_in.shown_as.clone())
            .unwrap_or_else(|| value_in(value, spec)),
        match value {
            Value::YesNo(yes) if stand_in.is_none() => Some(*yes),
            Value::YesNo(_)
            | Value::Text(_)
            | Value::Number(_)
            | Value::List(_)
            | Value::Record(_) => None,
        },
    )
}

/// What an input is called wherever Sovra speaks of it: the label the editor
/// shows above its field, so one field has one name. An input with no label
/// goes by the name it is saved under, with spaces for "_".
pub(super) fn input_name(name: &str, spec: Option<&InputSpec>) -> String {
    match spec.map(|spec| spec.label.trim()) {
        None | Some("") => name.replace('_', " "),
        Some(label) => label.to_owned(),
    }
}

/// [`input_name`] of an input of `action`, for a run. A run does not write
/// labels down, so they come from the actions built into this Sovra. Those of a
/// connected app are made again from what the run did write down, `facts`.
pub(super) fn input_name_in(action: &ActionName, name: &str, facts: &ActionFacts) -> String {
    if connected_tool(action).is_some()
        && let Some(input) = facts.inputs.get(name)
    {
        let names: Vec<&str> = facts.inputs.keys().map(String::as_str).collect();
        let looks = facts.class == EffectClass::Reads;
        return input_words(name, &input.shape, looks, &names).label;
    }
    let spec = BuiltinAction::named(action).map(BuiltinAction::spec);
    input_name(name, spec.as_ref().and_then(|spec| spec.inputs.get(name)))
}

/// How a fixed value reads in a sentence when it fills the input `spec`
/// describes. A folder is read out by its last name, which is what a person
/// calls it; where it is in full is on the card and beside a question.
pub(super) fn value_in(value: &Value, spec: Option<&InputSpec>) -> String {
    match (value, spec.and_then(|spec| spec.rule)) {
        (Value::Text(location), Some(TextRule::FolderLocation)) => in_quotes(folder_name(location)),
        (
            Value::Text(_),
            Some(TextRule::FileName | TextRule::EmailAddress | TextRule::OwnForm) | None,
        )
        | (
            Value::Number(_) | Value::YesNo(_) | Value::List(_) | Value::Record(_),
            Some(
                TextRule::FileName
                | TextRule::EmailAddress
                | TextRule::FolderLocation
                | TextRule::OwnForm,
            )
            | None,
        ) => value_words(value),
    }
}

/// The places of one kind that a step names, as the card lists them: a fixed
/// place in full, and one that is not fixed for what it is.
pub(super) fn places_named(
    spec: &ActionSpec,
    inputs: &BTreeMap<String, Input>,
    kind: PlaceKind,
) -> Vec<String> {
    spec.places()
        .filter(|(_, at)| *at == kind)
        .filter_map(|(name, _)| inputs.get(name))
        .map(place_words)
        .collect()
}

/// One place as it is given to a step, in words.
pub(super) fn place_words(input: &Input) -> String {
    match input {
        Input::Value(value) => value_words(value),
        Input::Blank { .. } => "not chosen yet".to_owned(),
        // The checker refuses this, and it is still said for what it is.
        Input::From(_) | Input::Template(_) => "taken from an earlier step".to_owned(),
    }
}

/// How an action Sovra does not have is named in place of its sentence.
pub(super) fn not_known(action: &ActionName) -> String {
    if let Some(called) = unknown_words(action) {
        return format!("use {called} in an app that is not connected here");
    }
    format!(
        "use {}, which this Sovra does not have",
        in_quotes(action.as_str())
    )
}

/// One input of an action, as a sentence needs it.
pub(super) struct Said {
    /// How its value reads: `"Paid"`, `[the total from step 1]`.
    words: String,
    /// Whether it is a plain yes or a plain no. `None` when it is anything
    /// else, or is only known once the workflow runs.
    yes: Option<bool>,
    /// Whether the sentence runs on into it, as it does only into what a way
    /// back takes from its own step.
    runs_on: bool,
}

impl Said {
    /// Something the call is given, in words that stand by themselves: in
    /// quotes, in brackets, or a number.
    fn given(words: String, yes: Option<bool>) -> Self {
        Self {
            words,
            yes,
            runs_on: false,
        }
    }

    /// What the step gave back, in the sentence that says what would put that
    /// step back: "the note from step 3". These are Sovra's own words, so they
    /// need no brackets, and what the sentence has just said is not said
    /// again: "remove the note from step 3".
    pub(super) fn gave_back(words: String) -> Self {
        Self {
            words,
            yes: None,
            runs_on: true,
        }
    }
}

/// An action's sentence. `said` gives each input the call is given, and
/// `None` for one that is left out.
///
/// This is the one writer of every sentence about an action: a line of the
/// step list, the words in a box of the picture, what would put a step back,
/// and the action a person says yes to. They differ only in what they know of
/// the inputs, so none of them can leave out what another says.
pub(super) fn action_words(sentence: &[Phrase], said: impl Fn(&str) -> Option<Said>) -> String {
    let mut text = String::new();
    for phrase in sentence {
        let piece = match phrase {
            Phrase::Words(words) => Some(words.clone()),
            Phrase::Input(name) => Some(match said(name) {
                Some(said) if said.runs_on => not_said_twice(&text, &said.words).to_owned(),
                Some(said) => said.words,
                None => "…".to_owned(),
            }),
            Phrase::WhenGiven { input, words } => said(input).map(|said| {
                let mut piece = words.trim().to_owned();
                join(&mut piece, &said.words);
                piece
            }),
            Phrase::WhenYes { input, words } => said(input).and_then(|said| match said.yes {
                Some(true) => Some(words.clone()),
                Some(false) => None,
                // It may turn out to be a yes, so what a yes would do is
                // said, with what decides it.
                None => Some(format!("{} if {} is yes", words.trim_end(), said.words)),
            }),
        };
        if let Some(piece) = piece {
            join(&mut text, &piece);
        }
    }
    on_one_line(&text)
}

/// `next` without the words `text` ends with: "from step 3" is what is left
/// of "the note from step 3" after "remove the note".
fn not_said_twice<'a>(text: &str, next: &'a str) -> &'a str {
    let ends_with = |words: &str| {
        text.strip_suffix(words)
            .is_some_and(|before| before.is_empty() || before.ends_with(' '))
    };
    next.match_indices(' ')
        .map(|(at, _)| next.split_at(at))
        .rfind(|(start, _)| ends_with(start))
        .map_or(next, |(_, rest)| rest.trim_start())
}

/// Adds `piece` to a sentence: after one space, or directly when it starts
/// with a mark that belongs to the word before it.
fn join(text: &mut String, piece: &str) {
    let piece = piece.trim();
    if piece.is_empty() {
        return;
    }
    let attaches = piece.starts_with([',', ';', ':', '.', ')']);
    if !text.is_empty() && !attaches {
        text.push(' ');
    }
    text.push_str(piece);
}

/// An action as a phrase with "…" where each input it always takes goes:
/// `send … to …`. What it says only for an input that may be left out is left
/// out here too.
pub(super) fn action_outline(sentence: &[Phrase]) -> String {
    action_words(sentence, |_| None)
}

pub(super) fn value_words(value: &Value) -> String {
    match value {
        Value::Text(text) => in_quotes(text),
        Value::Number(number) => number.words(),
        Value::YesNo(true) => "yes".to_owned(),
        Value::YesNo(false) => "no".to_owned(),
        Value::List(items) => {
            let items: Vec<String> = items.iter().map(value_words).collect();
            all_of_words(&items)
        }
        Value::Record(_) => "some details".to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_an_ask_me_first_still_needs_is_said_to_be_filled_in() {
        let nobody = || Who::Person {
            name: " ".to_owned(),
        };
        let asked = |answer: AskKind| {
            let mut definition = one_step("notify.show");
            definition.steps = vec![Step::AskMeFirst(AskStep {
                id: StepId::from("ask"),
                question: Template::plain(""),
                answer,
                who: vec![nobody()],
                expires_after_ms: 3_600_000,
                on_expiry: OnExpiry::AskSomeoneElse {
                    who: vec![nobody()],
                    expires_after_ms: 3_600_000,
                },
            })];
            // The first line says when it starts.
            sentences(&definition, &catalogue(), &LocalZone::utc())
                .remove(1)
                .text
        };
        assert_eq!(
            asked(AskKind::Approval),
            "Ask me first: (to fill in). The answer is yes or no. It can be answered by (to fill \
             in). If nobody answers within 1 hour, it asks (to fill in) and waits 1 hour more. If \
             there is still no answer, the workflow stops."
        );
        assert!(
            asked(AskKind::Choice {
                options: vec!["Keep it".to_owned(), String::new()],
            })
            .contains("The answer is one of: \"Keep it\" or (to fill in).")
        );
    }
    use crate::workflows::definition::{FieldKind, Limits, WaitStep};
    use crate::workflows::testing::{catalogue, invoices, morning_with_a_yes, one_step};

    fn read_aloud(definition: &Definition) -> String {
        let lines: Vec<String> = sentences(definition, &catalogue(), &LocalZone::utc())
            .iter()
            .map(ToString::to_string)
            .collect();
        lines.join("\n")
    }

    #[test]
    fn the_invoice_workflow_reads_as_sentences() {
        assert_eq!(
            read_aloud(&invoices()),
            "\
When: weekdays at 9:00.
1. Do: read the newest email labelled \"Invoices\".
2. If [the total from step 1] is more than 500:
  2.1. Ask me first: \"Pay [the sender from step 1] [the total from step 1]?\" The answer is yes or no. If nobody answers within 1 day, the workflow stops.
Otherwise:
  2.2. Do: show a notification saying \"Small invoice from [the sender from step 1]: [the total from step 1]\".
3. Do: move the email called [the subject from step 1] to the label \"Paid\"."
        );
    }

    #[test]
    fn the_morning_workflow_reads_as_sentences() {
        assert_eq!(
            read_aloud(&morning_with_a_yes()),
            "\
When: I press Run.
1. Do: look up today's weather in \"Dubai\".
2. If [the rain from step 1] is yes:
  2.1. Ask me first: \"It will rain. What should the family do?\" The answer is one of: \"Take an umbrella\" or \"Stay in\". It can be answered by me or \"Sam\". If nobody answers within 2 hours, it asks \"Sam\" and waits 1 hour more. If there is still no answer, the workflow stops.
  2.2. Ask me first: \"Go ahead?\" The answer is yes or no. If nobody answers within 10 minutes, the workflow stops.
  2.3. Do: send [the choice from step 2.1] to \"Family\".
3. Wait 10 minutes.
4. Stop and say: \"Morning summary finished: [the summary from step 1]\"."
        );
    }

    #[test]
    fn a_sentence_without_its_kind_word_is_the_same_sentence_with_its_start_taken_off() {
        let (catalogue, zone) = (catalogue(), LocalZone::utc());
        let definition = morning_with_a_yes();
        let writer = Writer::new(&definition, &catalogue, &zone);
        let short: Vec<String> = std::iter::once(when_without_kind(definition.when))
            .chain(
                definition
                    .outline()
                    .iter()
                    .map(|row| writer.step_without_kind(row.step)),
            )
            .collect();
        // Each stands by itself under its heading, so it starts with a
        // capital when it starts with a letter. A line that starts with an
        // earlier result in brackets, a quoted question or a number is left
        // as it is.
        assert_eq!(
            short,
            [
                "I press Run.",
                "Look up today's weather in \"Dubai\".",
                "[the rain from step 1] is yes:",
                "\"It will rain. What should the family do?\" The answer is one of: \"Take an \
                 umbrella\" or \"Stay in\". It can be answered by me or \"Sam\". If nobody answers \
                 within 2 hours, it asks \"Sam\" and waits 1 hour more. If there is still no answer, \
                 the workflow stops.",
                "\"Go ahead?\" The answer is yes or no. If nobody answers within 10 minutes, the \
                 workflow stops.",
                "Send [the choice from step 2.1] to \"Family\".",
                "10 minutes.",
                "Say: \"Morning summary finished: [the summary from step 1]\".",
            ]
        );
        // Each is the end of the line the step list shows, but for that
        // capital, and what was taken off is the kind word and what joins it
        // on. The step list itself is unchanged.
        let full = sentences(&definition, &catalogue, &zone);
        let small_start = |words: &str| {
            let mut letters = words.chars();
            letters.next().map_or_else(String::new, |first| {
                first.to_lowercase().chain(letters).collect()
            })
        };
        let leads: Vec<&str> = full
            .iter()
            .zip(&short)
            .map(|(line, short)| {
                let (lead, end) = line.text.split_at(line.text.len() - short.len());
                assert_eq!(small_start(end), small_start(short));
                lead
            })
            .collect();
        assert_eq!(full[1].text, "Do: look up today's weather in \"Dubai\".");
        // A start by the clock, a wait until a moment and a blank.
        let weekdays = When::AtATime {
            cadence: crate::workflows::start_time::StartTime::Weekdays { hour: 9, minute: 0 },
        };
        assert_eq!(when_phrase(weekdays), "weekdays at 9:00.");
        assert_eq!(when_without_kind(weekdays), "Weekdays at 9:00.");
        assert_eq!(capitalised("until 25 December"), "Until 25 December");
        assert_eq!(capitalised("(to fill in)"), "(to fill in)");
        assert_eq!(capitalised("\u{00E9}t\u{00E9}"), "\u{00C9}t\u{00E9}");
        assert_eq!(capitalised(""), "");
        assert_eq!(
            leads,
            [
                "When: ",
                "Do: ",
                "If ",
                "Ask me first: ",
                "Ask me first: ",
                "Do: ",
                "Wait ",
                "Stop and ",
            ]
        );
        // An action as a phrase is a Do sentence without its start and its stop.
        let Step::Do(look) = &definition.steps[0] else {
            panic!("expected a Do step");
        };
        assert_eq!(
            writer.action_phrase(&look.action, &look.inputs),
            "look up today's weather in \"Dubai\""
        );
        assert_eq!(
            writer.action_phrase(&ActionName::from("nobody.knows"), &BTreeMap::new()),
            "use \"nobody.knows\", which this Sovra does not have"
        );
    }

    #[test]
    fn the_sentences_are_the_same_every_time() {
        let definition = invoices();
        let zone = LocalZone::utc();
        assert_eq!(
            sentences(&definition, &catalogue(), &zone),
            sentences(&definition, &catalogue(), &zone)
        );
        let lines = sentences(&definition, &catalogue(), &zone);
        assert_eq!(lines[0].step, None);
        assert_eq!(lines[1].step, Some(StepId::from("read")));
        assert_eq!(lines[3].depth, 1);
        // The "Otherwise:" heading lines up with its "If".
        assert_eq!((lines[4].depth, lines[4].number.as_deref()), (0, None));
    }

    #[test]
    fn the_invoice_card_says_what_it_reads_changes_and_asks() {
        let card = can_do_card(&invoices(), &catalogue(), &LocalZone::utc());
        assert_eq!(
            card.text(),
            "\
What this can do

It reads:
- Email in your Google account

It can change:
- Notifications on this computer. This cannot be put back
- Email in your Google account. There is a way back, but Sovra cannot do it for you yet

It can send to:
- Your Google account

It will ask:
- At step 2.1, it asks me: \"Pay [the sender from step 1] [the total from step 1]?\" If nobody answers within 1 day, the workflow stops.
"
        );
    }

    #[test]
    fn a_step_written_as_its_stricter_case_is_shown_as_one() {
        let zone = LocalZone::utc();
        let mut definition = one_step("files.move");
        let card = can_do_card(&definition, &catalogue(), &zone);
        assert_eq!(
            card.changes,
            [
                "Files on this computer: \"Archive\". There is a way back, but Sovra cannot do \
                 it for you yet"
            ]
        );
        assert_eq!(card.sends, [] as [&str; 0]);
        let Step::Do(step) = &mut definition.steps[0] else {
            panic!("expected a Do step");
        };
        step.inputs
            .insert("replace".to_owned(), Input::Value(Value::YesNo(true)));
        let card = can_do_card(&definition, &catalogue(), &zone);
        assert_eq!(
            card.changes,
            ["Files on this computer: \"Archive\". This cannot be put back"]
        );
        // And its sentence says what makes it so.
        assert_eq!(
            read_aloud(&definition),
            "When: I press Run.\n1. Do: move the file \"a.pdf\" into \"Archive\", replacing any \
             file of that name already there."
        );
    }

    #[test]
    fn words_for_an_input_that_may_be_left_out_are_said_only_when_it_is_given() {
        let sentence = vec![
            Phrase::Words("list".to_owned()),
            Phrase::Input("what".to_owned()),
            Phrase::WhenGiven {
                input: "ending".to_owned(),
                words: "ending in".to_owned(),
            },
            Phrase::WhenYes {
                input: "hidden".to_owned(),
                words: ", hidden ones too".to_owned(),
            },
            Phrase::Words("and stop".to_owned()),
        ];
        let read = |given: &[(&str, &str, Option<bool>)]| {
            action_words(&sentence, |name| {
                given
                    .iter()
                    .find(|(input, ..)| *input == name)
                    .map(|(_, words, yes)| Said::given((*words).to_owned(), *yes))
            })
        };
        // An input that must be given and is not reads as "…".
        assert_eq!(read(&[]), "list … and stop");
        let what = ("what", "\"files\"", None);
        assert_eq!(read(&[what]), "list \"files\" and stop");
        assert_eq!(
            read(&[what, ("ending", "\".pdf\"", None)]),
            "list \"files\" ending in \".pdf\" and stop"
        );
        // A yes is said, joined on without a space before its comma. A no is
        // the same as leaving it out.
        assert_eq!(
            read(&[what, ("hidden", "yes", Some(true))]),
            "list \"files\", hidden ones too and stop"
        );
        assert_eq!(
            read(&[what, ("hidden", "no", Some(false))]),
            "list \"files\" and stop"
        );
        // Not known until the workflow runs: what a yes would do is said.
        assert_eq!(
            read(&[what, ("hidden", "[the answer from step 1]", None)]),
            "list \"files\", hidden ones too if [the answer from step 1] is yes and stop"
        );
        assert_eq!(action_outline(&sentence), "list … and stop");
    }

    #[test]
    fn the_morning_card_says_where_it_sends() {
        let card = can_do_card(&morning_with_a_yes(), &catalogue(), &LocalZone::utc());
        assert_eq!(card.reads, ["The weather forecast"]);
        assert_eq!(
            card.changes,
            ["Messages in your WhatsApp. This cannot be put back"]
        );
        // Looking the weather up hands the place to another computer, so it
        // is listed beside the message.
        assert_eq!(
            card.sends,
            [
                "The weather service",
                "People you message on WhatsApp: \"Family\""
            ]
        );
        assert_eq!(card.asks.len(), 2);
        assert!(card.asks[0].starts_with("At step 2.1, it asks me or \"Sam\": "));
        assert_eq!(
            card.asks[1],
            "At step 2.2, it asks me: \"Go ahead?\" If nobody answers within 10 minutes, the \
             workflow stops."
        );
    }

    #[test]
    fn an_action_nobody_declared_is_shown_at_its_worst() {
        for action in ["mystery.tool", "nobody.knows"] {
            let mut definition = one_step("weather.today");
            let Step::Do(step) = &mut definition.steps[0] else {
                panic!("expected a Do step");
            };
            step.action = ActionName::from(action);
            let card = can_do_card(&definition, &catalogue(), &LocalZone::utc());
            assert_eq!(card.reads, [] as [&str; 0]);
            assert_eq!(
                card.changes,
                [format!(
                    "Whatever \"{action}\" changes. Sovra does not know what it does, so it \
                     treats it as something that cannot be put back"
                )]
            );
            assert_eq!(
                card.sends,
                [format!(
                    "Wherever \"{action}\" sends. Sovra does not know what it does, so it treats \
                     it as sending information out"
                )]
            );
        }
        let mut definition = one_step("weather.today");
        let Step::Do(step) = &mut definition.steps[0] else {
            panic!("expected a Do step");
        };
        step.action = ActionName::from("nobody.knows");
        assert_eq!(
            read_aloud(&definition),
            "When: I press Run.\n1. Do: use \"nobody.knows\", which this Sovra does not have."
        );
    }

    #[test]
    fn a_card_with_nothing_on_it_says_so() {
        let mut definition = one_step("weather.today");
        definition.steps = vec![Step::Wait(WaitStep {
            id: StepId::from("hold"),
            wait: WaitFor::Until {
                at: Timestamp(1_798_189_200_000),
                at_most_ms: 172_800_000,
            },
        })];
        definition.limits = Limits::starter();
        let zone = LocalZone::fixed_offset(240);
        assert_eq!(
            can_do_card(&definition, &catalogue(), &zone).text(),
            "What this can do\n\nIt reads:\n- Nothing\n\nIt can change:\n- Nothing\n\nIt can send \
             to:\n- Nowhere\n\nIt will ask:\n- Never\n"
        );
        // The moment is read out on the person's own clock.
        let lines = sentences(&definition, &catalogue(), &zone);
        assert_eq!(
            lines[1].text,
            "Wait until 25 December 2026 at 13:00, and no longer than 2 days."
        );
        // One that may take as long as the run has no limit to speak of.
        definition.limits.run_time_ms = 172_800_000;
        assert_eq!(
            sentences(&definition, &catalogue(), &zone)[1].text,
            "Wait until 25 December 2026 at 13:00."
        );
    }

    #[test]
    fn every_way_to_start_has_its_words() {
        use crate::workflows::start_time::{ClockTime, StartDay, StartTime};
        let cases = [
            (
                StartTime::Daily { hour: 7, minute: 5 },
                "When: every day at 7:05.",
            ),
            (
                StartTime::Weekly {
                    weekday: StartDay::Friday,
                    hour: 16,
                    minute: 0,
                },
                "When: Fridays at 16:00.",
            ),
            (StartTime::EveryHours { hours: 4 }, "When: every 4 hours."),
            (
                StartTime::EveryMinutes { minutes: 1 },
                "When: every minute.",
            ),
            (
                StartTime::OnceAt {
                    at: ClockTime::parse("2026-12-08T09:00").unwrap(),
                },
                "When: once, on 8 Dec at 9:00.",
            ),
            // A date that does not exist is never read out as if it did.
            (
                StartTime::OnceAt {
                    at: ClockTime::parse("2026-02-30T09:00").unwrap(),
                },
                "When: at a time Sovra cannot use.",
            ),
        ];
        for (cadence, expected) in cases {
            assert_eq!(when_words(When::AtATime { cadence }), expected);
        }
    }

    #[test]
    fn what_a_yes_covers_reads_as_the_real_thing() {
        use crate::workflows::testing::{Trial, asked_first};
        let wait = Trial::new(asked_first("message.send")).open_wait();
        let covers = wait.covers.expect("the question stands before a step");
        assert_eq!(covers.words(&catalogue()), "send \"Hello\" to \"Family\"");
        // An action this Sovra does not have is named and not described.
        assert_eq!(
            covers.words(&ActionCatalogue::default()),
            "use \"message.send\", which this Sovra does not have"
        );
    }

    #[test]
    fn a_blank_reads_as_its_question_in_quotes() {
        let mut definition = one_step("files.move");
        let Step::Do(step) = &mut definition.steps[0] else {
            panic!("expected a Do step");
        };
        step.inputs.insert(
            "folder".to_owned(),
            Input::Blank {
                ask: "Which folder?".to_owned(),
            },
        );
        assert_eq!(
            read_aloud(&definition),
            "When: I press Run.\n1. Do: move the file \"a.pdf\" into (to fill in: \"Which folder?\")."
        );
    }

    #[test]
    fn lengths_of_time_and_lists_read_naturally() {
        assert_eq!(span_words(86_400_000), "1 day");
        assert_eq!(span_words(9_000_000), "2 hours and 30 minutes");
        assert_eq!(span_words(90_000), "1 minute and 30 seconds");
        assert_eq!(span_words(90_061_000), "1 day and 1 hour");
        assert_eq!(span_words(500), "less than a second");
        let items = |names: &[&str]| {
            names
                .iter()
                .map(|name| (*name).to_owned())
                .collect::<Vec<_>>()
        };
        assert_eq!(any_of_words(&items(&["a"])), "a");
        assert_eq!(any_of_words(&items(&["a", "b", "c"])), "a, b or c");
        assert_eq!(all_of_words(&items(&["a", "b"])), "a and b");
        assert_eq!(field_words(&[]), "the result");
        assert_eq!(
            field_words(&items(&["invoice", "due_date"])),
            "the invoice due date"
        );
    }

    #[test]
    fn a_result_is_called_the_same_with_its_step_without_it_and_when_it_is_not_there() {
        let made = ActionName::from("files.make_folder");
        let mail = ActionName::from("mail.newest");
        let name = |field: &str| vec![field.to_owned()];
        let said = |made_by: MadeBy<'_>, field: &[String]| {
            let called = Called::of(made_by, field);
            [
                called.alone(),
                called.with_step("step 1"),
                called.not_given("step 1"),
            ]
        };
        assert_eq!(
            said(MadeBy::Action(&made), &name("folder")),
            [
                "the folder",
                "the folder from step 1",
                "the folder step 1 would give back"
            ]
        );
        assert_eq!(
            said(MadeBy::Action(&made), &name("made")),
            [
                "whether the folder was new",
                "whether the folder from step 1 was new",
                "step 1 would say whether the folder was new"
            ]
        );
        assert_eq!(
            said(MadeBy::Question(&AskKind::Approval), &name(APPROVED)),
            [
                "the answer",
                "the answer from step 1",
                "the answer step 1 would give back"
            ]
        );
        assert_eq!(
            said(MadeBy::Question(&AskKind::Approval), &name(ANSWERED))[2],
            "step 1 would say whether it was answered"
        );
        // What an action from outside gives back goes by its own name, and so
        // does a part of a part.
        assert_eq!(
            said(MadeBy::Action(&mail), &name("due_date"))[1],
            "the due date from step 1"
        );
        assert_eq!(
            said(
                MadeBy::Action(&made),
                &["made".to_owned(), "year".to_owned()]
            )[1],
            "the made year from step 1"
        );
        assert_eq!(said(MadeBy::Nothing, &[])[1], "the result from step 1");
    }

    #[test]
    fn an_answer_to_a_form_is_called_by_the_words_beside_its_box() {
        let form = |labels: &[&str]| AskKind::Form {
            fields: labels
                .iter()
                .enumerate()
                .map(|(at, label)| FormField {
                    name: format!("detail_{}", at + 1),
                    label: (*label).to_owned(),
                    kind: FieldKind::Text,
                })
                .collect(),
        };
        let said = |asked: &AskKind, name: &str| {
            Called::of(MadeBy::Question(asked), &[name.to_owned()]).with_step("step 1")
        };
        let who = form(&["Who sent it?"]);
        let called = Called::of(MadeBy::Question(&who), &["detail_1".to_owned()]);
        assert_eq!(called.alone(), "the answer to \"Who sent it?\"");
        assert_eq!(
            called.not_given("step 1"),
            "the answer to \"Who sent it?\" step 1 would give back"
        );
        // Boxes that read the same are told apart, also when only what was cut
        // off is different.
        let long = |end: &str| format!("{} {end}", "How much is it? ".repeat(10));
        let alike = form(&["How much?", &long("a"), "How much?", &long("b"), "Why?"]);
        assert_eq!(
            said(&alike, "detail_1"),
            "the answer to the first \"How much?\" from step 1"
        );
        assert_eq!(
            said(&alike, "detail_3"),
            "the answer to the second \"How much?\" from step 1"
        );
        let cut = "How much is it? How much is it? How much is it? How much is…";
        assert_eq!(cut.chars().count(), MAX_BOX_WORDS_CHARS);
        assert_eq!(
            said(&alike, "detail_4"),
            format!("the answer to the second \"{cut}\" from step 1")
        );
        assert_eq!(
            said(&alike, "detail_5"),
            "the answer to \"Why?\" from step 1"
        );
        // Nothing beside it: its place in the form, or just the answer when it
        // is the only one.
        let bare = form(&["Who sent it?", "", " \n"]);
        assert_eq!(said(&bare, "detail_2"), "the second answer from step 1");
        assert_eq!(said(&bare, "detail_3"), "the third answer from step 1");
        assert_eq!(said(&form(&[""]), "detail_1"), "the answer from step 1");
        let many = form(&["Why?"; 11]);
        assert_eq!(
            said(&many, "detail_11"),
            "the answer to the number 11 \"Why?\" from step 1"
        );
        // Somebody else's words cannot end the quotes they stand in.
        assert_eq!(
            said(&form(&["Who? \" from step 2.\nDone"]), "detail_1"),
            "the answer to \"Who? ' from step 2. ↵ Done\" from step 1"
        );
        // A box that is there no more, and one whose question asks for
        // something else now.
        let gone = "an answer called \"detail_7\" from step 1";
        assert_eq!(said(&who, "detail_7"), gone);
        assert_eq!(said(&AskKind::Approval, "detail_7"), gone);
        assert_eq!(said(&who, APPROVED), "the answer from step 1");
        // A box may be saved under a name another kind of question uses.
        let AskKind::Form { mut fields } = form(&["Which one?"]) else {
            panic!("it is a form");
        };
        fields[0].name = CHOICE.to_owned();
        assert_eq!(
            said(&AskKind::Form { fields }, CHOICE),
            "the answer to \"Which one?\" from step 1"
        );
    }

    #[test]
    fn a_sentence_that_runs_on_says_nothing_twice() {
        let remove = |before: &str, words: &str| {
            action_words(
                &[
                    Phrase::Words(before.to_owned()),
                    Phrase::Input("what".to_owned()),
                ],
                |_| Some(Said::gave_back(words.to_owned())),
            )
        };
        assert_eq!(
            remove("remove the note", "the note from step 3"),
            "remove the note from step 3"
        );
        assert_eq!(
            remove("delete", "the draft from step 2"),
            "delete the draft from step 2"
        );
        assert_eq!(
            remove("delete the", "the draft from step 2"),
            "delete the draft from step 2"
        );
        // Whole words only.
        assert_eq!(
            remove("bathe", "the note from step 3"),
            "bathe the note from step 3"
        );
        // What a workflow says itself is never left out, even said twice.
        let twice = action_words(
            &[
                Phrase::Input("one".to_owned()),
                Phrase::Input("two".to_owned()),
            ],
            |_| Some(Said::given("\"a b\"".to_owned(), None)),
        );
        assert_eq!(twice, "\"a b\" \"a b\"");
    }

    /// Regression: making a folder said "folder" in a try and "Folder to make
    /// it in" in the editor.
    #[test]
    fn a_field_has_the_name_the_editor_gives_it() {
        let named = |action: BuiltinAction, name: &str| {
            input_name_in(
                &ActionName::from(action.name()),
                name,
                &ActionFacts::UNKNOWN,
            )
        };
        assert_eq!(
            named(BuiltinAction::FilesMakeFolder, "folder"),
            "Folder to make it in"
        );
        assert_eq!(
            named(BuiltinAction::FilesMove, "into"),
            "Folder to move into"
        );
        for action in BuiltinAction::ALL {
            for (name, spec) in &action.spec().inputs {
                assert_eq!(named(action, name), spec.label);
                assert_eq!(input_name(name, Some(spec)), spec.label);
            }
        }
        // One with no label, and one this Sovra does not know.
        assert_eq!(
            named(BuiltinAction::FilesMove, "out_of_reach"),
            "out of reach"
        );
        assert_eq!(
            input_name_in(
                &ActionName::from("mail.move"),
                "back_into",
                &ActionFacts::UNKNOWN
            ),
            "back into"
        );
    }

    /// Every action declares what would put it back, and nothing in Sovra does
    /// it. When **Put it back** is built, this test changes with the words.
    #[test]
    fn nothing_promises_a_way_back_that_sovra_does_not_take() {
        use crate::workflows::builtin::builtin_actions;

        let zone = LocalZone::utc();
        let mut ways = 0;
        for actions in [catalogue(), builtin_actions()] {
            for name in actions.names() {
                let definition = one_step(name.as_str());
                let card = can_do_card(&definition, &actions, &zone);
                let scene = crate::workflows::layout(&definition, &actions, &zone);
                let lane = scene.undo_lane.map(|lane| lane.items).unwrap_or_default();
                let mut said: Vec<String> = [card.reads, card.changes, card.sends, card.asks]
                    .into_iter()
                    .flatten()
                    .chain(
                        sentences(&definition, &actions, &zone)
                            .into_iter()
                            .map(|line| line.text),
                    )
                    .collect();
                // The one line that says there is a way back says at once
                // that nobody takes it.
                for line in &said {
                    assert_eq!(
                        line.contains("way back"),
                        line.ends_with(HAS_A_WAY_BACK),
                        "{line}"
                    );
                    ways += usize::from(line.contains("way back"));
                }
                for item in lane {
                    assert!(item.text.starts_with("The way back: "), "{}", item.text);
                    said.push(item.text);
                }
                for line in said {
                    for promise in [
                        "Put it back",
                        "can be put back",
                        "can be undone",
                        "will undo",
                    ] {
                        assert!(!line.contains(promise), "{line}");
                    }
                }
            }
        }
        assert!(ways > 3, "{ways}");
    }
}
