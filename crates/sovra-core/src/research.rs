//! Deep research board state and plan parsing.
//!
//! Pure helpers for the in-chat research team: parse a plan into goals, track
//! each step and its web evidence, and shape AG-UI snapshots for chat.

use std::collections::HashSet;
use std::fmt::Write as _;

use serde::{Deserialize, Serialize};

pub mod quality;
pub mod team;

pub use team::{
    ResearchCommand, ResearchCountdown, ResearchHelperBadge, ResearchHelperMode,
    ResearchHelperOrigin, ResearchHelperProfile, ResearchLaunchConfig, ResearchPreferences,
    ResearchTeamSize, active_research_helper_pool, available_research_helpers,
    builtin_research_angles, count_finding_facts, helper_profile_from_team_member,
    pick_helpers_for_goals, source_domain,
};

/// Skill name and specialist id that always take the parallel research path.
pub const DEEP_RESEARCH_SKILL: &str = "deep-research";
pub const DEEP_RESEARCH_AGENT_ID: &str = "DeepResearchAgent";

/// Whether this skill invocation must run as the parallel research team.
pub fn is_deep_research_skill(skill_name: &str) -> bool {
    skill_name == DEEP_RESEARCH_SKILL
}

/// Whether the tools list names the deep-research specialist.
pub fn skill_requests_deep_research(tools: &[String]) -> bool {
    tools.iter().any(|tool| tool == DEEP_RESEARCH_AGENT_ID)
}

/// Kind of goal from the research plan.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ResearchGoalKind {
    Research,
    Deliverable,
}

/// Where a research goal sits on the board.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ResearchGoalState {
    Waiting,
    Working,
    Done,
    Failed,
}

impl ResearchGoalState {
    /// Plain-words lane label shown above the column.
    pub fn lane_label(self) -> &'static str {
        match self {
            Self::Waiting => "Waiting",
            Self::Working => "Working",
            Self::Done | Self::Failed => "Done",
        }
    }
}

/// A result observed by the web tools. No snippets or page bodies go in chat history.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResearchSource {
    pub title: String,
    pub url: String,
    /// The page returned readable text (possibly just its opening).
    pub read: bool,
}

/// Only plain web destinations can be opened from research cards, including restored ones.
pub fn safe_source_url(raw: &str) -> bool {
    if raw.len() > 2_000
        || raw.contains(['\\', '<', '>', '"'])
        || raw.chars().any(|ch| ch.is_whitespace() || ch.is_control())
        || !(raw.starts_with("https://") || raw.starts_with("http://"))
    {
        return false;
    }
    let Ok(url) = url::Url::parse(raw) else {
        return false;
    };
    if !url.username().is_empty()
        || url.password().is_some()
        || raw.split_once("://").is_none_or(|(_, tail)| {
            tail.starts_with('/')
                || tail
                    .split(['/', '?', '#'])
                    .next()
                    .is_some_and(|authority| authority.contains('@'))
        })
    {
        return false;
    }
    match url.host() {
        Some(url::Host::Domain(name)) => {
            let name = name.trim_end_matches('.');
            name.contains('.')
                && ![
                    ".local",
                    ".localhost",
                    ".internal",
                    ".lan",
                    ".home.arpa",
                    ".intranet",
                ]
                .iter()
                .any(|suffix| name.ends_with(suffix))
        }
        _ => false,
    }
}

/// One research or deliverable goal on the board.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResearchGoal {
    pub id: String,
    pub kind: ResearchGoalKind,
    pub text: String,
    pub state: ResearchGoalState,
    /// Live activity or a short finding, kept on the board.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub note: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sources: Vec<ResearchSource>,
    /// Assigned research helper (built-in angle or saved team helper).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub helper: Option<ResearchHelperBadge>,
    /// Set true when the person unticks this step on the review card before starting.
    #[serde(default, skip_serializing_if = "is_false")]
    pub skipped: bool,
    /// Domain currently being opened/read live (e.g. `"energy.gov"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_site: Option<String>,
    /// Count of web searches issued for this step.
    #[serde(default, skip_serializing_if = "is_zero_u32")]
    pub searches_run: u32,
    /// Count of factual points or sentences gathered in this step.
    #[serde(default, skip_serializing_if = "is_zero_u32")]
    pub facts_noted: u32,
}

#[expect(
    clippy::trivially_copy_pass_by_ref,
    reason = "serde skip_serializing_if passes a reference"
)]
fn is_false(value: &bool) -> bool {
    !*value
}

#[expect(
    clippy::trivially_copy_pass_by_ref,
    reason = "serde skip_serializing_if passes a reference"
)]
fn is_zero_u32(value: &u32) -> bool {
    *value == 0
}

#[expect(
    clippy::trivially_copy_pass_by_ref,
    reason = "serde skip_serializing_if passes a reference"
)]
fn is_zero_usize(value: &usize) -> bool {
    *value == 0
}

impl ResearchGoal {
    /// Keep evidence across searches until we know which links the helper cites.
    /// A step may return a full result set plus redirected page addresses.
    pub fn record_source(&mut self, title: &str, url: &str, read: bool) {
        const MAX_EVIDENCE: usize =
            (crate::MAX_FUSED_HITS + 2) * crate::work::HELPER_MAX_STEPS as usize;
        if !safe_source_url(url) {
            return;
        }
        let title = truncate_chars(&single_line(title), 160);
        if let Some(existing) = self.sources.iter_mut().find(|s| s.url == url) {
            if read && !existing.read {
                existing.read = true;
                if !title.is_empty() {
                    existing.title = title;
                }
            }
            return;
        }
        if self.sources.len() >= MAX_EVIDENCE {
            return;
        }
        self.sources.push(ResearchSource {
            title: if title.is_empty() {
                url.to_owned()
            } else {
                title
            },
            url: url.to_owned(),
            read,
        });
    }

    /// Preserve every observed citation in the report. Fill spare places with
    /// pages the helper read and then search listings, in discovery order.
    pub fn select_sources(&mut self, answer: &str) {
        let links: HashSet<_> = urls_in(answer).into_iter().collect();
        self.sources
            .sort_by_key(|s| (!links.contains(&s.url), !s.read));
        let cited = self
            .sources
            .iter()
            .take_while(|s| links.contains(&s.url))
            .count();
        self.sources.truncate(crate::MAX_FUSED_HITS.max(cited));
    }
}

/// Phase of the overall research run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ResearchPhase {
    Planning,
    /// Highlighted plan is shown with optional auto-start countdown before any search runs.
    Reviewing,
    Researching,
    Writing,
    Done,
}

/// Live AG-UI board for a deep-research run (`activityType: "sovra.research"`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResearchBoard {
    pub title: String,
    /// Plain-words status ("Planning your research…", "3 helpers working…").
    pub status: String,
    pub phase: ResearchPhase,
    pub goals: Vec<ResearchGoal>,
    pub finished: bool,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub run_id: String,
    /// Advances even on a failed update, so the editor can safely offer a retry.
    #[serde(default, skip_serializing_if = "is_zero_u32")]
    pub plan_revision: u32,
    #[serde(default, skip_serializing_if = "is_false")]
    pub plan_update_failed: bool,
    #[serde(default)]
    pub depth: ResearchDepth,
    #[serde(default)]
    pub team_size: ResearchTeamSize,
    #[serde(default)]
    pub helper_mode: ResearchHelperMode,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub selected_helpers: Vec<String>,
    /// Snapshot of selectable built-in angles + active team helpers for the Customize panel.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub available_helpers: Vec<ResearchHelperBadge>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub countdown: Option<ResearchCountdown>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub focus_note: String,
    /// Deduplicated domains currently being fetched/read across active steps.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub active_sites: Vec<String>,
    #[serde(default, skip_serializing_if = "is_zero_u32")]
    pub searches_run: u32,
    #[serde(default, skip_serializing_if = "is_zero_usize")]
    pub pages_read: usize,
    #[serde(default, skip_serializing_if = "is_zero_usize")]
    pub sites_found: usize,
    #[serde(default, skip_serializing_if = "is_zero_usize")]
    pub domains_count: usize,
    #[serde(default, skip_serializing_if = "is_zero_u32")]
    pub facts_count: u32,
}

