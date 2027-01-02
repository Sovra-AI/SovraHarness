//! Multi-perspective research preferences, helpers (angles & saved team members),
//! review countdown, launch configuration, and live site/domain helpers.

use std::collections::HashSet;

use serde::{Deserialize, Serialize};

use super::{ResearchDepth, safe_source_url};
use crate::teams::TeamMember;

impl ResearchDepth {
    /// Target for a new plan. Changing parallelism must never drop questions.
    #[must_use]
    pub fn planned_questions(self) -> usize {
        match self {
            Self::Short => 2,
            Self::Detailed => 3,
            Self::VeryDetailed => 5,
        }
    }
}

/// How many questions can be researched at once.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ResearchTeamSize {
    /// Use the default concurrency limit.
    #[default]
    Auto,
    /// Maximum number of simultaneous questions, clamped to `1..=6`.
    Fixed(u8),
}

impl ResearchTeamSize {
    pub const MIN: u8 = 1;
    pub const MAX: u8 = 6;
    pub const PRESETS: [Self; 7] = [
        Self::Auto,
        Self::Fixed(1),
        Self::Fixed(2),
        Self::Fixed(3),
        Self::Fixed(4),
        Self::Fixed(5),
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
        match self.normalized() {
            Self::Auto => "Auto",
            Self::Fixed(1) => "1",
            Self::Fixed(2) => "2",
            Self::Fixed(3) => "3",
            Self::Fixed(4) => "4",
            Self::Fixed(5) => "5",
            Self::Fixed(_) => "6",
        }
    }

    /// Explain the limit separately from the number of questions on the plan.
    #[must_use]
    pub fn summary_hint(self) -> &'static str {
        match self.normalized() {
            Self::Auto => "Sovra checks up to 4 questions at once.",
            Self::Fixed(1) => "Check 1 question at a time.",
            Self::Fixed(2) => "Check up to 2 questions at once.",
            Self::Fixed(3) => "Check up to 3 questions at once.",
            Self::Fixed(4) => "Check up to 4 questions at once.",
            Self::Fixed(5) => "Check up to 5 questions at once.",
            Self::Fixed(_) => "Check up to 6 questions at once.",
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
    /// `Some(60)` is the default, `Some(0)` starts immediately, and `None` always pauses.
    #[serde(default = "default_countdown_secs")]
    pub countdown_secs: Option<u8>,
}

#[expect(
    clippy::unnecessary_wraps,
    reason = "serde default for Option<u8> must return Option<u8>"
)]
const fn default_countdown_secs() -> Option<u8> {
    Some(60)
}

impl Default for ResearchPreferences {
    fn default() -> Self {
        Self {
            default_depth: ResearchDepth::Detailed,
            team_size: ResearchTeamSize::Auto,
            helper_mode: ResearchHelperMode::Auto,
            selected_helpers: Vec::new(),
            countdown_secs: default_countdown_secs(),
        }
    }
}

impl ResearchPreferences {
    /// Review timer choices shared by Settings and the plan review card.
    pub const COUNTDOWN_PRESETS: [Option<u8>; 6] = [
        default_countdown_secs(),
        Some(20),
        Some(10),
        Some(5),
        None,
        Some(0),
    ];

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
            Some(60) => "60s",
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

/// The planner can choose from every built-in angle, even for a short report.
/// A saved helper's perspective is only shared if the person picks that helper.
#[must_use]
pub fn active_research_helper_pool<'a>(
    available: &'a [ResearchHelperProfile],
    mode: ResearchHelperMode,
    selected: &[String],
) -> Vec<&'a ResearchHelperProfile> {
    helper_pool(available, mode, selected, |profile| &profile.badge)
}

