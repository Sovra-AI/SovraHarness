//! Where the keyboard puts a step. The picture and the list both ask here, so
//! that the same keys lead to the same place in either of them.

use std::collections::HashMap;

use super::FlowScene;
use crate::workflows::{SequenceRef, Slot, StepId};

/// The places one step can be moved to. Each is a position in
/// [`FlowScene::drop_targets`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Moves {
    /// In the order the steps are read: down a list, and into the lists of an
    /// **If** where it stands.
    places: Vec<usize>,
    /// How many of them come before the step itself.
    before: usize,
}

impl Moves {
    pub fn places(&self) -> &[usize] {
        &self.places
    }

    /// The nearest place before the step.
    pub fn up(&self) -> Option<usize> {
        self.before
            .checked_sub(1)
            .and_then(|at| self.places.get(at))
            .copied()
    }

    /// The nearest place after the step.
    pub fn down(&self) -> Option<usize> {
        self.places.get(self.before).copied()
    }

    /// The place that is offered first: the next one down, where there is one.
    pub fn first(&self) -> Option<usize> {
        self.down().or_else(|| self.up())
    }
}

struct Walk<'a> {
    targets: HashMap<&'a Slot, usize>,
    steps: HashMap<&'a Slot, &'a StepId>,
    /// Where the step is that is moved.
    moved: Option<&'a Slot>,
    found: Moves,
}

impl Walk<'_> {
    fn list(&mut self, sequence: &SequenceRef) {
        for index in 0.. {
            let slot = Slot::new(sequence.clone(), index);
            // Taken out as it is met, so that a workflow with two steps of one
            // name is walked once.
            let Some(target) = self.targets.remove(&slot) else {
                return;
            };
            let own = self
                .moved
                .filter(|own| own.sequence == *sequence)
                .map(|own| own.index);
            // Before the step itself and after it, it would stay where it is.
            if own.is_none_or(|own| index != own && index != own + 1) {
                self.found.places.push(target);
            }
            if own == Some(index) {
                self.found.before = self.found.places.len();
                // And nothing goes into itself.
                continue;
            }
            if let Some(step) = self.steps.get(&slot).copied().cloned() {
                self.list(&SequenceRef::Then { of: step.clone() });
                self.list(&SequenceRef::Otherwise { of: step });
            }
        }
    }
}

impl FlowScene {
    /// Every place a step can go, in the order the steps are read. Each is a
    /// position in [`FlowScene::drop_targets`].
    pub fn places(&self) -> Vec<usize> {
        self.walk(None).places
    }

    /// The places `step` can be moved to. The two beside it are left out, which
    /// would leave it where it is, and so are those inside it.
    pub fn moves(&self, step: &StepId) -> Moves {
        self.slot_of(step)
            .map_or_else(Moves::default, |slot| self.walk(Some(slot)))
    }

    /// The place for a new step after `step`, or for the first one of all when
    /// it is asked from the **When**.
    pub fn place_after(&self, step: Option<&StepId>) -> Option<usize> {
        let after = match step {
            None => Slot::new(SequenceRef::Top, 0),
            Some(step) => {
                let own = self.slot_of(step)?;
                Slot::new(own.sequence.clone(), own.index + 1)
            }
        };
        self.drop_targets
            .iter()
            .position(|target| target.slot == after)
    }

    fn slot_of(&self, step: &StepId) -> Option<&Slot> {
        self.boxes
            .iter()
            .find(|one| one.step.as_ref() == Some(step))?
            .slot
            .as_ref()
    }

    fn walk<'a>(&'a self, moved: Option<&'a Slot>) -> Moves {
        let mut walk = Walk {
            targets: self
                .drop_targets
                .iter()
                .enumerate()
                .map(|(at, target)| (&target.slot, at))
                .collect(),
            steps: self
                .boxes
                .iter()
                .filter_map(|one| Some((one.slot.as_ref()?, one.step.as_ref()?)))
                .collect(),
            moved,
            found: Moves::default(),
        };
        walk.list(&SequenceRef::Top);
        walk.found
    }
}
