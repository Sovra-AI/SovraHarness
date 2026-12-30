//! The card of what a workflow is allowed to do: what it reads, looks up, changes and
//! sends, and when it asks.
//!
//! It is read before a person turns a workflow on, so it says every change and everything
//! that leaves this computer. What only talks to its person is neither, and is said in one
//! line below the rest. No line names a step by a number: the picture has none.

use std::collections::{BTreeMap, BTreeSet};

use serde::Serialize;

use super::{
    Called, HAS_A_WAY_BACK, HAS_NO_WAY_BACK, MadeBy, REMOVED_STEP, TO_FILL_IN, Writer,
    all_of_words, capitalised, input_name, people_words, places_named, span_words,
};
use crate::time_zone::LocalZone;
use crate::workflows::builtin::{BuiltinAction, YOUR_AI};
use crate::workflows::connected::{connected_tool, unknown_words};
use crate::workflows::definition::{
    AskStep, Definition, DoStep, Input, OnExpiry, Part, Reference, Step, StepId, Who,
};
use crate::workflows::effects::{ActionCatalogue, ActionSpec, EffectClass, PlaceKind};
use crate::workflows::shown::{in_quotes, on_one_line};

const IT_WRITES: &str = "It writes to you in the chat.";
const IT_NOTIFIES: &str = "It shows you notifications.";
const IT_WRITES_AND_NOTIFIES: &str = "It writes to you in the chat and shows you notifications.";
const IT_ONLY_TALKS: &str =
    "It only talks to you. It changes nothing and nothing leaves this computer.";
const IT_DOES_NOTHING: &str = "It changes nothing and nothing leaves this computer.";

/// What a workflow may read, look up, change and send, and when it asks.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct CanDoCard {
    pub reads: Vec<String>,
    /// Where it looks things up. The words it looks for leave this computer.
    pub looks_up: Vec<String>,
    pub changes: Vec<String>,
    /// Who is handed something, and what.
    pub sends: Vec<String>,
    pub asks: Vec<String>,
    /// What the AI is given: "a question", "your answer". Which AI that is, is chosen for
    /// the chats and can change after this was read. So nobody can say here whether it is
    /// on this computer, and nothing here says that it is.
    pub gives_ai: Vec<String>,
    /// How it talks to its person, or that this is all it does.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub talks: Option<&'static str>,
}

/// What a part of the card is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CanDo {
    Read,
    LookUp,
    Change,
    Send,
    Ask,
}

/// A part of the card as a person reads it: a heading, and lines under it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CardPart {
    pub about: CanDo,
    /// Without a colon: "It can change".
    pub heading: &'static str,
    /// Never empty. When there is nothing to list, the one line that says so.
    pub lines: Vec<String>,
    /// Whether that is so.
    pub is_nothing: bool,
}

impl CanDoCard {
    /// The parts to show, in order, with [`Self::closing`] below them. There are none for a
    /// workflow that reads, changes and sends nothing: one sentence is all there is to say.
    ///
    /// What it changes always has its part. That it sends nothing anywhere is said only
    /// where that is sure: not when something is looked up elsewhere or the AI is asked.
    pub fn parts(&self) -> Vec<CardPart> {
        if matches!(self.talks, Some(IT_ONLY_TALKS | IT_DOES_NOTHING)) {
            return Vec::new();
        }
        let part = |about, heading, lines: &[String], none: &str| CardPart {
            about,
            heading,
            lines: if lines.is_empty() {
                vec![none.to_owned()]
            } else {
                lines.to_vec()
            },
            is_nothing: lines.is_empty(),
        };
        let mut parts = Vec::new();
        if !self.reads.is_empty() || self.looks_up.is_empty() {
            parts.push(part(CanDo::Read, "It reads", &self.reads, "Nothing"));
        }
        if !self.looks_up.is_empty() {
            let mut lines = self.looks_up.clone();
            if let [only] = lines.as_mut_slice() {
                only.push_str(". The words it looks for go there");
            } else {
                lines.push("The words it looks for go to each of them".to_owned());
            }
            parts.push(part(CanDo::LookUp, "It looks things up in", &lines, ""));
        }
        parts.push(part(
            CanDo::Change,
            "It can change",
            &self.changes,
            "Nothing",
        ));
        if !self.sends.is_empty() || self.looks_up.is_empty() && self.gives_ai.is_empty() {
            parts.push(part(CanDo::Send, "It can send to", &self.sends, "Nowhere"));
        }
        parts.push(part(CanDo::Ask, "It will ask", &self.asks, "Never"));
        parts
    }

