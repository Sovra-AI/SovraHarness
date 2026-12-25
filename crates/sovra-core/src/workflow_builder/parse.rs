//! Reading the edits a model wrote, and refusing a place it made up.
//!
//! A model writes edits as JSON. They are read with the edits' own readers,
//! which refuse anything they do not know, and every failure is turned into a
//! sentence that names the edit and the part that is wrong, with the exact
//! saved form of that kind of edit beside it.

use std::collections::BTreeMap;

use super::guide::{edit_example, edit_kinds};
use super::{MAX_EDITS_BYTES, Refused};
use crate::workflow_desk::MAX_EDITS_PER_CHANGE;
use crate::workflows::{
    ActionCatalogue, ActionName, Definition, Edit, Input, MAX_READ_DEPTH, Step, StepId, TextRule,
    Value, in_quotes, inside_quotes,
};

const ONLY_THE_PERSON: &str = "An edit can only be one of those kinds. Turning a workflow on, \
     accepting a change, undoing, restoring, deleting and running are the person's to do, on \
     the Workflows page.";

/// Reads the edits of one change as a model wrote them.
///
/// Strict: the list is bounded in number ([`MAX_EDITS_PER_CHANGE`]) and in
/// size ([`MAX_EDITS_BYTES`]), and an edit with a kind, a part or a value
/// Sovra does not know is refused, never skipped. The refusal says which edit
/// it was, counted from 0 in `edit`, and names it "Edit 1" in words.
pub fn parse_edits(edits: &serde_json::Value) -> Result<Vec<Edit>, Refused> {
    let serde_json::Value::Array(items) = edits else {
        return Err(
            Refused::plain("\"edits\" must be a list of edits, and it is not a list.").with_fix(
                "Write it like this: [{\"rename\":{\"title\":\"File my invoices\"}}]. \
                 workflow_actions gives the exact form of every edit.",
            ),
        );
    };
    if items.is_empty() {
        return Err(Refused::plain(
            "There is nothing to change: the list of edits is empty.",
        ));
    }
    if items.len() > MAX_EDITS_PER_CHANGE {
        return Err(Refused::plain(format!(
            "That is {} edits at once, and Sovra makes at most {MAX_EDITS_PER_CHANGE} together.",
            items.len()
        ))
        .with_fix("Make them a few at a time."));
    }
    // Counted as the text a model sent would be, without building that text
    // again for a list that is already far too long.
    let size = edits.to_string().len();
    if size > MAX_EDITS_BYTES {
        return Err(Refused::plain(format!(
            "These edits are too large to make as one change: {size} bytes, and Sovra takes at \
             most {MAX_EDITS_BYTES}."
        ))
        .with_fix("Make them a few at a time, and keep long text out of step names."));
    }
    items
        .iter()
        .enumerate()
        .map(|(index, item)| parse_edit(index, item))
        .collect()
}

fn parse_edit(index: usize, item: &serde_json::Value) -> Result<Edit, Refused> {
    let number = index + 1;
    let kind = match item {
        serde_json::Value::String(kind) => kind.clone(),
        serde_json::Value::Object(parts) if parts.len() == 1 => {
            parts.keys().next().cloned().unwrap_or_default()
        }
        serde_json::Value::Object(parts) => {
            let named: Vec<String> = parts.keys().take(8).map(|kind| shown_kind(kind)).collect();
            return Err(Refused::plain(format!(
                "Edit {number} must name exactly one kind of edit, and it names {}: {}.",
                parts.len(),
                if named.is_empty() {
                    "none".to_owned()
                } else {
                    named.join(", ")
                }
            ))
            .with_fix(
                "Write one edit as its kind's name around its parts, like \
                 {\"remove_step\":{\"step\":\"tell\"}}, and put each edit in the list by itself.",
            )
            .at_edit(index));
        }
        serde_json::Value::Null
        | serde_json::Value::Bool(_)
        | serde_json::Value::Number(_)
        | serde_json::Value::Array(_) => {
            return Err(Refused::plain(format!(
                "Edit {number} is not an edit: it is {}.",
                found_words(item)
            ))
            .with_fix(
                "Write one edit as its kind's name around its parts, like \
                 {\"remove_step\":{\"step\":\"tell\"}}.",
            )
            .at_edit(index));
        }
    };
    let kinds = edit_kinds();
    if !kinds.contains(&kind) {
        return Err(Refused::plain(format!(
            "Edit {number} asks for {}, which is not a kind of edit. The kinds are: {}.",
            shown_kind(&kind),
            kinds.join(", ")
        ))
        .with_fix(ONLY_THE_PERSON)
        .at_edit(index));
    }
    serde_json::from_value::<Edit>(item.clone()).map_err(|error| {
        let example = edit_example(&kind).map_or_else(String::new, |example| {
            format!(" Write {kind} like this: {example}.")
        });
        Refused::plain(format!(
            "Edit {number} ({kind}) {}",
            explain(&error.to_string())
        ))
        .with_fix(format!(
            "Correct that part and send the change again.{example} workflow_actions gives the \
             exact form of every step and value."
        ))
        .at_edit(index)
    })
}

