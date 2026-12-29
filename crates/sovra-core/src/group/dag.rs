//! Causal ordering for signed, hash-linked logs (shared knowledge uses it).
//!
//! Each node names its own previous operation (`prev`, same author, `seq - 1`) and any
//! other operations it had seen (`deps`). Given any set of nodes this computes, the
//! same way on every computer: which are forked, which wait for a missing parent,
//! a deterministic causal order, and each node's causal clock (to tell "saw it"
//! from "concurrent").

use std::collections::{BTreeMap, BTreeSet};

use super::keys::{DeviceId, OpHash};
use crate::Timestamp;

/// What the ordering needs to know about one node.
#[derive(Debug, Clone)]
pub(crate) struct DagNode {
    pub(crate) author: DeviceId,
    pub(crate) seq: u64,
    pub(crate) prev: Option<OpHash>,
    pub(crate) deps: Vec<OpHash>,
    pub(crate) at: Timestamp,
}

impl DagNode {
    fn parents(&self) -> impl Iterator<Item = OpHash> + '_ {
        self.prev.iter().copied().chain(self.deps.iter().copied())
    }
}

/// Why a node was set aside by the ordering.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DagReject {
    BrokenChain,
    Forked,
    ParentRejected,
}

#[derive(Debug, Default)]
pub(crate) struct DagOrder {
    /// Ready nodes, parents before children; ties by author clock then hash.
    pub(crate) order: Vec<OpHash>,
    // Valid own-chains are contiguous and forks are excluded before ordering.
    // A device's highest seen sequence therefore represents its entire prefix,
    // avoiding a quadratic collection of hashes for long sharing histories.
    ancestors: BTreeMap<OpHash, BTreeMap<DeviceId, u64>>,
    positions: BTreeMap<OpHash, (DeviceId, u64)>,
    pub(crate) pending: BTreeSet<OpHash>,
    pub(crate) rejected: BTreeMap<OpHash, DagReject>,
    pub(crate) forked: BTreeSet<DeviceId>,
    /// Latest ordered node per author, to chain the next one.
    pub(crate) tips: BTreeMap<DeviceId, (u64, OpHash)>,
}

