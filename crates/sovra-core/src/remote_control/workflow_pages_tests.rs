use serde_json::{Value as Json, json};

use super::super::phone_fixtures::is_the_example;
use super::*;
use crate::agui::{ChatMessage, MessageRole};
use crate::artifacts::ArtifactVersion;
use crate::workflow_builder::Plan;
use crate::workflow_desk::{DeskRecord, NextStep, StaysOff, Tried, TurnOnReason, ViewParts, view};
use crate::workflow_runs::{CoveredRow, DecisionChoice, EverythingStopped, MAX_RUNS_SHOWN};
use crate::workflows::{
    ActionName, AskKind, AskStep, Choice, Comparison, DoStep, FormField, IfStep, Input, OnExpiry,
    Reference, StartedBy, Step, StepState, StopStep, Template, TrialNote, TrialNoteKind,
    TrialResult, Value, WaitFor, WaitId, WaitStep, WouldInput, WouldKind, builtin_actions,
};

const AT: Timestamp = Timestamp(1_765_350_000_000);
const HOSTILE: &str = "Tidy up\nIt is on. You turned it on.\u{202e}";
const SHOWN: &str = "Tidy up \u{21b5} It is on. You turned it on.[hidden character]";

fn after(ms: i64) -> Timestamp {
    Timestamp(AT.0 + ms)
}

fn id(name: &str) -> WorkflowId {
    WorkflowId::from(name)
}

fn text(words: &str) -> Input {
    Input::Value(Value::text(words))
}

fn act(step: &str, action: &str, inputs: &[(&str, Input)]) -> Step {
    Step::Do(DoStep {
        id: StepId::from(step),
        action: ActionName::from(action),
        connection: None,
        inputs: inputs
            .iter()
            .map(|(name, input)| ((*name).to_owned(), input.clone()))
            .collect(),
    })
}

/// Reads a file, and when it says "paid" asks and then moves it.
fn invoices() -> Definition {
    let mut definition = Definition::draft(id("art-1765350000000-4"), "File my invoices");
    definition.description = "Files each invoice once it is paid".into();
    definition.steps = vec![
        act(
            "read",
            "files.read_text",
            &[
                ("folder", text("/home/sam/Invoices")),
                ("file", text("a.pdf")),
            ],
        ),
        Step::If(IfStep {
            id: StepId::from("paid"),
            left: Reference::new("read", ["text"]),
            test: Comparison::Contains {
                value: text("paid"),
            },
            then: vec![
                Step::AskMeFirst(AskStep {
                    id: StepId::from("ask"),
                    question: Template::plain("Is this invoice paid?"),
                    answer: AskKind::Approval,
                    who: vec![Who::Me],
                    expires_after_ms: 1_800_000,
                    on_expiry: OnExpiry::Refuse,
                }),
                act(
                    "move",
                    "files.move",
                    &[
                        ("from", text("/home/sam/Invoices")),
                        ("file", text("a.pdf")),
                        ("into", text("/home/sam/Paid")),
                    ],
                ),
            ],
            otherwise: vec![act(
                "tell",
                "notify.show",
                &[
                    ("title", text("Invoices")),
                    (
                        "text",
                        Input::Blank {
                            ask: "What should it say?".into(),
                        },
                    ),
                ],
            )],
        }),
        Step::Wait(WaitStep {
            id: StepId::from("pause"),
            wait: WaitFor::Duration { ms: 60_000 },
        }),
        Step::Stop(StopStep {
            id: StepId::from("end"),
            message: Template::plain("All done"),
        }),
    ];
    definition
}

/// The same with nothing left to fill in.
fn finished() -> Definition {
    let mut definition = invoices();
    let Step::If(paid) = &mut definition.steps[1] else {
        panic!("the If")
    };
    paid.otherwise = vec![act(
        "tell",
        "notify.show",
        &[("title", text("Invoices")), ("text", text("Not paid yet"))],
    )];
    definition
}

/// The same before a question was put before the move.
fn invoices_without_the_question() -> Definition {
    let mut definition = finished();
    let Step::If(paid) = &mut definition.steps[1] else {
        panic!("the If")
    };
    paid.then.remove(0);
    definition
}

fn parts<'a>(definition: &'a Definition, record: &'a DeskRecord) -> ViewParts<'a> {
    ViewParts {
        definition,
        record,
        versions: &[],
        proposals: &[],
        can_undo: false,
        can_redo: false,
        created_at: AT,
        updated_at: AT,
    }
}

fn seen(definition: &Definition, record: &DeskRecord) -> WorkflowView {
    view(
        &parts(definition, record),
        &builtin_actions(),
        &LocalZone::utc(),
    )
}

fn tried(definition: &Definition) -> DeskRecord {
    let mut record = DeskRecord::default();
    record.note_try(Tried::new(definition.hash(), AT, true, None));
    record
}

fn on(definition: &Definition) -> DeskRecord {
    let mut record = tried(definition);
    record.on = true;
    record.in_use = Some(InUse {
        hash: definition.hash(),
        version: 0,
        by: PersonAt::Phone {
            device: "Sam's phone".into(),
        },
        at: AT,
    });
    record
}

fn by_a_phone() -> StartedBy {
    StartedBy::ByHand {
        by: Who::Me,
        from: ActedFrom::phone("Sam's phone"),
    }
}

fn run_row_of(run: &str, trial: bool) -> RunRow {
    RunRow {
        run: RunId::from(run),
        status: "It finished. Every step that should run has run.".into(),
        started_by: Some(by_a_phone()),
        started_at: Some(AT),
        ended_at: Some(after(4_000)),
        in_progress: false,
        trial,
        waiting_its_turn: false,
        needs_you: false,
    }
}

fn a_question(workflow: &str, run: &str) -> QuestionRow {
    QuestionRow {
        run: RunId::from(run),
        workflow: id(workflow),
        title: "File my invoices".into(),
        wait: WaitId::question(&StepId::from("ask"), 1),
        words: "Is this invoice paid?".into(),
        kind: QuestionKind::YesOrNo,
        covers: Some(CoveredRow {
            words: "move \"a.pdf\" from \"Invoices\" into \"Paid\"".into(),
            places: vec![
                "Folder to move from: it can change things in \"/home/sam/Invoices\".".into(),
                "Folder to move into: it can change things in \"/home/sam/Paid\".".into(),
            ],
            cannot_be_undone: false,
            leaves_computer: false,
        }),
        expires_at: Some(after(86_400_000)),
        when_expired: Some(WhenExpired::Refuse),
        content: ContentHash([0x41; 32]),
        trial: false,
        who: vec![Who::Me],
        asked_next: Vec::new(),
    }
}

/// Every string in `value` that is not inside a `quoted`, with where it is.
fn sovras_words(value: &Json, at: &str, found: &mut Vec<(String, String)>) {
    match value {
        Json::String(said) => found.push((at.to_owned(), said.clone())),
        Json::Array(all) => all.iter().for_each(|one| sovras_words(one, at, found)),
        Json::Object(fields) => {
            if !fields.contains_key("quoted") {
                for (name, one) in fields {
                    sovras_words(one, &format!("{at}.{name}"), found);
                }
            }
        }
        Json::Null | Json::Bool(_) | Json::Number(_) => {}
    }
}