/// The kind of edit a model named, in quotes and cut when it is long.
fn shown_kind(kind: &str) -> String {
    in_quotes(&kind.chars().take(60).collect::<String>())
}

/// A reader's complaint in words that name the part that is wrong. It ends
/// the sentence "Edit 2 (`set_input`) …".
fn explain(detail: &str) -> String {
    let named = detail
        .split_once('`')
        .and_then(|(_, rest)| rest.split_once('`'))
        .map(|(name, _)| name);
    match named {
        Some(name) if detail.starts_with("unknown field") => {
            format!("has a part Sovra does not know: {}.", in_quotes(name))
        }
        Some(name) if detail.starts_with("unknown variant") => {
            format!("uses {} where Sovra knows no such kind.", in_quotes(name))
        }
        Some(name) if detail.starts_with("missing field") => {
            format!("is missing its {}.", in_quotes(name))
        }
        Some(name) if detail.starts_with("duplicate field") => {
            format!("says two things about {}.", in_quotes(name))
        }
        Some(_) | None => match detail
            .strip_prefix("invalid type: ")
            .or_else(|| detail.strip_prefix("invalid value: "))
            // What was found is the model's own text, and may hold anything.
            .and_then(|rest| rest.rsplit_once(", expected "))
        {
            Some((found, expected)) => format!(
                "has {} where Sovra expects {}.",
                found_in_words(found),
                expected_in_words(expected)
            ),
            None if detail == "not a number" => {
                "has a number Sovra cannot read. Write a number as text, like \"500\".".to_owned()
            }
            None => format!(
                "is not written the way Sovra reads it ({}).",
                inside_quotes(detail)
            ),
        },
    }
}

/// What a reader says it found, in plain words.
fn found_in_words(found: &str) -> String {
    let (kind, value) = found.split_once(' ').unwrap_or((found, ""));
    let value = value.trim_matches('`');
    match kind {
        "string" => format!("the text {}", in_quotes(value.trim_matches('"'))),
        "integer" | "floating" => format!("the number {}", value.trim_start_matches("point ")),
        "boolean" => format!("the yes-or-no value {value}"),
        "map" => "a group of named parts".to_owned(),
        "sequence" => "a list".to_owned(),
        "null" | "unit" | "Option" => "nothing".to_owned(),
        _ => inside_quotes(found),
    }
}

/// What a reader says it wanted, in plain words.
fn expected_in_words(expected: &str) -> String {
    let first = expected.split_whitespace().next().unwrap_or_default();
    match first {
        "u8" | "u16" | "u32" | "u64" | "usize" => "a whole number that is not negative".to_owned(),
        "i8" | "i16" | "i32" | "i64" | "isize" => "a whole number".to_owned(),
        "a" if expected.starts_with("a string") => "text".to_owned(),
        "a" if expected.starts_with("a boolean") => "true or false".to_owned(),
        "a" if expected.starts_with("a sequence") => "a list".to_owned(),
        "a" if expected.starts_with("a map") || expected.starts_with("a group") => {
            "a group of named parts".to_owned()
        }
        "string" => "text".to_owned(),
        "struct" | "tuple" => "a group of named parts".to_owned(),
        "unit" => "only the kind's name, with no parts".to_owned(),
        "enum" | "variant" | "newtype" => "one named kind".to_owned(),
        _ => expected.to_owned(),
    }
}

fn found_words(item: &serde_json::Value) -> &'static str {
    match item {
        serde_json::Value::Null => "nothing",
        serde_json::Value::Bool(_) => "a yes-or-no value",
        serde_json::Value::Number(_) => "a number",
        serde_json::Value::String(_) => "text",
        serde_json::Value::Array(_) => "a list",
        serde_json::Value::Object(_) => "a group of named parts",
    }
}

// ---------------------------------------------------------------------------
// A place is never made up
// ---------------------------------------------------------------------------

/// What [`place_faults`] found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlaceCheck {
    /// No edit gives a place a value it cannot be.
    Clear,
    /// One does, and the change is refused.
    Refused(Refused),
    /// An edit gives an input of a step that is already in the workflow, so
    /// the workflow has to be read before the edit can be judged.
    NeedsWorkflow,
}