impl ResearchBoard {
    pub fn planning(title: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            status: "Planning your research…".to_owned(),
            phase: ResearchPhase::Planning,
            goals: Vec::new(),
            finished: false,
            run_id: String::new(),
            plan_revision: 0,
            plan_update_failed: false,
            depth: ResearchDepth::Detailed,
            team_size: ResearchTeamSize::Auto,
            helper_mode: ResearchHelperMode::Auto,
            selected_helpers: Vec::new(),
            available_helpers: Vec::new(),
            countdown: None,
            focus_note: String::new(),
            active_sites: Vec::new(),
            searches_run: 0,
            pages_read: 0,
            sites_found: 0,
            domains_count: 0,
            facts_count: 0,
        }
    }

    /// The preview and the workers must agree when a person edits the plan
    /// without asking the planner for another draft.
    #[must_use]
    pub fn reviewed_goals(&self, config: &ResearchLaunchConfig) -> Vec<ResearchGoal> {
        let mut goals = self.goals.clone();
        for goal in &mut goals {
            goal.skipped =
                !config.enabled_goal_ids.is_empty() && !config.enabled_goal_ids.contains(&goal.id);
        }
        let keep_hints = self.helper_mode == config.helper_mode
            && self.selected_helpers == config.selected_helpers;
        let helpers = pick_helpers_for_goals(
            goals.iter().filter(|g| !g.skipped).map(|g| {
                let hint = if keep_hints {
                    g.helper.as_ref().map(|helper| helper.id.as_str())
                } else if g.kind == ResearchGoalKind::Deliverable {
                    Some("angle:editor")
                } else {
                    None
                };
                (g.text.as_str(), hint)
            }),
            &self.available_helpers,
            config.helper_mode,
            &config.selected_helpers,
        );
        for (goal, helper) in goals.iter_mut().filter(|g| !g.skipped).zip(helpers) {
            goal.helper = helper;
        }
        goals
    }

    /// Enters the highlighted Plan Review stage before any web searches run.
    pub fn enter_review(&mut self, goals: Vec<ResearchGoal>, countdown: ResearchCountdown) {
        self.goals = goals;
        self.phase = ResearchPhase::Reviewing;
        self.countdown = Some(countdown);
        let research = self
            .goals
            .iter()
            .filter(|g| g.kind == ResearchGoalKind::Research && !g.skipped)
            .count();
        self.status = if countdown.paused {
            "Plan ready — press Start when you're ready".to_owned()
        } else if research == 1 {
            format!("Plan ready · starting in {}s…", countdown.remaining_secs)
        } else {
            format!(
                "{research} steps ready · starting in {}s…",
                countdown.remaining_secs
            )
        };
        self.recompute_telemetry();
    }

    /// Replaces goals from a parsed plan; every goal starts Waiting.
    pub fn with_plan(&mut self, goals: Vec<ResearchGoal>) {
        self.goals = goals;
        self.phase = ResearchPhase::Researching;
        self.countdown = None;
        let research = self
            .goals
            .iter()
            .filter(|g| g.kind == ResearchGoalKind::Research && !g.skipped)
            .count();
        self.status = if research == 0 {
            "No research goals yet".to_owned()
        } else if research == 1 {
            "1 research goal ready…".to_owned()
        } else {
            format!("{research} research goals ready…")
        };
        self.recompute_telemetry();
    }

    /// Recomputes live site/domain/search/fact counters from the goals.
    pub fn recompute_telemetry(&mut self) {
        let mut urls = HashSet::new();
        let mut read_urls = HashSet::new();
        let mut domains = HashSet::new();
        let mut active_sites = Vec::new();
        let mut searches = 0u32;
        let mut facts = 0u32;
        for goal in &self.goals {
            searches = searches.saturating_add(goal.searches_run);
            facts = facts.saturating_add(goal.facts_noted);
            if goal.state == ResearchGoalState::Working
                && let Some(site) = &goal.active_site
                && !site.is_empty()
                && !active_sites.iter().any(|existing| existing == site)
            {
                active_sites.push(site.clone());
            }
            for source in &goal.sources {
                if !safe_source_url(&source.url) {
                    continue;
                }
                urls.insert(source.url.as_str());
                if source.read {
                    read_urls.insert(source.url.as_str());
                }
                if let Some(domain) = source_domain(&source.url) {
                    domains.insert(domain);
                }
            }
        }
        self.active_sites = active_sites;
        self.searches_run = searches;
        self.sites_found = urls.len();
        self.pages_read = read_urls.len();
        self.domains_count = domains.len();
        self.facts_count = facts;
    }

    /// Distinct hostnames seen across all goals, paired with whether any page on
    /// that site returned readable text.
    #[must_use]
    pub fn distinct_domains(&self) -> Vec<(String, bool)> {
        let mut domains: Vec<(String, bool)> = Vec::new();
        for source in self.goals.iter().flat_map(|g| &g.sources) {
            let Some(domain) = source_domain(&source.url) else {
                continue;
            };
            if let Some(existing) = domains.iter_mut().find(|(d, _)| *d == domain) {
                existing.1 |= source.read;
            } else {
                domains.push((domain, source.read));
            }
        }
        domains
    }

    pub fn set(&mut self, goal_id: &str, state: ResearchGoalState) {
        if let Some(goal) = self.goals.iter_mut().find(|g| g.id == goal_id) {
            let label = goal.text.clone();
            goal.state = state;
            self.status = match state {
                ResearchGoalState::Working => {
                    let short = truncate_words(&label, 8);
                    match goal.kind {
                        ResearchGoalKind::Research => format!("Looking into {short}"),
                        ResearchGoalKind::Deliverable => "Writing your research report…".to_owned(),
                    }
                }
                ResearchGoalState::Done => {
                    let done = self
                        .goals
                        .iter()
                        .filter(|g| g.state == ResearchGoalState::Done)
                        .count();
                    let total = self.goals.len();
                    if done == total {
                        "Preparing your report…".to_owned()
                    } else {
                        format!("{done} of {total} goals finished")
                    }
                }
                ResearchGoalState::Failed => {
                    format!("Could not finish: {}", truncate_words(&label, 8))
                }
                ResearchGoalState::Waiting => self.status.clone(),
            };
        }
    }

    pub fn set_note(&mut self, goal_id: &str, note: impl Into<String>) {
        if let Some(goal) = self.goals.iter_mut().find(|g| g.id == goal_id) {
            goal.note = note.into();
        }
    }

    /// Live progress while a helper writes: `goal_id` names the goal being written,
    /// or `None` for the final document.
    pub fn report_writing(&mut self, goal_id: Option<&str>, words: usize) {
        let unit = if words == 1 { "word" } else { "words" };
        self.status = match goal_id.and_then(|id| self.goals.iter_mut().find(|g| g.id == id)) {
            Some(goal) => {
                goal.note = format!("Writing… {words} {unit} so far");
                format!(
                    "Writing: {} · {words} {unit} so far",
                    truncate_words(&goal.text, 8)
                )
            }
            None if self.phase == ResearchPhase::Planning => {
                "Preparing the research plan…".to_owned()
            }
            None => format!("Writing your research document… {words} {unit} so far"),
        };
    }

    pub fn begin_writing(&mut self) {
        self.phase = ResearchPhase::Writing;
        "Writing your research document…".clone_into(&mut self.status);
    }

    pub fn finish(&mut self, status: impl Into<String>) {
        self.finished = true;
        self.phase = ResearchPhase::Done;
        self.status = status.into();
        self.countdown = None;
        self.active_sites.clear();
        for goal in &mut self.goals {
            goal.active_site = None;
            if !goal.skipped
                && matches!(
                    goal.state,
                    ResearchGoalState::Waiting | ResearchGoalState::Working
                )
            {
                goal.note.clear();
                goal.state = ResearchGoalState::Failed;
            }
        }
        self.recompute_telemetry();
    }

    /// Goals grouped by whether they are waiting, active or finished.
    pub fn lanes(&self) -> ResearchLanes<'_> {
        let mut waiting = Vec::new();
        let mut working = Vec::new();
        let mut done = Vec::new();
        for goal in &self.goals {
            match goal.state {
                ResearchGoalState::Waiting => waiting.push(goal),
                ResearchGoalState::Working => working.push(goal),
                ResearchGoalState::Done | ResearchGoalState::Failed => done.push(goal),
            }
        }
        ResearchLanes {
            waiting,
            working,
            done,
        }
    }

    pub fn working_count(&self) -> usize {
        self.goals
            .iter()
            .filter(|g| g.state == ResearchGoalState::Working)
            .count()
    }
}

/// Borrowed lane lists for rendering.
#[derive(Debug)]
pub struct ResearchLanes<'a> {
    pub waiting: Vec<&'a ResearchGoal>,
    pub working: Vec<&'a ResearchGoal>,
    pub done: Vec<&'a ResearchGoal>,
}

/// A goal line parsed from the plan generator.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedResearchGoal {
    pub index: usize,
    pub kind: ResearchGoalKind,
    pub text: String,
    /// Optional helper id suggested by the planner (`[RESEARCH | helper=priya]`).
    pub helper_hint: Option<String>,
}

impl ParsedResearchGoal {
    pub fn into_goal(self) -> ResearchGoal {
        ResearchGoal {
            id: format!("goal-{}", self.index),
            kind: self.kind,
            text: self.text,
            state: ResearchGoalState::Waiting,
            note: String::new(),
            sources: Vec::new(),
            helper: None,
            skipped: false,
            active_site: None,
            searches_run: 0,
            facts_noted: 0,
        }
    }
}