    /// The sentences below the parts: what the AI is given, and how it talks to its person.
    pub fn closing(&self) -> Vec<String> {
        let gives = (!self.gives_ai.is_empty())
            .then(|| format!("It gives {} to {YOUR_AI}.", all_of_words(&self.gives_ai)));
        gives
            .into_iter()
            .chain(self.talks.map(str::to_owned))
            .collect()
    }

    /// Everywhere anything goes, look-ups and the AI too, for a screen that knows only the
    /// four lists and writes "Nowhere" for an empty one.
    pub fn everywhere_it_sends(&self) -> Vec<String> {
        let looked = self
            .looks_up
            .iter()
            .map(|place| format!("{place}. The words it looks for go there"));
        let asked = (!self.gives_ai.is_empty()).then(|| {
            format!(
                "{}. What goes there: {}",
                capitalised(YOUR_AI),
                all_of_words(&self.gives_ai)
            )
        });
        self.sends
            .iter()
            .cloned()
            .chain(looked)
            .chain(asked)
            .collect()
    }

    /// The card as text, one heading per part.
    pub fn text(&self) -> String {
        let mut text = String::from("What this can do\n");
        for part in self.parts() {
            text.push('\n');
            text.push_str(part.heading);
            text.push_str(":\n");
            for line in part.lines {
                text.push_str("- ");
                text.push_str(&line);
                text.push('\n');
            }
        }
        let closing = self.closing();
        if !closing.is_empty() {
            text.push('\n');
        }
        for sentence in closing {
            text.push_str(&sentence);
            text.push('\n');
        }
        text
    }
}

/// The "What this can do" card for a workflow.
pub fn can_do_card(
    definition: &Definition,
    catalogue: &ActionCatalogue,
    zone: &LocalZone,
) -> CanDoCard {
    let writer = Writer::new(definition, catalogue, zone).without_numbers();
    let mut card = CanDoCard::default();
    let mut told = BTreeSet::new();
    let mut asks_others = false;
    for row in definition.outline() {
        match row.step {
            Step::Do(step) => match catalogue
                .get(&step.action)
                .filter(|spec| spec.declared_class.is_some())
            {
                None => card.lists_unknown(step),
                Some(spec) => match only_tells(step, spec) {
                    Some(way) => {
                        told.insert(way);
                    }
                    None => card.lists(step, spec, &writer.steps),
                },
            },
            Step::AskMeFirst(step) => {
                asks_others |= may_ask_others(step);
                add(&mut card.asks, &asks_words(step, &writer));
            }
            Step::If(_) | Step::Wait(_) | Step::Stop(_) => {}
        }
    }
    let nothing_else = [&card.reads, &card.looks_up, &card.changes, &card.sends]
        .into_iter()
        .all(Vec::is_empty)
        && card.gives_ai.is_empty()
        && !asks_others;
    card.talks = if nothing_else {
        Some(if told.is_empty() && card.asks.is_empty() {
            IT_DOES_NOTHING
        } else {
            IT_ONLY_TALKS
        })
    } else {
        match (
            told.contains(&BuiltinAction::ChatSay),
            told.contains(&BuiltinAction::NotifyShow),
        ) {
            (true, true) => Some(IT_WRITES_AND_NOTIFIES),
            (true, false) => Some(IT_WRITES),
            (false, true) => Some(IT_NOTIFIES),
            (false, false) => None,
        }
    };
    card
}

fn add(lines: &mut Vec<String>, line: &str) {
    let line = on_one_line(line);
    if !lines.contains(&line) {
        lines.push(line);
    }
}

