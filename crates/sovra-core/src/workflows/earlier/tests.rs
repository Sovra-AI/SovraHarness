//! What is offered against what the checker says, for every result of every
//! step, both ways: everything it accepts is offered and nothing else is.

use std::collections::{BTreeMap, BTreeSet};

use super::*;
use crate::time_zone::LocalZone;
use crate::workflows::builtin::builtin_actions;
use crate::workflows::check::{FindingKind, Severity, check};
use crate::workflows::definition::{
    AskKind, AskStep, Comparison, DoStep, FieldKind, FormField, IfStep, OnExpiry, Part, Template,
    Value,
};
use crate::workflows::effects::{ActionName, ActionSpec, InputSpec, Phrase, TextRule};
use crate::workflows::shown::inside_quotes;
use crate::workflows::summary::{result_words, sentences};
use crate::workflows::testing::{
    approval, asked_first, catalogue, invoices, morning, morning_with_a_yes, one_step,
};

/// Numbers that look random and are the same on every run.
struct Dice(u64);

impl Dice {
    fn roll(&mut self, sides: usize) -> usize {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut mixed = self.0;
        mixed = (mixed ^ (mixed >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        mixed = (mixed ^ (mixed >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        mixed ^= mixed >> 31;
        usize::try_from(mixed % u64::try_from(sides).unwrap()).unwrap()
    }
}

/// A value the checker takes for an input, written in the workflow.
fn right_value(spec: &InputSpec) -> Input {
    Input::Value(match (&spec.shape, spec.rule) {
        (Shape::Text, Some(TextRule::FolderLocation)) => Value::text(if cfg!(windows) {
            "C:\\Users\\Sam\\Paid"
        } else {
            "/home/sam/Paid"
        }),
        (Shape::Text, Some(TextRule::EmailAddress)) => Value::text("sam@example.com"),
        (Shape::Text, Some(TextRule::FileName) | None) => Value::text("a.pdf"),
        (Shape::Text, Some(TextRule::OwnForm)) => Value::text("[]"),
        (Shape::Number, _) => Value::number(7),
        (Shape::YesNo, _) => Value::YesNo(false),
        (Shape::List(_), _) => Value::List(Vec::new()),
        (Shape::Record(fields), _) => {
            assert!(fields.is_empty(), "no input takes a group");
            Value::record([])
        }
    })
}

/// A **Do** step that uses `spec` and is given nothing but right values.
fn plainly(id: &StepId, spec: &ActionSpec) -> Step {
    Step::Do(DoStep {
        id: id.clone(),
        action: spec.name.clone(),
        connection: spec.connection,
        inputs: spec
            .inputs
            .iter()
            .filter(|(_, input)| input.required)
            .map(|(name, input)| (name.clone(), right_value(input)))
            .collect(),
    })
}

/// A workflow as `seed` says, of every kind of step, up to two **If** steps
/// deep. Whether it could be turned on does not matter here.
fn random_workflow(actions: &ActionCatalogue, seed: u64) -> Definition {
    fn steps(
        actions: &[ActionSpec],
        dice: &mut Dice,
        next: &mut u32,
        depth: usize,
        looked_at: &Reference,
    ) -> Vec<Step> {
        let mut made = Vec::new();
        for _ in 0..=dice.roll(3) {
            *next += 1;
            let id = StepId::from(format!("s{next}").as_str());
            made.push(match dice.roll(12) {
                0..=4 => plainly(&id, &actions[dice.roll(actions.len())]),
                5 | 6 => approval(id.as_str()),
                7 | 8 => Step::AskMeFirst(AskStep {
                    answer: if dice.roll(2) == 0 {
                        AskKind::Choice {
                            options: vec!["One".to_owned(), "Two".to_owned()],
                        }
                    } else {
                        AskKind::Form {
                            fields: vec![
                                FormField {
                                    name: "amount".to_owned(),
                                    label: "How much?".to_owned(),
                                    kind: FieldKind::Number,
                                },
                                FormField {
                                    name: "note".to_owned(),
                                    label: "Anything else?".to_owned(),
                                    kind: FieldKind::Text,
                                },
                            ],
                        }
                    },
                    on_expiry: if dice.roll(2) == 0 {
                        OnExpiry::Skip
                    } else {
                        OnExpiry::Refuse
                    },
                    ..match approval(id.as_str()) {
                        Step::AskMeFirst(step) => step,
                        other => panic!("expected a question, got {other:?}"),
                    }
                }),
                9 | 10 if depth < 2 => Step::If(IfStep {
                    id,
                    left: looked_at.clone(),
                    test: Comparison::IsEmpty,
                    then: steps(actions, dice, next, depth + 1, looked_at),
                    otherwise: if dice.roll(3) == 0 {
                        Vec::new()
                    } else {
                        steps(actions, dice, next, depth + 1, looked_at)
                    },
                }),
                9..=11 if dice.roll(4) == 0 => Step::Stop(crate::workflows::definition::StopStep {
                    id,
                    message: Template::plain("Done"),
                }),
                _ => Step::Wait(crate::workflows::definition::WaitStep {
                    id,
                    wait: crate::workflows::definition::WaitFor::Duration { ms: 60_000 },
                }),
            });
        }
        made
    }

    let all: Vec<ActionSpec> = actions
        .names()
        .map(|name| actions.get(name).unwrap().clone())
        .collect();
    let first = Reference::new("s1", ["x"]);
    Definition {
        steps: steps(&all, &mut Dice(seed), &mut 0, 0, &first),
        ..one_step("notify.show")
    }
}

/// Every named part of what every step of `definition` could give back, the
/// steps after and beside the one that asks included, and one part that is
/// not there. A question is given the parts of every kind of answer.
fn every_result(definition: &Definition, actions: &ActionCatalogue) -> Vec<Reference> {
    let mut all = Vec::new();
    for row in definition.outline() {
        let mut parts = vec![vec!["nowhere".to_owned()]];
        match row.step {
            Step::Do(step) => {
                if let Some(spec) = actions.get(&step.action) {
                    parts_of(&spec.output_shape(), &mut Vec::new(), &mut parts);
                }
            }
            Step::AskMeFirst(_) => parts.extend(
                ["answered", "approved", "choice", "amount", "note"]
                    .map(|name| vec![name.to_owned()]),
            ),
            Step::If(_) | Step::Wait(_) | Step::Stop(_) => {}
        }
        all.extend(parts.into_iter().map(|field| Reference {
            step: row.step.id().clone(),
            field,
        }));
    }
    all
}

/// `definition` with the step called `with.id()` replaced by `with`.
fn replaced(definition: &Definition, with: &Step) -> Definition {
    fn swap(steps: &mut [Step], with: &Step) {
        for step in steps {
            if step.id() == with.id() {
                step.clone_from(with);
            } else if let Step::If(inner) = step {
                swap(&mut inner.then, with);
                swap(&mut inner.otherwise, with);
            }
        }
    }
    let mut changed = definition.clone();
    swap(&mut changed.steps, with);
    changed
}

/// Whether the checker has nothing against how `user` uses an earlier result.
fn accepted(definition: &Definition, actions: &ActionCatalogue, user: &StepId) -> bool {
    check(definition, actions).findings.iter().all(|finding| {
        finding.step.as_ref() != Some(user)
            || finding.severity != Severity::Error
            || !matches!(
                finding.kind,
                FindingKind::Reference
                    | FindingKind::Input
                    | FindingKind::PlaceFromEarlierStep
                    | FindingKind::ReadAsInstruction
                    | FindingKind::UsesOwnApproval
                    | FindingKind::Comparison
            )
    })
}

/// How many results were compared, and how many of them are offered.
#[derive(Debug, Default)]
struct Compared {
    results: usize,
    offered: usize,
}

impl Compared {
    /// Compares one use of an earlier result in `user`, `given` it by `put`,
    /// with what is offered for it. `before` is the workflow as it is when
    /// the list is opened.
    fn one_use(
        &mut self,
        before: &Definition,
        actions: &ActionCatalogue,
        user: &StepId,
        input: Option<&str>,
        wanted: Wanted<'_>,
        put: impl Fn(&Reference) -> Step,
    ) {
        assert!(
            accepted(before, actions, user),
            "{user} must start with nothing wrong: {:#?}",
            check(before, actions).findings
        );
        let offers = earlier_results(before, actions, user, input, wanted);
        // The sentence of an action that puts another back leaves out the
        // mark a runner knows the file by.
        let is_said = match (before.find(user), input) {
            (Some(Step::Do(step)), Some(input)) => actions
                .get(&step.action)
                .unwrap()
                .sentence
                .iter()
                .any(|phrase| match phrase {
                    Phrase::Input(named)
                    | Phrase::WhenGiven { input: named, .. }
                    | Phrase::WhenYes { input: named, .. } => named == input,
                    Phrase::Words(_) => false,
                }),
            (Some(_) | None, Some(_) | None) => true,
        };
        let zone = LocalZone::utc();
        let mut seen = BTreeSet::new();
        for reference in every_result(before, actions) {
            let offered = offers
                .iter()
                .flat_map(|step| &step.fields)
                .find(|result| result.reference == reference);
            let used = replaced(before, &put(&reference));
            assert_eq!(
                offered.is_some(),
                accepted(&used, actions, user),
                "{user} ({input:?}, {wanted:?}) and {reference:?} in {:#?}",
                sentences(before, actions, &zone)
            );
            self.results += 1;
            let Some(result) = offered else {
                continue;
            };
            self.offered += 1;
            seen.insert((
                result.reference.step.clone(),
                result.reference.field.clone(),
            ));
            // It is called what the step's own sentence then calls it. Inside
            // a text, the quotes around somebody's own words are single ones.
            assert_eq!(result.words, result_words(before, &reference));
            let line = sentences(&used, actions, &zone)
                .into_iter()
                .find(|line| line.step.as_ref() == Some(user))
                .unwrap();
            assert!(
                !is_said
                    || line.text.contains(&format!("[{}]", result.words))
                    || line
                        .text
                        .contains(&format!("[{}]", inside_quotes(&result.words))),
                "{} is not in: {}",
                result.words,
                line.text
            );
        }
        // Nothing is offered that is no result of any step, or twice.
        let count: usize = offers.iter().map(|step| step.fields.len()).sum();
        assert_eq!(count, seen.len());
        for step in &offers {
            assert_ne!(step.fields, []);
            assert_eq!(
                Some(&step.number),
                before.numbers().get(&step.step),
                "{}",
                step.step
            );
        }
        // In the order a person reads the steps.
        let order: Vec<usize> = offers
            .iter()
            .map(|step| {
                before
                    .outline()
                    .iter()
                    .position(|row| *row.step.id() == step.step)
                    .unwrap()
            })
            .collect();
        assert!(order.is_sorted(), "{order:?}");
    }

    /// Every use an earlier result could be put to in every step.
    fn whole_workflow(&mut self, definition: &Definition, actions: &ActionCatalogue) {
        let from = |reference: &Reference| Input::From(reference.clone());
        let in_text = |reference: &Reference| {
            Template(vec![
                Part::Text("About ".to_owned()),
                Part::From(reference.clone()),
            ])
        };
        for row in definition.outline() {
            let user = row.step.id();
            match row.step {
                Step::Do(step) => {
                    let Some(spec) = actions.get(&step.action) else {
                        continue;
                    };
                    // Whatever else the step is given is right, so that only
                    // the result it is about to use is judged.
                    let plain = plainly(user, spec);
                    let before = replaced(definition, &plain);
                    let given = |name: &str, input: Input| {
                        let Step::Do(mut step) = plain.clone() else {
                            panic!("expected a Do step");
                        };
                        step.inputs.insert(name.to_owned(), input);
                        Step::Do(step)
                    };
                    for (name, input) in &spec.inputs {
                        let wanted = Wanted::Fill(&input.shape);
                        self.one_use(&before, actions, user, Some(name), wanted, |reference| {
                            given(name, from(reference))
                        });
                        if input.shape == Shape::Text {
                            self.one_use(
                                &before,
                                actions,
                                user,
                                Some(name),
                                Wanted::InText,
                                |reference| given(name, Input::Template(in_text(reference))),
                            );
                        }
                    }
                }
                Step::AskMeFirst(step) => {
                    self.one_use(
                        definition,
                        actions,
                        user,
                        None,
                        Wanted::InText,
                        |reference| {
                            Step::AskMeFirst(AskStep {
                                question: in_text(reference),
                                ..step.clone()
                            })
                        },
                    );
                }
                Step::Stop(step) => {
                    self.one_use(
                        definition,
                        actions,
                        user,
                        None,
                        Wanted::InText,
                        |reference| {
                            let mut step = step.clone();
                            step.message = in_text(reference);
                            Step::Stop(step)
                        },
                    );
                }
                Step::If(step) => {
                    // It looks at something already, right or wrong. What it
                    // looks at first is what is being chosen.
                    let looks_at = |left: Reference| {
                        Step::If(IfStep {
                            left,
                            test: Comparison::IsEmpty,
                            ..step.clone()
                        })
                    };
                    let offers = earlier_results(definition, actions, user, None, Wanted::LookAt);
                    let first = offers.first().and_then(|step| step.fields.first());
                    let Some(first) = first else {
                        // Nothing to look at: then the checker accepts nothing.
                        for reference in every_result(definition, actions) {
                            let used = replaced(definition, &looks_at(reference));
                            assert!(!accepted(&used, actions, user));
                            self.results += 1;
                        }
                        continue;
                    };
                    let before = replaced(definition, &looks_at(first.reference.clone()));
                    self.one_use(&before, actions, user, None, Wanted::LookAt, |reference| {
                        looks_at(reference.clone())
                    });
                }
                Step::Wait(_) => {}
            }
        }
    }
}

#[test]
fn what_is_offered_is_exactly_what_the_checker_accepts() {
    let made_up = catalogue();
    let mut compared = Compared::default();
    let mut answers_first = asked_first("message.send");
    let Step::AskMeFirst(ask) = &mut answers_first.steps[0] else {
        panic!("expected a question first");
    };
    ask.on_expiry = OnExpiry::Skip;
    for definition in [
        invoices(),
        morning(),
        morning_with_a_yes(),
        asked_first("files.move"),
        asked_first("weather.today"),
        answers_first,
    ] {
        compared.whole_workflow(&definition, &made_up);
    }
    let built_in = builtin_actions();
    for seed in 0..25 {
        for actions in [&made_up, &built_in] {
            compared.whole_workflow(&random_workflow(actions, seed), actions);
        }
    }
    // Enough of both, or the comparison shows little.
    assert!(
        compared.offered > 300 && compared.results > 5 * compared.offered,
        "{compared:?}"
    );
}

#[test]
fn a_covered_step_is_never_offered_the_answer_to_its_own_question() {
    let actions = catalogue();
    let list = |definition: &Definition, input: &str, shape: Shape| -> Vec<String> {
        earlier_results(
            definition,
            &actions,
            &StepId::from("only"),
            Some(input),
            Wanted::Fill(&shape),
        )
        .into_iter()
        .flat_map(|step| step.fields)
        .map(|result| result.words)
        .collect()
    };
    // The move is covered by the question directly before it.
    let mut definition = asked_first("files.move");
    assert_eq!(list(&definition, "replace", Shape::YesNo), [] as [&str; 0]);
    // With a step in between, the answer is an earlier result like any other.
    definition.steps.insert(
        1,
        plainly(
            &StepId::from("look"),
            actions.get(&ActionName::from("weather.today")).unwrap(),
        ),
    );
    assert_eq!(
        list(&definition, "replace", Shape::YesNo),
        [
            "the answer from step 1",
            "whether step 1 was answered",
            "the rain from step 2"
        ]
    );
    // A step that only reads is covered by nothing.
    assert_eq!(
        list(&asked_first("weather.today"), "place", Shape::YesNo).len(),
        2
    );
    // A place is written in the workflow, whatever there is to hand it.
    assert_eq!(list(&definition, "folder", Shape::Text), [] as [&str; 0]);
    assert_eq!(
        list(&definition, "name", Shape::Text),
        ["the summary from step 2"]
    );
}

#[test]
fn nothing_is_offered_to_a_step_that_is_not_there() {
    let actions = catalogue();
    assert_eq!(
        earlier_results(
            &invoices(),
            &actions,
            &StepId::from("nobody"),
            None,
            Wanted::LookAt
        ),
        []
    );
}

#[test]
fn a_result_has_its_words_whether_or_not_it_can_be_used() {
    let definition = morning_with_a_yes();
    let words = |step: &str, field: &[&str]| {
        result_words(
            &definition,
            &Reference {
                step: StepId::from(step),
                field: field.iter().map(|name| (*name).to_owned()).collect(),
            },
        )
    };
    assert_eq!(words("weather", &["summary"]), "the summary from step 1");
    assert_eq!(words("weather", &[]), "the result from step 1");
    assert_eq!(words("plan", &["choice"]), "the choice from step 2.1");
    assert_eq!(words("go", &["approved"]), "the answer from step 2.2");
    assert_eq!(words("go", &["answered"]), "whether step 2.2 was answered");
    assert_eq!(
        words("weather", &["due_date", "year"]),
        "the due date year from step 1"
    );
    // Nobody ever saw the name of a step that is gone.
    assert_eq!(
        words("ghost", &["total"]),
        "the total from a step that was removed"
    );
}

/// Asks for four things, of which two have the same words beside the box and
/// one has none, and then says all four.
fn asks_and_says() -> Definition {
    let field = |name: &str, label: &str, kind| FormField {
        name: name.to_owned(),
        label: label.to_owned(),
        kind,
    };
    let answer = |name: &str| Part::From(Reference::new("ask", [name]));
    let words = |text: &str| Part::Text(text.to_owned());
    let Step::AskMeFirst(question) = approval("ask") else {
        panic!("an approval is a question");
    };
    let mut definition = one_step("notify.show");
    definition.steps = vec![
        Step::AskMeFirst(AskStep {
            answer: AskKind::Form {
                fields: vec![
                    field("detail_1", "Who sent it?", FieldKind::Text),
                    field("detail_2", "How much is it?", FieldKind::Number),
                    field("detail_3", " How much is it? ", FieldKind::Number),
                    field("detail_4", " ", FieldKind::Text),
                ],
            },
            ..question
        }),
        Step::Do(DoStep {
            id: StepId::from("tell"),
            action: ActionName::from("notify.show"),
            connection: None,
            inputs: BTreeMap::from([(
                "message".to_owned(),
                Input::Template(Template(vec![
                    words("From "),
                    answer("detail_1"),
                    words(": "),
                    answer("detail_2"),
                    words(" and "),
                    answer("detail_3"),
                    words(". "),
                    answer("detail_4"),
                ])),
            )]),
        }),
    ];
    definition
}

#[test]
fn what_a_form_asked_goes_by_the_words_beside_its_box_everywhere() {
    let actions = catalogue();
    let mut definition = asks_and_says();
    // The picker, and every other list of what there is to use.
    let offered: Vec<String> = earlier_results(
        &definition,
        &actions,
        &StepId::from("tell"),
        Some("message"),
        Wanted::InText,
    )
    .into_iter()
    .flat_map(|step| step.fields)
    .filter(|field| field.reference.field != ["answered"])
    .map(|field| field.words)
    .collect();
    assert_eq!(
        offered,
        [
            "the answer to \"Who sent it?\" from step 1",
            "the answer to the first \"How much is it?\" from step 1",
            "the answer to the second \"How much is it?\" from step 1",
            // Nobody wrote anything beside it.
            "the fourth answer from step 1",
        ]
    );
    // The step list and the picture, inside the quotes of the message.
    let message = "how a notification saying \"From [the answer to 'Who sent it?' from step 1]: \
                   [the answer to the first 'How much is it?' from step 1] and [the answer to the \
                   second 'How much is it?' from step 1]. [the fourth answer from step 1]\".";
    let line = sentences(&definition, &actions, &LocalZone::utc())
        .into_iter()
        .find(|line| line.step == Some(StepId::from("tell")))
        .expect("the step has a line");
    assert_eq!(line.text, format!("Do: s{message}"));
    let scene = crate::workflows::flow::layout(&definition, &actions, &LocalZone::utc());
    let drawn = scene
        .boxes
        .iter()
        .find(|drawn| drawn.step == Some(StepId::from("tell")))
        .expect("the step has a box");
    assert_eq!(drawn.sentence, format!("S{message}"));

    // The checker, of a box that is there no more. Nobody can say what stood
    // beside it, so it goes by the short name the editor shows.
    let Some(Step::AskMeFirst(ask)) = definition.steps.first_mut() else {
        panic!("the first step asks");
    };
    let AskKind::Form { fields } = &mut ask.answer else {
        panic!("it asks for a few things");
    };
    fields.remove(0);
    let found: Vec<String> = check(&definition, &actions)
        .findings
        .into_iter()
        .filter(|finding| finding.kind == FindingKind::Reference)
        .map(|finding| finding.message)
        .collect();
    assert_eq!(
        found,
        [
            "Step 2 uses an answer called \"detail_1\" from step 1, and step 1 does not give \
             that back."
        ]
    );
}

/// What each built-in step of a workflow offers, by the words of a list.
#[test]
fn what_a_step_is_there_for_comes_first_and_a_mark_is_not_offered() {
    let actions = builtin_actions();
    let Step::AskMeFirst(question) = approval("ask") else {
        panic!("an approval is a question");
    };
    let detail = |name: &str| FormField {
        name: name.to_owned(),
        label: name.to_uppercase(),
        kind: FieldKind::Text,
    };
    let mut definition = one_step("notify.show");
    let first = [
        "files.list",
        "files.read_text",
        "files.copy",
        "files.move",
        "files.make_folder",
        "note.save",
    ]
    .map(|name| {
        plainly(
            &StepId::from(name),
            actions.get(&ActionName::from(name)).unwrap(),
        )
    });
    let asked = [
        AskKind::Approval,
        AskKind::Choice {
            options: vec!["One".to_owned(), "Two".to_owned()],
        },
        AskKind::Form {
            fields: vec![detail("zoo"), detail("ant")],
        },
    ];
    let asked = asked.into_iter().enumerate().map(|(at, answer)| {
        Step::AskMeFirst(AskStep {
            id: StepId::from(format!("ask{at}").as_str()),
            answer,
            ..question.clone()
        })
    });
    definition
        .steps
        .splice(0..0, first.into_iter().chain(asked));

    let results = earlier_results(
        &definition,
        &actions,
        &StepId::from("only"),
        None,
        Wanted::LookAt,
    );
    let offered: Vec<Vec<String>> = results
        .iter()
        .map(|step| {
            let shown = step.fields.iter().filter(|field| field.offered);
            shown.map(|field| field.words.clone()).collect()
        })
        .collect();
    assert_eq!(
        offered,
        [
            vec![
                "the files from step 1",
                "the number of files from step 1",
                "whether the list from step 1 was cut short",
            ],
            vec![
                "the text from step 2",
                "whether the text from step 2 was cut short",
            ],
            vec!["the copy from step 3"],
            vec!["the file from step 4"],
            vec![
                "the folder from step 5",
                "whether the folder from step 5 was new",
            ],
            vec!["the note from step 6"],
            vec!["the answer from step 7", "whether step 7 was answered"],
            vec!["the choice from step 8", "whether step 8 was answered"],
            vec![
                "the answer to \"ZOO\" from step 9",
                "the answer to \"ANT\" from step 9",
                "whether step 9 was answered",
            ],
        ]
    );
    // What is not offered can still be used, by a workflow that does.
    let marks: Vec<&str> = results
        .iter()
        .flat_map(|step| &step.fields)
        .filter(|field| !field.offered)
        .map(|field| field.words.as_str())
        .collect();
    assert_eq!(
        marks,
        [
            "the mark of the copy from step 3",
            "the mark of the file from step 4"
        ]
    );
}
