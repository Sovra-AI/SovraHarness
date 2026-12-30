//! A step that changes something and comes to run ahead of a question, a wait
//! or a **Stop** it used to come after: always said, whichever edit does it.

use std::collections::BTreeMap;

use super::*;
use crate::workflows::builtin::builtin_actions;
use crate::workflows::definition::DoStep;

/// The steps one widening is about, and what it says.
type Said = (Vec<String>, String);

/// What a change says about the order of the steps, and nothing else it says.
fn sooner(definition: &Definition, edits: &[Edit]) -> Vec<Said> {
    widens(definition, edits)
        .into_iter()
        .filter(|(kind, ..)| *kind == WideningKind::RunsSooner)
        .map(|(_, steps, words)| (steps, words))
        .collect()
}

fn told(steps: &[&str], words: &str) -> Said {
    (
        steps.iter().map(|step| (*step).to_owned()).collect(),
        words.to_owned(),
    )
}

/// The case the review found: a question, a look at a folder, then a move.
/// The question does not stand directly before the move, and a no still ends
/// the run before it.
#[test]
fn a_move_that_comes_to_run_before_a_question_is_said() {
    let actions = builtin_actions();
    let folder = if cfg!(windows) {
        "C:\\Inbox"
    } else {
        "/home/sam/Inbox"
    };
    let given = |inputs: &[(&str, &str)]| -> BTreeMap<String, Input> {
        inputs
            .iter()
            .map(|(name, value)| ((*name).to_owned(), text(value)))
            .collect()
    };
    let step = |name: &str, action: &str, inputs: &[(&str, &str)]| {
        Step::Do(DoStep {
            id: id(name),
            action: ActionName::from(action),
            connection: None,
            inputs: given(inputs),
        })
    };
    let definition = workflow(vec![
        approval("ask"),
        step("list", "files.list", &[("folder", folder)]),
        step(
            "move",
            "files.move",
            &[("file", "a.pdf"), ("from", folder), ("into", folder)],
        ),
    ]);
    let applied = apply_edit(&definition, &move_to("move", top(0)), &actions).unwrap();
    assert_eq!(
        applied.widens,
        [Widening {
            kind: WideningKind::RunsSooner,
            steps: vec![id("move"), id("ask")],
            words: "Move \"a.pdf\" from \"Inbox\" into \"Inbox\" before asking you \"Go ahead?\"."
                .to_owned(),
        }]
    );
    // What only reads may come first: nothing is said of the order.
    let applied = apply_edit(&definition, &move_to("list", top(0)), &actions).unwrap();
    assert!(
        applied
            .widens
            .iter()
            .all(|widening| widening.kind != WideningKind::RunsSooner)
    );
}