/// The way `step` talks to its person, when that is all it does. It asks what the action
/// declares too, so one that ever did more would be listed for it.
fn only_tells(step: &DoStep, spec: &ActionSpec) -> Option<BuiltinAction> {
    let action = BuiltinAction::named(&step.action)
        .filter(|action| matches!(action, BuiltinAction::ChatSay | BuiltinAction::NotifyShow))?;
    let shown_once = spec.facts().strictest_class(&step.inputs) == EffectClass::RepeatSafe;
    (shown_once && !spec.leaves_computer()).then_some(action)
}

fn may_ask_others(step: &AskStep) -> bool {
    let others = |who: &[Who]| who.iter().any(|who| *who != Who::Me);
    others(&step.who)
        || match &step.on_expiry {
            OnExpiry::AskSomeoneElse { who, .. } => others(who),
            OnExpiry::Refuse | OnExpiry::Skip => false,
        }
}

/// `"Are you okay?" waits up to 1 day`, and what it does then when it does not just stop.
fn asks_words(step: &AskStep, writer: &Writer<'_>) -> String {
    let question = if step.question.says_nothing() {
        TO_FILL_IN.to_owned()
    } else {
        writer.template(&step.question)
    };
    let from = if step.who == [Who::Me] {
        String::new()
    } else {
        format!(" for an answer from {}", people_words(&step.who))
    };
    let then = match &step.on_expiry {
        OnExpiry::Refuse => String::new(),
        OnExpiry::Skip => ", then it carries on without an answer".to_owned(),
        OnExpiry::AskSomeoneElse {
            who,
            expires_after_ms,
        } => format!(
            ", then it asks {} and waits {} more",
            people_words(who),
            span_words(*expires_after_ms)
        ),
    };
    let within = span_words(step.expires_after_ms);
    format!("{question} waits up to {within}{from}{then}")
}

impl CanDoCard {
    /// Nobody has said what this does, so the card says the most it could do.
    fn lists_unknown(&mut self, step: &DoStep) {
        let called = unknown_words(&step.action).unwrap_or_else(|| in_quotes(step.action.as_str()));
        add(
            &mut self.changes,
            &format!(
                "Whatever {called} changes. Sovra does not know what it does, so it treats it \
                 as something that cannot be put back"
            ),
        );
        add(
            &mut self.sends,
            &format!(
                "Wherever {called} sends. Sovra does not know what it does, so it treats it as \
                 sending information out"
            ),
        );
    }

    /// The most `step` could do as it is written.
    fn lists(&mut self, step: &DoStep, spec: &ActionSpec, steps: &BTreeMap<&StepId, &Step>) {
        // What is touched, and each place the step names for it in full: `Files in a
        // folder: "/home/sam/Paid"`. An action that names no place is listed by what it
        // touches.
        let listed = |what: &str, kind: PlaceKind| -> Vec<String> {
            let what = capitalised(what);
            let places = places_named(spec, &step.inputs, kind);
            if places.is_empty() {
                return vec![what];
            }
            places
                .into_iter()
                .map(|place| format!("{what}: {place}"))
                .collect()
        };
        let facts = spec.facts();
        let class = facts.strictest_class(&step.inputs);
        let asks_the_ai =
            BuiltinAction::named(&step.action).is_some_and(BuiltinAction::asks_the_ai);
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
        if let Some(way_back) = way_back {
            // A step that changes one place may read from another: a copy reads the folder
            // it copies from.
            let touches = capitalised(&spec.touches);
            for place in places_named(spec, &step.inputs, PlaceKind::ReadsFrom) {
                add(&mut self.reads, &format!("{touches}: {place}"));
            }
            for line in listed(&spec.touches, PlaceKind::Changes) {
                add(&mut self.changes, &format!("{line}. {way_back}"));
            }
        } else if spec.sends_to.is_none() || !asks_the_ai && connected_tool(&step.action).is_none()
        {
            // What is looked up in an app is said below, and so is what the AI is given:
            // where it goes says what is read too.
            for line in listed(&spec.touches, PlaceKind::ReadsFrom) {
                add(&mut self.reads, &line);
            }
        }
        let Some(sends_to) = &spec.sends_to else {
            return;
        };
        if asks_the_ai {
            for what in asked_of_the_ai(step, steps) {
                add(&mut self.gives_ai, &what);
            }
            return;
        }
        let looks_up = way_back.is_none();
        let what = if looks_up {
            handed_on(step, steps)
        } else {
            given(step, spec)
        };
        for place in listed(sends_to, PlaceKind::SendsTo) {
            if looks_up {
                add(&mut self.looks_up, &place);
                if what.is_empty() {
                    continue;
                }
            }
            let mut line = place;
            if !what.is_empty() {
                line.push_str(". What goes there: ");
                line.push_str(&all_of_words(&what));
            }
            add(&mut self.sends, &line);
        }
    }
}