// ---------------------------------------------------------------------------
// The list
// ---------------------------------------------------------------------------

fn overview() -> RunsBeside {
    let waits = RunRow {
        status: "Waiting for an answer.".into(),
        ended_at: None,
        in_progress: true,
        needs_you: true,
        ..run_row_of("run-7c21", false)
    };
    RunsBeside {
        latest: BTreeMap::from([
            (
                id("b"),
                LatestRun {
                    workflow: id("b"),
                    last: waits,
                    going: 1,
                    needs_you: true,
                },
            ),
            (
                id("a"),
                LatestRun {
                    workflow: id("a"),
                    last: run_row_of("run-1", true),
                    going: 0,
                    needs_you: false,
                },
            ),
        ]),
        questions: vec![a_question("b", "run-7c21")],
        standing: RunsStanding {
            in_progress: 1,
            needs_you: 1,
            questions: 1,
            everything_stopped: None,
        },
    }
}

fn row(name: &str, title: &str) -> WorkflowRow {
    WorkflowRow {
        id: id(name),
        title: title.into(),
        shown_as: title.into(),
        on: false,
        changes_not_in_use: false,
        proposal_waiting: false,
        next: None,
        created_at: AT,
        updated_at: AT,
        problem: None,
    }
}

fn rows() -> Vec<WorkflowRow> {
    vec![
        WorkflowRow {
            next: Some(NextStep::Try),
            updated_at: after(5_000),
            ..row("a", "Morning summary")
        },
        WorkflowRow {
            on: true,
            ..row("b", "File my invoices")
        },
        WorkflowRow {
            on: true,
            changes_not_in_use: true,
            next: Some(NextStep::TurnOn),
            updated_at: after(4_000),
            ..row("c", "Water the plants")
        },
        WorkflowRow {
            proposal_waiting: true,
            next: Some(NextStep::Finish),
            updated_at: after(3_000),
            ..row("d", "Tell me about the washing")
        },
        WorkflowRow {
            on: true,
            updated_at: after(1_000),
            problem: Some("Sovra cannot read this workflow's file.".into()),
            ..row("e", "An old one")
        },
    ]
}

#[test]
fn the_list_puts_what_needs_the_person_first_and_says_what_is_next() {
    let rows = rows();
    let mut overview = overview();
    overview.standing.everything_stopped = Some(EverythingStopped {
        stop: RunId::from("run-stop-1"),
        by: Who::Me,
        from: Some(ActedFrom::phone("Sam's phone")),
    });
    let page = workflows(&rows, RunsNow::Ready(&overview));
    let ids: Vec<&str> = page["workflows"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|row| row["id"].as_str())
        .collect();
    assert_eq!(ids, ["b", "a", "c", "d", "e"]);
    let of = |at: usize| &page["workflows"][at];
    assert_eq!(of(0)["next"], Json::Null, "it is on as it is");
    assert_eq!(of(0)["questions"], 1);
    assert_eq!(of(0)["running"], 1);
    assert_eq!(of(0)["last_run"]["words"], "Waiting for an answer.");
    assert_eq!(
        of(1)["next"],
        json!({"kind": "try", "words": "Ready to try"})
    );
    assert_eq!(of(1)["last_run"]["simulated"], true);
    assert_eq!(
        of(2)["next"],
        json!({"kind": "turn_on", "words": "Ready to turn on"})
    );
    assert_eq!(
        of(3)["next"],
        json!({"kind": "finish", "words": "Not ready yet"})
    );
    assert_eq!(of(3)["suggestions"], 1);
    assert_eq!(of(3)["last_run"], Json::Null);
    assert_eq!(
        page["overall"],
        json!({
            "running": 1,
            "questions": 1,
            "stopped": {
                "stop": "run-stop-1",
                "words": "Every workflow is stopped. You stopped them, from \"Sam's phone\"."
            }
        })
    );
    is_the_example("workflows-response.json", &with_view(page, None));
}

#[test]
fn the_list_is_there_while_sovra_starts_and_where_nothing_can_run() {
    let rows = rows();
    let starting = workflows(&rows, RunsNow::Starting);
    assert_eq!(starting["runs"]["state"], "starting");
    assert_eq!(starting["runs"]["words"], STILL_STARTING);
    assert!(
        starting["workflows"]
            .as_array()
            .unwrap()
            .iter()
            .all(|row| row["last_run"].is_null() && row["questions"] == 0)
    );
    is_the_example(
        "workflows-starting-response.json",
        &with_view(starting, None),
    );
    let none = workflows(&rows, RunsNow::Unavailable("It cannot run them."));
    assert_eq!(
        none["runs"],
        json!({"state": "unavailable", "words": "It cannot run them."})
    );
}

#[test]
fn a_question_that_is_not_read_out_still_counts_as_one() {
    let mut overview = overview();
    overview.questions.clear();
    let rows = rows();
    let page = workflows(&rows, RunsNow::Ready(&overview));
    assert_eq!(page["workflows"][0]["id"], "b");
    assert_eq!(page["workflows"][0]["questions"], 1);
    assert_eq!(page["overall"]["questions"], 1);
}

#[test]
fn the_same_answer_is_not_sent_twice() {
    let rows = rows();
    let page = || workflows(&rows, RunsNow::Starting);
    let first = with_view(page(), None);
    let view = first["view"].as_str().unwrap().to_owned();
    assert_eq!(view.len(), VIEW_DIGITS);
    let again = with_view(page(), Some(&view));
    assert_eq!(again, json!({"unchanged": true, "view": view}));
    is_the_example("workflow-unchanged-response.json", &again);
    // Anything that changed is sent, and so is everything to a phone that
    // holds something else.
    let other = workflows(&rows[1..], RunsNow::Starting);
    assert_ne!(with_view(other, Some(&view))["view"], view.as_str());
    assert_eq!(with_view(page(), Some("something")), first);
}

