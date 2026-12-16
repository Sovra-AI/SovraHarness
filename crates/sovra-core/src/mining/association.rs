//! Apriori association rules. Itemsets are unordered: a pair that only co-occurs
//! is a set, never a sequence.

use std::collections::{BTreeMap, BTreeSet};

use super::{Floor, Ratio};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AssociationRule {
    pub(crate) antecedent: Vec<String>,
    pub(crate) consequent: String,
    pub(crate) support: Ratio,
    pub(crate) confidence: Ratio,
    pub(crate) lift: Ratio,
}

/// Frequent pairs and the one-item rules they support. Itemsets below `floor`
/// are not returned.
pub(crate) fn mine(transactions: &[BTreeSet<String>], floor: Floor) -> Vec<AssociationRule> {
    let total = u64::try_from(transactions.len()).unwrap_or(u64::MAX);
    if total == 0 {
        return Vec::new();
    }
    let mut single: BTreeMap<String, u64> = BTreeMap::new();
    for transaction in transactions {
        for item in transaction {
            *single.entry(item.clone()).or_default() += 1;
        }
    }
    let frequent_items: Vec<String> = single
        .iter()
        .filter(|(_, count)| frequent(**count, total, floor))
        .map(|(item, _)| item.clone())
        .collect();

    let mut rules = Vec::new();
    for (left_index, left) in frequent_items.iter().enumerate() {
        for right in frequent_items.iter().skip(left_index + 1) {
            let pair_count = transactions
                .iter()
                .filter(|transaction| transaction.contains(left) && transaction.contains(right))
                .count();
            let Some(pair_count) = u64::try_from(pair_count).ok() else {
                continue;
            };
            if !frequent(pair_count, total, floor) {
                continue;
            }
            for (antecedent, consequent) in [(left, right), (right, left)] {
                let Some(count_antecedent) = single.get(antecedent).copied() else {
                    continue;
                };
                let Some(count_consequent) = single.get(consequent).copied() else {
                    continue;
                };
                let Some(lift) = Ratio::try_new(
                    u128::from(pair_count) * u128::from(total),
                    u128::from(count_antecedent) * u128::from(count_consequent),
                ) else {
                    continue;
                };
                rules.push(AssociationRule {
                    antecedent: vec![antecedent.clone()],
                    consequent: consequent.clone(),
                    support: Ratio::new(pair_count, total),
                    confidence: Ratio::new(pair_count, count_antecedent),
                    lift,
                });
            }
        }
    }
    rules.sort_by(|left, right| {
        (&left.antecedent, &left.consequent).cmp(&(&right.antecedent, &right.consequent))
    });
    rules
}

fn frequent(count: u64, total: u64, floor: Floor) -> bool {
    count >= floor.min_count
        && u128::from(count) * u128::from(floor.ratio.denominator)
            >= u128::from(floor.ratio.numerator) * u128::from(total)
}
