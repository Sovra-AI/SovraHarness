//! Local knowledge discovery. Observations of what already happened stay separate
//! from bi-temporal facts, and a mined pattern is a candidate insight, never a
//! fact and never a skill.
//!
//! Discovery is a pure function of the observations and the limits passed in.
//! It does not read a clock, draw random numbers, change model weights, or send
//! anything off the computer. On-screen activity snapshots are not this log.

mod association;
mod flow;
mod groups;
mod rhythm;
mod sequence;
mod suggest;
mod unusual;

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

#[cfg(test)]
mod tests;

pub use suggest::{
    HelperProposal, SuggestionEffects, TeachingLabel, TeachingMark, TryFirst, insert_confirmed,
    skill_from_confirmed, teaching_sentence, try_first_sentence,
};

/// Shown when discovery has no applicable pattern.
pub const NOTHING_FOUND: &str = "Nothing has been found yet.";

/// Shown while a look is still running.
pub const LOOKING: &str = "Looking through what has already happened.";

/// Shown when the look could not be started. Nothing was sent anywhere.
pub const COULD_NOT_LOOK: &str =
    "Sovra could not look for patterns just now. Nothing was sent off this computer.";

const MAX_ACTIVITY_BYTES: usize = 64;
const MAX_OBSERVATIONS: usize = 4096;
const MAX_PATTERNS: usize = 32;

/// How often a pattern must occur before it is reported.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Floor {
    pub ratio: Ratio,
    /// At least this many supporting runs, even when the ratio would pass sooner.
    pub min_count: u64,
}

impl Floor {
    #[must_use]
    pub fn new(ratio: Ratio, min_count: u64) -> Self {
        Self { ratio, min_count }
    }
}

/// A reduced non-negative fraction.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Ratio {
    pub numerator: u64,
    pub denominator: u64,
}

impl Ratio {
    #[must_use]
    pub fn new(numerator: u64, denominator: u64) -> Self {
        Self::try_new(u128::from(numerator), u128::from(denominator)).unwrap_or(Self {
            numerator: 0,
            denominator: 1,
        })
    }

    fn try_new(numerator: u128, denominator: u128) -> Option<Self> {
        if denominator == 0 {
            return None;
        }
        let divisor = gcd(numerator, denominator);
        let numerator = u64::try_from(numerator / divisor).ok()?;
        let denominator = u64::try_from(denominator / divisor).ok()?;
        Some(Self {
            numerator,
            denominator,
        })
    }

    #[must_use]
    pub fn label(self) -> String {
        format!("{}/{}", self.numerator, self.denominator)
    }
}

pub(crate) fn meets(count: u64, total: u64, floor: Floor) -> bool {
    total > 0
        && count >= floor.min_count
        && u128::from(count) * u128::from(floor.ratio.denominator)
            >= u128::from(floor.ratio.numerator) * u128::from(total)
}

pub(crate) fn ratio_at_least(count: u64, total: u64, ratio: Ratio) -> bool {
    total > 0
        && u128::from(count) * u128::from(ratio.denominator)
            >= u128::from(ratio.numerator) * u128::from(total)
}

fn gcd(mut left: u128, mut right: u128) -> u128 {
    while right != 0 {
        let next = left % right;
        left = right;
        right = next;
    }
    left.max(1)
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum MiningError {
    #[error("That activity cannot be stored.")]
    Activity,
    #[error("Private reasoning is not stored.")]
    PrivateReasoning,
    #[error("Activity snapshots are not the mining history.")]
    SnapshotsAreNotHistory,
    #[error("A plugin cannot widen its consent or read another plugin's observations.")]
    Refused,
    #[error("A discovered pattern is not a saved fact.")]
    NotAFact,
    #[error(
        "A discovered pattern is not a skill. It stays a candidate until you approve a skill yourself."
    )]
    NotASkill,
    #[error("{0}")]
    Invalid(String),
}

/// Which kind of plugin an observation came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PluginKind {
    Instruction,
    Code,
    Workspace,
}

/// Who did the activity. Chain-of-thought is not a kind of actor.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ActorKind {
    Agent,
    Plugin(PluginKind),
}