pub(crate) fn order(nodes: &BTreeMap<OpHash, DagNode>) -> DagOrder {
    let mut out = DagOrder::default();

    for (hash, node) in nodes {
        if node.seq == 0 || (node.seq == 1) != node.prev.is_none() {
            out.rejected.insert(*hash, DagReject::BrokenChain);
        }
    }

    let mut seen: BTreeMap<(DeviceId, u64), OpHash> = BTreeMap::new();
    let mut fork_from: BTreeMap<DeviceId, u64> = BTreeMap::new();
    for (hash, node) in nodes {
        if out.rejected.contains_key(hash) {
            continue;
        }
        if seen.insert((node.author, node.seq), *hash).is_some() {
            let first = fork_from.entry(node.author).or_insert(node.seq);
            *first = (*first).min(node.seq);
        }
    }
    for (hash, node) in nodes {
        if fork_from
            .get(&node.author)
            .is_some_and(|&from| node.seq >= from)
        {
            out.rejected.entry(*hash).or_insert(DagReject::Forked);
        }
    }
    out.forked = fork_from.into_keys().collect();

    let mut waiting: BTreeMap<OpHash, usize> = BTreeMap::new();
    let mut children: BTreeMap<OpHash, Vec<OpHash>> = BTreeMap::new();
    let mut ready: BTreeSet<(Timestamp, OpHash)> = BTreeSet::new();
    for (hash, node) in nodes {
        if out.rejected.contains_key(hash) {
            continue;
        }
        let parents: BTreeSet<OpHash> = node.parents().collect();
        if parents
            .iter()
            .any(|parent| out.rejected.contains_key(parent))
        {
            out.rejected.insert(*hash, DagReject::ParentRejected);
            continue;
        }
        for parent in &parents {
            if nodes.contains_key(parent) {
                children.entry(*parent).or_default().push(*hash);
            }
        }
        if parents.is_empty() {
            ready.insert((node.at, *hash));
        } else {
            waiting.insert(*hash, parents.len());
        }
    }

    // A parent rejected later in the pass above (its own parent was rejected, and
    // it sorts after its child) must still take its descendants with it: otherwise
    // they would wait for ever for history that is never coming.
    let mut stack: Vec<OpHash> = out.rejected.keys().copied().collect();
    while let Some(gone) = stack.pop() {
        for child in children.get(&gone).into_iter().flatten() {
            if waiting.remove(child).is_some() {
                out.rejected.insert(*child, DagReject::ParentRejected);
                stack.push(*child);
            }
        }
    }

    while let Some((_, hash)) = ready.pop_first() {
        let node = &nodes[&hash];
        if let Some(prev) = node.prev {
            let parent = &nodes[&prev];
            if parent.author != node.author || parent.seq + 1 != node.seq {
                out.rejected.insert(hash, DagReject::BrokenChain);
                let mut stack = vec![hash];
                while let Some(gone) = stack.pop() {
                    for child in children.get(&gone).into_iter().flatten() {
                        if waiting.remove(child).is_some() {
                            out.rejected.insert(*child, DagReject::ParentRejected);
                            stack.push(*child);
                        }
                    }
                }
                continue;
            }
        }
        let mut ancestry = BTreeMap::<DeviceId, u64>::new();
        for parent in node.parents() {
            let parent_node = &nodes[&parent];
            let seen = ancestry.entry(parent_node.author).or_default();
            *seen = (*seen).max(parent_node.seq);
            if let Some(grand) = out.ancestors.get(&parent) {
                for (author, seq) in grand {
                    let seen = ancestry.entry(*author).or_default();
                    *seen = (*seen).max(*seq);
                }
            }
        }
        out.positions.insert(hash, (node.author, node.seq));
        out.ancestors.insert(hash, ancestry);
        out.order.push(hash);
        let tip = out.tips.entry(node.author).or_insert((node.seq, hash));
        if node.seq >= tip.0 {
            *tip = (node.seq, hash);
        }
        for child in children.get(&hash).into_iter().flatten() {
            if let Some(count) = waiting.get_mut(child) {
                *count -= 1;
                if *count == 0 {
                    waiting.remove(child);
                    ready.insert((nodes[child].at, *child));
                }
            }
        }
    }
    out.pending = waiting.into_keys().collect();
    out
}

impl DagOrder {
    pub(crate) fn saw(&self, node: &OpHash, ancestor: &OpHash) -> bool {
        let Some((author, seq)) = self.positions.get(ancestor) else {
            return false;
        };
        self.ancestors
            .get(node)
            .and_then(|clock| clock.get(author))
            .is_some_and(|seen| seen >= seq)
    }

    /// True when neither node is an ancestor of the other.
    pub(crate) fn concurrent(&self, a: &OpHash, b: &OpHash) -> bool {
        let a_saw_b = self.saw(a, b);
        let b_saw_a = self.saw(b, a);
        a != b && !a_saw_b && !b_saw_a
    }

    /// Ordered nodes nothing else in `keep` builds on.
    pub(crate) fn heads(
        &self,
        nodes: &BTreeMap<OpHash, DagNode>,
        keep: &BTreeSet<OpHash>,
    ) -> Vec<OpHash> {
        let parents: BTreeSet<OpHash> =
            keep.iter().flat_map(|hash| nodes[hash].parents()).collect();
        self.order
            .iter()
            .copied()
            .filter(|hash| keep.contains(hash) && !parents.contains(hash))
            .collect()
    }