/// Extract typed goals from a plan (bullets with `[RESEARCH]` / `[DELIVERABLE]`,
/// optionally carrying `| helper=<id>`).
///
/// Falls back to plain bullet/numbered lines as research goals when tags are absent.
pub fn parse_research_plan(plan_text: &str) -> Vec<ParsedResearchGoal> {
    let mut goals = Vec::new();
    for line in plan_text.lines() {
        let stripped = line.trim();
        if stripped.is_empty() {
            continue;
        }
        if let Some((kind, helper_hint, text)) = parse_tagged_line(stripped) {
            goals.push(ParsedResearchGoal {
                index: goals.len(),
                kind,
                text,
                helper_hint,
            });
        }
    }
    if goals.is_empty() {
        for line in plan_text.lines() {
            let cleaned = strip_bullet(line.trim());
            if cleaned.chars().count() > 10 {
                goals.push(ParsedResearchGoal {
                    index: goals.len(),
                    kind: ResearchGoalKind::Research,
                    text: cleaned,
                    helper_hint: None,
                });
            }
        }
    }
    goals
}

fn parse_tagged_line(line: &str) -> Option<(ResearchGoalKind, Option<String>, String)> {
    let cleaned = strip_bullet(line);
    if let Some(rest) = cleaned.strip_prefix('[')
        && let Some((tag, after)) = rest.split_once(']')
    {
        let mut parts = tag.split('|').map(str::trim);
        let head = parts.next()?.to_ascii_uppercase();
        let kind = match head.as_str() {
            "RESEARCH" => ResearchGoalKind::Research,
            "DELIVERABLE" => ResearchGoalKind::Deliverable,
            _ => return None,
        };
        let helper_hint = parts.find_map(|part| {
            let (k, v) = part.split_once('=')?;
            k.trim()
                .eq_ignore_ascii_case("helper")
                .then(|| v.trim())
                .filter(|v| !v.is_empty())
                .map(str::to_owned)
        });
        let text = after.trim();
        return (text.chars().count() > 5).then(|| (kind, helper_hint, text.to_owned()));
    }
    let upper = cleaned.to_ascii_uppercase();
    let (prefix, kind) = [
        ("RESEARCH:", ResearchGoalKind::Research),
        ("DELIVERABLE:", ResearchGoalKind::Deliverable),
    ]
    .into_iter()
    .find(|(prefix, _)| upper.starts_with(prefix))?;
    let rest = cleaned.get(prefix.len()..)?.trim();
    (rest.chars().count() > 5).then(|| (kind, None, rest.to_owned()))
}

fn strip_bullet(line: &str) -> String {
    let mut chars = line.chars().peekable();
    match chars.peek() {
        Some('-' | '*' | '•') => {
            chars.next();
            chars.next_if(|c| c.is_whitespace());
        }
        Some(c) if c.is_ascii_digit() => {
            while chars.peek().is_some_and(char::is_ascii_digit) {
                chars.next();
            }
            chars.next_if(|c| *c == '.' || *c == ')');
            chars.next_if(|c| c.is_whitespace());
        }
        _ => {}
    }
    chars.collect::<String>().trim().to_owned()
}

fn truncate_words(text: &str, max_words: usize) -> String {
    let words: Vec<&str> = text.split_whitespace().collect();
    if words.len() <= max_words {
        return text.to_owned();
    }
    format!("{}…", words[..max_words].join(" "))
}

/// Short title for the board from the user's research question.
pub fn research_board_title(prompt: &str) -> String {
    let trimmed = prompt.trim();
    if trimmed.is_empty() {
        return "Deep research".to_owned();
    }
    let words: Vec<&str> = trimmed.split_whitespace().collect();
    if words.len() <= 10 {
        trimmed.to_owned()
    } else {
        format!("{}…", words[..10].join(" "))
    }
}

/// How long the saved research report should be.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ResearchDepth {
    /// A brief overview and only the sources that were actually found.
    Short,
    /// A multi-section report that keeps every gathered finding.
    #[default]
    Detailed,
    /// The detailed report, plus what was uncertain, disagreed, or not found.
    VeryDetailed,
}

impl ResearchDepth {
    pub const ALL: [Self; 3] = [Self::Short, Self::Detailed, Self::VeryDetailed];

    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::Short => "Short",
            Self::Detailed => "Detailed",
            Self::VeryDetailed => "Very detailed",
        }
    }

    #[must_use]
    pub fn summary(self) -> &'static str {
        match self {
            Self::Short => "Quick overview with the key links found",
            Self::Detailed => "Multi-section report keeping every finding",
            Self::VeryDetailed => "Full chapters, comparisons, and open questions",
        }
    }
}

/// Resolves the research depth immediately using any cue written in `prompt`,
/// falling back to the user's saved `default_depth` so the plan review card can
/// appear without a separate blocking question.
#[must_use]
pub fn resolve_research_depth(
    prompt: &str,
    default_depth: ResearchDepth,
) -> (String, ResearchDepth) {
    let trimmed = prompt.trim();
    if let Some((question, depth)) = peel_appended_depth(trimmed) {
        return (question.to_owned(), depth);
    }
    if let Some(depth) = stated_depth(trimmed) {
        return (trimmed.to_owned(), depth);
    }
    (trimmed.to_owned(), default_depth)
}

/// One clickable way to continue the same research question.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResearchDepthChoice {
    /// Words on the button.
    pub label: String,
    /// Full chat prompt. It carries the original question and the chosen depth.
    pub prompt: String,
}

/// The one question shown before research starts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResearchDepthAsk {
    pub question: String,
    pub choices: Vec<ResearchDepthChoice>,
}

/// Whether to ask, or to research at a known depth.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DepthDecision {
    Ask(ResearchDepthAsk),
    Proceed {
        /// The question, without a depth sentence this app appended.
        question: String,
        depth: ResearchDepth,
    },
}

/// What one research goal found. The saved report keeps this text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResearchFinding {
    pub sources: Vec<ResearchSource>,
    pub goal: String,
    pub text: String,
    /// Display label for the helper/angle that gathered this finding.
    pub helper_label: Option<String>,
}

/// Gathered notes the report is built from. A short model rewrite cannot replace them.
#[derive(Debug, Clone, Copy)]
pub struct ResearchReportInput<'a> {
    pub question: &'a str,
    pub depth: ResearchDepth,
    pub findings: &'a [ResearchFinding],
    pub deliverables: &'a [String],
    pub failed_goals: &'a [String],
    /// The model's final write-up. It may be a single short paragraph.
    pub model_draft: &'a str,
}

const DEPTH_QUESTION: &str = "How long should this research be?";

/// Decides whether an interactive run must ask, and which depth to write.
///
/// A depth already written in the request is used at once. A run that cannot
/// wait for a person (`unattended`) does not ask; with no depth written down
/// it writes a detailed report.
pub fn decide_research_depth(prompt: &str, unattended: bool) -> DepthDecision {
    let trimmed = prompt.trim();
    if let Some((question, depth)) = peel_appended_depth(trimmed) {
        return DepthDecision::Proceed {
            question: question.to_owned(),
            depth,
        };
    }
    if let Some(depth) = stated_depth(trimmed) {
        return DepthDecision::Proceed {
            question: trimmed.to_owned(),
            depth,
        };
    }
    if unattended {
        return DepthDecision::Proceed {
            question: trimmed.to_owned(),
            depth: ResearchDepth::Detailed,
        };
    }
    DepthDecision::Ask(ResearchDepthAsk {
        question: DEPTH_QUESTION.to_owned(),
        choices: vec![
            depth_choice(trimmed, ResearchDepth::Short, "A short overview"),
            depth_choice(
                trimmed,
                ResearchDepth::Detailed,
                "A detailed report (Recommended)",
            ),
            depth_choice(
                trimmed,
                ResearchDepth::VeryDetailed,
                "A very detailed report",
            ),
        ],
    })
}

/// Phones show chat records without the desktop's clarification buttons.
pub fn phone_research_prompt(question: &str) -> Option<String> {
    match decide_research_depth(question, false) {
        DepthDecision::Ask(_) => Some(depth_choice(question, ResearchDepth::Detailed, "").prompt),
        DepthDecision::Proceed { .. } => None,
    }
}

fn depth_choice(question: &str, depth: ResearchDepth, label: &str) -> ResearchDepthChoice {
    let mark = match depth {
        ResearchDepth::Short => "Write a short summary.",
        ResearchDepth::Detailed => "Write a detailed report.",
        ResearchDepth::VeryDetailed => "Write a very detailed report.",
    };
    ResearchDepthChoice {
        label: label.to_owned(),
        prompt: format!("/{DEEP_RESEARCH_SKILL} {question}\n\n{mark}"),
    }
}

/// Our own follow-up ends with a blank line and one of these sentences.
/// A person's question that merely ends with the same words is left as they wrote it.
fn peel_appended_depth(prompt: &str) -> Option<(&str, ResearchDepth)> {
    const MARKS: &[(&str, ResearchDepth)] = &[
        ("Write a very detailed report.", ResearchDepth::VeryDetailed),
        ("Write a detailed report.", ResearchDepth::Detailed),
        ("Write a short summary.", ResearchDepth::Short),
    ];
    for (mark, depth) in MARKS {
        let Some(head) = prompt.strip_suffix(mark) else {
            continue;
        };
        if head.trim().is_empty() || !head.ends_with("\n\n") {
            continue;
        }
        return Some((head.trim(), *depth));
    }
    None
}

