//! Federated recall: a helper's question travels to the computers that hold the
//! memories, is searched there, and only a few short, attributed answers come back.
//!
//! This is the federated sharing mode (`docs/groups.md`):
//! memory stays on its owner's computer and nothing is copied into the group. Both
//! sides opt in separately — answering ("let my group's helpers ask my memory") and
//! asking ("ask my group when I chat"), because the asker's question leaves their
//! computer too. Every rule here is pure; the runtime does the reading and sending.
//!
//! Answering uses only the saved details the owner ticked for that group
//! ([`FederatedSettings::details`]). They are picked out before anything is ranked
//! ([`answers_from_ticked`]), so a detail that is not ticked can neither be said nor
//! take the place of one that is.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use serde::{Deserialize, Serialize};

use super::keys::{DeviceId, GroupId};
use super::knowledge::{bm25, keys};
use super::session::shareable_text;
use crate::{Fact, FactId, MemoryCursor, MemorySearch, Timestamp};

/// Longest question a computer will search for another, in characters.
pub const MAX_ASK_CHARS: usize = 500;
/// Most answers one computer returns for one question.
pub const MAX_FEDERATED_ITEMS: usize = 4;
/// Longest single answer, in characters.
pub const MAX_FEDERATED_STATEMENT_CHARS: usize = 600;
/// How many questions one computer may ask another per minute.
pub const ASKS_PER_MINUTE: usize = 20;
/// How many recent questions the owner can review.
pub const MAX_ASK_LOG: usize = 30;
/// Most saved details one group may ask about. Bounds what one question reads.
pub const MAX_ANSWER_DETAILS: usize = 200;

/// One answer from someone else's memory, worded for the group.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FederatedItem {
    pub statement: String,
    /// When the owner's computer learned it.
    pub recorded_at: Timestamp,
}

/// A question to search for, trimmed; `None` when empty or too long to be fair.
pub fn check_ask(question: &str) -> Option<String> {
    let question = question.trim();
    (!question.is_empty() && question.chars().count() <= MAX_ASK_CHARS).then(|| question.to_owned())
}

/// Turns the owner's own recall results into answers for the group: at most
/// [`MAX_FEDERATED_ITEMS`], reworded with the owner's name, each kept short.
pub fn federated_items(
    found: impl IntoIterator<Item = (String, Timestamp)>,
    owner_name: &str,
) -> Vec<FederatedItem> {
    federated_items_filtered(found, owner_name, &FederatedSettings::default())
}

/// Returns whether a candidate statement is allowed under `allowed_topics`.
/// An empty allow-list permits all topics; otherwise at least one trimmed,
/// non-empty topic must match case-insensitively.
pub fn topic_allowed(allowed_topics: &[String], text: &str) -> bool {
    let active: Vec<&str> = allowed_topics
        .iter()
        .map(|topic| topic.trim())
        .filter(|topic| !topic.is_empty())
        .collect();
    if active.is_empty() {
        return true;
    }
    let haystack = text.to_lowercase();
    active
        .iter()
        .any(|topic| haystack.contains(&topic.to_lowercase()))
}

/// Why a saved detail is not said to a group, ticked or not.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HeldBack {
    /// It looks like it holds a password or a key.
    Secret,
    /// An older setting limits answers to some words, and it has none of them.
    Topic,
    /// It was said in a project, and what is said there stays there.
    Project,
}

impl HeldBack {
    /// What the list says under such a detail.
    pub const fn message(self) -> &'static str {
        match self {
            Self::Secret => "Never said: it looks like it holds a password or a key.",
            Self::Topic => "Never said: an older setting limits answers to other subjects.",
            Self::Project => "Never said: it comes from a project, and stays in that project.",
        }
    }
}

/// The words another member would read for a saved detail, or why it is not said.
pub fn wording_for_group(
    statement: &str,
    owner_name: &str,
    settings: &FederatedSettings,
) -> Result<String, HeldBack> {
    if !topic_allowed(&settings.allowed_topics, statement) {
        return Err(HeldBack::Topic);
    }
    if settings.redact_secrets && crate::secrets_scan::contains_secret(statement) {
        return Err(HeldBack::Secret);
    }
    let worded = shareable_text(statement, owner_name);
    if settings.redact_secrets && crate::secrets_scan::contains_secret(&worded) {
        return Err(HeldBack::Secret);
    }
    Ok(shortened(&worded))
}