/// Whether mining may use an observation. Excluded observations are stored and ignored.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ConsentScope {
    Local,
    Excluded,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceRef {
    pub id: String,
    pub revision: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct TokenUse {
    pub input: u64,
    pub output: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Outcome {
    Success,
    Failure,
    Unknown,
    Verified,
}

/// A single thing that already happened. There is no field for private reasoning.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Observation {
    pub id: String,
    pub run_id: String,
    pub at_ms: u64,
    pub activity: String,
    pub actor: ActorKind,
    /// Set when a plugin did it. Other plugins cannot read this observation.
    pub plugin_id: Option<String>,
    pub model_id: Option<String>,
    pub tool_id: Option<String>,
    pub duration_ms: Option<u64>,
    pub token_usage: Option<TokenUse>,
    pub outcome: Outcome,
    pub consent: ConsentScope,
    pub source_refs: Vec<SourceRef>,
    sources_withdrawn: bool,
    sources_superseded: bool,
}

/// What the recorder may pass in. `reasoning`, when present, is refused and not stored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ObservationDraft {
    pub id: String,
    pub run_id: String,
    pub at_ms: u64,
    pub activity: String,
    pub actor: ActorKind,
    pub plugin_id: Option<String>,
    pub model_id: Option<String>,
    pub tool_id: Option<String>,
    pub duration_ms: Option<u64>,
    pub token_usage: Option<TokenUse>,
    pub outcome: Outcome,
    pub consent: ConsentScope,
    pub source_refs: Vec<SourceRef>,
    pub reasoning: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Algorithm {
    Apriori,
    PrefixSpan,
    Group,
    Unusual,
    Rhythm,
    Flow,
}

impl Algorithm {
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::Apriori => "apriori",
            Self::PrefixSpan => "prefixspan",
            Self::Group => "group",
            Self::Unusual => "unusual",
            Self::Rhythm => "rhythm",
            Self::Flow => "flow",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum InsightStatus {
    Candidate,
    Expired,
    Invalid,
    Withdrawn,
}

impl InsightStatus {
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::Candidate => "candidate",
            Self::Expired => "expired",
            Self::Invalid => "invalid",
            Self::Withdrawn => "withdrawn",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum PatternBody {
    Association {
        antecedent: Vec<String>,
        consequent: String,
        support: Ratio,
        confidence: Ratio,
        lift: Ratio,
    },
    Sequence {
        steps: Vec<String>,
        support: Ratio,
    },
    /// Activities that keep showing up in the same runs.
    Group {
        members: Vec<String>,
        similarity: Ratio,
    },
    /// An activity whose failures stand apart from the rest.
    Unusual {
        activity: String,
        contrast: Ratio,
    },
    /// An activity that keeps happening.
    Recurs {
        activity: String,
        measure: Ratio,
    },
    /// An activity whose outcome changed.
    Changed {
        activity: String,
        measure: Ratio,
    },
    /// An activity that has gone quiet beside newer work.
    OutOfDate {
        activity: String,
        measure: Ratio,
    },
    /// Ordered steps, who did them, and which step sits in the middle.
    Flow {
        steps: Vec<String>,
        actors: Vec<String>,
        connections: Vec<(String, String)>,
        middle: Option<String>,
        middle_links: u64,
        support: Ratio,
    },
}

/// A discovered pattern. It is not a memory fact and it is not a skill.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MinedInsight {
    pub id: String,
    pub body: PatternBody,
    pub algorithm: Algorithm,
    pub observation_ids: Vec<String>,
    pub status: InsightStatus,
    pub expires_at: Option<u64>,
}

impl MinedInsight {
    #[must_use]
    pub fn is_applicable(&self, now_ms: u64) -> bool {
        self.status == InsightStatus::Candidate && self.expires_at.is_none_or(|at| now_ms < at)
    }
}

/// A plugin's question. Identity comes from the host, not from this request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostQuery {
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub include_excluded: bool,
    #[serde(default)]
    pub other_plugin: Option<String>,
    #[serde(default)]
    pub experience: Option<String>,
}

/// Measures and status only. No observation bodies, sources, or secrets.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostAnswer {
    pub patterns: Vec<PatternMeasure>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub experience: Option<ExperienceMeasure>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PatternMeasure {
    pub description: String,
    pub support: String,
    pub confidence: Option<String>,
    pub lift: Option<String>,
    pub status: String,
    pub algorithm: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExperienceMeasure {
    pub activity: String,
    pub succeeded: u64,
    pub failed: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiscoveryReport {
    pub message: String,
    pub starts_training: bool,
    pub leaves_computer: bool,
    pub insight_count: usize,
    /// A helper name offered for the person to add. Absent until they confirm.
    pub offer: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct StepNote {
    id: String,
    activity: String,
    at_ms: u64,
    outcome: Outcome,
    actor: String,
    sources: Vec<String>,
}

struct Basket {
    run_id: String,
    run_end: u64,
    items: BTreeSet<String>,
    ordered: Vec<String>,
    observation_ids: Vec<String>,
    flow: Vec<(String, String)>,
    notes: Vec<StepNote>,
}

/// Observations and the candidate insights mined from them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MiningLog {
    observations: Vec<Observation>,
    insights: Vec<MinedInsight>,
    /// Discover never writes facts. The count stays zero.
    facts_written: u64,
    /// The latest unconfirmed helper, if one was offered. Confirming is separate.
    pending: Option<HelperProposal>,
}

impl MiningLog {
    #[must_use]
    pub fn observations(&self) -> &[Observation] {
        &self.observations
    }

    #[must_use]
    pub fn insights(&self) -> &[MinedInsight] {
        &self.insights
    }

    #[must_use]
    pub fn facts_written(&self) -> u64 {
        self.facts_written
    }

    pub fn record(&mut self, draft: ObservationDraft) -> Result<String, MiningError> {
        if draft
            .reasoning
            .as_ref()
            .is_some_and(|text| !text.is_empty())
        {
            return Err(MiningError::PrivateReasoning);
        }
        let activity = activity_label(&draft.activity)?;
        if draft.id.trim().is_empty()
            || draft.id.len() > 128
            || draft.run_id.trim().is_empty()
            || draft.run_id.len() > 128
            || self.observations.iter().any(|known| known.id == draft.id)
        {
            return Err(MiningError::Invalid(
                "An observation needs its own identity and a run.".into(),
            ));
        }
        if let Some(plugin_id) = &draft.plugin_id
            && !crate::plugins::valid_plugin_id(plugin_id)
        {
            return Err(MiningError::Invalid(
                "That plugin identity cannot be stored.".into(),
            ));
        }
        if matches!(draft.actor, ActorKind::Plugin(_)) && draft.plugin_id.is_none() {
            return Err(MiningError::Invalid(
                "A plugin observation names its plugin.".into(),
            ));
        }
        for source in &draft.source_refs {
            if source.id.trim().is_empty() || source.id.len() > 128 {
                return Err(MiningError::Invalid(
                    "A source reference needs an identity.".into(),
                ));
            }
        }
        if self.observations.len() >= MAX_OBSERVATIONS {
            return Err(MiningError::Invalid(
                "The pattern history is full. Nothing new was stored.".into(),
            ));
        }
        let id = draft.id.clone();
        self.observations.push(Observation {
            id: draft.id,
            run_id: draft.run_id,
            at_ms: draft.at_ms,
            activity,
            actor: draft.actor,
            plugin_id: draft.plugin_id,
            model_id: bounded_optional(draft.model_id),
            tool_id: bounded_optional(draft.tool_id),
            duration_ms: draft.duration_ms,
            token_usage: draft.token_usage,
            outcome: draft.outcome,
            consent: draft.consent,
            source_refs: draft.source_refs,
            sources_withdrawn: false,
            sources_superseded: false,
        });
        Ok(id)
    }

    /// Replaces candidate insights with a fresh local discovery. Invalid,
    /// withdrawn and expired insights stay, so a later discovery does not make
    /// them applicable again.
    pub fn discover(&mut self, now_ms: u64, floor: Floor, expires_at: Option<u64>) {
        self.expire(now_ms);
        let baskets = baskets(&self.observations, None);
        let mut fresh = insights_from(&baskets, floor, expires_at);
        let kept: Vec<MinedInsight> = self
            .insights
            .iter()
            .filter(|insight| insight.status != InsightStatus::Candidate)
            .cloned()
            .collect();
        fresh.retain(|insight| {
            !kept
                .iter()
                .any(|old| old.id == insight.id && old.status != InsightStatus::Candidate)
        });
        self.insights = kept;
        self.insights.extend(fresh);
    }

    pub fn expire(&mut self, now_ms: u64) {
        for insight in &mut self.insights {
            if insight.status == InsightStatus::Candidate
                && insight.expires_at.is_some_and(|at| now_ms >= at)
            {
                insight.status = InsightStatus::Expired;
            }
        }
    }

    pub fn withdraw_source(&mut self, source_id: &str) {
        let mut cited = BTreeSet::new();
        for observation in &mut self.observations {
            if observation
                .source_refs
                .iter()
                .any(|source| source.id == source_id)
            {
                observation.sources_withdrawn = true;
                cited.insert(observation.id.clone());
            }
        }
        mark_cited(&mut self.insights, &cited, InsightStatus::Invalid);
    }

    pub fn supersede_source(&mut self, source_id: &str, revision: u64) {
        let mut cited = BTreeSet::new();
        for observation in &mut self.observations {
            if observation
                .source_refs
                .iter()
                .any(|source| source.id == source_id && source.revision < revision)
            {
                observation.sources_superseded = true;
                cited.insert(observation.id.clone());
            }
        }
        mark_cited(&mut self.insights, &cited, InsightStatus::Invalid);
    }

    pub fn withdraw_consent(&mut self, observation_id: &str) {
        if let Some(observation) = self
            .observations
            .iter_mut()
            .find(|observation| observation.id == observation_id)
        {
            observation.consent = ConsentScope::Excluded;
        }
        let cited = BTreeSet::from([observation_id.to_owned()]);
        mark_cited(&mut self.insights, &cited, InsightStatus::Withdrawn);
    }

    #[must_use]
    pub fn applicable(&mut self, now_ms: u64) -> Vec<MinedInsight> {
        self.expire(now_ms);
        self.insights
            .iter()
            .filter(|insight| insight.is_applicable(now_ms))
            .cloned()
            .collect()
    }

    /// The Skills action, the Knowledge place, and `/find-patterns` all call this.
    /// Training is not started and nothing leaves the computer.
    pub fn present(&mut self, now_ms: u64, query: &str) -> DiscoveryReport {
        let helpers: Vec<String> = crate::skills::builtin_skills()
            .into_iter()
            .map(|skill| skill.name)
            .collect();
        self.present_with(now_ms, query, &helpers)
    }

    /// Same report as [`Self::present`], with the helper names to rank.
    pub fn present_with(
        &mut self,
        now_ms: u64,
        query: &str,
        helpers: &[String],
    ) -> DiscoveryReport {
        let floor = Floor::new(Ratio::new(1, 5), 2);
        self.discover(now_ms, floor, None);
        let applicable = self.applicable(now_ms);
        let matched = diversify(
            applicable
                .iter()
                .filter(|insight| query_matches(insight, query))
                .collect(),
        );
        self.pending = propose_from(&matched);
        let mut lines: Vec<String> = matched.iter().map(|insight| describe(insight)).collect();
        let offer = self.pending.as_ref().map(|proposal| proposal.name.clone());
        if query.trim().is_empty() {
            if let Some(proposal) = &self.pending {
                lines.push(offer_sentence(proposal));
            }
            if let Some(choice) = suggest::try_first(&self.observations, helpers) {
                lines.push(try_first_sentence(&choice));
            }
            for label in suggest::teaching_labels(&self.observations) {
                lines.push(teaching_sentence(&label));
            }
        }
        let message = if lines.is_empty() {
            NOTHING_FOUND.to_owned()
        } else {
            lines.join("\n")
        };
        DiscoveryReport {
            message,
            starts_training: false,
            leaves_computer: false,
            insight_count: matched.len(),
            offer,
        }
    }

    /// The explicit confirm. This is the only way a proposal becomes confirmed.
    /// It still does not write a fact. The catalogue insert is [`insert_confirmed`].
    pub fn confirm_named(&mut self, name: &str) -> Result<HelperProposal, MiningError> {
        let Some(pending) = self.pending.clone() else {
            return Err(MiningError::NotASkill);
        };
        if pending.name != name {
            return Err(MiningError::NotASkill);
        }
        let mut confirmed = pending;
        confirmed.confirmed = true;
        self.pending = Some(confirmed.clone());
        Ok(confirmed)
    }

    #[must_use]
    pub fn recommendation(&self, helpers: &[String]) -> Option<TryFirst> {
        suggest::try_first(&self.observations, helpers)
    }

    #[must_use]
    pub fn teaching(&self) -> Vec<TeachingLabel> {
        suggest::teaching_labels(&self.observations)
    }

    /// Recommendation or teaching labels only. Neither starts training.
    #[must_use]
    pub fn suggestion_effects(&self) -> SuggestionEffects {
        SuggestionEffects::LOCAL
    }

    /// Bounded answer for the plugin that is actually calling. The host supplies
    /// `plugin_id`; the request cannot name a wider consent or another plugin.
    pub fn answer(
        &mut self,
        plugin_id: &str,
        query: &HostQuery,
        now_ms: u64,
    ) -> Result<HostAnswer, MiningError> {
        if query.include_excluded
            || query
                .other_plugin
                .as_ref()
                .is_some_and(|id| id != plugin_id)
        {
            return Err(MiningError::Refused);
        }
        if query.text.len() > 200
            || query
                .experience
                .as_ref()
                .is_some_and(|activity| activity.len() > MAX_ACTIVITY_BYTES)
        {
            return Err(MiningError::Refused);
        }
        self.expire(now_ms);
        let baskets = baskets(&self.observations, Some(plugin_id));
        let floor = Floor::new(Ratio::new(1, 5), 2);
        let fresh = insights_from(&baskets, floor, None);
        let matched = diversify(
            fresh
                .iter()
                .filter(|insight| query_matches(insight, &query.text))
                .collect(),
        );
        let mut patterns = Vec::new();
        for insight in matched {
            if self
                .insights
                .iter()
                .any(|stored| stored.id == insight.id && stored.status != InsightStatus::Candidate)
            {
                continue;
            }
            patterns.push(measure(insight));
        }
        let experience = query
            .experience
            .as_ref()
            .map(|activity| experience_of(&self.observations, plugin_id, activity));
        Ok(HostAnswer {
            patterns,
            experience,
        })
    }
}

fn diversify(mut insights: Vec<&MinedInsight>) -> Vec<&MinedInsight> {
    insights.sort_by(|left, right| {
        strength(right)
            .cmp(&strength(left))
            .then(left.id.cmp(&right.id))
    });
    let mut buckets: BTreeMap<u8, Vec<&MinedInsight>> = BTreeMap::new();
    for insight in insights {
        buckets.entry(kind_key(insight)).or_default().push(insight);
    }
    let mut chosen = Vec::new();
    for key in 0..8 {
        if let Some(bucket) = buckets.get(&key) {
            chosen.extend(bucket.iter().take(3).copied());
        }
    }
    chosen.truncate(MAX_PATTERNS);
    chosen
}

fn kind_key(insight: &MinedInsight) -> u8 {
    match insight.body {
        PatternBody::Association { .. } => 0,
        PatternBody::Sequence { .. } => 1,
        PatternBody::Group { .. } => 2,
        PatternBody::Unusual { .. } => 3,
        PatternBody::Recurs { .. } => 4,
        PatternBody::Changed { .. } => 5,
        PatternBody::OutOfDate { .. } => 6,
        PatternBody::Flow { .. } => 7,
    }
}

fn strength(insight: &MinedInsight) -> u128 {
    let ratio = match &insight.body {
        PatternBody::Association { support, .. }
        | PatternBody::Sequence { support, .. }
        | PatternBody::Flow { support, .. } => *support,
        PatternBody::Group { similarity, .. } => *similarity,
        PatternBody::Unusual { contrast, .. } => *contrast,
        PatternBody::Recurs { measure, .. }
        | PatternBody::Changed { measure, .. }
        | PatternBody::OutOfDate { measure, .. } => *measure,
    };
    let extra = match &insight.body {
        PatternBody::Sequence { steps, .. } | PatternBody::Flow { steps, .. } => {
            u128::from(u64::try_from(steps.len()).unwrap_or(0))
        }
        _ => 0,
    };
    u128::from(ratio.numerator) * 1_000_000 / u128::from(ratio.denominator.max(1)) + extra
}

fn mark_cited(insights: &mut [MinedInsight], cited: &BTreeSet<String>, status: InsightStatus) {
    for insight in insights {
        if insight.status == InsightStatus::Candidate
            && insight.observation_ids.iter().any(|id| cited.contains(id))
        {
            insight.status = status;
        }
    }
}

fn bounded_optional(value: Option<String>) -> Option<String> {
    value.and_then(|text| {
        let trimmed = text.trim();
        if trimmed.is_empty() || trimmed.len() > 128 {
            None
        } else {
            Some(trimmed.to_owned())
        }
    })
}

fn activity_label(raw: &str) -> Result<String, MiningError> {
    let text = raw.trim();
    if text.is_empty()
        || text.len() > MAX_ACTIVITY_BYTES
        || !text.bytes().all(|byte| {
            byte.is_ascii_lowercase() || byte.is_ascii_digit() || b"-_.:".contains(&byte)
        })
    {
        return Err(MiningError::Activity);
    }
    Ok(text.to_owned())
}

/// An activity name the log can store. Anything else becomes `fallback`.
#[must_use]
pub fn bounded_activity(raw: &str, fallback: &str) -> String {
    activity_label(raw)
        .unwrap_or_else(|_| activity_label(fallback).unwrap_or_else(|_| "activity".to_owned()))
}

/// Refuses a UI activity snapshot. Those snapshots are a bounded display, not history.
pub fn import_activity_snapshot(_snapshot: &str) -> Result<(), MiningError> {
    Err(MiningError::SnapshotsAreNotHistory)
}

/// A mined insight cannot be saved as a memory fact.
pub fn store_as_fact(_insight: &MinedInsight) -> Result<(), MiningError> {
    Err(MiningError::NotAFact)
}

/// A mined insight is not registered as a skill.
pub fn approve_as_skill(_insight: &MinedInsight) -> Result<(), MiningError> {
    Err(MiningError::NotASkill)
}

/// The consent a plugin is allowed, intersected with what it asked for.
/// Asking for excluded observations, or for another plugin, is refused.
pub fn clamp_plugin_consent(
    granted_plugin: &str,
    requested: &HostQuery,
) -> Result<(), MiningError> {
    if requested.include_excluded
        || requested
            .other_plugin
            .as_ref()
            .is_some_and(|id| id != granted_plugin)
    {
        Err(MiningError::Refused)
    } else {
        Ok(())
    }
}

fn usable(observation: &Observation) -> bool {
    observation.consent == ConsentScope::Local
        && !observation.sources_withdrawn
        && !observation.sources_superseded
}

fn baskets(observations: &[Observation], plugin_id: Option<&str>) -> Vec<Basket> {
    let mut grouped: BTreeMap<String, Vec<&Observation>> = BTreeMap::new();
    for observation in observations {
        if !usable(observation) {
            continue;
        }
        if plugin_id.is_some() && observation.plugin_id.as_deref() != plugin_id {
            continue;
        }
        grouped
            .entry(observation.run_id.clone())
            .or_default()
            .push(observation);
    }
    let mut baskets = Vec::new();
    for (_run, mut rows) in grouped {
        rows.sort_by(|left, right| {
            (left.at_ms, left.id.as_str()).cmp(&(right.at_ms, right.id.as_str()))
        });
        let notes: Vec<StepNote> = rows
            .iter()
            .map(|row| StepNote {
                id: row.id.clone(),
                activity: row.activity.clone(),
                at_ms: row.at_ms,
                outcome: row.outcome,
                actor: who(row.actor).to_owned(),
                sources: row
                    .source_refs
                    .iter()
                    .map(|source| source.id.clone())
                    .collect(),
            })
            .collect();
        let run_end = notes.iter().map(|note| note.at_ms).max().unwrap_or(0);
        baskets.push(Basket {
            run_id: rows
                .first()
                .map(|row| row.run_id.clone())
                .unwrap_or_default(),
            run_end,
            items: notes.iter().map(|note| note.activity.clone()).collect(),
            ordered: notes.iter().map(|note| note.activity.clone()).collect(),
            observation_ids: notes.iter().map(|note| note.id.clone()).collect(),
            flow: notes
                .iter()
                .map(|note| (note.activity.clone(), note.actor.clone()))
                .collect(),
            notes,
        });
    }
    baskets
}

fn insights_from(baskets: &[Basket], floor: Floor, expires_at: Option<u64>) -> Vec<MinedInsight> {
    let transactions: Vec<BTreeSet<String>> =
        baskets.iter().map(|basket| basket.items.clone()).collect();
    let sequences: Vec<Vec<String>> = baskets
        .iter()
        .map(|basket| basket.ordered.clone())
        .collect();
    let mut insights = Vec::new();
    for rule in association::mine(&transactions, floor) {
        let mut cited = BTreeSet::new();
        for basket in baskets {
            if rule
                .antecedent
                .iter()
                .chain(std::iter::once(&rule.consequent))
                .all(|item| basket.items.contains(item))
            {
                cited.extend(basket.observation_ids.iter().cloned());
            }
        }
        let id = format!("apriori:{}=>{}", rule.antecedent.join("+"), rule.consequent);
        insights.push(MinedInsight {
            id,
            body: PatternBody::Association {
                antecedent: rule.antecedent,
                consequent: rule.consequent,
                support: rule.support,
                confidence: rule.confidence,
                lift: rule.lift,
            },
            algorithm: Algorithm::Apriori,
            observation_ids: cited.into_iter().collect(),
            status: InsightStatus::Candidate,
            expires_at,
        });
    }
    for pattern in sequence::mine(&sequences, floor) {
        let mut cited = BTreeSet::new();
        for basket in baskets {
            if contains_subsequence(&basket.ordered, &pattern.steps) {
                cited.extend(basket.observation_ids.iter().cloned());
            }
        }
        insights.push(MinedInsight {
            id: format!("prefixspan:{}", pattern.steps.join(">")),
            body: PatternBody::Sequence {
                steps: pattern.steps,
                support: pattern.support,
            },
            algorithm: Algorithm::PrefixSpan,
            observation_ids: cited.into_iter().collect(),
            status: InsightStatus::Candidate,
            expires_at,
        });
    }
    for group in groups::mine(&transactions, floor) {
        let cited = cited_members(baskets, &group.members);
        insights.push(MinedInsight {
            id: format!("group:{}", group.members.join("+")),
            body: PatternBody::Group {
                members: group.members,
                similarity: group.similarity,
            },
            algorithm: Algorithm::Group,
            observation_ids: cited,
            status: InsightStatus::Candidate,
            expires_at,
        });
    }
    let outcome_rows: Vec<(String, Outcome)> = baskets
        .iter()
        .flat_map(|basket| {
            basket
                .notes
                .iter()
                .map(|note| (note.activity.clone(), note.outcome))
        })
        .collect();
    for unusual in unusual::mine(&outcome_rows, floor) {
        insights.push(MinedInsight {
            id: format!("unusual:{}", unusual.activity),
            body: PatternBody::Unusual {
                activity: unusual.activity.clone(),
                contrast: unusual.contrast,
            },
            algorithm: Algorithm::Unusual,
            observation_ids: cited_activity(baskets, &unusual.activity),
            status: InsightStatus::Candidate,
            expires_at,
        });
    }
    let stamps = rhythm_stamps(baskets);
    for rhythm in rhythm::mine(&stamps, floor) {
        let (id, body, cited_activity_name) = match rhythm {
            rhythm::RhythmFound::Recurs { activity, measure } => (
                format!("recurs:{activity}"),
                PatternBody::Recurs {
                    activity: activity.clone(),
                    measure,
                },
                activity,
            ),
            rhythm::RhythmFound::Changed { activity, measure } => (
                format!("changed:{activity}"),
                PatternBody::Changed {
                    activity: activity.clone(),
                    measure,
                },
                activity,
            ),
            rhythm::RhythmFound::OutOfDate { activity, measure } => (
                format!("stale:{activity}"),
                PatternBody::OutOfDate {
                    activity: activity.clone(),
                    measure,
                },
                activity,
            ),
        };
        insights.push(MinedInsight {
            id,
            body,
            algorithm: Algorithm::Rhythm,
            observation_ids: cited_activity(baskets, &cited_activity_name),
            status: InsightStatus::Candidate,
            expires_at,
        });
    }
    let runs: Vec<Vec<(String, String)>> =
        baskets.iter().map(|basket| basket.flow.clone()).collect();
    for flow in flow::mine(&runs, floor) {
        let cited = cited_steps(baskets, &flow.steps);
        insights.push(MinedInsight {
            id: format!("flow:{}", flow.steps.join(">")),
            body: PatternBody::Flow {
                steps: flow.steps,
                actors: flow.actors,
                connections: flow.connections,
                middle: flow.middle,
                middle_links: flow.middle_links,
                support: flow.support,
            },
            algorithm: Algorithm::Flow,
            observation_ids: cited,
            status: InsightStatus::Candidate,
            expires_at,
        });
    }
    insights.sort_by(|left, right| left.id.cmp(&right.id));
    insights
}

fn rhythm_stamps(baskets: &[Basket]) -> Vec<rhythm::Stamp> {
    let mut stamps = Vec::new();
    for basket in baskets {
        for note in &basket.notes {
            stamps.push(rhythm::Stamp {
                activity: note.activity.clone(),
                at_ms: note.at_ms,
                outcome: note.outcome,
                run_end: basket.run_end,
                run_id: basket.run_id.clone(),
            });
        }
    }
    stamps
}

fn cited_activity(baskets: &[Basket], activity: &str) -> Vec<String> {
    let mut cited = BTreeSet::new();
    for basket in baskets {
        for note in &basket.notes {
            if note.activity == activity {
                cited.insert(note.id.clone());
            }
        }
    }
    cited.into_iter().collect()
}

fn cited_members(baskets: &[Basket], members: &[String]) -> Vec<String> {
    let mut cited = BTreeSet::new();
    for basket in baskets {
        let present = members
            .iter()
            .filter(|member| basket.items.contains(*member))
            .count();
        if present < 2 {
            continue;
        }
        for note in &basket.notes {
            if members.iter().any(|member| member == &note.activity) {
                cited.insert(note.id.clone());
            }
        }
    }
    cited.into_iter().collect()
}

fn cited_steps(baskets: &[Basket], steps: &[String]) -> Vec<String> {
    let mut cited = BTreeSet::new();
    for basket in baskets {
        if contains_subsequence(&basket.ordered, steps) {
            cited.extend(basket.observation_ids.iter().cloned());
        }
    }
    cited.into_iter().collect()
}

fn who(actor: ActorKind) -> &'static str {
    match actor {
        ActorKind::Agent => "you",
        ActorKind::Plugin(PluginKind::Instruction) => "an instruction",
        ActorKind::Plugin(PluginKind::Code) => "a tool",
        ActorKind::Plugin(PluginKind::Workspace) => "a workspace tool",
    }
}

fn propose_from(insights: &[&MinedInsight]) -> Option<HelperProposal> {
    let mut best: Option<&MinedInsight> = None;
    for insight in insights {
        let steps = match &insight.body {
            PatternBody::Flow { steps, .. } | PatternBody::Sequence { steps, .. }
                if steps.len() >= 2 =>
            {
                Some(steps)
            }
            _ => None,
        };
        if steps.is_none() {
            continue;
        }
        let replace = match best {
            None => true,
            Some(current) => match (&insight.body, &current.body) {
                (PatternBody::Flow { .. }, PatternBody::Sequence { .. }) => true,
                (PatternBody::Sequence { .. }, PatternBody::Flow { .. }) => false,
                _ => strength(insight) > strength(current),
            },
        };
        if replace {
            best = Some(insight);
        }
    }
    let insight = best?;
    let steps = match &insight.body {
        PatternBody::Flow { steps, .. } | PatternBody::Sequence { steps, .. } => steps.clone(),
        _ => return None,
    };
    suggest::proposal_from_steps(&steps, insight.observation_ids.clone())
}

fn contains_subsequence(sequence: &[String], pattern: &[String]) -> bool {
    let mut pattern = pattern.iter();
    let mut next = pattern.next();
    for step in sequence {
        if next.is_some_and(|wanted| wanted == step) {
            next = pattern.next();
        }
    }
    next.is_none()
}

fn query_matches(insight: &MinedInsight, query: &str) -> bool {
    let query = query.trim().to_ascii_lowercase();
    if query.is_empty() {
        return true;
    }
    // Everyday wording may include words that are not activity names. A pattern
    // matches when one of the longer words is one of its steps.
    let words: Vec<&str> = query
        .split(|ch: char| !ch.is_ascii_alphanumeric())
        .filter(|word| word.len() >= 3)
        .collect();
    if words.is_empty() {
        return true;
    }
    let haystack = match &insight.body {
        PatternBody::Association {
            antecedent,
            consequent,
            ..
        } => format!("{} {}", antecedent.join(" "), consequent),
        PatternBody::Sequence { steps, .. } | PatternBody::Flow { steps, .. } => steps.join(" "),
        PatternBody::Group { members, .. } => members.join(" "),
        PatternBody::Unusual { activity, .. }
        | PatternBody::Recurs { activity, .. }
        | PatternBody::Changed { activity, .. }
        | PatternBody::OutOfDate { activity, .. } => activity.clone(),
    };
    words.iter().any(|word| {
        haystack
            .split(|ch: char| !ch.is_ascii_alphanumeric())
            .any(|part| part == *word)
    })
}

/// An activity in words a person knows. What Sovra records by itself has a name
/// of its own in the log; a helper or a tool keeps the one it has.
pub(crate) fn plain(activity: &str) -> String {
    match activity {
        "agent-turn" => "chatting with Sovra".to_owned(),
        "saved-work" => "saving your work".to_owned(),
        "query-mining" => "a plugin looking at what happened".to_owned(),
        other => other.replace(['-', '_'], " "),
    }
}

fn plain_steps(steps: &[String], between: &str) -> String {
    steps
        .iter()
        .map(|step| plain(step))
        .collect::<Vec<_>>()
        .join(between)
}

/// How often something was so, as a person would say it.
fn share(ratio: Ratio) -> String {
    if ratio.numerator >= ratio.denominator {
        return "every time".to_owned();
    }
    let tenths = (u128::from(ratio.numerator) * 10 + u128::from(ratio.denominator) / 2)
        / u128::from(ratio.denominator.max(1));
    // Less than every time, and more than never, whatever rounding says.
    format!("about {} times out of 10", tenths.clamp(1, 9))
}

/// One pattern as a sentence. The exact figures are for plugins ([`measure`]);
/// a person reads what was seen and how often.
fn describe(insight: &MinedInsight) -> String {
    let sentence = match &insight.body {
        PatternBody::Association {
            antecedent,
            consequent,
            confidence,
            ..
        } => format!(
            "{} often shows up with {}, {}.",
            plain_steps(antecedent, " and "),
            plain(consequent),
            share(*confidence)
        ),
        PatternBody::Sequence { steps, support } => format!(
            "These steps often follow each other: {}. That was so {}.",
            plain_steps(steps, ", then "),
            share(*support)
        ),
        PatternBody::Group { members, .. } => format!(
            "These activities often happen together: {}.",
            plain_steps(members, " and ")
        ),
        PatternBody::Unusual { activity, .. } => format!(
            "{} stands out from the rest because it fails more often.",
            plain(activity)
        ),
        PatternBody::Recurs { activity, measure } => {
            format!("{} keeps happening, {}.", plain(activity), share(*measure))
        }
        PatternBody::Changed { activity, .. } => format!(
            "{} has changed: it used to go one way and later another.",
            plain(activity)
        ),
        PatternBody::OutOfDate { activity, .. } => {
            format!("{} looks out of date beside newer work.", plain(activity))
        }
        PatternBody::Flow {
            steps,
            actors,
            middle,
            support,
            ..
        } => {
            let people = if actors.iter().all(|actor| actor == "you") {
                "You did each step.".to_owned()
            } else {
                steps
                    .iter()
                    .zip(actors)
                    .map(|(step, actor)| sentence_case(format!("{actor} did {}.", plain(step))))
                    .collect::<Vec<_>>()
                    .join(" ")
            };
            let centre = middle.as_ref().map_or(String::new(), |name| {
                format!(
                    " {} sits in the middle, beside more of the steps than any other.",
                    sentence_case(plain(name))
                )
            });
            format!(
                "The usual flow is {}. {people}{centre} That was so {}.",
                plain_steps(steps, ", then "),
                share(*support)
            )
        }
    };
    sentence_case(sentence)
}

fn sentence_case(text: String) -> String {
    let mut letters = text.chars();
    match letters.next() {
        Some(first) if first.is_lowercase() => first.to_uppercase().chain(letters).collect(),
        _ => text,
    }
}

/// How the line that offers a helper starts, so that a place which shows only
/// the offer can find it in the whole answer.
const OFFER_START: &str = "A helper is ready for you to add: ";

fn offer_sentence(proposal: &HelperProposal) -> String {
    format!(
        "{OFFER_START}{}. {} It is not added until you choose Add this helper.",
        proposal.title, proposal.description
    )
}

/// The line of an answer that offers a helper, when there is one.
#[must_use]
pub fn offer_line(message: &str) -> Option<&str> {
    message.lines().find(|line| line.starts_with(OFFER_START))
}

fn measure(insight: &MinedInsight) -> PatternMeasure {
    match &insight.body {
        PatternBody::Association {
            antecedent,
            consequent,
            support,
            confidence,
            lift,
        } => PatternMeasure {
            description: format!("{} => {}", antecedent.join(" + "), consequent),
            support: support.label(),
            confidence: Some(confidence.label()),
            lift: Some(lift.label()),
            status: insight.status.label().to_owned(),
            algorithm: insight.algorithm.label().to_owned(),
        },
        PatternBody::Sequence { steps, support } => PatternMeasure {
            description: steps.join(" → "),
            support: support.label(),
            confidence: None,
            lift: None,
            status: insight.status.label().to_owned(),
            algorithm: insight.algorithm.label().to_owned(),
        },
        PatternBody::Group {
            members,
            similarity,
        } => ratio_measure(insight, members.join(" + "), *similarity),
        PatternBody::Unusual { activity, contrast } => {
            ratio_measure(insight, format!("{activity} stands out"), *contrast)
        }
        PatternBody::Recurs { activity, measure } => {
            ratio_measure(insight, format!("{activity} keeps happening"), *measure)
        }
        PatternBody::Changed { activity, measure } => {
            ratio_measure(insight, format!("{activity} changed"), *measure)
        }
        PatternBody::OutOfDate { activity, measure } => {
            ratio_measure(insight, format!("{activity} is out of date"), *measure)
        }
        PatternBody::Flow {
            steps,
            actors,
            middle,
            support,
            ..
        } => {
            let who = actors.join(", ");
            let middle = middle
                .as_ref()
                .map(|name| format!("; {name} in the middle"))
                .unwrap_or_default();
            ratio_measure(
                insight,
                format!("{} ({who}){middle}", steps.join(" → ")),
                *support,
            )
        }
    }
}

fn ratio_measure(insight: &MinedInsight, description: String, support: Ratio) -> PatternMeasure {
    PatternMeasure {
        description,
        support: support.label(),
        confidence: None,
        lift: None,
        status: insight.status.label().to_owned(),
        algorithm: insight.algorithm.label().to_owned(),
    }
}

fn experience_of(
    observations: &[Observation],
    plugin_id: &str,
    activity: &str,
) -> ExperienceMeasure {
    let activity = activity.trim();
    let mut succeeded = 0;
    let mut failed = 0;
    for observation in observations {
        if observation.plugin_id.as_deref() != Some(plugin_id)
            || !usable(observation)
            || observation.activity != activity
        {
            continue;
        }
        match observation.outcome {
            Outcome::Success | Outcome::Verified => succeeded += 1,
            Outcome::Failure => failed += 1,
            Outcome::Unknown => {}
        }
    }
    ExperienceMeasure {
        activity: activity.to_owned(),
        succeeded,
        failed,
    }
}
