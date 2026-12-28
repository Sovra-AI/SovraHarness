//! A workflow under `/`: the shortcut every workflow has that was put to use.
//!
//! Workflows are not among [`SkillCatalog::skills`]. A model that looks for a skill to
//! load, a schedule and a message from outside all look there, and none of them may start
//! a workflow: only what a person types or presses is asked through
//! [`SkillCatalog::workflow_call`]. For everybody else [`SkillCatalog::resolve`] refuses
//! the name by itself.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use super::{SkillCatalog, SkillError, slash_query, valid_name};
use crate::Timestamp;
use crate::workflows::{DefinitionHash, Sentence, WorkflowId, in_quotes};

/// What a workflow is called whose title has no letter a shortcut may hold.
const NO_LETTERS_NAME: &str = "my-workflow";
/// How many earlier names of one workflow are kept from the others.
pub const MAX_FORMER_NAMES: usize = 50;
/// How many of its sentences a card shows before it says how many more there are.
pub const SENTENCES_SHOWN: usize = 6;
/// Names that belong to a part of Sovra that may be added later.
const RESERVED: [&str; 2] = ["say", "say-settings"];

// ---------------------------------------------------------------------------
// The name
// ---------------------------------------------------------------------------

/// The name a workflow has under `/`, and the title it was made from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Shortcut {
    pub name: String,
    pub title: String,
}

/// What one workflow is called under `/`, now and before. It is kept with the workflow,
/// so the name is the same after a restart.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Shortcuts {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub now: Option<Shortcut>,
    /// The names it had, the oldest first. No other workflow gets one of them while this
    /// one is there, so whoever still types it does not start something else unnoticed.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub before: Vec<Shortcut>,
}

impl Shortcuts {
    pub const fn is_empty(&self) -> bool {
        self.now.is_none() && self.before.is_empty()
    }

    /// The name goes to the earlier ones, unless it stands there already. One that nobody
    /// could type, which only a damaged file holds, goes away.
    fn retire(&mut self) {
        self.before.retain(|kept| valid_name(&kept.name));
        if let Some(old) = self.now.take().filter(|old| valid_name(&old.name)) {
            self.before.retain(|kept| kept.name != old.name);
            self.before.push(old);
            let over = self.before.len().saturating_sub(MAX_FORMER_NAMES);
            self.before.drain(..over);
        }
    }
}

/// A workflow that wants a name.
#[derive(Debug, Clone, Copy)]
pub struct Naming<'a> {
    pub id: &'a WorkflowId,
    /// The title it was last put to use with. A name does not follow a title that is
    /// still being typed.
    pub title: &'a str,
    pub created_at: Timestamp,
    pub shortcuts: &'a Shortcuts,
}

