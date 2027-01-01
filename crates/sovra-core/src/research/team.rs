//! Multi-perspective research preferences, helpers (angles & saved team members),
//! review countdown, launch configuration, and live site/domain helpers.

use std::collections::HashSet;

use serde::{Deserialize, Serialize};

use super::{ParsedResearchGoal, ResearchDepth, safe_source_url};
use crate::teams::TeamMember;

/// How many parallel research helpers to run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ResearchTeamSize {
    /// Picks a sensible team size based on the report depth.
    #[default]
    Auto,
    /// Fixed number of helpers (always clamped to `1..=6` when executed).
    Fixed(u8),
}

impl ResearchTeamSize {
    pub const MIN: u8 = 1;
    pub const MAX: u8 = 6;
    pub const PRESETS: [Self; 6] = [
        Self::Auto,
        Self::Fixed(1),
        Self::Fixed(2),
        Self::Fixed(3),
        Self::Fixed(4),
        Self::Fixed(6),
    ];

    /// Normalized count (`Fixed` clamped to `1..=6`).
    #[must_use]
    pub fn normalized(self) -> Self {
        match self {
            Self::Auto => Self::Auto,
            Self::Fixed(n) => Self::Fixed(n.clamp(Self::MIN, Self::MAX)),
        }
    }

    /// Number of research questions to plan.
    #[must_use]
    pub fn resolved_count(self, depth: ResearchDepth) -> usize {
        match self {
            Self::Auto => match depth {
                ResearchDepth::Short => 2,
                ResearchDepth::Detailed => 3,
                ResearchDepth::VeryDetailed => 5,
            },
            Self::Fixed(n) => usize::from(n.clamp(Self::MIN, Self::MAX)),
        }
    }

    /// Maximum concurrent workers for this run.
    #[must_use]
    pub fn max_parallel(self) -> usize {
        match self {
            Self::Auto => 4,
            Self::Fixed(n) => usize::from(n.clamp(Self::MIN, Self::MAX)),
        }
    }

    /// Short button label.
    #[must_use]
    pub fn short_label(self) -> &'static str {
        match self {
            Self::Auto => "Auto",
            Self::Fixed(1) => "1",
            Self::Fixed(2) => "2",
            Self::Fixed(3) => "3",
            Self::Fixed(4) => "4",
            Self::Fixed(5) => "5",
            Self::Fixed(_) => "6",
        }
    }

    /// Plain-English hint explaining speed and credit trade-offs.
    #[must_use]
    pub fn summary_hint(self) -> &'static str {
        match self {
            Self::Auto => "Auto · picks 2–5 helpers to fit the report length",
            Self::Fixed(1) => "1 helper · fast & light",
            Self::Fixed(2) => "2 helpers · quick side-by-side look",
            Self::Fixed(3) => "3 helpers · balanced speed & depth",
            Self::Fixed(4) => "4 helpers · thorough · checks more sites",
            Self::Fixed(5) => "5 helpers · deep · uses more AI credits",
            Self::Fixed(_) => "6 helpers · widest coverage · uses more AI credits",
        }
    }
}

/// Whether Sovra picks the best research helpers automatically or uses the user's picks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ResearchHelperMode {
    #[default]
    Auto,
    Selected,
}

/// Saved defaults for deep research runs (persisted in `ModelPreferences`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResearchPreferences {
    #[serde(default)]
    pub default_depth: ResearchDepth,
    #[serde(default)]
    pub team_size: ResearchTeamSize,
    #[serde(default)]
    pub helper_mode: ResearchHelperMode,
    #[serde(default)]
    pub selected_helpers: Vec<String>,
    /// Seconds to wait on the plan review card before auto-starting.
    /// `Some(10)` is the default, `Some(0)` starts immediately, and `None` always pauses.
    #[serde(default = "default_countdown_secs")]
    pub countdown_secs: Option<u8>,
}

#[expect(
    clippy::unnecessary_wraps,
    reason = "serde default for Option<u8> must return Option<u8>"
)]
const fn default_countdown_secs() -> Option<u8> {
    Some(10)
}

impl Default for ResearchPreferences {
    fn default() -> Self {
        Self {
            default_depth: ResearchDepth::Detailed,
            team_size: ResearchTeamSize::Auto,
            helper_mode: ResearchHelperMode::Auto,
            selected_helpers: Vec::new(),
            countdown_secs: Some(10),
        }
    }
}

