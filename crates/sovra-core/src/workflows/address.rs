//! Where a step can go: which list of steps, and the position in it.
//!
//! The board and every edit name a place the same way, so a card that is carried
//! somewhere and a sentence typed in chat end as the same edit.

use serde::{Deserialize, Serialize};

use super::definition::{Branch, Definition, OutlineRow, Step, StepId};

/// One list of steps in the tree.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum SequenceRef {
    /// The steps of the workflow itself.
    Top,
    /// The steps that run when this **If** is true.
    Then { of: StepId },
    /// The steps that run when this **If** is false.
    Otherwise { of: StepId },
}

/// A gap in a list of steps: before the step at `index`, or after the last one
/// when `index` equals the length of the list.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Slot {
    pub sequence: SequenceRef,
    pub index: usize,
}

impl Slot {
    pub fn new(sequence: SequenceRef, index: usize) -> Self {
        Self { sequence, index }
    }
}

impl Definition {
    /// The list of steps a [`SequenceRef`] names, or `None` when the **If** it
    /// names is not in this workflow.
    pub fn sequence(&self, sequence: &SequenceRef) -> Option<&[Step]> {
        match sequence {
            SequenceRef::Top => Some(&self.steps),
            SequenceRef::Then { of } => match self.find(of)? {
                Step::If(inner) => Some(&inner.then),
                Step::Do(_) | Step::AskMeFirst(_) | Step::Wait(_) | Step::Stop(_) => None,
            },
            SequenceRef::Otherwise { of } => match self.find(of)? {
                Step::If(inner) => Some(&inner.otherwise),
                Step::Do(_) | Step::AskMeFirst(_) | Step::Wait(_) | Step::Stop(_) => None,
            },
        }
    }

    /// Whether a step could be put at `slot`: the list exists and the index is
    /// not past its end.
    pub fn has_slot(&self, slot: &Slot) -> bool {
        self.sequence(&slot.sequence)
            .is_some_and(|steps| slot.index <= steps.len())
    }
}

impl OutlineRow<'_> {
    /// The list the step is in.
    pub fn sequence(&self) -> SequenceRef {
        let around = self.path.0.iter().rev().nth(1);
        match (self.branch, around) {
            (Branch::Main, _) | (_, None) => SequenceRef::Top,
            (Branch::Then, Some(of)) => SequenceRef::Then { of: of.clone() },
            (Branch::Otherwise, Some(of)) => SequenceRef::Otherwise { of: of.clone() },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::testing;
    use super::*;

    #[test]
    fn the_top_list_has_a_slot_before_each_step_and_one_after_the_last() {
        let workflow = testing::invoices();
        let count = workflow.steps.len();
        for index in 0..=count {
            assert!(workflow.has_slot(&Slot::new(SequenceRef::Top, index)));
        }
        assert!(!workflow.has_slot(&Slot::new(SequenceRef::Top, count + 1)));
    }

    #[test]
    fn a_branch_is_only_found_on_an_if_step() {
        let workflow = testing::invoices();
        let branches = workflow
            .outline()
            .into_iter()
            .filter(|row| matches!(row.step, Step::If(_)))
            .count();
        assert!(
            branches > 0,
            "the sample workflow needs an If for this test"
        );
        for row in workflow.outline() {
            let of = row.step.id().clone();
            let found = workflow.sequence(&SequenceRef::Then { of }).is_some();
            assert_eq!(found, matches!(row.step, Step::If(_)));
        }
        let missing = SequenceRef::Otherwise {
            of: StepId::from("no-such-step"),
        };
        assert!(workflow.sequence(&missing).is_none());
    }

    #[test]
    fn every_step_says_which_list_it_is_in() {
        for workflow in [testing::invoices(), testing::morning()] {
            for row in workflow.outline() {
                let list = workflow.sequence(&row.sequence()).unwrap();
                assert!(list.iter().any(|step| step.id() == row.step.id()));
            }
        }
    }

    #[test]
    fn a_slot_is_saved_in_plain_words() {
        let slot = Slot::new(
            SequenceRef::Then {
                of: StepId::from("check"),
            },
            2,
        );
        let saved = serde_json::to_string(&slot).unwrap();
        assert_eq!(saved, r#"{"sequence":{"then":{"of":"check"}},"index":2}"#);
        assert_eq!(serde_json::from_str::<Slot>(&saved).unwrap(), slot);
    }
}
