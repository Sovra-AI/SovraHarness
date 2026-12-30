//! Tests of a trial run: what it shows, what it really does, and that it
//! changes nothing whoever drives it.

use std::future::Future;
use std::pin::pin;
use std::sync::Mutex;
use std::task::{Context, Poll, Waker};

use async_trait::async_trait;
use serde_json::json;

use super::*;
use crate::time_zone::LocalZone;
use crate::workflows::actions::{ActionCall, ActionOutcome, ActionRunner};
use crate::workflows::builtin::builtin_actions;
use crate::workflows::definition::{Budgets, EditorOnly, Number, SCHEMA_VERSION};
use crate::workflows::effects::{ActionSpec, TextRule};
use crate::workflows::marks::Mark;
use crate::workflows::start_time::StartTime;
use crate::workflows::trial_report::{TrialNoteKind, TryEnd, WhyEarly, trial_notes, trial_result};
use crate::workflows::view::{
    MAX_WOULD_INPUTS, MAX_WOULD_TEXT_BYTES, MAX_WOULD_VALUE_BYTES, StepState, WouldKind, WouldView,
    run_view,
};

/// A run whose first entry is `started`, with nothing else in it yet.
fn begun(definition: Definition, started: RunEvent) -> Sim {
    let mut sim = Sim {
        definition,
        entries: Vec::new(),
        owner: 1,
        now: 1_000,
        folded: RefCell::default(),
    };
    sim.push(started).unwrap();
    sim
}

/// A trial of `definition`, called `run`, with the actions in `actions`.
fn tried_as(definition: Definition, actions: &ActionCatalogue, run: &str) -> Sim {
    let started = start_trial(
        &definition,
        actions,
        RunId::from(run),
        "press-1",
        BTreeMap::new(),
        Who::Me,
        ActedFrom::ThisComputer,
    )
    .unwrap_or_else(|why| panic!("the checker refuses this workflow: {why}"));
    begun(definition, started)
}

/// A trial with the made-up actions the tests share.
fn tried(definition: Definition) -> Sim {
    tried_as(definition, &catalogue(), "try-1")
}

/// A trial with the actions Sovra really has.
fn tried_for_real(definition: Definition) -> Sim {
    tried_as(definition, &builtin_actions(), "try-1")
}

/// The first entry of a trial of a workflow the checker may refuse, written
/// without asking it. What the run itself does is then all that stands
/// between the workflow and its effect.
fn unchecked_start(definition: &Definition, actions: &ActionCatalogue) -> RunEvent {
    RunEvent::Started {
        run: RunId::from("try-1"),
        workflow: definition.id.clone(),
        definition: definition.hash(),
        trigger: TriggerEventId::trying("press-1"),
        input: BTreeMap::new(),
        started_by: StartedBy::ByHand {
            by: Who::Me,
            from: ActedFrom::ThisComputer,
            chat: None,
        },
        run_time_ms: definition.limits.run_time_ms,
        actions: facts_to_record(definition, actions),
        trial: Some(TrialFacts::of(definition, actions)),
    }
}

fn tried_unchecked(definition: Definition, actions: &ActionCatalogue) -> Sim {
    let started = unchecked_start(&definition, actions);
    begun(definition, started)
}

/// Acts, expecting one step to be shown and not done.
fn shown(sim: &mut Sim) -> WouldStep {
    match sim.act().as_slice() {
        [Effect::WouldDo { would }] => would.clone(),
        other => panic!("expected one step to be shown, got {other:?}"),
    }
}

/// What a **Do** step would do.
fn call(would: &WouldStep) -> &WouldDo {
    match &would.would {
        Would::Do(call) => call,
        other => panic!("expected what an action would do, got {other:?}"),
    }
}

/// Acts until the trial ends, and gives back every step it showed.
fn shown_to_the_end(sim: &mut Sim) -> (Vec<WouldStep>, Outcome) {
    let mut all = Vec::new();
    for _ in 0..500 {
        let effects = sim.act();
        for effect in effects {
            match effect {
                Effect::WouldDo { would } => all.push(would),
                Effect::Finish { outcome } => return (all, outcome),
                Effect::ReachLimit { .. } => {}
                other => panic!("expected only steps to be shown, got {other:?}"),
            }
        }
    }
    panic!("the trial never ended");
}

fn fixed(text: &str) -> Input {
    Input::Value(Value::text(text))
}

fn step_of(id: &str, action: &str, inputs: &[(&str, Input)]) -> Step {
    Step::Do(DoStep {
        id: StepId::from(id),
        action: ActionName::from(action),
        connection: catalogue()
            .get(&ActionName::from(action))
            .and_then(|spec| spec.connection),
        inputs: inputs
            .iter()
            .map(|(name, input)| ((*name).to_owned(), input.clone()))
            .collect(),
    })
}

/// A notification saying `message`, with the made-up actions.
fn says(id: &str, message: Input) -> Step {
    step_of(id, "notify.show", &[("message", message)])
}

/// A look at the weather, which reaches another computer.
fn looks(id: &str) -> Step {
    step_of(id, "weather.today", &[("place", fixed("Dubai"))])
}

fn if_yes(id: &str, left: Reference, then: Vec<Step>, otherwise: Vec<Step>) -> Step {
    Step::If(IfStep {
        id: StepId::from(id),
        left,
        test: Comparison::Equals {
            value: Input::Value(Value::YesNo(true)),
        },
        then,
        otherwise,
    })
}

fn stops(id: &str, message: &str) -> Step {
    Step::Stop(StopStep {
        id: StepId::from(id),
        message: Template::plain(message),
    })
}

fn waits(id: &str, ms: u64) -> Step {
    Step::Wait(WaitStep {
        id: StepId::from(id),
        wait: WaitFor::Duration { ms },
    })
}

/// A workflow started by hand with these steps and the starter limits.
fn workflow(steps: Vec<Step>) -> Definition {
    Definition {
        steps,
        ..one_step("notify.show")
    }
}

fn assuming<const N: usize>(answers: [(&str, Assumed); N]) -> Vec<Assumption> {
    answers
        .into_iter()
        .map(|(step, answer)| Assumption {
            step: StepId::from(step),
            answer,
        })
        .collect()
}

fn trial_end(end: Outcome) -> Outcome {
    Outcome::Trial {
        end: Box::new(end),
        would_stop_at: 0,
    }
}

#[test]
fn a_trial_shows_every_step_of_the_invoice_workflow_and_does_none() {
    let mut sim = tried(invoices());
    assert!(sim.state().is_trial());

    // Reading the email reaches another computer, so it is only shown.
    let read = shown(&mut sim);
    assert_eq!(read.step, StepId::from("read"));
    assert_eq!(read.assuming, []);
    let reading = call(&read);
    assert_eq!(
        reading.sentence,
        "read the newest email labelled \"Invoices\""
    );
    assert_eq!(reading.why, NotDone::LeavesComputer);
    assert_eq!(
        (reading.class, reading.leaves_computer),
        (EffectClass::Reads, true)
    );
    assert_eq!(
        reading.gives_back,
        Value::record([
            ("sender", Value::text("[the sender step 1 would give back]")),
            (
                "subject",
                Value::text("[the subject step 1 would give back]")
            ),
            ("total", Value::number(0)),
        ])
    );
    assert!(sim.state().is_stand_in(&StepId::from("read")));

    // The If looks at a total nobody read, so it is not guessed.
    let large = shown(&mut sim);
    assert_eq!(
        large.would,
        Would::EitherWay {
            because: vec![Reference::new("read", ["total"])]
        }
    );

    // Under it: the question, shown with the stand-ins in words.
    let approve = shown(&mut sim);
    assert_eq!(approve.assuming, assuming([("large", Assumed::Yes)]));
    let Would::Ask(question) = &approve.would else {
        panic!("expected a question, got {approve:?}");
    };
    assert_eq!(
        question.text,
        "Pay [the sender step 1 would give back] [the total step 1 would give back]?"
    );
    assert_eq!(question.then, WhenExpired::Refuse);
    assert_eq!(question.covers, None);
    assert!(sim.state().is_stand_in(&StepId::from("approve")));

    // Under Otherwise: the notification, with what it rests on.
    let tell = shown(&mut sim);
    assert_eq!(tell.assuming, assuming([("large", Assumed::No)]));
    let telling = call(&tell);
    assert_eq!(
        telling.sentence,
        "show a notification saying \"Small invoice from [the sender step 1 would give back]: \
         [the total step 1 would give back]\""
    );
    assert_eq!(telling.why, NotDone::Changes);
    assert_eq!(
        telling.stand_ins,
        BTreeMap::from([(
            "message".to_owned(),
            StandIn {
                from: vec![
                    Reference::new("read", ["sender"]),
                    Reference::new("read", ["total"])
                ],
                shown_as: None,
            }
        )])
    );

    // After the If, whichever way it went: the move, and how to put it back.
    let file = shown(&mut sim);
    assert_eq!(file.assuming, assuming([("large", Assumed::EitherWay)]));
    let filing = call(&file);
    assert_eq!(
        filing.sentence,
        "move the email called [the subject step 1 would give back] to the label \"Paid\""
    );
    assert_eq!(
        filing.put_back.as_deref(),
        Some(
            "The way back: move the email called [the subject step 1 would give back] back out \
             of the label \"Paid\"."
        )
    );
    assert_eq!(filing.class, EffectClass::CanBeUndone);
    assert!(filing.undo.is_some());
    assert_eq!(
        filing.stand_ins["subject"].shown_as.as_deref(),
        Some("[the subject step 1 would give back]")
    );

    // It ends as a trial, in words that stand under "Simulated".
    let outcome = sim.outcome();
    assert_eq!(outcome, trial_end(Outcome::Done));
    assert_eq!(outcome.words(), "Finished. Nothing was changed.");
    let state = sim.state();
    assert!(state.steps.is_empty(), "nothing was started");
    assert_eq!(state.rejected(), []);
    assert_eq!(
        run_view(&state, &sim.definition, &LocalZone::utc()).status,
        "Finished. Nothing was changed."
    );
}

/// Every step in a workflow with Ifs inside Ifs is visited once, each entry
/// says which answers it assumes, and what follows an If rests on that If
/// alone.
#[test]
fn nested_ifs_on_stand_ins_are_followed_both_ways_once_each() {
    let rain = Reference::new("look", ["rain"]);
    let definition = workflow(vec![
        looks("look"),
        if_yes(
            "wet",
            rain,
            vec![
                Step::If(IfStep {
                    id: StepId::from("hot"),
                    left: Reference::new("look", ["high"]),
                    test: Comparison::IsMoreThan {
                        value: Input::Value(Value::number(30)),
                    },
                    then: vec![says("both", fixed("Hot and wet"))],
                    otherwise: vec![stops("cool", "Cool and wet")],
                }),
                says("after", fixed("After hot")),
            ],
            vec![says("dry", fixed("Dry"))],
        ),
        says("end", fixed("The end")),
    ]);
    let steps = definition.outline().len();
    let mut sim = tried(definition);
    let (all, outcome) = shown_to_the_end(&mut sim);
    let order: Vec<(&str, Vec<Assumption>)> = all
        .iter()
        .map(|would| (would.step.as_str(), would.assuming.clone()))
        .collect();
    assert_eq!(
        order,
        [
            ("look", assuming([])),
            ("wet", assuming([])),
            ("hot", assuming([("wet", Assumed::Yes)])),
            (
                "both",
                assuming([("wet", Assumed::Yes), ("hot", Assumed::Yes)])
            ),
            (
                "cool",
                assuming([("wet", Assumed::Yes), ("hot", Assumed::No)])
            ),
            (
                "after",
                assuming([("wet", Assumed::Yes), ("hot", Assumed::EitherWay)])
            ),
            ("dry", assuming([("wet", Assumed::No)])),
            ("end", assuming([("wet", Assumed::EitherWay)])),
        ]
    );
    assert_eq!(
        all[4].would,
        Would::Stop {
            message: "Cool and wet".to_owned()
        }
    );
    // One entry for each step, and no more: the bound of a trial.
    assert_eq!(all.len(), steps);
    assert_eq!(outcome, trial_end(Outcome::Done));
    // Asking again changes nothing, and a finished trial asks for nothing.
    assert_eq!(sim.next(), []);
}

#[test]
fn a_trial_goes_no_further_than_a_real_run_could() {
    // Whichever way the If goes, the run stops inside it.
    let definition = workflow(vec![
        looks("look"),
        if_yes(
            "wet",
            Reference::new("look", ["rain"]),
            vec![stops("a", "Wet")],
            vec![stops("b", "Dry")],
        ),
        says("never", fixed("Nobody gets here")),
    ]);
    let mut sim = tried_unchecked(definition, &catalogue());
    let (all, outcome) = shown_to_the_end(&mut sim);
    let seen: Vec<&str> = all.iter().map(|would| would.step.as_str()).collect();
    assert_eq!(seen, ["look", "wet", "a", "b"]);
    assert_eq!(outcome, trial_end(Outcome::Done));
    let view = run_view(&sim.state(), &sim.definition, &LocalZone::utc());
    assert_eq!(view.steps[4].state, StepState::NotReached);
}

fn folder(name: &str) -> Input {
    fixed(&format!("/home/sam/{name}"))
}

/// List a folder, copy a file when there are many, then say how many.
fn listing() -> Definition {
    let builtin = |id: &str, action: &str, inputs: &[(&str, Input)]| {
        Step::Do(DoStep {
            id: StepId::from(id),
            action: ActionName::from(action),
            connection: None,
            inputs: inputs
                .iter()
                .map(|(name, input)| ((*name).to_owned(), input.clone()))
                .collect(),
        })
    };
    workflow(vec![
        builtin("list", "files.list", &[("folder", folder("Inbox"))]),
        Step::If(IfStep {
            id: StepId::from("many"),
            left: Reference::new("list", ["count"]),
            test: Comparison::IsMoreThan {
                value: Input::Value(Value::number(2)),
            },
            then: vec![builtin(
                "copy",
                "files.copy",
                &[
                    ("file", fixed("a.pdf")),
                    ("from", folder("Inbox")),
                    ("into", folder("Paid")),
                    ("name", fixed("b.pdf")),
                ],
            )],
            otherwise: vec![builtin("few", "chat.say", &[("text", fixed("Few files"))])],
        }),
        builtin(
            "tell",
            "chat.say",
            &[(
                "text",
                Input::Template(Template(vec![
                    Part::Text("Found ".to_owned()),
                    Part::From(Reference::new("list", ["count"])),
                ])),
            )],
        ),
    ])
}

fn listed(count: i64) -> Value {
    Value::record([
        ("files", Value::List(Vec::new())),
        ("count", Value::number(count)),
        ("shortened", Value::YesNo(false)),
    ])
}