    /// Causal depth of every ordered node (0 for roots, 1 + max parent depth).
    pub(crate) fn ranks(&self, nodes: &BTreeMap<OpHash, DagNode>) -> BTreeMap<OpHash, u64> {
        let mut out = BTreeMap::new();
        for hash in &self.order {
            let depth = nodes[hash]
                .parents()
                .filter_map(|parent| out.get(&parent).copied())
                .max()
                .map_or(0, |parent| parent + 1);
            out.insert(*hash, depth);
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hash(n: u64) -> OpHash {
        let mut bytes = [0; 32];
        bytes[..8].copy_from_slice(&n.to_le_bytes());
        OpHash(bytes)
    }

    #[test]
    fn everything_built_on_a_rejected_node_is_rejected_whatever_the_hash_order() {
        let (a, b) = (DeviceId([1; 32]), DeviceId([2; 32]));
        // Device A signs two first operations (a fork). Device B builds a chain
        // of three on one of them. Try every way their hashes can be ordered.
        let mut places = [0_usize, 1, 2, 3, 4];
        let mut orders = vec![places];
        // Heap's algorithm, written out: all 120 orders of five things.
        let mut counters = [0_usize; 5];
        let mut i = 0;
        while i < 5 {
            if counters[i] < i {
                places.swap(if i % 2 == 0 { 0 } else { counters[i] }, i);
                orders.push(places);
                counters[i] += 1;
                i = 0;
            } else {
                counters[i] = 0;
                i += 1;
            }
        }
        assert_eq!(orders.len(), 120);
        for places in orders {
            let id = |n: usize| hash(u64::try_from(places[n]).expect("small") + 1);
            let (x1, x2, y1, y2, y3) = (id(0), id(1), id(2), id(3), id(4));
            let node = |author, seq, prev, deps| DagNode {
                author,
                seq,
                prev,
                deps,
                at: Timestamp(0),
            };
            let nodes = BTreeMap::from([
                (x1, node(a, 1, None, Vec::new())),
                (x2, node(a, 1, None, vec![hash(99)])),
                (y1, node(b, 1, None, vec![x1])),
                (y2, node(b, 2, Some(y1), Vec::new())),
                (y3, node(b, 3, Some(y2), Vec::new())),
            ]);
            let ordered = order(&nodes);
            for forked in [x1, x2] {
                assert_eq!(ordered.rejected.get(&forked), Some(&DagReject::Forked));
            }
            for built_on in [y1, y2, y3] {
                assert_eq!(
                    ordered.rejected.get(&built_on),
                    Some(&DagReject::ParentRejected),
                    "{places:?}"
                );
            }
            assert!(ordered.pending.is_empty(), "{places:?}");
            assert_eq!(ordered.order, Vec::<OpHash>::new());
        }
    }

    #[test]
    fn causal_queries_match_parent_walks_across_interleaved_device_histories() {
        let mut nodes = BTreeMap::new();
        let mut tips = BTreeMap::<u8, (u64, OpHash)>::new();
        for n in 1..=120_u64 {
            let author = u8::try_from(n % 7).expect("seven authors");
            let previous = tips.get(&author).copied();
            let seq = previous.map_or(1, |(seq, _)| seq + 1);
            nodes.insert(
                hash(n),
                DagNode {
                    author: DeviceId([author; 32]),
                    seq,
                    prev: previous.map(|(_, hash)| hash),
                    deps: if n > 3 && n % 3 == 0 {
                        vec![hash(n - 2)]
                    } else {
                        Vec::new()
                    },
                    at: Timestamp(i64::try_from(120 - n).expect("bounded time")),
                },
            );
            tips.insert(author, (seq, hash(n)));
        }
        let ordered = order(&nodes);
        assert_eq!(ordered.order.len(), nodes.len());
        for a in nodes.keys() {
            let mut expected = BTreeSet::new();
            let mut pending: Vec<_> = nodes[a].parents().collect();
            while let Some(parent) = pending.pop() {
                if expected.insert(parent) {
                    pending.extend(nodes[&parent].parents());
                }
            }
            for b in nodes.keys() {
                assert_eq!(ordered.saw(a, b), expected.contains(b), "{a:?} sees {b:?}");
            }
        }
        assert!(!ordered.saw(&hash(500), &hash(1)));
        assert!(!ordered.saw(&hash(1), &hash(500)));
    }
}
