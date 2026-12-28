//! The question before a try.
//!
//! A try really reads the folders a workflow names: that is what makes it show
//! something true. Sovra's helper may enter a folder in a workflow that is not
//! on without anyone being asked. So a folder the helper chose is read by a try
//! only after the person said yes to it, once.
//!
//! - A folder the person picked or typed themselves is not asked about.
//! - A yes is for the folders that were named in the question. Another one the
//!   helper enters later is asked about again.
//! - A folder that the version they last put to use names is one they agreed
//!   to, and is not asked about either.
//! - A copy or a move is only shown in a try, so its folders are not asked
//!   about. This rests on [`RunState::to_look_at`]: a trial run looks at no
//!   file for the question before such a step. If it ever does, its folders
//!   belong in the question here as well.
//!
//! The yes is kept in the [`DeskRecord`]. [`DeskCommand::LetTryRead`] is the
//! only way to give it, and that is a person's command. Whatever starts a try
//! asks [`may_try_now`](crate::workflow_runs::may_try_now), which refuses one
//! while [`WorkflowView::ask_before_try`] names a folder.

use std::collections::{BTreeMap, BTreeSet};

use super::DeskRecord;
#[cfg(doc)]
use super::{DeskCommand, WorkflowView};
use crate::shown_words::has_hidden;
#[cfg(doc)]
use crate::workflows::RunState;
use crate::workflows::{
    ActionCatalogue, ActionSpec, Definition, EffectClass, Input, Step, StepId, TextRule, Value,
    in_quotes,
};

/// How many folders one workflow remembers as the person's own. A workflow
/// names fewer than this at once, and the ones it names are never forgotten.
pub const MAX_FOLDERS_KNOWN: usize = 1_000;
/// The longest folder that is named inside a sentence. A longer one would
/// leave no room on a phone for what the sentence says.
const MAX_FOLDER_IN_A_SENTENCE: usize = 120;

/// Every folder a workflow names, by the step and the input that names it.
/// `only` picks the actions to look at.
fn folders_named<'a>(
    definition: &'a Definition,
    catalogue: &ActionCatalogue,
    only: impl Fn(&ActionSpec) -> bool,
) -> Vec<((&'a StepId, &'a str), &'a str)> {
    let mut named = Vec::new();
    for row in definition.outline() {
        let Step::Do(step) = row.step else {
            continue;
        };
        let Some(spec) = catalogue.get(&step.action).filter(|spec| only(spec)) else {
            continue;
        };
        for (name, given) in &step.inputs {
            let is_folder = spec
                .inputs
                .get(name)
                .is_some_and(|input| input.rule == Some(TextRule::FolderLocation));
            // A folder is always written out: the checker refuses one that is
            // worked out by an earlier step, and nothing with an error is
            // tried.
            if is_folder && let Input::Value(Value::Text(folder)) = given {
                named.push(((&step.id, name.as_str()), folder.as_str()));
            }
        }
    }
    named
}

/// Whether a try may carry this action out instead of only showing it. Judged
/// by the action's mildest class, so no folder is left out because one call
/// of it could turn out to be stricter.
fn may_be_a_real_look(spec: &ActionSpec) -> bool {
    spec.class() == EffectClass::Reads && !spec.leaves_computer()
}

impl DeskRecord {
    /// The folders the person has to say yes to before this workflow is tried,
    /// in the order its steps name them. Empty when there is nothing to ask.
    /// `agreed` is the version they last put to use, when there is one and it
    /// can be read.
    pub fn folders_to_ask(
        &self,
        definition: &Definition,
        agreed: Option<&Definition>,
        catalogue: &ActionCatalogue,
    ) -> Vec<String> {
        if !self.helper_had_a_hand() {
            return Vec::new();
        }
        let agreed: BTreeSet<&str> = agreed
            .map(|agreed| folders_named(agreed, catalogue, |_| true))
            .unwrap_or_default()
            .into_iter()
            .map(|(_, folder)| folder)
            .collect();
        let mut ask: Vec<String> = Vec::new();
        for (_, folder) in folders_named(definition, catalogue, may_be_a_real_look) {
            let known =
                agreed.contains(folder) || self.folders_known.iter().any(|known| known == folder);
            if !known && !ask.iter().any(|asked| asked == folder) {
                ask.push(folder.to_owned());
            }
        }
        ask
    }

    /// Notes the folders the person has just chosen themselves: what a change
    /// of theirs put where another folder, or none, was before. A folder the
    /// helper chose and the person left alone is not one of them. Returns
    /// whether that is news, which is when the record has to be saved again.
    pub fn note_folders_chosen(
        &mut self,
        before: &Definition,
        after: &Definition,
        catalogue: &ActionCatalogue,
    ) -> bool {
        let any = |_: &ActionSpec| true;
        let were: BTreeMap<_, _> = folders_named(before, catalogue, any).into_iter().collect();
        let chosen: Vec<String> = folders_named(after, catalogue, any)
            .into_iter()
            .filter(|(at, folder)| were.get(at) != Some(folder))
            .map(|(_, folder)| folder.to_owned())
            .collect();
        self.know(chosen, after, catalogue)
    }

    /// The person said yes to every folder [`Self::folders_to_ask`] names.
    /// Returns whether that is news.
    pub fn let_try_read(
        &mut self,
        definition: &Definition,
        agreed: Option<&Definition>,
        catalogue: &ActionCatalogue,
    ) -> bool {
        let yes = self.folders_to_ask(definition, agreed, catalogue);
        self.know(yes, definition, catalogue)
    }

    fn know(
        &mut self,
        folders: Vec<String>,
        working: &Definition,
        catalogue: &ActionCatalogue,
    ) -> bool {
        let mut news = false;
        for folder in folders {
            if !self.folders_known.contains(&folder) {
                self.folders_known.push(folder);
                news = true;
            }
        }
        // The oldest that the workflow no longer names are forgotten first,
        // which only means that they would be asked about again.
        let mut over = self.folders_known.len().saturating_sub(MAX_FOLDERS_KNOWN);
        if over > 0 {
            let named: BTreeSet<&str> = folders_named(working, catalogue, |_| true)
                .into_iter()
                .map(|(_, folder)| folder)
                .collect();
            self.folders_known.retain(|folder| {
                let forget = over > 0 && !named.contains(folder.as_str());
                over -= usize::from(forget);
                !forget
            });
        }
        news
    }
}

/// Why a try waits for the person's yes to `folders`, in a sentence that can
/// be read on a phone. `None` when nothing is asked.
pub fn waits_for_a_yes(folders: &[String]) -> Option<String> {
    let first = folders.first()?;
    // One that is too long, or that would not be seen for what it is, is left
    // to the question on the computer, which names each in full.
    let fits = first.chars().count() <= MAX_FOLDER_IN_A_SENTENCE && !has_hidden(first);
    let chose = match (folders.len(), fits) {
        (1, true) => format!("a folder this reads: {}", in_quotes(first)),
        (1, false) => "a folder this reads".to_owned(),
        (more, true) => format!("{more} folders this reads, {} among them", in_quotes(first)),
        (more, false) => format!("{more} folders this reads"),
    };
    Some(format!(
        "Sovra's helper chose {chose}. Try it on your computer first."
    ))
}

#[cfg(test)]
#[path = "first_try_tests.rs"]
mod tests;