impl ResearchPreferences {
    /// Clamps countdown and team size to safe bounds before storing or launching.
    #[must_use]
    pub fn normalized(mut self) -> Self {
        self.team_size = self.team_size.normalized();
        self.countdown_secs = self
            .countdown_secs
            .map(|secs| if secs == 0 { 0 } else { secs.clamp(3, 60) });
        let mut seen = HashSet::new();
        self.selected_helpers
            .retain(|id| !id.trim().is_empty() && seen.insert(id.clone()));
        self
    }

    /// Plain-English timer label for Settings and the Customize drawer.
    #[must_use]
    pub fn countdown_label(countdown: Option<u8>) -> &'static str {
        match countdown {
            None => "Always pause",
            Some(0) => "Start immediately",
            Some(5) => "5s",
            Some(10) => "10s",
            Some(20) => "20s",
            Some(_) => "Custom",
        }
    }
}

/// Where a research helper comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ResearchHelperOrigin {
    #[default]
    ResearchAngle,
    TeamHelper,
}

/// Lightweight badge stored on `ResearchBoard` and `ResearchGoal`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResearchHelperBadge {
    pub id: String,
    pub name: String,
    pub icon: String,
    pub role: String,
    #[serde(default)]
    pub origin: ResearchHelperOrigin,
}

impl ResearchHelperBadge {
    /// Human-readable label for reports and screen readers.
    #[must_use]
    pub fn display_label(&self) -> String {
        if self.role.trim().is_empty() || self.role.eq_ignore_ascii_case(&self.name) {
            self.name.clone()
        } else {
            format!("{} · {}", self.name, self.role)
        }
    }
}

/// Full lens profile handed from the runtime to the ADK deep-research runner.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResearchHelperProfile {
    pub badge: ResearchHelperBadge,
    pub tagline: String,
    pub lens: String,
    pub instructions: String,
}

/// Built-in STORM-inspired research angles (plain English, no technical jargon).
#[must_use]
pub fn builtin_research_angles() -> Vec<ResearchHelperProfile> {
    vec![
        ResearchHelperProfile {
            badge: ResearchHelperBadge {
                id: "angle:fact_checker".to_owned(),
                name: "Fact-checker".to_owned(),
                icon: "🔎".to_owned(),
                role: "Primary sources & numbers".to_owned(),
                origin: ResearchHelperOrigin::ResearchAngle,
            },
            tagline: "Verifies exact dates, numbers, and official primary sources.".to_owned(),
            lens: "Primary sources, verifiable figures, dates, and exact specs.".to_owned(),
            instructions: "Prioritise primary documentation, official figures, exact dates, and measured numbers. Flag any claim that relies only on secondary summaries.".to_owned(),
        },
        ResearchHelperProfile {
            badge: ResearchHelperBadge {
                id: "angle:skeptic".to_owned(),
                name: "Skeptic".to_owned(),
                icon: "⚖️".to_owned(),
                role: "Risks & counter-evidence".to_owned(),
                origin: ResearchHelperOrigin::ResearchAngle,
            },
            tagline: "Looks for caveats, disagreements, hidden costs, and limits.".to_owned(),
            lens: "Counter-evidence, edge cases, criticisms, and where sources disagree.".to_owned(),
            instructions: "Actively search for counter-evidence, limitations, failure modes, and disagreements between credible sources. Never gloss over weak evidence.".to_owned(),
        },
        ResearchHelperProfile {
            badge: ResearchHelperBadge {
                id: "angle:strategist".to_owned(),
                name: "Analyst".to_owned(),
                icon: "📈".to_owned(),
                role: "Costs & trade-offs".to_owned(),
                origin: ResearchHelperOrigin::ResearchAngle,
            },
            tagline: "Compares options on cost, benefit, effort, and long-term impact.".to_owned(),
            lens: "Costs, benefits, trade-offs, priorities, and decision criteria.".to_owned(),
            instructions: "Compare options side by side on practical criteria such as cost, risk, time, and payoff. Highlight what actually changes the decision.".to_owned(),
        },
        ResearchHelperProfile {
            badge: ResearchHelperBadge {
                id: "angle:practitioner".to_owned(),
                name: "Practitioner".to_owned(),
                icon: "🛠️".to_owned(),
                role: "Real-world use".to_owned(),
                origin: ResearchHelperOrigin::ResearchAngle,
            },
            tagline: "Focuses on hands-on experience, setup, and real-world steps.".to_owned(),
            lens: "Practical execution, day-to-day reality, setup steps, and common pitfalls.".to_owned(),
            instructions: "Focus on how this actually works in practice: concrete steps, real user reports, setup hurdles, and maintenance realities.".to_owned(),
        },
        ResearchHelperProfile {
            badge: ResearchHelperBadge {
                id: "angle:historian".to_owned(),
                name: "Context".to_owned(),
                icon: "📚".to_owned(),
                role: "Background & timeline".to_owned(),
                origin: ResearchHelperOrigin::ResearchAngle,
            },
            tagline: "Explains how we got here, key milestones, and recent shifts.".to_owned(),
            lens: "Background context, timeline, precedent, and how the topic changed over time.".to_owned(),
            instructions: "Establish concise background, important milestones, and recent shifts so current claims make sense in context.".to_owned(),
        },
        ResearchHelperProfile {
            badge: ResearchHelperBadge {
                id: "angle:editor".to_owned(),
                name: "Synthesizer".to_owned(),
                icon: "✨".to_owned(),
                role: "Clarity & takeaways".to_owned(),
                origin: ResearchHelperOrigin::ResearchAngle,
            },
            tagline: "Connects the dots into plain-English takeaways and structure.".to_owned(),
            lens: "Plain-English synthesis, clear structure, and actionable conclusions.".to_owned(),
            instructions: "Look across the sub-questions for the clearest bottom line, concrete examples, and well-structured takeaways a non-technical reader can use right away.".to_owned(),
        },
    ]
}