/// Gives each of these workflows its name and says which of them changed. `taken` is
/// every name and alias of a skill: a skill always wins.
///
/// A name stays while the title does, whatever else comes and goes. A new title gives a
/// new name, and an earlier title gives its earlier name back.
pub fn name_workflows(
    workflows: &[Naming<'_>],
    taken: &BTreeSet<String>,
) -> Vec<(WorkflowId, Shortcuts)> {
    let mut order: Vec<&Naming<'_>> = workflows.iter().collect();
    order.sort_by(|a, b| a.created_at.cmp(&b.created_at).then(a.id.cmp(b.id)));
    let is_taken = |name: &str| taken.contains(name) || RESERVED.contains(&name);

    // Whose each name is. Those that stay come first, then the earlier ones.
    let mut owner: BTreeMap<&str, &WorkflowId> = BTreeMap::new();
    let mut stays: BTreeSet<&WorkflowId> = BTreeSet::new();
    for workflow in &order {
        if let Some(now) = &workflow.shortcuts.now
            && valid_name(&now.name)
            && !is_taken(&now.name)
            && base(&now.title) == base(workflow.title)
            && !owner.contains_key(now.name.as_str())
        {
            owner.insert(&now.name, workflow.id);
            stays.insert(workflow.id);
        }
    }
    for workflow in &order {
        let kept = workflow
            .shortcuts
            .now
            .iter()
            .chain(&workflow.shortcuts.before);
        for shortcut in kept.filter(|shortcut| valid_name(&shortcut.name)) {
            owner.entry(&shortcut.name).or_insert(workflow.id);
        }
    }
    let mut owner: BTreeMap<String, &WorkflowId> = owner
        .into_iter()
        .map(|(name, id)| (name.to_owned(), id))
        .collect();

    let mut changed = Vec::new();
    for workflow in order {
        let mut shortcuts = workflow.shortcuts.clone();
        if stays.contains(workflow.id) {
            if let Some(now) = &mut shortcuts.now
                && now.title != workflow.title
            {
                workflow.title.clone_into(&mut now.title);
            }
        } else {
            shortcuts.retire();
            let free = |name: &str| {
                !is_taken(name) && owner.get(name).is_none_or(|owner| *owner == workflow.id)
            };
            let earlier = shortcuts
                .before
                .iter()
                .find(|kept| kept.title == workflow.title && free(&kept.name))
                .map(|kept| kept.name.clone());
            let name = earlier.unwrap_or_else(|| {
                let base = base(workflow.title);
                (1..=taken.len() + RESERVED.len() + owner.len() + 1)
                    .map(|number| numbered(&base, number))
                    .find(|name| free(name))
                    .expect("there are more numbers than names in use")
            });
            shortcuts.before.retain(|kept| kept.name != name);
            owner.insert(name.clone(), workflow.id);
            shortcuts.now = Some(Shortcut {
                name,
                title: workflow.title.to_owned(),
            });
        }
        if shortcuts != *workflow.shortcuts {
            changed.push((workflow.id.clone(), shortcuts));
        }
    }
    changed
}

/// The name a title asks for: its letters and digits in lower case, words joined by one
/// hyphen, accents left out. A title without one letter of `a` to `z` gets
/// [`NO_LETTERS_NAME`].
fn base(title: &str) -> String {
    let mut name = String::new();
    'title: for letter in title.chars().flat_map(char::to_lowercase) {
        let plain = match letter {
            // "Sam's list" is sams-list, and an accent on its own is no word's end.
            '\'' | '\u{2019}' | '\u{300}'..='\u{36F}' => continue,
            letter => plain(letter),
        };
        if plain.is_empty() {
            if !name.is_empty() && !name.ends_with('-') {
                name.push('-');
            }
            continue;
        }
        for letter in plain.chars() {
            if name.len() >= 64 {
                break 'title;
            }
            name.push(letter);
        }
    }
    name.truncate(64);
    let name = name.trim_end_matches('-');
    if name.contains(|letter: char| letter.is_ascii_lowercase()) {
        name.to_owned()
    } else {
        NO_LETTERS_NAME.to_owned()
    }
}

/// `base`, or `base-2` and so on, inside the length a name may have.
pub(super) fn numbered(base: &str, number: usize) -> String {
    if number <= 1 {
        return base.to_owned();
    }
    let suffix = format!("-{number}");
    let prefix = &base[..base.len().min(64 - suffix.len())];
    format!("{}{suffix}", prefix.trim_end_matches('-'))
}

