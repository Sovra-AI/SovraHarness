//! A workflow in one or two short sentences: what a chat says of it once Sovra's helper has
//! made or changed one.
//!
//! It is written from the saved steps by fixed rules, like the numbered sentences, so it
//! says what is there and never what a model meant to make. Long texts are cut and many
//! steps are counted: the steps themselves stand beside the chat.

use std::collections::BTreeMap;

use super::{
    Called, MadeBy, Said, action_words, all_of_words, any_of_words, cadence_words, capitalised,
    moment_words, not_known, span_words, value_in, value_words,
};
use crate::time_zone::LocalZone;
use crate::workflows::builtin::BuiltinAction;
use crate::workflows::connected::connected_words;
use crate::workflows::definition::{
    ANSWERED, APPROVED, AskKind, AskStep, CHOICE, Comparison, Definition, DoStep, IfStep, Input,
    Part, Reference, Step, StepId, Template, Value, WaitFor, When,
};
use crate::workflows::effects::{ActionCatalogue, InputSpec};
use crate::workflows::shown::{in_quotes, on_one_line, shortened};

/// The most things one sentence tells one by one.
const MAX_TOLD: usize = 5;
/// The most of a text the workflow holds that is said.
const MAX_WORDS_CHARS: usize = 60;
/// Stands for what is still to be filled in.
const OPEN: &str = "…";

/// What the workflow does, and when: `When you press Run, it will say "Hello" in the chat.`
pub fn in_short(definition: &Definition, catalogue: &ActionCatalogue, zone: &LocalZone) -> String {
    if definition.steps.is_empty() {
        return "It has no steps yet.".to_owned();
    }
    let start = match definition.when {
        When::ByHand => "When you press Run,".to_owned(),
        When::AtATime { cadence } => cadence.to_cadence().map_or_else(
            || "At a time Sovra cannot use,".to_owned(),
            |cadence| format!("{},", capitalised(&cadence_words(cadence))),
        ),
    };
    let teller = Teller::new(definition, catalogue, zone);
    on_one_line(&teller.sentences(&start, &definition.steps))
}

/// The same of one that starts by itself and is off, with the switch as the next thing to do:
/// `Switch it on, and every day at 9:00 it will say "Drink water" in the chat.` `None` for
/// one that has no steps, or no time Sovra can use.
pub fn in_short_once_on(
    definition: &Definition,
    catalogue: &ActionCatalogue,
    zone: &LocalZone,
) -> Option<String> {
    let When::AtATime { cadence } = definition.when else {
        return None;
    };
    let times = cadence_words(cadence.to_cadence()?);
    if definition.steps.is_empty() {
        return None;
    }
    let teller = Teller::new(definition, catalogue, zone);
    let start = format!("Switch it on, and {times}");
    Some(on_one_line(&teller.sentences(&start, &definition.steps)))
}

/// What one step of `definition` does, to finish "It will …": `say "Bye" in the chat`.
pub fn step_in_short(
    step: &Step,
    definition: &Definition,
    catalogue: &ActionCatalogue,
    zone: &LocalZone,
) -> String {
    let teller = Teller::new(definition, catalogue, zone);
    on_one_line(&teller.thing(step, true))
}

struct Teller<'a> {
    catalogue: &'a ActionCatalogue,
    zone: &'a LocalZone,
    steps: BTreeMap<&'a StepId, &'a Step>,
}

/// The **If** that goes with the question before it: what is done after a yes, and after a
/// no.
fn ways<'a>(asks: &AskStep, next: Option<&'a Step>) -> Option<&'a IfStep> {
    let AskKind::Choice { options } = &asks.answer else {
        return None;
    };
    let [yes, _no] = options.as_slice() else {
        return None;
    };
    let Some(Step::If(way)) = next else {
        return None;
    };
    let is_yes = Comparison::Equals {
        value: Input::Value(Value::text(yes)),
    };
    (way.left.step == asks.id && way.left.field == [CHOICE] && way.test == is_yes).then_some(way)
}