fn stated_depth(text: &str) -> Option<ResearchDepth> {
    let lower = text.to_ascii_lowercase();
    if word_at(
        &lower,
        &[
            "very detailed",
            "super long",
            "very long",
            "comprehensive report",
            "long-form report",
            "long form report",
            "exhaustive",
            "as much detail as possible",
            "leave nothing out",
        ],
    )
    .is_some()
    {
        return Some(ResearchDepth::VeryDetailed);
    }
    let short_at = last_at(
        phrase_at(
            &lower,
            &[
                "short summary",
                "short overview",
                "short report",
                "quick overview",
                "quick summary",
                "in brief",
                "tl;dr",
                "tldr",
                "keep it short",
            ],
        ),
        word_at(&lower, &["brief", "concise"]),
    );
    let detailed_at = last_at(
        phrase_at(
            &lower,
            &[
                "in depth",
                "in-depth",
                "detailed report",
                "in detail",
                "full report",
            ],
        ),
        word_not_after(&lower, "detailed", "very"),
    );
    match (short_at, detailed_at) {
        (Some(short), Some(detailed)) => Some(if detailed > short {
            ResearchDepth::Detailed
        } else {
            ResearchDepth::Short
        }),
        (Some(_), None) => Some(ResearchDepth::Short),
        (None, Some(_)) => Some(ResearchDepth::Detailed),
        (None, None) => None,
    }
}

fn last_at(left: Option<usize>, right: Option<usize>) -> Option<usize> {
    match (left, right) {
        (Some(left), Some(right)) => Some(left.max(right)),
        (Some(at), None) | (None, Some(at)) => Some(at),
        (None, None) => None,
    }
}

fn phrase_at(text: &str, phrases: &[&str]) -> Option<usize> {
    phrases.iter().filter_map(|phrase| text.rfind(phrase)).max()
}

fn word_at(text: &str, words: &[&str]) -> Option<usize> {
    words.iter().filter_map(|word| last_word(text, word)).max()
}

/// Last place `word` stands alone, ignoring a match that follows `prefix`.
fn word_not_after(text: &str, word: &str, prefix: &str) -> Option<usize> {
    let mut last = None;
    let mut index = 0;
    while index < text.len() {
        let Some(found) = text[index..].find(word) else {
            break;
        };
        let at = index + found;
        let end = at + word.len();
        let before_ok = text[..at]
            .chars()
            .next_back()
            .is_none_or(|ch| !ch.is_ascii_alphanumeric());
        let after_ok = text[end..]
            .chars()
            .next()
            .is_none_or(|ch| !ch.is_ascii_alphanumeric());
        if before_ok && after_ok && !text[..at].trim_end().ends_with(prefix) {
            last = Some(at);
        }
        index = end;
    }
    last
}

fn last_word(text: &str, word: &str) -> Option<usize> {
    word_not_after(text, word, "\u{0}")
}

/// The report owns its bibliography. Only peel a trailing list, so a
/// heading in the middle of a response cannot discard later findings.
fn without_source_list(text: &str) -> &str {
    let mut has_link = false;
    let mut body = text.trim_end();
    while let Some((before, line)) = body.rsplit_once('\n') {
        let line = line.trim();
        body = before.trim_end();
        let heading = line.trim_matches(['#', '*', ' ', ':']);
        if ["sources", "references", "bibliography", "works cited"]
            .iter()
            .any(|name| heading.eq_ignore_ascii_case(name))
            && has_link
        {
            return body;
        }
        if urls_in(line).is_empty() || line.starts_with('#') {
            break;
        }
        has_link = true;
    }
    text
}

/// Distinct web addresses cited in the answer and observed in this step.
/// A match establishes provenance, not whether a claim follows from the page.
pub fn report_citation_count(text: &str, sources: &[ResearchSource]) -> usize {
    let links: HashSet<_> = urls_in(text).into_iter().collect();
    sources
        .iter()
        .map(|source| source.url.as_str())
        .filter(|url| links.contains(*url) && safe_source_url(url))
        .collect::<HashSet<_>>()
        .len()
}

/// Builds the document that is saved. Detailed and very detailed keep every
/// finding even when `model_draft` is only a short paragraph. Short keeps a
/// brief overview and sources that appear in the findings, never a source
/// the draft invented.
pub fn assemble_research_document(input: ResearchReportInput<'_>) -> String {
    let mut sources: Vec<ResearchSource> = Vec::new();
    let summary_links: HashSet<_> = input
        .deliverables
        .iter()
        .map(String::as_str)
        .chain([input.model_draft])
        .flat_map(urls_in)
        .collect();
    for source in input.findings.iter().flat_map(|finding| {
        // Leave the wider search history on the board. Each finding keeps
        // its citations, or the best available evidence when it cites none.
        let links: HashSet<_> = urls_in(&finding.text).into_iter().collect();
        let rank = move |source: &ResearchSource| {
            if links.contains(&source.url) {
                2
            } else {
                u8::from(source.read)
            }
        };
        let best = finding.sources.iter().map(&rank).max().unwrap_or_default();
        let summary_links = &summary_links;
        finding
            .sources
            .iter()
            .filter(move |source| rank(source) == best || summary_links.contains(&source.url))
    }) {
        if !safe_source_url(&source.url) {
            continue;
        }
        if let Some(existing) = sources.iter_mut().find(|other| other.url == source.url) {
            existing.read |= source.read;
        } else {
            sources.push(source.clone());
        }
    }
    sources.sort_by_key(|source| !source.read);
    let question = single_line(input.question);
    let fallback = if question.chars().count() <= 100
        && !question.is_empty()
        && urls_in(&question).is_empty()
        && !question.contains("](")
    {
        &question
    } else {
        "Research report"
    };
    let title = input
        .deliverables
        .first()
        .and_then(|draft| draft.trim_start().lines().next())
        .and_then(|line| line.strip_prefix("# "))
        .map(str::trim)
        .filter(|title| {
            !title.is_empty()
                && title.chars().count() <= 120
                && urls_in(title).is_empty()
                && !title.contains("](")
        })
        .unwrap_or(fallback);
    match input.depth {
        ResearchDepth::Short => assemble_short(title, input, &sources),
        ResearchDepth::Detailed | ResearchDepth::VeryDetailed => {
            assemble_long(title, input, &sources)
        }
    }
}

fn assemble_short(
    title: &str,
    input: ResearchReportInput<'_>,
    sources: &[ResearchSource],
) -> String {
    let allowed = sources
        .iter()
        .map(|source| source.url.as_str())
        .collect::<Vec<_>>();
    let overview = cleaned_overview(input.model_draft, &allowed).unwrap_or_else(|| {
        input
            .findings
            .iter()
            .map(|finding| finding_note(&supported_links(&finding.text, &finding.sources)))
            .collect::<Vec<_>>()
            .join(" ")
    });
    let overview = supported_links(&overview, sources);
    let mut document = format!("# {title}\n\n{overview}\n\n");
    push_incomplete(&mut document, input);
    push_sources(&mut document, sources);
    document
}

fn assemble_long(
    title: &str,
    input: ResearchReportInput<'_>,
    sources: &[ResearchSource],
) -> String {
    let mut document = format!("# {title}\n\n");
    if !input.failed_goals.is_empty() {
        document.push_str("**Partial report.** Some questions need more evidence or detail.\n\n");
    }
    if title == "Research report" && !input.question.is_empty() {
        document.push_str(&supported_links(&single_line(input.question), sources));
        document.push_str("\n\n");
    }

    // Put the answer before the independent evidence. Keep the complete
    // write-up, including its links and subheadings, even on long reports.
    let mut seen = HashSet::new();
    let summary = input
        .deliverables
        .first()
        .map_or(input.model_draft, String::as_str);
    let body = summary
        .trim()
        .strip_prefix(&format!("# {title}\n"))
        .unwrap_or(summary)
        .trim();
    push_section(&mut document, "Overview", body, sources, &mut seen);
    for extra in input.deliverables.iter().skip(1) {
        push_section(&mut document, "Further analysis", extra, sources, &mut seen);
    }
    for finding in input.findings {
        let section = supported_links(&single_line(&finding.goal), &finding.sources);
        let body = without_source_list(&finding.text);
        let start = document.len();
        push_section(&mut document, &section, body, &finding.sources, &mut seen);
        if document.len() > start {
            if let Some(helper) = &finding.helper_label
                && !helper.trim().is_empty()
            {
                let _ = writeln!(document, "*Perspective: {}*\n", single_line(helper));
            }
            push_section_sources(&mut document, finding, body, sources);
        }
    }
    push_incomplete(&mut document, input);
    if input.depth == ResearchDepth::VeryDetailed {
        let limits = uncertainty_section(input);
        if !limits.is_empty() {
            document.push_str("## What was uncertain, disagreed, or not found\n\n");
            document.push_str(&supported_links(&limits, sources));
            document.push_str("\n\n");
        }
    }
    push_sources(&mut document, sources);
    document
}