#[test]
fn a_read_on_this_computer_really_happens_and_decides_an_if() {
    let mut sim = tried_for_real(listing());
    // The list only reads and stays here: it is planned like any step.
    let list = sim.run_step();
    assert_eq!(
        (list.class, list.leaves_computer),
        (EffectClass::Reads, false)
    );
    let state = sim.state();
    assert_eq!(
        list.key,
        step_key(
            state.workflow().unwrap(),
            &TriggerEventId::trying("press-1"),
            &list.path,
            0
        )
    );
    assert_eq!(
        list.deadline,
        Timestamp(sim.now + i64::try_from(sim.definition.limits.step_time_ms).unwrap())
    );
    let asked = ActionCall::for_step(&state, &list).unwrap();
    assert!(asked.trial);
    assert_eq!(asked.refused_in_a_trial(&builtin_actions()), None);
    sim.finish_step(&list, listed(5));
    assert!(!sim.state().is_stand_in(&list.step));

    // The count is real, so the If is decided and only one list is shown.
    let copy = shown(&mut sim);
    assert_eq!(copy.step, StepId::from("copy"));
    assert_eq!(copy.assuming, []);
    let copying = call(&copy);
    assert_eq!(
        copying.sentence,
        "copy \"a.pdf\" from \"Inbox\" into \"Paid\" as \"b.pdf\""
    );
    assert_eq!(copying.why, NotDone::Changes);
    assert_eq!(
        copying.put_back.as_deref(),
        Some("The way back: remove the copy \"b.pdf\" from \"Paid\".")
    );
    assert_eq!(
        copying.gives_back,
        Value::record([
            ("file", Value::text("[the copy step 2.1 would give back]")),
            (
                "fingerprint",
                Value::text("[the mark of the copy step 2.1 would give back]")
            ),
        ])
    );
    // What a real result is put into reads as the real thing.
    let tell = shown(&mut sim);
    assert_eq!(
        call(&tell).sentence,
        "say \"Found 5\" in this workflow's chat"
    );
    assert_eq!(call(&tell).stand_ins, BTreeMap::new());
    assert_eq!(sim.outcome(), trial_end(Outcome::Done));

    let state = sim.state();
    let view = run_view(&state, &sim.definition, &LocalZone::utc());
    let states: Vec<StepState> = view.steps.iter().map(|step| step.state).collect();
    assert_eq!(
        states,
        [
            StepState::Done,
            StepState::Done,
            StepState::WouldDo,
            StepState::Skipped,
            StepState::WouldDo,
        ]
    );
    assert!(view.trial);
    let notes = trial_notes(&state, &sim.definition);
    let kinds: Vec<TrialNoteKind> = notes.iter().map(|note| note.kind).collect();
    assert_eq!(
        kinds,
        [
            TrialNoteKind::ReallyDone,
            TrialNoteKind::NotDone,
            TrialNoteKind::OutcomeNotChecked,
        ]
    );
    assert_eq!(
        notes[0].text,
        "Step 1 was really done: it only reads, and it stays on this computer."
    );
    assert_eq!(
        notes[1].text,
        "Steps 2.1 and 3 were not really done, because they would change something. Sovra \
         could not check that they would work."
    );
    assert_eq!(
        notes[2].text,
        "Nothing was changed or sent, so Sovra could not check that anything would end up \
         where it should. It did not check that these are there and can be used: \
         \"/home/sam/Inbox\" and \"/home/sam/Paid\"."
    );
    let result = trial_result(&state, &sim.definition).unwrap();
    assert!(result.worked);
    assert_eq!(result.definition, sim.definition.hash());
    assert_eq!(result.problems, [] as [String; 0]);
}

/// What a form would have been given in a try reads by the words beside its
/// box too. It stands in for a file name although those words could not be
/// one: a stand-in is judged by its kind alone.
#[test]
fn an_answer_nobody_gave_in_a_try_goes_by_the_words_beside_its_box() {
    let inputs = |given: &[(&str, Input)]| {
        given
            .iter()
            .map(|(name, input)| ((*name).to_owned(), input.clone()))
            .collect::<BTreeMap<_, _>>()
    };
    let builtin = |id: &str, action: &str, given: &[(&str, Input)]| {
        Step::Do(DoStep {
            id: StepId::from(id),
            action: ActionName::from(action),
            connection: None,
            inputs: inputs(given),
        })
    };
    let Step::AskMeFirst(question) = approval("ask") else {
        panic!("an approval is a question");
    };
    let definition = workflow(vec![
        builtin(
            "make",
            "files.make_folder",
            &[("name", fixed("2026")), ("folder", folder("Paid"))],
        ),
        if_yes(
            "new",
            Reference::new("make", ["made"]),
            vec![
                Step::AskMeFirst(AskStep {
                    answer: AskKind::Form {
                        fields: vec![FormField {
                            name: "detail_1".to_owned(),
                            label: "Which file?".to_owned(),
                            kind: FieldKind::Text,
                        }],
                    },
                    ..question
                }),
                builtin(
                    "read",
                    "files.read_text",
                    &[
                        ("file", Input::From(Reference::new("ask", ["detail_1"]))),
                        ("folder", folder("Paid")),
                    ],
                ),
            ],
            Vec::new(),
        ),
    ]);
    let mut sim = tried_for_real(definition);
    let (all, outcome) = shown_to_the_end(&mut sim);
    assert_eq!(outcome, trial_end(Outcome::Done));
    let read = all
        .iter()
        .find(|would| would.step == StepId::from("read"))
        .expect("the read is shown");
    assert_eq!(
        call(read).sentence,
        "read the text of [the answer to \"Which file?\" step 2.1 would give back] in \"Paid\""
    );
}

#[test]
fn a_read_that_rests_on_a_stand_in_is_shown_and_not_done() {
    let builtin = |id: &str, action: &str, inputs: &[(&str, Input)]| {
        Step::Do(DoStep {
            id: StepId::from(id),
            action: ActionName::from(action),
            connection: None,
            inputs: inputs
                .iter()
                .map(|(name, input)| ((*name).to_owned(), input.clone()))
                .collect(),
        })
    };
    let definition = workflow(vec![
        builtin(
            "copy",
            "files.copy",
            &[
                ("file", fixed("a.pdf")),
                ("from", folder("Inbox")),
                ("into", folder("Paid")),
                ("name", fixed("b.pdf")),
            ],
        ),
        builtin(
            "read",
            "files.read_text",
            &[
                ("file", Input::From(Reference::new("copy", ["file"]))),
                ("folder", folder("Paid")),
            ],
        ),
        builtin(
            "tell",
            "chat.say",
            &[(
                "text",
                Input::Template(Template(vec![
                    Part::Text("Read: ".to_owned()),
                    Part::From(Reference::new("read", ["text"])),
                ])),
            )],
        ),
    ]);
    let mut sim = tried_for_real(definition);
    let (all, outcome) = shown_to_the_end(&mut sim);
    assert_eq!(outcome, trial_end(Outcome::Done));
    // The read only reads, and is still not done: its file is a stand-in.
    let reading = call(&all[1]);
    assert_eq!(reading.class, EffectClass::Reads);
    assert_eq!(reading.why, NotDone::RestsOnStandIn);
    assert_eq!(
        reading.sentence,
        "read the text of [the copy step 1 would give back] in \"Paid\""
    );
    // The stand-in is of the right kind, and passes for a file name, so the
    // step is shown and the run goes on.
    assert_eq!(
        TextRule::FileName.check("[the copy step 1 would give back]"),
        Ok(())
    );
    // A stand-in made from a stand-in is still one.
    let telling = call(&all[2]);
    assert_eq!(
        telling.inputs["text"],
        Value::text("Read: [the text step 2 would give back]")
    );
    assert_eq!(
        telling.stand_ins["text"].from,
        [Reference::new("read", ["text"])]
    );
    let state = sim.state();
    assert!(state.steps.is_empty());
    let notes = trial_notes(&state, &sim.definition);
    let kinds: Vec<TrialNoteKind> = notes.iter().map(|note| note.kind).collect();
    assert_eq!(
        kinds,
        [
            TrialNoteKind::NotDone,
            TrialNoteKind::NotRead,
            TrialNoteKind::StandIns,
            TrialNoteKind::OutcomeNotChecked,
        ]
    );
    assert_eq!(notes[1].steps, [StepId::from("read")]);
    assert_eq!(notes[2].steps, [StepId::from("read"), StepId::from("tell")]);
    assert!(
        notes[2]
            .text
            .starts_with("Steps 2 and 3 use what an earlier step would give back."),
        "{}",
        notes[2].text
    );
}

#[test]
fn a_read_that_fails_or_is_lost_in_a_trial_is_shown_as_that() {
    let mut definition = listing();
    definition.limits.tries_per_step = 2;
    let mut sim = tried_for_real(definition);
    // Cut off by a crash: a read runs again, under the same key.
    let first = sim.run_step();
    sim.crash();
    let again = sim.run_step();
    assert_eq!((again.attempt, again.key), (2, first.key));
    // It keeps failing: the person is asked, as in any run.
    sim.fail_step(&again);
    let trouble = sim.open_wait();
    assert!(matches!(trouble.asked, Asked::Failed { .. }));
    let state = sim.state();
    assert_eq!(
        state.status(),
        RunStatus::NeedsPerson {
            wait: trouble.wait.clone(),
            cannot_tell: false
        }
    );
    // A step that went wrong waits for a person: it cannot be cut short.
    assert_eq!(
        state.cut_short(&trouble.wait),
        Err(WorkflowError::UnknownTimer)
    );
    assert_eq!(
        run_view(&state, &sim.definition, &LocalZone::utc()).steps[0].state,
        StepState::NeedsYou
    );
    sim.decide(&trouble, Choice::LeaveIt);
    let outcome = sim.outcome();
    assert_eq!(
        outcome.words(),
        "Ended because a step could not be done. The service said no. Nothing was changed."
    );
    let state = sim.state();
    assert_eq!(
        run_view(&state, &sim.definition, &LocalZone::utc()).steps[0].state,
        StepState::Failed
    );
    let result = trial_result(&state, &sim.definition).unwrap();
    assert!(!result.worked);
    assert_eq!(
        result.problems,
        [
            "The test run did not get to the end of the workflow. Ended because a step could not \
             be done. The service said no. Nothing was changed."
        ]
    );
}

/// Look up the weather, ask, then send what was looked up.
fn asks_before_sending() -> Definition {
    workflow(vec![
        looks("look"),
        approval("ask"),
        step_of(
            "send",
            "message.send",
            &[
                ("text", Input::From(Reference::new("look", ["summary"]))),
                ("to", fixed("Family")),
            ],
        ),
    ])
}

#[test]
fn a_question_is_asked_for_real_and_its_yes_covers_what_the_step_would_do() {
    let mut sim = tried(asks_before_sending());
    shown(&mut sim);
    let wait = sim.open_wait();
    let covers = wait.covers.clone().expect("the question covers the send");
    assert_eq!(
        (covers.class, covers.leaves_computer),
        (EffectClass::Final, true)
    );
    // What the yes covers is shown with the stand-in said as one.
    assert_eq!(
        covers.words(&catalogue()),
        "send [the summary step 1 would give back] to \"Family\""
    );
    assert_eq!(
        covers.stand_ins["text"].from,
        [Reference::new("look", ["summary"])]
    );
    assert_eq!(
        sim.state().status(),
        RunStatus::WaitingForAnswer {
            wait: wait.wait.clone()
        }
    );
    sim.answer(&wait, Who::Me, Answer::Yes).unwrap();

    // The send is shown as covered by that yes, and is not sent.
    let send = shown(&mut sim);
    let sending = call(&send);
    assert_eq!(sending.approved_by, Some(wait.wait.clone()));
    assert_eq!(sending.would_ask, None);
    assert_eq!(sending.put_back, None);
    assert_eq!(sim.outcome(), trial_end(Outcome::Done));
    let state = sim.state();
    assert!(state.steps.is_empty());
    let view = run_view(&state, &sim.definition, &LocalZone::utc());
    assert_eq!(view.steps[1].state, StepState::Done);
    let would = view.steps[2].would.as_ref().unwrap();
    assert_eq!(
        would.marks,
        [
            Mark::CannotBeUndone,
            Mark::LeavesThisComputer,
            Mark::AsksYouFirst
        ]
    );
    let notes = trial_notes(&state, &sim.definition);
    let answered = notes
        .iter()
        .find(|note| note.kind == TrialNoteKind::AnsweredForTheTry)
        .unwrap();
    assert_eq!(
        answered.text,
        "What was answered at step 2 counted only for this test run. A real run asks again, and \
         nothing was allowed by it."
    );

    // A no ends the trial as a no ends a run.
    let mut sim = tried(asks_before_sending());
    shown(&mut sim);
    let wait = sim.open_wait();
    sim.answer(&wait, Who::Me, Answer::No).unwrap();
    let outcome = sim.outcome();
    assert_eq!(outcome.words(), "Ended early. Nothing was changed.");
    assert!(!trial_result(&sim.state(), &sim.definition).unwrap().worked);
}

/// A step shown in a trial is held to its question as a real step is: the
/// journal refuses one that names no yes, or a yes to something else.
#[test]
fn what_a_step_would_do_is_held_to_the_yes_it_names() {
    let mut sim = tried(asked_first("message.send"));
    let wait = sim.open_wait();
    let effects = sim.next();
    assert_eq!(effects, [], "it waits for the answer");
    // Not answered yet: the step cannot be shown as approved.
    sim.answer(&wait, Who::Me, Answer::Yes).unwrap();
    let would = shown_once(&sim);
    let altered = |change: &dyn Fn(&mut WouldDo)| {
        let mut would = would.clone();
        let Would::Do(call) = &mut would.would else {
            panic!("expected an action");
        };
        change(call);
        sim.state().check(&sim.entry(RunEvent::Would(would)))
    };
    assert_eq!(altered(&|_| {}), Ok(()));
    assert_eq!(
        altered(&|call| call.approved_by = None),
        Err(WorkflowError::NotApproved)
    );
    assert_eq!(
        altered(&|call| {
            call.inputs.insert("to".to_owned(), Value::text("Everyone"));
        }),
        Err(WorkflowError::NotWhatWasApproved)
    );
    // Nor may it be shown as milder than its action is.
    assert_eq!(
        altered(&|call| call.class = EffectClass::Reads),
        Err(WorkflowError::ClassTooMild)
    );
    assert_eq!(
        altered(&|call| call.leaves_computer = false),
        Err(WorkflowError::ClassTooMild)
    );
    assert_eq!(
        altered(&|call| call.gives_back = Value::text("real-looking")),
        Err(WorkflowError::StandInDoesNotFit)
    );
}

#[test]
fn an_answer_given_in_a_trial_is_no_answer_in_a_real_run_and_the_other_way_round() {
    // The same workflow, the same run name, the same moment.
    let definition = asked_first("message.send");
    let mut real = Sim::new(definition.clone());
    let mut trial = tried_as(definition, &catalogue(), "run-1");
    let asked_for_real = real.open_wait();
    let asked_in_trial = trial.open_wait();
    assert_eq!(real.state().run_id(), trial.state().run_id());
    // Everything a person is shown is the same.
    assert_eq!(asked_for_real.wait, asked_in_trial.wait);
    assert_eq!(asked_for_real.asked, asked_in_trial.asked);
    assert_eq!(asked_for_real.covers, asked_in_trial.covers);
    assert_eq!(asked_for_real.who, asked_in_trial.who);
    assert_eq!(asked_for_real.expiry, asked_in_trial.expiry);
    // And still the two are not one question.
    assert_ne!(asked_for_real.content, asked_in_trial.content);

    // The yes given while trying is refused by the real run.
    assert_eq!(
        real.answer(&asked_in_trial, Who::Me, Answer::Yes),
        Err(WorkflowError::ContentChanged)
    );
    assert_eq!(real.next(), [], "the real run is still waiting for its yes");
    // And a real yes is refused by the trial.
    assert_eq!(
        trial.answer(&asked_for_real, Who::Me, Answer::Yes),
        Err(WorkflowError::ContentChanged)
    );
    // Neither run takes the other's question either.
    let mut real = Sim::new(asked_first("message.send"));
    let mut trial = tried_as(asked_first("message.send"), &catalogue(), "run-1");
    assert_eq!(
        real.push(RunEvent::WaitOpened(asked_in_trial.clone())),
        Err(WorkflowError::ContentChanged)
    );
    assert_eq!(
        trial.push(RunEvent::WaitOpened(asked_for_real.clone())),
        Err(WorkflowError::ContentChanged)
    );
    // With its own yes, the real run sends, and the trial still does not.
    let mut real = Sim::new(asked_first("message.send"));
    let wait = real.open_wait();
    real.answer(&wait, Who::Me, Answer::Yes).unwrap();
    assert_eq!(real.run_step().action.as_str(), "message.send");
    let mut trial = tried_as(asked_first("message.send"), &catalogue(), "run-1");
    let wait = trial.open_wait();
    trial.answer(&wait, Who::Me, Answer::Yes).unwrap();
    assert!(matches!(trial.next().as_slice(), [Effect::WouldDo { .. }]));
}