fn shortened(worded: &str) -> String {
    let mut short: String = worded.chars().take(MAX_FEDERATED_STATEMENT_CHARS).collect();
    if worded.chars().count() > MAX_FEDERATED_STATEMENT_CHARS {
        short.push('…');
    }
    short
}

/// Turns the owner's own recall results into outbound group answers while
/// enforcing topic scoping and secret blocking from `settings`.
pub fn federated_items_filtered(
    found: impl IntoIterator<Item = (String, Timestamp)>,
    owner_name: &str,
    settings: &FederatedSettings,
) -> Vec<FederatedItem> {
    let mut items: Vec<FederatedItem> = Vec::new();
    for (raw_statement, recorded_at) in found {
        let Ok(statement) = wording_for_group(&raw_statement, owner_name, settings) else {
            continue;
        };
        if statement.is_empty() || items.iter().any(|item| item.statement == statement) {
            continue;
        }
        items.push(FederatedItem {
            statement,
            recorded_at,
        });
        if items.len() == MAX_FEDERATED_ITEMS {
            break;
        }
    }
    items
}

/// Whether a saved detail is one Sovra would still tell its own person: not
/// corrected, replaced, stopped or removed, and not starting in the future.
pub fn still_current(fact: &Fact, now: Timestamp) -> bool {
    MemorySearch::default().accepts(fact, now)
}

/// What this computer answers `question` with: the ticked details that are still
/// current and may be said, best match first. Everything else is taken out *before*
/// ranking, whatever the caller read, and a question that matches none of them gets
/// no answer.
pub fn answers_from_ticked(
    question: &str,
    facts: &[Fact],
    owner_name: &str,
    settings: &FederatedSettings,
    now: Timestamp,
) -> Vec<FederatedItem> {
    if !settings.answer {
        return Vec::new();
    }
    let query: BTreeSet<String> = keys(question).collect();
    let ticked: Vec<&Fact> = facts
        .iter()
        .filter(|fact| {
            settings.details.contains(&fact.id)
                && still_current(fact, now)
                && wording_for_group(&fact.content, owner_name, settings).is_ok()
        })
        .collect();
    let words: Vec<Vec<String>> = ticked
        .iter()
        .map(|fact| {
            fact.entities
                .iter()
                .filter(|name| !crate::is_self_label(name))
                .flat_map(|name| keys(name))
                .chain(keys(&fact.content))
                .collect()
        })
        .collect();
    let docs: Vec<&[String]> = words.iter().map(Vec::as_slice).collect();
    let mut ranked: Vec<(&Fact, f32)> = ticked
        .into_iter()
        .zip(bm25(&query, &docs))
        .filter(|(_, score)| *score > 0.0)
        .collect();
    ranked.sort_by(|a, b| {
        b.1.total_cmp(&a.1)
            .then_with(|| b.0.created_at.cmp(&a.0.created_at))
            .then_with(|| a.0.id.cmp(&b.0.id))
    });
    federated_items_filtered(
        ranked
            .into_iter()
            .map(|(fact, _)| (fact.content.clone(), fact.created_at)),
        owner_name,
        settings,
    )
}

/// One saved detail on the "What may Family ask about?" list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AnswerChoice {
    pub id: FactId,
    /// The words the other person would read, never the words as saved.
    pub said: String,
    /// Why it is not said even when ticked.
    pub held_back: Option<HeldBack>,
    /// The person ticked it and then corrected it: these are the new words, and
    /// they have not been ticked.
    pub reworded: bool,
}