/// A letter as a shortcut may hold it, or nothing for one that ends a word there.
fn plain(letter: char) -> &'static str {
    const PLAIN: &str = "abcdefghijklmnopqrstuvwxyz0123456789";
    if let Some(at) = PLAIN.find(letter) {
        return &PLAIN[at..=at];
    }
    match letter {
        'à'..='å' | 'ā' | 'ă' | 'ą' => "a",
        'æ' => "ae",
        'ç' | 'ć' | 'ĉ' | 'ċ' | 'č' => "c",
        'ð' | 'ď' | 'đ' => "d",
        'è'..='ë' | 'ē' | 'ĕ' | 'ė' | 'ę' | 'ě' => "e",
        'ĝ' | 'ğ' | 'ġ' | 'ģ' => "g",
        'ĥ' | 'ħ' => "h",
        'ì'..='ï' | 'ĩ' | 'ī' | 'ĭ' | 'į' | 'ı' => "i",
        'ĵ' => "j",
        'ķ' => "k",
        'ĺ' | 'ļ' | 'ľ' | 'ŀ' | 'ł' => "l",
        'ñ' | 'ń' | 'ņ' | 'ň' | 'ŋ' => "n",
        'ò'..='ö' | 'ø' | 'ō' | 'ŏ' | 'ő' => "o",
        'œ' => "oe",
        'ŕ' | 'ŗ' | 'ř' => "r",
        'ś' | 'ŝ' | 'ş' | 'š' | 'ș' => "s",
        'ß' => "ss",
        'ţ' | 'ť' | 'ŧ' | 'ț' => "t",
        'þ' => "th",
        'ù'..='ü' | 'ũ' | 'ū' | 'ŭ' | 'ů' | 'ű' | 'ų' => "u",
        'ŵ' => "w",
        'ý' | 'ÿ' | 'ŷ' => "y",
        'ź' | 'ż' | 'ž' => "z",
        _ => "",
    }
}

// ---------------------------------------------------------------------------
// The shortcut
// ---------------------------------------------------------------------------

/// Whether a workflow can be started, for whoever types its name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Standing {
    /// It was put to use, so its name runs it. That it does not start by itself
    /// now, or never does, makes no difference.
    On,
    /// It cannot be run by its name. Nothing gives this any more: every
    /// workflow with a name was put to use.
    Off,
    /// It was deleted since Sovra started.
    Deleted,
    /// It cannot be opened, so nothing of it can be run. The words say why.
    CannotRun(String),
}

/// A workflow that was put to use, as Skills and the `/` menu show it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkflowSkill {
    pub id: WorkflowId,
    pub name: String,
    /// The names it had before.
    pub former: Vec<String>,
    /// The title it was last put to use with. It is somebody's own words, so a sentence of
    /// Sovra's shows it in quotes.
    pub title: String,
    /// The workflow as it is now, which is what its name runs, as **Run** does. When
    /// something in it is new to the person they are asked first, there as here.
    pub version: DefinitionHash,
    pub standing: Standing,
    /// It also starts by itself, at a time.
    pub by_itself: bool,
    /// What it does, at most [`SENTENCES_SHOWN`] sentences.
    pub does: Vec<String>,
    /// How many more sentences there are.
    pub more: usize,
}

/// One line of the menu under `/`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Offered<'a> {
    Skill(&'a super::Skill),
    Workflow(&'a WorkflowSkill),
}

/// Why `/<name>` did not start a workflow.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotCalled {
    pub reason: String,
    /// The workflow to look at, when it is still there.
    pub workflow: Option<WorkflowId>,
}

impl WorkflowSkill {
    /// The first of its sentences and how many more there are.
    pub fn sentences(all: &[Sentence]) -> (Vec<String>, usize) {
        let shown: Vec<String> = all
            .iter()
            .take(SENTENCES_SHOWN)
            .map(ToString::to_string)
            .collect();
        let more = all.len() - shown.len();
        (shown, more)
    }

    pub fn is_on(&self) -> bool {
        match self.standing {
            Standing::On | Standing::CannotRun(_) => true,
            Standing::Off | Standing::Deleted => false,
        }
    }

    /// Why it does not start now with `words` typed after its name.
    fn refusal(&self, words: &str) -> Option<NotCalled> {
        let title = in_quotes(&self.title);
        let (reason, workflow) = match &self.standing {
            Standing::Deleted => (crate::workflow_desk::GONE.to_owned(), None),
            Standing::Off => (
                format!("Nothing was started. Open Workflows, choose {title} and press Run."),
                Some(self.id.clone()),
            ),
            Standing::CannotRun(why) => (why.clone(), Some(self.id.clone())),
            Standing::On if words.is_empty() => return None,
            Standing::On => (
                format!(
                    "Nothing was started. The workflow {title} takes no words after its name. \
                     Send /{} alone to run it.",
                    self.name
                ),
                Some(self.id.clone()),
            ),
        };
        Some(NotCalled { reason, workflow })
    }
}

