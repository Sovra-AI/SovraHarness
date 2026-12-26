//! Which step a change to a workflow was about, for a person who watches one
//! being built: the picture marks that step and keeps it in sight.

use super::definition::{Branch, Definition, IfStep, OutlineRow, Step, StepId};

/// What a change did to a step.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Came {
    Added,
    Changed,
    Moved,
}

impl Came {
    /// The word on the box.
    pub const fn words(self) -> &'static str {
        match self {
            Self::Added => "New",
            Self::Changed => "Changed",
            Self::Moved => "Moved",
        }
    }
}

/// The step a change was about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Newest {
    pub step: StepId,
    pub came: Came,
}

/// Where a step is: the **If** it is in and which of its lists.
type Around<'a> = (Option<&'a StepId>, Branch);

fn around<'a>(row: &'a OutlineRow<'a>) -> Around<'a> {
    let steps = &row.path.0;
    let parent = steps.len().checked_sub(2).and_then(|at| steps.get(at));
    (parent, row.branch)
}

/// What is newest in `now`, when the workflow was `before`: the last step that
/// was added, or else the last that was changed, or else one that was moved.
/// `None` when no step came, changed or moved, as when one was taken out.
pub fn newest(before: &Definition, now: &Definition) -> Option<Newest> {
    let (was, is) = (before.outline(), now.outline());
    let old = |id: &StepId| was.iter().find(|row| row.step.id() == id);
    let found = |came, row: &OutlineRow<'_>| {
        Some(Newest {
            step: row.step.id().clone(),
            came,
        })
    };
    if let Some(row) = is.iter().rfind(|row| old(row.step.id()).is_none()) {
        return found(Came::Added, row);
    }
    if let Some(row) = is
        .iter()
        .rfind(|row| old(row.step.id()).is_some_and(|old| !says_the_same(old.step, row.step)))
    {
        return found(Came::Changed, row);
    }
    // Into or out of an **If**, or from one of its lists to the other.
    if let Some(row) = is
        .iter()
        .find(|row| old(row.step.id()).is_some_and(|old| around(old) != around(row)))
    {
        return found(Came::Moved, row);
    }
    // What is left is another order. A step taken out moves none of the others.
    let kept: Vec<&StepId> = was
        .iter()
        .map(|row| row.step.id())
        .filter(|id| is.iter().any(|row| row.step.id() == *id))
        .collect();
    let order: Vec<&StepId> = is.iter().map(|row| row.step.id()).collect();
    let first = kept.iter().zip(&order).position(|(old, new)| old != new)?;
    // One step moved down leaves the one after it first here, and one moved up
    // is first here itself.
    let went_down = kept.get(first + 1) == order.get(first);
    let moved = if went_down { kept[first] } else { order[first] };
    found(Came::Moved, is.iter().find(|row| row.step.id() == moved)?)
}

/// Whether two steps say the same, apart from the steps inside them.
fn says_the_same(old: &Step, new: &Step) -> bool {
    match (old, new) {
        (Step::If(old), Step::If(new)) => {
            let IfStep {
                id,
                left,
                test,
                then: _,
                otherwise: _,
            } = old;
            (id, left, test) == (&new.id, &new.left, &new.test)
        }
        (Step::Do(_) | Step::AskMeFirst(_) | Step::If(_) | Step::Wait(_) | Step::Stop(_), _) => {
            old == new
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workflows::definition::{Comparison, Reference};
    use crate::workflows::testing::{one_step, only_step};

    fn act(id: &str, action: &str) -> Step {
        let mut step = only_step(action);
        if let Step::Do(inner) = &mut step {
            inner.id = StepId::from(id);
        }
        step
    }

    fn step(id: &str) -> Step {
        act(id, "weather.today")
    }

    fn branch(id: &str, then: Vec<Step>, otherwise: Vec<Step>) -> Step {
        Step::If(IfStep {
            id: StepId::from(id),
            left: Reference::new("nowhere", []),
            test: Comparison::IsEmpty,
            then,
            otherwise,
        })
    }

    fn of(steps: Vec<Step>) -> Definition {
        Definition {
            steps,
            ..one_step("weather.today")
        }
    }

    /// The step that is marked and the word on it.
    fn came(before: Vec<Step>, now: Vec<Step>) -> String {
        newest(&of(before), &of(now)).map_or_else(
            || "nothing".to_owned(),
            |found| marked(found.step.as_str(), found.came),
        )
    }

    fn marked(id: &str, came: Came) -> String {
        format!("{id}: {}", came.words())
    }

    #[test]
    fn the_last_step_that_was_added_is_the_newest() {
        assert_eq!(came(vec![], vec![step("a")]), marked("a", Came::Added));
        assert_eq!(
            came(vec![step("a")], vec![step("a"), step("b"), step("c")]),
            marked("c", Came::Added)
        );
        // Also inside an If, which has itself not changed by it.
        assert_eq!(
            came(
                vec![branch("if", vec![], vec![]), step("z")],
                vec![branch("if", vec![step("in")], vec![]), step("z")],
            ),
            marked("in", Came::Added)
        );
        // An added step counts before one that changed as well.
        assert_eq!(
            came(
                vec![step("a"), step("b")],
                vec![step("new"), step("a"), act("b", "mail.move")],
            ),
            marked("new", Came::Added)
        );
    }

    #[test]
    fn a_step_that_says_something_else_is_changed() {
        assert_eq!(
            came(
                vec![step("a"), step("b")],
                vec![act("a", "mail.move"), step("b")]
            ),
            marked("a", Came::Changed)
        );
        let mut other = branch("if", vec![step("in")], vec![]);
        if let Step::If(inner) = &mut other {
            inner.test = Comparison::IsOneOf { values: vec![] };
        }
        assert_eq!(
            came(vec![branch("if", vec![step("in")], vec![])], vec![other]),
            marked("if", Came::Changed)
        );
    }

    #[test]
    fn the_step_that_was_moved_is_the_one_that_is_marked() {
        let row = |ids: &[&str]| ids.iter().map(|id| step(id)).collect::<Vec<_>>();
        for (now, moved) in [
            (["b", "c", "a", "d"], "a"),
            (["c", "a", "b", "d"], "c"),
            (["a", "b", "d", "c"], "c"),
        ] {
            assert_eq!(
                came(row(&["a", "b", "c", "d"]), row(&now)),
                marked(moved, Came::Moved),
                "{now:?}"
            );
        }
        // Into an If, and from one of its lists to the other.
        assert_eq!(
            came(
                vec![step("a"), branch("if", vec![], vec![])],
                vec![branch("if", vec![step("a")], vec![])],
            ),
            marked("a", Came::Moved)
        );
        assert_eq!(
            came(
                vec![branch("if", vec![step("a")], vec![])],
                vec![branch("if", vec![], vec![step("a")])],
            ),
            marked("a", Came::Moved)
        );
    }

    #[test]
    fn nothing_is_the_newest_when_a_step_only_went() {
        assert_eq!(came(vec![step("a"), step("b")], vec![step("b")]), "nothing");
        assert_eq!(came(vec![step("a"), step("b")], vec![]), "nothing");
        assert_eq!(came(vec![step("a")], vec![step("a")]), "nothing");
    }
}
