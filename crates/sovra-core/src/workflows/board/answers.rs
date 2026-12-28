//! What a question is answered with, as the one choice of four a person makes
//! on its card, and the change each choice is.
//!
//! **Yes or no** is two steps in the workflow and one card on the board, so
//! choosing it adds the **If** with the two paths, and choosing something else
//! takes the **If** away again when nothing is on its paths. What is on them
//! is a person's work and is never taken along. A step that uses the answer
//! uses the new one from then on.

use super::super::address::{SequenceRef, Slot};
use super::super::definition::{
    APPROVED, AskKind, CHOICE, Comparison, Definition, FieldKind, FormField, IfStep, Input,
    OnExpiry, Part, Reference, Step, StepId, Template, Value,
};
use super::super::edit::Edit;
use super::{NO, YES, is_one_card};

/// What the one box of a question answered in a person's own words is saved
/// under, and what stands beside it.
const IN_WORDS: (&str, &str) = ("answer", "Your answer");

/// What a question is answered with.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AnswerWith {
    /// The way divides under the card: a path for a yes and one for a no.
    YesOrNo,
    /// One box to write in, or several details.
    OwnWords,
    /// One of a few answers the workflow's person wrote.
    Choice,
    /// A no ends the workflow. It is the one that lets a step go on that
    /// cannot be undone.
    GoAhead,
}

impl AnswerWith {
    pub const ALL: [Self; 4] = [Self::YesOrNo, Self::OwnWords, Self::Choice, Self::GoAhead];

    pub const fn words(self) -> &'static str {
        match self {
            Self::YesOrNo => "Yes or no",
            Self::OwnWords => "Your own words",
            Self::Choice => "A choice",
            Self::GoAhead => "Your go-ahead",
        }
    }

    fn answer(self, was: &AskKind) -> AskKind {
        match (self, was) {
            (Self::YesOrNo, _) => AskKind::Choice {
                options: vec![YES.to_owned(), NO.to_owned()],
            },
            (Self::OwnWords, _) => AskKind::Form {
                fields: vec![FormField {
                    name: IN_WORDS.0.to_owned(),
                    label: IN_WORDS.1.to_owned(),
                    kind: FieldKind::Text,
                }],
            },
            // From yes or no there is something to go on from.
            (Self::Choice, AskKind::Choice { .. }) => AskKind::Choice {
                options: vec![YES.to_owned(), NO.to_owned(), "Maybe".to_owned()],
            },
            (Self::Choice, AskKind::Approval | AskKind::Form { .. }) => AskKind::Choice {
                options: vec!["First choice".to_owned(), "Second choice".to_owned()],
            },
            (Self::GoAhead, _) => AskKind::Approval,
        }
    }
}

/// The **If** that gives the question called `ask` its two paths.
pub fn two_paths(ask: &StepId, id: StepId) -> IfStep {
    IfStep {
        id,
        left: Reference::new(ask.as_str(), [CHOICE]),
        test: Comparison::Equals {
            value: Input::Value(Value::text(YES)),
        },
        then: Vec::new(),
        otherwise: Vec::new(),
    }
}

/// The part of an answer that is the answer itself, and whether it is words.
fn main_part(answer: &AskKind) -> Option<(&str, bool)> {
    match answer {
        AskKind::Approval => Some((APPROVED, false)),
        AskKind::Choice { .. } => Some((CHOICE, true)),
        AskKind::Form { fields } => match fields.as_slice() {
            [only] => Some((&only.name, only.kind == FieldKind::Text)),
            _ => None,
        },
    }
}