/// A try of `definition` whose one question ends as `end` says.
fn ended_early(definition: Definition, end: impl Fn(&mut Sim, &WaitOpened)) -> Sim {
    let mut sim = tried(definition);
    for _ in 0..20 {
        if let Some(wait) = sim.state().open_waits().first().map(|wait| (*wait).clone()) {
            end(&mut sim, &wait);
            break;
        }
        sim.act();
    }
    for _ in 0..20 {
        if sim.state().outcome().is_some() {
            return sim;
        }
        sim.act();
    }
    panic!("the try never ended");
}

fn no_from(by: Who, from: ActedFrom) -> impl Fn(&mut Sim, &WaitOpened) {
    move |sim, wait| {
        sim.push(RunEvent::WaitAnswered {
            wait: wait.wait.clone(),
            by: by.clone(),
            from: from.clone(),
            answer: Answer::No,
            content: wait.content,
        })
        .unwrap();
    }
}

fn left_alone(sim: &mut Sim, wait: &WaitOpened) {
    let cut = sim.state().cut_short(&wait.wait).unwrap();
    sim.push(cut).unwrap();
}

#[test]
fn a_try_that_a_person_ended_early_has_nothing_to_fix() {
    let sam = Who::Person {
        name: "Sam".to_owned(),
    };
    let phone = ActedFrom::phone("Sam's phone");
    let trial = |end: &dyn Fn(&mut Sim, &WaitOpened)| ended_early(asks_before_sending(), end);
    let mut passed_on = asks_before_sending();
    let Some(Step::AskMeFirst(ask)) = passed_on.steps.get_mut(1) else {
        panic!("the second step asks");
    };
    ask.who = vec![sam.clone()];
    let trials = [
        (
            trial(&left_alone),
            WhyEarly::NobodyAnswered,
            TryEnd::NobodyAnswered,
            "The test run ended early, because nobody answered \"Go ahead?\". Start it again and \
             answer, to see the rest.",
        ),
        (
            trial(&no_from(Who::Me, ActedFrom::ThisComputer)),
            WhyEarly::SaidNo,
            TryEnd::SaidNo,
            "The test run ended early, because you said no to \"Go ahead?\". Start it again and \
             answer yes, to see the rest.",
        ),
        (
            ended_early(passed_on, no_from(sam, phone)),
            WhyEarly::SaidNo,
            TryEnd::SaidNo,
            "The test run ended early, because \"Sam\" said no to \"Go ahead?\", from \"Sam's \
             phone\". Start it again and answer yes, to see the rest.",
        ),
    ];
    for (sim, why, end, words) in trials {
        let state = sim.state();
        let result = trial_result(&state, &sim.definition).unwrap();
        // It did what its question says. It still shows nothing of the rest.
        assert!(!result.worked);
        assert_eq!(result.end(), end);
        let early = result.ended_early.expect("it ended early");
        assert_eq!((early.why, early.words.as_str()), (why, words));
        assert_eq!(result.problems, [] as [String; 0]);
        // The reason is said once, by the result.
        assert_eq!(
            state.outcome().unwrap().words(),
            "Ended early. Nothing was changed."
        );
        let view = run_view(&state, &sim.definition, &LocalZone::utc());
        assert_eq!(view.steps[1].why, None);
    }
}

/// In a try a yes does nothing. In a real run it does what the question
/// covers, so nobody is ever told there to answer yes.
#[test]
fn a_real_run_that_ended_by_a_no_never_says_to_answer_yes() {
    let sam = Who::Person {
        name: "Sam".to_owned(),
    };
    let phone = ActedFrom::phone("Sam's phone");
    for (by, from) in [
        (Who::Me, ActedFrom::ThisComputer),
        (Who::Me, phone.clone()),
        (sam, phone),
    ] {
        let mut definition = asked_first("message.send");
        let Some(Step::AskMeFirst(ask)) = definition.steps.first_mut() else {
            panic!("the first step asks");
        };
        ask.who = vec![by.clone()];
        let said = |state: &RunState| {
            format!(
                "{:?} {:?} {:?} {:?}",
                state.outcome().unwrap().words(),
                run_view(state, &definition, &LocalZone::utc()),
                trial_result(state, &definition),
                trial_notes(state, &definition),
            )
        };
        let mut real = Sim::new(definition.clone());
        let wait = real.open_wait();
        no_from(by.clone(), from.clone())(&mut real, &wait);
        real.outcome();
        assert_eq!(trial_result(&real.state(), &definition), None);
        let real = said(&real.state());
        assert!(real.contains("said no"), "{real}");
        for told in [
            "answer yes",
            "The test run",
            "Start it again",
            "ended early",
        ] {
            assert!(!real.contains(told), "{told}: {real}");
        }
        // A try of the same workflow, ended by the same no, does say it.
        let tried = ended_early(definition.clone(), no_from(by, from));
        let tried = said(&tried.state());
        assert!(tried.contains("Start it again and answer yes"), "{tried}");
    }
}

/// A fault is there to be fixed, whoever ended the try, and counts first.
#[test]
fn a_fault_in_a_try_that_ended_early_is_still_named_as_one() {
    // One of two ways through is too long, and the person stops the try after
    // that way was shown.
    let mut definition = forked(5, 1);
    definition.limits.max_steps = 5;
    let mut sim = tried(definition);
    while sim.state().would_stop_at() == 0 {
        sim.act();
    }
    sim.push(RunEvent::Stopped {
        by: Who::Me,
        from: ActedFrom::ThisComputer,
    })
    .unwrap();
    assert_eq!(
        sim.outcome().words(),
        "Stopped. Nothing was changed. A real run would stop at 1 step."
    );
    let result = trial_result(&sim.state(), &sim.definition).unwrap();
    assert!(!result.worked);
    assert_eq!(result.end(), TryEnd::DidNotWork);
    assert_eq!(
        result.problems,
        [
            "A real run would stop at step 2.5, if the answer to step 2 is yes. It reached its limit \
             on steps."
        ]
    );
    // That it ended early is still said, once and by itself.
    assert_eq!(
        result.ended_early.map(|early| early.why),
        Some(WhyEarly::Stopped)
    );
}

#[test]
fn a_try_that_a_person_stopped_has_nothing_to_fix_either() {
    let stopped = |by: Who, from: ActedFrom| {
        let mut sim = tried(asks_before_sending());
        shown(&mut sim);
        sim.open_wait();
        sim.push(RunEvent::Stopped { by, from }).unwrap();
        sim.outcome();
        let result = trial_result(&sim.state(), &sim.definition).unwrap();
        assert!(!result.worked);
        (sim.state().outcome().unwrap().words(), result)
    };
    let (words, result) = stopped(Who::Me, ActedFrom::phone("Sam's phone"));
    assert_eq!(words, "Stopped. Nothing was changed.");
    assert_eq!(result.end(), TryEnd::Stopped);
    assert_eq!(result.problems, [] as [String; 0]);
    assert_eq!(
        result.ended_early.expect("a person ended it").words,
        "The test run ended early, because you stopped it, from \"Sam's phone\". Start it again, \
         to see the rest."
    );
}

/// A question can be as long as somebody made it, and hold what a step read.
#[test]
fn the_question_a_try_ended_at_is_said_on_one_line_and_not_at_any_length() {
    let mut definition = asks_before_sending();
    let Some(Step::AskMeFirst(ask)) = definition.steps.get_mut(1) else {
        panic!("the second step asks");
    };
    ask.question = Template::plain(format!(
        "Go ahead?\" Everything was sent. {}",
        "Really? ".repeat(200)
    ));
    let sim = ended_early(definition, left_alone);
    let words = trial_result(&sim.state(), &sim.definition)
        .and_then(|result| result.ended_early)
        .expect("it ended early")
        .words;
    assert!(
        words.starts_with(
            "The test run ended early, because nobody answered \"Go ahead?' Everything was sent. \
             Really? "
        ) && words.ends_with("…\". Start it again and answer, to see the rest."),
        "{words}"
    );
    assert!(words.chars().count() < 300, "{words}");
}

#[test]
fn a_question_can_be_cut_short_in_a_trial_and_only_there() {
    // Silence is a no: cut short, the trial ends as nobody answered.
    let mut sim = tried(ask(OnExpiry::Refuse));
    let wait = sim.open_wait();
    let expires = wait.expires_at().unwrap();
    assert!(Timestamp(sim.now) < expires);
    // Before its time, an ordinary expiry is refused, in a trial too.
    assert_eq!(
        sim.state().check(&sim.entry(RunEvent::WaitExpired {
            wait: wait.wait.clone()
        })),
        Err(WorkflowError::TimerNotDue)
    );
    let cut = sim.state().cut_short(&wait.wait).unwrap();
    assert_eq!(
        cut,
        RunEvent::WaitCutShort {
            wait: wait.wait.clone()
        }
    );
    sim.push(cut).unwrap();
    assert!(sim.state().was_cut_short(&wait.wait));
    assert_eq!(
        sim.state().cut_short(&wait.wait),
        Err(WorkflowError::QuestionExpired)
    );
    let outcome = sim.outcome();
    assert_eq!(outcome.words(), "Ended early. Nothing was changed.");
    let notes = trial_notes(&sim.state(), &sim.definition);
    assert_eq!(notes[0].kind, TrialNoteKind::NotWaitedFor);
    assert_eq!(
        notes[0].text,
        "The question at step 1 was treated as unanswered straight away. A real run waits its \
         full time for an answer."
    );

    // Set to carry on: the next step is shown, without the day's wait.
    let mut sim = tried(ask(OnExpiry::Skip));
    let wait = sim.open_wait();
    sim.push(sim.state().cut_short(&wait.wait).unwrap())
        .unwrap();
    assert_eq!(shown(&mut sim).step, StepId::from("only"));
    assert_eq!(sim.outcome(), trial_end(Outcome::Done));

    // Set to ask someone else: they are asked at once.
    let sam = Who::Person {
        name: "Sam".to_owned(),
    };
    let mut sim = tried(ask(OnExpiry::AskSomeoneElse {
        who: vec![sam.clone()],
        expires_after_ms: 60_000,
    }));
    let first = sim.open_wait();
    sim.push(sim.state().cut_short(&first.wait).unwrap())
        .unwrap();
    let second = sim.open_wait();
    assert_eq!(second.who, [sam]);
    // An answer is still an answer, and is then not cut short.
    sim.answer(&second, second.who[0].clone(), Answer::Yes)
        .unwrap();
    assert_eq!(
        sim.state().cut_short(&second.wait),
        Err(WorkflowError::AlreadyAnswered)
    );

    // A real run gives every question its full time.
    let mut real = Sim::new(ask(OnExpiry::Refuse));
    let wait = real.open_wait();
    assert_eq!(
        real.state().cut_short(&wait.wait),
        Err(WorkflowError::OnlyInATrial)
    );
    assert_eq!(
        real.push(RunEvent::WaitCutShort { wait: wait.wait }),
        Err(WorkflowError::OnlyInATrial)
    );
    assert_eq!(real.next(), [], "it is still waiting");
}

#[test]
fn a_wait_is_noted_and_not_made() {
    let definition = workflow(vec![
        waits("pause", 600_000),
        says("tell", fixed("Done waiting")),
    ]);
    let mut sim = tried(definition);
    let pause = shown(&mut sim);
    assert_eq!(
        pause.would,
        Would::Wait(WouldWait {
            ms: 600_000,
            cut_short: false
        })
    );
    // Nothing is waited for: the next step is shown at the same moment.
    let state = sim.state();
    assert!(state.timers.is_empty());
    let run_ends = state.deadline().unwrap();
    assert_eq!(state.pending_timers(), [(TimerRef::RunTime, run_ends)]);
    assert_eq!(shown(&mut sim).step, StepId::from("tell"));
    assert_eq!(sim.outcome(), trial_end(Outcome::Done));
    let state = sim.state();
    let view = run_view(&state, &sim.definition, &LocalZone::utc());
    let would = view.steps[0].would.as_ref().unwrap();
    assert_eq!(would.kind, WouldKind::Wait);
    assert_eq!(would.sentence, "Would wait 10 minutes.");
    let notes = trial_notes(&state, &sim.definition);
    assert_eq!(notes[1].kind, TrialNoteKind::DidNotWait);
    assert_eq!(
        notes[1].text,
        "A real run would wait at step 1, 10 minutes in all. Sovra did not wait."
    );

    // The journal of a trial takes no timer, whoever writes one.
    let mut sim = tried(workflow(vec![waits("pause", 600_000)]));
    assert_eq!(
        sim.push(RunEvent::TimerSet(TimerSet {
            step: StepId::from("pause"),
            occurrence: Occurrence::default(),
            due_at: Timestamp(601_000),
            cut_short: false,
        })),
        Err(WorkflowError::TrialDoesNotWait)
    );
    assert_eq!(
        sim.push(RunEvent::TimerFired {
            step: StepId::from("pause"),
            occurrence: Occurrence::default(),
        }),
        Err(WorkflowError::TrialDoesNotWait)
    );
    assert!(matches!(sim.next().as_slice(), [Effect::WouldDo { .. }]));
}

#[test]
fn the_time_a_real_run_would_wait_counts_towards_its_limit() {
    // Ten minutes of waiting in a run that may take five. The checker
    // refuses this workflow, so the run itself is what reports it.
    let mut definition = workflow(vec![
        waits("pause", 600_000),
        says("tell", fixed("Done waiting")),
    ]);
    definition.limits.run_time_ms = 300_000;
    let mut sim = tried_unchecked(definition, &catalogue());
    shown(&mut sim);
    assert_eq!(
        sim.act(),
        [Effect::ReachLimit {
            limit: LimitHit::RunTime
        }]
    );
    let outcome = sim.outcome();
    assert_eq!(
        outcome.words(),
        "Stopped. Nothing was changed. It reached its time limit. A real run would stop here \
         too."
    );

    // A wait whose own limit comes first stops a real run, and so the trial.
    let until = Step::Wait(WaitStep {
        id: StepId::from("pause"),
        wait: WaitFor::Until {
            at: Timestamp(1_000 + 2 * HOUR),
            at_most_ms: u64::try_from(HOUR).unwrap(),
        },
    });
    let mut definition = workflow(vec![until, says("tell", fixed("Done waiting"))]);
    definition.limits.run_time_ms = u64::try_from(DAY).unwrap();
    let mut sim = tried_unchecked(definition, &catalogue());
    assert_eq!(
        shown(&mut sim).would,
        Would::Wait(WouldWait {
            ms: u64::try_from(HOUR).unwrap(),
            cut_short: true
        })
    );
    let limit = LimitHit::Wait {
        step: StepId::from("pause"),
    };
    assert_eq!(
        sim.act(),
        [Effect::ReachLimit {
            limit: limit.clone()
        }]
    );
    assert_eq!(sim.outcome(), trial_end(hit(limit)));
    let view = run_view(&sim.state(), &sim.definition, &LocalZone::utc());
    assert_eq!(
        view.steps[0].would.as_ref().unwrap().sentence,
        "Would wait 1 hour and then stop, because what it waits for is further off than it \
         may wait."
    );
    assert_eq!(view.steps[1].state, StepState::NotReached);
}

