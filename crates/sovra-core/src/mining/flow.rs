//! The usual order of a piece of work, who did each step, which steps connect,
//! and which step sits in the middle of more connections. Gaps are allowed.
//! A pair that happens in both orders is not a flow.

use std::collections::{BTreeMap, BTreeSet};

use super::{Floor, Ratio};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FlowFound {
    pub(crate) steps: Vec<String>,
    pub(crate) actors: Vec<String>,
    pub(crate) connections: Vec<(String, String)>,
    pub(crate) middle: Option<String>,
    pub(crate) middle_links: u64,
    pub(crate) support: Ratio,
}

/// `runs` are `(activity, who)` in time order.
pub(crate) fn mine(runs: &[Vec<(String, String)>], floor: Floor) -> Vec<FlowFound> {
    let sequences: Vec<Vec<String>> = runs
        .iter()
        .map(|run| run.iter().map(|(activity, _)| activity.clone()).collect())
        .collect();
    let patterns = super::sequence::mine(&sequences, floor);
    let maximal: Vec<_> = patterns
        .iter()
        .filter(|pattern| {
            !patterns.iter().any(|other| {
                other.steps.len() > pattern.steps.len()
                    && contains_steps(&other.steps, &pattern.steps)
            })
        })
        .collect();
    let mut found = Vec::new();
    for pattern in maximal {
        let supporting: Vec<_> = runs
            .iter()
            .filter(|run| {
                contains_steps(
                    &run.iter()
                        .map(|(activity, _)| activity.clone())
                        .collect::<Vec<_>>(),
                    &pattern.steps,
                )
            })
            .collect();
        if supporting.is_empty() {
            continue;
        }
        let actors = actors_of(&supporting, &pattern.steps);
        let connections: Vec<(String, String)> = pattern
            .steps
            .windows(2)
            .map(|pair| (pair[0].clone(), pair[1].clone()))
            .collect();
        let (middle, middle_links) = middle_of(&connections);
        found.push(FlowFound {
            steps: pattern.steps.clone(),
            actors,
            connections,
            middle,
            middle_links,
            support: pattern.support,
        });
    }
    found.sort_by(|left, right| left.steps.cmp(&right.steps));
    found
}

fn contains_steps(sequence: &[String], pattern: &[String]) -> bool {
    let mut pattern = pattern.iter();
    let mut next = pattern.next();
    for step in sequence {
        if next.is_some_and(|wanted| wanted == step) {
            next = pattern.next();
        }
    }
    next.is_none()
}

fn actors_of(runs: &[&Vec<(String, String)>], steps: &[String]) -> Vec<String> {
    let mut per_step: Vec<BTreeSet<String>> = vec![BTreeSet::new(); steps.len()];
    for run in runs {
        let mut start = 0_usize;
        for (index, step) in steps.iter().enumerate() {
            let Some(found) = run[start..]
                .iter()
                .position(|(activity, _)| activity == step)
            else {
                break;
            };
            per_step[index].insert(run[start + found].1.clone());
            start += found + 1;
        }
    }
    per_step
        .into_iter()
        .map(|names| {
            if names.is_empty() {
                "you".to_owned()
            } else {
                names.into_iter().collect::<Vec<_>>().join(" and ")
            }
        })
        .collect()
}

fn middle_of(connections: &[(String, String)]) -> (Option<String>, u64) {
    let mut degree: BTreeMap<&str, u64> = BTreeMap::new();
    for (left, right) in connections {
        *degree.entry(left.as_str()).or_default() += 1;
        *degree.entry(right.as_str()).or_default() += 1;
    }
    let mut best: Option<(&str, u64)> = None;
    let mut tied = false;
    for (name, links) in degree {
        match best {
            Some((_, count)) if links > count => {
                best = Some((name, links));
                tied = false;
            }
            Some((_, count)) if links == count => tied = true,
            None => best = Some((name, links)),
            Some(_) => {}
        }
    }
    match best {
        Some((name, links)) if !tied && links >= 2 => (Some(name.to_owned()), links),
        _ => (None, 0),
    }
}