/// `step` using `to` wherever it used `from`, or `None` when it did not. What
/// is on the paths of an **If** is left as it is.
fn using(step: &Step, from: &Reference, to: &Reference) -> Option<Step> {
    let mut found = false;
    let mut point = |reference: &mut Reference| {
        if reference == from {
            to.clone_into(reference);
            found = true;
        }
    };
    let text = |template: &mut Template, point: &mut dyn FnMut(&mut Reference)| {
        for part in &mut template.0 {
            match part {
                Part::From(reference) => point(reference),
                Part::Text(_) => {}
            }
        }
    };
    let given = |input: &mut Input, point: &mut dyn FnMut(&mut Reference)| match input {
        Input::From(reference) => point(reference),
        Input::Template(template) => text(template, point),
        Input::Value(_) | Input::Blank { .. } => {}
    };
    let mut step = step.clone();
    match &mut step {
        Step::Do(step) => {
            for input in step.inputs.values_mut() {
                given(input, &mut point);
            }
        }
        Step::AskMeFirst(step) => text(&mut step.question, &mut point),
        Step::Stop(step) => text(&mut step.message, &mut point),
        Step::If(step) => {
            point(&mut step.left);
            match &mut step.test {
                Comparison::Equals { value }
                | Comparison::Contains { value }
                | Comparison::IsMoreThan { value } => given(value, &mut point),
                Comparison::IsEmpty | Comparison::IsOneOf { .. } => {}
            }
        }
        Step::Wait(_) => {}
    }
    found.then_some(step)
}

impl Definition {
    /// Where `step` stands: the list it is in and its place there.
    pub fn place_of(&self, step: &StepId) -> Option<Slot> {
        fn within(steps: &[Step], sequence: &SequenceRef, step: &StepId) -> Option<Slot> {
            steps.iter().enumerate().find_map(|(at, one)| {
                if one.id() == step {
                    return Some(Slot::new(sequence.clone(), at));
                }
                let Step::If(inner) = one else {
                    return None;
                };
                let of = || inner.id.clone();
                within(&inner.then, &SequenceRef::Then { of: of() }, step).or_else(|| {
                    within(&inner.otherwise, &SequenceRef::Otherwise { of: of() }, step)
                })
            })
        }
        within(&self.steps, &SequenceRef::Top, step)
    }

    /// The step right after `step` in its own list.
    fn next_to(&self, step: &StepId) -> Option<(Slot, Option<&Step>)> {
        let place = self.place_of(step)?;
        let after = Slot::new(place.sequence, place.index + 1);
        let next = self.sequence(&after.sequence)?.get(after.index);
        Some((after, next))
    }

    /// The **If** on the same card as `question`: the one with its yes and its
    /// no path.
    pub fn paths_of(&self, question: &StepId) -> Option<&IfStep> {
        let Step::AskMeFirst(ask) = self.find(question)? else {
            return None;
        };
        let (_, next) = self.next_to(question)?;
        match next {
            Some(Step::If(looks)) if is_one_card(ask, next) => Some(looks),
            Some(
                Step::If(_) | Step::Do(_) | Step::AskMeFirst(_) | Step::Wait(_) | Step::Stop(_),
            )
            | None => None,
        }
    }

    /// What the question called `question` is answered with. `None` when there
    /// is no such question.
    pub fn answered_with(&self, question: &StepId) -> Option<AnswerWith> {
        let Step::AskMeFirst(ask) = self.find(question)? else {
            return None;
        };
        Some(match &ask.answer {
            AskKind::Approval => AnswerWith::GoAhead,
            AskKind::Form { .. } => AnswerWith::OwnWords,
            AskKind::Choice { .. } if self.paths_of(question).is_some() => AnswerWith::YesOrNo,
            AskKind::Choice { .. } => AnswerWith::Choice,
        })
    }

