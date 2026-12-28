//! What a person should know about a call before it is made, in the words every
//! screen and phone uses for it.

use std::collections::BTreeMap;

use serde::Serialize;

use super::builtin::BuiltinAction;
use super::definition::{AskKind, Definition, OnExpiry, Step, StepId};
use super::effects::{ActionCatalogue, ActionName, EffectClass};

/// Something a person should know about a step before it runs. Shown as an
/// icon and these words, never as a colour alone.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Mark {
    /// The step, as it is written, could do something that cannot be put back.
    CannotBeUndone,
    /// The step hands something to another computer, even only to look it up.
    LeavesThisComputer,
    /// The AI the person chose for their chats reads what the step gives it. That AI may
    /// be a program on this computer or an online one, so this says who and not where.
    ReadByYourAi,
    /// The step directly before it is a question that silence cannot get past.
    AsksYouFirst,
}

impl Mark {
    pub const fn words(self) -> &'static str {
        match self {
            Self::CannotBeUndone => "Cannot be undone",
            Self::LeavesThisComputer => "Leaves this computer",
            Self::ReadByYourAi => "Read by your AI",
            Self::AsksYouFirst => "Asks you first",
        }
    }

    /// Where what `action` is given goes, when it goes anywhere.
    pub(super) fn of_where_it_goes(action: &ActionName, leaves_computer: bool) -> Option<Self> {
        if BuiltinAction::named(action).is_some_and(BuiltinAction::asks_the_ai) {
            Some(Self::ReadByYourAi)
        } else {
            leaves_computer.then_some(Self::LeavesThisComputer)
        }
    }
}

/// What to know about each step that has something to know, by its name.
///
/// A step is judged as the checker judges it: by the worst it could do as it is
/// written.
pub fn marks(definition: &Definition, catalogue: &ActionCatalogue) -> BTreeMap<StepId, Vec<Mark>> {
    let mut marked = BTreeMap::new();
    // The step last seen in the list each depth is in.
    let mut last: Vec<&Step> = Vec::new();
    for row in definition.outline() {
        last.truncate(row.depth + 1);
        let before = last.get(row.depth).filter(|_| !row.first_in_branch);
        let marks = marks_of(row.step, before.copied(), catalogue);
        if !marks.is_empty() {
            marked.entry(row.step.id().clone()).or_insert(marks);
        }
        last.truncate(row.depth);
        last.push(row.step);
    }
    marked
}

fn marks_of(step: &Step, before: Option<&Step>, catalogue: &ActionCatalogue) -> Vec<Mark> {
    match step {
        Step::Do(step) => {
            let facts = catalogue.facts(&step.action);
            let mut marks = Vec::new();
            if facts.strictest_class(&step.inputs) == EffectClass::Final {
                marks.push(Mark::CannotBeUndone);
            }
            marks.extend(Mark::of_where_it_goes(&step.action, facts.leaves_computer));
            if asks_first(before) {
                marks.push(Mark::AsksYouFirst);
            }
            marks
        }
        Step::AskMeFirst(_) | Step::If(_) | Step::Wait(_) | Step::Stop(_) => Vec::new(),
    }
}

