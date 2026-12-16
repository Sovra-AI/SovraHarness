//! Whether an activity keeps happening, has changed direction, or has gone
//! quiet beside newer work. Time is taken from the observations. Nothing here
//! reads a clock.

use std::collections::{BTreeMap, BTreeSet};

use super::{Floor, Outcome, Ratio};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Stamp {
    pub(crate) activity: String,
    pub(crate) at_ms: u64,
    pub(crate) outcome: Outcome,
    pub(crate) run_end: u64,
    pub(crate) run_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum RhythmFound {
    Recurs { activity: String, measure: Ratio },
    Changed { activity: String, measure: Ratio },
    OutOfDate { activity: String, measure: Ratio },
}

pub(crate) fn mine(stamps: &[Stamp], floor: Floor) -> Vec<RhythmFound> {
    let mut by_activity: BTreeMap<&str, Vec<&Stamp>> = BTreeMap::new();
    let mut runs = BTreeSet::new();
    for stamp in stamps {
        runs.insert(stamp.run_id.as_str());
        by_activity
            .entry(stamp.activity.as_str())
            .or_default()
            .push(stamp);
    }
    let total = u64::try_from(runs.len()).unwrap_or(0);
    let mut found = Vec::new();
    for (activity, rows) in &by_activity {
        let mut seen_runs = BTreeSet::new();
        for row in rows {
            seen_runs.insert(row.run_id.as_str());
        }
        let count = u64::try_from(seen_runs.len()).unwrap_or(0);
        if super::meets(count, total, floor) {
            found.push(RhythmFound::Recurs {
                activity: (*activity).to_owned(),
                measure: Ratio::new(count, total),
            });
        }
        if let Some(measure) = changes(rows, floor) {
            found.push(RhythmFound::Changed {
                activity: (*activity).to_owned(),
                measure,
            });
        }
    }
    if let Some(quiet) = gone_quiet(&by_activity, floor) {
        found.extend(quiet);
    }
    found.sort_by(|left, right| rhythm_key(left).cmp(&rhythm_key(right)));
    found
}

fn changes(rows: &[&Stamp], floor: Floor) -> Option<Ratio> {
    let mut ordered = rows.to_vec();
    ordered.sort_by(|left, right| {
        (left.at_ms, left.run_id.as_str()).cmp(&(right.at_ms, right.run_id.as_str()))
    });
    let mut previous: Option<bool> = None;
    let mut comparisons = 0_u64;
    let mut flips = 0_u64;
    for row in ordered {
        let Some(failed) = decided(row.outcome) else {
            continue;
        };
        if let Some(before) = previous
            && before != failed
        {
            comparisons += 1;
            flips += 1;
        } else if previous.is_some() {
            comparisons += 1;
        }
        previous = Some(failed);
    }
    if super::meets(flips, comparisons, floor) {
        Some(Ratio::new(flips, comparisons))
    } else {
        None
    }
}

fn gone_quiet(by_activity: &BTreeMap<&str, Vec<&Stamp>>, floor: Floor) -> Option<Vec<RhythmFound>> {
    let mut ends = Vec::new();
    for rows in by_activity.values() {
        for row in rows {
            ends.push(row.run_end);
        }
    }
    let earliest = *ends.iter().min()?;
    let latest = *ends.iter().max()?;
    let span = latest.saturating_sub(earliest);
    if span == 0 {
        return None;
    }
    let mut found = Vec::new();
    for (activity, rows) in by_activity {
        let mut runs = BTreeSet::new();
        let mut last = 0_u64;
        for row in rows {
            runs.insert(row.run_id.as_str());
            last = last.max(row.run_end);
        }
        let run_count = u64::try_from(runs.len()).unwrap_or(0);
        if run_count < floor.min_count || last >= latest {
            continue;
        }
        let age = latest - last;
        if !super::ratio_at_least(age, span, floor.ratio) {
            continue;
        }
        found.push(RhythmFound::OutOfDate {
            activity: (*activity).to_owned(),
            measure: Ratio::new(age, span),
        });
    }
    Some(found)
}

fn decided(outcome: Outcome) -> Option<bool> {
    match outcome {
        Outcome::Success | Outcome::Verified => Some(false),
        Outcome::Failure => Some(true),
        Outcome::Unknown => None,
    }
}

fn rhythm_key(found: &RhythmFound) -> (u8, &str) {
    match found {
        RhythmFound::Recurs { activity, .. } => (0, activity.as_str()),
        RhythmFound::Changed { activity, .. } => (1, activity.as_str()),
        RhythmFound::OutOfDate { activity, .. } => (2, activity.as_str()),
    }
}