impl AnswerChoice {
    /// How `fact` is listed for a group whose choices are `settings`. `in_project`
    /// says that what was said there stays in a project. A password is never shown,
    /// not even on this list.
    pub fn of(
        fact: &Fact,
        owner_name: &str,
        settings: &FederatedSettings,
        in_project: bool,
    ) -> Self {
        let (said, held_back) = match wording_for_group(&fact.content, owner_name, settings) {
            Ok(said) => (said, in_project.then_some(HeldBack::Project)),
            Err(why) => {
                let hidden = crate::secrets_scan::redact_secrets(&fact.content).redacted;
                (shortened(&shareable_text(&hidden, owner_name)), Some(why))
            }
        };
        Self {
            id: fact.id.clone(),
            said,
            held_back,
            reworded: !settings.details.contains(&fact.id)
                && fact
                    .replaces
                    .as_ref()
                    .is_some_and(|earlier| settings.details.contains(earlier)),
        }
    }

    /// The line under the words, when there is something to know first.
    pub const fn note(&self, ticked: bool) -> Option<&'static str> {
        match (self.held_back, self.reworded && !ticked) {
            (Some(why), _) => Some(why.message()),
            (None, true) => Some("You changed this after ticking it. Tick it again to allow it."),
            (None, false) => None,
        }
    }
}

/// Some of the saved details a group could be allowed to ask about, in the order
/// the list shows them: ticked ones first, then the newest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AnswerChoices {
    pub group: GroupId,
    /// What was typed in the list's search box.
    pub search: String,
    pub choices: Vec<AnswerChoice>,
    /// Where **Show more** goes on from; `None` when this is everything.
    pub next: Option<MemoryCursor>,
    /// These follow the ones already on the list instead of replacing them.
    pub further: bool,
    /// The saved details could not be read.
    pub failed: bool,
}

/// What a group could be answered with right now.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct AnswerReady {
    /// Ticked details that are still current and may be said.
    pub details: usize,
    /// Remembering is off on this computer, which also stops answering.
    pub paused: bool,
}

/// The words typed into the list's search box. Every one has to be in a detail, in
/// any order, as the other person would read it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AnswerSearch(Vec<String>);

impl AnswerSearch {
    pub fn new(typed: &str) -> Self {
        Self(
            typed
                .split(|c: char| !c.is_alphanumeric())
                .filter(|word| !word.is_empty())
                .map(str::to_lowercase)
                .collect(),
        )
    }

    /// The longest word the saved words themselves must hold, for the store to look
    /// for; empty when there is none. A word from the owner's own name is no use
    /// there: details are saved about "the user", and the name is put in afterwards.
    pub fn saved_word(&self, owner_name: &str) -> &str {
        let owner = owner_name.to_lowercase();
        self.0
            .iter()
            .filter(|word| !owner.contains(word.as_str()))
            .max_by_key(|word| word.len())
            .map_or("", String::as_str)
    }

    pub fn matches(&self, said: &str) -> bool {
        let said = said.to_lowercase();
        self.0.iter().all(|word| said.contains(word.as_str()))
    }
}

/// One answer as the person who asked sees it: what, from whom, from which computer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GroupAnswer {
    pub statement: String,
    pub from: String,
    pub computer: String,
    pub recorded_at: Timestamp,
}

/// A question someone's helper asked this computer, for the owner to review.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AskRecord {
    pub asked_by: String,
    pub computer: String,
    pub question: String,
    /// How many answers went back (0 when nothing matched).
    pub answered: usize,
    pub at: Timestamp,
}

/// Remembers the latest questions, newest first, up to [`MAX_ASK_LOG`].
pub fn log_ask(log: &mut Vec<AskRecord>, record: AskRecord) {
    log.insert(0, record);
    log.truncate(MAX_ASK_LOG);
}

/// Per-computer limit on how often another computer may ask.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AskLimiter {
    recent: BTreeMap<DeviceId, VecDeque<Timestamp>>,
}

impl AskLimiter {
    /// Whether `from` may ask now; records the question when it may.
    pub fn allow(&mut self, from: DeviceId, now: Timestamp) -> bool {
        self.allow_up_to(from, now, ASKS_PER_MINUTE)
    }

    /// Like [`Self::allow`], with another per-minute limit (work jobs use fewer).
    pub fn allow_up_to(&mut self, from: DeviceId, now: Timestamp, per_minute: usize) -> bool {
        const MINUTE_MS: i64 = 60_000;
        let times = self.recent.entry(from).or_default();
        while times
            .front()
            .is_some_and(|at| now.0.saturating_sub(at.0) >= MINUTE_MS)
        {
            times.pop_front();
        }
        if times.len() >= per_minute {
            return false;
        }
        times.push_back(now);
        true
    }
}