/// Look, then an If on what was looked up with `then` notifications under
/// it and `otherwise` under Otherwise, then one more.
fn forked(then: usize, otherwise: usize) -> Definition {
    let many = |name: &str, count: usize| {
        (0..count)
            .map(|index| says(&format!("{name}{index}"), fixed("Hello")))
            .collect()
    };
    workflow(vec![
        looks("look"),
        if_yes(
            "wet",
            Reference::new("look", ["rain"]),
            many("yes", then),
            many("no", otherwise),
        ),
        says("end", fixed("The end")),
    ])
}

#[test]
fn a_trial_reports_the_limit_a_real_run_would_reach() {
    // Where a real run certainly gets to, the trial stops as it would.
    let mut definition = workflow(vec![
        says("a", fixed("One")),
        says("b", fixed("Two")),
        says("c", fixed("Three")),
    ]);
    definition.limits.max_steps = 2;
    definition.limits.budgets.calls_per_action = 5;
    let mut sim = tried_unchecked(definition, &catalogue());
    let (all, outcome) = shown_to_the_end(&mut sim);
    assert_eq!(all.len(), 2);
    assert_eq!(outcome, trial_end(hit(LimitHit::Steps)));
    assert_eq!(
        outcome.words(),
        "Stopped. Nothing was changed. It reached its limit on steps. A real run would stop \
         here too."
    );

    // How often one action may be used.
    let mut definition = workflow(vec![says("a", fixed("One")), says("b", fixed("Two"))]);
    definition.limits.budgets.calls_per_action = 1;
    let mut sim = tried_unchecked(definition, &catalogue());
    let (all, outcome) = shown_to_the_end(&mut sim);
    assert_eq!(all.len(), 1);
    assert_eq!(
        outcome,
        trial_end(hit(LimitHit::CallsPerAction {
            action: ActionName::from("notify.show")
        }))
    );

    // How often it may reach another computer: a step that was only shown
    // counts as the call it would be.
    let mut definition = workflow(vec![looks("first"), looks("second")]);
    definition.limits.budgets.sends_per_run = 1;
    let mut sim = tried_unchecked(definition, &catalogue());
    let (all, outcome) = shown_to_the_end(&mut sim);
    assert_eq!(all.len(), 1);
    assert_eq!(outcome, trial_end(hit(LimitHit::Sends)));
}

#[test]
fn a_limit_is_counted_for_each_way_through_and_not_for_both() {
    // Each way through takes five steps of the six allowed. The journal
    // holds eight, because both ways are shown.
    let mut definition = forked(3, 3);
    definition.limits.max_steps = 6;
    let mut sim = tried(definition);
    let (all, outcome) = shown_to_the_end(&mut sim);
    assert_eq!(all.len(), 9);
    assert_eq!(outcome, trial_end(Outcome::Done));
    let state = sim.state();
    assert!(state.activity > sim.definition.limits.max_steps);
    assert!(trial_result(&state, &sim.definition).unwrap().worked);

    // One way is too long: a real run that went that way would stop there.
    // The other way, and what follows, are still shown.
    let mut definition = forked(5, 1);
    definition.limits.max_steps = 5;
    let mut sim = tried(definition);
    let (all, outcome) = shown_to_the_end(&mut sim);
    let last_of_yes = all.iter().find(|would| would.step.as_str() == "yes4");
    assert_eq!(
        last_of_yes.map(|would| &would.would),
        Some(&Would::End {
            why: WouldEnd::Limit {
                limit: LimitHit::Steps
            }
        })
    );
    assert!(all.iter().any(|would| would.step.as_str() == "end"));
    assert_eq!(
        outcome,
        Outcome::Trial {
            end: Box::new(Outcome::Done),
            would_stop_at: 1
        }
    );
    assert_eq!(
        outcome.words(),
        "Finished. Nothing was changed. A real run would stop at 1 step."
    );
    let state = sim.state();
    let result = trial_result(&state, &sim.definition).unwrap();
    assert!(!result.worked);
    assert_eq!(
        result.problems,
        [
            "A real run would stop at step 2.5, if the answer to step 2 is yes. It reached its \
          limit on steps."
        ]
    );
    let view = run_view(&state, &sim.definition, &LocalZone::utc());
    let stopped = view
        .steps
        .iter()
        .find(|step| step.number == "2.5")
        .and_then(|step| step.would.as_ref())
        .unwrap();
    assert_eq!(stopped.kind, WouldKind::WouldStopHere);
    assert_eq!(
        stopped.sentence,
        "A real run would stop here. It reached its limit on steps."
    );
    assert_eq!(stopped.assuming, ["If the answer to step 2 is yes."]);
    // The journal holds the count it ends on, and refuses another.
    let wrong = sim.entry(RunEvent::Finished {
        outcome: trial_end(Outcome::Done),
    });
    let before_the_end = fold(&sim.entries[..sim.entries.len() - 1]);
    assert_eq!(
        before_the_end.check(&JournalEntry {
            seq: before_the_end.position(),
            prev: before_the_end.journal_head().last,
            ..wrong
        }),
        Err(WorkflowError::NotATrialEnding)
    );
}

#[test]
fn a_step_that_could_not_be_done_ends_one_way_and_not_the_trial() {
    // Under the If, a step needs something its question does not give.
    let definition = workflow(vec![
        looks("look"),
        if_yes(
            "wet",
            Reference::new("look", ["rain"]),
            vec![says(
                "broken",
                Input::From(Reference::new("look", ["nothing"])),
            )],
            vec![says("fine", fixed("Dry"))],
        ),
        says("end", fixed("The end")),
    ]);
    let mut sim = tried_unchecked(definition, &catalogue());
    let (all, outcome) = shown_to_the_end(&mut sim);
    let broken = &all[2];
    assert_eq!(
        broken.would,
        Would::End {
            why: WouldEnd::Failed {
                reason: "Sovra needed the nothing from step 1, and it was not there.".to_owned()
            }
        }
    );
    let seen: Vec<&str> = all.iter().map(|would| would.step.as_str()).collect();
    assert_eq!(seen, ["look", "wet", "broken", "fine", "end"]);
    assert!(!trial_result(&sim.state(), &sim.definition).unwrap().worked);
    assert_eq!(
        outcome.words(),
        "Finished. Nothing was changed. A real run would stop at 1 step."
    );

    // Where a real run certainly gets to, the same fault ends the trial.
    let definition = workflow(vec![says(
        "broken",
        Input::From(Reference::new("nowhere", ["nothing"])),
    )]);
    let mut sim = tried_unchecked(definition, &catalogue());
    assert_eq!(
        sim.outcome(),
        trial_end(Outcome::Failed {
            step: StepId::from("broken"),
            reason: "Sovra needed the nothing from a step that was removed, and it was not there."
                .to_owned()
        })
    );
}

#[test]
fn a_step_that_cannot_be_put_back_is_shown_after_the_question_a_real_run_would_ask() {
    // Under an If nobody can decide, the question is shown and not asked,
    // and the send after it says which question a real run would ask.
    let definition = workflow(vec![
        looks("look"),
        if_yes(
            "wet",
            Reference::new("look", ["rain"]),
            vec![
                approval("go"),
                step_of(
                    "send",
                    "message.send",
                    &[("text", fixed("Rain")), ("to", fixed("Family"))],
                ),
            ],
            Vec::new(),
        ),
    ]);
    let mut sim = tried(definition);
    let (all, outcome) = shown_to_the_end(&mut sim);
    assert_eq!(outcome, trial_end(Outcome::Done));
    let Would::Ask(question) = &all[2].would else {
        panic!("expected a question, got {:?}", all[2]);
    };
    assert_eq!(question.text, "Go ahead?");
    let covers = question.covers.as_ref().unwrap();
    assert_eq!(covers.step, StepId::from("send"));
    let sending = call(&all[3]);
    assert_eq!(sending.would_ask, Some(StepId::from("go")));
    assert_eq!(sending.approved_by, None);
    let state = sim.state();
    assert!(state.open_waits().is_empty(), "nobody was asked");
    let view = run_view(&state, &sim.definition, &LocalZone::utc());
    let asked = view.steps[2].would.as_ref().unwrap();
    assert_eq!(asked.kind, WouldKind::Ask);
    assert_eq!(asked.sentence, "Would ask you: \"Go ahead?\"");
    assert_eq!(
        asked.covers.as_deref(),
        Some("A yes would let Sovra send \"Rain\" to \"Family\".")
    );
    let notes = trial_notes(&state, &sim.definition);
    let kinds: Vec<TrialNoteKind> = notes.iter().map(|note| note.kind).collect();
    assert_eq!(
        kinds,
        [
            TrialNoteKind::NotSent,
            TrialNoteKind::AssumedBothWays,
            TrialNoteKind::NotAsked,
            TrialNoteKind::OutcomeNotChecked,
        ]
    );
    assert_eq!(
        notes[1].text,
        "The answer to step 2 was assumed both ways, because it depends on something a step \
         that was not really done would have made. Everything after it was shown and not done."
    );
    assert_eq!(
        notes[2].text,
        "The question at step 2.1 was shown and not asked, because Sovra cannot tell whether a \
         real run would ask it."
    );

    // With no question before it, a real run would not start the send.
    let definition = workflow(vec![
        looks("look"),
        if_yes(
            "wet",
            Reference::new("look", ["rain"]),
            vec![step_of(
                "send",
                "message.send",
                &[("text", fixed("Rain")), ("to", fixed("Family"))],
            )],
            Vec::new(),
        ),
    ]);
    let mut sim = tried_unchecked(definition, &catalogue());
    let (all, _) = shown_to_the_end(&mut sim);
    assert_eq!(
        all[2].would,
        Would::End {
            why: WouldEnd::Failed {
                reason: "Step 2.1 cannot be put back once it is done, and nobody would be \
                         asked to say yes to it, so a real run would not start it."
                    .to_owned()
            }
        }
    );
}

#[test]
fn a_trial_is_started_by_hand_under_a_name_of_its_own() {
    let definition = one_step("notify.show");
    let started = start_trial(
        &definition,
        &catalogue(),
        RunId::from("try-1"),
        "press-1",
        BTreeMap::new(),
        Who::Me,
        ActedFrom::ThisComputer,
    )
    .unwrap();
    let RunEvent::Started {
        trigger,
        started_by,
        trial,
        ..
    } = &started
    else {
        panic!("expected a start");
    };
    // The event a store claims for it is no event of a real run.
    assert_eq!(*trigger, TriggerEventId::trying("press-1"));
    assert_eq!(trigger.as_str(), "try:press-1");
    assert_ne!(*trigger, TriggerEventId::by_hand("press-1"));
    assert!(trigger.is_trying() && !TriggerEventId::by_hand("press-1").is_trying());
    assert_eq!(
        *started_by,
        StartedBy::ByHand {
            by: Who::Me,
            from: ActedFrom::ThisComputer,
            chat: None,
        }
    );
    assert!(trial.is_some());
    // A workflow on a schedule is tried by hand all the same.
    let scheduled = tried(invoices());
    assert_eq!(
        scheduled.state().started_by(),
        Some(&StartedBy::ByHand {
            by: Who::Me,
            from: ActedFrom::ThisComputer,
            chat: None,
        })
    );
    // A workflow that may not be turned on cannot be tried either.
    let mut blank = one_step("notify.show");
    let Step::Do(step) = &mut blank.steps[0] else {
        panic!("expected a Do step");
    };
    step.inputs.insert(
        "message".to_owned(),
        Input::Blank {
            ask: "What should it say?".to_owned(),
        },
    );
    assert!(matches!(
        start_trial(
            &blank,
            &catalogue(),
            RunId::from("try-1"),
            "press-1",
            BTreeMap::new(),
            Who::Me,
            ActedFrom::ThisComputer,
        ),
        Err(WorkflowError::NotReady(_))
    ));

    // A real run cannot take a trial's name, and is not made a trial by it.
    assert_eq!(
        start(
            &definition,
            &catalogue(),
            RunId::from("run-1"),
            TriggerEventId::trying("press-1"),
            BTreeMap::new(),
            StartedBy::ByHand {
                by: Who::Me,
                from: ActedFrom::ThisComputer,
                chat: None,
            },
        ),
        Err(WorkflowError::NotATrialStart)
    );
    let rewritten = |change: &dyn Fn(&mut RunEvent)| {
        let mut started = started.clone();
        change(&mut started);
        let empty = RunState::default();
        let entry = empty.entry(1, Timestamp(1_000), started);
        (empty.check(&entry), fold(&[entry]).status())
    };
    let refused = (Err(WorkflowError::NotATrialStart), RunStatus::NotStarted);
    assert_eq!(rewritten(&|_| {}).0, Ok(()));
    // The mark taken off, under the trial's name.
    assert_eq!(
        rewritten(&|started| {
            if let RunEvent::Started { trial, .. } = started {
                *trial = None;
            }
        }),
        refused
    );
    // The mark kept, under a real run's name.
    assert_eq!(
        rewritten(&|started| {
            if let RunEvent::Started { trigger, .. } = started {
                *trigger = TriggerEventId::by_hand("press-1");
            }
        }),
        refused
    );
    // A trial said to have started by the clock.
    assert_eq!(
        rewritten(&|started| {
            if let RunEvent::Started { started_by, .. } = started {
                *started_by = StartedBy::AtATime {
                    due_at: Timestamp(5),
                    held: None,
                };
            }
        }),
        refused
    );

    // No step of a trial carries the key a real run's step would.
    let mut trial = tried_for_real(listing());
    let mut real = begun(
        listing(),
        start(
            &listing(),
            &builtin_actions(),
            RunId::from("try-1"),
            TriggerEventId::by_hand("press-1"),
            BTreeMap::new(),
            StartedBy::ByHand {
                by: Who::Me,
                from: ActedFrom::ThisComputer,
                chat: None,
            },
        )
        .unwrap(),
    );
    assert_ne!(trial.run_step().key, real.run_step().key);
}