fn push_section(
    document: &mut String,
    heading: &str,
    text: &str,
    sources: &[ResearchSource],
    seen: &mut HashSet<String>,
) {
    let text = supported_links(without_source_list(text.trim()), sources);
    // Avoid repeated prose without removing the repeated lines of code
    // samples, tables or lists a reader may need to copy.
    let mut fenced = false;
    let chapter_title = text.starts_with("# ");
    let mut paragraphs = Vec::new();
    let mut headings = Vec::new();
    for paragraph in text.split("\n\n") {
        let code = fenced || paragraph.contains("```");
        if paragraph.matches("```").count() % 2 == 1 {
            fenced = !fenced;
        }
        if code {
            paragraphs.append(&mut headings);
            paragraphs.push(paragraph.to_owned());
            continue;
        }
        let paragraph = paragraph.trim_end();
        if paragraph.is_empty() {
            continue;
        }
        // A chapter may arrive with its own document title. Keep one H1.
        let paragraph =
            if paragraph.starts_with("# ") || (chapter_title && paragraph.starts_with("##")) {
                format!("#{paragraph}")
            } else {
                paragraph.to_owned()
            };
        if paragraph.lines().all(|line| line.starts_with('#')) {
            let level = paragraph.chars().take_while(|c| *c == '#').count();
            headings
                .retain(|prior: &String| prior.chars().take_while(|c| *c == '#').count() < level);
            headings.push(paragraph);
        } else if paragraph.starts_with(['#', '|', '*', '-', '>', ' '])
            || seen.insert(single_line(&paragraph))
        {
            paragraphs.append(&mut headings);
            paragraphs.push(paragraph);
        }
    }
    let paragraphs = paragraphs.join("\n\n");
    let body = paragraphs.trim();
    if body.is_empty()
        || body
            .lines()
            .all(|line| line.trim().is_empty() || line.starts_with('#'))
    {
        return;
    }
    if !body.starts_with("## ") && !body.starts_with("# ") {
        document.push_str("## ");
        document.push_str(heading);
        document.push_str("\n\n");
    }
    document.push_str(body);
    document.push_str("\n\n");
}

/// Link the evidence to its own section when a helper put its references
/// in a separate list. No claim receives a guessed inline citation.
fn push_section_sources(
    document: &mut String,
    finding: &ResearchFinding,
    body: &str,
    sources: &[ResearchSource],
) {
    let inline: HashSet<_> = urls_in(body).into_iter().collect();
    let cited: HashSet<_> = urls_in(&finding.text).into_iter().collect();
    let matched = finding.sources.iter().any(|s| cited.contains(&s.url));
    let read = finding.sources.iter().any(|s| s.read);
    let mut links = Vec::new();
    for (n, source) in sources.iter().enumerate() {
        if let Some(local) = finding.sources.iter().find(|s| s.url == source.url)
            && !inline.contains(&source.url)
            && (if matched {
                cited.contains(&source.url)
            } else {
                local.read == read
            })
        {
            links.push(format!("[{}]({})", n + 1, source.url));
        }
    }
    if !links.is_empty() {
        let label = if matched {
            "Section sources"
        } else if read {
            "Pages consulted"
        } else {
            "Search results"
        };
        let _ = writeln!(document, "**{label}** {}\n", links.join(" · "));
    }
}

fn push_incomplete(document: &mut String, input: ResearchReportInput<'_>) {
    if input.depth != ResearchDepth::VeryDetailed && !input.failed_goals.is_empty() {
        document.push_str("\n## Unfinished steps\n\n");
        for goal in input.failed_goals {
            document.push_str("- ");
            document.push_str(&supported_links(&single_line(goal), &[]));
            document.push('\n');
        }
        document.push('\n');
    }
}

fn uncertainty_section(input: ResearchReportInput<'_>) -> String {
    let mut lines = Vec::new();
    for finding in input.findings {
        for sentence in uncertainty_sentences(&finding.text) {
            if !lines.iter().any(|line| line == &sentence) {
                lines.push(sentence);
            }
        }
    }
    for goal in input.failed_goals {
        let goal = single_line(goal);
        if !goal.is_empty() {
            lines.push(format!("Could not finish: {goal}"));
        }
    }
    lines
        .into_iter()
        .map(|line| format!("- {line}"))
        .collect::<Vec<_>>()
        .join("\n")
}

fn uncertainty_sentences(text: &str) -> Vec<String> {
    const MARKS: &[&str] = &[
        "uncertain",
        "unclear",
        "disagree",
        "disagreed",
        "not found",
        "could not find",
        "couldn't find",
        "unknown",
        "conflicting evidence",
        "missing data",
        "no information",
    ];
    text.lines()
        .filter(|line| urls_in(line).is_empty() && !line.starts_with('#'))
        .flat_map(split_sentences)
        .filter(|sentence| {
            let lower = sentence.to_ascii_lowercase();
            MARKS.iter().any(|mark| lower.contains(mark))
        })
        .map(|sentence| truncate_chars(sentence.trim(), 400))
        .filter(|sentence| !sentence.is_empty())
        .collect()
}

fn split_sentences(text: &str) -> Vec<String> {
    let mut sentences = Vec::new();
    let mut current = String::new();
    for ch in text.chars() {
        if ch == '\n' {
            if !current.trim().is_empty() {
                sentences.push(current.trim().to_owned());
            }
            current.clear();
            continue;
        }
        current.push(ch);
        if matches!(ch, '.' | '!' | '?') {
            if !current.trim().is_empty() {
                sentences.push(current.trim().to_owned());
            }
            current.clear();
        }
    }
    if !current.trim().is_empty() {
        sentences.push(current.trim().to_owned());
    }
    sentences
}

/// Keep claims legible when a model inserts a link the tools never returned.
fn supported_links(text: &str, sources: &[ResearchSource]) -> String {
    let mut output = String::new();
    let mut rest = text;
    for url in urls_in(text) {
        if let Some((before, after)) = rest.split_once(&url) {
            output.push_str(before);
            if sources.iter().any(|source| source.url == url) && safe_source_url(&url) {
                output.push_str(&url);
            } else {
                output.push_str("unverified link omitted");
            }
            rest = after;
        }
    }
    output.push_str(rest);
    // A removed URL must not leave a clickable Markdown target. This also
    // covers protocol-relative and local addresses outside the web scan.
    let mut checked = String::new();
    let mut rest = output.as_str();
    while let Some((before, target)) = rest.split_once("](") {
        checked.push_str(before);
        let mut nesting = 0;
        let Some(end) = target.find(|ch| match ch {
            '(' => {
                nesting += 1;
                false
            }
            ')' if nesting > 0 => {
                nesting -= 1;
                false
            }
            ')' | '\n' => true,
            _ => false,
        }) else {
            checked.push_str("](");
            rest = target;
            break;
        };
        if target[end..].starts_with('\n') {
            checked.push_str("](");
            rest = target;
            continue;
        }
        let destination = target[..end]
            .trim()
            .trim_start_matches('<')
            .trim_end_matches('>');
        if sources.iter().any(|s| s.url == destination) && safe_source_url(destination) {
            let _ = write!(checked, "]({destination})");
        } else {
            checked.push_str("] (link omitted)");
        }
        rest = &target[end + 1..];
    }
    checked.push_str(rest);
    checked
}

fn urls_in(text: &str) -> Vec<String> {
    let mut urls = Vec::new();
    let lower = text.to_ascii_lowercase();
    let mut index = 0;
    while let Some(offset) = lower[index..].find("http") {
        let start = index + offset;
        if !lower[start..].starts_with("http://") && !lower[start..].starts_with("https://") {
            index = start + 4;
            continue;
        }
        let tail = &text[start..];
        let mut depth = 0;
        let end = tail
            .find(|ch: char| {
                match ch {
                    '(' => depth += 1,
                    ')' if depth > 0 => depth -= 1,
                    ')' | '<' | '>' | '"' | '\'' | ']' | '`' => return true,
                    _ => return ch.is_whitespace(),
                }
                false
            })
            .unwrap_or(tail.len());
        let url = if text[..start].ends_with("](") || text[..start].ends_with('<') {
            tail[..end].to_owned()
        } else {
            tail[..end]
                .trim_end_matches(['.', ',', ';', ':', '!', '?'])
                .to_owned()
        };
        if url.len() > "https://".len() {
            urls.push(url);
        }
        index = start + end.max(1);
    }
    urls
}

fn cleaned_overview(draft: &str, allowed_urls: &[&str]) -> Option<String> {
    let mut kept = Vec::new();
    for line in draft.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            if !kept.is_empty() {
                break;
            }
            continue;
        }
        let invented = urls_in(trimmed)
            .into_iter()
            .any(|url| !allowed_urls.contains(&url.as_str()));
        if invented {
            continue;
        }
        kept.push(trimmed.to_owned());
    }
    let paragraph = kept.join(" ");
    let paragraph = paragraph.trim();
    // A character cutoff can split the last topic or its Markdown link.
    // For an overlong draft, use the short finding from each question instead.
    (!paragraph.is_empty() && paragraph.split_whitespace().nth(180).is_none())
        .then(|| paragraph.to_owned())
}