impl SkillCatalog {
    /// Every name a workflow may not have: the skills' names and aliases, turned off or not.
    pub fn taken_names(&self) -> BTreeSet<String> {
        self.skills
            .iter()
            .flat_map(|skill| std::iter::once(&skill.name).chain(&skill.aliases))
            .cloned()
            .collect()
    }

    /// The workflows that have a name, those that were deleted included.
    pub fn workflows(&self) -> &[WorkflowSkill] {
        &self.workflows
    }

    pub fn set_workflows(&mut self, workflows: Vec<WorkflowSkill>) {
        self.workflows = workflows;
    }

    /// The workflow this name is of. A skill of that name wins, and one that is there wins
    /// over one that was deleted.
    pub fn find_workflow(&self, name: &str) -> Option<&WorkflowSkill> {
        if self.find(name).is_some() {
            return None;
        }
        let mut named = self
            .workflows
            .iter()
            .filter(|workflow| workflow.name.eq_ignore_ascii_case(name));
        let first = named.next()?;
        if first.standing == Standing::Deleted {
            return named.next().or(Some(first));
        }
        Some(first)
    }

    /// What a person asked for who typed `text`, or sent it from their paired phone, when it
    /// starts with a workflow's name. `None` when it does not. **Only** for a person: see
    /// the module.
    pub fn workflow_call(&self, text: &str) -> Option<Result<&WorkflowSkill, NotCalled>> {
        let (name, words) = named(text)?;
        if let Some(workflow) = self.find_workflow(name)
            && (workflow.standing != Standing::Deleted || self.formerly(name).is_none())
        {
            return Some(match workflow.refusal(words) {
                Some(refusal) => Err(refusal),
                None => Ok(workflow),
            });
        }
        let now = self.formerly(name)?;
        Some(Err(NotCalled {
            reason: format!(
                "Nothing was started. That workflow is now called {} and runs with /{}.",
                in_quotes(&now.title),
                now.name
            ),
            workflow: Some(now.id.clone()),
        }))
    }

    /// The workflow that had this name before, when nothing has it now.
    fn formerly(&self, name: &str) -> Option<&WorkflowSkill> {
        if self.find(name).is_some() {
            return None;
        }
        self.workflows.iter().find(|workflow| {
            workflow.standing != Standing::Deleted
                && workflow
                    .former
                    .iter()
                    .any(|former| former.eq_ignore_ascii_case(name))
        })
    }

    /// The refusal of a workflow's name for whoever is not a person at Sovra.
    pub(super) fn not_a_skill(&self, name: &str) -> Option<SkillError> {
        (self.find_workflow(name).is_some() || self.formerly(name).is_some()).then(|| {
            SkillError(format!(
                "/{} is a workflow. Only a person starts one, in Sovra on the computer or on a \
                 paired phone.",
                name.to_ascii_lowercase()
            ))
        })
    }

    /// Whether `text` starts with a workflow's name.
    pub fn names_workflow(&self, text: &str) -> bool {
        named(text).is_some_and(|(name, _)| self.not_a_skill(name).is_some())
    }

    /// What the menu under `/` offers for the text before the caret, the best first. A
    /// skill that is called like the text stands before a workflow that is, unless the
    /// text is that workflow's whole name. `None` when nothing is asked for there.
    pub fn menu(&self, text: &str, caret: usize) -> Option<Vec<Offered<'_>>> {
        let query = self.workflow_query(text, caret)?;
        let lower = query.trim().to_lowercase();
        let mut offered: Vec<(u8, Offered<'_>)> = Vec::new();
        // Only a name can be a skill's, and only the text up to the caret counts.
        if slash_query(text, caret).is_some() {
            offered.extend(
                self.skills
                    .iter()
                    .filter(|skill| skill.enabled)
                    .filter_map(|skill| {
                        let score = super::score(skill, &lower)?;
                        // Leaves a place after those that are called so.
                        Some((if score <= 3 { score + 1 } else { score + 2 }, skill))
                    })
                    .map(|(rank, skill)| (rank, Offered::Skill(skill))),
            );
        }
        offered.extend(self.fitting(&lower).map(|(fits, workflow)| {
            let rank = match fits {
                0 if lower.is_empty() => 10,
                0 => 0,
                1 | 2 => 5,
                _ => 9,
            };
            (rank, Offered::Workflow(workflow))
        }));
        offered.sort_by(|(a, one), (b, other)| {
            a.cmp(b).then_with(|| match (one, other) {
                (Offered::Workflow(one), Offered::Workflow(other)) => one.by_title(other),
                // The order of the catalogue, as everywhere.
                (Offered::Skill(_), _) | (_, Offered::Skill(_)) => std::cmp::Ordering::Equal,
            })
        });
        Some(offered.into_iter().map(|(_, offered)| offered).collect())
    }