// The planner has full profiles, but a preview only has badges. Both must
// respect the same selection and handle deleted or inactive helpers alike.
fn helper_pool<'a, T>(
    available: &'a [T],
    mode: ResearchHelperMode,
    selected: &[String],
    badge: impl Fn(&T) -> &ResearchHelperBadge,
) -> Vec<&'a T> {
    if mode == ResearchHelperMode::Selected {
        let chosen: Vec<_> = selected
            .iter()
            .filter_map(|id| available.iter().find(|h| badge(h).id == *id))
            .collect();
        if !chosen.is_empty() {
            return chosen;
        }
    }
    available
        .iter()
        .filter(|h| badge(h).origin == ResearchHelperOrigin::ResearchAngle)
        .collect()
}

/// Assign the same perspectives for plan review and execution. Prefer a
/// valid planner suggestion, then a matching topic, then the least used
/// helper. A revised question can have no suggestion yet.
#[must_use]
pub fn pick_helpers_for_goals<'a>(
    goals: impl Iterator<Item = (&'a str, Option<&'a str>)>,
    available: &[ResearchHelperBadge],
    mode: ResearchHelperMode,
    selected: &[String],
) -> Vec<Option<ResearchHelperBadge>> {
    let pool = helper_pool(available, mode, selected, |badge| badge);
    let mut assignments = vec![0usize; pool.len()];
    goals
        .map(|(question, hint)| {
            let suggested = hint.and_then(|id| {
                let id = id.trim();
                pool.iter()
                    .position(|h| h.id.eq_ignore_ascii_case(id))
                    .or_else(|| {
                        // Some planners omit the built-in "angle:" prefix.
                        pool.iter().position(|h| {
                            h.origin == ResearchHelperOrigin::ResearchAngle
                                && h.id
                                    .strip_prefix("angle:")
                                    .is_some_and(|name| name.eq_ignore_ascii_case(id))
                        })
                    })
            });
            let index = suggested.or_else(|| {
                let words: Vec<_> = question
                    .split(|c: char| !c.is_alphanumeric())
                    .filter(|word| !word.is_empty())
                    .collect();
                (0..pool.len()).min_by_key(|&i| {
                    let score = topic_score(&words, pool[i]);
                    (std::cmp::Reverse(score), assignments[i])
                })
            })?;
            assignments[index] += 1;
            Some(pool[index].clone())
        })
        .collect()
}