/// Converts an active saved [`TeamMember`] into a research helper profile.
#[must_use]
pub fn helper_profile_from_team_member(member: &TeamMember) -> ResearchHelperProfile {
    let lens = member
        .personality
        .as_ref()
        .map(|p| p.lens.trim())
        .filter(|s| !s.is_empty())
        .unwrap_or(member.tagline.as_str())
        .to_owned();
    let mut instructions = member.instructions.trim().to_owned();
    if let Some(personality) = &member.personality
        && !personality.decides.trim().is_empty()
    {
        if !instructions.is_empty() {
            instructions.push(' ');
        }
        instructions.push_str(personality.decides.trim());
    }
    ResearchHelperProfile {
        badge: ResearchHelperBadge {
            id: member.id.clone(),
            name: member.name.clone(),
            icon: if member.icon.trim().is_empty() {
                "🧭".to_owned()
            } else {
                member.icon.clone()
            },
            role: member.role.clone(),
            origin: ResearchHelperOrigin::TeamHelper,
        },
        tagline: member.tagline.clone(),
        lens,
        instructions,
    }
}

/// Merges built-in research angles with active non-conductor team helpers.
#[must_use]
pub fn available_research_helpers(team: &[TeamMember]) -> Vec<ResearchHelperProfile> {
    let mut out = builtin_research_angles();
    let mut seen: HashSet<String> = out.iter().map(|h| h.badge.id.clone()).collect();
    for member in team {
        if member.active && !member.conductor && seen.insert(member.id.clone()) {
            out.push(helper_profile_from_team_member(member));
        }
    }
    out
}

/// Chooses the pool of helpers active for a run based on mode, user picks, and team size.
#[must_use]
pub fn active_research_helper_pool<'a>(
    available: &'a [ResearchHelperProfile],
    mode: ResearchHelperMode,
    selected: &[String],
    limit: usize,
) -> Vec<&'a ResearchHelperProfile> {
    if available.is_empty() {
        return Vec::new();
    }
    if mode == ResearchHelperMode::Selected {
        let chosen: Vec<_> = selected
            .iter()
            .filter_map(|id| available.iter().find(|h| h.badge.id == *id))
            .collect();
        if !chosen.is_empty() {
            return chosen;
        }
    }
    available.iter().take(limit.max(1)).collect()
}