    fn fitting(&self, query: &str) -> impl Iterator<Item = (u8, &WorkflowSkill)> {
        self.workflows
            .iter()
            .filter(|workflow| workflow.is_on() && self.find(&workflow.name).is_none())
            .filter_map(|workflow| Some((workflow.fits(query)?, workflow)))
    }

    /// The workflows that can be run and fit `query`, the best first: by name, then by title,
    /// then by what they do. A title is found in its own script.
    pub fn search_workflows(&self, query: &str) -> Vec<&WorkflowSkill> {
        let query = query.trim().to_lowercase();
        let mut found: Vec<_> = self.fitting(&query).collect();
        found.sort_by(|(a, one), (b, other)| a.cmp(b).then_with(|| one.by_title(other)));
        found.into_iter().map(|(_, workflow)| workflow).collect()
    }

    /// What somebody is typing after a leading `/`, while it may still be a workflow's name
    /// or title. A title may have spaces and be in any script, where a name may not.
    pub fn workflow_query<'a>(&self, text: &'a str, caret: usize) -> Option<&'a str> {
        if let Some(query) = slash_query(text, caret) {
            return Some(query);
        }
        let query = text.get(..caret)?.trim_start().strip_prefix('/')?;
        let ends = text
            .get(caret..)?
            .chars()
            .next()
            .is_none_or(char::is_whitespace);
        let first = query.split_whitespace().next()?;
        if !ends || query.len() > 512 || query.contains('\n') || self.find(first).is_some() {
            return None;
        }
        let typed = query.to_lowercase();
        let whole = typed.contains(char::is_whitespace);
        self.workflows
            .iter()
            .filter(|workflow| workflow.is_on())
            .any(|workflow| {
                let title = workflow.title.to_lowercase();
                if whole {
                    title.starts_with(typed.as_str())
                } else {
                    title.contains(typed.as_str())
                }
            })
            .then_some(query)
    }
}

impl WorkflowSkill {
    fn by_title(&self, other: &Self) -> std::cmp::Ordering {
        crate::text_search::cmp_ignore_case(&self.title, &other.title)
            .then_with(|| self.name.cmp(&other.name))
    }

    /// How well it fits, 0 being best.
    fn fits(&self, query: &str) -> Option<u8> {
        let title = self.title.to_lowercase();
        if query.is_empty() || self.name == query {
            Some(0)
        } else if self.name.starts_with(query) || title.starts_with(query) {
            Some(1)
        } else if title.split_whitespace().any(|word| word.starts_with(query)) {
            Some(2)
        } else if self.name.contains(query) || title.contains(query) {
            Some(3)
        } else if query.len() >= 3
            && self
                .does
                .iter()
                .any(|line| crate::text_search::Needle::new(query).found_in(line))
        {
            Some(4)
        } else {
            None
        }
    }
}

/// The name after a leading `/`, and the words after it.
fn named(text: &str) -> Option<(&str, &str)> {
    let tail = text.trim_start().strip_prefix('/')?;
    let end = tail.find(char::is_whitespace).unwrap_or(tail.len());
    let name = &tail[..end];
    valid_name(&name.to_ascii_lowercase()).then(|| (name, tail[end..].trim()))
}

#[cfg(test)]
mod tests;