/// Whether the step before is a question that covers the step after it, by the
/// checker's own rule: a yes-or-no question directly before, and not one that
/// carries on when nobody answers. A choice or a form does not count, because
/// only a yes lets the step run.
fn asks_first(before: Option<&Step>) -> bool {
    match before {
        Some(Step::AskMeFirst(asked)) => {
            let yes_or_no = match asked.answer {
                AskKind::Approval => true,
                AskKind::Choice { .. } | AskKind::Form { .. } => false,
            };
            let waits_for_it = match asked.on_expiry {
                OnExpiry::Refuse | OnExpiry::AskSomeoneElse { .. } => true,
                OnExpiry::Skip => false,
            };
            yes_or_no && waits_for_it
        }
        Some(Step::Do(_) | Step::If(_) | Step::Wait(_) | Step::Stop(_)) | None => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workflows::definition::{
        Comparison, IfStep, Input, Reference, Value, WaitFor, WaitStep,
    };
    use crate::workflows::testing::{self, catalogue, invoices, morning, one_step};

    fn act(id: &str, action: &str) -> Step {
        let mut step = testing::only_step(action);
        if let Step::Do(step) = &mut step {
            step.id = StepId::from(id);
        }
        step
    }

    fn workflow(steps: Vec<Step>) -> Definition {
        Definition {
            steps,
            ..one_step("weather.today")
        }
    }

    fn two_paths(then: Vec<Step>, otherwise: Vec<Step>) -> Definition {
        workflow(vec![Step::If(IfStep {
            id: StepId::from("which"),
            left: Reference::new("nowhere", []),
            test: Comparison::IsEmpty,
            then,
            otherwise,
        })])
    }

    fn marks_of(definition: &Definition, id: &str) -> Vec<Mark> {
        marks(definition, &catalogue())
            .remove(&StepId::from(id))
            .unwrap_or_default()
    }

    #[test]
    fn marks_say_what_a_person_should_know_before_a_step_runs() {
        use Mark::{AsksYouFirst, CannotBeUndone, LeavesThisComputer, ReadByYourAi};
        let morning = morning();
        assert_eq!(marks_of(&morning, "weather"), [LeavesThisComputer]);
        // The morning workflow asks with a choice, and only a yes covers a step
        // that cannot be undone, so its send does not earn the mark.
        assert_eq!(
            marks_of(&morning, "send"),
            [CannotBeUndone, LeavesThisComputer]
        );
        assert_eq!(
            marks_of(&testing::morning_with_a_yes(), "send"),
            [CannotBeUndone, LeavesThisComputer, AsksYouFirst]
        );
        for plain in ["wet", "plan", "pause", "done"] {
            assert_eq!(marks_of(&morning, plain), []);
        }
        assert_eq!(marks_of(&invoices(), "tell"), []);
        assert_eq!(marks_of(&invoices(), "file"), [LeavesThisComputer]);

        // An action nobody has described is shown at its worst.
        let unknown = workflow(vec![act("a", "nobody.knows"), act("b", "mystery.tool")]);
        for id in ["a", "b"] {
            assert_eq!(marks_of(&unknown, id), [CannotBeUndone, LeavesThisComputer]);
        }

        // The AI for chats can be a program on this computer, so nothing is said of leaving it.
        for asks in ["ai.answer", "ai.yes_no"] {
            let marked = marks(
                &workflow(vec![act("only", asks)]),
                &crate::workflows::builtin_actions(),
            );
            assert_eq!(marked[&StepId::from("only")], [ReadByYourAi], "{asks}");
        }

        // The same action, written as the call that cannot be put back.
        let mut moving = one_step("files.move");
        assert_eq!(marks_of(&moving, "only"), []);
        let Step::Do(step) = &mut moving.steps[0] else {
            panic!("expected a Do step");
        };
        step.inputs
            .insert("replace".to_owned(), Input::Value(Value::YesNo(true)));
        assert_eq!(marks_of(&moving, "only"), [CannotBeUndone]);

        // "Asks you first" is the checker's rule: a yes-or-no question directly
        // before, and not one that carries on when nobody answers.
        let mut asked = testing::asked_first("message.send");
        assert!(marks_of(&asked, "only").contains(&AsksYouFirst));
        let Step::AskMeFirst(question) = &mut asked.steps[0] else {
            panic!("expected a question");
        };
        question.on_expiry = OnExpiry::Skip;
        assert!(!marks_of(&asked, "only").contains(&AsksYouFirst));
        let mut apart = testing::asked_first("message.send");
        apart.steps.insert(
            1,
            Step::Wait(WaitStep {
                id: StepId::from("pause"),
                wait: WaitFor::Duration { ms: 1_000 },
            }),
        );
        assert!(!marks_of(&apart, "only").contains(&AsksYouFirst));

        assert_eq!(CannotBeUndone.words(), "Cannot be undone");
        assert_eq!(LeavesThisComputer.words(), "Leaves this computer");
        assert_eq!(ReadByYourAi.words(), "Read by your AI");
        assert_eq!(AsksYouFirst.words(), "Asks you first");
    }

    /// The question has to be in the same list, directly before the step.
    #[test]
    fn a_question_in_another_path_covers_nothing() {
        let mut asked = testing::asked_first("message.send");
        let send = asked.steps.pop().expect("a step that sends");
        let question = asked.steps.pop().expect("a question");
        let covered =
            |definition: &Definition| marks_of(definition, "only").contains(&Mark::AsksYouFirst);
        assert!(covered(&two_paths(
            vec![question.clone(), send.clone()],
            Vec::new()
        )));
        assert!(!covered(&two_paths(
            vec![question.clone()],
            vec![send.clone()]
        )));
        let mut after = two_paths(vec![question.clone()], Vec::new());
        after.steps.push(send.clone());
        assert!(!covered(&after));
        // What lies between them in the reading order does not count.
        let mut around = two_paths(Vec::new(), Vec::new());
        around.steps.insert(0, question);
        around.steps.push(send);
        assert!(!covered(&around));
    }
}