/// Looks for an edit that gives a place a fixed value the place cannot be: a
/// folder by a bare name, where a folder is the full location of one.
///
/// The checker reports such a value as something still to fix and lets a
/// person's edit stand. The helper's is refused here, before the desk is
/// asked, in the words [`InputSpec::refuses`](crate::workflows::InputSpec)
/// gives: a helper that does not know a folder leaves a blank with a
/// question, and never a guess. A location that is well formed is not judged:
/// nothing here can tell whether the person named it.
///
/// `working` is the workflow as it is. Without it, an edit to a step that is
/// already there answers [`PlaceCheck::NeedsWorkflow`].
pub fn place_faults(
    working: Option<&Definition>,
    edits: &[Edit],
    catalogue: &ActionCatalogue,
) -> PlaceCheck {
    // The action of every step this change itself adds or replaces.
    let mut added: BTreeMap<StepId, ActionName> = BTreeMap::new();
    for (index, edit) in edits.iter().enumerate() {
        match edit {
            Edit::AddStep { step, .. } | Edit::ReplaceStep { with: step, .. } => {
                if let Some(refused) = step_fault(step, catalogue, &mut added, 0) {
                    return PlaceCheck::Refused(refused.at_edit(index));
                }
            }
            Edit::SetInput {
                step,
                input,
                give: Input::Value(value),
            } => {
                let action = match (added.get(step), working) {
                    (Some(action), _) => action.clone(),
                    (None, None) => return PlaceCheck::NeedsWorkflow,
                    (None, Some(working)) => match working.find(step) {
                        Some(Step::Do(found)) => found.action.clone(),
                        // The checked edits refuse these in their own words.
                        Some(Step::AskMeFirst(_) | Step::If(_) | Step::Wait(_) | Step::Stop(_))
                        | None => continue,
                    },
                };
                if let Some(refused) = input_fault(step, &action, input, value, catalogue) {
                    return PlaceCheck::Refused(refused.at_edit(index));
                }
            }
            Edit::SetInput {
                give: Input::From(_) | Input::Template(_) | Input::Blank { .. },
                ..
            }
            | Edit::RemoveStep { .. }
            | Edit::MoveStep { .. }
            | Edit::ClearInput { .. }
            | Edit::SetWhen { .. }
            | Edit::SetLimits { .. }
            | Edit::Rename { .. }
            | Edit::PlaceBox { .. }
            | Edit::ClearPlace { .. }
            | Edit::Tidy
            | Edit::SetLabel { .. }
            | Edit::ClearLabel { .. }
            | Edit::SetNote { .. }
            | Edit::ClearNote { .. }
            | Edit::SetEditor { .. } => {}
        }
    }
    PlaceCheck::Clear
}

fn step_fault(
    step: &Step,
    catalogue: &ActionCatalogue,
    added: &mut BTreeMap<StepId, ActionName>,
    depth: usize,
) -> Option<Refused> {
    match step {
        Step::Do(found) => {
            added.insert(found.id.clone(), found.action.clone());
            found.inputs.iter().find_map(|(name, input)| match input {
                Input::Value(value) => {
                    input_fault(&found.id, &found.action, name, value, catalogue)
                }
                Input::From(_) | Input::Template(_) | Input::Blank { .. } => None,
            })
        }
        // As far in as every other reader of a workflow goes.
        Step::If(found) if depth < MAX_READ_DEPTH => found
            .then
            .iter()
            .chain(&found.otherwise)
            .find_map(|inner| step_fault(inner, catalogue, added, depth + 1)),
        Step::If(_) | Step::AskMeFirst(_) | Step::Wait(_) | Step::Stop(_) => None,
    }
}

fn input_fault(
    step: &StepId,
    action: &ActionName,
    input: &str,
    value: &Value,
    catalogue: &ActionCatalogue,
) -> Option<Refused> {
    let wanted = catalogue.get(action)?.inputs.get(input)?;
    wanted.place?;
    let why = wanted.refuses(value)?;
    let fix = match wanted.rule {
        Some(TextRule::FolderLocation) => {
            "Give the full location of the folder the person named, or leave it blank with a \
             question: {\"blank\":{\"ask\":\"Which folder holds your invoices?\"}}."
        }
        Some(TextRule::FileName | TextRule::EmailAddress) | None => {
            "Give exactly what the person named, or leave it blank with a question: \
             {\"blank\":{\"ask\":\"Where should this go?\"}}."
        }
    };
    let mut refused = Refused::plain(format!(
        "The step {} cannot use what it is given for {}: {why}.",
        in_quotes(step.as_str()),
        in_quotes(input)
    ))
    .with_fix(fix);
    refused.steps = vec![step.clone()];
    Some(refused)
}