    /// The edits after which `question` is answered with `with`, to be made as
    /// one change. None when it is already.
    pub fn answer_with(&self, question: &StepId, with: AnswerWith) -> Vec<Edit> {
        let Some(Step::AskMeFirst(was)) = self.find(question) else {
            return Vec::new();
        };
        if self.answered_with(question) == Some(with) {
            return Vec::new();
        }
        let paths = self.paths_of(question);
        let mut ask = was.clone();
        ask.answer = with.answer(&was.answer);
        if with == AnswerWith::YesOrNo && matches!(ask.on_expiry, OnExpiry::Skip) {
            // With no answer there is no path to take.
            ask.on_expiry = OnExpiry::Refuse;
        }
        let part = |answer: &AskKind| {
            main_part(answer)
                .map(|(name, words)| (Reference::new(question.as_str(), [name]), words))
        };
        let (before, after) = (part(&was.answer), part(&ask.answer));
        let mut edits = vec![Edit::ReplaceStep {
            step: question.clone(),
            with: Step::AskMeFirst(ask),
        }];
        let mut done: Option<&StepId> = None;
        if with == AnswerWith::YesOrNo {
            match self.next_to(question) {
                Some((_, Some(Step::If(looks)))) if looks.left.step == *question => {
                    done = Some(&looks.id);
                    let fresh = two_paths(question, looks.id.clone());
                    edits.push(Edit::ReplaceStep {
                        step: looks.id.clone(),
                        with: Step::If(IfStep {
                            then: looks.then.clone(),
                            otherwise: looks.otherwise.clone(),
                            ..fresh
                        }),
                    });
                }
                Some((at, _)) => edits.push(Edit::AddStep {
                    at,
                    step: Step::If(two_paths(question, self.new_step_id("if"))),
                }),
                None => {}
            }
        } else if let Some(looks) = paths {
            done = Some(&looks.id);
            if looks.then.is_empty() && looks.otherwise.is_empty() {
                edits.push(Edit::RemoveStep {
                    step: looks.id.clone(),
                });
            } else if let Some((left, words)) = &after {
                let value = if *words {
                    Value::text(YES)
                } else {
                    Value::YesNo(true)
                };
                edits.push(Edit::ReplaceStep {
                    step: looks.id.clone(),
                    with: Step::If(IfStep {
                        left: left.clone(),
                        test: Comparison::Equals {
                            value: Input::Value(value),
                        },
                        ..looks.clone()
                    }),
                });
            }
        }
        // Words stay words: whatever used the answer uses the new one. In
        // reading order, so an **If** comes before what is on its paths.
        if let (Some((from, true)), Some((to, true))) = (before, after)
            && from != to
        {
            edits.extend(
                self.outline()
                    .into_iter()
                    .filter(|row| row.step.id() != question && Some(row.step.id()) != done)
                    .filter_map(|row| {
                        Some(Edit::ReplaceStep {
                            step: row.step.id().clone(),
                            with: using(row.step, &from, &to)?,
                        })
                    }),
            );
        }
        edits
    }
}

#[cfg(test)]
mod tests {
    use super::super::super::check::{Severity, check};
    use super::super::super::definition::{AskStep, DoStep, Who, WorkflowId};
    use super::super::super::edit::apply_edits;
    use super::super::super::{BuiltinAction, builtin_actions};
    use super::*;

    fn id(name: &str) -> StepId {
        StepId::from(name)
    }

    fn say(name: &str, words: Vec<Part>) -> Step {
        Step::Do(DoStep {
            id: id(name),
            action: BuiltinAction::ChatSay.action_name(),
            connection: None,
            inputs: [("text".to_owned(), Input::Template(Template(words)))].into(),
        })
    }

    /// A question answered in words, and a step that repeats the answer.
    fn asks() -> Definition {
        let mut workflow = Definition::draft(WorkflowId::from("w"), "Asks");
        workflow.steps = vec![
            Step::AskMeFirst(AskStep {
                id: id("ask"),
                question: Template::plain("How are you?"),
                answer: AnswerWith::OwnWords.answer(&AskKind::Approval),
                who: vec![Who::Me],
                expires_after_ms: 3_600_000,
                on_expiry: OnExpiry::Refuse,
            }),
            say(
                "repeat",
                vec![
                    Part::Text("You said ".to_owned()),
                    Part::From(Reference::new("ask", [IN_WORDS.0])),
                ],
            ),
        ];
        workflow
    }

    fn choosing(workflow: &Definition, with: AnswerWith) -> Definition {
        let edits = workflow.answer_with(&id("ask"), with);
        let made = apply_edits(workflow, &edits, &builtin_actions())
            .unwrap_or_else(|refused| panic!("{with:?}: {}", refused.reason))
            .definition;
        assert_eq!(made.answered_with(&id("ask")), Some(with));
        made
    }

    fn mistakes(workflow: &Definition) -> Vec<String> {
        check(workflow, &builtin_actions())
            .findings
            .into_iter()
            .filter(|finding| finding.severity == Severity::Error)
            .map(|finding| finding.message)
            .collect()
    }