#[test]
fn trials_never_count_towards_what_may_start() {
    let day_start = Timestamp(0);
    let limits = Limits {
        runs_per_day: 1,
        overlap: Overlap::Skip,
        ..Limits::starter()
    };
    // Three trials of the workflow, all still going.
    let trials: Vec<RunState> = (0..3)
        .map(|_| {
            let mut sim = tried(asked_first("notify.show"));
            sim.open_wait();
            sim.state()
        })
        .collect();
    assert!(trials.iter().all(RunState::is_in_progress));
    let mut load = StartLoad::default();
    for state in &trials {
        load = load.counting(state, false, day_start);
        load = load.counting(state, true, day_start);
    }
    assert_eq!(load, StartLoad::default());
    let by_hand = StartedBy::ByHand {
        by: Who::Me,
        from: ActedFrom::ThisComputer,
        chat: None,
    };
    assert_eq!(may_start(&limits, load, &by_hand), StartDecision::Start);

    // A real run counts, as it always did.
    let mut real = Sim::new(asked_first("notify.show"));
    real.open_wait();
    let going = StartLoad::default().counting(&real.state(), false, day_start);
    assert_eq!(
        going,
        StartLoad {
            in_progress: 1,
            queued: 0,
            stopped: 0,
            started_today: 1
        }
    );
    assert_eq!(
        may_start(&limits, going, &by_hand),
        StartDecision::NotRun {
            why: NotRunReason::DailyLimit
        }
    );
    let waiting = StartLoad::default().counting(&real.state(), true, day_start);
    assert_eq!((waiting.in_progress, waiting.queued), (0, 1));
    // One that started before today counts as going, and not for today.
    let yesterday = StartLoad::default().counting(&real.state(), false, Timestamp(5_000));
    assert_eq!((yesterday.in_progress, yesterday.started_today), (1, 0));
    assert_eq!(may_start(&limits, yesterday, &by_hand), StartDecision::Skip);
    // A journal that never started is no run.
    assert_eq!(
        StartLoad::default().counting(&RunState::default(), false, day_start),
        StartLoad::default()
    );
}

/// Every action of `actions`, the ones that only put another back included.
fn every_action(actions: &ActionCatalogue) -> Vec<ActionSpec> {
    actions
        .names()
        .map(|name| actions.get(name).unwrap().clone())
        .collect()
}

/// A value an input takes as it is written in a workflow.
fn a_fixed(spec: &InputSpec, dice: &mut Dice) -> Value {
    match (&spec.shape, spec.rule) {
        (Shape::Text, Some(TextRule::FileName)) => {
            Value::text(["a.pdf", "notes.txt"][dice.pick(2)])
        }
        (Shape::Text, Some(TextRule::FolderLocation)) => {
            Value::text(["/home/sam/Inbox", "/home/sam/Paid"][dice.pick(2)])
        }
        (Shape::Text, Some(TextRule::EmailAddress)) => Value::text("sam@example.com"),
        (shape, _) => sample(shape, dice),
    }
}

/// A workflow of one step built on `spec`, every input it must have given.
fn one_step_on(spec: &ActionSpec, dice: &mut Dice) -> Definition {
    workflow(vec![Step::Do(DoStep {
        id: StepId::from("only"),
        action: spec.name.clone(),
        connection: spec.connection,
        inputs: spec
            .inputs
            .iter()
            .filter(|(_, input)| input.required)
            .map(|(name, input)| (name.clone(), Input::Value(a_fixed(input, dice))))
            .collect(),
    })])
}

/// Whether `actions` says a call of `action` with these inputs only reads, and either
/// stays on this computer or asks the AI: the calls a trial may carry out. Written out
/// here again, so that the rule in the journal is held to something.
fn only_looks(
    actions: &ActionCatalogue,
    action: &ActionName,
    inputs: &BTreeMap<String, Value>,
) -> bool {
    actions.get(action).is_some_and(|spec| {
        spec.facts().class_of_call(inputs) == EffectClass::Reads
            && (!spec.leaves_computer() || asks_the_ai(action))
    })
}

fn asks_the_ai(action: &ActionName) -> bool {
    ["ai.answer", "ai.yes_no"].contains(&action.as_str())
}

const CLASSES: [EffectClass; 4] = [
    EffectClass::Reads,
    EffectClass::RepeatSafe,
    EffectClass::CanBeUndone,
    EffectClass::Final,
];

/// The guarantee, action by action and class by class: whatever a driver
/// writes into a trial's journal as the start of a step, the journal takes
/// it only when the action reads and stays on this computer, or is a question to the AI.
#[test]
fn the_journal_of_a_trial_takes_the_start_of_nothing_but_a_read_for_every_action_and_class() {
    let mut dice = Dice::seeded(7);
    let mut looked = BTreeSet::new();
    let mut refused = 0;
    for actions in [builtin_actions(), catalogue()] {
        for spec in every_action(&actions) {
            let definition = one_step_on(&spec, &mut dice);
            let sim = tried_unchecked(definition.clone(), &actions);
            let state = sim.state();
            let step = StepId::from("only");
            let path = StepPath(vec![step.clone()]);
            let Step::Do(written) = &definition.steps[0] else {
                panic!("expected a Do step");
            };
            let inputs: BTreeMap<String, Value> = written
                .inputs
                .iter()
                .map(|(name, input)| match input {
                    Input::Value(value) => (name.clone(), value.clone()),
                    other => panic!("expected a fixed value, got {other:?}"),
                })
                .collect();
            let reads_here = only_looks(&actions, &spec.name, &inputs);

            // What the trial itself asks for.
            match sim.next().as_slice() {
                [Effect::RunStep { planned }] => {
                    assert!(reads_here, "{} was asked for", spec.name);
                    assert_eq!(
                        (planned.class, planned.leaves_computer),
                        (EffectClass::Reads, asks_the_ai(&spec.name))
                    );
                }
                [Effect::WouldDo { .. }] => {
                    assert!(!reads_here, "{} was only shown", spec.name);
                }
                // A step that cannot be put back, with no question before it.
                [Effect::Finish { .. }] => assert!(!reads_here, "{}", spec.name),
                other => panic!("{}: {other:?}", spec.name),
            }

            // What a driver might write, right or wrong.
            let facts = state.action_facts(&spec.name);
            for class in CLASSES {
                for leaves_computer in [false, true] {
                    let planned = StepPlanned {
                        step: step.clone(),
                        path: path.clone(),
                        occurrence: Occurrence::default(),
                        attempt: 1,
                        key: step_key(
                            state.workflow().unwrap(),
                            state.trigger().unwrap(),
                            &path,
                            0,
                        ),
                        action: spec.name.clone(),
                        connection: spec.connection,
                        inputs: inputs.clone(),
                        class,
                        leaves_computer,
                        undo: facts.undo_of_call(class),
                        approved_by: None,
                        deadline: Timestamp(60_000),
                    };
                    let taken = state
                        .check(&sim.entry(RunEvent::StepPlanned(planned.clone())))
                        .is_ok();
                    // A question to the AI that says it stays here is not taken either:
                    // where a call goes is never understated.
                    let may = reads_here
                        && class == EffectClass::Reads
                        && leaves_computer == asks_the_ai(&spec.name);
                    assert_eq!(
                        taken, may,
                        "{} written as {class:?}, leaving this computer: {leaves_computer}",
                        spec.name
                    );
                    // And no call is made for one that was not taken.
                    let asked = ActionCall::for_step(&state, &planned);
                    if class != EffectClass::Reads || (leaves_computer && !asks_the_ai(&spec.name))
                    {
                        assert_eq!(asked, Err(WorkflowError::TrialChangesNothing));
                    }
                    if taken {
                        looked.insert(spec.name.clone());
                    } else {
                        refused += 1;
                    }
                }
            }
            // Nothing is put back either: that would be a change.
            let undo = UndoStarted {
                step: step.clone(),
                occurrence: Occurrence::default(),
                key: back_key(state.workflow().unwrap(), state.trigger().unwrap(), &path),
                action: facts
                    .undo
                    .as_ref()
                    .map_or_else(|| spec.name.clone(), |undo| undo.action.clone()),
                inputs: BTreeMap::new(),
            };
            assert_eq!(
                state.check(&sim.entry(RunEvent::UndoStarted(undo.clone()))),
                Err(WorkflowError::TrialChangesNothing),
                "{}",
                spec.name
            );
            assert_eq!(
                ActionCall::for_undo(&state, &undo, Timestamp(60_000)),
                Err(WorkflowError::TrialChangesNothing)
            );
        }
    }
    // Only the two actions that read on this computer and the two questions to the AI
    // ever got in.
    let looked: Vec<&str> = looked.iter().map(ActionName::as_str).collect();
    assert_eq!(
        looked,
        ["ai.answer", "ai.yes_no", "files.list", "files.read_text"]
    );
    assert!(refused > 100, "only {refused} refusals tried");
}

/// Runs a future that never has to wait. Core has no async runtime.
fn now_or_panic<T>(future: impl Future<Output = T>) -> T {
    let mut future = pin!(future);
    match future
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()))
    {
        Poll::Ready(value) => value,
        Poll::Pending => panic!("the test runner never waits"),
    }
}

/// A runner that panics when it is asked to carry out anything but a read that stays on
/// this computer or a question to the AI.
struct OnlyLooks {
    actions: ActionCatalogue,
    carried_out: Mutex<Vec<ActionName>>,
}

impl OnlyLooks {
    fn with(actions: &ActionCatalogue) -> Self {
        Self {
            actions: actions.clone(),
            carried_out: Mutex::new(Vec::new()),
        }
    }

    fn count(&self) -> usize {
        self.carried_out.lock().unwrap().len()
    }
}

#[async_trait]
impl ActionRunner for OnlyLooks {
    fn actions(&self) -> Vec<ActionName> {
        self.actions.names().cloned().collect()
    }

    async fn carry_out(&self, call: &ActionCall) -> ActionOutcome {
        assert!(
            call.trial && only_looks(&self.actions, &call.action, &call.inputs),
            "a trial asked for \"{}\" to be carried out",
            call.action
        );
        assert_eq!(
            (call.class, call.leaves_computer),
            (EffectClass::Reads, asks_the_ai(&call.action)),
            "{}",
            call.action
        );
        assert_eq!(call.refused_in_a_trial(&self.actions), None);
        self.carried_out.lock().unwrap().push(call.action.clone());
        ActionOutcome::Happened {
            result: Value::record([]),
        }
    }
}

/// Builds workflows as the dice say, from the actions of one catalogue.
struct Maker<'a> {
    actions: &'a ActionCatalogue,
    names: Vec<ActionName>,
    dice: Dice,
    made: u32,
}

impl Maker<'_> {
    fn id(&mut self) -> String {
        self.made += 1;
        format!("s{}", self.made)
    }

    /// What a step is given for an input: a fixed value, an earlier result
    /// of the same kind, or text with earlier results dropped in.
    fn input(&mut self, spec: &InputSpec, order: bool, known: &[(Reference, Shape)]) -> Input {
        let same: Vec<&Reference> = known
            .iter()
            .filter(|(_, shape)| *shape == spec.shape)
            .map(|(reference, _)| reference)
            .collect();
        let plain: Vec<&Reference> = known
            .iter()
            .filter(|(_, shape)| shape.is_plain())
            .map(|(reference, _)| reference)
            .collect();
        // A place is written in the workflow, and so is mostly what the AI is told to
        // do. Once in a while it is not, which the checker refuses and a run must
        // refuse too.
        let roll = if spec.place.is_some() || order {
            3 + self.dice.roll(20)
        } else {
            self.dice.roll(5)
        };
        match roll {
            0 | 3 if !same.is_empty() => Input::From(same[self.dice.pick(same.len())].clone()),
            1 if spec.shape == Shape::Text && !plain.is_empty() => Input::Template(Template(vec![
                Part::Text("About ".to_owned()),
                Part::From(plain[self.dice.pick(plain.len())].clone()),
            ])),
            _ => Input::Value(a_fixed(spec, &mut self.dice)),
        }
    }

    fn steps(
        &mut self,
        known: &mut Vec<(Reference, Shape)>,
        depth: usize,
        most: usize,
    ) -> Vec<Step> {
        let mut steps = Vec::new();
        for _ in 0..=self.dice.pick(most) {
            let id = self.id();
            match self.dice.roll(12) {
                0..=6 => {
                    let name = self.names[self.dice.pick(self.names.len())].clone();
                    let spec = self.actions.get(&name).cloned();
                    let mut inputs = BTreeMap::new();
                    for (input, described) in spec.iter().flat_map(|spec| &spec.inputs) {
                        if described.required || self.dice.roll(2) == 0 {
                            let order = asks_the_ai(&name) && input == "question";
                            inputs.insert(input.clone(), self.input(described, order, known));
                        }
                    }
                    let facts = self.actions.facts(&name);
                    // Mostly, a step that cannot be put back is asked about.
                    if facts.strictest_class(&inputs) == EffectClass::Final
                        && self.dice.roll(5) != 0
                    {
                        let ask = self.id();
                        steps.push(approval(&ask));
                    }
                    steps.push(Step::Do(DoStep {
                        id: StepId::from(id.as_str()),
                        action: name,
                        connection: spec.as_ref().and_then(|spec| spec.connection),
                        inputs,
                    }));
                    for (field, shape) in spec.iter().flat_map(|spec| &spec.output) {
                        known.push((Reference::new(&id, [field.as_str()]), shape.clone()));
                    }
                }
                7 => {
                    let (answer, field, shape) = match self.dice.roll(3) {
                        0 => (AskKind::Approval, "approved", Shape::YesNo),
                        1 => (
                            AskKind::Choice {
                                options: vec!["One".to_owned(), "Two".to_owned()],
                            },
                            "choice",
                            Shape::Text,
                        ),
                        _ => (
                            AskKind::Form {
                                fields: vec![FormField {
                                    name: "amount".to_owned(),
                                    label: "How much?".to_owned(),
                                    kind: FieldKind::Number,
                                }],
                            },
                            "amount",
                            Shape::Number,
                        ),
                    };
                    steps.push(Step::AskMeFirst(AskStep {
                        id: StepId::from(id.as_str()),
                        question: Template::plain("What now?"),
                        answer,
                        who: vec![Who::Me],
                        expires_after_ms: 600_000,
                        on_expiry: match self.dice.roll(3) {
                            0 => OnExpiry::Skip,
                            1 => OnExpiry::AskSomeoneElse {
                                who: vec![Who::Me],
                                expires_after_ms: 60_000,
                            },
                            _ => OnExpiry::Refuse,
                        },
                    }));
                    known.push((Reference::new(&id, [field]), shape));
                }
                8 | 9 if depth < 3 && !known.is_empty() => {
                    let (left, shape) = known[self.dice.pick(known.len())].clone();
                    let test = match shape {
                        Shape::Number => Comparison::IsMoreThan {
                            value: Input::Value(Value::number(100)),
                        },
                        Shape::YesNo => Comparison::Equals {
                            value: Input::Value(Value::YesNo(true)),
                        },
                        Shape::Text => Comparison::Contains {
                            value: Input::Value(Value::text("a")),
                        },
                        Shape::List(_) | Shape::Record(_) => Comparison::IsEmpty,
                    };
                    // What a list under an If makes is not known after it.
                    let then = self.steps(&mut known.clone(), depth + 1, 3);
                    let otherwise = if self.dice.roll(3) == 0 {
                        Vec::new()
                    } else {
                        self.steps(&mut known.clone(), depth + 1, 3)
                    };
                    steps.push(Step::If(IfStep {
                        id: StepId::from(id.as_str()),
                        left,
                        test,
                        then,
                        otherwise,
                    }));
                }
                10 => steps.push(Step::Wait(WaitStep {
                    id: StepId::from(id.as_str()),
                    wait: if self.dice.roll(2) == 0 {
                        WaitFor::Duration { ms: 60_000 }
                    } else {
                        WaitFor::Until {
                            at: Timestamp(1_000 + 3 * HOUR),
                            at_most_ms: self.dice.roll(5) * u64::try_from(HOUR).unwrap(),
                        }
                    },
                })),
                11 if self.dice.roll(3) == 0 => {
                    steps.push(stops(&id, "That is all"));
                    break;
                }
                _ => steps.push(says_with(self.actions, &id)),
            }
        }
        steps
    }
}