impl<'a> Teller<'a> {
    fn new(
        definition: &'a Definition,
        catalogue: &'a ActionCatalogue,
        zone: &'a LocalZone,
    ) -> Self {
        let rows = definition.outline();
        Self {
            catalogue,
            zone,
            steps: rows.iter().map(|row| (row.step.id(), row.step)).collect(),
        }
    }

    /// `steps` after `start`, with a sentence of its own for a question with two ways.
    fn sentences(&self, start: &str, steps: &[Step]) -> String {
        let forks = steps.iter().enumerate().find_map(|(at, step)| match step {
            Step::AskMeFirst(asks) => Some((at, asks, ways(asks, steps.get(at + 1))?)),
            Step::Do(_) | Step::If(_) | Step::Wait(_) | Step::Stop(_) => None,
        });
        let Some((at, asks, way)) = forks else {
            return format!("{start} it will {}.", self.things(steps));
        };
        let rest = &steps[at + 2..];
        let AskKind::Choice { options } = &asks.answer else {
            return format!("{start} it will {}.", self.things(steps));
        };
        let after = |option: usize, steps: &[Step]| {
            let answer = in_quotes(&shortened(&options[option], MAX_WORDS_CHARS));
            let does = if steps.is_empty() {
                if rest.is_empty() {
                    "it ends"
                } else {
                    "it goes on"
                }
                .to_owned()
            } else {
                format!("it will {}", self.things(steps))
            };
            format!("after {answer} {does}")
        };
        let mut said = format!(
            "{start} it will {}. {}; {}.",
            self.things(&steps[..=at]),
            capitalised(&after(0, &way.then)),
            after(1, &way.otherwise),
        );
        if !rest.is_empty() {
            said.push(' ');
            said.push_str(&self.sentences("Then", rest));
        }
        said
    }

    /// Steps in one list: `ask "Are you okay?" and say "Good!"`.
    fn things(&self, steps: &[Step]) -> String {
        let told = if steps.len() > MAX_TOLD {
            MAX_TOLD - 1
        } else {
            steps.len()
        };
        let mut things = Vec::new();
        let mut only_after_a_yes = false;
        for step in &steps[..told] {
            let thing = self.thing(step, steps.len() == 1);
            things.push(if only_after_a_yes {
                format!("after a yes {thing}")
            } else {
                thing
            });
            only_after_a_yes =
                matches!(step, Step::AskMeFirst(asks) if asks.answer == AskKind::Approval);
        }
        if told < steps.len() {
            things.push(format!("do {} more things", steps.len() - told));
        }
        all_of_words(&things)
    }

    /// `alone` when nothing else is said beside it.
    fn thing(&self, step: &Step, alone: bool) -> String {
        match step {
            Step::Do(step) => self.does(step, alone),
            Step::AskMeFirst(step) => format!("ask {}", self.text(&step.question)),
            Step::If(step) => {
                let then = self.things(&step.then);
                let test = self.test(step);
                if step.otherwise.is_empty() {
                    format!("{then} if {test}")
                } else {
                    format!("{then} if {test} or else {}", self.things(&step.otherwise))
                }
            }
            Step::Wait(step) => match step.wait {
                WaitFor::Duration { ms } => format!("wait {}", span_words(ms)),
                WaitFor::Until { at, .. } => format!("wait until {}", moment_words(at, self.zone)),
            },
            Step::Stop(step) if step.message.says_nothing() => "stop".to_owned(),
            Step::Stop(step) => format!("stop and say {}", self.text(&step.message)),
        }
    }

