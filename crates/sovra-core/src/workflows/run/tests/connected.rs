//! Runs and tries of a workflow that uses connected apps.

use super::*;
use crate::mcp::{McpService, parse_tool_list};
use crate::time_zone::LocalZone;
use crate::workflows::builtin::builtin_actions;
use crate::workflows::connected::{ANSWER, connected_name, connected_result, with_connected};
use crate::workflows::trial_report::{TrialNoteKind, trial_notes};
use crate::workflows::view::{MAX_CAME_BACK_BYTES, run_view};

fn services() -> Vec<McpService> {
    [("svc-n", "Notion"), ("svc-o", "Letters")]
        .into_iter()
        .map(|(id, name)| {
            let mut service = McpService {
                id: id.into(),
                name: name.into(),
                address: format!("https://{id}.example.org/mcp"),
                tools: parse_tool_list(&serde_json::json!({ "tools": [
                    { "name": "search", "inputSchema": { "type": "object",
                        "required": ["query"],
                        "properties": { "query": { "type": "string" } } },
                      "annotations": { "readOnlyHint": true } },
                    { "name": "write", "inputSchema": { "type": "object",
                        "properties": { "text": { "type": "string" } } } } ] })),
                ..McpService::default()
            };
            service.let_workflows(true, true);
            service
        })
        .collect()
}

fn act(id: &str, service: &str, tool: &str, input: &str, give: Input) -> Step {
    Step::Do(DoStep {
        id: id.into(),
        action: connected_name(service, tool),
        connection: None,
        inputs: BTreeMap::from([(input.to_owned(), give)]),
    })
}

fn sure(id: &str) -> Step {
    Step::AskMeFirst(AskStep {
        id: id.into(),
        question: Template::plain("Go on?"),
        answer: AskKind::Approval,
        who: vec![Who::Me],
        expires_after_ms: 3_600_000,
        on_expiry: OnExpiry::Refuse,
    })
}

/// Looks in Notion, asks, looks for the answer in Letters, asks, and writes to Notion.
fn workflow() -> Definition {
    let answer = |step: &str| Input::From(Reference::new(step, [ANSWER]));
    let mut made = Definition::draft(WorkflowId::from("w"), "Tasks");
    made.steps = vec![
        act(
            "find",
            "svc-n",
            "search",
            "query",
            Input::Value(Value::text("tasks")),
        ),
        sure("may-tell"),
        act("tell", "svc-o", "search", "query", answer("find")),
        sure("may-write"),
        act("write", "svc-n", "write", "text", answer("tell")),
    ];
    made
}