fn push_sources(document: &mut String, sources: &[ResearchSource]) {
    if sources.is_empty() {
        return;
    }
    document.push_str("## Sources\n\n");
    for (index, source) in sources.iter().enumerate() {
        let _ = write!(document, "{}. ", index + 1);
        document.push_str(
            &supported_links(&source.title, std::slice::from_ref(source))
                .replace(['[', ']', '*', '`', '<', '>'], ""),
        );
        document.push_str(if source.read {
            " (page read) — "
        } else {
            " (search result) — "
        });
        document.push('<');
        document.push_str(&source.url);
        document.push('>');
        document.push('\n');
    }
    document.push('\n');
}

fn single_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// One plain sentence of what a finished goal found, shown on the board.
pub fn finding_note(text: &str) -> String {
    let body = text
        .lines()
        .map(str::trim)
        .filter(|line| !(line.starts_with("**") && line.ends_with("**")))
        .collect::<Vec<_>>()
        .join("\n");
    let sentence = first_sentence(&body).replace("**", "").replace('`', "");
    if sentence.is_empty() {
        "Nothing was written down for this goal.".to_owned()
    } else {
        sentence
    }
}

fn first_sentence(text: &str) -> String {
    let Some(line) = text.lines().map(str::trim).find(|line| {
        let body = line.trim_start_matches(['-', '*', '•']).trim();
        !body.is_empty()
            && !body.starts_with('#')
            && !body.to_ascii_lowercase().starts_with("source")
    }) else {
        return String::new();
    };
    let mut end = line.len();
    for (index, ch) in line.char_indices() {
        if matches!(ch, '!' | '?') || (ch == '.' && !decimal_point(line, index)) {
            end = index + ch.len_utf8();
            break;
        }
    }
    truncate_chars(line[..end].trim(), 220)
}

/// A dot between digits is part of a number (`2.4`), not the end of the sentence.
fn decimal_point(line: &str, index: usize) -> bool {
    let prev_digit = line[..index]
        .chars()
        .next_back()
        .is_some_and(|ch| ch.is_ascii_digit());
    let next_digit = line[index + 1..]
        .chars()
        .next()
        .is_some_and(|ch| ch.is_ascii_digit());
    prev_digit && next_digit
}

/// The document card is desktop-only. Keep the complete answer and sources
/// in the conversation so history and paired devices can read them too.
pub fn research_closing(document: &str) -> String {
    format!("{document}\n\nA copy is saved in Artifacts.")
}