#[test]
fn every_way_ahead_of_a_question_a_wait_or_a_stop_is_said() {
    // A question, a step that only stands there, and a step that changes
    // something.
    let asked = || {
        workflow(vec![
            approval("ask"),
            wait("pause"),
            act("tell", "notify.show"),
        ])
    };
    let cases: Vec<(&str, Definition, Vec<Edit>, Vec<Said>)> = vec![
        (
            "the step moves to the front",
            asked(),
            vec![move_to("tell", top(0))],
            vec![
                told(
                    &["tell", "ask"],
                    "Show a notification saying \"Hello\" before asking you \"Go ahead?\".",
                ),
                told(
                    &["tell", "pause"],
                    "Show a notification saying \"Hello\" before waiting 1 minute.",
                ),
            ],
        ),
        (
            "the question moves to the end",
            asked(),
            vec![move_to("ask", top(3))],
            vec![told(
                &["tell", "ask"],
                "Show a notification saying \"Hello\" before asking you \"Go ahead?\".",
            )],
        ),
        (
            "the question moves under an If, where it is not always asked",
            workflow(vec![
                approval("ask"),
                branch("check", vec![wait("other")], vec![]),
                act("tell", "notify.show"),
            ]),
            vec![move_to("ask", under("check", 0))],
            vec![told(
                &["tell", "ask"],
                "Show a notification saying \"Hello\", sometimes without asking you \"Go ahead?\" first.",
            )],
        ),
        (
            "the step is taken out and written in again at the front",
            asked(),
            vec![remove("tell"), add(top(0), act("again", "notify.show"))],
            vec![
                told(
                    &["again", "ask"],
                    "Show a notification saying \"Hello\" before asking you \"Go ahead?\".",
                ),
                told(
                    &["again", "pause"],
                    "Show a notification saying \"Hello\" before waiting 1 minute.",
                ),
            ],
        ),
        (
            "one more use of the action, ahead of what every use came after",
            asked(),
            vec![add(top(1), act("more", "notify.show"))],
            vec![told(
                &["more", "pause"],
                "Show a notification saying \"Hello\" before waiting 1 minute.",
            )],
        ),
        (
            "a wait is taken out",
            asked(),
            vec![remove("pause")],
            vec![told(
                &["tell"],
                "Show a notification saying \"Hello\" without waiting 1 minute first.",
            )],
        ),
        (
            "two steps at once",
            workflow(vec![
                approval("ask"),
                wait("pause"),
                act("tell", "notify.show"),
                act("file", "mail.move"),
            ]),
            vec![move_to("ask", top(4))],
            vec![told(
                &["tell", "file", "ask"],
                "Show a notification saying \"Hello\" and move the email called \"Invoice 12\" to the label \"Paid\" \
                 through a Google account before asking you \"Go ahead?\".",
            )],
        ),
        (
            "out from behind an If that can end the workflow",
            workflow(vec![
                branch("check", vec![stop("end")], vec![]),
                act("tell", "notify.show"),
            ]),
            vec![move_to("tell", top(0))],
            vec![told(
                &["tell", "end"],
                "Show a notification saying \"Hello\" before it comes to where it can stop.",
            )],
        ),
        (
            "the Stop moves to where it is met less often",
            workflow(vec![
                branch(
                    "check",
                    vec![branch("deeper", vec![wait("pause")], vec![]), stop("end")],
                    vec![],
                ),
                act("tell", "notify.show"),
            ]),
            vec![move_to("end", under("deeper", 1))],
            vec![told(
                &["tell", "end"],
                "Show a notification saying \"Hello\" in cases where it stopped before.",
            )],
        ),
    ];
    for (what, definition, edits, expected) in cases {
        assert_eq!(sooner(&definition, &edits), expected, "{what}");
    }
}

#[test]
fn a_question_that_goes_with_its_step_is_said_when_a_later_step_relied_on_it() {
    // The question covers the first step, and a no ended the run before the
    // second as well.
    let mut definition = asked_first("mail.move");
    definition.steps.push(act("tell", "notify.show"));
    assert_eq!(
        widens(&definition, &[remove("only"), remove("ask")]),
        [one(
            WideningKind::QuestionRemoved,
            &["ask"],
            "Stop asking you \"Go ahead?\" before it shows a notification saying \"Hello\"."
        )]
    );
    // The very same message under another name is asked about by a question
    // of its own, which stands where the old one did.
    let anew = |edits: &[Edit]| {
        let mut all = vec![remove("only"), remove("ask")];
        all.extend_from_slice(edits);
        widens(&asked_first("mail.move"), &all)
    };
    let again = act("again", "mail.move");
    assert_eq!(
        anew(&[add(top(0), approval("first")), add(top(1), again.clone())]),
        []
    );
    // With none of its own, the old question is missed.
    assert_eq!(
        anew(&[add(top(0), again)]),
        [one(
            WideningKind::QuestionRemoved,
            &["ask"],
            "Stop asking you \"Go ahead?\" before it moves the email called \"Invoice 12\" to the \
             label \"Paid\" through a Google account."
        )]
    );
    // With nothing after it that changes anything, nothing is left uncovered.
    assert_eq!(
        widens(&asked_first("mail.move"), &[remove("only"), remove("ask")]),
        []
    );
}

#[test]
fn an_order_that_only_got_stricter_or_changes_nothing_is_not_said() {
    let definition = workflow(vec![
        act("first", "notify.show"),
        approval("ask"),
        wait("pause"),
        act("tell", "mail.move"),
    ]);
    for edits in [
        // Later, or behind more.
        vec![move_to("first", top(4))],
        vec![move_to("ask", top(0))],
        vec![add(top(0), approval("sooner"))],
        // Two gates that change places stand before the step all the same.
        vec![move_to("pause", top(1))],
        // Into a branch that comes after both.
        vec![
            add(top(4), branch("check", vec![], vec![])),
            move_to("tell", under("check", 0)),
        ],
    ] {
        assert_eq!(sooner(&definition, &edits), [], "{edits:?}");
    }
}

/// Something a run did, and the questions and waits it passed before.
type Ran<'a> = (&'a DoStep, BTreeSet<StepId>);