    fn does(&self, step: &DoStep, alone: bool) -> String {
        let Some(spec) = self.catalogue.get(&step.action) else {
            return not_known(&step.action);
        };
        if let Some((app, does)) = connected_words(spec) {
            return format!("use {} in {app}", in_quotes(does));
        }
        let given = |name: &str| {
            let input = step.inputs.get(name)?;
            Some(self.input(input, spec.inputs.get(name)))
        };
        let short = match BuiltinAction::named(&step.action) {
            // Which chat that is depends on where it is run, so it is not said here.
            Some(BuiltinAction::ChatSay) => given("text").map(|text| {
                let place = if alone { " in the chat" } else { "" };
                format!("say {text}{place}")
            }),
            Some(BuiltinAction::NoteSave) => given("text")
                .zip(given("title"))
                .map(|(text, title)| format!("save {text} as a note called {title}")),
            Some(BuiltinAction::AiAnswer | BuiltinAction::AiYesNo) => {
                given("question").map(|question| format!("ask the AI {question}"))
            }
            Some(
                BuiltinAction::NotifyShow
                | BuiltinAction::NoteRemove
                | BuiltinAction::FilesList
                | BuiltinAction::FilesReadText
                | BuiltinAction::FilesCopy
                | BuiltinAction::FilesRemoveCopy
                | BuiltinAction::FilesMove
                | BuiltinAction::FilesMoveBack
                | BuiltinAction::FilesMakeFolder,
            )
            | None => None,
        };
        short.unwrap_or_else(|| {
            action_words(&spec.sentence, |name| {
                let yes = match step.inputs.get(name)? {
                    Input::Value(Value::YesNo(yes)) => Some(*yes),
                    Input::Value(_) | Input::From(_) | Input::Template(_) | Input::Blank { .. } => {
                        None
                    }
                };
                Some(Said::given(given(name)?, yes))
            })
        })
    }

    fn input(&self, input: &Input, spec: Option<&InputSpec>) -> String {
        match input {
            Input::Value(Value::Text(text)) if text.chars().count() > MAX_WORDS_CHARS => {
                in_quotes(&shortened(text, MAX_WORDS_CHARS))
            }
            Input::Value(value) => value_in(value, spec),
            Input::From(reference) => self.result(reference),
            Input::Template(template) => self.text(template),
            Input::Blank { .. } => OPEN.to_owned(),
        }
    }

    /// A text in quotes, or what it hands on when it is one earlier result and no more.
    fn text(&self, template: &Template) -> String {
        if let [Part::From(reference)] = template.0.as_slice() {
            return self.result(reference);
        }
        let parts = template.0.iter().map(|part| match part {
            Part::Text(text) => text.clone(),
            Part::From(reference) => format!("[{}]", self.result(reference)),
        });
        let words: String = parts.collect();
        in_quotes(&shortened(words.trim(), MAX_WORDS_CHARS))
    }

    /// What an earlier result is called where the person is "you": "your answer".
    fn result(&self, reference: &Reference) -> String {
        let step = self.steps.get(&reference.step).copied();
        let field = reference.field.as_slice();
        if let (Some(Step::AskMeFirst(asks)), [name]) = (step, field) {
            let is_the_only_box =
                matches!(&asks.answer, AskKind::Form { fields } if fields.len() == 1);
            if name == APPROVED || name == CHOICE || is_the_only_box && name != ANSWERED {
                return "your answer".to_owned();
            }
        }
        Called::of(MadeBy::step(step), field).alone()
    }

    fn test(&self, step: &IfStep) -> String {
        let left = self.result(&step.left);
        match &step.test {
            Comparison::Equals { value } => format!("{left} is {}", self.input(value, None)),
            Comparison::Contains { value } => {
                format!("{left} contains {}", self.input(value, None))
            }
            Comparison::IsMoreThan { value } => {
                format!("{left} is more than {}", self.input(value, None))
            }
            Comparison::IsEmpty => format!("{left} is empty"),
            Comparison::IsOneOf { values } => {
                let values: Vec<String> = values.iter().map(value_words).collect();
                format!("{left} is {}", any_of_words(&values))
            }
        }
    }
}
