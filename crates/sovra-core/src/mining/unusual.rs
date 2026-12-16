//! An activity that fails beside work that succeeds. The measure is how far
//! its failure share sits above the rest. A single miss, or a small gap under
//! the floor, is not reported.

use std::collections::BTreeMap;

use super::{Floor, Outcome, Ratio};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct UnusualFound {
    pub(crate) activity: String,
    pub(crate) contrast: Ratio,
}

pub(crate) fn mine(rows: &[(String, Outcome)], floor: Floor) -> Vec<UnusualFound> {
    let mut totals: BTreeMap<&str, (u64, u64)> = BTreeMap::new();
    for (activity, outcome) in rows {
        let decided = match outcome {
            Outcome::Success | Outcome::Verified => Some(false),
            Outcome::Failure => Some(true),
            Outcome::Unknown => None,
        };
        let Some(failed) = decided else {
            continue;
        };
        let entry = totals.entry(activity.as_str()).or_default();
        entry.0 += 1;
        if failed {
            entry.1 += 1;
        }
    }
    let mut found = Vec::new();
    for (activity, (decided, failed)) in &totals {
        let rest_decided: u64 = totals
            .iter()
            .filter(|(name, _)| *name != activity)
            .map(|(_, (count, _))| *count)
            .sum();
        let rest_failed: u64 = totals
            .iter()
            .filter(|(name, _)| *name != activity)
            .map(|(_, (_, count))| *count)
            .sum();
        let Some(contrast) = contrast(*failed, *decided, rest_failed, rest_decided, floor) else {
            continue;
        };
        found.push(UnusualFound {
            activity: (*activity).to_owned(),
            contrast,
        });
    }
    found.sort_by(|left, right| left.activity.cmp(&right.activity));
    found
}

fn contrast(
    failed: u64,
    decided: u64,
    rest_failed: u64,
    rest_decided: u64,
    floor: Floor,
) -> Option<Ratio> {
    if decided < floor.min_count || rest_decided < floor.min_count {
        return None;
    }
    let left = u128::from(failed) * u128::from(rest_decided);
    let right = u128::from(rest_failed) * u128::from(decided);
    if left <= right {
        return None;
    }
    let difference = left - right;
    let denominator = u128::from(decided) * u128::from(rest_decided);
    if difference * u128::from(floor.ratio.denominator)
        < u128::from(floor.ratio.numerator) * denominator
    {
        return None;
    }
    Ratio::try_new(difference, denominator)
}
