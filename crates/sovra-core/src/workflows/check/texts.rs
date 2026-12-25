//! Every piece of text a workflow's file holds, and where each one sits.
//!
//! It reads the saved form itself and not a list of fields, so a place that
//! is added to the format later is looked at without anyone remembering to:
//! notes and labels, people's names, the words beside a box, the names of
//! fields, the names of steps.

use std::collections::BTreeSet;

use serde_json::{Map, Value};

/// Where a piece of text sits in a workflow's file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Place<'t> {
    Title,
    Description,
    Step(&'t str),
    /// What the step of that name gives for the input of that name.
    Input(&'t str, &'t str),
    Note(&'t str),
    Label(&'t str),
    Elsewhere,
}

/// Places where something was found, each once, in reading order.
#[derive(Debug, Default)]
pub(super) struct Places<'t> {
    seen: BTreeSet<Place<'t>>,
    pub(super) order: Vec<Place<'t>>,
}

impl<'t> Places<'t> {
    pub(super) fn add(&mut self, place: Place<'t>) {
        if self.seen.insert(place) {
            self.order.push(place);
        }
    }
}

/// One piece of text, a name included.
pub(super) struct Piece<'t> {
    pub(super) text: &'t str,
    pub(super) place: Place<'t>,
    /// A person really writes several lines here: in a step's note, and in
    /// an input whose action says so.
    pub(super) several_lines: bool,
}

/// Whoever is shown every piece of text.
pub(super) struct Reader<'r, 't> {
    /// Whether an action takes text of several lines for one of its inputs.
    pub(super) several_lines: &'r dyn Fn(&str, &str) -> bool,
    pub(super) look: &'r mut dyn FnMut(Piece<'t>),
}

impl<'t> Reader<'_, 't> {
    /// Reads the whole of a workflow's saved form.
    pub(super) fn workflow(&mut self, saved: &'t Value) {
        let Some(parts) = saved.as_object() else {
            return;
        };
        for (name, part) in parts {
            match name.as_str() {
                "title" => self.within(part, Place::Title, false),
                "description" => self.within(part, Place::Description, false),
                "editor" => {
                    let pinned = |kind: &str| part.get(kind).and_then(Value::as_object);
                    for (step, note) in pinned("notes").into_iter().flatten() {
                        self.within(note, Place::Note(step), true);
                    }
                    for (step, label) in pinned("labels").into_iter().flatten() {
                        self.within(label, Place::Label(step), false);
                    }
                    // A step's name is looked at where the step is; a note
                    // can be pinned to a name no step has.
                    for kind in ["notes", "labels", "places"] {
                        for (step, _) in pinned(kind).into_iter().flatten() {
                            self.one(step, Place::Elsewhere, false);
                        }
                    }
                }
                _ => self.within(part, Place::Elsewhere, false),
            }
        }
    }

    fn one(&mut self, text: &'t str, place: Place<'t>, several_lines: bool) {
        (self.look)(Piece {
            text,
            place,
            several_lines,
        });
    }

    /// Everything under `value`, the names of fields included. A step inside
    /// `value` is named as the place of what it holds.
    fn within(&mut self, value: &'t Value, place: Place<'t>, several_lines: bool) {
        match value {
            Value::Null | Value::Bool(_) | Value::Number(_) => {}
            Value::String(text) => self.one(text, place, several_lines),
            Value::Array(items) => {
                for item in items {
                    self.within(item, place, several_lines);
                }
            }
            Value::Object(fields) => {
                // A step is saved as its kind's name around it, with its own
                // name inside: from here down, text belongs to that step.
                if let Some((step, inside)) = step_saved_as(fields) {
                    self.step(inside, step);
                    return;
                }
                for (name, field) in fields {
                    self.one(name, place, false);
                    // A blank is one question, whatever fills it in.
                    self.within(field, place, several_lines && name != "blank");
                }
            }
        }
    }

    fn step(&mut self, inside: &'t Map<String, Value>, step: &'t str) {
        let action = inside.get("action").and_then(Value::as_str);
        for (name, field) in inside {
            let inputs = field.as_object().filter(|_| name == "inputs");
            match (action, inputs) {
                (Some(action), Some(inputs)) => {
                    for (input, given) in inputs {
                        let place = Place::Input(step, input);
                        self.one(input, place, false);
                        let several_lines = (self.several_lines)(action, input);
                        self.within(given, place, several_lines);
                    }
                }
                (Some(_) | None, Some(_) | None) => {
                    self.within(field, Place::Step(step), false);
                }
            }
        }
    }
}

/// The step `fields` is the saved form of, when it is one: its name, and what
/// it holds.
fn step_saved_as(fields: &Map<String, Value>) -> Option<(&str, &Map<String, Value>)> {
    const KINDS: [&str; 5] = ["do", "ask_me_first", "if", "wait", "stop"];
    let mut only = fields.iter();
    let (kind, inside) = only.next()?;
    if only.next().is_some() || !KINDS.contains(&kind.as_str()) {
        return None;
    }
    let inside = inside.as_object()?;
    Some((inside.get("id")?.as_str()?, inside))
}