fn truncate_chars(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_owned();
    }
    let cut = text
        .char_indices()
        .nth(max)
        .map_or(text.len(), |(index, _)| index);
    format!("{}…", text[..cut].trim_end())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn later_search_citations_outrank_earlier_results_and_keep_balanced_parentheses() {
        let mut goal = parse_research_plan("- Find current standards")
            .remove(0)
            .into_goal();
        for index in 0..crate::MAX_FUSED_HITS {
            goal.record_source("Other", &format!("https://example.test/{index}"), true);
        }
        let url = "https://example.test/Agent_(computing)";
        let answer = format!("See [Article]({url}) and HTTPS://invented.test/unseen.");
        goal.record_source("Article", url, false);
        goal.select_sources(&answer);
        assert_eq!(goal.sources.len(), crate::MAX_FUSED_HITS);
        assert_eq!(goal.sources[0].url, url);
        let body = supported_links(&answer, &goal.sources);
        assert!(body.contains(&format!("[Article]({url})")), "{body}");
        assert!(!body.contains("invented.test"));
    }

    #[test]
    fn unmatched_link_destinations_do_not_become_clickable_references() {
        let sources = sample_findings().remove(0).sources;
        let safe = "[COP](https://example.test/cop-cold)";
        let body = supported_links(
            &format!(
                "{safe}. [Copy](//other.test/page) [File](file:///example) [Fake](https://made-up.test/page)."
            ),
            &sources,
        );
        assert!(body.contains(safe), "{body}");
        assert_eq!(body.matches("](").count(), 1);
        assert!(
            !body.contains("other.test") && !body.contains("made-up.test"),
            "{body}"
        );
        assert_eq!(
            report_citation_count("[Wrong](https://example.test/cop-cold!)", &sources),
            0
        );
    }

    #[test]
    fn links_come_from_web_tools_and_survive_old_boards() {
        let mut goal: ResearchGoal = serde_json::from_str(
            r#"{"id":"goal-0","kind":"research","text":"Find sources","state":"working"}"#,
        )
        .unwrap();
        for bad in [
            "javascript:alert(1)",
            "file:///etc",
            "https://localhost/test",
            "https://127.0.0.1/",
            "https://x:y@example.test",
            "https://user@example.test",
            "https://bad host",
            "https://",
        ] {
            assert!(!safe_source_url(bad), "{bad}");
            goal.record_source("Bad", bad, true);
        }
        assert_eq!(goal.sources, Vec::<ResearchSource>::new());
        let url = "https://example.test/report";
        goal.record_source("A result", url, false);
        goal.record_source("Page title", url, true);
        goal.record_source("Result again", url, false);
        assert_eq!(
            goal.sources,
            [ResearchSource {
                title: "Page title".into(),
                url: url.into(),
                read: true
            }]
        );
        let findings = [ResearchFinding {
            goal: goal.text,
            text: "Finding [1](https://made-up.test/claim).".into(),
            sources: goal.sources,
            helper_label: None,
        }];
        let report = assemble_research_document(ResearchReportInput {
            question: "Review evidence",
            depth: ResearchDepth::Detailed,
            findings: &findings,
            deliverables: &["See https://made-up.test/other".into()],
            failed_goals: &[],
            model_draft: "",
        });
        assert!(!report.contains("made-up.test"), "{report}");
        assert!(
            report.contains("Page title") && report.contains(url),
            "{report}"
        );
        assert_eq!(
            finding_note("**Reviewing Key Standards**\n\nThe standard works. More."),
            "The standard works."
        );
    }

    #[test]
    fn writing_progress_names_the_goal_or_the_document_and_counts_words() {
        let mut board = ResearchBoard::planning("UAE company");
        board.with_plan(
            parse_research_plan("- [DELIVERABLE] Synthesise findings into a step-by-step guide")
                .into_iter()
                .map(ParsedResearchGoal::into_goal)
                .collect(),
        );
        let id = board.goals[0].id.clone();
        board.report_writing(Some(&id), 1);
        assert_eq!(
            board.status,
            "Writing: Synthesise findings into a step-by-step guide · 1 word so far"
        );
        board.report_writing(None, 350);
        assert_eq!(
            board.status,
            "Writing your research document… 350 words so far"
        );
        board.report_writing(Some("missing"), 2);
        assert_eq!(
            board.status,
            "Writing your research document… 2 words so far"
        );
    }

    #[test]
    fn tagged_plan_splits_research_and_deliverable() {
        let plan = "\
- [RESEARCH] Investigate heat pump efficiency in cold climates
- [RESEARCH] Compare running costs vs gas boilers
* [DELIVERABLE] Write a side-by-side summary for homeowners
";
        let goals = parse_research_plan(plan);
        assert_eq!(goals.len(), 3);
        assert_eq!(goals[0].kind, ResearchGoalKind::Research);
        assert!(goals[0].text.contains("heat pump"));
        assert_eq!(goals[2].kind, ResearchGoalKind::Deliverable);
        assert_eq!(goals[0].index, 0);
        assert_eq!(goals[2].index, 2);
    }

    #[test]
    fn untagged_bullets_become_research_goals() {
        let plan = "\
1. Look up recent heat pump subsidies
2. Check typical install costs for a small home
";
        let goals = parse_research_plan(plan);
        assert_eq!(goals.len(), 2);
        assert!(goals.iter().all(|g| g.kind == ResearchGoalKind::Research));
        assert!(goals[0].text.contains("subsidies"));
    }

    #[test]
    fn board_lanes_and_transitions() {
        let mut board = ResearchBoard::planning("Heat pumps");
        assert_eq!(board.phase, ResearchPhase::Planning);
        let goals: Vec<_> = parse_research_plan(
            "- [RESEARCH] Goal one about heat pumps today\n- [RESEARCH] Goal two about gas boilers now\n- [DELIVERABLE] Write the homeowner summary document",
        )
        .into_iter()
        .map(ParsedResearchGoal::into_goal)
        .collect();
        board.with_plan(goals);
        assert_eq!(board.phase, ResearchPhase::Researching);
        assert_eq!(board.lanes().waiting.len(), 3);
        board.set("goal-0", ResearchGoalState::Working);
        board.set("goal-1", ResearchGoalState::Working);
        assert_eq!(board.working_count(), 2);
        assert_eq!(board.lanes().working.len(), 2);
        board.set("goal-0", ResearchGoalState::Done);
        board.set_note("goal-0", "Found three solid sources");
        board.set("goal-1", ResearchGoalState::Done);
        board.begin_writing();
        assert_eq!(board.phase, ResearchPhase::Writing);
        board.set("goal-2", ResearchGoalState::Working);
        board.set("goal-2", ResearchGoalState::Done);
        board.finish("Your research document is ready");
        assert!(board.finished);
        assert_eq!(board.lanes().done.len(), 3);
        assert_eq!(board.lanes().waiting.len(), 0);
        assert_eq!(board.lanes().working.len(), 0);
    }

    #[test]
    fn skill_detection() {
        assert!(is_deep_research_skill("deep-research"));
        assert!(!is_deep_research_skill("web-search"));
        assert!(skill_requests_deep_research(&["DeepResearchAgent".into()]));
        assert!(!skill_requests_deep_research(&["WebSearchAgent".into()]));
    }

    #[test]
    fn no_depth_cue_asks_before_any_research_and_a_choice_does_not_ask_again() {
        let decision = decide_research_depth("Compare heat pumps vs gas boilers", false);
        let DepthDecision::Ask(ask) = decision else {
            panic!("an interactive request with no depth must ask, not search or save");
        };
        assert_eq!(ask.question, "How long should this research be?");
        assert_eq!(
            ask.choices
                .iter()
                .map(|choice| choice.label.as_str())
                .collect::<Vec<_>>(),
            [
                "A short overview",
                "A detailed report (Recommended)",
                "A very detailed report",
            ]
        );
        let chosen = &ask.choices[1];
        assert_eq!(
            phone_research_prompt("Compare heat pumps vs gas boilers").as_deref(),
            Some(chosen.prompt.as_str())
        );
        assert_eq!(
            phone_research_prompt("Write a short overview of batteries"),
            None
        );
        assert!(chosen.prompt.contains("Compare heat pumps vs gas boilers"));
        let arguments = chosen
            .prompt
            .trim()
            .strip_prefix("/deep-research")
            .expect("choice continues through the skill")
            .trim();
        match decide_research_depth(arguments, false) {
            DepthDecision::Proceed { question, depth } => {
                assert_eq!(depth, ResearchDepth::Detailed);
                assert_eq!(question, "Compare heat pumps vs gas boilers");
            }
            DepthDecision::Ask(_) => panic!("choosing a depth must not ask again"),
        }
    }

    #[test]
    fn stated_depth_and_an_unattended_run_do_not_ask() {
        let cases = [
            (
                "Give me a brief comparison of heat pumps",
                false,
                ResearchDepth::Short,
            ),
            (
                "I want a short summary of boiler costs",
                false,
                ResearchDepth::Short,
            ),
            (
                "Compare heat pumps in depth for a small home",
                false,
                ResearchDepth::Detailed,
            ),
            (
                "Write a detailed report on heat pumps",
                false,
                ResearchDepth::Detailed,
            ),
            (
                "I want a very detailed report on heat pumps",
                false,
                ResearchDepth::VeryDetailed,
            ),
            (
                "An exhaustive look at heat pump subsidies",
                false,
                ResearchDepth::VeryDetailed,
            ),
            (
                "Compare heat pumps vs gas boilers",
                true,
                ResearchDepth::Detailed,
            ),
        ];
        for (prompt, unattended, depth) in cases {
            match decide_research_depth(prompt, unattended) {
                DepthDecision::Proceed {
                    depth: got,
                    question,
                } => {
                    assert_eq!(got, depth, "{prompt}");
                    assert!(!question.is_empty(), "{prompt}");
                }
                DepthDecision::Ask(_) => panic!("must not ask for {prompt}"),
            }
        }
    }

    #[test]
    fn long_report_requests_use_the_deepest_setting_on_desktop_and_phone() {
        for request in [
            "super long detailed document",
            "very long report",
            "comprehensive report",
            "exhaustive report",
            "long-form report",
        ] {
            let prompt = format!("Write a {request} on heat pumps");
            assert_eq!(phone_research_prompt(&prompt), None);
            assert!(matches!(
                decide_research_depth(&prompt, false),
                DepthDecision::Proceed {
                    depth: ResearchDepth::VeryDetailed,
                    ..
                }
            ));
        }
    }

    #[test]
    fn only_unique_observed_web_addresses_count_as_citations() {
        let mut sources = sample_findings()
            .into_iter()
            .flat_map(|f| f.sources)
            .collect::<Vec<_>>();
        sources.push(ResearchSource {
            title: "Invalid record".into(),
            url: "http://localhost/data".into(),
            read: true,
        });
        let text = "See [one](https://example.test/cop-cold), <https://example.test/cop-cold> and https://example.test/running-cost.";
        assert_eq!(report_citation_count(text, &sources), 2);
        assert_eq!(
            report_citation_count(
                "http://localhost/data https://example.test/cop-cold-2 https://invented.test/",
                &sources
            ),
            0
        );
    }

    fn sample_findings() -> Vec<ResearchFinding> {
        vec![
            ResearchFinding {
                sources: vec![ResearchSource {title:"Efficiency Lab".into(),url:"https://example.test/cop-cold".into(),read:true}],
                goal: "Investigate heat pump efficiency ratings".into(),
                text: "Cold-climate heat pumps keep a COP of 2.4 at -7C. It is uncertain whether subsidies cover installation.\n\nSources:\n- Efficiency Lab — https://example.test/cop-cold\n".into(),
                helper_label: Some("Fact-checker".into()),
            },
            ResearchFinding {
                sources: vec![ResearchSource {title:"Home Energy".into(),url:"https://example.test/running-cost".into(),read:true}],
                goal: "Compare running costs versus gas boilers".into(),
                text: "A heat pump costs about 40 percent less to run than a gas boiler. Researchers disagree on the payback year.\n\nSources:\n- Home Energy — https://example.test/running-cost\n".into(),
                helper_label: Some("Analyst".into()),
            },
        ]
    }

    #[test]
    fn chapters_do_not_restart_the_document_or_leave_empty_headings() {
        let mut doc = String::new();
        let mut seen = HashSet::new();
        push_section(&mut doc, "Overview", "A shared paragraph.", &[], &mut seen);
        push_section(
            &mut doc,
            "Scope",
            "# A chapter\n\n## A copied passage\n\nA shared paragraph.\n\n## Findings\n\nA new fact.\n\n```sh\n# A comment\n```",
            &[],
            &mut seen,
        );
        assert!(doc.contains("\n## A chapter\n"));
        assert!(doc.contains("## Findings") && doc.contains("A new fact."));
        assert!(!doc.contains("A copied passage"));
        assert!(doc.contains("\n# A comment\n"));
    }

    #[test]
    fn a_repeated_answer_is_only_shown_once_and_only_supported_links_survive() {
        let mut findings = sample_findings();
        let answer = "Independent worktrees keep local file changes separate.";
        for finding in &mut findings {
            finding.text = format!(
                "{answer}\n\n**Sources:**\n- [Study]({})",
                finding.sources[0].url
            );
        }
        let report = assemble_research_document(ResearchReportInput {
            question: "Explain how helpers can share context.",
            depth: ResearchDepth::VeryDetailed,
            findings: &findings,
            deliverables: &[format!(
                "# Sharing work\n\n{answer}\n\nCompare the [evidence](https://example.test/cop-cold) with [another](https://made-up.test/study)."
            )],
            failed_goals: &[],
            model_draft: "",
        });
        assert!(report.starts_with("# Sharing work\n"), "{report}");
        assert_eq!(report.matches(answer).count(), 1, "{report}");
        assert!(report.contains("[evidence](https://example.test/cop-cold)"));
        assert!(!report.contains("made-up.test") && !report.contains("**Sources:**"));
        assert!(report.contains("https://example.test/running-cost"));
        assert!(!report.contains("The notes did not mark"));
        assert!(!report.contains("What was uncertain"));
    }

    #[test]
    fn an_incomplete_report_preserves_questions_and_describes_coverage_gaps() {
        let question = "What evidence is there about the impact of heating systems on the cost of living for a family in a small home?";
        let findings = sample_findings();
        let report = assemble_research_document(ResearchReportInput {
            question,
            findings: &findings,
            depth: ResearchDepth::VeryDetailed,
            deliverables: &[],
            failed_goals: &["Check prices in Norway".into()],
            model_draft: "",
        });
        assert!(report.contains(question));
        let (opening, _) = report.split_once("## ").unwrap();
        assert!(opening.contains("Partial report"), "{report}");
        assert!(report.contains("Check prices in Norway"));
        let (body, _) = report.split_once("## Sources").unwrap();
        assert!(body.contains("https://example.test/cop-cold"));
        assert!(body.contains("https://example.test/running-cost"));
        assert_eq!(report.matches("## Sources").count(), 1);
    }

    #[test]
    fn source_headings_do_not_hide_material_that_follows_the_list() {
        let text =
            "Finding.\n\n## Sources\n- https://example.test/news\n\n## Limits\nMissing cost data.";
        assert_eq!(without_source_list(text), text);
        let text = "Finding.\n\nReferences:\n- https://example.test/news";
        assert_eq!(without_source_list(text), "Finding.");
    }

    #[test]
    fn report_uses_observed_citations_and_falls_back_to_pages_read_per_step() {
        let mut findings = sample_findings();
        findings[1].text = "Running costs vary.".to_owned();
        for finding in &mut findings {
            finding.sources.push(ResearchSource {
                title: "Unrelated search hit".into(),
                url: "https://example.test/unrelated".into(),
                read: false,
            });
        }
        findings[0].sources.push(ResearchSource {
            title: "Also opened".into(),
            url: "https://example.test/other".into(),
            read: true,
        });
        let report = assemble_research_document(ResearchReportInput {
            question: "Compare heat pumps",
            depth: ResearchDepth::Detailed,
            findings: &findings,
            deliverables: &[],
            failed_goals: &[],
            model_draft: "",
        });
        assert!(report.contains("Efficiency Lab") && report.contains("Home Energy"));
        assert!(!report.contains("unrelated") && !report.contains("Also opened"));
    }

    #[test]
    fn a_thin_rewrite_does_not_replace_detailed_or_very_detailed_findings() {
        let findings = sample_findings();
        let failed = vec!["Check local installer wait times".to_owned()];
        for depth in [ResearchDepth::Detailed, ResearchDepth::VeryDetailed] {
            let document = assemble_research_document(ResearchReportInput {
                question: "Compare heat pumps vs gas boilers",
                depth,
                findings: &findings,
                deliverables: &[],
                failed_goals: &failed,
                model_draft: "Too short.",
            });
            assert!(
                document.contains("COP of 2.4"),
                "finding kept at {depth:?}: {document}"
            );
            assert!(
                document.contains("https://example.test/cop-cold"),
                "{document}"
            );
            assert!(document.contains("40 percent"), "{document}");
            assert!(
                document.contains("https://example.test/running-cost"),
                "{document}"
            );
            assert!(document.contains("## "), "{document}");
            assert!(
                !document.trim().eq_ignore_ascii_case("Too short."),
                "{document}"
            );
            if depth == ResearchDepth::VeryDetailed {
                assert!(
                    document.contains("uncertain whether subsidies"),
                    "{document}"
                );
                assert!(document.contains("disagree on the payback"), "{document}");
                assert!(
                    document.contains("Could not finish: Check local installer wait times"),
                    "{document}"
                );
                assert!(
                    document.contains("What was uncertain, disagreed, or not found"),
                    "{document}"
                );
            }
        }
    }

    #[test]
    fn short_overview_keeps_the_last_added_topic_and_its_complete_citation() {
        let draft = format!(
            "{}Check [warranty coverage](https://example.test/running-cost).",
            "Compare seasonal efficiency and maintenance costs. ".repeat(10)
        );
        let document = assemble_research_document(ResearchReportInput {
            question: "Compare heating options",
            depth: ResearchDepth::Short,
            findings: &sample_findings(),
            deliverables: &[],
            failed_goals: &[],
            model_draft: &draft,
        });
        assert!(document.contains(&draft), "{document}");
        assert!(cleaned_overview(&"long ".repeat(200), &[]).is_none());
    }

    #[test]
    fn a_short_report_omits_the_full_findings_and_does_not_invent_a_source() {
        let findings = sample_findings();
        let document = assemble_research_document(ResearchReportInput {
            question: "Compare heat pumps vs gas boilers",
            depth: ResearchDepth::Short,
            findings: &findings,
            deliverables: &[],
            failed_goals: &[],
            model_draft: "See https://invented.example/nope for a longer version.",
        });
        assert!(!document.contains("invented.example"), "{document}");
        assert!(
            !document.contains("https://invented.example/nope"),
            "{document}"
        );
        assert!(
            document.contains("https://example.test/cop-cold"),
            "{document}"
        );
        assert!(
            document.contains("https://example.test/running-cost"),
            "{document}"
        );
        assert!(
            !document.contains("Researchers disagree"),
            "short may omit the full findings: {document}"
        );
    }

    #[test]
    fn a_goal_note_and_the_closing_use_what_was_found() {
        let note =
            finding_note("Cold-climate heat pumps keep a COP of 2.4 at -7C. More detail follows.");
        assert_eq!(note, "Cold-climate heat pumps keep a COP of 2.4 at -7C.");
        assert_ne!(note, "Done");
        assert_ne!(note, "Findings ready");
        let document = assemble_research_document(ResearchReportInput {
            question: "Compare heat pumps",
            depth: ResearchDepth::Detailed,
            findings: &sample_findings(),
            deliverables: &[],
            failed_goals: &[],
            model_draft: "Too short.",
        });
        let closing = research_closing(&document);
        assert!(closing.contains("COP of 2.4"), "{closing}");
        assert!(closing.contains(&document));
        let long = format!(
            "{}\n## Sources\nhttps://example.org",
            "Details. ".repeat(100)
        );
        assert!(research_closing(&long).contains(&long));
        assert!(!closing.to_ascii_lowercase().contains("persona"));
        assert!(!closing.to_ascii_lowercase().contains("export"));
    }

    #[test]
    fn tagged_plan_parses_optional_helper_hints() {
        let plan = "\
- [RESEARCH | helper=priya] Check cold-climate COP ratings
- [RESEARCH | helper=angle:skeptic] Look for hidden installation costs
- [DELIVERABLE | helper=angle:editor] Write the summary
";
        let goals = parse_research_plan(plan);
        assert_eq!(goals.len(), 3);
        assert_eq!(goals[0].helper_hint.as_deref(), Some("priya"));
        assert_eq!(goals[0].text, "Check cold-climate COP ratings");
        assert_eq!(goals[1].helper_hint.as_deref(), Some("angle:skeptic"));
        assert_eq!(goals[2].kind, ResearchGoalKind::Deliverable);
        assert_eq!(goals[2].helper_hint.as_deref(), Some("angle:editor"));
    }

    #[test]
    fn old_board_json_loads_with_defaults_and_telemetry_recomputes() {
        let mut board: ResearchBoard = serde_json::from_str(
            r#"{"title":"Old","status":"Working","phase":"researching","goals":[{"id":"goal-0","kind":"research","text":"Check efficiency","state":"working"}],"finished":false}"#,
        )
        .expect("backwards compatible board");
        assert_eq!(board.depth, ResearchDepth::Detailed);
        assert_eq!(board.team_size, ResearchTeamSize::Auto);
        assert_eq!(board.plan_revision, 0);
        assert!(!board.plan_update_failed);
        assert_eq!(board.sites_found, 0);
        board.goals[0].active_site = Some("energy.gov".into());
        board.goals[0].searches_run = 2;
        board.goals[0].facts_noted = 5;
        board.goals[0].record_source("Energy", "https://www.energy.gov/hp", true);
        board.goals[0].record_source("Energy 2", "https://www.energy.gov/costs", false);
        board.goals[0].record_source("IEA", "https://iea.org/heat-pumps", true);
        board.recompute_telemetry();
        assert_eq!(board.active_sites, ["energy.gov"]);
        assert_eq!(board.searches_run, 2);
        assert_eq!(board.facts_count, 5);
        assert_eq!(board.sites_found, 3);
        assert_eq!(board.pages_read, 2);
        assert_eq!(board.domains_count, 2);
        assert_eq!(
            board.distinct_domains(),
            [("energy.gov".into(), true), ("iea.org".into(), true)]
        );
    }

    #[test]
    fn review_applies_the_current_questions_and_helper_choices_together() {
        let mut board = ResearchBoard::planning("Home heating");
        board.available_helpers = builtin_research_angles()
            .into_iter()
            .map(|h| h.badge)
            .collect();
        board.goals = parse_research_plan("- Compare costs\n- Check the warranty")
            .into_iter()
            .map(ParsedResearchGoal::into_goal)
            .collect();
        board.goals[1].skipped = true;
        board.goals[1].helper = Some(board.available_helpers[0].clone());
        let mut config = ResearchLaunchConfig {
            depth: board.depth,
            team_size: ResearchTeamSize::Fixed(1),
            helper_mode: ResearchHelperMode::Selected,
            selected_helpers: vec!["angle:skeptic".into()],
            enabled_goal_ids: vec![board.goals[1].id.clone()],
            focus_note: String::new(),
            countdown_secs: Some(60),
            save_as_default: false,
        };
        let preview = board.reviewed_goals(&config);
        assert!(preview[0].skipped);
        assert!(!preview[1].skipped);
        assert_eq!(preview[1].helper.as_ref().unwrap().id, "angle:skeptic");
        assert!(board.goals[1].skipped, "preview leaves the original alone");
        config.enabled_goal_ids.clear();
        assert!(board.reviewed_goals(&config).iter().all(|g| !g.skipped));
    }

    #[test]
    fn review_phase_transitions_and_finish_clears_countdown() {
        let mut board = ResearchBoard::planning("Heat pumps");
        let goals = parse_research_plan("- [RESEARCH] Compare efficiency ratings")
            .into_iter()
            .map(ParsedResearchGoal::into_goal)
            .collect();
        board.enter_review(
            goals,
            ResearchCountdown {
                remaining_secs: 10,
                total_secs: 10,
                paused: false,
            },
        );
        assert_eq!(board.phase, ResearchPhase::Reviewing);
        assert!(board.status.contains("10s"));
        board.finish("Stopped");
        assert!(board.countdown.is_none());
        assert_eq!(board.active_sites, Vec::<String>::new());
        assert!(board.finished);
    }
}
