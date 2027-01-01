//! Offers drawn from the same history. A helper stays a suggestion until the
//! person confirms it. A recommendation and a teaching label do not teach a
//! model and do not leave the computer.

use std::collections::BTreeMap;

use super::{MiningError, Observation, Outcome, Ratio};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HelperProposal {
    pub name: String,
    pub title: String,
    pub description: String,
    pub example: String,
    pub observation_ids: Vec<String>,
    pub confirmed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TryFirst {
    pub helper: String,
    pub succeeded: u64,
    pub failed: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TeachingMark {
    Ready,
    Weak,
    OutOfDate,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TeachingLabel {
    pub source_id: String,
    pub mark: TeachingMark,
    pub measure: Ratio,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SuggestionEffects {
    pub starts_training: bool,
    pub leaves_computer: bool,
}

impl SuggestionEffects {
    pub(crate) const LOCAL: Self = Self {
        starts_training: false,
        leaves_computer: false,
    };
}

pub(crate) fn proposal_from_steps(
    steps: &[String],
    observation_ids: Vec<String>,
) -> Option<HelperProposal> {
    if steps.len() < 2 {
        return None;
    }
    let slug = steps.join("-");
    let mut name = format!("helper-{slug}");
    if name.len() > 64 {
        name.truncate(64);
        name.truncate(name.trim_end_matches('-').len());
    }
    if !crate::skills::valid_name(&name) {
        return None;
    }
    let plain: Vec<String> = steps.iter().map(|step| super::plain(step)).collect();
    let title = format!("Help with {}", plain.join(", then "));
    let description = format!(
        "When {} happens, continue with {}. You choose when to use it.",
        plain[0],
        plain[1..].join(", then ")
    );
    let example = format!("/{name} Continue from my {}", steps[0]);
    Some(HelperProposal {
        name,
        title,
        description,
        example,
        observation_ids,
        confirmed: false,
    })
}

pub(crate) fn try_first(observations: &[Observation], helpers: &[String]) -> Option<TryFirst> {
    let mut scores: BTreeMap<&str, (u64, u64)> = BTreeMap::new();
    for name in helpers {
        scores.entry(name.as_str()).or_insert((0, 0));
    }
    for observation in observations {
        if !super::usable(observation) {
            continue;
        }
        let Some(entry) = scores.get_mut(observation.activity.as_str()) else {
            continue;
        };
        match observation.outcome {
            Outcome::Success | Outcome::Verified => entry.0 += 1,
            Outcome::Failure => entry.1 += 1,
            Outcome::Unknown => {}
        }
    }
    let mut ranked: Vec<TryFirst> = scores
        .into_iter()
        .filter(|(_, (succeeded, _))| *succeeded > 0)
        .map(|(helper, (succeeded, failed))| TryFirst {
            helper: helper.to_owned(),
            succeeded,
            failed,
        })
        .collect();
    ranked.sort_by(|left, right| {
        right
            .succeeded
            .cmp(&left.succeeded)
            .then(left.failed.cmp(&right.failed))
            .then(left.helper.cmp(&right.helper))
    });
    let best = ranked.first()?;
    let runner = ranked.get(1).map_or(0, |item| item.succeeded);
    if best.succeeded > runner {
        Some(best.clone())
    } else {
        None
    }
}

#[must_use]
pub fn try_first_sentence(choice: &TryFirst) -> String {
    let times = |count: u64| match count {
        1 => "once".to_owned(),
        count => format!("{count} times"),
    };
    let failed = match choice.failed {
        0 => "never failed".to_owned(),
        count => format!("failed {}", times(count)),
    };
    format!(
        "Try {} first. It succeeded {} and {failed}.",
        choice.helper,
        times(choice.succeeded)
    )
}

pub(crate) fn teaching_labels(observations: &[Observation]) -> Vec<TeachingLabel> {
    let mut by_source: BTreeMap<&str, Vec<&Observation>> = BTreeMap::new();
    let mut run_ends: BTreeMap<&str, u64> = BTreeMap::new();
    for observation in observations {
        if !super::usable(observation) {
            continue;
        }
        let end = run_ends.entry(observation.run_id.as_str()).or_default();
        *end = (*end).max(observation.at_ms);
        for source in &observation.source_refs {
            by_source
                .entry(source.id.as_str())
                .or_default()
                .push(observation);
        }
    }
    let Some((earliest, latest)) = run_span(&run_ends) else {
        return Vec::new();
    };
    let span = latest.saturating_sub(earliest);
    let mut labels = Vec::new();
    for (source_id, rows) in by_source {
        let mut succeeded = 0_u64;
        let mut failed = 0_u64;
        let mut last = 0_u64;
        for row in &rows {
            last = last.max(*run_ends.get(row.run_id.as_str()).unwrap_or(&row.at_ms));
            match row.outcome {
                Outcome::Success | Outcome::Verified => succeeded += 1,
                Outcome::Failure => failed += 1,
                Outcome::Unknown => {}
            }
        }
        let stale = span > 0
            && last < latest
            && super::ratio_at_least(latest - last, span, Ratio::new(1, 2));
        let mark = if stale {
            Some((TeachingMark::OutOfDate, Ratio::new(latest - last, span)))
        } else if failed > succeeded && failed >= 1 {
            Some((
                TeachingMark::Weak,
                Ratio::new(failed, failed + succeeded.max(1)),
            ))
        } else if succeeded >= 2 && succeeded > failed {
            Some((
                TeachingMark::Ready,
                Ratio::new(succeeded, succeeded + failed),
            ))
        } else {
            None
        };
        if let Some((mark, measure)) = mark {
            labels.push(TeachingLabel {
                source_id: source_id.to_owned(),
                mark,
                measure,
            });
        }
    }
    labels.sort_by(|left, right| left.source_id.cmp(&right.source_id));
    labels
}

#[must_use]
pub fn teaching_sentence(label: &TeachingLabel) -> String {
    let source = &label.source_id;
    match label.mark {
        TeachingMark::Ready => {
            format!("{source} is ready to teach. Nothing starts until you teach it yourself.")
        }
        TeachingMark::Weak => {
            format!(
                "{source} needs more care before teaching: it failed more often than it worked."
            )
        }
        TeachingMark::OutOfDate => {
            format!("{source} is out of date for teaching: you have done newer work since.")
        }
    }
}

pub fn skill_from_confirmed(
    proposal: &HelperProposal,
) -> Result<crate::skills::Skill, MiningError> {
    if !proposal.confirmed {
        return Err(MiningError::NotASkill);
    }
    let mut title = proposal.title.clone();
    if title.chars().count() > 128 {
        title = title.chars().take(128).collect();
    }
    Ok(crate::skills::Skill {
        name: proposal.name.clone(),
        title,
        description: proposal.description.clone(),
        category: "Helpers".into(),
        aliases: Vec::new(),
        kind: crate::skills::SkillKind::Procedure,
        instructions: proposal.description.clone(),
        tools: Vec::new(),
        argument_hint: String::new(),
        requires_input: false,
        enabled: true,
        auto_apply: false,
        builtin: false,
        license: None,
        compatibility: None,
        metadata: BTreeMap::from([(
            crate::skills::EXAMPLE_METADATA_KEY.to_owned(),
            proposal.example.clone(),
        )]),
    })
}

/// Inserts a confirmed helper. An unconfirmed proposal is refused and the
/// catalogue is left unchanged. This does not write a memory fact.
pub fn insert_confirmed(
    catalog: &mut crate::skills::SkillCatalog,
    proposal: &HelperProposal,
) -> Result<(), MiningError> {
    let skill = skill_from_confirmed(proposal)?;
    if catalog.find(&skill.name).is_some() {
        return Err(MiningError::Invalid(
            "That helper is already available.".into(),
        ));
    }
    let mut skills = catalog.skills().to_vec();
    skills.push(skill);
    *catalog =
        crate::skills::SkillCatalog::new(skills).map_err(|error| MiningError::Invalid(error.0))?;
    Ok(())
}

fn run_span(run_ends: &BTreeMap<&str, u64>) -> Option<(u64, u64)> {
    let mut ends = run_ends.values().copied();
    let first = ends.next()?;
    let mut earliest = first;
    let mut latest = first;
    for end in ends {
        earliest = earliest.min(end);
        latest = latest.max(end);
    }
    Some((earliest, latest))
}
