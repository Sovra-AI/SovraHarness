use serde_json::{Value as Json, json};

use super::super::phone_fixtures::is_the_example;
use super::*;
use crate::agui::{ChatMessage, MessageRole};
use crate::artifacts::ArtifactVersion;
use crate::workflow_builder::Plan;
use crate::workflow_desk::{
    DeskRecord, NextStep, ProposalId, StoredProposal, Tried, ViewParts, evaluate_proposal, view,
};
use crate::workflow_runs::{
    CoveredRow, EverythingStopped, MAX_RUNS_SHOWN, SetTimeRow, next_starts,
};
use crate::workflows::{
    ActionName, ActionOutcome, Answer, AskKind, AskStep, AttemptOutcome, Choice, Comparison,
    DoStep, Edit, Effect, FileSeen, FilesSeen, FormField, IfStep, Input, JournalEntry, NextStart,
    NotStarted, OnExpiry, OpenWait, Outcome, Reference, RunEvent, RunState, StartTime, StartedBy,
    Step, StepPlanned, StepState, StopStep, Template, TriggerEventId, Value, WaitFor, WaitId,
    WaitStep, When, WhyNotStarted, WouldKind, builtin_actions, fold, next, run_view, start,
    start_trial, trial_notes, trial_result, wake_at,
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

/// The same, every day at `hour`.
fn every_day_at(hour: u8) -> Definition {
    let mut definition = finished();
    definition.when = When::AtATime {
        cadence: StartTime::Daily { hour, minute: 0 },
    };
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
        now: AT,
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
    // They said yes to it before it started.
    record.let_try_read(definition, None, &builtin_actions());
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
        chat: None,
    }
}

fn run_row_of(run: &str, trial: bool) -> RunRow {
    let ended = if trial {
        Outcome::Trial {
            end: Box::new(Outcome::Done),
            would_stop_at: 0,
        }
    } else {
        Outcome::Done
    };
    RunRow {
        run: RunId::from(run),
        status: ended.words(),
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
        answer_goes_to: None,
        who: vec![Who::Me],
        asked_next: Vec::new(),
        chat: None,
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
        next_starts: BTreeMap::new(),
    }
}

const HOUR_MS: i64 = 3_600_000;

/// What the service says of the one workflow that has a set time.
fn starts_next(
    workflow: &str,
    next: NextStart,
    stopped: Option<EverythingStopped>,
) -> BTreeMap<WorkflowId, String> {
    let row = SetTimeRow {
        next,
        not_started: None,
    };
    let standing = RunsStanding {
        in_progress: 0,
        needs_you: 0,
        questions: 0,
        everything_stopped: stopped,
    };
    let set_times = BTreeMap::from([(id(workflow), row)]);
    next_starts(&standing, &set_times, &LocalZone::utc(), AT)
}