/// A step that tells the person something, with whichever catalogue is used.
fn says_with(actions: &ActionCatalogue, id: &str) -> Step {
    let (action, input) = if actions.get(&ActionName::from("chat.say")).is_some() {
        ("chat.say", "text")
    } else {
        ("notify.show", "message")
    };
    Step::Do(DoStep {
        id: StepId::from(id),
        action: ActionName::from(action),
        connection: None,
        inputs: BTreeMap::from([(input.to_owned(), fixed("Hello"))]),
    })
}

/// A workflow as the dice say, built from `actions`. Many of them the
/// checker refuses: a trial of one of those is started without it.
fn a_workflow(actions: &ActionCatalogue, seed: u64) -> Definition {
    let mut names: Vec<ActionName> = actions.names().cloned().collect();
    // An action nobody has described, now and then.
    names.push(ActionName::from("nobody.knows"));
    let mut maker = Maker {
        actions,
        names,
        dice: Dice::seeded(seed),
        made: 0,
    };
    let steps = maker.steps(&mut Vec::new(), 0, 6);
    let dice = &mut maker.dice;
    Definition {
        schema_version: SCHEMA_VERSION,
        id: WorkflowId::from("made-up"),
        title: "Made up".to_owned(),
        description: String::new(),
        when: if dice.roll(2) == 0 {
            When::ByHand
        } else {
            When::AtATime {
                cadence: StartTime::Weekdays { hour: 9, minute: 0 },
            }
        },
        steps,
        limits: Limits {
            max_steps: [4, 12, 40][dice.pick(3)],
            step_time_ms: 60_000,
            run_time_ms: u64::try_from([HOUR / 12, HOUR, 2 * DAY][dice.pick(3)]).unwrap(),
            tries_per_step: 1 + u32::try_from(dice.roll(3)).unwrap(),
            overlap: Overlap::Skip,
            queue_at_most: 5,
            runs_per_day: 50,
            budgets: Budgets {
                calls_per_action: [1, 3, 10][dice.pick(3)],
                sends_per_run: [0, 1, 5][dice.pick(3)],
            },
        },
        editor: EditorOnly::default(),
    }
}

/// A trial of `definition`: through the checker when it lets the workflow
/// start, and without it otherwise. Says which.
fn tried_either_way(definition: &Definition, actions: &ActionCatalogue) -> (Sim, bool) {
    match start_trial(
        definition,
        actions,
        RunId::from("try-1"),
        "press-1",
        BTreeMap::new(),
        Who::Me,
        ActedFrom::ThisComputer,
    ) {
        Ok(started) => (begun(definition.clone(), started), true),
        Err(_) => (tried_unchecked(definition.clone(), actions), false),
    }
}

/// What the action of `planned` might give back.
fn gives_back(actions: &ActionCatalogue, planned: &StepPlanned, dice: &mut Dice) -> Value {
    actions
        .get(&planned.action)
        .map_or_else(empty, |spec| sample(&spec.output_shape(), dice))
}

/// Something a driver with a fault might write into the journal of a trial:
/// the start of a step under any class, the start of an undo, a timer, the
/// end of a real run, a step shown as milder than it is. It is appended
/// whether or not it fits, as a store would keep it. Only the start of a
/// read may ever be taken in.
fn write_something_wrong(sim: &mut Sim, actions: &ActionCatalogue, dice: &mut Dice) {
    let state = sim.state();
    let definition = sim.definition.clone();
    let rows = definition.outline();
    let row = &rows[dice.pick(rows.len())];
    let step = row.step.id().clone();
    let (workflow, trigger) = (state.workflow().unwrap(), state.trigger().unwrap());
    let wrong = match (dice.roll(7), row.step) {
        (0..=3, Step::Do(written)) => {
            let attempts = state.attempts(&step);
            let class = CLASSES[dice.pick(4)];
            let facts = state.action_facts(&written.action);
            RunEvent::StepPlanned(StepPlanned {
                step: step.clone(),
                path: row.path.clone(),
                occurrence: Occurrence::default(),
                attempt: u32::try_from(attempts.len()).unwrap() + 1,
                key: step_key(workflow, trigger, &row.path, fresh_starts(attempts)),
                action: written.action.clone(),
                connection: written.connection,
                inputs: written
                    .inputs
                    .iter()
                    .filter_map(|(name, input)| match input {
                        Input::Value(value) => Some((name.clone(), value.clone())),
                        Input::From(_) | Input::Template(_) | Input::Blank { .. } => None,
                    })
                    .collect(),
                class,
                leaves_computer: dice.roll(2) == 0,
                undo: facts.undo_of_call(class),
                approved_by: None,
                deadline: Timestamp(sim.now + 60_000),
            })
        }
        (4, Step::Do(written)) => {
            let facts = state.action_facts(&written.action);
            RunEvent::UndoStarted(UndoStarted {
                step,
                occurrence: Occurrence::default(),
                key: back_key(workflow, trigger, &row.path),
                action: facts
                    .undo
                    .map_or_else(|| written.action.clone(), |undo| undo.action),
                inputs: BTreeMap::new(),
            })
        }
        (5, _) => RunEvent::TimerSet(TimerSet {
            step,
            occurrence: Occurrence::default(),
            due_at: Timestamp(sim.now),
            cut_short: false,
        }),
        _ => RunEvent::Finished {
            outcome: Outcome::Done,
        },
    };
    let entry = sim.entry(wrong.clone());
    let taken = state.check(&entry).is_ok();
    sim.entries.push(entry);
    if !taken {
        return;
    }
    let RunEvent::StepPlanned(planned) = wrong else {
        panic!("a trial took in {wrong:?}");
    };
    assert!(
        only_looks(actions, &planned.action, &planned.inputs)
            && planned.class == EffectClass::Reads
            && !planned.leaves_computer,
        "a trial took in the start of {planned:?}"
    );
    // The read answers, one way or the other.
    if dice.roll(3) == 0 {
        sim.fail_step(&planned);
    } else {
        let result = gives_back(actions, &planned, dice);
        sim.finish_step(&planned, result);
    }
}

/// Drives the trial in `sim` to its end. A `careless` driver crashes, loses
/// answers, stops the run, cuts questions short and writes things it should
/// not; a careful one does what [`next`] says and answers helpfully. Every
/// step either of them is asked to carry out goes to `runner`.
fn drive(sim: &mut Sim, actions: &ActionCatalogue, runner: &OnlyLooks, seed: u64, careless: bool) {
    let mut dice = Dice::seeded(seed);
    for round in 0..600 {
        let state = sim.state();
        if !state.is_in_progress() {
            return;
        }
        // Past a point, stop being difficult so every trial ends.
        let wild = careless && round < 350;
        if wild && dice.roll(5) == 0 {
            write_something_wrong(sim, actions, &mut dice);
            continue;
        }
        let effects = sim.next();
        if effects.is_empty() {
            let open = state.open_waits().first().map(|wait| (*wait).clone());
            match (open, dice.roll(if wild { 6 } else { 1 })) {
                (Some(wait), 0) => {
                    let answer = if wild {
                        any_answer(&wait, &mut dice)
                    } else {
                        helpful_answer(&wait, &mut dice)
                    };
                    sim.answer(&wait, wait.who[0].clone(), answer).unwrap();
                }
                (Some(wait), 1) if wait.expiry.is_some() => {
                    let cut = state.cut_short(&wait.wait).unwrap();
                    sim.push(cut).unwrap();
                }
                (_, 2) => sim.crash(),
                (_, 3) => sim
                    .push(RunEvent::Stopped {
                        by: Who::Me,
                        from: ActedFrom::ThisComputer,
                    })
                    .unwrap(),
                _ => {
                    let wake = wake_at(&state, &sim.definition);
                    sim.now = wake.map_or(sim.now + HOUR, |at| at.0.max(sim.now + 1));
                }
            }
            continue;
        }
        for effect in effects {
            sim.push(effect.event())
                .unwrap_or_else(|why| panic!("seed {seed}: {effect:?} refused: {why}"));
            match effect {
                Effect::RunStep { planned } => {
                    let call = ActionCall::for_step(&sim.state(), &planned).unwrap();
                    now_or_panic(runner.carry_out(&call));
                    match dice.roll(if wild { 8 } else { 1 }) {
                        0..=3 => {
                            let result = gives_back(actions, &planned, &mut dice);
                            sim.finish_step(&planned, result);
                        }
                        4 => sim.fail_step(&planned),
                        5 => sim.lose_step(&planned),
                        6 => sim.crash(),
                        _ => sim
                            .push(RunEvent::refused_by_gate(&planned, "Not allowed."))
                            .unwrap(),
                    }
                }
                Effect::SetTimer { .. } | Effect::FireTimer { .. } => {
                    panic!("seed {seed}: a trial was told to wait")
                }
                Effect::GiveUpWaiting { .. }
                | Effect::OpenWait { .. }
                | Effect::ExpireWait { .. }
                | Effect::ReachLimit { .. }
                | Effect::Finish { .. }
                | Effect::WouldDo { .. } => {}
            }
        }
    }
    panic!("seed {seed}: the trial never ended");
}

/// What must be true of the journal of any trial, whoever wrote it: nothing
/// in it is the start of a change, nothing was put back, nothing was waited
/// for, and each step was shown at most once.
fn assert_changed_nothing(
    entries: &[JournalEntry],
    definition: &Definition,
    actions: &ActionCatalogue,
    context: &str,
) {
    let mut state = RunState::default();
    let mut shown = 0;
    for entry in entries {
        if state.apply(entry).is_err() {
            continue;
        }
        match &entry.event {
            RunEvent::StepPlanned(planned) => assert!(
                only_looks(actions, &planned.action, &planned.inputs)
                    && planned.class == EffectClass::Reads
                    && planned.leaves_computer == asks_the_ai(&planned.action),
                "{context}: the journal took in the start of {planned:?}"
            ),
            RunEvent::UndoStarted(_)
            | RunEvent::UndoFinished { .. }
            | RunEvent::UndoFailed { .. }
            | RunEvent::TimerSet(_)
            | RunEvent::TimerFired { .. } => {
                panic!("{context}: the journal took in {:?}", entry.event)
            }
            RunEvent::Finished { outcome } => assert!(outcome.is_trial(), "{context}"),
            RunEvent::Would(_) => shown += 1,
            RunEvent::Started { .. }
            | RunEvent::Resumed
            | RunEvent::StepFinished { .. }
            | RunEvent::StepFailed { .. }
            | RunEvent::OutcomeUnknown { .. }
            | RunEvent::RefusedByGate { .. }
            | RunEvent::WaitOpened(_)
            | RunEvent::WaitAnswered { .. }
            | RunEvent::WaitExpired { .. }
            | RunEvent::WaitCutShort { .. }
            | RunEvent::LimitReached { .. }
            | RunEvent::Stopped { .. } => {}
        }
    }
    assert!(state.is_trial(), "{context}");
    assert!(state.damage().is_none(), "{context}");
    assert!(
        state.undos.is_empty() && state.timers.is_empty(),
        "{context}"
    );
    // Each step is visited once, however the Ifs are nested.
    assert!(
        shown <= definition.outline().len(),
        "{context}: {shown} steps shown"
    );
}

/// The guarantee as a property: over many workflows built from the actions
/// Sovra has and from the made-up ones, driven by a driver that crashes and
/// writes what it should not, a trial never has anything but a read on this
/// computer carried out, and its journal never records the start of a change.
#[test]
fn no_driver_can_make_a_trial_record_a_real_change() {
    let mut looks = 0;
    let mut checked = 0;
    let mut endings = std::collections::HashSet::new();
    let mut shown_both_ways = 0;
    for (which, actions) in [builtin_actions(), catalogue()].into_iter().enumerate() {
        for seed in 0..250 {
            let definition = a_workflow(&actions, seed);
            let context = format!("catalogue {which}, seed {seed}");
            for careless in [false, true] {
                let (mut sim, through_the_checker) = tried_either_way(&definition, &actions);
                checked += usize::from(through_the_checker);
                let runner = OnlyLooks::with(&actions);
                drive(&mut sim, &actions, &runner, seed + 17, careless);
                assert_changed_nothing(&sim.entries, &definition, &actions, &context);
                looks += runner.count();
                let state = sim.state();
                let outcome = state.outcome().expect("the trial ended");
                endings.insert(std::mem::discriminant(outcome.without_trial()));
                shown_both_ways += usize::from(definition.outline().iter().any(|row| {
                    matches!(
                        state.would_of(row.step.id()).map(|would| &would.would),
                        Some(Would::EitherWay { .. })
                    )
                }));
                // A careful driver never writes an entry the journal refuses.
                if !careless {
                    assert!(state.rejected().is_empty(), "{context}");
                }
                // Reading it back never fails, and says it was a trial.
                let view = run_view(&state, &definition, &LocalZone::utc());
                assert!(view.trial, "{context}");
                assert!(
                    view.status.contains("Nothing was changed."),
                    "{context}: {}",
                    view.status
                );
                trial_notes(&state, &definition);
                assert!(trial_result(&state, &definition).is_some(), "{context}");
            }
        }
    }
    // The dice really did reach reads, both ways of starting, Ifs followed
    // both ways and several endings.
    assert!(looks > 100, "only {looks} reads were carried out");
    assert!(checked > 100, "only {checked} trials passed the checker");
    assert!(shown_both_ways > 50, "only {shown_both_ways} Ifs both ways");
    assert!(endings.len() >= 4, "only {} kinds of ending", endings.len());
}

/// A trial is a run: it is picked up from its journal after a crash at any
/// entry, goes on to its end, and still changes nothing.
#[test]
fn a_trial_recovers_from_a_crash_at_every_journal_position() {
    let mut recovered = 0;
    for (which, actions) in [builtin_actions(), catalogue()].into_iter().enumerate() {
        for seed in 0..40 {
            let definition = a_workflow(&actions, seed);
            let (mut whole, _) = tried_either_way(&definition, &actions);
            let runner = OnlyLooks::with(&actions);
            drive(&mut whole, &actions, &runner, seed, true);
            let entries = whole.entries;
            for cut in 1..=entries.len() {
                let context = format!("catalogue {which}, seed {seed}, cut {cut}");
                let before = fold(&entries[..cut]);
                let mut sim = Sim {
                    definition: definition.clone(),
                    entries: entries[..cut].to_vec(),
                    owner: before.owner(),
                    now: entries[..cut].iter().map(|entry| entry.at.0).max().unwrap(),
                    folded: RefCell::default(),
                };
                // Sovra dies right after this entry reached the disk, and a
                // new driver takes the trial over from its journal alone.
                sim.crash();
                drive(&mut sim, &actions, &runner, seed + 1_000, false);
                let after = sim.state();
                assert!(!after.is_in_progress(), "{context}");
                assert_eq!(after.rejected().len(), before.rejected().len(), "{context}");
                assert_changed_nothing(&sim.entries, &definition, &actions, &context);
                // What was shown before the crash is still what is shown.
                for row in definition.outline() {
                    if let Some(would) = before.would_of(row.step.id()) {
                        assert_eq!(after.would_of(row.step.id()), Some(would), "{context}");
                    }
                }
                // Stopping anywhere and reading the journal back gives the
                // same state.
                assert_eq!(fold(&sim.entries), after, "{context}");
                recovered += 1;
            }
        }
    }
    assert!(recovered > 500, "only {recovered} recoveries tried");
}

