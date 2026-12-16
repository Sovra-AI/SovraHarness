//! Groups of activities that keep showing up together. Similarity is the
//! share of runs that contain both activities. This is not a clustering paper:
//! a pair below the floor is left out, and the group is the activities joined
//! by pairs that meet it.

use std::collections::{BTreeMap, BTreeSet};

use super::{Floor, Ratio};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct GroupFound {
    pub(crate) members: Vec<String>,
    pub(crate) similarity: Ratio,
}

pub(crate) fn mine(transactions: &[BTreeSet<String>], floor: Floor) -> Vec<GroupFound> {
    let mut runs: BTreeMap<&str, BTreeSet<usize>> = BTreeMap::new();
    for (index, transaction) in transactions.iter().enumerate() {
        for item in transaction {
            runs.entry(item.as_str()).or_default().insert(index);
        }
    }
    let activities: Vec<String> = runs.keys().map(|name| (*name).to_owned()).collect();
    let mut parent: BTreeMap<String, String> = activities
        .iter()
        .map(|name| (name.clone(), name.clone()))
        .collect();
    let mut edges: BTreeMap<(String, String), Ratio> = BTreeMap::new();
    for (left_index, left) in activities.iter().enumerate() {
        for right in activities.iter().skip(left_index + 1) {
            let left_runs = &runs[left.as_str()];
            let right_runs = &runs[right.as_str()];
            let intersection =
                u64::try_from(left_runs.intersection(right_runs).count()).unwrap_or(0);
            let union = u64::try_from(left_runs.union(right_runs).count()).unwrap_or(0);
            if !super::meets(intersection, union, floor) {
                continue;
            }
            edges.insert(
                (left.clone(), right.clone()),
                Ratio::new(intersection, union),
            );
            unite(&mut parent, left, right);
        }
    }
    let mut grouped: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for activity in &activities {
        let root = find(&mut parent, activity);
        grouped.entry(root).or_default().insert(activity.clone());
    }
    let mut found = Vec::new();
    for members_set in grouped.into_values() {
        if members_set.len() < 2 {
            continue;
        }
        let mut weakest: Option<Ratio> = None;
        for ((left, right), similarity) in &edges {
            if members_set.contains(left) && members_set.contains(right) {
                weakest = Some(weaker(weakest, *similarity));
            }
        }
        let Some(similarity) = weakest else {
            continue;
        };
        let mut members: Vec<String> = members_set.into_iter().collect();
        members.sort();
        found.push(GroupFound {
            members,
            similarity,
        });
    }
    found.sort_by(|left, right| left.members.cmp(&right.members));
    found
}

fn weaker(current: Option<Ratio>, next: Ratio) -> Ratio {
    match current {
        Some(current)
            if u128::from(current.numerator) * u128::from(next.denominator)
                <= u128::from(next.numerator) * u128::from(current.denominator) =>
        {
            current
        }
        _ => next,
    }
}

fn find(parent: &mut BTreeMap<String, String>, name: &str) -> String {
    let mut current = name.to_owned();
    while parent.get(&current).is_some_and(|next| next != &current) {
        let Some(next) = parent.get(&current).cloned() else {
            break;
        };
        current = next;
    }
    let root = current;
    let mut current = name.to_owned();
    while current != root {
        let Some(next) = parent.insert(current.clone(), root.clone()) else {
            break;
        };
        current = next;
    }
    root
}

fn unite(parent: &mut BTreeMap<String, String>, left: &str, right: &str) {
    let left_root = find(parent, left);
    let right_root = find(parent, right);
    if left_root != right_root {
        parent.insert(right_root, left_root);
    }
}