/// Deterministically assigns a helper badge to every parsed goal.
///
/// Honors a valid `helper_hint` from the planner when it belongs to the active
/// pool; otherwise distributes helpers round-robin so parallel workers take
/// distinct perspectives.
#[must_use]
pub fn pick_helpers_for_goals(
    goals: &[ParsedResearchGoal],
    available: &[ResearchHelperProfile],
    mode: ResearchHelperMode,
    selected: &[String],
    team_size: ResearchTeamSize,
    depth: ResearchDepth,
) -> Vec<Option<ResearchHelperBadge>> {
    if available.is_empty() {
        return vec![None; goals.len()];
    }
    let pool = active_research_helper_pool(
        available,
        mode,
        selected,
        team_size.resolved_count(depth).max(available.len()),
    );
    if pool.is_empty() {
        return vec![None; goals.len()];
    }
    let mut cursor = 0usize;
    let mut used = HashSet::new();
    goals
        .iter()
        .map(|goal| {
            if let Some(hint) = &goal.helper_hint
                && let Some(found) = pool
                    .iter()
                    .copied()
                    .find(|h| h.badge.id.eq_ignore_ascii_case(hint))
                    .or_else(|| {
                        available
                            .iter()
                            .find(|h| h.badge.id.eq_ignore_ascii_case(hint))
                    })
            {
                used.insert(found.badge.id.clone());
                return Some(found.badge.clone());
            }
            // Prefer an unused helper from the pool before cycling.
            let next = pool
                .iter()
                .find(|h| !used.contains(&h.badge.id))
                .copied()
                .unwrap_or_else(|| {
                    let item = pool[cursor % pool.len()];
                    cursor += 1;
                    item
                });
            used.insert(next.badge.id.clone());
            Some(next.badge.clone())
        })
        .collect()
}

/// Countdown state while waiting on the Plan Review card before auto-starting.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResearchCountdown {
    pub remaining_secs: u8,
    pub total_secs: u8,
    pub paused: bool,
}

/// User-selected configuration sent when launching or re-planning from the Review card.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResearchLaunchConfig {
    pub depth: ResearchDepth,
    pub team_size: ResearchTeamSize,
    pub helper_mode: ResearchHelperMode,
    pub selected_helpers: Vec<String>,
    /// Empty means all planned goals are enabled.
    #[serde(default)]
    pub enabled_goal_ids: Vec<String>,
    #[serde(default)]
    pub focus_note: String,
    pub countdown_secs: Option<u8>,
    pub save_as_default: bool,
}

impl ResearchLaunchConfig {
    #[must_use]
    pub fn to_preferences(&self) -> ResearchPreferences {
        ResearchPreferences {
            default_depth: self.depth,
            team_size: self.team_size,
            helper_mode: self.helper_mode,
            selected_helpers: self.selected_helpers.clone(),
            countdown_secs: self.countdown_secs,
        }
        .normalized()
    }
}

/// UI → runtime commands controlling a deep-research run while it is in Review.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ResearchCommand {
    PauseCountdown {
        session_id: String,
        run_id: String,
    },
    StartNow {
        session_id: String,
        run_id: String,
        config: ResearchLaunchConfig,
    },
    RegeneratePlan {
        session_id: String,
        run_id: String,
        config: ResearchLaunchConfig,
    },
    Cancel {
        session_id: String,
        run_id: String,
    },
}

/// Extracts a clean display hostname from a validated public web URL.
#[must_use]
pub fn source_domain(raw: &str) -> Option<String> {
    if !safe_source_url(raw) {
        return None;
    }
    let tail = raw.split_once("://")?.1;
    let authority = tail.split(['/', '?', '#']).next()?;
    let host = authority.split(':').next()?.trim_end_matches('.');
    let host = host.strip_prefix("www.").unwrap_or(host);
    (!host.is_empty()).then(|| host.to_ascii_lowercase())
}

