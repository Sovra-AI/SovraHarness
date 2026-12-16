//! PrefixSpan-style sequential patterns. A later step may have other steps
//! between it and the previous one. Order is part of the pattern: the reverse
//! is a different pattern, and a pair that occurs in both orders is not reported
//! as one ordered sequence.

use std::collections::{BTreeMap, BTreeSet};

use super::{Floor, Ratio};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SequencePattern {
    pub(crate) steps: Vec<String>,
    pub(crate) support: Ratio,
}

/// Longest patterns considered. Longer traces still contribute their shorter
/// subsequences; the cap keeps discovery bounded.
const MAX_STEPS: usize = 4;

pub(crate) fn mine(sequences: &[Vec<String>], floor: Floor) -> Vec<SequencePattern> {
    let total = u64::try_from(sequences.len()).unwrap_or(0);
    if total == 0 {
        return Vec::new();
    }
    let mut found = Vec::new();
    grow(&[], sequences, total, floor, &mut found);
    found.sort_by(|left, right| left.steps.cmp(&right.steps));
    found.dedup();
    found
}

fn grow(
    prefix: &[String],
    projected: &[Vec<String>],
    total: u64,
    floor: Floor,
    found: &mut Vec<SequencePattern>,
) {
    if prefix.len() >= MAX_STEPS {
        return;
    }
    let mut counts: BTreeMap<String, u64> = BTreeMap::new();
    for sequence in projected {
        let mut seen = BTreeSet::new();
        for step in sequence {
            if seen.insert(step.clone()) {
                *counts.entry(step.clone()).or_default() += 1;
            }
        }
    }
    let mut items: Vec<(String, u64)> = counts
        .into_iter()
        .filter(|(_, count)| frequent(*count, total, floor))
        .collect();
    items.sort_by(|left, right| left.0.cmp(&right.0));
    for (item, count) in items {
        let mut steps = prefix.to_vec();
        steps.push(item.clone());
        if steps.len() >= 2 {
            found.push(SequencePattern {
                steps: steps.clone(),
                support: Ratio::new(count, total),
            });
        }
        let mut next = Vec::new();
        for sequence in projected {
            if let Some(position) = sequence.iter().position(|step| step == &item) {
                let suffix = sequence[position + 1..].to_vec();
                if !suffix.is_empty() {
                    next.push(suffix);
                }
            }
        }
        if !next.is_empty() {
            grow(&steps, &next, total, floor, found);
        }
    }
}

fn frequent(count: u64, total: u64, floor: Floor) -> bool {
    count >= floor.min_count
        && u128::from(count) * u128::from(floor.ratio.denominator)
            >= u128::from(floor.ratio.numerator) * u128::from(total)
}