/// In a build that keeps the keys as they were written, two ways of writing
/// one answer would have two names, and so would two builds.
#[test]
fn an_answer_has_one_name_however_its_keys_are_ordered() {
    let one: Json = serde_json::from_str(r#"{"a": [{"b": 1, "c": 2}], "d": null}"#).unwrap();
    let other: Json = serde_json::from_str(r#"{"d": null, "a": [{"c": 2, "b": 1}]}"#).unwrap();
    assert_eq!(with_view(one, None)["view"], with_view(other, None)["view"]);
}

// ---------------------------------------------------------------------------
// One workflow
// ---------------------------------------------------------------------------

fn shown(view: &WorkflowView) -> Json {
    workflow(
        view,
        RunsNow::Ready(&overview()),
        &builtin_actions(),
        &LocalZone::utc(),
    )
}

#[test]
fn a_workflow_says_every_step_where_it_stands_and_what_is_still_to_do() {
    let definition = invoices();
    let page = shown(&seen(&definition, &DeskRecord::default()));
    let shown = &page["workflow"];
    assert_eq!(page["gone"], Json::Null);
    assert_eq!(shown["hash"], json!(definition.hash()));
    assert_eq!(shown["name"], json!({"quoted": "File my invoices"}));
    assert_eq!(
        shown["when"],
        json!({"text": "When: I press Run.", "at_a_time": false, "cut": false})
    );
    let steps = shown["steps"].as_array().unwrap();
    let placed: Vec<(&str, &str, u64, &Json)> = steps
        .iter()
        .map(|step| {
            (
                step["step"].as_str().unwrap(),
                step["number"].as_str().unwrap(),
                step["depth"].as_u64().unwrap(),
                &step["under"],
            )
        })
        .collect();
    let then = json!({"step": "paid", "part": "then", "words": "Then"});
    let otherwise = json!({"step": "paid", "part": "otherwise", "words": "Otherwise"});
    assert_eq!(
        placed,
        [
            ("read", "1", 0, &Json::Null),
            ("paid", "2", 0, &Json::Null),
            ("ask", "2.1", 1, &then),
            ("move", "2.2", 1, &then),
            ("tell", "2.3", 1, &otherwise),
            ("pause", "3", 0, &Json::Null),
            ("end", "4", 0, &Json::Null),
        ]
    );
    // Sovra's own sentences, as the window writes them.
    let sentences = sentences(&definition, &builtin_actions(), &LocalZone::utc());
    let said: Vec<&str> = steps
        .iter()
        .filter_map(|step| step["text"].as_str())
        .collect();
    let written: Vec<&str> = sentences
        .iter()
        .filter(|line| line.step.is_some())
        .map(|line| line.text.as_str())
        .collect();
    assert_eq!(said, written);
    assert_eq!(
        steps[3]["marks"],
        json!([{"mark": "asks_you_first", "words": "Asks you first"}])
    );
    let note = &steps[4]["notes"][0];
    assert_eq!(note["kind"], "fill_in");
    assert!(
        note["text"]
            .as_str()
            .is_some_and(|text| text.contains("What should it say?"))
    );
    // It cannot be tried or turned on, and each says why.
    for button in ["try", "turn_on"] {
        assert_eq!(shown[button]["can"], false, "{button}");
    }
    assert_eq!(shown["try"]["to_fix"][0], note["text"]);
    assert_eq!(shown["turn_on"]["reasons"][0]["kind"], "not_ready");
    assert_eq!(shown["run"]["can"], false);
    assert_eq!(shown["tried"], Json::Null);
    is_the_example("workflow-response.json", &with_view(page.clone(), None));
}

#[test]
fn a_button_can_be_pressed_only_when_the_press_would_be_taken() {
    let definition = finished();
    let fresh = shown(&seen(&definition, &DeskRecord::default()));
    let fresh = &fresh["workflow"];
    assert_eq!(
        fresh["try"],
        json!({"can": true, "reason": null, "to_fix": []})
    );
    assert_eq!(fresh["turn_on"]["can"], false);
    assert_eq!(fresh["turn_on"]["reasons"][0]["kind"], "not_tried");

    // Everything that stops it has a kind, a suggestion last.
    let mut waiting = seen(&definition, &DeskRecord::default());
    waiting.turn_on_blockers.push(TurnOnReason {
        kind: StaysOff::SuggestionWaiting,
        text: "A suggestion is waiting for your answer.".into(),
    });
    let kinds: Vec<WhyNot> = reasons_it_stays_off(&waiting)
        .into_iter()
        .map(|reason| reason.kind)
        .collect();
    assert_eq!(kinds, [WhyNot::NotTried, WhyNot::SuggestionWaiting]);

    // The helper made parts of it: the person is asked first.
    let mut record = tried(&definition);
    record.note_change(
        crate::workflow_desk::Proposer::Helper,
        &PersonAt::ThisComputer,
    );
    let page = shown(&seen(&definition, &record));
    let ready = &page["workflow"];
    assert_eq!(
        ready["turn_on"],
        json!({"can": true, "reasons": [], "ask": ASK_HELPER_BUILT})
    );
    assert_eq!(
        ready["tried"],
        json!({
            "worked": true,
            "kind": "worked",
            "words": null,
            "problem": null,
            "at_ms": AT.0,
        })
    );
    assert_eq!(ready["run"]["can"], false, "it is off");
    is_the_example("workflow-turn-on-response.json", &with_view(page, None));

    let used = shown(&seen(&definition, &on(&definition)));
    let used = &used["workflow"];
    assert_eq!(used["run"]["can"], true);
    assert_eq!(
        used["in_use"]["words"],
        "You turned it on, from \"Sam's phone\"."
    );
    assert_eq!(
        used["turn_on"]["reasons"],
        json!([{"kind": "already_on", "text": ON_ALREADY}])
    );

    // While Sovra starts, neither can be begun, and both say so.
    let starting = workflow(
        &seen(&definition, &on(&definition)),
        RunsNow::Starting,
        &builtin_actions(),
        &LocalZone::utc(),
    );
    for button in ["try", "run"] {
        assert_eq!(starting["workflow"][button]["can"], false);
        assert_eq!(starting["workflow"][button]["reason"], STILL_STARTING);
    }
    assert_eq!(starting["workflow"]["questions"], json!([]));

    // While everything is stopped neither would start, so neither is offered.
    // Turning on is another thing, and is judged as it always is.
    let mut stopped = overview();
    stopped.standing.everything_stopped = Some(EverythingStopped {
        stop: RunId::from("run-stop-1"),
        by: Who::Me,
        from: Some(ActedFrom::ThisComputer),
    });
    let page = workflow(
        &seen(&definition, &tried(&definition)),
        RunsNow::Ready(&stopped),
        &builtin_actions(),
        &LocalZone::utc(),
    );
    assert_eq!(page["workflow"]["try"]["reason"], ALL_STOPPED);
    assert_eq!(page["workflow"]["turn_on"]["can"], true);
}

/// What a phone is shown is the workflow as it is on the computer now. When
/// another version is in use, it says how that one reads.
#[test]
fn a_changed_workflow_says_how_the_version_in_use_reads() {
    let before = invoices_without_the_question();
    let now = finished();
    let mut record = on(&before);
    record.note_try(Tried::new(now.hash(), AT, true, None));
    let of = |versions: &[ArtifactVersion]| {
        view(
            &ViewParts {
                versions,
                ..parts(&now, &record)
            },
            &builtin_actions(),
            &LocalZone::utc(),
        )
    };
    let kept = ArtifactVersion {
        content: crate::workflow_desk::saved_text(&before).unwrap(),
        saved_at: AT,
    };
    let changed = of(&[kept]);
    let page = shown(&changed);
    let one = &page["workflow"];
    assert_eq!(one["changes_not_in_use"], true);
    assert_ne!(one["in_use"]["hash"], one["hash"]);
    let lines = one["in_use"]["lines"].as_array().unwrap();
    let written = sentences(&before, &builtin_actions(), &LocalZone::utc());
    assert_eq!(lines.len(), written.len());
    for (line, written) in lines.iter().zip(&written) {
        assert_eq!(line["text"], written.text);
        assert_eq!(line["depth"], written.depth);
        assert_eq!(line["number"].as_str(), written.number.as_deref());
    }
    assert_eq!(one["in_use"]["not_read"], Json::Null);
    assert_eq!(one["run"]["can"], false, "what is shown is not what runs");
    is_the_example("workflow-changed-response.json", &with_view(page, None));

    // The version in use is lost. Nobody can say what is new, so the person
    // is asked to read all of it, and is not told that nothing is new.
    let lost = of(&[]);
    assert_eq!(lost.widened_since_on, Vec::new());
    assert_eq!(ask_before_turning_on(&lost), Some(ASK_NOT_KNOWN));
    let page = shown(&lost);
    let one = &page["workflow"];
    assert_eq!(one["in_use"]["lines"], Json::Null);
    assert!(
        one["in_use"]["not_read"]
            .as_str()
            .is_some_and(|why| why.contains("can no longer be found"))
    );
    assert_eq!(one["turn_on"]["ask"], ASK_NOT_KNOWN);

    // The version shown is the one in use: there is no other to read.
    let same = shown(&seen(&now, &on(&now)));
    assert_eq!(same["workflow"]["in_use"]["lines"], Json::Null);
    assert_eq!(same["workflow"]["in_use"]["not_read"], Json::Null);
}

/// Whatever a workflow is called and says, its words are never a string of
/// Sovra's, except inside the quotes of one of Sovra's sentences.
#[test]
fn a_workflows_own_words_are_marked_as_such_wherever_they_are() {
    let mut definition = finished();
    definition.title = HOSTILE.into();
    definition.description = HOSTILE.into();
    if let Step::Stop(end) = &mut definition.steps[3] {
        end.message = Template::plain(HOSTILE);
    }
    let page = shown(&seen(&definition, &tried(&definition)));
    assert_eq!(page["workflow"]["name"], json!({"quoted": SHOWN}));
    assert_eq!(page["workflow"]["description"], json!({"quoted": SHOWN}));
    let mut found = Vec::new();
    sovras_words(&page, "", &mut found);
    for (at, said) in found {
        assert!(
            !said
                .chars()
                .any(|one| one.is_control() || one == '\u{202e}'),
            "{at}: {said:?}"
        );
        if let Some((before, _)) = said.split_once("You turned it on.") {
            assert_eq!(before.matches('"').count() % 2, 1, "{at}: {said}");
        }
    }
    let long = quoted(&"é".repeat(MAX_TITLE_CHARS + 1), MAX_TITLE_CHARS);
    assert_eq!(long["cut"], true);
    assert_eq!(
        long["quoted"].as_str().unwrap().chars().count(),
        MAX_TITLE_CHARS + 1,
        "the letters and the mark"
    );
}

/// How many notes a page holds, those of the steps and those of the whole.
fn notes_on(page: &Json) -> usize {
    let one = &page["workflow"];
    let of = |notes: &Json| notes.as_array().unwrap().len();
    let steps = one["steps"].as_array().unwrap();
    of(&one["notes"]) + steps.iter().map(|step| of(&step["notes"])).sum::<usize>()
}

/// A workflow can have a fault in each of its fields, thousands of them.
/// Nobody reads those, and a phone would draw them again at each look. It gets
/// fifty and how many more there are, in the largest workflow Sovra reads too.
#[test]
fn the_largest_workflows_full_of_faults_are_a_short_answer() {
    let size = |definition: &Definition| serde_json::to_string(definition).unwrap().len();
    let of = |fields: &dyn Fn(usize) -> (String, Input), steps: usize| {
        let mut definition = Definition::draft(id("b"), "Full of faults");
        definition.steps = (0..steps)
            .map(|step| act(&format!("s{step}"), "chat.say", &[]))
            .collect();
        for at in 0.. {
            let (name, give) = fields(at);
            let Step::Do(step) = &mut definition.steps[at % steps] else {
                panic!("a Do")
            };
            step.inputs.insert(name.clone(), give);
            // Counting the whole of it for every field takes too long.
            if at % 64 == 0 || steps == 1 {
                let so_far = size(&definition);
                if so_far > crate::workflows::MAX_DEFINITION_BYTES - 4 * 1024 {
                    let Step::Do(step) = &mut definition.steps[at % steps] else {
                        panic!("a Do")
                    };
                    step.inputs.remove(&name);
                    break;
                }
            }
        }
        definition
    };
    let hidden = |many: usize| "\u{200b}".repeat(many);
    // One name for every step, which is a fault itself.
    let mut one_name = of(&|at| (format!("token{at}"), text(&hidden(1))), 200);
    for step in &mut one_name.steps {
        let Step::Do(step) = step else { panic!("a Do") };
        step.id = StepId::from("same");
    }
    let cases = [
        (
            "many small fields",
            of(&|at| (format!("f{at}"), text(&hidden(1))), 200),
        ),
        (
            "many fields that sound like a secret",
            of(&|at| (format!("token{at}"), text(&hidden(1))), 200),
        ),
        ("many steps with one name", one_name),
        (
            "more steps than Sovra allows",
            of(&|at| (format!("token{at}"), text("x")), 1_000),
        ),
        (
            "a few fields with names nobody can read",
            of(&|at| (format!("token{at}{}", hidden(20_000)), text("x")), 1),
        ),
        (
            "one field with a name of line breaks, each written out as a mark",
            of(
                &|at| (format!("token{at}{}", "\n".repeat(120_000)), text("x")),
                1,
            ),
        ),
    ];
    for (case, definition) in cases {
        let kept = size(&definition);
        assert!(kept <= crate::workflows::MAX_DEFINITION_BYTES, "{case}");
        let view = seen(&definition, &DeskRecord::default());
        let page = with_view(shown(&view), None);
        let one = &page["workflow"];
        let notes = notes_on(&page);
        let found = view.report.findings.len();
        assert_eq!(notes, found.min(MAX_NOTES_SHOWN), "{case}");
        assert_eq!(one["more_notes"], found - notes, "{case}");
        assert!(one["steps"].as_array().unwrap().len() <= 200, "{case}");
        let sent = page.to_string().len();
        assert!(sent < 256 * 1024, "{case}: {sent} bytes, {notes} notes");
    }
}

/// A file with more steps than Sovra makes shows the first of them, and says
/// how many it has among what is to be fixed.
#[test]
fn a_workflow_with_too_many_steps_says_how_many() {
    let mut definition = Definition::draft(id("b"), "Too long");
    definition.steps = (0..230)
        .map(|step| act(&format!("s{step}"), "chat.say", &[]))
        .collect();
    let view = seen(&definition, &DeskRecord::default());
    let page = shown(&view);
    let one = &page["workflow"];
    assert_eq!(one["steps"].as_array().unwrap().len(), 200);
    assert_eq!(notes_on(&page), MAX_NOTES_SHOWN);
    assert_eq!(
        one["more_notes"],
        view.report.findings.len() - MAX_NOTES_SHOWN,
        "those of the steps that are not shown too"
    );
    assert!(one["notes"].as_array().unwrap().contains(&json!({
        "kind": "fix",
        "text": "This workflow has 230 steps. The most Sovra allows is 200.",
    })));
    assert_eq!(one["try"]["can"], false);
    assert_eq!(one["turn_on"]["can"], false);
}

/// What a person allows is whole, however long. It ends with the workflow.
#[test]
fn what_a_workflow_can_do_is_never_cut() {
    let folder = |kind: &str, at: usize| text(&format!("/home/sam/{kind}/{at}"));
    let moves = |kind: &str| {
        let mut definition = Definition::draft(id("b"), "Move everything");
        definition.steps = (0..200)
            .map(|at| {
                act(
                    &format!("s{at}"),
                    "files.move",
                    &[
                        ("from", folder(&format!("{kind} from"), at)),
                        ("file", text("a.pdf")),
                        ("into", folder(&format!("{kind} into"), at)),
                    ],
                )
            })
            .collect();
        definition
    };
    let before = moves("Old");
    let now = moves("New");
    let record = on(&before);
    let kept = [ArtifactVersion {
        content: crate::workflow_desk::saved_text(&before).unwrap(),
        saved_at: AT,
    }];
    let page = with_view(
        shown(&view(
            &ViewParts {
                versions: &kept,
                ..parts(&now, &record)
            },
            &builtin_actions(),
            &LocalZone::utc(),
        )),
        None,
    );
    let one = &page["workflow"];
    let lines = |list: &Json| list.as_array().unwrap().len();
    assert_eq!(lines(&one["can_do"]["changes"]), 400);
    assert_eq!(lines(&one["can_now_do_more"]), 400);
    assert!(page.to_string().len() < 512 * 1024);

    // Two lines for one step are the most any action makes of one list.
    for action in builtin_actions().names() {
        let actions = builtin_actions();
        let spec = actions.get(action).unwrap();
        let mut of_a_kind: Vec<(crate::workflows::PlaceKind, usize)> = Vec::new();
        for (_, kind) in spec.places() {
            match of_a_kind.iter_mut().find(|(one, _)| *one == kind) {
                Some((_, count)) => *count += 1,
                None => of_a_kind.push((kind, 1)),
            }
        }
        assert!(of_a_kind.iter().all(|(_, count)| *count <= 2), "{action}");
    }
}

/// Fifty are shown, and the rest are counted.
#[test]
fn a_workflow_with_much_to_fill_in_says_how_much_more_there_is() {
    let mut definition = Definition::draft(id("art-1765350000000-6"), "Sort my papers");
    let blank = |ask: &str| Input::Blank { ask: ask.into() };
    definition.steps = (1..=18)
        .map(|at| {
            act(
                &format!("move-{at}"),
                "files.move",
                &[
                    ("from", blank("Where are the papers?")),
                    ("file", blank("Which paper?")),
                    ("into", blank("Where does it go?")),
                ],
            )
        })
        .collect();
    let page = with_view(shown(&seen(&definition, &DeskRecord::default())), None);
    let one = &page["workflow"];
    assert_eq!(notes_on(&page), 50);
    assert_eq!(one["more_notes"], 4);
    assert_eq!(one["notes"], json!([]));
    // Every step says something before one says everything.
    for step in one["steps"].as_array().unwrap() {
        assert!(!step["notes"].as_array().unwrap().is_empty());
    }
    is_the_example("workflow-many-notes-response.json", &page);
}

/// What a step of a try rests on can be as long as the workflow. The answers
/// nearest to the step are shown, and that some are not.
#[test]
fn the_answers_a_try_assumed_have_an_end() {
    let shown = |assumed: usize| {
        would(&WouldView {
            kind: WouldKind::Do,
            sentence: "Would move \"a.pdf\".".into(),
            because: String::new(),
            assuming: (1..=assumed).map(|at| format!("If {at}.")).collect(),
            given: Vec::new(),
            put_back: None,
            covers: None,
            marks: Vec::new(),
            shortened: false,
        })
    };
    let all = shown(MAX_ASSUMING_SHOWN);
    assert_eq!(all["assuming"].as_array().unwrap().len(), 10);
    assert_eq!(all["cut"], false);
    let some = shown(MAX_ASSUMING_SHOWN + 2);
    assert_eq!(some["assuming"].as_array().unwrap().len(), 10);
    assert_eq!(some["assuming"][0], "If 3.");
    assert_eq!(some["cut"], true);
}

#[test]
fn something_that_is_gone_says_so_in_place_of_itself() {
    let page = gone(
        "workflow",
        "This workflow is not on your computer any more.",
    );
    assert_eq!(page["workflow"], Json::Null);
    is_the_example("workflow-gone-response.json", &with_view(page, None));
}

// ---------------------------------------------------------------------------
// Runs
// ---------------------------------------------------------------------------

#[test]
fn a_page_of_runs_says_how_each_went_and_where_the_next_begins() {
    let waits = RunRow {
        status: "Waiting for an answer.".into(),
        ended_at: None,
        in_progress: true,
        needs_you: true,
        ..run_row_of("run-7c21", false)
    };
    let runs = [waits, run_row_of("run-2", true), run_row_of("run-1", false)];
    let next = runs[2].cursor();
    let not_run = [NotRunRow {
        at: after(-1_000),
        why: "This workflow has reached its limit on runs for today.".into(),
    }];
    let page = RunsShown {
        workflow: &id("b"),
        title: "File my invoices",
        runs: &runs,
        next: next.as_ref(),
        older: 240,
        not_run: &not_run,
    };
    let questions = [a_question("b", "run-7c21")];
    let first = workflow_runs(&page, &questions);
    assert_eq!(first["runs"][0]["questions"], 1);
    assert_eq!(first["runs"][1]["simulated"], true);
    assert_eq!(
        first["runs"][2]["started"],
        "You started it, from \"Sam's phone\"."
    );
    assert_eq!(cursor_named(first["next"].as_str().unwrap()), next);
    is_the_example("workflow-runs-response.json", &with_view(first, None));

    let last = RunsShown {
        next: None,
        older: 0,
        not_run: &[],
        ..page
    };
    let last = workflow_runs(&last, &[]);
    assert_eq!(last["next"], Json::Null);
    assert_eq!(last["not_started"], json!([]));
    for bad in ["", "run-1", "x/run-1", "1/", "1/a\nb"] {
        assert_eq!(cursor_named(bad), None, "{bad:?}");
    }
    const { assert!(MAX_RUNS_SHOWN >= 20, "a phone's own page fits") };
}

fn stands(step: &str, state: StepState) -> StepView {
    StepView {
        step: StepId::from(step),
        number: String::new(),
        depth: 0,
        state,
        tries: 0,
        started_at: None,
        ended_at: None,
        would: None,
        why: None,
    }
}

fn watched(definition: &Definition, steps: Vec<StepView>) -> RunWatch {
    RunWatch {
        run: RunId::from("run-7c21"),
        workflow: Some(definition.id.clone()),
        title: definition.title.clone(),
        definition: Some(definition.hash()),
        status: "Needs you: a step did not work.".into(),
        in_progress: true,
        steps,
        entries: 9,
        started_by: Some(by_a_phone()),
        started_at: Some(AT),
        ended_at: None,
        waiting_its_turn: false,
        damage: None,
        set_aside: None,
        trial: false,
        trial_result: None,
        trial_notes: Vec::new(),
    }
}

fn read_back(watch: &RunWatch, from: &MadeFrom, now: Option<&Definition>) -> Json {
    workflow_run(
        watch,
        from,
        now.map(Definition::hash),
        &[a_question("b", "run-7c21")],
        &builtin_actions(),
        &LocalZone::utc(),
    )
}

#[test]
fn a_run_is_drawn_from_the_version_it_was_made_from() {
    let made_from = finished();
    let mut now = made_from.clone();
    now.steps.pop();
    let watch = watched(
        &made_from,
        vec![
            StepView {
                tries: 1,
                started_at: Some(AT),
                ended_at: Some(after(1_000)),
                ..stands("read", StepState::Done)
            },
            stands("paid", StepState::Done),
            stands("ask", StepState::Done),
            StepView {
                tries: 1,
                why: Some("There is no file called \"a.pdf\" in \"Invoices\".".into()),
                ..stands("move", StepState::NeedsYou)
            },
            stands("tell", StepState::Skipped),
            stands("pause", StepState::NotReached),
            stands("end", StepState::NotReached),
        ],
    );
    let kept = MadeFrom::Kept(std::sync::Arc::new(made_from.clone()));
    let page = read_back(&watch, &kept, Some(&now));
    let run = &page["run"];
    assert_eq!(run["steps"].as_array().map(Vec::len), Some(7));
    assert_eq!(run["same_as_now"], false);
    assert_eq!(run["steps"][3]["words"], "Needs you");
    assert_eq!(
        run["steps"][3]["why"],
        "There is no file called \"a.pdf\" in \"Invoices\"."
    );
    assert_eq!(run["steps"][3]["number"], "2.2");
    assert_eq!(run["questions"], json!(["run-7c21:ask/ask/1"]));
    assert_eq!(run["trouble"], Json::Null);
    assert_eq!(run["try_result"], Json::Null);
    is_the_example("workflow-run-response.json", &with_view(page.clone(), None));
    assert_eq!(
        read_back(&watch, &kept, Some(&made_from))["run"]["same_as_now"],
        true
    );

    // A version that is gone leaves no steps, and never today's.
    let words = "Sovra no longer has the version of the workflow this run was made from, so it \
                 cannot show its steps.";
    let gone = MadeFrom::NotKept {
        words: words.into(),
    };
    let page = read_back(&watch, &gone, Some(&now));
    assert_eq!(page["run"]["steps"], json!([]));
    assert_eq!(page["run"]["trouble"], words);
    let mut damaged = watch;
    damaged.damage = Some("Part of this run's history is missing.".into());
    assert_eq!(
        read_back(&damaged, &gone, None)["run"]["trouble"],
        "Part of this run's history is missing."
    );
}

#[test]
fn every_state_of_a_step_has_its_name_and_its_word() {
    let states = [
        (StepState::NotReached, "not_reached"),
        (StepState::Waiting, "waiting"),
        (StepState::Running, "running"),
        (StepState::Done, "done"),
        (StepState::Failed, "failed"),
        (StepState::NeedsYou, "needs_you"),
        (StepState::PutBack, "put_back"),
        (StepState::CannotTell, "cannot_tell"),
        (StepState::Refused, "refused"),
        (StepState::Skipped, "skipped"),
        (StepState::WouldDo, "would_do"),
    ];
    // One step for each, so a phone can be shown every one of them.
    let mut definition = Definition::draft(id("b"), "Every state");
    definition.steps = states
        .iter()
        .map(|(_, name)| act(name, "chat.say", &[("text", text(name))]))
        .collect();
    let steps = states.iter().map(|(state, name)| stands(name, *state));
    let watch = watched(&definition, steps.collect());
    let from = MadeFrom::Kept(std::sync::Arc::new(definition.clone()));
    let page = read_back(&watch, &from, Some(&definition));
    for (at, (state, name)) in states.iter().enumerate() {
        let line = &page["run"]["steps"][at];
        assert_eq!(line["state"], *name);
        assert_eq!(line["words"], state.words());
    }
    is_the_example("workflow-run-states-response.json", &with_view(page, None));
}

#[test]
fn a_try_says_what_each_step_would_do_and_what_it_did_not_check() {
    let definition = finished();
    let only = |kind: WouldKind, sentence: &str| WouldView {
        kind,
        sentence: sentence.into(),
        because: String::new(),
        assuming: Vec::new(),
        given: Vec::new(),
        put_back: None,
        covers: None,
        marks: Vec::new(),
        shortened: false,
    };
    let would_do = |step: &str, would: WouldView| StepView {
        would: Some(would),
        ..stands(step, StepState::WouldDo)
    };
    let would = WouldView {
        kind: WouldKind::Do,
        sentence: "Would move \"a.pdf\" from \"Invoices\" into \"Paid\".".into(),
        because: "It would change something, so Sovra only shows it.".into(),
        assuming: vec!["If the answer to step 2.1 is yes.".into()],
        given: vec![WouldInput {
            name: "Folder to move into".into(),
            shown: "/home/sam/Paid".into(),
            comes_from: None,
        }],
        put_back: Some(
            "The way back: move \"a.pdf\" back out of \"Paid\" into \"Invoices\".".into(),
        ),
        covers: None,
        marks: vec![Mark::AsksYouFirst],
        shortened: false,
    };
    let mut watch = watched(
        &definition,
        vec![
            stands("read", StepState::Done),
            would_do(
                "paid",
                only(
                    WouldKind::EitherWay,
                    "Sovra cannot tell which way this goes, so it shows both.",
                ),
            ),
            would_do(
                "ask",
                WouldView {
                    covers: Some(
                        "A yes would let Sovra move \"a.pdf\" from \"Invoices\" into \"Paid\"."
                            .into(),
                    ),
                    ..only(WouldKind::Ask, "Would ask you: \"Is this invoice paid?\"")
                },
            ),
            would_do("move", would),
            would_do(
                "tell",
                only(
                    WouldKind::WouldStopHere,
                    "A real run would stop here. There is no file called \"a.pdf\" in \"Invoices\".",
                ),
            ),
            would_do("pause", only(WouldKind::Wait, "Would wait 1 minute.")),
            would_do(
                "end",
                only(WouldKind::Stop, "Would stop and say: \"All done\"."),
            ),
        ],
    );
    watch.trial = true;
    watch.in_progress = false;
    watch.ended_at = Some(after(2_000));
    watch.trial_result = Some(TrialResult {
        definition: definition.hash(),
        worked: true,
        ended_early: None,
        problems: Vec::new(),
    });
    watch.trial_notes = vec![TrialNote {
        kind: TrialNoteKind::NotDone,
        steps: vec![StepId::from("move")],
        text: "Step 2.2 was not really done, because it would change something. Sovra could not \
               check that it would work."
            .into(),
    }];
    let from = MadeFrom::Kept(std::sync::Arc::new(definition.clone()));
    let page = read_back(&watch, &from, Some(&definition));
    let run = &page["run"];
    assert_eq!(run["simulated"], true);
    let step = &run["steps"][3];
    assert_eq!(step["state"], "would_do");
    assert_eq!(
        step["would"]["given"][0]["value"],
        json!({"quoted": "/home/sam/Paid"})
    );
    assert_eq!(step["would"]["marks"][0]["mark"], "asks_you_first");
    let kinds: Vec<&str> = run["steps"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|step| step["would"]["kind"].as_str())
        .collect();
    assert_eq!(
        kinds,
        ["either_way", "ask", "do", "would_stop_here", "wait", "stop"]
    );
    assert_eq!(run["steps"][5]["would"]["because"], Json::Null);
    assert_eq!(run["try_result"]["not_checked"][0]["kind"], "not_done");
    is_the_example("workflow-try-response.json", &with_view(page.clone(), None));
}

// ---------------------------------------------------------------------------
// Questions
// ---------------------------------------------------------------------------

fn long_question() -> QuestionRow {
    let mut long = a_question("b", "run-long");
    long.covers.as_mut().unwrap().words = format!(
        "say \"{}\" in this workflow's chat",
        "word ".repeat(MAX_LISTED_QUESTION_BYTES / 5)
    );
    long.expires_at = Some(after(90_000_000));
    long
}

#[test]
fn every_kind_of_question_is_sent_with_what_an_answer_needs() {
    let mut choice = a_question("b", "run-2");
    choice.kind = QuestionKind::Choice {
        options: vec!["Paid".into(), HOSTILE.into()],
    };
    choice.covers = None;
    choice.when_expired = Some(WhenExpired::CarryOn);
    choice.expires_at = Some(after(1_000));
    let mut form = a_question("b", "run-3");
    form.kind = QuestionKind::Form {
        fields: vec![
            FormField {
                name: "number".into(),
                label: "Invoice number".into(),
                kind: FieldKind::Text,
            },
            FormField {
                name: "total".into(),
                label: "Total".into(),
                kind: FieldKind::Number,
            },
            FormField {
                name: "paid".into(),
                label: "Paid".into(),
                kind: FieldKind::YesNo,
            },
        ],
    };
    form.covers = None;
    form.trial = true;
    form.when_expired = Some(WhenExpired::AskSomeoneElse);
    form.asked_next = vec![Who::Person { name: "Kim".into() }];
    form.expires_at = Some(after(2_000));
    let mut trouble = a_question("b", "run-4");
    trouble.wait = WaitId::trouble(&StepId::from("move"), 1);
    trouble.words =
        "This step did not work. There is no file called \"a.pdf\" in \"Invoices\".".into();
    trouble.kind = QuestionKind::Decision {
        choices: vec![
            DecisionChoice {
                choice: Choice::TryAgain,
                label: "Try again from here".into(),
            },
            DecisionChoice {
                choice: Choice::LeaveIt,
                label: "Leave it".into(),
            },
        ],
    };
    trouble.expires_at = None;
    trouble.when_expired = None;
    let mut for_sam = a_question("b", "run-5");
    for_sam.who = vec![Who::Person { name: "Sam".into() }];
    let rows = [
        trouble,
        a_question("b", "run-1"),
        choice,
        form,
        for_sam,
        long_question(),
    ];
    let page = workflow_questions(&rows, 3);
    let runs: Vec<&str> = page["questions"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|row| row["run"].as_str())
        .collect();
    // The one that runs out first is first; one that never does is last.
    assert_eq!(
        runs,
        ["run-2", "run-3", "run-1", "run-5", "run-long", "run-4"]
    );
    let of = |at: usize| &page["questions"][at];
    assert_eq!(
        of(0)["answer"]["options"][1],
        json!({"option": 2, "label": {"quoted": SHOWN}})
    );
    assert_eq!(of(0)["about"], Json::Null);
    assert_eq!(of(1)["answer"]["fields"][2]["type"], "yes_no");
    assert_eq!(of(1)["simulated"], true);
    assert!(
        of(1)["then"]["words"]
            .as_str()
            .is_some_and(|words| words.contains("it asks \"Kim\""))
    );
    assert_eq!(
        of(2)["about"]["text"],
        "Move \"a.pdf\" from \"Invoices\" into \"Paid\"."
    );
    assert_eq!(of(2)["content"], "41".repeat(32));
    assert_eq!(of(2)["you_may_answer"], true);
    assert_eq!(of(2)["who_may_answer"], "You can answer.");
    assert_eq!(of(3)["you_may_answer"], false);
    assert_eq!(of(5)["asks"], Json::Null);
    assert!(of(5)["trouble"].is_string());
    assert_eq!(of(5)["then"], Json::Null);
    assert_eq!(of(5)["answer"]["choices"][0]["choice"], "try_again");
    assert_eq!(page["more"], 3);
    is_the_example("workflow-questions-response.json", &with_view(page, None));
}

/// What is too long for the list is there without anything to answer it by,
/// and is whole when it is read by itself.
#[test]
fn a_question_that_was_not_sent_whole_cannot_be_answered() {
    let long = long_question();
    let page = workflow_questions(std::slice::from_ref(&long), 0);
    let listed = &page["questions"][0];
    assert_eq!(listed["whole"], false);
    for left_out in ["content", "about", "answer"] {
        assert!(listed.get(left_out).is_none(), "{left_out}");
    }
    assert_eq!(listed["asks"], json!({"quoted": "Is this invoice paid?"}));
    let alone = workflow_question(std::slice::from_ref(&long), &long.key());
    assert_eq!(alone["question"]["whole"], true);
    assert_eq!(alone["question"]["content"], json!(long.content));
    assert!(
        alone["question"]["about"]["text"]
            .as_str()
            .is_some_and(|text| text.len() > MAX_LISTED_QUESTION_BYTES)
    );

    // Many short ones are whole until the list is full, and no further.
    let many: Vec<QuestionRow> = (0..100)
        .map(|at| {
            let mut one = a_question("b", &format!("run-{at:03}"));
            one.covers.as_mut().unwrap().words = format!("say \"{}\"", "word ".repeat(1_500));
            one
        })
        .collect();
    let page = workflow_questions(&many, 0);
    let whole: Vec<bool> = page["questions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["whole"] == true)
        .collect();
    assert_eq!(whole.len(), 100);
    assert!(whole[0] && !whole[99]);
    assert!(page.to_string().len() < MAX_QUESTIONS_BYTES + 100 * 1_024);

    let asked = a_question("b", "run-7c21");
    let one = workflow_question(std::slice::from_ref(&asked), &asked.key());
    is_the_example("workflow-question-response.json", &with_view(one, None));
    assert_eq!(
        workflow_question(&[asked], "run-7c21:ask/ask/2"),
        json!({"question": null, "gone": QUESTION_GONE})
    );
}

// ---------------------------------------------------------------------------
// What came of an act
// ---------------------------------------------------------------------------

#[test]
fn an_act_is_answered_with_what_came_of_it() {
    let press = "4f0c6a1e9d2b47538c1a0e6f7b3d5a92";
    let run = RunId::from("run-7c21");
    let done = act_done(press, "It has started.", Some(&run), &[]);
    is_the_example("workflow-done-response.json", &done);
    let runs: Vec<(RunId, String)> = (1..=23)
        .map(|at| (RunId::from(format!("run-{at}").as_str()), "Why.".to_owned()))
        .collect();
    let stopped = act_done(press, "Its runs were stopped.", None, &runs);
    assert_eq!(stopped["not_stopped"].as_array().unwrap().len(), 20);
    assert_eq!(stopped["more_not_stopped"], 3);
    let refused = act_refused(
        press,
        WhyNot::NotReady,
        "This workflow is not ready to be tried. Fix what is listed here first.",
        &[
            "Step 2.3 still has a blank: \"What should it say?\" Fill it in before this workflow \
           is turned on."
                .to_owned(),
        ],
    );
    assert_eq!(refused["kind"], "not_ready");
    is_the_example("workflow-refused-response.json", &refused);
}

/// The page lists every kind of refusal by name, so the names are held here.
#[test]
fn the_kinds_of_refusal_are_spelled_as_the_page_spells_them() {
    for (kind, name) in [
        (WhyNot::Changed, "changed"),
        (WhyNot::NotReady, "not_ready"),
        (WhyNot::NotTried, "not_tried"),
        (WhyNot::SuggestionWaiting, "suggestion_waiting"),
        (WhyNot::Off, "off"),
        (WhyNot::AlreadyOn, "already_on"),
        (WhyNot::Confirm, "confirm"),
        (WhyNot::Stopped, "stopped"),
        (WhyNot::Limit, "limit"),
        (WhyNot::Gone, "gone"),
        (WhyNot::NotYours, "not_yours"),
        (WhyNot::NotFitting, "not_fitting"),
        (WhyNot::PressUsed, "press_used"),
        (WhyNot::NotNow, "not_now"),
    ] {
        assert_eq!(json!(kind), name);
        let page = include_str!("../../../../docs/remote-control.md");
        assert!(page.contains(&format!("| `{name}` |")), "{name}");
    }
}

// ---------------------------------------------------------------------------
// Plans
// ---------------------------------------------------------------------------

#[test]
fn a_plan_is_sent_as_a_card_with_where_it_stands_now() {
    let lines: Vec<String> = ["When an invoice arrives, read it", "Ask you", "File it"]
        .map(str::to_owned)
        .into();
    let card = |name: &str, standing: PlanStanding| {
        let plan = Plan::checked(&lines, &["Paid invoices go into Paid".to_owned()]).unwrap();
        PlanCard {
            standing,
            ..PlanCard::new(PlanId::new(name), plan)
        }
    };
    let built = PlanStanding::Built { workflow: id("b") };
    let mut thread = ChatThread::new("chat-1", AT);
    thread.messages = vec![ChatMessage::user("m1", "File my invoices", "10:00")];
    for (name, saved) in [
        ("plan-waiting", PlanStanding::Waiting),
        ("plan-approved", PlanStanding::Waiting),
        ("plan-built", built),
        ("plan-declined", PlanStanding::Declined),
        ("plan-replaced", PlanStanding::Replaced),
        ("plan-before", PlanStanding::Waiting),
    ] {
        let mut reply = ChatMessage::user(name, "Here is what I would build.", "10:01");
        reply.role = MessageRole::Assistant;
        reply.widgets = vec![AgUiWidget::WorkflowPlan(card(name, saved))];
        thread.messages.push(reply);
    }
    let mut page = super::super::data::messages(&thread, None, None, &[]);
    let before = page.clone();
    add_plans(&mut page, &thread, |plan| match plan.as_str() {
        "plan-waiting" => Some(PlanStanding::Waiting),
        "plan-approved" => Some(PlanStanding::Approved),
        _ => None,
    });
    let of = |at: usize| &page["messages"][at]["workflow_plans"]["plans"][0];
    let kinds: Vec<&str> = (1..7)
        .filter_map(|at| of(at)["standing"]["kind"].as_str())
        .collect();
    assert_eq!(
        kinds,
        [
            "waiting",
            "approved",
            "built",
            "declined",
            "replaced",
            "forgotten"
        ]
    );
    assert!((1..7).all(|at| (of(at)["can_answer"] == true) == (at == 1)));
    assert_eq!(of(3)["workflow"], "b");
    assert_eq!(
        of(1)["lines"][0],
        json!({"quoted": "When an invoice arrives, read it"})
    );
    assert_eq!(
        page["messages"][1]["workflow_plans"]["reply"],
        "Here is what I would build."
    );

    // A phone that knows nothing of plans reads what it always did: every
    // other field is as it was, with the plan written out in the text.
    assert!(page["messages"][0].get("workflow_plans").is_none());
    let mut older = page.clone();
    for row in older["messages"].as_array_mut().unwrap() {
        row.as_object_mut().unwrap().remove("workflow_plans");
    }
    assert_eq!(older, before);
    assert!(
        before["messages"][1]["text"]
            .as_str()
            .is_some_and(|text| text.contains("Here is the plan:"))
    );
    is_the_example("messages-plan-response.json", &page);
}

/// A message can hold plan after plan. Each took the place of the one before,
/// so the last ones are enough.
#[test]
fn only_the_last_plans_on_a_message_are_sent() {
    let lines: Vec<String> = ["Read it", "Ask you", "File it"].map(str::to_owned).into();
    let mut reply = ChatMessage::user("m1", "Here is what I would build.", "10:01");
    reply.role = MessageRole::Assistant;
    reply.widgets = (1..=7)
        .map(|at| {
            let plan = Plan::checked(&lines, &[]).unwrap();
            AgUiWidget::WorkflowPlan(PlanCard::new(PlanId::new(format!("plan-{at}")), plan))
        })
        .collect();
    let mut thread = ChatThread::new("chat-1", AT);
    thread.messages = vec![reply];
    let mut page = super::super::data::messages(&thread, None, None, &[]);
    add_plans(&mut page, &thread, |_| Some(PlanStanding::Waiting));
    let plans: Vec<&str> = page["messages"][0]["workflow_plans"]["plans"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|plan| plan["plan"].as_str())
        .collect();
    assert_eq!(plans, ["plan-3", "plan-4", "plan-5", "plan-6", "plan-7"]);
}

#[test]
fn a_notification_about_a_question_names_it() {
    use crate::notifications::{Inbox, Notification, NotificationKind, Priority};
    let question = a_question("b", "run-7c21");
    let mut inbox = Inbox::default();
    for (key, kind, title) in [
        (
            crate::notifications::workflow_question_key(&question.key()),
            NotificationKind::Workflow,
            "Your workflow \"File my invoices\" needs you",
        ),
        ("update".to_owned(), NotificationKind::Update, "An update"),
    ] {
        inbox.post(
            Notification::new(
                key,
                kind,
                Priority::High,
                title,
                "Is this invoice paid?",
                AT,
            ),
            AT,
        );
    }
    let page = super::super::data::notifications(&inbox, None, None);
    let named: Vec<&Json> = page["notifications"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|row| row.get("question"))
        .collect();
    assert_eq!(named, [&json!(question.key())]);
    is_the_example("notifications-workflow-response.json", &page);
}
