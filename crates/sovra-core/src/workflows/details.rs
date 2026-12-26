//! The details an **Ask me first** asks for: a new one, and the name each is
//! saved under.
//!
//! A detail is known by the words beside its box, and later steps say those
//! words. The name is what the workflow is saved with, and no person is asked
//! for one: it is made from the first words a person gives the detail, and it
//! stays when the words change later, because a step that uses the answer
//! names it so.

use super::check::is_field_name;
use super::definition::{Definition, FieldKind, FormField, StepId, references_of};
use super::edit::short_name;

/// What the name and the words of a detail begin with until a person has
/// written words of their own that a name can be made from.
const NAME: &str = "detail";
const WORDS: &str = "Detail";

impl FormField {
    /// One more detail for a question that asks for `others`.
    pub fn one_more(others: &[Self]) -> Self {
        let mut count = others.len() + 1;
        while taken(others, &format!("{NAME}_{count}")) {
            count += 1;
        }
        Self {
            name: format!("{NAME}_{count}"),
            label: format!("{WORDS} {count}"),
            kind: FieldKind::Text,
        }
    }

    /// Whether nobody has written anything for this detail yet.
    fn is_as_made(&self) -> bool {
        let number = |text: &str, start: &str| {
            let rest = text.strip_prefix(start)?;
            rest.parse::<usize>().ok()
        };
        let named = number(&self.name, &format!("{NAME}_"));
        named.is_some() && named == number(&self.label, &format!("{WORDS} "))
    }
}

impl Definition {
    /// Puts `words` beside the box at `at` of `details`, which the question
    /// called `question` asks for.
    ///
    /// The first words a person gives a detail also name it: "How much was
    /// it?" gives `how_much_was_it`, and `how_much_was_it_2` when that is
    /// taken. After that the name stays. Words with none of the letters a
    /// name can have leave it as it was made. A name no workflow may have, as
    /// a file can hold, is made again the same way.
    pub fn word_detail(
        &self,
        question: &StepId,
        details: &mut [FormField],
        at: usize,
        words: &str,
    ) {
        let Some(detail) = details.get(at) else {
            return;
        };
        let cannot_stay = !is_field_name(&detail.name)
            || details
                .iter()
                .filter(|other| other.name == detail.name)
                .count()
                > 1;
        let is_new = detail.is_as_made() && !self.uses_answer(question, &detail.name);
        let name = (cannot_stay || is_new)
            .then(|| name_from(words, details, at))
            .flatten();
        let made = || FormField::one_more(details).name;
        let name = name.or_else(|| cannot_stay.then(made));
        if let Some(detail) = details.get_mut(at) {
            words.clone_into(&mut detail.label);
            if let Some(name) = name {
                detail.name = name;
            }
        }
    }

    /// Whether a step uses the answer to `question` that is saved as `name`.
    fn uses_answer(&self, question: &StepId, name: &str) -> bool {
        self.outline()
            .into_iter()
            .flat_map(|row| references_of(row.step))
            .any(|used| {
                used.step == *question && used.field.first().is_some_and(|field| field == name)
            })
    }
}

fn taken(details: &[FormField], name: &str) -> bool {
    details.iter().any(|detail| detail.name == name)
}

/// A name made from `words` that no other of `details` has, or `None` when
/// there is nothing in them a name can be made of.
fn name_from(words: &str, details: &[FormField], at: usize) -> Option<String> {
    let others: Vec<&FormField> = details
        .iter()
        .enumerate()
        .filter_map(|(place, detail)| (place != at).then_some(detail))
        .collect();
    let base = short_name(words, '_');
    if !base.bytes().any(|byte| byte.is_ascii_alphanumeric()) {
        return None;
    }
    let free = |name: &str| is_field_name(name) && !others.iter().any(|other| other.name == name);
    if free(&base) {
        return Some(base);
    }
    // One more than there are others is enough for all of them.
    (2..=others.len() + 3).find_map(|count| {
        let ending = format!("_{count}");
        let room = super::definition::MAX_STEP_NAME_CHARS.saturating_sub(ending.len());
        // Every letter of a name is one byte, so any cut is a whole letter.
        let stem = base.get(..room.min(base.len())).unwrap_or(&base);
        let name = format!("{}{ending}", stem.trim_end_matches('_'));
        free(&name).then_some(name)
    })
}

#[cfg(test)]
mod tests;