    #[test]
    fn every_way_to_answer_leads_to_every_other_and_what_uses_the_answer_still_does() {
        let start = asks();
        assert_eq!(start.answered_with(&id("ask")), Some(AnswerWith::OwnWords));
        let in_words = [
            AnswerWith::YesOrNo,
            AnswerWith::OwnWords,
            AnswerWith::Choice,
        ];
        for first in in_words {
            let once = choosing(&start, first);
            for second in in_words {
                let twice = choosing(&once, second);
                let wrong: Vec<String> = mistakes(&twice)
                    .into_iter()
                    .filter(|words| !words.contains("nothing in it"))
                    .collect();
                assert_eq!(wrong, Vec::<String>::new(), "{first:?} then {second:?}");
            }
        }
    }

    #[test]
    fn a_go_ahead_can_be_asked_for_where_no_step_uses_the_answer() {
        let mut alone = asks();
        alone.steps.truncate(1);
        for other in AnswerWith::ALL {
            let once = choosing(&alone, other);
            let go_ahead = choosing(&once, AnswerWith::GoAhead);
            assert_eq!(go_ahead.steps.len(), 1, "{other:?}");
            choosing(&go_ahead, other);
        }
        // A step may not hang on the answer that lets it go on. The change is
        // refused with the reason, and nothing is taken out of the step.
        let refused = apply_edits(
            &asks(),
            &asks().answer_with(&id("ask"), AnswerWith::GoAhead),
            &builtin_actions(),
        );
        assert!(refused.is_err());
    }

    #[test]
    fn a_yes_or_no_brings_its_two_paths_and_takes_empty_ones_along_again() {
        let yes_or_no = choosing(&asks(), AnswerWith::YesOrNo);
        assert_eq!(yes_or_no.steps.len(), 3);
        assert!(yes_or_no.paths_of(&id("ask")).is_some());
        let words = choosing(&yes_or_no, AnswerWith::OwnWords);
        assert_eq!(words.steps.len(), 2);
        assert_eq!(words, asks());
    }

    #[test]
    fn what_is_on_a_path_stays_when_the_question_is_answered_another_way() {
        let mut alone = asks();
        alone.steps.truncate(1);
        let mut workflow = choosing(&alone, AnswerWith::YesOrNo);
        let Some(Step::If(looks)) = workflow.steps.get_mut(1) else {
            panic!("the paths come right after the question");
        };
        looks
            .then
            .push(say("good", vec![Part::Text("Good".to_owned())]));
        for with in [
            AnswerWith::OwnWords,
            AnswerWith::Choice,
            AnswerWith::GoAhead,
        ] {
            let other = choosing(&workflow, with);
            assert!(other.find(&id("good")).is_some(), "{with:?}");
            assert_eq!(mistakes(&other), Vec::<String>::new(), "{with:?}");
            // And it is on the same path again when the person goes back.
            let back = choosing(&other, AnswerWith::YesOrNo);
            let paths = back.paths_of(&id("ask")).expect("it has its paths");
            assert_eq!(paths.then.len(), 1, "{with:?}");
        }
    }

    #[test]
    fn a_question_nobody_has_to_answer_has_no_paths() {
        let mut workflow = asks();
        if let Some(Step::AskMeFirst(ask)) = workflow.steps.first_mut() {
            ask.on_expiry = OnExpiry::Skip;
        }
        let made = choosing(&workflow, AnswerWith::YesOrNo);
        let Some(Step::AskMeFirst(ask)) = made.steps.first() else {
            panic!("the question is still first");
        };
        assert_eq!(ask.on_expiry, OnExpiry::Refuse);
    }

    #[test]
    fn a_place_is_found_on_any_path() {
        let mut workflow = choosing(&asks(), AnswerWith::YesOrNo);
        let Some(Step::If(looks)) = workflow.steps.get_mut(1) else {
            panic!("the paths come right after the question");
        };
        looks.otherwise.push(say("sorry", Vec::new()));
        let of = looks.id.clone();
        assert_eq!(
            workflow.place_of(&id("sorry")),
            Some(Slot::new(SequenceRef::Otherwise { of }, 0))
        );
        assert_eq!(workflow.place_of(&id("nobody")), None);
    }
}