/// What a run does on one way through: `answers` says how each **If** goes. Whether it is
/// still going after that.
fn way_through<'a>(
    steps: &'a [Step],
    answers: &BTreeMap<StepId, bool>,
    passed: &mut BTreeSet<StepId>,
    ran: &mut Vec<Ran<'a>>,
) -> bool {
    for step in steps {
        match step {
            Step::Do(step) => ran.push((step, passed.clone())),
            Step::AskMeFirst(_) | Step::Wait(_) => {
                passed.insert(step.id().clone());
            }
            Step::If(step) => {
                let list = if answers[&step.id] {
                    &step.then
                } else {
                    &step.otherwise
                };
                if !way_through(list, answers, passed, ran) {
                    return false;
                }
            }
            Step::Stop(_) => return false,
        }
    }
    true
}

/// A step that changes something, and on some way through runs where nothing did the same
/// before, or without a question or a wait that passed first. What does the same is the
/// same call, or for a call that is new what stood under the name of its step.
/// Worked out by going every way through, and not as `widenings` does.
fn gets_ahead(before: &Definition, after: &Definition) -> Option<StepId> {
    let ifs: Vec<StepId> = before
        .outline()
        .iter()
        .chain(&after.outline())
        .filter(|row| matches!(row.step, Step::If(_)))
        .map(|row| row.step.id().clone())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    if ifs.len() > 8 {
        return None;
    }
    let actions = catalogue();
    let changes = |step: &DoStep| {
        let facts = actions.facts(&step.action);
        facts.leaves_computer || facts.strictest_class(&step.inputs).changes()
    };
    let before_it = before.outline();
    let is_the_same =
        |one: &DoStep, other: &DoStep| one.action == other.action && one.inputs == other.inputs;
    let was_there = |step: &DoStep| {
        let mut rows = before_it.iter();
        rows.any(|row| matches!(row.step, Step::Do(old) if is_the_same(old, step)))
    };
    let had_its_name = |step: &DoStep| matches!(before.find(&step.id), Some(Step::Do(old)) if old.action == step.action);
    for way in 0..1_u32 << ifs.len() {
        let answers: BTreeMap<StepId, bool> = ifs
            .iter()
            .enumerate()
            .map(|(bit, id)| (id.clone(), way & (1 << bit) != 0))
            .collect();
        let (mut was, mut now) = (Vec::new(), Vec::new());
        way_through(&before.steps, &answers, &mut BTreeSet::new(), &mut was);
        way_through(&after.steps, &answers, &mut BTreeSet::new(), &mut now);
        for (step, _) in now.iter().filter(|(step, _)| changes(step)) {
            let by_call = was_there(step);
            if !by_call && !had_its_name(step) {
                continue;
            }
            let is_it = |one: &DoStep| {
                if by_call {
                    is_the_same(one, step)
                } else {
                    one.id == step.id
                }
            };
            // More is passed the further a run is, so the last belongs to the last. One
            // more that stays in Sovra is not said, and here some do.
            let mut new: Vec<_> = now.iter().filter(|(one, _)| is_it(one)).collect();
            let old: Vec<_> = was.iter().filter(|(one, _)| is_it(one)).collect();
            let at_most = new.len().min(old.len());
            let mut covered = 0;
            for (_, passed) in old.iter().rev() {
                if new.last().is_some_and(|(_, now)| passed.is_subset(now)) {
                    new.pop();
                    covered += 1;
                }
            }
            if old.is_empty() || covered < at_most {
                return Some(step.id.clone());
            }
        }
    }
    None
}

#[test]
fn whatever_the_edits_a_step_that_gets_ahead_of_a_gate_is_always_said() {
    let (mut ahead, mut quiet) = (0, 0);
    for seed in 0..400_u64 {
        let start = random_workflow(seed, seed % 2 == 0);
        let mut rng = Seeded(seed ^ 0x0AEAD);
        let mut next = 500;
        let mut definition = start;
        for _ in 0..6 {
            // One edit, or two made as one change.
            let mut edits = vec![random_edit(&definition, &mut rng, &mut next)];
            if rng.below(3) == 0 {
                edits.push(random_edit(&definition, &mut rng, &mut next));
            }
            let Ok(applied) = apply_edits(&definition, &edits, &catalogue()) else {
                continue;
            };
            match gets_ahead(&definition, &applied.definition) {
                Some(step) => {
                    ahead += 1;
                    assert!(
                        !applied.widens.is_empty(),
                        "seed {seed}: {step} gets ahead and nothing is said: {edits:?}\n{:#?}",
                        definition.steps
                    );
                }
                None => quiet += 1,
            }
            definition = applied.definition;
        }
    }
    assert!(ahead > 60 && quiet > 200, "{ahead} ahead, {quiet} not");
}