/// What `step` gives its action, by what the editor calls each input. A place says where
/// and not what, and is named by itself.
fn given(step: &DoStep, spec: &ActionSpec) -> Vec<String> {
    step.inputs
        .keys()
        .map(|name| (name, spec.inputs.get(name)))
        .filter(|(_, input)| input.is_none_or(|input| input.place.is_none()))
        .map(|(name, input)| in_a_sentence(&input_name(name, input)))
        .collect()
}

/// "Text" as "text". "ID" stays as it is.
fn in_a_sentence(label: &str) -> String {
    let mut letters = label.chars();
    match (letters.next(), letters.next()) {
        (Some(first), next) if !next.is_some_and(char::is_uppercase) => {
            first.to_lowercase().chain(label.chars().skip(1)).collect()
        }
        _ => label.to_owned(),
    }
}

/// What a question to the AI hands over: the question, and what is given to read.
fn asked_of_the_ai(step: &DoStep, steps: &BTreeMap<&StepId, &Step>) -> Vec<String> {
    let mut what = vec!["a question".to_owned()];
    for reference in step.inputs.values().flat_map(uses) {
        let from = steps.get(&reference.step).copied();
        let name = match from {
            Some(from) => Called::of(MadeBy::step(Some(from)), &reference.field).alone(),
            None => format!("what came from {REMOVED_STEP}"),
        };
        let mine = matches!(from, Some(Step::AskMeFirst(asked)) if asked.who == [Who::Me]);
        what.push(match name.as_str() {
            "the answer" | "the choice" if mine => "your answer".to_owned(),
            _ => name,
        });
    }
    if what.len() == 1 && step.inputs.contains_key("text") {
        what.push("a text".to_owned());
    }
    what
}

/// What a look-up is given that is more than the words it looks for: what an earlier step
/// read or was told. Not the person's own answer, which they give to be looked for, and not
/// what came from the same app.
fn handed_on(step: &DoStep, steps: &BTreeMap<&StepId, &Step>) -> Vec<String> {
    let app = connected_tool(&step.action).map(|(app, _)| app);
    let mut names = Vec::new();
    for reference in step.inputs.values().flat_map(uses) {
        let made_by = MadeBy::step(steps.get(&reference.step).copied());
        let name = match made_by {
            MadeBy::Question(_) => continue,
            MadeBy::Action(action)
                if app.is_some() && connected_tool(action).map(|(app, _)| app) == app =>
            {
                continue;
            }
            MadeBy::Action(_) => Called::of(made_by, &reference.field).alone(),
            MadeBy::Nothing => format!("what came from {REMOVED_STEP}"),
        };
        if !names.contains(&name) {
            names.push(name);
        }
    }
    names
}

/// The earlier results in `input`.
fn uses(input: &Input) -> Vec<&Reference> {
    match input {
        Input::From(reference) => vec![reference],
        Input::Template(template) => template
            .0
            .iter()
            .filter_map(|part| match part {
                Part::From(reference) => Some(reference),
                Part::Text(_) => None,
            })
            .collect(),
        Input::Value(_) | Input::Blank { .. } => Vec::new(),
    }
}

#[cfg(test)]
mod tests;