// Local fallback for planners that skip the optional helper tag. Use whole
// words so “history” matches, while “costume” never indicates a price.
fn topic_score(words: &[&str], helper: &ResearchHelperBadge) -> usize {
    let keywords = match helper.id.as_str() {
        "angle:fact_checker" => {
            "official figures data statistics evidence dates specifications sources"
        }
        "angle:skeptic" => {
            "risk risks caveats limitations disadvantages problems criticism safety pitfalls"
        }
        "angle:strategist" => {
            "compare comparison price prices cost costs fees savings budget benefits alternatives"
        }
        "angle:practitioner" => {
            "setup install installation maintenance experience steps practical implementation"
        }
        "angle:historian" => {
            "history historical timeline milestones background origins changed trends evolution"
        }
        "angle:editor" => "summary summarize summarise synthesis conclusions takeaways",
        _ => helper.role.as_str(),
    };
    let matches = keywords
        .split_whitespace()
        .filter(|term| words.iter().any(|word| word.eq_ignore_ascii_case(term)))
        .count();
    matches
        + usize::from(
            helper.id == "angle:historian"
                && words.windows(2).any(|pair| {
                    pair[0].eq_ignore_ascii_case("over") && pair[1].eq_ignore_ascii_case("time")
                }),
        )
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
        assert_eq!(empty, ResearchPreferences::default());
        assert_eq!(empty.countdown_secs, Some(60));
        assert_eq!(
            ResearchPreferences::countdown_label(empty.countdown_secs),
            "60s"
        );
        for countdown in ResearchPreferences::COUNTDOWN_PRESETS {
            assert_ne!(ResearchPreferences::countdown_label(countdown), "Custom");
            let saved: ResearchPreferences = serde_json::from_value(serde_json::json!({
                "countdown_secs": countdown,
            }))
            .expect("existing preferences");
            assert_eq!(saved.normalized().countdown_secs, countdown);
        }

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
    fn research_depth_sets_scope_independently_of_parallelism() {
        assert_eq!(
            ResearchDepth::ALL.map(ResearchDepth::planned_questions),
            [2, 3, 5]
        );
        assert_eq!(ResearchTeamSize::Auto.max_parallel(), 4);
        for size in ResearchTeamSize::PRESETS {
            assert!(
                size.summary_hint()
                    .contains(&size.max_parallel().to_string())
            );
        }
    }

    #[test]
    fn auto_offers_all_angles_and_matches_missing_or_invalid_hints_to_the_question() {
        let available = available_research_helpers(&default_team());
        let pool = active_research_helper_pool(&available, ResearchHelperMode::Auto, &[]);
        assert_eq!(pool.len(), builtin_research_angles().len());
        assert!(
            pool.iter()
                .all(|h| h.badge.origin == ResearchHelperOrigin::ResearchAngle)
        );
        let badges: Vec<_> = available.into_iter().map(|profile| profile.badge).collect();
        let goals = [
            ("How did heat pumps change over time?", Some("priya")),
            ("Compare equipment prices and tax credits", None),
            ("How to install one in a small space", Some("unknown")),
            ("What are the risks?", None),
            ("Check official performance figures", None),
            ("Compare carbon footprints", Some("fact_checker")),
            (
                "Synthesize practical risks and installation costs",
                Some("ANGLE:EDITOR"),
            ),
        ];
        let assigned =
            pick_helpers_for_goals(goals.into_iter(), &badges, ResearchHelperMode::Auto, &[]);
        let ids: Vec<_> = assigned
            .iter()
            .map(|badge| badge.as_ref().unwrap().id.as_str())
            .collect();
        assert_eq!(
            ids,
            [
                "angle:historian",
                "angle:strategist",
                "angle:practitioner",
                "angle:skeptic",
                "angle:fact_checker",
                "angle:fact_checker",
                "angle:editor"
            ]
        );
    }

    #[test]
    fn picks_are_exclusive_and_unmatched_questions_rotate_between_them() {
        let available = available_research_helpers(&default_team());
        let picks = ["priya".into(), "angle:skeptic".into(), "inactive".into()];
        let pool = active_research_helper_pool(&available, ResearchHelperMode::Selected, &picks);
        assert_eq!(pool.len(), 2);
        let badges: Vec<_> = available.into_iter().map(|profile| profile.badge).collect();
        let goals = [
            ("Compare risks", Some("priya")),
            ("Other findings", Some("angle:editor")),
            ("Another question", None),
        ];

        let selected = pick_helpers_for_goals(
            goals.into_iter(),
            &badges,
            ResearchHelperMode::Selected,
            &picks,
        );
        let ids: Vec<_> = selected
            .iter()
            .map(|badge| badge.as_ref().unwrap().id.as_str())
            .collect();
        assert_eq!(ids, ["priya", "angle:skeptic", "priya"]);
    }

    #[test]
    fn stale_choices_can_only_fall_back_to_builtin_angles() {
        let available = available_research_helpers(&default_team());
        let stale = ["inactive".into()];
        let mode = ResearchHelperMode::Selected;
        let pool = active_research_helper_pool(&available, mode, &stale);
        assert_eq!(pool.len(), builtin_research_angles().len());
        let goals = [("Inspect costs", Some("priya"))];
        let badges: Vec<_> = available.into_iter().map(|profile| profile.badge).collect();
        let assigned = pick_helpers_for_goals(goals.into_iter(), &badges, mode, &stale);
        assert_eq!(assigned[0].as_ref().unwrap().id, "angle:strategist");
        assert_eq!(
            pick_helpers_for_goals(goals.into_iter(), &[], mode, &stale),
            [None]
        );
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