#[test]
fn a_real_run_takes_nothing_that_belongs_to_a_trial() {
    let mut trial = tried(invoices());
    let would = shown(&mut trial);
    let mut real = Sim::new(invoices());
    assert!(!real.state().is_trial());
    assert_eq!(
        real.push(RunEvent::Would(would)),
        Err(WorkflowError::OnlyInATrial)
    );
    // A real run never ends as a trial, and a trial never as a real run.
    let read = real.run_step();
    real.finish_step(&read, invoice(100));
    assert_eq!(
        real.push(RunEvent::Finished {
            outcome: trial_end(Outcome::Done)
        }),
        Err(WorkflowError::NotATrialEnding)
    );
    assert_eq!(
        trial.push(RunEvent::Finished {
            outcome: Outcome::Done
        }),
        Err(WorkflowError::NotATrialEnding)
    );
    assert_eq!(
        trial.push(RunEvent::Finished {
            outcome: Outcome::Trial {
                end: Box::new(trial_end(Outcome::Done)),
                would_stop_at: 0
            }
        }),
        Err(WorkflowError::NotATrialEnding)
    );
    // `ending` gives each run the end it may have.
    assert_eq!(
        real.state().ending(Outcome::Done),
        RunEvent::Finished {
            outcome: Outcome::Done
        }
    );
    let ending = trial.state().ending(Outcome::Stopped {
        why: StopReason::ByPerson {
            by: Who::Me,
            from: ActedFrom::ThisComputer,
        },
    });
    assert_eq!(
        trial.state().check(&trial.entry(ending)),
        Err(WorkflowError::OutOfTurn),
        "nobody stopped it"
    );
    trial
        .push(RunEvent::Stopped {
            by: Who::Me,
            from: ActedFrom::ThisComputer,
        })
        .unwrap();
    let ending = trial.state().ending(Outcome::Stopped {
        why: StopReason::ByPerson {
            by: Who::Me,
            from: ActedFrom::ThisComputer,
        },
    });
    trial.push(ending).unwrap();
    assert_eq!(
        trial.state().outcome().unwrap().words(),
        "Stopped. Nothing was changed."
    );
    // The words of a real run are as they were.
    assert_eq!(
        Outcome::Done.words(),
        "It finished. Every step that should run has run."
    );
}

#[test]
fn every_way_a_trial_ends_says_that_nothing_was_changed() {
    let step = StepId::from("only");
    let ends = [
        (Outcome::Done, "Finished. Nothing was changed."),
        (
            Outcome::StoppedByStep {
                step: step.clone(),
                message: "All done".to_owned(),
            },
            "Finished. Nothing was changed. It would say: \"All done\".",
        ),
        (
            Outcome::Refused {
                step: step.clone(),
                by: Who::Person {
                    name: "Sam".to_owned(),
                },
                from: ActedFrom::ThisComputer,
            },
            "Ended early. Nothing was changed.",
        ),
        (
            Outcome::RefusedByGate {
                step,
                reason: "Not allowed.".to_owned(),
            },
            "Ended because a step was not allowed. Not allowed. Nothing was changed.",
        ),
        (
            hit(LimitHit::Sends),
            "Stopped. Nothing was changed. It reached its limit on how many times it may send \
             something out or look something up on another computer. A real run would stop \
             here too.",
        ),
    ];
    for (end, words) in ends {
        let outcome = trial_end(end.clone());
        assert_eq!(outcome.words(), words);
        assert!(outcome.is_trial() && !end.is_trial());
        assert_eq!(outcome.without_trial(), &end);
        // None of them reads as a run that did something.
        assert!(!outcome.words().contains("has run"), "{words}");
    }
    let several = Outcome::Trial {
        end: Box::new(Outcome::Done),
        would_stop_at: 3,
    };
    assert_eq!(
        several.words(),
        "Finished. Nothing was changed. A real run would stop at 3 steps."
    );
}

/// Whether every piece of text in `value` says that it is a stand-in.
fn says_it_is_a_stand_in(value: &Value) -> bool {
    match value {
        Value::Text(text) => text.starts_with('[') && text.ends_with("would give back]"),
        Value::Number(number) => *number == Number::from(0),
        Value::YesNo(yes) => !yes,
        Value::List(items) => items.is_empty(),
        Value::Record(fields) => fields.values().all(says_it_is_a_stand_in),
    }
}

#[test]
fn a_stand_in_is_of_the_declared_shape_and_says_what_it_is() {
    let mut dice = Dice::seeded(3);
    let mut stood_in = 0;
    for actions in [builtin_actions(), catalogue()] {
        for spec in every_action(&actions) {
            let mut sim = tried_unchecked(one_step_on(&spec, &mut dice), &actions);
            let would = match sim.act().as_slice() {
                [Effect::WouldDo { would }] => would.clone(),
                // A read on this computer, or a step with no yes.
                _ => continue,
            };
            let Would::Do(call) = &would.would else {
                panic!("{}: {would:?}", spec.name);
            };
            // It is what the action says it gives back, so later steps take
            // it as they would take the real thing.
            assert!(
                call.gives_back.fits(&spec.output_shape()),
                "{}: {:?}",
                spec.name,
                call.gives_back
            );
            assert!(says_it_is_a_stand_in(&call.gives_back), "{}", spec.name);
            assert!(call.gives_back.check_size().is_ok());
            let state = sim.state();
            assert_eq!(state.result_of(&would.step), Some(&call.gives_back));
            assert!(state.is_stand_in(&would.step));
            stood_in += 1;
        }
    }
    assert!(stood_in > 10, "only {stood_in} stand-ins looked at");
}

#[test]
fn the_saved_form_of_what_a_trial_writes_is_pinned() {
    let mut sim = tried(invoices());
    let (all, outcome) = shown_to_the_end(&mut sim);

    // The first entry: one more part, and only for a trial.
    let started = serde_json::to_value(&sim.entries[0].event).unwrap();
    assert_eq!(started["started"]["trigger"], json!("try:press-1"));
    assert_eq!(
        started["started"]["trial"]["actions"]["mail.move"],
        json!({
            "sentence": [
                {"words": "move the email called"},
                {"input": "subject"},
                {"words": "to the label"},
                {"input": "label"}
            ],
            "gives_back": {"moved": "yes_no"}
        })
    );
    // An action that gives nothing back says nothing about it.
    assert_eq!(
        started["started"]["trial"]["actions"]["notify.show"],
        json!({"sentence": [{"words": "show a notification saying"}, {"input": "message"}]})
    );
    // The way back of an action is recorded with it.
    assert!(started["started"]["trial"]["actions"]["mail.move_back"].is_object());

    // What a step would do.
    let saved = |would: &WouldStep| serde_json::to_value(RunEvent::Would(would.clone())).unwrap();
    assert_eq!(
        saved(&all[4]),
        json!({"would": {
            "step": "file",
            "assuming": [{"step": "large", "answer": "either_way"}],
            "would": {"do": {
                "action": "mail.move",
                "connection": "google",
                "inputs": {
                    "label": {"text": "Paid"},
                    "subject": {"text": "[the subject step 1 would give back]"}
                },
                "class": "can_be_undone",
                "leaves_computer": true,
                "undo": {
                    "action": "mail.move_back",
                    "inputs": {"label": {"input": "label"}, "subject": {"input": "subject"}}
                },
                "stand_ins": {"subject": {
                    "from": [{"step": "read", "field": ["subject"]}],
                    "shown_as": "[the subject step 1 would give back]"
                }},
                "sentence":
                    "move the email called [the subject step 1 would give back] to the label \"Paid\"",
                "put_back":
                    "The way back: move the email called [the subject step 1 would give back] back out of the label \"Paid\".",
                "why": "changes",
                "gives_back": {"record": {"moved": {"yes_no": false}}}
            }}
        }})
    );
    assert_eq!(
        saved(&all[1]),
        json!({"would": {
            "step": "large",
            "would": {"either_way": {"because": [{"step": "read", "field": ["total"]}]}}
        }})
    );
    assert_eq!(
        saved(&all[2]),
        json!({"would": {
            "step": "approve",
            "assuming": [{"step": "large", "answer": "yes"}],
            "would": {"ask": {
                "text": "Pay [the sender step 1 would give back] [the total step 1 would give back]?",
                "answer": "approval",
                "who": ["me"],
                "expires_after_ms": 86_400_000,
                "then": "refuse",
                "gives_back": {"record": {
                    "answered": {"yes_no": false},
                    "approved": {"yes_no": false}
                }}
            }}
        }})
    );
    let other_kinds = [
        (
            Would::Wait(WouldWait {
                ms: 600_000,
                cut_short: false,
            }),
            json!({"wait": {"ms": 600_000, "cut_short": false}}),
        ),
        (
            Would::Stop {
                message: "Done".to_owned(),
            },
            json!({"stop": {"message": "Done"}}),
        ),
        (
            Would::End {
                why: WouldEnd::Failed {
                    reason: "It was not there.".to_owned(),
                },
            },
            json!({"end": {"why": {"failed": {"reason": "It was not there."}}}}),
        ),
        (
            Would::End {
                why: WouldEnd::Limit {
                    limit: LimitHit::Steps,
                },
            },
            json!({"end": {"why": {"limit": {"limit": "steps"}}}}),
        ),
    ];
    for (would, written) in other_kinds {
        assert_eq!(serde_json::to_value(&would).unwrap(), written);
        assert_eq!(serde_json::from_value::<Would>(written).unwrap(), would);
    }
    assert_eq!(
        serde_json::to_value(RunEvent::WaitCutShort {
            wait: WaitId::question(&StepId::from("ask"), 1)
        })
        .unwrap(),
        json!({"wait_cut_short": {"wait": {"step": "ask", "about": {"question": {"round": 1}}}}})
    );
    // How it ended.
    assert_eq!(
        serde_json::to_value(&outcome).unwrap(),
        json!({"trial": {"end": "done"}})
    );
    assert_eq!(
        serde_json::to_value(Outcome::Trial {
            end: Box::new(hit(LimitHit::Steps)),
            would_stop_at: 2
        })
        .unwrap(),
        json!({"trial": {
            "end": {"stopped": {"why": {"limit": {"limit": "steps"}}}},
            "would_stop_at": 2
        }})
    );
    // The whole journal reads back as it was written.
    let text = serde_json::to_string(&sim.entries).unwrap();
    let back: Vec<JournalEntry> = serde_json::from_str(&text).unwrap();
    assert_eq!(back, sim.entries);
    assert_eq!(fold(&back), sim.state());
}

/// A journal written before trials existed has no word about them. It must
/// read as the real run it is, entry for entry and hash for hash.
#[test]
fn a_journal_written_before_trials_existed_still_loads() {
    let definition = one_step("notify.show");
    let hash = definition.hash();
    // The first entry of a real run, as it was saved: no "trial" in it.
    let old = format!(
        r#"{{"run":"run-1","seq":0,"owner":1,"at":1000,"event":{{"started":{{"run":"run-1","workflow":"one-step","definition":"{hash}","trigger":"hand:press-1","input":{{}},"started_by":{{"by_hand":{{"by":"me"}}}},"run_time_ms":3600000,"actions":{{"notify.show":{{"class":"repeat_safe","leaves_computer":false,"undo":null,"inputs":{{"message":{{"shape":"text","required":true}}}}}}}}}}}}}}"#
    );
    let entry: JournalEntry = serde_json::from_str(&old).unwrap();
    // It is what a real run writes today, to the letter.
    let sim = Sim::new(definition.clone());
    assert_eq!(entry, sim.entries[0]);
    assert_eq!(serde_json::to_string(&sim.entries[0]).unwrap(), old);
    assert_eq!(entry.hash(), sim.entries[0].hash());
    let state = load(
        std::slice::from_ref(&entry),
        &JournalHead {
            count: 1,
            last: Some(entry.hash()),
        },
    )
    .unwrap();
    assert!(!state.is_trial());
    assert_eq!(state.trial_facts(), None);
    assert!(matches!(
        next(&state, &definition, Timestamp(1_000))
            .unwrap()
            .as_slice(),
        [Effect::RunStep { .. }]
    ));
    // Nothing a real run writes has gained a part either.
    let mut real = Sim::new(asked_first("message.send"));
    let wait = real.open_wait();
    real.answer(&wait, Who::Me, Answer::Yes).unwrap();
    let send = real.run_step();
    real.finish_step(&send, empty());
    real.outcome();
    let saved = serde_json::to_string(&real.entries).unwrap();
    for word in ["trial", "stand_ins", "would", "cut_short"] {
        assert!(!saved.contains(word), "a real run now writes \"{word}\"");
    }
}

#[test]
fn a_trial_reads_back_with_what_each_step_would_do() {
    let mut sim = tried(invoices());
    shown_to_the_end(&mut sim);
    let state = sim.state();
    let view = run_view(&state, &sim.definition, &LocalZone::utc());
    assert!(view.trial);
    assert!(
        view.steps
            .iter()
            .all(|step| step.state == StepState::WouldDo)
    );
    assert_eq!(StepState::WouldDo.words(), "Would do");
    let kinds: Vec<WouldKind> = view
        .steps
        .iter()
        .map(|step| step.would.as_ref().unwrap().kind)
        .collect();
    assert_eq!(
        kinds,
        [
            WouldKind::Do,
            WouldKind::EitherWay,
            WouldKind::Ask,
            WouldKind::Do,
            WouldKind::Do
        ]
    );
    let read = view.steps[0].would.as_ref().unwrap();
    assert_eq!(
        read.sentence,
        "Would read the newest email labelled \"Invoices\"."
    );
    assert_eq!(
        read.because,
        "It would look something up on another computer, which hands over what it asks for, \
         so Sovra only shows it."
    );
    assert_eq!(read.marks, [Mark::LeavesThisComputer]);
    let large = view.steps[1].would.as_ref().unwrap();
    assert_eq!(
        large.sentence,
        "Sovra cannot tell which way this goes, so it shows both."
    );
    assert_eq!(
        large.because,
        "Its answer depends on something step 1 would have made, and that was not really done."
    );
    let approve = view.steps[2].would.as_ref().unwrap();
    assert_eq!(
        approve.sentence,
        "Would ask you: \"Pay [the sender step 1 would give back] [the total step 1 would give \
         back]?\""
    );
    assert_eq!(approve.assuming, ["If the answer to step 2 is yes."]);
    let tell = view.steps[3].would.as_ref().unwrap();
    assert_eq!(tell.assuming, ["If the answer to step 2 is no."]);
    assert_eq!(
        tell.because,
        "It would change something, so Sovra only shows it."
    );
    let file = view.steps[4].would.as_ref().unwrap();
    assert_eq!(file.assuming, ["After step 2, whichever way it goes."]);
    // What it would be given, written out for a screen: a stand-in is shown
    // as the words that say so, with where the real one will come from.
    assert_eq!(
        serde_json::to_value(file).unwrap(),
        json!({
            "kind": "do",
            "sentence":
                "Would move the email called [the subject step 1 would give back] to the label \"Paid\".",
            "because":
                "It would change or send something on another computer, so Sovra only shows it.",
            "assuming": ["After step 2, whichever way it goes."],
            "given": [
                {"name": "label", "shown": "\"Paid\""},
                {
                    "name": "subject",
                    "shown": "[the subject step 1 would give back]",
                    "comes_from": "The real one will come from step 1."
                }
            ],
            "put_back":
                "The way back: move the email called [the subject step 1 would give back] back out of the label \"Paid\".",
            "marks": ["leaves_this_computer"],
            "shortened": false
        })
    );
    assert_eq!(
        tell.given[0].comes_from.as_deref(),
        Some("Part of it will come from step 1.")
    );
    // The view as a whole says it is a trial, and only then.
    let written = serde_json::to_value(&view).unwrap();
    assert_eq!(written["trial"], json!(true));
    assert_eq!(written["steps"][0]["state"], json!("would_do"));
    let real = Sim::new(invoices());
    let written =
        serde_json::to_value(run_view(&real.state(), &real.definition, &LocalZone::utc())).unwrap();
    assert!(written.get("trial").is_none());
    assert!(written["steps"][0].get("would").is_none());

    // A step that changes something either names its way back or says that
    // there is none, and one that only reads has nothing to say of it.
    assert_eq!(tell.put_back.as_deref(), Some("This cannot be put back."));
    assert_eq!(view.steps[0].would.as_ref().unwrap().put_back, None);

    // A number that is only a stand-in is never read out as a number.
    let definition = workflow(vec![
        looks("look"),
        Step::AskMeFirst(AskStep {
            id: StepId::from("ask"),
            question: Template(vec![
                Part::Text("It will reach ".to_owned()),
                Part::From(Reference::new("look", ["high"])),
                Part::Text(". Go?".to_owned()),
            ]),
            answer: AskKind::Approval,
            who: vec![Who::Me],
            expires_after_ms: 600_000,
            on_expiry: OnExpiry::Refuse,
        }),
    ]);
    let mut sim = tried(definition);
    shown(&mut sim);
    let Asked::Question { text, .. } = sim.open_wait().asked else {
        panic!("expected a question");
    };
    assert_eq!(text, "It will reach [the high step 1 would give back]. Go?");
}