/// Counts distinct factual bullet points or substantive sentences in a finished finding.
#[must_use]
pub fn count_finding_facts(text: &str) -> u32 {
    let mut bullets = 0u32;
    let mut sentences = 0u32;
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty()
            || trimmed.starts_with('#')
            || trimmed.starts_with("```")
            || trimmed.eq_ignore_ascii_case("sources:")
        {
            continue;
        }
        if trimmed.starts_with(['-', '*', '•']) && trimmed.len() > 16 {
            bullets += 1;
            continue;
        }
        if trimmed.len() > 24 {
            sentences += u32::try_from(
                trimmed
                    .chars()
                    .filter(|ch| matches!(ch, '.' | '!' | '?'))
                    .count(),
            )
            .unwrap_or(1)
            .max(1);
        }
    }
    let total = if bullets > 0 {
        bullets + sentences / 2
    } else {
        sentences
    };
    total.min(999)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::teams::default_team;

    #[test]
    fn preferences_round_trip_and_missing_fields_default() {
        let empty: ResearchPreferences = serde_json::from_str("{}").expect("defaults");
        assert_eq!(empty.default_depth, ResearchDepth::Detailed);
        assert_eq!(empty.team_size, ResearchTeamSize::Auto);
        assert_eq!(empty.helper_mode, ResearchHelperMode::Auto);
        assert_eq!(empty.countdown_secs, Some(10));

        let custom = ResearchPreferences {
            default_depth: ResearchDepth::VeryDetailed,
            team_size: ResearchTeamSize::Fixed(9),
            helper_mode: ResearchHelperMode::Selected,
            selected_helpers: vec!["priya".into(), "priya".into(), "angle:skeptic".into()],
            countdown_secs: Some(1),
        }
        .normalized();
        assert_eq!(custom.team_size, ResearchTeamSize::Fixed(6));
        assert_eq!(custom.countdown_secs, Some(3));
        assert_eq!(custom.selected_helpers, ["priya", "angle:skeptic"]);
        let json = serde_json::to_string(&custom).expect("serialize");
        let back: ResearchPreferences = serde_json::from_str(&json).expect("deserialize");
        assert_eq!(back, custom);
    }

    #[test]
    fn available_helpers_merges_angles_and_active_non_conductor_team_members() {
        let mut team = default_team();
        assert!(team.iter().any(|m| m.conductor));
        if let Some(morgan) = team.iter_mut().find(|m| m.id == "morgan") {
            morgan.active = false;
        }
        let helpers = available_research_helpers(&team);
        let ids: Vec<&str> = helpers.iter().map(|h| h.badge.id.as_str()).collect();
        assert!(ids.contains(&"angle:fact_checker"));
        assert!(ids.contains(&"angle:skeptic"));
        assert!(ids.contains(&"priya"));
        assert!(!ids.contains(&"morgan"), "inactive member excluded");
        let conductor_id = team.iter().find(|m| m.conductor).unwrap().id.as_str();
        assert!(!ids.contains(&conductor_id), "conductor excluded");
    }

    #[test]
    fn pick_helpers_honors_hints_and_distributes_distinct_lenses() {
        let team = default_team();
        let available = available_research_helpers(&team);
        let goals = vec![
            ParsedResearchGoal {
                index: 0,
                kind: crate::ResearchGoalKind::Research,
                text: "Check efficiency numbers".into(),
                helper_hint: Some("priya".into()),
            },
            ParsedResearchGoal {
                index: 1,
                kind: crate::ResearchGoalKind::Research,
                text: "Check risks and limits".into(),
                helper_hint: None,
            },
            ParsedResearchGoal {
                index: 2,
                kind: crate::ResearchGoalKind::Research,
                text: "Check real costs".into(),
                helper_hint: None,
            },
        ];
        let assigned = pick_helpers_for_goals(
            &goals,
            &available,
            ResearchHelperMode::Auto,
            &[],
            ResearchTeamSize::Fixed(3),
            ResearchDepth::Detailed,
        );
        assert_eq!(assigned[0].as_ref().unwrap().id, "priya");
        let distinct: HashSet<&str> = assigned
            .iter()
            .filter_map(|b| b.as_ref().map(|b| b.id.as_str()))
            .collect();
        assert_eq!(distinct.len(), 3);
    }

    #[test]
    fn source_domain_cleans_www_and_rejects_unsafe_urls() {
        assert_eq!(
            source_domain("https://www.energy.gov/heat-pumps?x=1"),
            Some("energy.gov".into())
        );
        assert_eq!(
            source_domain("https://iea.org/reports/2026"),
            Some("iea.org".into())
        );
        assert_eq!(source_domain("http://localhost:8080/x"), None);
        assert_eq!(source_domain("javascript:alert(1)"), None);
    }
}