const fn default_true() -> bool {
    true
}

/// This computer's choices for federated recall, kept for each group separately and
/// only on this computer. Answering and asking start off; secret blocking starts on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "independent choices, each saved by its name in every group record"
)]
pub struct FederatedSettings {
    /// Answer other computers' helpers from this computer's memory.
    #[serde(default)]
    pub answer: bool,
    /// Ask the group's computers when this computer's helpers recall.
    #[serde(default)]
    pub ask: bool,
    /// The saved details this group may ask about, by their stable identity. Empty at
    /// the start, and in every record saved before ticks existed: then nothing is
    /// answered. A correction makes a new detail with an identity of its own, which
    /// is not ticked until its new words are.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub details: BTreeSet<FactId>,
    /// The person knows that only ticked details are answered with. False in records
    /// from before, when everything was: Groups then says so once.
    #[serde(default)]
    pub details_explained: bool,
    /// Optional topic allow-list, a further limit on the ticked details. No screen
    /// sets it. When non-empty, only facts matching at least
    /// one topic (case-insensitively) may leave this computer in federated answers.
    #[serde(default)]
    pub allowed_topics: Vec<String>,
    /// Drop any outbound federated answer containing a detected secret or key.
    /// Defaults to `true` for safety, including when loading older saved records.
    #[serde(default = "default_true")]
    pub redact_secrets: bool,
}

impl Default for FederatedSettings {
    fn default() -> Self {
        Self {
            answer: false,
            ask: false,
            details: BTreeSet::new(),
            details_explained: false,
            allowed_topics: Vec::new(),
            redact_secrets: true,
        }
    }
}

/// Why a detail could not be ticked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TickProblem {
    /// It was corrected, stopped or removed meanwhile.
    Changed,
    /// The group already has [`MAX_ANSWER_DETAILS`].
    TooMany,
}

impl TickProblem {
    pub fn message(self) -> String {
        match self {
            Self::Changed => {
                "That detail has changed since it was listed. Look at it again before you tick it."
                    .to_owned()
            }
            Self::TooMany => format!(
                "A group can ask about {MAX_ANSWER_DETAILS} details at most. Untick one you no longer need first."
            ),
        }
    }
}

impl FederatedSettings {
    /// Takes the switches from `wanted`. The ticks stay: a switch pressed on a screen
    /// that has not heard of the latest tick must never undo it.
    pub fn switch(&mut self, wanted: Self) {
        let Self {
            answer,
            ask,
            details: _,
            details_explained: _,
            allowed_topics,
            redact_secrets,
        } = wanted;
        if answer && !self.answer {
            // The row they pressed says what answering uses.
            self.details_explained = true;
        }
        self.answer = answer;
        self.ask = ask;
        self.allowed_topics = allowed_topics;
        self.redact_secrets = redact_secrets;
    }

    /// Lets the group ask about `fact`. `gone` names ticked details that are known to
    /// be no longer current; they make room when the list is full.
    pub fn tick(
        &mut self,
        fact: &Fact,
        gone: &BTreeSet<FactId>,
        now: Timestamp,
    ) -> Result<(), TickProblem> {
        if !still_current(fact, now) {
            return Err(TickProblem::Changed);
        }
        if let Some(earlier) = &fact.replaces {
            self.details.remove(earlier);
        }
        if self.details.len() >= MAX_ANSWER_DETAILS && !self.details.contains(&fact.id) {
            self.details.retain(|id| !gone.contains(id));
            if self.details.len() >= MAX_ANSWER_DETAILS {
                return Err(TickProblem::TooMany);
            }
        }
        self.details.insert(fact.id.clone());
        self.details_explained = true;
        Ok(())
    }

    /// Whether answering was left on from when it used everything Sovra remembers,
    /// and its person has not been told that it now waits for them.
    pub fn waits_for_ticks(&self) -> bool {
        self.answer && !self.details_explained && self.details.is_empty()
    }
}