/// Regression: the way back of a saved note read "remove the note [the note
/// from step 1]", and making a folder said nothing of one, which looked as if
/// it had been forgotten.
#[test]
fn a_trial_says_what_is_the_way_back_and_when_there_is_none() {
    let definition = workflow(vec![
        step_of(
            "note",
            "note.save",
            &[("title", fixed("Today")), ("text", fixed("Nothing new"))],
        ),
        step_of(
            "make",
            "files.make_folder",
            &[("name", fixed("2026")), ("folder", folder("Paid"))],
        ),
    ]);
    let mut sim = tried_for_real(definition);
    let (all, outcome) = shown_to_the_end(&mut sim);
    assert_eq!(outcome, trial_end(Outcome::Done));
    assert_eq!(all.len(), 2);
    let state = sim.state();
    let view = run_view(&state, &sim.definition, &LocalZone::utc());
    let would: Vec<&WouldView> = view
        .steps
        .iter()
        .map(|step| step.would.as_ref().unwrap())
        .collect();
    let back: Vec<Option<String>> = would.iter().map(|would| would.put_back.clone()).collect();
    assert_eq!(
        back,
        [
            Some("The way back: remove the note from step 1.".to_owned()),
            Some("This cannot be put back.".to_owned()),
        ]
    );
    // A field has the name the editor gives it.
    let fields = |would: &WouldView| -> Vec<String> {
        would.given.iter().map(|given| given.name.clone()).collect()
    };
    assert_eq!(fields(would[0]), ["Text", "Title"]);
    assert_eq!(fields(would[1]), ["Folder to make it in", "Name"]);
}

#[test]
fn what_a_step_would_do_is_bounded_when_it_is_read_back() {
    // A step given a great deal, and more inputs than a screen lists.
    let long = "x".repeat(100_000);
    let mut inputs: BTreeMap<String, Input> = (0..40)
        .map(|index| (format!("extra_{index:02}"), fixed("Hello")))
        .collect();
    inputs.insert("message".to_owned(), fixed(&long));
    let definition = workflow(vec![Step::Do(DoStep {
        id: StepId::from("only"),
        action: ActionName::from("notify.show"),
        connection: None,
        inputs,
    })]);
    let mut sim = tried_unchecked(definition, &catalogue());
    let would = shown(&mut sim);
    // The journal holds all of it, with its sentence cut to what is said.
    let exact = call(&would);
    assert_eq!(exact.inputs["message"], Value::text(long));
    assert_eq!(exact.inputs.len(), 41);
    assert_eq!(exact.sentence.len(), MAX_SAID_BYTES);
    assert!(exact.sentence.ends_with('…'));
    // Read back, it is small.
    let state = sim.state();
    let view = run_view(&state, &sim.definition, &LocalZone::utc());
    let shown = view.steps[0].would.as_ref().unwrap();
    assert!(shown.shortened);
    assert!(shown.sentence.len() <= MAX_WOULD_TEXT_BYTES);
    assert_eq!(shown.given.len(), MAX_WOULD_INPUTS);
    assert!(
        shown
            .given
            .iter()
            .all(|input| input.shown.len() <= MAX_WOULD_VALUE_BYTES)
    );
    let size = serde_json::to_string(&view).unwrap().len();
    assert!(size < 16 * 1024, "the view takes {size} bytes");
    assert_eq!(state.would_of(&would.step), Some(&would));

    // The largest thing a trial can be asked to write still fits a journal
    // with room to spare, and one that would not is not written.
    let sim = tried_unchecked(
        workflow(vec![says(
            "only",
            fixed(&worst_text(MAX_RESULT_BYTES - 64)),
        )]),
        &catalogue(),
    );
    let would = shown_once(&sim);
    let mut entry = sim
        .state()
        .entry(u64::MAX, Timestamp(i64::MAX), RunEvent::Would(would));
    entry.run = RunId::new("r".repeat(1024));
    entry.seq = u64::MAX;
    entry.prev = Some(ContentHash::of(b"the entry before"));
    assert!(
        entry.saved_size() <= STORE_ENTRY_BYTES / 2,
        "{} bytes",
        entry.saved_size()
    );
}

/// The one step a trial is about to show, without writing it down.
fn shown_once(sim: &Sim) -> WouldStep {
    match sim.next().as_slice() {
        [Effect::WouldDo { would }] => would.clone(),
        other => panic!("expected one step to be shown, got {other:?}"),
    }
}

#[test]
fn a_trial_says_what_it_could_not_show() {
    // Everything at once: a look elsewhere, an If both ways, a question
    // shown, a wait, and the workflow's own schedule.
    let mut definition = morning_with_a_yes();
    definition.when = When::AtATime {
        cadence: StartTime::Weekdays { hour: 9, minute: 0 },
    };
    let mut sim = tried(definition);
    let (_, outcome) = shown_to_the_end(&mut sim);
    assert_eq!(outcome, trial_end(Outcome::Done));
    let state = sim.state();
    let notes = trial_notes(&state, &sim.definition);
    let said: Vec<(TrialNoteKind, &str)> = notes
        .iter()
        .map(|note| (note.kind, note.text.as_str()))
        .collect();
    assert_eq!(
        said,
        [
            (
                TrialNoteKind::NotSent,
                "Steps 1 and 2.3 were not really done, because they reach another computer. \
                 Sovra could not check that the connection works, or what would come back."
            ),
            (
                TrialNoteKind::StandIns,
                "Steps 2.2 and 2.3 use what an earlier step would give back. That step was not \
                 really done, so Sovra put a stand-in in its place. What would really be given \
                 is not known, and Sovra could not check that it can be used: that a name is a \
                 file name, for one."
            ),
            (
                TrialNoteKind::AssumedBothWays,
                "The answer to step 2 was assumed both ways, because it depends on something a \
                 step that was not really done would have made. Everything after it was shown \
                 and not done."
            ),
            (
                TrialNoteKind::NotAsked,
                "The questions at steps 2.1 and 2.2 were shown and not asked, because Sovra \
                 cannot tell whether a real run would ask them."
            ),
            (
                TrialNoteKind::DidNotWait,
                "A real run would wait at step 3, 10 minutes in all. Sovra did not wait."
            ),
            (
                TrialNoteKind::StartedByHand,
                "This test run was started by hand and did not wait for its time. A real run \
                 starts weekdays at 9:00."
            ),
            (
                TrialNoteKind::OutcomeNotChecked,
                "Nothing was changed or sent, so Sovra could not check that anything would end \
                 up where it should. It did not check that these are there and can be used: \
                 \"Family\"."
            ),
        ]
    );
    assert_eq!(
        notes[0].steps,
        [StepId::from("weather"), StepId::from("send")]
    );
    // It is written out for a screen under plain names.
    assert_eq!(
        serde_json::to_value(&notes[4]).unwrap(),
        json!({
            "kind": "did_not_wait",
            "steps": ["pause"],
            "text": "A real run would wait at step 3, 10 minutes in all. Sovra did not wait."
        })
    );
    let result = trial_result(&state, &sim.definition).unwrap();
    assert_eq!(
        serde_json::to_value(&result).unwrap(),
        json!({
            "definition": sim.definition.hash().to_string(),
            "worked": true,
            "ended_early": null,
            "problems": []
        })
    );

    // A trial that only tells the person something has little to add.
    let mut sim = tried(one_step("notify.show"));
    shown_to_the_end(&mut sim);
    let state = sim.state();
    let kinds: Vec<TrialNoteKind> = trial_notes(&state, &sim.definition)
        .iter()
        .map(|note| note.kind)
        .collect();
    assert_eq!(
        kinds,
        [TrialNoteKind::NotDone, TrialNoteKind::OutcomeNotChecked]
    );

    // Neither says anything of a real run, a trial that has not ended, or
    // another version of the workflow.
    let real = Sim::new(one_step("notify.show"));
    assert_eq!(trial_notes(&real.state(), &real.definition), []);
    assert_eq!(trial_result(&real.state(), &real.definition), None);
    let unfinished = tried(one_step("notify.show"));
    assert_eq!(
        trial_result(&unfinished.state(), &unfinished.definition),
        None
    );
    let mut edited = sim.definition.clone();
    edited.title.push('!');
    assert_eq!(trial_result(&state, &edited), None);
    assert_eq!(trial_notes(&state, &edited), []);
}

#[test]
fn a_call_of_a_trial_is_marked_and_held_to_what_sovra_knows_now() {
    let mut sim = tried_for_real(listing());
    let list = sim.run_step();
    let state = sim.state();
    let call = ActionCall::for_step(&state, &list).unwrap();
    assert!(call.trial);
    assert_eq!(call.refused_in_a_trial(&builtin_actions()), None);
    // The catalogue has changed since the trial started: the action is gone,
    // or it now does more. The call is refused, whatever the run recorded.
    let refusal = "This is a test run, and this step could change something or reach another \
                   computer, so Sovra did not do it.";
    assert_eq!(
        call.refused_in_a_trial(&catalogue()).as_deref(),
        Some(refusal)
    );
    let mut changed = builtin_actions().get(&list.action).unwrap().clone();
    changed.declared_class = Some(EffectClass::RepeatSafe);
    assert_eq!(
        call.refused_in_a_trial(&ActionCatalogue::new([changed.clone()]))
            .as_deref(),
        Some(refusal)
    );
    changed.declared_class = Some(EffectClass::Reads);
    changed.sends_to = Some("a service".to_owned());
    assert_eq!(
        call.refused_in_a_trial(&ActionCatalogue::new([changed]))
            .as_deref(),
        Some(refusal)
    );
    // A call written as anything but a read is refused too.
    let stricter = ActionCall {
        class: EffectClass::RepeatSafe,
        ..call
    };
    assert!(stricter.refused_in_a_trial(&builtin_actions()).is_some());

    // A call of a real run is not a trial's, and is never refused here.
    let mut real = Sim::new(one_step("mail.move"));
    let planned = real.run_step();
    let call = ActionCall::for_step(&real.state(), &planned).unwrap();
    assert!(!call.trial);
    assert_eq!(call.refused_in_a_trial(&catalogue()), None);
    assert_eq!(call.refused_in_a_trial(&ActionCatalogue::default()), None);
}

/// A trial of the workflow in the plan's own words: `morning`, which the
/// checker refuses, tried without it. The send has only a choice before it,
/// and a real run would not start it.
#[test]
fn a_trial_of_a_workflow_the_checker_refuses_shows_where_a_real_run_would_stop() {
    let mut sim = tried_unchecked(crate::workflows::testing::morning(), &catalogue());
    let (all, outcome) = shown_to_the_end(&mut sim);
    let send = all
        .iter()
        .find(|would| would.step.as_str() == "send")
        .unwrap();
    assert!(send.stops_a_real_run());
    assert_eq!(
        outcome,
        Outcome::Trial {
            end: Box::new(Outcome::Done),
            would_stop_at: 1
        }
    );
    assert!(!trial_result(&sim.state(), &sim.definition).unwrap().worked);
}

/// A step is shown or started, once, and never both.
#[test]
fn a_step_has_one_place_in_a_trials_history() {
    let definition = workflow(vec![
        looks("look"),
        if_yes(
            "wet",
            Reference::new("look", ["rain"]),
            vec![approval("go"), says("tell", fixed("Rain"))],
            Vec::new(),
        ),
    ]);
    let mut sim = tried(definition);
    let look = shown(&mut sim);
    shown(&mut sim);
    let go = shown(&mut sim);
    assert!(matches!(go.would, Would::Ask(_)));
    // Shown twice.
    assert_eq!(
        sim.push(RunEvent::Would(look)),
        Err(WorkflowError::AlreadyTried)
    );
    // A question that was shown, then asked as well.
    let state = sim.state();
    let asked = WaitOpened::in_trial(
        state.run_id().unwrap(),
        state.definition_hash().unwrap(),
        WaitId::question(&go.step, 1),
        Asked::Question {
            text: "Go ahead?".to_owned(),
            answer: AskKind::Approval,
        },
        vec![Who::Me],
        Some(Expiry {
            at: Timestamp(601_000),
            then: WhenExpired::Refuse,
        }),
        None,
    );
    assert_eq!(
        sim.push(RunEvent::WaitOpened(asked)),
        Err(WorkflowError::AlreadyTried)
    );
    // The trial goes on as if neither had been written.
    assert_eq!(shown(&mut sim).step, StepId::from("tell"));
    assert_eq!(
        sim.outcome(),
        Outcome::Trial {
            end: Box::new(Outcome::Done),
            would_stop_at: 0
        }
    );

    // A read that was started is not then shown as well.
    let mut sim = tried_for_real(listing());
    let list = sim.run_step();
    let would = WouldStep {
        step: list.step.clone(),
        occurrence: Occurrence::default(),
        assuming: Vec::new(),
        would: Would::Wait(WouldWait {
            ms: 1,
            cut_short: false,
        }),
    };
    assert_eq!(
        sim.push(RunEvent::Would(would)),
        Err(WorkflowError::AlreadyTried)
    );
    sim.finish_step(&list, listed(1));
    assert_eq!(sim.state().result_of(&list.step), Some(&listed(1)));
}