fn row(name: &str, title: &str) -> WorkflowRow {
    WorkflowRow {
        id: id(name),
        title: title.into(),
        shown_as: title.into(),
        on: false,
        steps: Some(2),
        changes_not_in_use: false,
        proposal_waiting: false,
        next: None,
        created_at: AT,
        updated_at: AT,
        problem: None,
        hash: None,
        when: None,
        put_to_use: false,
        glance: Vec::new(),
        waits_to_go_live: false,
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
        &view.definition.title,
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
    // It can be neither tried nor run, and both say why.
    for button in ["try", "run", "turn_on"] {
        assert_eq!(shown[button]["can"], false, "{button}");
    }
    for button in ["try", "run"] {
        assert_eq!(shown[button]["to_fix"][0], note["text"], "{button}");
    }
    // It has no switch.
    assert_eq!(
        shown["turn_on"]["reasons"],
        json!([{"kind": "already_on", "text": RUNS_WHEN_PRESSED}])
    );
    assert_eq!(shown["tried"], Json::Null);
    is_the_example("workflow-response.json", &with_view(page.clone(), None));
}

#[test]
fn the_list_says_when_a_workflow_with_a_set_time_starts_next() {
    let rows = [
        WorkflowRow {
            on: true,
            ..row("c", "Water the plants")
        },
        WorkflowRow {
            on: true,
            updated_at: after(-1_000),
            ..row("b", "File my invoices")
        },
        // It has a time to start at, and is off.
        WorkflowRow {
            next: Some(NextStep::TurnOn),
            updated_at: after(-2_000),
            ..row("a", "Morning summary")
        },
    ];
    let at_eight = NextStart::At(after(HOUR_MS));
    let mut beside = overview();
    beside.next_starts = starts_next("c", at_eight, None);
    beside.next_starts.extend(starts_next("a", at_eight, None));
    let page = workflows(&rows, RunsNow::Ready(&beside));
    let said: Vec<(&str, Option<&Json>)> = page["workflows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| (row["id"].as_str().unwrap(), row.get("next_start")))
        .collect();
    let next = json!("Next: Wednesday 10 December at 8:00.");
    assert_eq!(said, [("b", None), ("c", Some(&next)), ("a", None)]);
    is_the_example("workflows-set-time-response.json", &with_view(page, None));
}

#[test]
fn a_workflow_with_a_set_time_says_when_it_starts_next() {
    let definition = every_day_at(8);
    let mine = definition.id.to_string();
    let page_of = |record: &DeskRecord, next_starts| {
        let beside = RunsBeside {
            next_starts,
            ..overview()
        };
        workflow(
            &seen(&definition, record),
            &definition.title,
            RunsNow::Ready(&beside),
            &builtin_actions(),
            &LocalZone::utc(),
        )
    };
    let at_eight = NextStart::At(after(HOUR_MS));
    let page = page_of(&on(&definition), starts_next(&mine, at_eight, None));
    let shown = &page["workflow"];
    assert_eq!(
        shown["when"],
        json!({"text": "When: every day at 8:00.", "at_a_time": true, "cut": false})
    );
    assert_eq!(shown["next_start"], "Next: Wednesday 10 December at 8:00.");
    is_the_example("workflow-set-time-response.json", &with_view(page, None));

    let next_start = |record: &DeskRecord, next, stopped| {
        let page = page_of(record, starts_next(&mine, next, stopped));
        page["workflow"].get("next_start").cloned()
    };
    let due = NextStart::Due(after(-60_000));
    assert_eq!(
        next_start(&on(&definition), due, None),
        Some(json!("Due at 6:59. Starts in a moment."))
    );
    // Nothing is said of one that is off, or while everything is stopped.
    assert_eq!(next_start(&tried(&definition), at_eight, None), None);
    let stopped = EverythingStopped {
        stop: RunId::from("run-stop-1"),
        by: Who::Me,
        from: Some(ActedFrom::ThisComputer),
    };
    assert_eq!(next_start(&on(&definition), at_eight, Some(stopped)), None);
}

#[test]
fn a_button_can_be_pressed_only_when_the_press_would_be_taken() {
    let definition = finished();
    let fresh = shown(&seen(&definition, &DeskRecord::default()));
    let fresh = &fresh["workflow"];
    // A test run really reads the file. The person says yes to that on the
    // computer, and until then no phone can start one.
    assert_eq!(
        fresh["try"],
        json!({
            "can": false,
            "reason": "This test run will: Read the text of \"a.pdf\" in \
                       \"/home/sam/Invoices\". Say yes to that on your computer first.",
            "to_fix": [],
        })
    );
    assert_eq!(fresh["run"]["can"], true, "no try is needed first");
    assert_eq!(
        fresh["run"]["ask"],
        "The first time it runs, this will: Read the text of \"a.pdf\" in \"Invoices\". Move \
         \"a.pdf\" from \"Invoices\" into \"Paid\". In full: \"/home/sam/Invoices\", \
         \"/home/sam/Paid\"."
    );
    assert_eq!(
        fresh["turn_on"]["can"], false,
        "it runs when Run is pressed"
    );
    let definition = every_day_at(8);

    // Everything that stops it has a kind, a suggestion last.
    let suggested = StoredProposal {
        id: ProposalId(0),
        edits: vec![Edit::SetInput {
            step: StepId::from("tell"),
            input: "text".into(),
            give: text("Not paid yet. Ask again tomorrow"),
        }],
        made_at: AT,
    };
    let suggested = [evaluate_proposal(
        &suggested,
        &definition,
        &builtin_actions(),
        &LocalZone::utc(),
    )
    .unwrap()];
    let with_a_suggestion = |record: &DeskRecord| {
        view(
            &ViewParts {
                proposals: &suggested,
                ..parts(&definition, record)
            },
            &builtin_actions(),
            &LocalZone::utc(),
        )
    };
    let kinds: Vec<WhyNot> = reasons_it_stays_off(&with_a_suggestion(&DeskRecord::default()))
        .into_iter()
        .map(|reason| reason.kind)
        .collect();
    assert_eq!(kinds, [WhyNot::SuggestionWaiting]);
    // The button is there, and cannot be pressed until it is answered.
    let page = shown(&with_a_suggestion(&tried(&definition)));
    let waiting = &page["workflow"];
    assert_eq!(waiting["suggestions"], 1);
    assert_eq!(waiting["turn_on"]["can"], false);
    assert_eq!(
        waiting["turn_on"]["reasons"],
        json!([{
            "kind": "suggestion_waiting",
            "text": "A suggestion from Sovra's helper is waiting for your answer. Press Keep \
                     or Undo on it first.",
        }])
    );
    is_the_example("workflow-suggestion-response.json", &with_view(page, None));

    let mut record = tried(&definition);
    record.note_change(
        crate::workflow_desk::Proposer::Helper,
        &PersonAt::ThisComputer,
    );
    let page = shown(&seen(&definition, &record));
    let ready = &page["workflow"];
    assert_eq!(ready["try"]["can"], true);
    // What it will do is asked before it is turned on, whoever built it.
    let will = "Read the text of \"a.pdf\" in \"Invoices\". Move \"a.pdf\" from \"Invoices\" into \
                \"Paid\". In full: \"/home/sam/Invoices\", \"/home/sam/Paid\".";
    assert_eq!(
        ready["turn_on"],
        json!({
            "can": true,
            "reasons": [],
            "ask": format!("When it starts by itself, this will: {will}"),
        })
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
    // Run now, while it is off: asked in the words of a first run.
    assert_eq!(ready["run"]["can"], true);
    assert_eq!(
        ready["run"]["ask"],
        format!("The first time it runs, this will: {will}")
    );
    is_the_example("workflow-turn-on-response.json", &with_view(page, None));

    let page = shown(&seen(&definition, &on(&definition)));
    is_the_example("workflow-on-response.json", &with_view(page.clone(), None));
    let used = &page["workflow"];
    assert_eq!(used["run"]["can"], true);
    assert_eq!(used["turn_on"]["can"], false);
    assert_eq!(
        used["in_use"]["words"],
        "You said yes to it, from \"Sam's phone\"."
    );
    assert_eq!(
        used["turn_on"]["reasons"],
        json!([{"kind": "already_on", "text": ON_ALREADY}])
    );

    // While Sovra starts, neither can be begun, and both say so.
    let starting = workflow(
        &seen(&definition, &on(&definition)),
        &definition.title,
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
        &definition.title,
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
    let set_time = every_day_at(8).when;
    let mut before = invoices_without_the_question();
    let mut now = finished();
    before.when = set_time;
    now.when = set_time;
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
    // What is shown is what a press runs, once the person has said yes to it.
    assert_eq!(one["run"]["can"], true);
    is_the_example("workflow-changed-response.json", &with_view(page, None));

    // The version in use is lost. Nobody can say what is new, so the person
    // is asked to read all of it, and is not told that nothing is new.
    let lost = of(&[]);
    assert_eq!(lost.widened_since_on, Vec::new());
    let page = shown(&lost);
    let one = &page["workflow"];
    assert_eq!(one["in_use"]["lines"], Json::Null);
    assert!(
        one["in_use"]["not_read"]
            .as_str()
            .is_some_and(|why| why.contains("can no longer be found"))
    );
    let ask = one["turn_on"]["ask"].as_str().unwrap();
    assert!(ask.contains("Move \"a.pdf\""), "all of it is new: {ask}");
    // Turned off, it still says so: turning on is what would use it again.
    record.on = false;
    let off = shown(&seen(&now, &record));
    assert_eq!(off["workflow"]["on"], false);
    assert_eq!(off["workflow"]["changes_not_in_use"], false);
    assert_eq!(
        off["workflow"]["in_use"]["not_read"],
        page["workflow"]["in_use"]["not_read"]
    );
    is_the_example("workflow-not-read-response.json", &with_view(off, None));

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
    // One sentence for a step, with both of its folders in full.
    let more = one["can_now_do_more"].as_array().unwrap();
    assert_eq!(more.len(), 200);
    for (at, words) in more.iter().enumerate() {
        for kind in ["from", "into"] {
            let folder = format!("\"/home/sam/New {kind}/{at}\"");
            assert!(words.as_str().unwrap().contains(&folder), "{words}");
        }
    }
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
    // Nothing is asked about a press that would not be taken.
    assert_eq!(
        (&one["run"]["can"], &one["run"]["ask"]),
        (&json!(false), &Json::Null)
    );
    // Every step says something before one says everything.
    for step in one["steps"].as_array().unwrap() {
        assert_ne!(step["notes"].as_array().unwrap(), &[] as &[Json]);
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
        why: "The workflow had reached its limit on runs for that day.".into(),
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
    let first = workflow_runs(&page, &questions, &LocalZone::utc());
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
    let last = workflow_runs(&last, &[], &LocalZone::utc());
    assert_eq!(last["next"], Json::Null);
    assert_eq!(last["not_started"], json!([]));
    for bad in ["", "run-1", "x/run-1", "1/", "1/a\nb"] {
        assert_eq!(cursor_named(bad), None, "{bad:?}");
    }
    const { assert!(MAX_RUNS_SHOWN >= 20, "a phone's own page fits") };
}

#[test]
fn runs_that_started_by_themselves_say_when_and_why_one_was_late() {
    let by_itself = |run: &str, due_at: Timestamp, late: i64| RunRow {
        started_by: Some(StartedBy::AtATime { due_at, held: None }),
        started_at: Some(Timestamp(due_at.0 + late)),
        ended_at: Some(Timestamp(due_at.0 + late + 4_000)),
        ..run_row_of(run, false)
    };
    // Eight in the morning, today and on the days before.
    let days_ago = |days: i64| after(HOUR_MS - days * 24 * HOUR_MS);
    let long = by_itself("run-15", days_ago(4), 23 * HOUR_MS + HOUR_MS / 2);
    let runs = [
        by_itself("run-18", days_ago(0), 900),
        by_itself("run-17", days_ago(1), 2 * 60_000),
        by_itself("run-16", days_ago(2), 5 * HOUR_MS),
        RunRow {
            ended_at: Some(Timestamp(days_ago(3).0 + HOUR_MS)),
            ..long
        },
    ];
    let not_started = |due_at, why| {
        let one = NotStarted { due_at, why };
        NotRunRow {
            at: due_at,
            why: one.why_words(&LocalZone::utc(), days_ago(0)),
        }
    };
    let since = days_ago(7);
    let not_run = [
        not_started(days_ago(3), WhyNotStarted::StillGoing),
        not_started(days_ago(5), WhyNotStarted::Missed { since, held: None }),
    ];
    let next = runs[3].cursor();
    let page = RunsShown {
        workflow: &id("c"),
        title: "Water the plants",
        runs: &runs,
        next: next.as_ref(),
        older: 14,
        not_run: &not_run,
    };
    let page = workflow_runs(&page, &[], &LocalZone::utc());
    let said: Vec<&str> = page["runs"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|run| run["started"].as_str())
        .collect();
    assert_eq!(
        said,
        [
            "Started by itself at 8:00.",
            "Started by itself at 8:02. It was due at 8:00.",
            "Started by itself at 13:00. It was due at 8:00. Most likely Sovra was closed or the \
             computer was asleep then.",
            "Started by itself at 7:30. It was due on Saturday 6 December at 8:00. Most likely \
             Sovra was closed or the computer was asleep then.",
        ]
    );
    assert_eq!(
        page["not_started"][1]["why"],
        "Most likely Sovra was closed or the computer was asleep, at this time and at every one \
         since Wednesday 3 December at 8:00. Missed times are made up for by one run."
    );
    is_the_example(
        "workflow-runs-set-time-response.json",
        &with_view(page, None),
    );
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
        exchange: None,
        gave: None,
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

fn read_back(
    watch: &RunWatch,
    from: &MadeFrom,
    now: Option<&Definition>,
    asks: &[QuestionRow],
) -> Json {
    workflow_run(
        watch,
        from,
        now.map(Definition::hash),
        asks,
        &builtin_actions(),
        &LocalZone::utc(),
    )
}

/// A run, or a try, that goes exactly as Sovra's own rules say, so what an
/// example shows of it is what a phone is sent of a real one. Made up are only
/// what the files hold and what the person answers.
struct Carried {
    run: RunId,
    definition: Definition,
    entries: Vec<JournalEntry>,
    now: i64,
}

impl Carried {
    /// Started by itself, `late` after it was due.
    fn by_itself(definition: &Definition, run: &str, late: i64) -> Self {
        let run = RunId::from(run);
        let due_at = Timestamp(AT.0 - late);
        let first = start(
            definition,
            &builtin_actions(),
            run.clone(),
            TriggerEventId::at_a_time(due_at),
            BTreeMap::new(),
            StartedBy::AtATime { due_at, held: None },
        );
        Self::begun(definition, run, first.unwrap())
    }

    /// Started from a phone.
    fn out(definition: &Definition, run: &str, trial: bool) -> Self {
        let run = RunId::from(run);
        let first = if trial {
            start_trial(
                definition,
                &builtin_actions(),
                run.clone(),
                "press-1",
                BTreeMap::new(),
                Who::Me,
                ActedFrom::phone("Sam's phone"),
            )
        } else {
            start(
                definition,
                &builtin_actions(),
                run.clone(),
                TriggerEventId::by_hand("press-1"),
                BTreeMap::new(),
                by_a_phone(),
            )
        };
        Self::begun(definition, run, first.unwrap())
    }

    fn begun(definition: &Definition, run: RunId, first: RunEvent) -> Self {
        let mut carried = Self {
            run,
            definition: definition.clone(),
            entries: Vec::new(),
            now: AT.0,
        };
        carried.write(first);
        carried
    }

    fn state(&self) -> RunState {
        fold(&self.entries)
    }

    fn write(&mut self, event: RunEvent) {
        let state = self.state();
        let entry = state.entry(1, Timestamp(self.now), event);
        state.check(&entry).unwrap();
        self.entries.push(entry);
        self.now += 500;
    }

    /// Goes on until it asks somebody something, or is over. `does` says what
    /// came of each step that was really carried out. A question that is open
    /// already runs out of time.
    fn goes_on(&mut self, does: impl Fn(&StepPlanned) -> ActionOutcome) -> Option<QuestionRow> {
        for _ in 0..200 {
            let effects = next(&self.state(), &self.definition, Timestamp(self.now)).unwrap();
            if effects.is_empty() {
                self.now = wake_at(&self.state(), &self.definition).unwrap().0;
            }
            for effect in effects {
                let effect = self.having_looked(effect);
                self.write(effect.event());
                match effect {
                    Effect::RunStep { planned } => self.write(does(&planned).event(&planned)),
                    Effect::OpenWait { wait } => {
                        let open = OpenWait {
                            run: self.run.clone(),
                            workflow: self.definition.id.clone(),
                            wait,
                        };
                        return Some(QuestionRow::of(
                            &open,
                            self.definition.title.clone(),
                            self.state().is_trial(),
                            &builtin_actions(),
                        ));
                    }
                    Effect::Finish { .. } => return None,
                    Effect::GiveUpWaiting { .. }
                    | Effect::SetTimer { .. }
                    | Effect::FireTimer { .. }
                    | Effect::ExpireWait { .. }
                    | Effect::ReachLimit { .. }
                    | Effect::WouldDo { .. } => {}
                }
            }
        }
        panic!("the run goes on for ever")
    }

    /// A question about a step that works on a file is asked once Sovra has
    /// looked at the file. It is there unless the step could not find it.
    fn having_looked(&self, effect: Effect) -> Effect {
        let state = self.state();
        let Effect::OpenWait { wait } = &effect else {
            return effect;
        };
        let Some(covers) = state.to_look_at(wait) else {
            return effect;
        };
        let not_found = state.attempts(&covers.step).last().is_some_and(|tried| {
            matches!(&tried.outcome, Some(AttemptOutcome::Failed { reason }) if reason == NO_SUCH_FILE)
        });
        let file = if not_found {
            FileSeen::NotThere
        } else {
            FileSeen::There {
                mark: "first".into(),
            }
        };
        let files = FilesSeen {
            file: Some(file),
            replaces: None,
        };
        Effect::OpenWait {
            wait: state.with_files(wait.clone(), files).unwrap(),
        }
    }

    fn is_answered(&mut self, asked: &QuestionRow, answer: Answer) {
        self.write(RunEvent::WaitAnswered {
            wait: asked.wait.clone(),
            by: Who::Me,
            from: ActedFrom::phone("Sam's phone"),
            answer,
            content: asked.content,
        });
    }

    fn watch(&self) -> RunWatch {
        let state = self.state();
        let view = run_view(&state, &self.definition, &LocalZone::utc());
        RunWatch {
            run: self.run.clone(),
            status: view.status,
            in_progress: state.is_in_progress(),
            entries: state.position(),
            started_by: state.started_by().cloned(),
            started_at: state.started_at(),
            ended_at: state.ended_at(),
            trial: state.is_trial(),
            trial_result: trial_result(&state, &self.definition),
            trial_notes: trial_notes(&state, &self.definition),
            ..watched(&self.definition, view.steps)
        }
    }
}

const NO_SUCH_FILE: &str = "There is no file called \"a.pdf\" in \"Invoices\".";

/// Reading a file gives `text`. The file to move has gone in the meantime.
fn reads(text: &'static str) -> impl Fn(&StepPlanned) -> ActionOutcome {
    reads_and_moves(
        text,
        ActionOutcome::DidNotHappen {
            reason: NO_SUCH_FILE.into(),
        },
    )
}

/// Reading a file gives `text`, and `moved` is what comes of moving it.
fn reads_and_moves(
    text: &'static str,
    moved: ActionOutcome,
) -> impl Fn(&StepPlanned) -> ActionOutcome {
    move |planned| match planned.action.as_str() {
        "files.read_text" => ActionOutcome::Happened {
            result: Value::record([
                ("text", Value::text(text)),
                ("shortened", Value::YesNo(false)),
            ]),
        },
        "files.move" => moved.clone(),
        other => panic!("{other} was carried out"),
    }
}

/// What Sovra says of a move between two disks that was cut off after the file
/// was in its new folder and before it was taken out of the old one.
const IN_BOTH: &str = "Sovra started this step earlier and did not hear how it ended. \"a.pdf\" is \
                       in both \"Invoices\" and \"Paid\".";

/// A run of [`finished`] whose move was cut off, and what it asks about that.
fn a_run_that_lost_its_answer(run: &str) -> (Carried, QuestionRow) {
    let mut carried = Carried::out(&finished(), run, false);
    let asked = carried.goes_on(reads("paid on 3 May")).unwrap();
    carried.is_answered(&asked, Answer::Yes);
    let trouble = carried
        .goes_on(reads_and_moves(
            "paid on 3 May",
            ActionOutcome::CannotTell {
                reason: IN_BOTH.into(),
            },
        ))
        .unwrap();
    (carried, trouble)
}

/// A run of [`finished`] that needs the person because the move did not work,
/// and what it asks them.
fn a_run_that_went_wrong(run: &str) -> (Carried, QuestionRow) {
    let mut carried = Carried::out(&finished(), run, false);
    let asked = carried.goes_on(reads("paid on 3 May")).unwrap();
    // The question the other examples hold is the one a run really asks.
    let example = a_question("b", run);
    assert_eq!(asked.words, example.words);
    assert_eq!(asked.covers, example.covers);
    assert_eq!(asked.key(), example.key());
    carried.is_answered(&asked, Answer::Yes);
    let trouble = carried.goes_on(reads("paid on 3 May")).unwrap();
    (carried, trouble)
}

#[test]
fn a_run_is_drawn_from_the_version_it_was_made_from() {
    let made_from = finished();
    let mut now = made_from.clone();
    now.steps.pop();
    let (carried, trouble) = a_run_that_went_wrong("run-7c21");
    let watch = carried.watch();
    let asks = [trouble];
    let kept = MadeFrom::Kept(std::sync::Arc::new(made_from.clone()));
    let page = read_back(&watch, &kept, Some(&now), &asks);
    let run = &page["run"];
    let stands: Vec<&str> = run["steps"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|step| step["state"].as_str())
        .collect();
    assert_eq!(
        stands,
        [
            "done",
            "done",
            "done",
            "needs_you",
            "skipped",
            "not_yet",
            "not_yet"
        ]
    );
    assert_eq!(run["words"], "Needs you: a step did not work.");
    assert_eq!(run["same_as_now"], false);
    assert_eq!(run["steps"][3]["words"], "Needs you");
    assert_eq!(run["steps"][3]["why"], NO_SUCH_FILE);
    assert_eq!(run["steps"][3]["number"], "2.2");
    assert_eq!(run["steps"][5]["words"], "Not yet");
    assert_eq!(run["questions"], json!(["run-7c21:move/trouble/1"]));
    assert_eq!(run["trouble"], Json::Null);
    assert_eq!(run["try_result"], Json::Null);
    is_the_example("workflow-run-response.json", &with_view(page.clone(), None));
    assert_eq!(
        read_back(&watch, &kept, Some(&made_from), &asks)["run"]["same_as_now"],
        true
    );

    // A version that is gone leaves no steps, and never today's.
    let words = "Sovra no longer has the version of the workflow this run was made from, so it \
                 cannot show its steps.";
    let gone = MadeFrom::NotKept {
        words: words.into(),
    };
    let page = read_back(&watch, &gone, Some(&now), &asks);
    assert_eq!(page["run"]["steps"], json!([]));
    assert_eq!(page["run"]["trouble"], words);
    let mut damaged = watch;
    damaged.damage = Some("Part of this run's history is missing.".into());
    assert_eq!(
        read_back(&damaged, &gone, None, &asks)["run"]["trouble"],
        "Part of this run's history is missing."
    );
}

/// The step stands at `done`, and says that Sovra has it from the person.
#[test]
fn a_run_whose_step_the_person_said_was_done_says_so() {
    let (mut carried, trouble) = a_run_that_lost_its_answer("run-7c21");
    let kept = MadeFrom::Kept(std::sync::Arc::new(finished()));
    let page = read_back(
        &carried.watch(),
        &kept,
        Some(&finished()),
        std::slice::from_ref(&trouble),
    );
    assert_eq!(page["run"]["steps"][3]["state"], "cannot_tell");
    assert_eq!(page["run"]["steps"][3]["why"], IN_BOTH);

    carried.is_answered(
        &trouble,
        Answer::Decision {
            choice: Choice::CarryOn,
        },
    );
    assert_eq!(carried.goes_on(reads("paid on 3 May")), None);
    let page = read_back(&carried.watch(), &kept, Some(&finished()), &[]);
    let run = &page["run"];
    assert_eq!(run["steps"][3]["state"], "done");
    assert_eq!(run["steps"][3]["words"], "Done");
    assert_eq!(
        run["steps"][3]["why"],
        "You said from \"Sam's phone\" that this was done. Sovra did not see it happen itself."
    );
    assert_eq!(
        run["words"],
        "It finished. You said from \"Sam's phone\" that one of its steps was done. Sovra did not \
         see that happen itself. It said: \"All done\"."
    );
    is_the_example(
        "workflow-run-said-done-response.json",
        &with_view(page, None),
    );
}

#[test]
fn a_run_that_started_late_says_when_it_was_due_and_why() {
    // It is seven now.
    let definition = every_day_at(2);
    let mut carried = Carried::by_itself(&definition, "run-5e02", 5 * HOUR_MS);
    let asked = carried.goes_on(reads("paid on 3 May")).unwrap();
    let kept = MadeFrom::Kept(std::sync::Arc::new(definition.clone()));
    let page = read_back(
        &carried.watch(),
        &kept,
        Some(&definition),
        std::slice::from_ref(&asked),
    );
    assert_eq!(
        page["run"]["started"],
        "Started by itself at 7:00. It was due at 2:00. Most likely Sovra was closed or the \
         computer was asleep then."
    );
    is_the_example("workflow-run-late-response.json", &with_view(page, None));
}

#[test]
fn every_state_of_a_step_has_its_name_and_its_word() {
    let states = [
        (StepState::NotYet, "not_yet"),
        (StepState::NotReached, "not_reached"),
        (StepState::Waiting, "waiting"),
        (StepState::Running, "running"),
        (StepState::Done, "done"),
        (StepState::Failed, "failed"),
        (StepState::NeedsYou, "needs_you"),
        (StepState::PutBack, "put_back"),
        (StepState::CannotTell, "cannot_tell"),
        (StepState::Refused, "refused"),
        (StepState::SaidNo, "said_no"),
        (StepState::NobodyAnswered, "nobody_answered"),
        (StepState::Skipped, "skipped"),
        (StepState::WouldDo, "would_do"),
    ];
    // One step for each, so a phone can be shown every one of them.
    let mut definition = Definition::draft(id("b"), "Every state");
    definition.steps = states
        .iter()
        .map(|(_, name)| act(name, "chat.say", &[("text", text(name))]))
        .collect();
    // What the core says of a question that was not answered with a yes.
    let ended = |answer: Option<Answer>, state: StepState| {
        let mut carried = Carried::out(&finished(), "run-1", false);
        let asked = carried.goes_on(reads("paid on 3 May")).unwrap();
        if let Some(answer) = answer {
            carried.is_answered(&asked, answer);
        }
        assert_eq!(carried.goes_on(reads("paid on 3 May")), None);
        let ask = carried.watch().steps.swap_remove(2);
        assert_eq!(ask.state, state);
        ask.why
    };
    let steps = states.iter().map(|(state, name)| StepView {
        why: match state {
            StepState::Failed | StepState::NeedsYou | StepState::Waiting => {
                Some(NO_SUCH_FILE.into())
            }
            StepState::CannotTell => {
                Some("No answer came back in the time this step was given.".into())
            }
            StepState::Refused => {
                Some("This version of Sovra has nothing that can carry out this step.".into())
            }
            StepState::SaidNo => ended(Some(Answer::No), *state),
            StepState::NobodyAnswered => ended(None, *state),
            StepState::NotYet
            | StepState::NotReached
            | StepState::Running
            | StepState::Done
            | StepState::PutBack
            | StepState::Skipped
            | StepState::WouldDo => None,
        },
        ..stands(name, *state)
    });
    let watch = watched(&definition, steps.collect());
    let from = MadeFrom::Kept(std::sync::Arc::new(definition.clone()));
    let page = read_back(&watch, &from, Some(&definition), &[]);
    for (at, (state, name)) in states.iter().enumerate() {
        let line = &page["run"]["steps"][at];
        assert_eq!(line["state"], *name);
        assert_eq!(line["words"], state.words());
    }
    let why = |at: usize| &page["run"]["steps"][at]["why"];
    assert_eq!(*why(10), "You said no from \"Sam's phone\".");
    assert_eq!(
        *why(11),
        "Nobody answered in time, and no answer counts as a no."
    );
    is_the_example("workflow-run-states-response.json", &with_view(page, None));
}

/// Reads which file is next, and files it when it had no folder for it yet.
/// Whether the folder was there already is something a try cannot know.
fn next_invoice() -> Definition {
    let mut definition = Definition::draft(id("art-1765350000000-5"), "File the next invoice");
    definition.steps = vec![
        act(
            "read",
            "files.read_text",
            &[
                ("folder", text("/home/sam/Invoices")),
                ("file", text("next.txt")),
            ],
        ),
        act(
            "folder",
            "files.make_folder",
            &[("folder", text("/home/sam")), ("name", text("Paid"))],
        ),
        Step::If(IfStep {
            id: StepId::from("new"),
            left: Reference::new("folder", ["made"]),
            test: Comparison::Equals {
                value: Input::Value(Value::YesNo(true)),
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
                "look",
                "files.read_text",
                &[
                    ("folder", text("/home/sam/Invoices")),
                    ("file", Input::From(Reference::new("read", ["text"]))),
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

#[test]
fn a_try_says_what_each_step_would_do_and_what_it_did_not_check() {
    // The file holds more than a name, so one way through would not work.
    let mut carried = Carried::out(&next_invoice(), "run-5", true);
    assert_eq!(carried.goes_on(reads("Old/a.pdf")), None);
    let from = MadeFrom::Kept(std::sync::Arc::new(carried.definition.clone()));
    let page = read_back(&carried.watch(), &from, Some(&carried.definition), &[]);
    let run = &page["run"];
    assert_eq!(run["simulated"], true);
    assert_eq!(run["questions"], json!([]));
    assert_eq!(
        run["words"],
        "Finished. Nothing was changed. A real run would stop at 1 step."
    );
    assert_eq!(run["steps"][0]["state"], "done", "it only reads");
    let kinds: Vec<&str> = run["steps"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|step| step["would"]["kind"].as_str())
        .collect();
    assert_eq!(
        kinds,
        [
            "do",
            "either_way",
            "ask",
            "do",
            "would_stop_here",
            "wait",
            "stop"
        ]
    );
    let step = &run["steps"][4];
    assert_eq!(step["state"], "would_do");
    assert_eq!(step["would"]["given"][2]["value"], "\"/home/sam/Paid\"");
    assert_eq!(step["would"]["marks"][0]["mark"], "asks_you_first");
    let result = &run["try_result"];
    assert_eq!(result["worked"], false);
    assert_eq!(result["kind"], "did_not_work");
    assert_eq!(result["words"], Json::Null);
    assert_eq!(
        result["problems"],
        json!([
            "A real run would stop at step 3.3, if the answer to step 3 is no. Step 3.3 could not \
             use its \"File\": a file name may not be empty or name a folder."
        ])
    );
    assert!(
        result["not_checked"]
            .as_array()
            .is_some_and(|notes| !notes.is_empty())
    );
    is_the_example("workflow-try-response.json", &with_view(page, None));
}

/// One that worked: there is nothing wrong to list, and what was not checked
/// is said all the same.
#[test]
fn a_try_that_worked_still_says_what_it_did_not_check() {
    let mut carried = Carried::out(&finished(), "run-6", true);
    let asked = carried.goes_on(reads("paid on 3 May")).unwrap();
    assert!(asked.trial, "the question is asked, for the try only");
    carried.is_answered(&asked, Answer::Yes);
    assert_eq!(carried.goes_on(reads("paid on 3 May")), None);
    let from = MadeFrom::Kept(std::sync::Arc::new(carried.definition.clone()));
    let page = read_back(&carried.watch(), &from, Some(&carried.definition), &[]);
    let run = &page["run"];
    assert_eq!(
        run["words"],
        "Finished. Nothing was changed. It would say: \"All done\"."
    );
    assert_eq!(run["steps"][4]["state"], "skipped");
    assert_eq!(run["try_result"]["worked"], true);
    assert_eq!(run["try_result"]["kind"], "worked");
    assert_eq!(run["try_result"]["problems"], json!([]));
    assert!(
        run["try_result"]["not_checked"]
            .as_array()
            .is_some_and(|notes| !notes.is_empty())
    );
    is_the_example("workflow-try-worked-response.json", &with_view(page, None));
}

/// A try of [`finished`] that a person ended at its question.
fn a_try_that_ended_early(run: &str, end: impl Fn(&mut Carried, &QuestionRow)) -> Carried {
    let mut carried = Carried::out(&finished(), run, true);
    let asked = carried.goes_on(reads("paid on 3 May")).unwrap();
    end(&mut carried, &asked);
    assert_eq!(carried.goes_on(reads("paid on 3 May")), None);
    carried
}

/// Nothing is wrong with a workflow whose try nobody answered, said no in or
/// stopped. Each is a kind of its own, with one sentence that says why.
#[test]
fn a_try_that_ended_early_is_no_failure_and_says_why_once() {
    let from = ActedFrom::phone("Sam's phone");
    let nobody = a_try_that_ended_early("run-7", |try_, asked| {
        // **Go on without an answer**, pressed on the phone.
        let cut = try_.state().cut_short(&asked.wait).unwrap();
        try_.write(cut);
    });
    let said_no = a_try_that_ended_early("run-8", |try_, asked| {
        try_.is_answered(asked, Answer::No);
    });
    let stopped = a_try_that_ended_early("run-9", |try_, _| {
        try_.write(RunEvent::Stopped {
            by: Who::Me,
            from: from.clone(),
        });
    });
    let ends = [
        (
            nobody,
            "nobody_answered",
            "The test run ended early, because nobody answered \"Is this invoice paid?\". Start it \
             again and answer, to see the rest.",
            "Ended early. Nothing was changed.",
            "nobody_answered",
            "workflow-try-nobody-answered-response.json",
        ),
        (
            said_no,
            "said_no",
            "The test run ended early, because you said no to \"Is this invoice paid?\", from \
             \"Sam's phone\". Start it again and answer yes, to see the rest.",
            "Ended early. Nothing was changed.",
            "said_no",
            "workflow-try-said-no-response.json",
        ),
        (
            stopped,
            "stopped",
            "The test run ended early, because you stopped it, from \"Sam's phone\". Start it \
             again, to see the rest.",
            "Stopped. Nothing was changed.",
            "not_reached",
            "workflow-try-stopped-response.json",
        ),
    ];
    for (carried, kind, words, status, stands, example) in ends {
        let from = MadeFrom::Kept(std::sync::Arc::new(carried.definition.clone()));
        let page = read_back(&carried.watch(), &from, Some(&carried.definition), &[]);
        let run = &page["run"];
        let result = &run["try_result"];
        assert_eq!(result["worked"], false);
        assert_eq!(result["kind"], kind);
        assert_eq!(result["words"], words);
        assert_eq!(result["problems"], json!([]));
        assert_eq!(run["words"], status);
        assert_eq!(run["steps"][2]["state"], stands);
        is_the_example(example, &with_view(page, None));
    }
}

/// A yes in a real run does what the question covers. A phone is never told to
/// give one after a no, or that there is anything to try again.
#[test]
fn a_real_run_that_ended_by_a_no_never_tells_a_phone_to_answer_yes() {
    let mut carried = Carried::out(&finished(), "run-8", false);
    let asked = carried.goes_on(reads("paid on 3 May")).unwrap();
    carried.is_answered(&asked, Answer::No);
    assert_eq!(carried.goes_on(reads("paid on 3 May")), None);
    let from = MadeFrom::Kept(std::sync::Arc::new(carried.definition.clone()));
    let page = read_back(&carried.watch(), &from, Some(&carried.definition), &[]);
    assert_eq!(page["run"]["try_result"], Json::Null);
    assert_eq!(page["run"]["steps"][2]["state"], "said_no");
    let page = page.to_string();
    for told in [
        "answer yes",
        "The test run",
        "Start it again",
        "ended early",
    ] {
        assert!(!page.contains(told), "{told}: {page}");
    }
}

/// The workflow then says the same, and it stands in the way of nothing.
#[test]
fn a_workflow_whose_try_ended_early_says_so_and_can_be_run() {
    let definition = finished();
    let carried = a_try_that_ended_early("run-8", |try_, asked| {
        try_.is_answered(asked, Answer::No);
    });
    let state = carried.state();
    let result = trial_result(&state, &definition).unwrap();
    let mut record = DeskRecord::default();
    record.note_try(Tried::of(&result, state.ended_at().unwrap()));
    let view = seen(&definition, &record);
    let page = shown(&view);
    let workflow = &page["workflow"];
    assert_eq!(workflow["tried"]["kind"], "said_no");
    assert_eq!(workflow["tried"]["problem"], Json::Null);
    assert_eq!(workflow["run"]["can"], true);
    is_the_example("workflow-tried-early-response.json", &with_view(page, None));
}

/// The phone apps are built on these files, so each is made again by a test and
/// compared with what is there. One written by hand would belong to no test.
#[test]
fn every_example_about_workflows_is_made_by_a_test() {
    let folder =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/remote_control/fixtures");
    let tests = [
        include_str!("workflow_pages_tests.rs"),
        include_str!("workflows_tests.rs"),
    ];
    let mut seen = 0;
    for file in std::fs::read_dir(folder).unwrap() {
        let file = file.unwrap().file_name().into_string().unwrap();
        if !file.starts_with("workflow") {
            continue;
        }
        seen += 1;
        // The requests are made in two loops, each from its own short name.
        let named = file.strip_suffix("-request.json").map_or_else(
            || file.clone(),
            |name| name.trim_start_matches("workflow-act-").to_owned(),
        );
        assert!(
            tests
                .iter()
                .any(|test| test.contains(&format!("\"{named}\""))),
            "no test makes {file}"
        );
    }
    assert!(seen > 30, "{seen}");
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

/// One of every kind: about a step that went wrong, a yes or no, a choice, a form, one for
/// somebody else, and one that is too long for a list.
fn every_kind_of_question() -> [QuestionRow; 6] {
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
    let (_, mut trouble) = a_run_that_went_wrong("run-4");
    trouble.workflow = id("b");
    let mut for_sam = a_question("b", "run-5");
    for_sam.who = vec![Who::Person { name: "Sam".into() }];
    let in_a_chat = QuestionRow {
        chat: Some("chat-1".into()),
        ..a_question("b", "run-1")
    };
    [trouble, in_a_chat, choice, form, for_sam, long_question()]
}

#[test]
fn every_kind_of_question_is_sent_with_what_an_answer_needs() {
    let rows = every_kind_of_question();
    let key = rows[1].key();
    let page = workflow_questions(&rows, 3);
    // Which chat a question stands in is said beside the questions: a phone
    // that finds a field it does not know in a question leaves it alone.
    assert_eq!(page["chats"], json!({ key.as_str(): "chat-1" }));
    let one = workflow_question(&rows, &key);
    assert_eq!(one["chat"], "chat-1");
    for question in page["questions"].as_array().unwrap() {
        assert!(!question.to_string().contains("chat-1"), "{question}");
    }
    assert!(!one["question"].to_string().contains("chat-1"));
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
    assert!(
        of(5)["trouble"]
            .as_str()
            .is_some_and(|why| why.contains(NO_SUCH_FILE))
    );
    assert_eq!(of(5)["then"], Json::Null);
    assert_eq!(of(5)["answer"]["choices"][0]["choice"], "try_again");
    assert_eq!(page["more"], 3);
    is_the_example("workflow-questions-response.json", &with_view(page, None));
}

/// Both apps show `then` above the answers whoever may answer, and `who_may_answer` only
/// to somebody who may not. So where the answer goes stands in `then`.
#[test]
fn who_may_answer_on_a_phone_is_told_there_where_the_answer_goes() {
    let goes_to = "Your answer goes to Notion.";
    let mut told = 0;
    for mut row in every_kind_of_question() {
        row.answer_goes_to = Some(goes_to.into());
        let shown = workflow_question(std::slice::from_ref(&row), &row.key());
        let shown = &shown["question"];
        // A step that went wrong is no question whose answer goes anywhere.
        if shown["then"].is_null() {
            assert!(matches!(row.kind, QuestionKind::Decision { .. }));
            continue;
        }
        let nobody = row.if_nobody_words().unwrap();
        assert_eq!(shown["then"]["words"], format!("{goes_to} {nobody}"));
        assert_eq!(shown["who_may_answer"], row.who_words());
        // The list has it too, also of a question that is only there to be read.
        let listed = workflow_questions(std::slice::from_ref(&row), 0);
        assert_eq!(listed["questions"][0]["then"], shown["then"]);
        told += usize::from(shown["you_may_answer"] == true);
    }
    assert!(told > 2);
}

/// Nobody knows whether the step was done. The person can look, and is told
/// so, with why nobody knows and what the answer is when it was.
#[test]
fn a_question_nobody_knows_the_answer_to_says_why_and_to_look_first() {
    let (_, asked) = a_run_that_lost_its_answer("run-7c21");
    let page = workflow_question(std::slice::from_ref(&asked), &asked.key());
    let question = &page["question"];
    assert_eq!(
        question["trouble"],
        format!(
            "Sovra cannot tell whether this happened. {IN_BOTH} Trying again may do it twice. If \
             you can, check whether it was done before you answer. If it was, choose \u{201c}It \
             did happen: carry on\u{201d}."
        )
    );
    assert_eq!(
        question["answer"],
        json!({"kind": "decision", "choices": [
            {"choice": "try_again", "label": "Try again. If it did happen, it may happen twice"},
            {"choice": "carry_on", "label": "It did happen: carry on"},
            {"choice": "leave_it", "label": "Leave it"},
        ]})
    );
    is_the_example(
        "workflow-question-nobody-knows-response.json",
        &with_view(page.clone(), None),
    );
    // In the list it is the same, and whole.
    let listed = workflow_questions(std::slice::from_ref(&asked), 0);
    assert_eq!(listed["questions"][0], *question);

    // Known not to have been done: there is nothing to look for.
    let (_, asked) = a_run_that_went_wrong("run-7c21");
    let page = workflow_question(std::slice::from_ref(&asked), &asked.key());
    assert_eq!(
        page["question"]["trouble"],
        format!("This step did not work. {NO_SUCH_FILE} Trying again does exactly this once more.")
    );
    // The workflow's own question gets no advice from Sovra.
    let asked = a_question("b", "run-7c21");
    let page = workflow_question(std::slice::from_ref(&asked), &asked.key());
    assert_eq!(page["question"]["asks"], json!({"quoted": asked.words}));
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
        "This workflow is not ready for a test run. Fix what is listed here first.",
        &["Step 2.3 still has a blank: \"What should it say?\" Fill it in first.".to_owned()],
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
    let made = |reply| PlanStanding::Built {
        workflow: id("b"),
        reply,
    };
    let mut thread = ChatThread::new("chat-1", AT);
    thread.messages = vec![ChatMessage::user("m1", "File my invoices", "10:00")];
    for (name, saved) in [
        ("plan-waiting", PlanStanding::Waiting),
        ("plan-approved", PlanStanding::Waiting),
        ("plan-built", made(BuildReply::Ended)),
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

    // A phone that knows nothing of plans reads them written out, with where
    // each stands now. The saved chat still says that two of them wait.
    let text = |at: usize| page["messages"][at]["text"].as_str().unwrap();
    let press = "Press Build it on this plan in Sovra on your computer.";
    assert!((1..7).all(|at| text(at).contains(press) == (at == 1)));
    assert!(text(2).ends_with("You pressed Build it. Sovra's helper is building it."));
    assert!(text(6).ends_with("Sovra no longer keeps this plan. Ask for it again."));
    // Every other field is as it was.
    assert!(page["messages"][0].get("workflow_plans").is_none());
    let (mut older, mut before) = (page.clone(), before);
    for at in [2, 6] {
        older["messages"][at]["text"] = Json::Null;
        before["messages"][at]["text"] = Json::Null;
    }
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

/// The phone goes on reading while the helper writes, and is offered the
/// workflow once that is over, however it ended. No kind and no field is new.
#[test]
fn a_plan_on_a_phone_is_built_only_when_the_reply_has_ended() {
    let lines: Vec<String> = ["Read it", "Ask you", "File it"].map(str::to_owned).into();
    let made = |reply| PlanStanding::Built {
        workflow: id("b"),
        reply,
    };
    let read = |saved: PlanStanding, known: Option<PlanStanding>| {
        let mut reply = ChatMessage::user("m1", "", "10:01");
        reply.role = MessageRole::Assistant;
        reply.widgets = vec![AgUiWidget::WorkflowPlan(PlanCard {
            standing: saved,
            ..PlanCard::new(PlanId::new("plan-1"), Plan::checked(&lines, &[]).unwrap())
        })];
        let mut thread = ChatThread::new("chat-1", AT);
        thread.messages = vec![reply];
        let mut page = super::super::data::messages(&thread, None, None, &[]);
        add_plans(&mut page, &thread, |_| known.clone());
        let row = &page["messages"][0];
        let plan = &row["workflow_plans"]["plans"][0];
        // Written out for a phone that draws no cards, it says the same.
        let words = plan["standing"]["words"].as_str().unwrap().to_owned();
        assert!(row["text"].as_str().unwrap().ends_with(&words), "{row}");
        assert_eq!(plan["can_answer"], false);
        (
            plan["standing"]["kind"].clone(),
            plan["workflow"].clone(),
            words,
        )
    };
    let (kind, workflow, words) = read(made(BuildReply::Going), Some(made(BuildReply::Going)));
    assert_eq!((kind, workflow), (json!("approved"), Json::Null));
    assert_eq!(
        words,
        "You pressed Build it. Sovra's helper is building it."
    );

    let (kind, workflow, words) = read(made(BuildReply::Ended), Some(made(BuildReply::Ended)));
    assert_eq!((kind, workflow), (json!("built"), json!("b")));
    assert!(words.contains("Sovra does not check whether it matches the plan"));

    // It broke off, and Sovra was closed while it was being built.
    for (saved, known) in [
        (made(BuildReply::BrokeOff), Some(made(BuildReply::BrokeOff))),
        (made(BuildReply::Going), None),
    ] {
        let (kind, workflow, words) = read(saved, known);
        assert_eq!((kind, workflow), (json!("built"), json!("b")));
        assert!(words.contains("stopped before the workflow was finished"));
    }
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