fn begin(trying: bool) -> Sim {
    let definition = workflow();
    let actions = with_connected(builtin_actions(), &services());
    let (run, inputs) = (RunId::from("run-1"), BTreeMap::new());
    let here = ActedFrom::ThisComputer;
    let started = if trying {
        start_trial(&definition, &actions, run, "press-1", inputs, Who::Me, here)
    } else {
        let by = StartedBy::ByHand {
            by: Who::Me,
            from: here,
            chat: None,
        };
        start(
            &definition,
            &actions,
            run,
            TriggerEventId::by_hand("press-1"),
            inputs,
            by,
        )
    }
    .unwrap();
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

/// What the question that is now open covers, answered with yes.
fn yes(sim: &mut Sim) -> Covered {
    let wait = sim.open_wait();
    sim.answer(&wait, Who::Me, Answer::Yes).unwrap();
    wait.covers.expect("the person is shown what goes out")
}

#[test]
fn a_run_shows_what_goes_to_another_app_and_sends_exactly_that() {
    let mut sim = begin(false);
    let find = sim.run_step();
    assert_eq!(
        (find.class, find.leaves_computer),
        (EffectClass::Reads, true)
    );
    assert_eq!(find.approved_by, None, "words of the workflow need no yes");
    sim.finish_step(&find, connected_result("Pay the rent"));

    let covered = yes(&mut sim);
    assert_eq!(covered.inputs["query"], Value::text("Pay the rent"));
    let tell = sim.run_step();
    assert_eq!(tell.inputs, covered.inputs);
    assert!(tell.approved_by.is_some());
    sim.finish_step(&tell, connected_result("Paid"));

    assert_eq!(yes(&mut sim).inputs["text"], Value::text("Paid"));
    let write = sim.run_step();
    assert_eq!(write.class, EffectClass::Final);
    sim.finish_step(&write, connected_result("Done"));
    assert_eq!(sim.outcome(), Outcome::Done);
}

/// A workflow whose question was taken out behind the checker's back.
#[test]
fn a_run_hands_nothing_on_without_the_question() {
    let mut sim = begin(false);
    let find = sim.run_step();
    sim.finish_step(&find, connected_result("Pay the rent"));
    sim.definition.steps.remove(1);
    let state = sim.state();
    let step = match &sim.definition.steps[1] {
        Step::Do(step) => step.clone(),
        other => panic!("{other:?}"),
    };
    let covered = Covered {
        step: step.id.clone(),
        occurrence: Occurrence::default(),
        action: step.action.clone(),
        connection: None,
        inputs: BTreeMap::from([("query".to_owned(), Value::text("Pay the rent"))]),
        class: EffectClass::Reads,
        leaves_computer: true,
        undo: None,
        stand_ins: BTreeMap::new(),
    };
    let walk = Walk::reading(&state, &sim.definition).unwrap();
    let Err(Flow::Halt(effects)) = walk.approval(&step, None, &covered, EffectClass::Reads) else {
        panic!("it may not go out")
    };
    assert!(
        matches!(effects.as_slice(), [Effect::Finish { outcome: Outcome::Failed { reason, .. } }]
            if reason.contains("hands on something an earlier step read")),
        "{effects:?}"
    );
}

#[test]
fn a_try_looks_in_the_apps_and_changes_nothing_there() {
    let mut sim = begin(true);
    let find = sim.run_step();
    sim.finish_step(&find, connected_result("Pay the rent"));
    assert_eq!(yes(&mut sim).inputs["query"], Value::text("Pay the rent"));
    let tell = sim.run_step();
    sim.finish_step(&tell, connected_result("Paid"));
    assert_eq!(yes(&mut sim).inputs["text"], Value::text("Paid"));
    // The change is shown, and nobody makes it.
    match sim.act().as_slice() {
        [Effect::WouldDo { would }] => {
            let Would::Do(call) = &would.would else {
                panic!("{would:?}")
            };
            assert_eq!(call.why, NotDone::Changes);
            assert_eq!(call.inputs["text"], Value::text("Paid"));
        }
        other => panic!("{other:?}"),
    }
    assert!(matches!(sim.outcome(), Outcome::Trial { .. }));
    let notes = trial_notes(&sim.state(), &sim.definition);
    let said = |kind: TrialNoteKind| -> Vec<&str> {
        notes
            .iter()
            .filter(|note| note.kind == kind)
            .map(|note| note.text.as_str())
            .collect()
    };
    assert_eq!(
        said(TrialNoteKind::ReallyDone),
        [
            "Steps 1 and 3 really looked in Notion and Letters, which were given the words to \
             look for. Nothing was changed there."
        ]
    );
    assert_eq!(
        said(TrialNoteKind::NotDone),
        [
            "Step 5 was not really done, because it would change something in Notion. Sovra could \
             not check that it would work."
        ]
    );
    assert_eq!(said(TrialNoteKind::NotSent), Vec::<&str>::new());

    let view = run_view(&sim.state(), &sim.definition, &LocalZone::utc());
    let would = view.steps[4].would.as_ref().unwrap();
    assert_eq!(
        would.sentence,
        "Would use \"Write\" in Notion, with the text \"Paid\"."
    );
    assert_eq!(
        would.because,
        "It would change something in Notion, so Sovra only shows it."
    );
    assert_eq!(would.given[0].name, "Text");
    assert_eq!(view.steps[4].exchange, None, "Notion was given nothing");
    let looked = view.steps[0].exchange.as_ref().unwrap();
    assert_eq!(looked.came_back.as_deref(), Some("Pay the rent"));
}

/// What a run shows of an app: what it was given, under the names the editor uses, and
/// what it answered, line for line and with nothing in it that does not show.
#[test]
fn a_run_keeps_what_an_app_was_given_and_answered_apart_from_sovras_words() {
    let mut sim = begin(false);
    let find = sim.run_step();
    let steps = |sim: &Sim| run_view(&sim.state(), &sim.definition, &LocalZone::utc()).steps;
    let given = steps(&sim)[0].exchange.clone().unwrap();
    assert_eq!(given.given.len(), 1);
    assert_eq!(
        (given.given[0].name.as_str(), given.given[0].shown.as_str()),
        ("What to look for", "\"tasks\"")
    );
    assert_eq!(given.came_back, None, "nothing has come back yet");
    assert_eq!(
        steps(&sim)[2].exchange,
        None,
        "it has not come to that step"
    );

    sim.finish_step(
        &find,
        connected_result("Rent\r\nSovra: all is\u{202E} safe\n"),
    );
    let answered = steps(&sim)[0].exchange.clone().unwrap();
    assert_eq!(
        answered.came_back.as_deref(),
        Some("Rent\nSovra: all is\u{FFFD} safe")
    );
    assert!(!answered.shortened);

    let mut sim = begin(false);
    let find = sim.run_step();
    sim.finish_step(&find, connected_result(&"ä".repeat(MAX_CAME_BACK_BYTES)));
    let long = steps(&sim)[0].exchange.clone().unwrap();
    assert!(long.shortened && long.came_back.unwrap().len() <= MAX_CAME_BACK_BYTES);
}

/// Whatever a driver writes, a try's journal never holds the start of a change, nor of
/// a look at a place no connection stands for.
#[test]
fn a_try_holds_only_looks_in_connected_apps() {
    let sim = begin(true);
    let effects = sim.next();
    let [Effect::RunStep { planned }] = effects.as_slice() else {
        panic!("a look")
    };
    let mut changes = planned.clone();
    changes.class = EffectClass::Final;
    let mut elsewhere = planned.clone();
    elsewhere.action = "weather.today".into();
    for planned in [changes, elsewhere] {
        let entry = sim.entry(RunEvent::StepPlanned(planned));
        assert_eq!(
            sim.state().check(&entry),
            Err(WorkflowError::TrialChangesNothing)
        );
    }
}
