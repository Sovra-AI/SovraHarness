use std::collections::BTreeSet;
use std::time::{Duration, Instant};

use super::*;
use crate::time_zone::LocalZone;
use crate::workflows::builtin_actions;
use crate::workflows::definition::Template;
use crate::workflows::definition::{
    Budgets, Comparison, IfStep, Number, Reference, StopStep, Value, WaitFor, WaitStep,
};
use crate::workflows::start_time::StartTime;
use crate::workflows::testing::{
    self, approval, asked_first, catalogue, invoices, morning, morning_with_a_yes, one_step,
};

// ---------------------------------------------------------------------------
// Building workflows and edits
// ---------------------------------------------------------------------------

fn id(name: &str) -> StepId {
    StepId::from(name)
}

fn named(mut step: Step, name: &str) -> Step {
    match &mut step {
        Step::Do(step) => step.id = id(name),
        Step::AskMeFirst(step) => step.id = id(name),
        Step::If(step) => step.id = id(name),
        Step::Wait(step) => step.id = id(name),
        Step::Stop(step) => step.id = id(name),
    }
    step
}

/// A **Do** step called `name` built on `action`.
fn act(name: &str, action: &str) -> Step {
    named(testing::only_step(action), name)
}

fn wait(name: &str) -> Step {
    Step::Wait(WaitStep {
        id: id(name),
        wait: WaitFor::Duration { ms: 60_000 },
    })
}

fn stop(name: &str) -> Step {
    Step::Stop(StopStep {
        id: id(name),
        message: Template::plain("Done"),
    })
}

/// An **If** that goes by something no other one goes by.
fn branch(name: &str, then: Vec<Step>, otherwise: Vec<Step>) -> Step {
    Step::If(IfStep {
        id: id(name),
        left: Reference::new("nowhere", [name]),
        test: Comparison::IsEmpty,
        then,
        otherwise,
    })
}

fn workflow(steps: Vec<Step>) -> Definition {
    Definition {
        steps,
        ..Definition::draft(WorkflowId::from("made"), "Made for a test")
    }
}

fn top(index: usize) -> Slot {
    Slot::new(SequenceRef::Top, index)
}

fn under(of: &str, index: usize) -> Slot {
    Slot::new(SequenceRef::Then { of: id(of) }, index)
}

fn otherwise(of: &str, index: usize) -> Slot {
    Slot::new(SequenceRef::Otherwise { of: id(of) }, index)
}

fn add(at: Slot, step: Step) -> Edit {
    Edit::AddStep { at, step }
}

fn remove(name: &str) -> Edit {
    Edit::RemoveStep { step: id(name) }
}

fn move_to(name: &str, to: Slot) -> Edit {
    Edit::MoveStep { step: id(name), to }
}

fn replace(with: Step) -> Edit {
    Edit::ReplaceStep {
        step: with.id().clone(),
        with,
    }
}

fn give(step: &str, input: &str, give: Input) -> Edit {
    Edit::SetInput {
        step: id(step),
        input: input.to_owned(),
        give,
    }
}

fn text(words: &str) -> Input {
    Input::Value(Value::text(words))
}

fn rename(title: &str) -> Edit {
    Edit::Rename {
        title: Some(title.to_owned()),
        description: None,
    }
}

/// The question called `name`, changed by `change`.
fn question(name: &str, change: impl FnOnce(&mut AskStep)) -> Step {
    let Step::AskMeFirst(mut ask) = approval(name) else {
        panic!("an approval is a question");
    };
    change(&mut ask);
    Step::AskMeFirst(ask)
}

fn sam() -> Who {
    Who::Person {
        name: "Sam".to_owned(),
    }
}

/// A label and a note on every step.
fn decorated(mut definition: Definition) -> Definition {
    let names: Vec<StepId> = definition
        .outline()
        .iter()
        .map(|row| row.step.id().clone())
        .collect();
    for (index, name) in names.into_iter().enumerate() {
        definition
            .editor
            .labels
            .insert(name.clone(), format!("Label {index}"));
        definition
            .editor
            .notes
            .insert(name, format!("Note {index}"));
    }
    definition
}

fn names(definition: &Definition) -> Vec<String> {
    definition
        .outline()
        .iter()
        .map(|row| format!("{} {}", row.number, row.step.id()))
        .collect()
}

// ---------------------------------------------------------------------------
// Applying, and what every test checks on the way
// ---------------------------------------------------------------------------

/// The words a person must never be shown.
fn assert_plain(words: &str) {
    let lowered = words.to_lowercase();
    for banned in ["node", "saga", "payload"] {
        assert!(!lowered.contains(banned), "\"{banned}\" in: {words}");
    }
    let dag = lowered
        .split(|letter: char| !letter.is_alphanumeric())
        .any(|word| word == "dag");
    assert!(!dag, "\"DAG\" in: {words}");
    assert_ne!(words.trim(), "");
}

fn applied(definition: &Definition, edit: &Edit) -> Applied {
    apply_edit(definition, edit, &catalogue())
        .unwrap_or_else(|why| panic!("{edit:?} was refused: {why}"))
}

fn refused(definition: &Definition, edits: &[Edit]) -> Refusal {
    match apply_edits(definition, edits, &catalogue()) {
        Ok(_) => panic!("{edits:?} should have been refused"),
        Err(refusal) => {
            assert_plain(&refusal.to_string());
            refusal
        }
    }
}

/// Makes the edits, takes them back, and makes them again, and checks that
/// each way lands exactly where it should.
fn there_and_back(definition: &Definition, edits: &[Edit]) -> Applied {
    let catalogue = catalogue();
    let made = apply_edits(definition, edits, &catalogue)
        .unwrap_or_else(|why| panic!("{edits:?} was refused: {why}"));
    assert_eq!(made.reverse.applies_to(), made.definition.hash());
    assert_eq!(made.report, check(&made.definition, &catalogue));
    assert_eq!(
        made.widens,
        widenings(definition, &made.definition, &catalogue)
    );
    for widening in &made.widens {
        assert_plain(&widening.words);
    }

    let back = apply_reverse(&made.definition, &made.reverse, &catalogue)
        .unwrap_or_else(|why| panic!("the way back from {edits:?} was refused: {why}"));
    // Equal in every field, the editor's included, and saved the same way.
    assert_eq!(&back.definition, definition, "after {edits:?}");
    assert_eq!(back.definition.editor, definition.editor);
    assert_eq!(back.definition.hash(), definition.hash());
    assert_eq!(
        serde_json::to_string(&back.definition).unwrap(),
        serde_json::to_string(definition).unwrap()
    );

    // And the way back has a way back of its own: forward again.
    let again = apply_reverse(&back.definition, &back.reverse, &catalogue)
        .unwrap_or_else(|why| panic!("making {edits:?} again was refused: {why}"));
    assert_eq!(again.definition, made.definition);
    made
}

/// The name each kind of edit is saved under. Exhaustive, so a new kind
/// cannot be added without the tests below being told.
fn kind_of(edit: &Edit) -> &'static str {
    match edit {
        Edit::AddStep { .. } => "add_step",
        Edit::RemoveStep { .. } => "remove_step",
        Edit::MoveStep { .. } => "move_step",
        Edit::ReplaceStep { .. } => "replace_step",
        Edit::SetInput { .. } => "set_input",
        Edit::ClearInput { .. } => "clear_input",
        Edit::SetWhen { .. } => "set_when",
        Edit::SetLimits { .. } => "set_limits",
        Edit::Rename { .. } => "rename",
        Edit::SetLabel { .. } => "set_label",
        Edit::ClearLabel { .. } => "clear_label",
        Edit::SetNote { .. } => "set_note",
        Edit::ClearNote { .. } => "clear_note",
        Edit::SetEditor { .. } => "set_editor",
    }
}

const EVERY_KIND: [&str; 14] = [
    "add_step",
    "remove_step",
    "move_step",
    "replace_step",
    "set_input",
    "clear_input",
    "set_when",
    "set_limits",
    "rename",
    "set_label",
    "clear_label",
    "set_note",
    "clear_note",
    "set_editor",
];

fn assert_every_kind(edits: &[Edit]) {
    let seen: BTreeSet<&str> = edits.iter().map(kind_of).collect();
    assert_eq!(seen, EVERY_KIND.into_iter().collect::<BTreeSet<_>>());
}

/// Edits of every kind that the invoice workflow accepts.
fn edits_for_invoices() -> Vec<Edit> {
    vec![
        add(top(0), act("hello", "notify.show")),
        add(under("large", 1), wait("pause")),
        add(
            otherwise("large", 0),
            branch("inner", vec![wait("deep")], vec![]),
        ),
        add(top(3), stop("end")),
        remove("read"),
        remove("large"),
        remove("approve"),
        remove("tell"),
        remove("file"),
        move_to("file", top(0)),
        move_to("read", top(3)),
        move_to("tell", under("large", 0)),
        move_to("tell", top(1)),
        move_to("approve", otherwise("large", 1)),
        move_to("large", top(3)),
        move_to("read", otherwise("large", 0)),
        // A gap beside the step itself: nothing moves.
        move_to("large", top(1)),
        move_to("large", top(2)),
        replace(act("tell", "weather.today")),
        replace(wait("large")),
        replace(branch("file", vec![wait("new-one")], vec![stop("new-two")])),
        give("file", "label", text("Archive")),
        give(
            "file",
            "label",
            Input::Blank {
                ask: "Which label?".to_owned(),
            },
        ),
        give("tell", "extra", text("A new input")),
        Edit::ClearInput {
            step: id("file"),
            input: "subject".to_owned(),
        },
        Edit::ClearInput {
            step: id("file"),
            input: "never-there".to_owned(),
        },
        Edit::SetWhen { when: When::ByHand },
        Edit::SetWhen {
            when: When::AtATime {
                cadence: StartTime::EveryHours { hours: 2 },
            },
        },
        Edit::SetLimits {
            limits: Limits {
                max_steps: 7,
                overlap: Overlap::Queue,
                ..Limits::starter()
            },
        },
        rename("Invoices, checked"),
        Edit::Rename {
            title: None,
            description: Some(String::new()),
        },
        Edit::Rename {
            title: Some("Both".to_owned()),
            description: Some("At once".to_owned()),
        },
        Edit::Rename {
            title: None,
            description: None,
        },
        Edit::SetLabel {
            step: id("read"),
            label: "Read the post".to_owned(),
        },
        Edit::ClearLabel { step: id("large") },
        Edit::SetNote {
            step: id("file"),
            note: "Ask Sam about this".to_owned(),
        },
        Edit::ClearNote { step: id("read") },
        Edit::SetEditor {
            editor: EditorOnly {
                labels: BTreeMap::new(),
                notes: BTreeMap::from([(id("no-such-step"), "Left behind".to_owned())]),
            },
        },
    ]
}

// ---------------------------------------------------------------------------
// The saved form
// ---------------------------------------------------------------------------

#[test]
fn the_saved_form_of_every_kind_of_edit_is_pinned() {
    let cases: Vec<(Edit, &str)> = vec![
        (
            add(top(0), wait("pause")),
            r#"{"add_step":{"at":{"sequence":"top","index":0},"step":{"wait":{"id":"pause","wait":{"duration":{"ms":60000}}}}}}"#,
        ),
        (remove("tell"), r#"{"remove_step":{"step":"tell"}}"#),
        (
            move_to("file", under("large", 1)),
            r#"{"move_step":{"step":"file","to":{"sequence":{"then":{"of":"large"}},"index":1}}}"#,
        ),
        (
            move_to("file", otherwise("large", 0)),
            r#"{"move_step":{"step":"file","to":{"sequence":{"otherwise":{"of":"large"}},"index":0}}}"#,
        ),
        (
            replace(stop("pause")),
            r#"{"replace_step":{"step":"pause","with":{"stop":{"id":"pause","message":[{"text":"Done"}]}}}}"#,
        ),
        (
            give("file", "label", text("Paid")),
            r#"{"set_input":{"step":"file","input":"label","give":{"value":{"text":"Paid"}}}}"#,
        ),
        (
            give(
                "file",
                "label",
                Input::Blank {
                    ask: "Which label?".to_owned(),
                },
            ),
            r#"{"set_input":{"step":"file","input":"label","give":{"blank":{"ask":"Which label?"}}}}"#,
        ),
        (
            give(
                "file",
                "subject",
                Input::From(Reference::new("read", ["subject"])),
            ),
            r#"{"set_input":{"step":"file","input":"subject","give":{"from":{"step":"read","field":["subject"]}}}}"#,
        ),
        (
            Edit::ClearInput {
                step: id("file"),
                input: "label".to_owned(),
            },
            r#"{"clear_input":{"step":"file","input":"label"}}"#,
        ),
        (
            Edit::SetWhen { when: When::ByHand },
            r#"{"set_when":{"when":"by_hand"}}"#,
        ),
        (
            Edit::SetWhen {
                when: When::AtATime {
                    cadence: StartTime::Weekdays { hour: 9, minute: 0 },
                },
            },
            r#"{"set_when":{"when":{"at_a_time":{"cadence":{"weekdays":{"hour":9,"minute":0}}}}}}"#,
        ),
        (
            Edit::SetLimits {
                limits: Limits::starter(),
            },
            r#"{"set_limits":{"limits":{"max_steps":20,"step_time_ms":60000,"run_time_ms":86400000,"tries_per_step":3,"overlap":"skip","queue_at_most":5,"runs_per_day":50,"budgets":{"calls_per_action":10,"sends_per_run":3}}}}"#,
        ),
        (
            rename("Morning news"),
            r#"{"rename":{"title":"Morning news"}}"#,
        ),
        (
            Edit::Rename {
                title: Some("Morning news".to_owned()),
                description: Some("What happened overnight.".to_owned()),
            },
            r#"{"rename":{"title":"Morning news","description":"What happened overnight."}}"#,
        ),
        (
            Edit::SetLabel {
                step: id("read"),
                label: "Read the post".to_owned(),
            },
            r#"{"set_label":{"step":"read","label":"Read the post"}}"#,
        ),
        (
            Edit::ClearLabel { step: id("read") },
            r#"{"clear_label":{"step":"read"}}"#,
        ),
        (
            Edit::SetNote {
                step: id("read"),
                note: "Ask Sam".to_owned(),
            },
            r#"{"set_note":{"step":"read","note":"Ask Sam"}}"#,
        ),
        (
            Edit::ClearNote { step: id("read") },
            r#"{"clear_note":{"step":"read"}}"#,
        ),
        (
            Edit::SetEditor {
                editor: EditorOnly {
                    labels: BTreeMap::from([(id("read"), "Read".to_owned())]),
                    notes: BTreeMap::new(),
                },
            },
            r#"{"set_editor":{"editor":{"labels":{"read":"Read"}}}}"#,
        ),
    ];
    let edits: Vec<Edit> = cases.iter().map(|(edit, _)| edit.clone()).collect();
    assert_every_kind(&edits);
    for (edit, saved) in cases {
        assert_eq!(serde_json::to_string(&edit).unwrap(), saved);
        assert_eq!(serde_json::from_str::<Edit>(saved).unwrap(), edit);
        assert!(saved.contains(kind_of(&edit)));
    }
    // A list of edits is a plain list.
    let list = vec![remove("tell"), rename("Morning news")];
    assert_eq!(
        serde_json::to_string(&list).unwrap(),
        r#"[{"remove_step":{"step":"tell"}},{"rename":{"title":"Morning news"}}]"#
    );
}

#[test]
fn an_edit_that_is_not_understood_in_full_is_not_read() {
    let bad = [
        // A part this Sovra does not know.
        r#"{"remove_step":{"step":"tell","force":true}}"#,
        r#"{"add_step":{"at":{"sequence":"top","index":0,"after":"x"},"step":{"wait":{"id":"p","wait":{"duration":{"ms":1}}}}}}"#,
        r#"{"set_editor":{"editor":{"wires":{}}}}"#,
        r#"{"rename":{"name":"New"}}"#,
        // A kind this Sovra does not know, those that placed the boxes among them.
        r#""tidy""#,
        r#"{"place_box":{"step":"read","place":{"x":4,"y":-2}}}"#,
        r#"{"delete_step":{"step":"tell"}}"#,
        r#"{"RemoveStep":{"step":"tell"}}"#,
        r#""tidy_up""#,
        // A part that is missing.
        r#"{"set_input":{"step":"file","input":"label"}}"#,
        r#"{"move_step":{"step":"file"}}"#,
        r#"{"set_label":{"step":"read"}}"#,
        // A step of a kind that is not known, inside an edit.
        r#"{"add_step":{"at":{"sequence":"top","index":0},"step":{"run_code":{"id":"x"}}}}"#,
        // Two edits in one.
        r#"{"remove_step":{"step":"a"},"clear_note":{"step":"a"}}"#,
    ];
    for text in bad {
        assert!(serde_json::from_str::<Edit>(text).is_err(), "{text}");
    }
}

#[test]
fn a_way_back_is_saved_with_the_workflow_it_is_for() {
    let made = applied(&invoices(), &remove("tell"));
    let saved = serde_json::to_string(&made.reverse).unwrap();
    let hash = made.definition.hash().to_string();
    assert_eq!(hash.len(), 64);
    assert!(
        saved.starts_with(&format!(
            r#"{{"applies_to":"{hash}","edits":[{{"add_step":{{"at":{{"sequence":{{"otherwise":{{"of":"large"}}}},"index":0}},"step":{{"do":{{"id":"tell""#
        )),
        "{saved}"
    );
    // It can be written out and it cannot be read in: `Reverse` is given no
    // way to be made from text, so only applying an edit makes one. What was
    // written out holds exactly its two parts.
    let value: serde_json::Value = serde_json::from_str(&saved).unwrap();
    let parts: Vec<&String> = value.as_object().unwrap().keys().collect();
    assert_eq!(parts, ["applies_to", "edits"]);
    // The edits in it are ordinary edits, which is what a history replays.
    let edits: Vec<Edit> = serde_json::from_value(value["edits"].clone()).unwrap();
    assert_eq!(edits, made.reverse.edits());
    // Sent through `apply_edits` like any other edits, they are judged like
    // any other: a way back cannot be used to slip past the comparison.
    let unsafe_back = applied(&asked_first("message.send"), &remove("only"));
    let as_plain_edits = unsafe_back.reverse.edits().to_vec();
    let without_question = applied(&unsafe_back.definition, &replace(wait("ask"))).definition;
    assert_eq!(
        refused(&without_question, &as_plain_edits).kind,
        RefusalKind::NeedsAskFirst
    );
}

#[test]
fn what_travels_in_events_is_saved_under_plain_names() {
    use crate::workflows::{
        CanDoCard, RunView, Sentence, Severity, StepState, StepView, can_do_card, run_view,
        sentences,
    };
    fn saved(value: &impl Serialize) -> String {
        serde_json::to_string(value).unwrap()
    }
    let zone = LocalZone::utc();
    let catalogue = catalogue();

    // A refusal, with and without the parts it may leave out.
    let refusal = refused(&invoices(), &[remove("nobody")]);
    assert_eq!(
        saved(&refusal),
        r#"{"kind":"no_such_step","reason":"This workflow has no such step. It may have been removed.","steps":["nobody"],"edit":0}"#
    );
    let refusal: Refusal = refused(&invoices(), &[add(top(3), act("send", "message.send"))]);
    assert_eq!(
        saved(&refusal),
        r#"{"kind":"needs_ask_first","reason":"The new step cannot be undone once it is done, so it needs a yes-or-no question directly before it, and one that stops the workflow when nobody answers. This change would leave it without one.","fix":"Put a yes-or-no question directly before the new step.","steps":["send"]}"#
    );
    assert_eq!(
        saved(&[
            RefusalKind::IntoItsOwnBranch,
            RefusalKind::PlaceFromEarlierStep
        ]),
        r#"["into_its_own_branch","place_from_earlier_step"]"#
    );

    // A widening.
    let widening: Widening = applied(&invoices(), &remove("approve")).widens.remove(0);
    assert_eq!(
        saved(&widening),
        r#"{"kind":"question_removed","steps":["approve"],"words":"Stop asking you \"Pay [the sender] [the total]?\" before it moves the email called (the subject) to the label \"Paid\" through a Google account."}"#
    );
    assert_eq!(
        saved(&[WideningKind::ChangesSomewhereNew, WideningKind::LimitRaised]),
        r#"["changes_somewhere_new","limit_raised"]"#
    );

    // A finding, alone and in a report.
    let mut after = asked_first("message.send");
    after.steps.push(approval("again"));
    let report: Report = check(&after, &catalogue);
    let finding: Finding = report.findings[0].clone();
    assert_eq!(finding.kind, FindingKind::AfterFinal);
    let finding_saved = saved(&finding);
    assert!(
        finding_saved.starts_with(
            r#"{"severity":"error","kind":"after_final","step":"again","other":"only","message":"Step 3 comes after step 2, which cannot be put back"#
        ),
        "{finding_saved}"
    );
    assert_eq!(
        saved(&report),
        format!(r#"{{"findings":[{finding_saved}]}}"#)
    );
    let empty: Report = check(
        &Definition::draft(WorkflowId::from("new"), "New"),
        &catalogue,
    );
    assert_eq!(
        saved(&empty),
        r#"{"findings":[{"severity":"error","kind":"no_steps","message":"This workflow has no steps yet. Add at least one."}]}"#
    );
    assert_eq!(
        saved(&[Severity::Warning, Severity::Error]),
        r#"["warning","error"]"#
    );
    assert_eq!(
        saved(&[FindingKind::UndoOnlyAction, FindingKind::NeedsAskFirst]),
        r#"["undo_only_action","needs_ask_first"]"#
    );

    // A sentence: the When line, and a step's.
    let lines: Vec<Sentence> = sentences(&one_step("notify.show"), &catalogue, &zone);
    assert_eq!(
        saved(&lines),
        r#"[{"depth":0,"text":"When: I press Run."},{"step":"only","number":"1","depth":0,"text":"Do: show a notification saying \"Hello\"."}]"#
    );

    // The card.
    let card: CanDoCard = can_do_card(&asked_first("message.send"), &catalogue, &zone);
    assert_eq!(
        saved(&card),
        r#"{"reads":[],"looks_up":[],"changes":["Messages in your WhatsApp. This cannot be put back"],"sends":["People you message on WhatsApp: \"Family\". What goes there: text"],"asks":["\"Go ahead?\" waits up to 10 minutes"],"gives_ai":[]}"#
    );

    // A run read back.
    let mut trial = testing::Trial::new(asked_first("message.send"));
    trial.open_wait();
    let view: RunView = run_view(&trial.state(), &trial.definition, &LocalZone::utc());
    assert_eq!(
        saved(&view),
        r#"{"status":"Waiting for an answer.","steps":[{"step":"ask","number":"1","depth":0,"state":"needs_you","tries":1,"started_at":1000},{"step":"only","number":"2","depth":0,"state":"not_yet","tries":0}]}"#
    );
    let step: StepView = view.steps[0].clone();
    assert_eq!(step.state, StepState::NeedsYou);
    assert_eq!(
        saved(&[
            StepState::CannotTell,
            StepState::PutBack,
            StepState::NotYet,
            StepState::NotReached
        ]),
        r#"["cannot_tell","put_back","not_yet","not_reached"]"#
    );
}

// ---------------------------------------------------------------------------
// The way back is exact
// ---------------------------------------------------------------------------

#[test]
fn the_way_back_is_exact_for_every_kind_of_edit() {
    let edits = edits_for_invoices();
    assert_every_kind(&edits);
    for definition in [decorated(invoices()), invoices()] {
        for edit in &edits {
            there_and_back(&definition, std::slice::from_ref(edit));
        }
    }
}

#[test]
fn the_way_back_is_exact_on_the_morning_workflows() {
    let edits = [
        remove("wet"),
        remove("plan"),
        remove("pause"),
        remove("done"),
        move_to("pause", top(0)),
        move_to("pause", under("wet", 0)),
        move_to("weather", top(3)),
        move_to("wet", top(3)),
        replace(act("pause", "notify.show")),
        replace(wait("done")),
        give(
            "weather",
            "place",
            Input::Blank {
                ask: "Which town?".to_owned(),
            },
        ),
        add(otherwise("wet", 0), act("dry", "notify.show")),
        Edit::SetNote {
            step: id("send"),
            note: "The family group".to_owned(),
        },
    ];
    // `morning` has a fault of its own from the start: the question before
    // its message asks for a choice. It is there before and after each of
    // these, so none of them is refused for it.
    for definition in [
        decorated(morning()),
        decorated(morning_with_a_yes()),
        morning(),
    ] {
        for edit in &edits {
            there_and_back(&definition, std::slice::from_ref(edit));
        }
    }
}

#[test]
fn removing_an_if_takes_its_steps_and_their_labels_and_notes_and_gives_them_all_back() {
    let definition = decorated(morning_with_a_yes());
    let made = there_and_back(&definition, &[remove("wet")]);
    assert_eq!(names(&made.definition), ["1 weather", "2 pause", "3 done"]);
    let editor = &made.definition.editor;
    for gone in ["wet", "plan", "go", "send"] {
        assert!(definition.editor.labels.contains_key(&id(gone)));
        assert!(!editor.labels.contains_key(&id(gone)), "{gone}");
        assert!(!editor.notes.contains_key(&id(gone)), "{gone}");
    }
    for kept in ["weather", "pause", "done"] {
        assert_eq!(
            editor.labels.get(&id(kept)),
            definition.editor.labels.get(&id(kept))
        );
        assert!(editor.notes.contains_key(&id(kept)));
    }
    // The way back puts the If where it was, then everything the editor kept.
    let back: Vec<&str> = made.reverse.edits().iter().map(kind_of).collect();
    assert_eq!(back, ["add_step", "set_editor"]);
    let Edit::AddStep { at, step } = &made.reverse.edits()[0] else {
        panic!("expected the If to be added back");
    };
    assert_eq!(at, &top(1));
    assert_eq!(Some(step), definition.find(&id("wet")));

    // With nothing pinned to any step, the way back is the one edit.
    let plain = there_and_back(&morning_with_a_yes(), &[remove("wet")]);
    assert_eq!(plain.reverse.edits().len(), 1);
}

#[test]
fn replacing_a_step_keeps_its_own_label_and_note_and_drops_those_of_steps_it_held() {
    let definition = decorated(invoices());
    let made = there_and_back(&definition, &[replace(wait("large"))]);
    assert_eq!(names(&made.definition), ["1 read", "2 large", "3 file"]);
    let editor = &made.definition.editor;
    assert_eq!(
        editor.labels.get(&id("large")),
        definition.editor.labels.get(&id("large"))
    );
    assert_eq!(
        editor.notes.get(&id("large")),
        definition.editor.notes.get(&id("large"))
    );
    for gone in ["approve", "tell"] {
        assert!(!editor.notes.contains_key(&id(gone)));
    }
}

#[test]
fn a_new_step_that_takes_an_old_name_from_the_editor_still_goes_back_exactly() {
    // A file can hold a note for a name no step has. A new step of that name
    // picks the note up, and taking the step out again must not lose it.
    let mut definition = invoices();
    definition
        .editor
        .notes
        .insert(id("extra"), "Written before the step was".to_owned());
    let made = there_and_back(&definition, &[add(top(0), wait("extra"))]);
    let back: Vec<&str> = made.reverse.edits().iter().map(kind_of).collect();
    assert_eq!(back, ["remove_step", "set_editor"]);
    // Such a leftover can be cleared, and comes back when that is undone.
    let cleared = there_and_back(&definition, &[Edit::ClearNote { step: id("extra") }]);
    assert!(cleared.definition.editor.notes.is_empty());
    // A new note cannot be pinned to a step that is not there.
    let refusal = refused(
        &definition,
        &[Edit::SetNote {
            step: id("nobody"),
            note: "x".to_owned(),
        }],
    );
    assert_eq!(refusal.kind, RefusalKind::NoSuchStep);
}

// ---------------------------------------------------------------------------
// Moving
// ---------------------------------------------------------------------------

/// Every gap a step can go into.
fn slots(definition: &Definition) -> Vec<Slot> {
    let mut found: Vec<Slot> = (0..=definition.steps.len()).map(top).collect();
    for row in definition.outline() {
        if let Step::If(inner) = row.step {
            let name = inner.id.as_str();
            found.extend((0..=inner.then.len()).map(|index| under(name, index)));
            found.extend((0..=inner.otherwise.len()).map(|index| otherwise(name, index)));
        }
    }
    found
}

/// A move worked out another way: the step is taken out by name, and the
/// list is then found again by name. Right only when every name is used once.
fn moved_by_name(definition: &Definition, step: &StepId, to: &Slot) -> Option<Definition> {
    fn take(steps: &mut Vec<Step>, step: &StepId) -> Option<(Step, bool)> {
        if let Some(index) = steps.iter().position(|one| one.id() == step) {
            return Some((steps.remove(index), true));
        }
        steps.iter_mut().find_map(|one| match one {
            Step::If(inner) => take(&mut inner.then, step)
                .or_else(|| take(&mut inner.otherwise, step))
                .map(|(taken, _)| (taken, false)),
            Step::Do(_) | Step::AskMeFirst(_) | Step::Wait(_) | Step::Stop(_) => None,
        })
    }
    fn list<'a>(steps: &'a mut Vec<Step>, sequence: &SequenceRef) -> Option<&'a mut Vec<Step>> {
        let (of, then) = match sequence {
            SequenceRef::Top => return Some(steps),
            SequenceRef::Then { of } => (of, true),
            SequenceRef::Otherwise { of } => (of, false),
        };
        for one in steps.iter_mut() {
            if let Step::If(inner) = one {
                if &inner.id == of {
                    return Some(if then {
                        &mut inner.then
                    } else {
                        &mut inner.otherwise
                    });
                }
                let (first, second) = (&mut inner.then, &mut inner.otherwise);
                if let Some(found) = list(first, sequence) {
                    return Some(found);
                }
                if let Some(found) = list(second, sequence) {
                    return Some(found);
                }
            }
        }
        None
    }
    // Where the step is among its neighbours, to shift a gap after it.
    let before = definition
        .sequence(&to.sequence)?
        .iter()
        .position(|one| one.id() == step);
    let mut next = definition.clone();
    let (taken, _) = take(&mut next.steps, step)?;
    let index = match before {
        Some(at) if to.index > at => to.index - 1,
        Some(_) | None => to.index,
    };
    // The list is gone when it was inside the step that was taken out.
    let target = list(&mut next.steps, &to.sequence)?;
    target.insert(index, taken);
    Some(next)
}

#[test]
fn a_step_moves_to_any_gap_and_back() {
    let mut workflows = vec![
        decorated(invoices()),
        decorated(morning()),
        workflow(vec![wait("a"), wait("b"), wait("c"), wait("d")]),
        workflow(vec![
            wait("a"),
            branch(
                "outer",
                vec![
                    wait("b"),
                    branch("inner", vec![wait("c")], vec![wait("d"), wait("e")]),
                ],
                vec![branch("other", vec![], vec![wait("f")])],
            ),
            wait("g"),
        ]),
    ];
    workflows.extend((0..5).map(|seed| random_workflow(seed, false)));
    let mut moves = 0;
    let mut into_itself = 0;
    for definition in &workflows {
        let steps: Vec<StepId> = definition
            .outline()
            .iter()
            .map(|row| row.step.id().clone())
            .collect();
        for step in &steps {
            for slot in slots(definition) {
                let edit = Edit::MoveStep {
                    step: step.clone(),
                    to: slot.clone(),
                };
                let expected = moved_by_name(definition, step, &slot);
                match apply_edit(definition, &edit, &catalogue()) {
                    Ok(made) => {
                        assert_eq!(Some(&made.definition), expected.as_ref(), "{edit:?}");
                        there_and_back(definition, &[edit]);
                        moves += 1;
                    }
                    Err(refusal) if refusal.kind == RefusalKind::IntoItsOwnBranch => {
                        assert_eq!(expected, None, "{edit:?}");
                        into_itself += 1;
                    }
                    // A move the checker does not allow. The move itself was
                    // still possible.
                    Err(refusal) => {
                        assert!(expected.is_some(), "{edit:?}: {refusal}");
                        assert_eq!(refusal.edit, None, "{edit:?}: {refusal}");
                    }
                }
            }
        }
    }
    assert!(moves > 500, "only {moves} moves were made");
    assert!(into_itself > 20, "only {into_itself} moves into itself");
}

#[test]
fn a_gap_is_named_as_the_lists_stand_before_the_move() {
    let definition = workflow(vec![wait("a"), wait("b"), wait("c"), wait("d")]);
    let order = |edit: Edit| names(&applied(&definition, &edit).definition).join(", ");
    // The gap after "c" is gap 3, and "a" lands in it: after "c".
    assert_eq!(order(move_to("a", top(3))), "1 b, 2 c, 3 a, 4 d");
    assert_eq!(order(move_to("a", top(4))), "1 b, 2 c, 3 d, 4 a");
    assert_eq!(order(move_to("d", top(0))), "1 d, 2 a, 3 b, 4 c");
    assert_eq!(order(move_to("d", top(1))), "1 a, 2 d, 3 b, 4 c");
    // Either gap beside the step leaves it where it is.
    for gap in [1, 2] {
        let made = applied(&definition, &move_to("b", top(gap)));
        assert_eq!(made.definition, definition);
        assert_eq!(made.widens, []);
    }
}

#[test]
fn a_step_that_is_carried_moves_as_one_that_is_named_in_chat() {
    let definition = invoices();
    let made = there_and_back(&definition, &[move_to("tell", under("large", 1))]);
    assert_eq!(
        names(&made.definition),
        ["1 read", "2 large", "2.1 approve", "2.2 tell", "3 file"]
    );
    let Some(Step::If(large)) = made.definition.find(&id("large")) else {
        panic!("expected the If");
    };
    assert_eq!(large.then.len(), 2);
    assert_eq!(large.otherwise, []);
    let typed: Edit = serde_json::from_str(
        r#"{"move_step":{"step":"tell","to":{"sequence":{"then":{"of":"large"}},"index":1}}}"#,
    )
    .unwrap();
    assert_eq!(applied(&definition, &typed).definition, made.definition);

    // One the checker refuses leaves it where it was, and says why.
    let sending = asked_first("message.send");
    let refusal = refused(&sending, &[move_to("ask", top(2))]);
    assert_eq!(refusal.kind, RefusalKind::NeedsAskFirst);
    assert_eq!(refusal.steps, [id("only")]);
}

// ---------------------------------------------------------------------------
// Several edits as one
// ---------------------------------------------------------------------------

#[test]
fn several_edits_are_made_together_or_not_at_all() {
    let definition = invoices();
    let send = || act("send", "message.send");
    // Alone, a step that cannot be undone has no question before it.
    assert_eq!(
        refused(&definition, &[add(top(3), send())]).kind,
        RefusalKind::NeedsAskFirst
    );
    // With its question, in either order, only the result is judged.
    let made = there_and_back(
        &definition,
        &[add(top(3), approval("ok")), add(top(4), send())],
    );
    assert_eq!(names(&made.definition)[4..], ["3 file", "4 ok", "5 send"]);
    assert!(made.report.is_ready(), "{:?}", made.report);
    // One combined way back, newest first.
    assert_eq!(made.reverse.edits(), [remove("send"), remove("ok")]);
    let other_order = there_and_back(
        &definition,
        &[add(top(3), send()), add(top(3), approval("ok"))],
    );
    assert_eq!(other_order.definition, made.definition);

    // One edit that cannot be made stops them all, and says which it was.
    let refusal = refused(
        &definition,
        &[
            rename("Renamed"),
            remove("nobody"),
            Edit::ClearNote { step: id("read") },
        ],
    );
    assert_eq!(refusal.kind, RefusalKind::NoSuchStep);
    assert_eq!(refusal.edit, Some(1));
    // A result the checker refuses stops them all too, and no one edit is to blame.
    let refusal = refused(
        &definition,
        &[
            rename("Renamed"),
            add(top(3), approval("ok")),
            add(top(4), send()),
            remove("ok"),
        ],
    );
    assert_eq!(refusal.kind, RefusalKind::NeedsAskFirst);
    assert_eq!(refusal.edit, None);

    // Each edit sees what the ones before it did.
    let made = there_and_back(
        &definition,
        &[
            add(top(0), branch("first", vec![], vec![])),
            add(under("first", 0), wait("inside")),
            move_to("inside", otherwise("first", 0)),
            Edit::SetLabel {
                step: id("inside"),
                label: "Waits".to_owned(),
            },
            remove("tell"),
        ],
    );
    assert_eq!(
        names(&made.definition),
        [
            "1 first",
            "1.1 inside",
            "2 read",
            "3 large",
            "3.1 approve",
            "4 file"
        ]
    );
    // No edits at all is a change that changes nothing.
    let nothing = there_and_back(&definition, &[]);
    assert_eq!(nothing.definition, definition);
    assert_eq!(nothing.reverse.edits(), []);
}

// ---------------------------------------------------------------------------
// What is refused, in its exact words
// ---------------------------------------------------------------------------

/// A refusal as (kind, reason, fix).
fn said(refusal: &Refusal) -> (RefusalKind, &str, Option<&str>) {
    (
        refusal.kind,
        refusal.reason.as_str(),
        refusal.fix.as_deref(),
    )
}

#[test]
fn an_edit_that_names_something_that_is_not_there_is_refused() {
    let definition = invoices();
    let refusal = refused(&definition, &[remove("ghost")]);
    assert_eq!(
        said(&refusal),
        (
            RefusalKind::NoSuchStep,
            "This workflow has no such step. It may have been removed.",
            None
        )
    );
    assert_eq!(refusal.edit, Some(0));
    assert_eq!(refusal.steps, [id("ghost")]);
    for edit in [
        move_to("ghost", top(0)),
        replace(wait("ghost")),
        give("ghost", "label", text("x")),
        Edit::ClearInput {
            step: id("ghost"),
            input: "label".to_owned(),
        },
        Edit::SetLabel {
            step: id("ghost"),
            label: "x".to_owned(),
        },
        Edit::ClearLabel { step: id("ghost") },
        Edit::SetNote {
            step: id("ghost"),
            note: "x".to_owned(),
        },
        Edit::ClearNote { step: id("ghost") },
    ] {
        assert_eq!(refused(&definition, &[edit]).kind, RefusalKind::NoSuchStep);
    }

    assert_eq!(
        said(&refused(
            &definition,
            &[add(under("ghost", 0), wait("new"))]
        )),
        (
            RefusalKind::NoSuchPlace,
            "The \"If\" step this would go under is not in this workflow. It may have been \
             removed.",
            None
        )
    );
    let refusal = refused(&definition, &[add(under("read", 0), wait("new"))]);
    assert_eq!(
        said(&refusal),
        (
            RefusalKind::NoSuchPlace,
            "Step 1 is not an \"If\" step, so nothing can be put under it.",
            None
        )
    );
    assert_eq!(refusal.steps, [id("read")]);
    assert_eq!(
        said(&refused(&definition, &[add(top(9), wait("new"))])),
        (
            RefusalKind::NoSuchPlace,
            "There is no gap 9 in the workflow's main list, which has 3 steps.",
            Some("Its gaps are numbered 0 to 3.")
        )
    );
    assert_eq!(
        said(&refused(
            &definition,
            &[move_to("read", otherwise("large", 5))]
        )),
        (
            RefusalKind::NoSuchPlace,
            "There is no gap 5 in the list under step 2 for otherwise, which has 1 step.",
            Some("Its gaps are numbered 0 to 1.")
        )
    );
    let empty = workflow(vec![branch("check", vec![], vec![])]);
    assert_eq!(
        said(&refused(&empty, &[add(under("check", 1), wait("new"))])),
        (
            RefusalKind::NoSuchPlace,
            "There is no gap 1 in the list under step 1 for when it is true, which has no \
             steps.",
            Some("Its only gap is number 0.")
        )
    );
}

#[test]
fn a_step_cannot_be_moved_into_itself_or_given_what_it_cannot_take() {
    let definition = workflow(vec![
        wait("a"),
        branch(
            "outer",
            vec![branch("inner", vec![], vec![wait("b")])],
            vec![],
        ),
    ]);
    for slot in [
        under("outer", 0),
        under("outer", 1),
        otherwise("outer", 0),
        under("inner", 0),
        otherwise("inner", 1),
    ] {
        let refusal = refused(&definition, &[move_to("outer", slot)]);
        assert_eq!(
            said(&refusal),
            (
                RefusalKind::IntoItsOwnBranch,
                "Step 2 cannot be moved into its own branch.",
                Some("Move it to a place outside step 2.")
            )
        );
        assert_eq!(refusal.steps, [id("outer")]);
        assert_eq!(
            refusal.to_string(),
            "Step 2 cannot be moved into its own branch. Move it to a place outside step 2."
        );
    }
    // The step inside may move out, and the outer one may move beside itself.
    there_and_back(&definition, &[move_to("inner", top(0))]);
    there_and_back(&definition, &[move_to("outer", top(0))]);

    let definition = invoices();
    assert_eq!(
        said(&refused(&definition, &[give("large", "label", text("x"))])),
        (
            RefusalKind::NotADoStep,
            "Step 2 is not a \"Do\" step, so it has nothing to fill in.",
            None
        )
    );
    assert_eq!(
        said(&refused(
            &definition,
            &[Edit::ReplaceStep {
                step: id("tell"),
                with: wait("other"),
            }]
        )),
        (
            RefusalKind::NameMustStay,
            "A step keeps its name when what it does is changed. Step 2.2 would get another one.",
            Some("Call the new one \"tell\".")
        )
    );
}

#[test]
fn a_name_that_is_taken_or_cannot_be_used_is_refused() {
    let definition = invoices();
    let taken = (
        RefusalKind::NameTaken,
        "This workflow already has a step with that name. Every step needs its own name.",
        Some("Call the new step something else, such as \"read-2\"."),
    );
    assert_eq!(
        said(&refused(&definition, &[add(top(0), wait("read"))])),
        taken
    );
    // Under a new step, and in place of another step's contents.
    assert_eq!(
        said(&refused(
            &definition,
            &[add(top(0), branch("fresh", vec![wait("read")], vec![]))]
        )),
        taken
    );
    assert_eq!(
        said(&refused(
            &definition,
            &[replace(branch("file", vec![], vec![wait("read")]))]
        )),
        taken
    );
    // Twice inside the step that is added.
    assert_eq!(
        refused(
            &definition,
            &[add(
                top(0),
                branch("fresh", vec![wait("twin")], vec![wait("twin")])
            )]
        )
        .kind,
        RefusalKind::NameTaken
    );
    assert_eq!(
        refused(
            &definition,
            &[replace(branch("file", vec![wait("file")], vec![]))]
        )
        .kind,
        RefusalKind::NameTaken
    );
    // A step may be replaced by one that keeps the steps it already held.
    let Some(Step::If(large)) = definition.find(&id("large")) else {
        panic!("expected the If");
    };
    let mut same = large.clone();
    same.test = Comparison::IsEmpty;
    there_and_back(&definition, &[replace(Step::If(same))]);
    // A name that was given up in the same change is free again.
    there_and_back(&definition, &[remove("tell"), add(top(0), wait("tell"))]);

    assert_eq!(
        said(&refused(&definition, &[add(top(0), wait("Send Email"))])),
        (
            RefusalKind::BadName,
            "Sovra cannot use the name of the new step. A step's name can only use small letters, \
             digits, \"-\" and \"_\", and at most 40 of them.",
            Some("Use a name such as \"send-email\".")
        )
    );
    assert_eq!(
        refused(&definition, &[add(top(0), wait(""))]).kind,
        RefusalKind::BadName
    );
    // The longest name the checker takes is the longest one made here.
    let longest = "a".repeat(MAX_STEP_NAME_CHARS);
    there_and_back(&definition, &[add(top(0), wait(&longest))]);
    let too_long = "a".repeat(MAX_STEP_NAME_CHARS + 1);
    assert_eq!(
        refused(&definition, &[add(top(0), wait(&too_long))]).kind,
        RefusalKind::BadName
    );
}

#[test]
fn too_many_steps_and_too_deep_are_refused() {
    let most = usize::try_from(MAX_STEPS).unwrap();
    let full = workflow((0..most).map(|index| wait(&format!("w{index}"))).collect());
    assert_eq!(
        said(&refused(&full, &[add(top(0), wait("one-more"))])),
        (
            RefusalKind::TooManySteps,
            "This workflow would have 201 steps. The most Sovra allows is 200.",
            Some("Take a step out first, or split this into two workflows.")
        )
    );
    // At the limit, anything that does not add a step is still made.
    there_and_back(&full, &[move_to("w0", top(most))]);
    there_and_back(&full, &[remove("w7"), add(top(3), wait("in-its-place"))]);

    // Six Ifs inside one another, the last one empty.
    let mut steps = vec![branch("if6", vec![], vec![])];
    for level in (1..=5).rev() {
        steps = vec![branch(&format!("if{level}"), steps, vec![])];
    }
    steps.push(wait("outside"));
    let deep = workflow(steps);
    assert_eq!(MAX_DEPTH, 5);
    assert_eq!(
        said(&refused(&deep, &[add(under("if6", 0), wait("new"))])),
        (
            RefusalKind::TooDeep,
            "The new step would sit inside too many \"If\" steps. The most Sovra allows \
             inside one another is 5.",
            Some("Put it in a place that is less deep.")
        )
    );
    let refusal = refused(&deep, &[move_to("outside", otherwise("if6", 0))]);
    assert_eq!(
        refusal.reason,
        "Step 2 would sit inside too many \"If\" steps. The most Sovra allows inside one \
         another is 5."
    );
    assert_eq!(refusal.steps, [id("outside")]);
    there_and_back(&deep, &[move_to("outside", otherwise("if5", 0))]);
}

#[test]
fn a_step_that_cannot_be_undone_keeps_a_yes_or_no_question_directly_before_it() {
    let reason = |step: &str| {
        format!(
            "{step} cannot be undone once it is done, so it needs a yes-or-no question directly \
             before it, and one that stops the workflow when nobody answers. This change would \
             leave it without one."
        )
    };
    // A new step.
    let refusal = refused(&invoices(), &[add(top(3), act("send", "message.send"))]);
    assert_eq!(refusal.kind, RefusalKind::NeedsAskFirst);
    assert_eq!(refusal.reason, reason("The new step"));
    assert_eq!(
        refusal.fix.as_deref(),
        Some("Put a yes-or-no question directly before the new step.")
    );
    assert_eq!(refusal.steps, [id("send")]);
    assert_eq!(refusal.edit, None);

    // A step that is there, named by the number the person sees now.
    let sending = asked_first("message.send");
    let asked = [
        // The question is taken away, moved away, or something is put between.
        remove("ask"),
        move_to("ask", top(2)),
        add(top(1), wait("pause")),
        move_to("only", top(0)),
        // It no longer asks yes or no, or no longer stops when nobody answers.
        replace(question("ask", |ask| {
            ask.answer = AskKind::Choice {
                options: vec!["Now".to_owned(), "Later".to_owned()],
            };
        })),
        replace(question("ask", |ask| ask.on_expiry = OnExpiry::Skip)),
        replace(wait("ask")),
    ];
    for edit in asked {
        let refusal = refused(&sending, std::slice::from_ref(&edit));
        assert_eq!(refusal.kind, RefusalKind::NeedsAskFirst, "{edit:?}");
        assert_eq!(refusal.reason, reason("Step 2"), "{edit:?}");
        assert_eq!(
            refusal.fix.as_deref(),
            Some("Put a yes-or-no question directly before step 2.")
        );
        assert_eq!(refusal.steps, [id("only")]);
    }
    // An input that makes an ordinary move one that cannot be undone.
    let moving = one_step("files.move");
    let replace_it = give("only", "replace", Input::Value(Value::YesNo(true)));
    let refusal = refused(&moving, std::slice::from_ref(&replace_it));
    assert_eq!(refusal.reason, reason("Step 1"));
    // A blank there could be filled in with a yes, so it is judged the same.
    let blank = give(
        "only",
        "replace",
        Input::Blank {
            ask: "Replace a file that is there?".to_owned(),
        },
    );
    assert_eq!(refused(&moving, &[blank]).kind, RefusalKind::NeedsAskFirst);
    // With the question in place, the same edit is made.
    there_and_back(&asked_first("files.move"), &[replace_it]);
    // An action Sovra knows nothing about is treated as one that cannot be undone.
    assert_eq!(
        refused(&invoices(), &[add(top(3), act("odd", "nobody.knows"))]).kind,
        RefusalKind::NeedsAskFirst
    );
}

#[test]
fn nothing_that_can_end_the_run_may_follow_a_step_that_cannot_be_undone() {
    let sending = asked_first("message.send");
    let refusal = refused(&sending, &[add(top(2), approval("again"))]);
    assert_eq!(
        said(&refusal),
        (
            RefusalKind::AfterFinal,
            "Once step 2 is done it cannot be undone, so nothing after it may be able to end \
             the workflow early. With this change, the new step could.",
            Some(
                "Put the new step before step 2, or move step 2 and its question to \
                 the end."
            )
        )
    );
    assert_eq!(refusal.steps, [id("only"), id("again")]);

    // Steps that are there are named by the numbers the person sees now, not
    // by the ones they would have had.
    let mut checked = asked_first("message.send");
    checked.steps.insert(0, approval("check"));
    let refusal = refused(&checked, &[move_to("check", top(3))]);
    assert_eq!(
        said(&refusal),
        (
            RefusalKind::AfterFinal,
            "Once step 3 is done it cannot be undone, so nothing after it may be able to end \
             the workflow early. With this change, step 1 could.",
            Some("Put step 1 before step 3, or move step 3 and its question to the end.")
        )
    );
    assert_eq!(refusal.steps, [id("only"), id("check")]);

    // A step that can fail for good, a stop with steps after it, and the
    // step that cannot be undone moving up past others.
    for edit in [
        add(top(2), act("file", "mail.move")),
        add(top(2), stop("halt")),
    ] {
        let refusal = refused(&sending, &[edit, add(top(3), act("last", "notify.show"))]);
        assert_eq!(refusal.kind, RefusalKind::AfterFinal);
    }
    let mut longer = asked_first("message.send");
    longer.steps.insert(0, act("file", "mail.move"));
    longer.steps.insert(0, approval("first"));
    let refusal = refused(&longer, &[move_to("ask", top(0)), move_to("only", top(1))]);
    assert_eq!(refusal.kind, RefusalKind::AfterFinal);
    assert_eq!(
        refusal.reason,
        "Once step 4 is done it cannot be undone, so nothing after it may be able to end the \
         workflow early. With this change, step 1 could."
    );
    // What reads, is safe to repeat, or waits its full time may follow.
    there_and_back(
        &sending,
        &[
            add(top(2), act("told", "notify.show")),
            add(top(3), wait("pause")),
            add(top(4), act("look", "weather.today")),
            add(top(5), stop("end")),
        ],
    );
}

#[test]
fn the_step_that_cannot_be_undone_is_read_from_the_finding_and_never_from_its_words() {
    let definition = invoices();
    // However the checker words it, the refusal names the step the finding
    // carries.
    let finding = Finding {
        severity: crate::workflows::Severity::Error,
        kind: FindingKind::AfterFinal,
        step: Some(id("file")),
        other: Some(id("tell")),
        input: None,
        message: "Worded another way, with step 9 and step 1 in it.".to_owned(),
    };
    let refusal = refusal_for(&finding, &definition, &definition, &catalogue());
    assert_eq!(
        said(&refusal),
        (
            RefusalKind::AfterFinal,
            "Once step 2.2 is done it cannot be undone, so nothing after it may be able to end \
             the workflow early. With this change, step 3 could.",
            Some("Put step 3 before step 2.2, or move step 2.2 and its question to the end.")
        )
    );
    assert_eq!(refusal.steps, [id("tell"), id("file")]);
    // Every finding of this kind the checker makes names both steps.
    let mut after = asked_first("message.send");
    after.steps.push(approval("again"));
    let found: Vec<(Option<StepId>, Option<StepId>)> = check(&after, &catalogue())
        .findings
        .into_iter()
        .filter(|finding| finding.kind == FindingKind::AfterFinal)
        .map(|finding| (finding.step, finding.other))
        .collect();
    assert_eq!(found, [(Some(id("again")), Some(id("only")))]);
    // A finding that names no second step still says what is wrong.
    let finding = Finding {
        severity: crate::workflows::Severity::Error,
        kind: FindingKind::AfterFinal,
        step: Some(id("file")),
        other: None,
        input: None,
        message: "Worded another way.".to_owned(),
    };
    let refusal = refusal_for(&finding, &definition, &definition, &catalogue());
    assert_eq!(
        said(&refusal),
        (
            RefusalKind::AfterFinal,
            "Once a step that cannot be undone is done, nothing after it may be able to end the \
             workflow early. With this change, step 3 could.",
            Some("Put step 3 before the step that cannot be undone.")
        )
    );
}

#[test]
fn a_step_may_not_use_the_answer_to_its_own_approval() {
    let sending = asked_first("message.send");
    let refusal = refused(
        &sending,
        &[give(
            "only",
            "text",
            Input::From(Reference::new("ask", ["approved"])),
        )],
    );
    assert_eq!(
        said(&refusal),
        (
            RefusalKind::UsesOwnApproval,
            "Step 2 would use the answer to the question that asks whether it may go ahead. A \
             yes has to cover exactly what the step will do, so the step cannot depend on the \
             answer.",
            Some("Take that answer out of step 2.")
        )
    );
    assert_eq!(refusal.steps, [id("only")]);
}

/// Regression: the checker made one finding for a whole step, so once a step
/// from a file held such text in one field, an edit could bring more of it
/// into another.
#[test]
fn text_that_may_not_be_there_is_refused_in_a_second_field_too() {
    for (words, kind) in [
        ("Pa\u{200B}id", RefusalKind::HiddenCharacters),
        ("Paid\nand sent", RefusalKind::LineBreak),
        ("sk-abcdefghijklmnop1234", RefusalKind::SecretLooking),
    ] {
        let mut definition = one_step("mail.move");
        let Step::Do(step) = &mut definition.steps[0] else {
            panic!("expected a Do step");
        };
        step.inputs.insert("subject".to_owned(), text(words));
        let refusal = refused(&definition, &[give("only", "label", text(words))]);
        assert_eq!(refusal.kind, kind);
        assert_eq!(refusal.steps, [id("only")]);
        // What was there already stops neither another edit nor its mending.
        applied(&definition, &give("only", "label", text("Invoices")));
        applied(&definition, &give("only", "subject", text("Invoice 12")));
    }
}

#[test]
fn text_that_looks_like_a_password_or_a_key_is_never_written() {
    let definition = invoices();
    let key = "sk-abcdefghijklmnop1234";
    let expected = (
        RefusalKind::SecretLooking,
        "This change holds text that looks like a password or a key. A workflow never holds one.",
        Some("Leave it out, and link the account instead."),
    );
    let edits = [
        give("file", "label", text(key)),
        give("file", "password", text("hunter2")),
        Edit::SetNote {
            step: id("read"),
            note: format!("The key is {key}"),
        },
        Edit::SetLabel {
            step: id("read"),
            label: format!("Bearer {key}"),
        },
        Edit::Rename {
            title: None,
            description: Some(format!("Uses https://sam:{key}@example.com/x")),
        },
        rename(key),
        add(
            top(0),
            Step::Stop(StopStep {
                id: id("halt"),
                message: Template::plain(format!("token {key}")),
            }),
        ),
        Edit::SetEditor {
            editor: EditorOnly {
                notes: BTreeMap::from([(id("nobody"), key.to_owned())]),
                ..EditorOnly::default()
            },
        },
    ];
    for edit in edits {
        let refusal = refused(&definition, std::slice::from_ref(&edit));
        assert_eq!(said(&refusal), expected, "{edit:?}");
        // The refusal never repeats the text.
        assert!(!refusal.to_string().contains(key));
    }
    // One that is already there does not stop it being taken out.
    let mut leaked = invoices();
    leaked.editor.notes.insert(id("read"), key.to_owned());
    assert!(!check(&leaked, &catalogue()).is_ready());
    there_and_back(&leaked, &[rename("Something else")]);
    let cleared = there_and_back(&leaked, &[Edit::ClearNote { step: id("read") }]);
    assert!(cleared.report.is_ready());
}

#[test]
fn a_workflow_too_large_to_keep_is_refused() {
    let definition = invoices();
    let long = "word ".repeat(MAX_DEFINITION_BYTES / 5 + 1);
    assert_eq!(
        said(&refused(
            &definition,
            &[Edit::SetNote {
                step: id("read"),
                note: long,
            }]
        )),
        (
            RefusalKind::TooLarge,
            "This change would make the workflow too large for Sovra to keep.",
            Some("Shorten its text, or split it into two workflows.")
        )
    );
    // Just under the limit is kept, and read back.
    let note = "word ".repeat(MAX_DEFINITION_BYTES / 5 - 400);
    let made = there_and_back(
        &definition,
        &[Edit::SetNote {
            step: id("read"),
            note,
        }],
    );
    let saved = serde_json::to_string(&made.definition).unwrap();
    assert!(saved.len() > MAX_DEFINITION_BYTES * 9 / 10);
    assert_eq!(Definition::from_json(&saved).unwrap(), made.definition);
}

#[test]
fn a_way_back_is_only_for_the_workflow_it_was_made_for() {
    let catalogue = catalogue();
    let definition = invoices();
    let made = applied(&definition, &remove("tell"));
    let refusal = apply_reverse(&definition, &made.reverse, &catalogue).unwrap_err();
    assert_eq!(
        said(&refusal),
        (
            RefusalKind::WorkflowChanged,
            "This workflow has changed since that change was made, so it cannot be undone from \
             here.",
            None
        )
    );
    assert_plain(&refusal.to_string());
    let moved_on = applied(&made.definition, &rename("Later"));
    assert!(apply_reverse(&moved_on.definition, &made.reverse, &catalogue).is_err());
    // What only the editor uses is outside the hash, so a note may have been
    // pinned in between.
    let noted = applied(
        &made.definition,
        &Edit::SetNote {
            step: id("read"),
            note: "Ask Sam".to_owned(),
        },
    );
    assert!(apply_reverse(&noted.definition, &made.reverse, &catalogue).is_ok());
}

#[test]
fn a_change_that_could_not_be_taken_back_exactly_is_not_made() {
    // A file can use one name twice. Here the second "twin" holds the step,
    // and a gap under "twin" means the first.
    let definition = workflow(vec![
        branch("twin", vec![], vec![]),
        branch("twin", vec![wait("inside")], vec![]),
    ]);
    let refusal = refused(&definition, &[remove("inside")]);
    assert_eq!(
        said(&refusal),
        (
            RefusalKind::NoExactWayBack,
            "This change could not be made in a way that can be undone exactly, so it is not \
             made.",
            Some("If two steps share a name, remove one of them first.")
        )
    );
    // Taking out one of the two can be undone exactly, and mends it.
    let made = there_and_back(&definition, &[remove("twin")]);
    assert_eq!(names(&made.definition), ["1 twin", "1.1 inside"]);
    there_and_back(&made.definition, &[remove("inside")]);
    // A third of the same name is still refused.
    assert_eq!(
        refused(&definition, &[add(top(0), wait("twin"))]).kind,
        RefusalKind::NameTaken
    );
}

// ---------------------------------------------------------------------------
// Drafts, and faults that were already there
// ---------------------------------------------------------------------------

fn kinds(report: &Report) -> BTreeSet<FindingKind> {
    report.errors().map(|finding| finding.kind).collect()
}

#[test]
fn an_unfinished_workflow_is_accepted_and_says_what_is_missing() {
    let draft = Definition::draft(WorkflowId::from("filing"), "File my invoices");
    assert_eq!(draft.when, When::ByHand);
    assert_eq!(draft.limits, Limits::starter());
    assert!(draft.steps.is_empty() && draft.editor.is_empty());
    assert_eq!(
        kinds(&check(&draft, &catalogue())),
        [FindingKind::NoSteps].into()
    );

    // Still no steps: the edit is made and the report says so.
    let made = there_and_back(&draft, &[rename("File every invoice")]);
    assert_eq!(kinds(&made.report), [FindingKind::NoSteps].into());

    // A step with a blank, an input missing and its connection not named.
    let unfinished = Step::Do(DoStep {
        id: id("file"),
        action: ActionName::from("mail.move"),
        connection: None,
        inputs: BTreeMap::from([(
            "label".to_owned(),
            Input::Blank {
                ask: "Which label?".to_owned(),
            },
        )]),
    });
    let made = there_and_back(&draft, &[add(top(0), unfinished)]);
    assert!(!made.report.is_ready());
    assert_eq!(
        kinds(&made.report),
        [
            FindingKind::Blank,
            FindingKind::Input,
            FindingKind::Connection
        ]
        .into()
    );
    let blank = made
        .report
        .errors()
        .find(|finding| finding.kind == FindingKind::Blank)
        .unwrap();
    assert_eq!(
        blank.message,
        "Step 1 still has a blank: \"Which label?\" Fill it in first."
    );
    let draft = made.definition;

    // A value of the wrong kind, a result that is not there, an action this
    // Sovra does not have, limits out of range, a start time that is no time.
    let cases = [
        (
            give("file", "label", Input::Value(Value::number(3))),
            FindingKind::Input,
        ),
        (
            give(
                "file",
                "subject",
                Input::From(Reference::new("nowhere", [])),
            ),
            FindingKind::Reference,
        ),
        (
            Edit::SetLimits {
                limits: Limits {
                    max_steps: 0,
                    tries_per_step: 99,
                    ..Limits::starter()
                },
            },
            FindingKind::Limits,
        ),
        (
            Edit::SetWhen {
                when: When::AtATime {
                    cadence: StartTime::Daily {
                        hour: 25,
                        minute: 0,
                    },
                },
            },
            FindingKind::StartTime,
        ),
        (rename(""), FindingKind::Names),
        (
            add(top(1), branch("check", vec![], vec![])),
            FindingKind::Reference,
        ),
        (
            add(
                top(0),
                question("ask", |ask| {
                    ask.who.clear();
                    ask.expires_after_ms = 0;
                }),
            ),
            FindingKind::Question,
        ),
    ];
    for (edit, kind) in cases {
        let made = there_and_back(&draft, std::slice::from_ref(&edit));
        assert!(!made.report.is_ready());
        assert!(kinds(&made.report).contains(&kind), "{edit:?}");
    }

    // Filling it in, one small edit at a time, ends with a workflow that is ready.
    let catalogue = catalogue();
    let mut definition = draft;
    let finishing = [
        add(top(0), act("read", "mail.newest_invoice")),
        give(
            "file",
            "subject",
            Input::From(Reference::new("read", ["subject"])),
        ),
        give("file", "label", text("Paid")),
        replace(Step::Do(DoStep {
            id: id("file"),
            action: ActionName::from("mail.move"),
            connection: catalogue
                .get(&ActionName::from("mail.move"))
                .and_then(|spec| spec.connection),
            inputs: BTreeMap::new(),
        })),
        give(
            "file",
            "subject",
            Input::From(Reference::new("read", ["subject"])),
        ),
        give("file", "label", text("Paid")),
    ];
    let mut ready = Vec::new();
    for edit in finishing {
        let made = there_and_back(&definition, std::slice::from_ref(&edit));
        ready.push(made.report.is_ready());
        definition = made.definition;
    }
    assert_eq!(ready, [false, false, false, false, false, true]);
}

#[test]
fn a_fault_that_was_already_there_blocks_nothing_and_can_be_mended() {
    let catalogue = catalogue();
    // A workflow from a file: its step cannot be undone and has no question.
    let unsafe_one = decorated(one_step("message.send"));
    let before = check(&unsafe_one, &catalogue);
    assert_eq!(kinds(&before), [FindingKind::NeedsAskFirst].into());

    // Edits that have nothing to do with it are made, and it is still reported.
    let unrelated = [
        rename("Tell the family"),
        add(top(0), act("look", "weather.today")),
        add(top(1), act("told", "notify.show")),
        add(top(1), wait("pause")),
        give("only", "text", text("Good morning")),
        replace(act("only", "message.send")),
        Edit::SetLimits {
            limits: Limits {
                runs_per_day: 2,
                ..Limits::starter()
            },
        },
        Edit::SetNote {
            step: id("only"),
            note: "Needs a question".to_owned(),
        },
    ];
    for edit in unrelated {
        let made = there_and_back(&unsafe_one, std::slice::from_ref(&edit));
        assert!(
            kinds(&made.report).contains(&FindingKind::NeedsAskFirst),
            "{edit:?}"
        );
    }

    // A second fault of the same kind is new, and is refused.
    let refusal = refused(&unsafe_one, &[add(top(0), act("first", "message.send"))]);
    assert_eq!(refusal.kind, RefusalKind::NeedsAskFirst);
    assert_eq!(refusal.steps, [id("first")]);

    // The edit that mends it is made, and the workflow is then ready.
    let mended = there_and_back(&unsafe_one, &[add(top(0), approval("ask"))]);
    assert!(mended.report.is_ready(), "{:?}", mended.report);
    // Undo goes back to where the workflow was, fault and all: it was there
    // before, and it still may not be turned on.
    let undone = apply_reverse(&mended.definition, &mended.reverse, &catalogue).unwrap();
    assert_eq!(undone.definition, unsafe_one);
    assert_eq!(undone.report, before);
    // Taking the question away as a new edit is refused all the same.
    assert_eq!(
        refused(&mended.definition, &[remove("ask")]).kind,
        RefusalKind::NeedsAskFirst
    );

    // The same for a step that already comes after one that cannot be undone.
    let mut after = asked_first("message.send");
    after.steps.push(approval("late"));
    assert_eq!(
        kinds(&check(&after, &catalogue)),
        [FindingKind::AfterFinal].into()
    );
    there_and_back(&after, &[rename("Still editable")]);
    there_and_back(&after, &[add(top(0), wait("pause"))]);
    let mended = there_and_back(&after, &[move_to("late", top(0))]);
    assert!(mended.report.is_ready());
}

// ---------------------------------------------------------------------------
// Editor-only edits
// ---------------------------------------------------------------------------

#[test]
fn an_edit_to_the_picture_never_changes_the_hash() {
    let definition = decorated(invoices());
    let mut editor_only = 0;
    for edit in edits_for_invoices() {
        let made = applied(&definition, &edit);
        if edit.is_editor_only() {
            editor_only += 1;
            assert_eq!(made.definition.hash(), definition.hash(), "{edit:?}");
            assert_eq!(
                made.definition.canonical_json(),
                definition.canonical_json()
            );
            assert_eq!(made.reverse.applies_to(), definition.hash());
            assert_eq!(made.widens, []);
            assert!(made.reverse.edits().iter().all(Edit::is_editor_only));
            // Everything outside the editor's part is untouched.
            let mut rest = made.definition.clone();
            rest.editor.clone_from(&definition.editor);
            assert_eq!(rest, definition);
        } else if made.definition != definition {
            assert_ne!(made.definition.hash(), definition.hash(), "{edit:?}");
        }
    }
    assert_eq!(editor_only, 5);

    let clear = Edit::ClearLabel { step: id("tell") };
    let cleared = applied(&definition, &clear);
    assert_eq!(cleared.definition.editor.labels.len(), 4);
    assert_eq!(cleared.definition.editor.notes, definition.editor.notes);
    assert_eq!(
        cleared.reverse.edits(),
        [Edit::SetLabel {
            step: id("tell"),
            label: definition.editor.labels[&id("tell")].clone(),
        }]
    );
    // A step with no label has nothing to clear.
    let plain = applied(&invoices(), &clear);
    assert_eq!(plain.definition, invoices());
    assert_eq!(plain.reverse.edits(), [clear]);
}

// ---------------------------------------------------------------------------
// Names for new things
// ---------------------------------------------------------------------------

#[test]
fn a_new_step_gets_a_name_nothing_else_has() {
    let definition = invoices();
    let name = |hint: &str| definition.new_step_id(hint).to_string();
    assert_eq!(name("Send the email!"), "send-the-email");
    assert_eq!(name("  Ask   me -- first  "), "ask-me-first");
    assert_eq!(name("move_file 2"), "move_file-2");
    assert_eq!(name("read"), "read-2");
    assert_eq!(name("READ"), "read-2");
    assert_eq!(name(""), "step");
    assert_eq!(name("???"), "step");
    assert_eq!(name("\u{8ACB}\u{6C42}\u{66F8}"), "step");
    assert_eq!(name("r\u{00E9}sum\u{00E9} check"), "r-sum-check");
    // Cut to the longest a name may be, and never left ending in a dash.
    let long = name(&"long name ".repeat(20));
    assert_eq!(long, "long-name-long-name-long-name-long-name");
    assert_eq!(name(&"ab ".repeat(30)).len(), MAX_STEP_NAME_CHARS);
    assert_eq!(name(&"a".repeat(90)), "a".repeat(40));

    // Taken names are stepped past, in the tree and in what the editor kept.
    let mut crowded = workflow(vec![
        wait("send"),
        branch("check", vec![wait("send-2")], vec![wait("send-4")]),
        wait(&"a".repeat(40)),
        wait(&format!("{}-2", "a".repeat(38))),
    ]);
    crowded
        .editor
        .notes
        .insert(id("send-3"), "A note left behind".to_owned());
    assert_eq!(crowded.new_step_id("Send").as_str(), "send-5");
    assert_eq!(
        crowded.new_step_id(&"a".repeat(60)).as_str(),
        format!("{}-3", "a".repeat(38))
    );

    // Whatever the hint, the name is one the checker takes and the engine adds.
    let hints = [
        "Send the email!",
        "",
        "read",
        "UPPER and lower",
        "a-very-long-hint-that-goes-on-well-past-what-a-name-may-hold",
        "--__--",
        "9 lives",
    ];
    let mut growing = invoices();
    for hint in hints.iter().cycle().take(40) {
        let fresh = growing.new_step_id(hint);
        assert!(growing.find(&fresh).is_none(), "{fresh} is taken");
        let made = there_and_back(&growing, &[add(top(0), wait(fresh.as_str()))]);
        let named = made
            .report
            .findings
            .iter()
            .any(|finding| finding.kind == FindingKind::StepName);
        assert!(!named, "the checker does not take \"{fresh}\"");
        growing = made.definition;
    }
    assert_eq!(growing.outline().len(), invoices().outline().len() + 40);
}

// ---------------------------------------------------------------------------
// Seeded workflows and edits
// ---------------------------------------------------------------------------

/// Numbers that look random and are the same on every run.
struct Seeded(u64);

impl Seeded {
    fn draw(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut mixed = self.0;
        mixed = (mixed ^ (mixed >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        mixed = (mixed ^ (mixed >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        mixed ^ (mixed >> 31)
    }

    fn below(&mut self, limit: usize) -> usize {
        usize::try_from(self.draw() % u64::try_from(limit).unwrap()).unwrap()
    }

    fn pick<'t, T>(&mut self, items: &'t [T]) -> &'t T {
        &items[self.below(items.len())]
    }
}

/// A step of any kind called `name`. `risky` lets in the ones the checker
/// often refuses: steps that cannot be undone, and stops.
fn random_step(rng: &mut Seeded, name: &str, depth: usize, risky: bool, next: &mut usize) -> Step {
    let inner = |rng: &mut Seeded, next: &mut usize| -> Vec<Step> {
        (0..rng.below(3))
            .map(|_| {
                *next += 1;
                random_step(rng, &format!("s{next}"), depth + 1, risky, next)
            })
            .collect()
    };
    match rng.below(14) {
        0 | 1 if depth < 3 => {
            let then = inner(rng, next);
            let otherwise = inner(rng, next);
            branch(name, then, otherwise)
        }
        2 | 3 => approval(name),
        4 => wait(name),
        5 if risky => stop(name),
        6 if risky => act(name, "message.send"),
        7 if risky => act(name, "mystery.tool"),
        8 => act(name, "mail.move"),
        9 => act(name, "files.move"),
        10 => act(name, "weather.today"),
        11 => act(name, "mail.newest_invoice"),
        _ => act(name, "notify.show"),
    }
}

/// A workflow with every name used once, and places, labels and notes on
/// some of its steps.
fn random_workflow(seed: u64, risky: bool) -> Definition {
    let mut rng = Seeded(seed);
    let mut next = 0;
    let count = 2 + rng.below(6);
    let steps = (0..count)
        .map(|_| {
            next += 1;
            random_step(&mut rng, &format!("s{next}"), 0, risky, &mut next)
        })
        .collect();
    let mut definition = workflow(steps);
    let names: Vec<StepId> = definition
        .outline()
        .iter()
        .map(|row| row.step.id().clone())
        .collect();
    for name in names {
        if rng.below(3) == 0 {
            definition
                .editor
                .labels
                .insert(name.clone(), format!("Label for {name}"));
        }
        if rng.below(3) == 0 {
            definition
                .editor
                .notes
                .insert(name.clone(), format!("Note on {name}"));
        }
    }
    if rng.below(4) == 0 {
        // What a file can hold: a note for a name no step has.
        definition
            .editor
            .notes
            .insert(id("left-behind"), "From an older version".to_owned());
    }
    definition
}

/// An edit of any kind, most of them possible and some not.
fn random_edit(definition: &Definition, rng: &mut Seeded, next: &mut usize) -> Edit {
    let mut names: Vec<StepId> = definition
        .outline()
        .iter()
        .map(|row| row.step.id().clone())
        .collect();
    names.push(id("nobody"));
    let mut gaps = slots(definition);
    gaps.push(top(definition.steps.len() + 3));
    gaps.push(under("nobody", 0));
    let step = rng.pick(&names).clone();
    let gap = rng.pick(&gaps).clone();
    let inputs = [
        text("Some words"),
        Input::Blank {
            ask: "Which one?".to_owned(),
        },
        Input::From(Reference::new(rng.pick(&names).as_str(), ["subject"])),
        Input::Value(Value::YesNo(true)),
        Input::Value(Value::Number(Number::from(7))),
    ];
    let input = (*rng.pick(&["label", "message", "replace", "to", "extra"])).to_owned();
    match rng.below(20) {
        0..=3 => {
            *next += 1;
            let name = format!("n{next}");
            add(gap, random_step(rng, &name, 2, true, next))
        }
        4 | 5 => Edit::RemoveStep { step },
        6..=8 => Edit::MoveStep { step, to: gap },
        9 => {
            let name = step.to_string();
            replace(random_step(rng, &name, 2, true, next))
        }
        10 => Edit::SetInput {
            step,
            input,
            give: rng.pick(&inputs).clone(),
        },
        11 => Edit::ClearInput { step, input },
        12 => Edit::SetWhen {
            when: *rng.pick(&[
                When::ByHand,
                When::AtATime {
                    cadence: StartTime::Daily {
                        hour: 7,
                        minute: 30,
                    },
                },
            ]),
        },
        13 => Edit::SetLimits {
            limits: Limits {
                max_steps: u32::try_from(rng.below(40)).unwrap(),
                budgets: Budgets {
                    calls_per_action: 10,
                    sends_per_run: u32::try_from(rng.below(5)).unwrap(),
                },
                ..Limits::starter()
            },
        },
        14 => Edit::Rename {
            title: (rng.below(2) == 0).then(|| format!("Title {}", rng.below(9))),
            description: (rng.below(2) == 0).then(|| format!("About {}", rng.below(9))),
        },
        15 | 16 => match rng.below(2) {
            0 => Edit::ClearLabel { step },
            _ => Edit::SetLabel {
                step,
                label: format!("Label {}", rng.below(9)),
            },
        },
        17 => match rng.below(2) {
            0 => Edit::ClearNote { step },
            _ => Edit::SetNote {
                step,
                note: format!("Note {}", rng.below(9)),
            },
        },
        18 => Edit::SetEditor {
            editor: EditorOnly {
                labels: BTreeMap::from([(step, "Mine".to_owned())]),
                notes: BTreeMap::from([(id("left-behind"), "Kept".to_owned())]),
            },
        },
        _ => Edit::ClearNote {
            step: id("left-behind"),
        },
    }
}

#[test]
fn any_accepted_edit_on_any_workflow_goes_back_exactly() {
    let catalogue = catalogue();
    let mut made_of: BTreeMap<&str, usize> = BTreeMap::new();
    let mut refused_as: BTreeSet<RefusalKind> = BTreeSet::new();
    for seed in 0..30_u64 {
        let start = random_workflow(seed, seed % 2 == 0);
        let mut rng = Seeded(seed ^ 0xED17);
        let mut next = 1_000;
        let mut definition = start.clone();
        let mut ways_back = Vec::new();
        for _ in 0..40 {
            let edit = random_edit(&definition, &mut rng, &mut next);
            match apply_edit(&definition, &edit, &catalogue) {
                Ok(made) => {
                    let checked = there_and_back(&definition, std::slice::from_ref(&edit));
                    assert_eq!(checked, made, "seed {seed}");
                    // Nothing the edit engine refuses is new in what it accepts.
                    let was = check(&definition, &catalogue);
                    assert_eq!(
                        introduced(&was, &made.report),
                        None,
                        "seed {seed}: {edit:?}"
                    );
                    *made_of.entry(kind_of(&edit)).or_default() += 1;
                    ways_back.push(made.reverse);
                    definition = made.definition;
                }
                Err(refusal) => {
                    assert_plain(&refusal.to_string());
                    refused_as.insert(refusal.kind);
                }
            }
        }
        // The whole sequence taken back, newest first, is where it began.
        for reverse in ways_back.iter().rev() {
            definition = apply_reverse(&definition, reverse, &catalogue)
                .unwrap_or_else(|why| panic!("seed {seed}: {why}"))
                .definition;
        }
        assert_eq!(definition, start, "seed {seed}");
        assert_eq!(definition.hash(), start.hash());
    }
    // The seeds reach every kind of edit, and the refusals that matter.
    assert_eq!(
        made_of.keys().copied().collect::<BTreeSet<_>>(),
        EVERY_KIND.into_iter().collect::<BTreeSet<_>>()
    );
    assert!(made_of.values().sum::<usize>() > 700, "{made_of:?}");
    for kind in [
        RefusalKind::NoSuchStep,
        RefusalKind::NoSuchPlace,
        RefusalKind::NotADoStep,
        RefusalKind::NeedsAskFirst,
        RefusalKind::AfterFinal,
    ] {
        assert!(refused_as.contains(&kind), "{kind:?} never came up");
    }
    assert!(!refused_as.contains(&RefusalKind::NoExactWayBack));
    assert!(!refused_as.contains(&RefusalKind::CannotBeSaved));
}

#[test]
fn several_random_edits_as_one_go_back_as_one() {
    let catalogue = catalogue();
    let mut made = 0;
    for seed in 0..80_u64 {
        let definition = random_workflow(seed, false);
        let mut rng = Seeded(seed ^ 0xBA7C);
        let mut next = 2_000;
        // Each edit is written against what the ones before it left.
        let mut edits = Vec::new();
        let mut so_far = definition.clone();
        for _ in 0..(2 + rng.below(5)) {
            let edit = random_edit(&so_far, &mut rng, &mut next);
            if let Ok(one) = apply_edit(&so_far, &edit, &catalogue) {
                so_far = one.definition;
                edits.push(edit);
            }
        }
        match apply_edits(&definition, &edits, &catalogue) {
            Ok(all) => {
                assert_eq!(all.definition, so_far, "seed {seed}");
                there_and_back(&definition, &edits);
                made += 1;
            }
            Err(refusal) => panic!("seed {seed}: each edit was accepted alone: {refusal}"),
        }
    }
    assert_eq!(made, 80);
}

// ---------------------------------------------------------------------------
// Undo and redo
// ---------------------------------------------------------------------------

#[test]
fn undo_and_redo_keep_the_workflow_where_replaying_the_edits_would_put_it() {
    let catalogue = catalogue();
    let replay = |start: &Definition, made: &[Vec<Edit>]| {
        made.iter().fold(start.clone(), |definition, edits| {
            apply_edits(&definition, edits, &catalogue)
                .expect("an edit that was made once is made again")
                .definition
        })
    };
    let (mut undos, mut redos, mut refused_undos) = (0, 0, 0);
    for seed in 0..20_u64 {
        let start = random_workflow(seed, false);
        let mut rng = Seeded(seed ^ 0x0D0);
        let mut next = 3_000;
        // Short, so that the oldest changes are forgotten along the way.
        let most = 1 + rng.below(6);
        let mut history = EditHistory::new(most);
        let mut definition = start.clone();
        // Every change still in effect, oldest first, and those undone.
        let mut made: Vec<Vec<Edit>> = Vec::new();
        let mut undone: Vec<Vec<Edit>> = Vec::new();
        // How many of `made` the history still holds.
        let mut held = 0;
        for _ in 0..45 {
            match rng.below(10) {
                0..=4 => {
                    let edits: Vec<Edit> = (0..=rng.below(2))
                        .map(|_| random_edit(&definition, &mut rng, &mut next))
                        .collect();
                    if let Ok(applied) = apply_edits(&definition, &edits, &catalogue) {
                        history.record(edits.clone(), applied.reverse);
                        definition = applied.definition;
                        made.push(edits);
                        undone.clear();
                        held = (held + 1).min(most);
                        assert!(!history.can_redo());
                    }
                }
                5..=7 => {
                    assert_eq!(history.can_undo(), held > 0);
                    if let Some(reverse) = history.undo() {
                        definition = apply_reverse(&definition, &reverse, &catalogue)
                            .unwrap_or_else(|why| panic!("seed {seed}: {why}"))
                            .definition;
                        undone.push(made.pop().expect("the history held a change"));
                        held -= 1;
                        undos += 1;
                    } else {
                        assert_eq!(held, 0);
                        refused_undos += 1;
                    }
                }
                _ => {
                    assert_eq!(history.can_redo(), !undone.is_empty());
                    match history.redo() {
                        Some(edits) => {
                            assert_eq!(Some(&edits), undone.last());
                            definition = apply_edits(&definition, &edits, &catalogue)
                                .unwrap_or_else(|why| panic!("seed {seed}: {why}"))
                                .definition;
                            made.push(undone.pop().expect("there was a change to redo"));
                            held += 1;
                            redos += 1;
                        }
                        None => assert_eq!(undone.len(), 0),
                    }
                }
            }
            let expected = replay(&start, &made);
            assert_eq!(definition, expected, "seed {seed}");
            assert_eq!(definition.hash(), expected.hash());
        }
    }
    assert!(undos > 150 && redos > 50, "{undos} undos, {redos} redos");
    assert!(refused_undos > 20, "the history never ran out");
}

#[test]
fn a_history_holds_a_bounded_number_of_changes() {
    let catalogue = catalogue();
    let start = invoices();
    let mut definition = start.clone();
    let mut history = EditHistory::new(3);
    assert!(!history.can_undo() && !history.can_redo());
    assert_eq!(history.undo(), None);
    assert_eq!(history.redo(), None);
    for number in 0..5 {
        let edits = vec![rename(&format!("Title {number}"))];
        let made = apply_edits(&definition, &edits, &catalogue).unwrap();
        history.record(edits, made.reverse);
        definition = made.definition;
    }
    // The newest three can be undone, and the workflow stops at "Title 1".
    let mut titles = Vec::new();
    while let Some(reverse) = history.undo() {
        definition = apply_reverse(&definition, &reverse, &catalogue)
            .unwrap()
            .definition;
        titles.push(definition.title.clone());
    }
    assert_eq!(titles, ["Title 3", "Title 2", "Title 1"]);
    assert!(history.can_redo() && !history.can_undo());
    // Redo walks forward again, in order.
    let edits = history.redo().unwrap();
    assert_eq!(edits, [rename("Title 2")]);
    definition = apply_edits(&definition, &edits, &catalogue)
        .unwrap()
        .definition;
    // A new change ends what could be redone.
    let edits = vec![rename("Another way")];
    let made = apply_edits(&definition, &edits, &catalogue).unwrap();
    history.record(edits, made.reverse);
    assert!(!history.can_redo());
    assert_eq!(history.redo(), None);
    history.clear();
    assert!(!history.can_undo());
    // A history always holds at least one change.
    let mut least = EditHistory::new(0);
    let edits = vec![rename("The only one")];
    let made = apply_edits(&start, &edits, &catalogue).unwrap();
    least.record(edits, made.reverse.clone());
    assert_eq!(least.undo(), Some(made.reverse));
    assert_eq!(
        EditHistory::default(),
        EditHistory::new(EditHistory::USUAL_LENGTH)
    );
}

// ---------------------------------------------------------------------------
// What a change widens
// ---------------------------------------------------------------------------

/// What making `edits` widens, as (kind, steps, words).
fn widens(definition: &Definition, edits: &[Edit]) -> Vec<(WideningKind, Vec<String>, String)> {
    there_and_back(definition, edits)
        .widens
        .into_iter()
        .map(|widening| {
            let steps = widening.steps.iter().map(StepId::to_string).collect();
            (widening.kind, steps, widening.words)
        })
        .collect()
}

fn one(kind: WideningKind, steps: &[&str], words: &str) -> (WideningKind, Vec<String>, String) {
    (
        kind,
        steps.iter().map(|step| (*step).to_owned()).collect(),
        words.to_owned(),
    )
}

#[test]
fn a_new_action_connection_or_place_to_send_is_a_widening() {
    use WideningKind::NewAction;
    assert_eq!(
        widens(&invoices(), &[add(top(0), act("look", "weather.today"))]),
        // New, and somewhere this workflow did not send before: one sentence.
        [one(
            NewAction,
            &["look"],
            "Look up today's weather in \"Dubai\", sending it to the weather service."
        )]
    );
    assert_eq!(
        widens(
            &invoices(),
            &[
                add(top(3), approval("ok")),
                add(top(4), act("send", "message.send"))
            ]
        ),
        // What it sends, who to and through what.
        [one(
            NewAction,
            &["send"],
            "Send \"Hello\" to \"Family\" through WhatsApp."
        )]
    );
    // Nothing left this computer before.
    assert_eq!(
        widens(
            &one_step("notify.show"),
            &[
                add(top(1), act("look", "weather.today")),
                add(top(2), act("again", "weather.today"))
            ]
        ),
        // Two steps that do the same thing in the same place are one sentence.
        [one(
            NewAction,
            &["look", "again"],
            "Look up today's weather in \"Dubai\", sending it to the weather service."
        )]
    );
    // An action nobody has described, behind the question it needs.
    assert_eq!(
        widens(
            &one_step("notify.show"),
            &[
                add(top(1), approval("ok")),
                add(top(2), act("odd", "mystery.tool"))
            ]
        ),
        [one(
            NewAction,
            &["odd"],
            "Use \"mystery.tool\", and Sovra was not told what that does."
        )]
    );
}

#[test]
fn only_a_place_a_step_names_counts_as_somewhere_new() {
    use WideningKind::SendsSomewhereNew;
    // An action says which of its inputs are places. What else a step that
    // leaves this computer is given may change: it is not where it sends.
    assert_eq!(
        widens(&invoices(), &[give("file", "label", text("Archive"))]),
        []
    );
    let sending = asked_first("message.send");
    assert_eq!(
        widens(&sending, &[give("only", "text", text("Hello all"))]),
        []
    );
    // Who a message goes to is a place, and is said exactly.
    assert_eq!(
        widens(
            &sending,
            &[
                give("only", "to", text("Everyone at work")),
                give("only", "text", text("Hello all")),
            ]
        ),
        [one(
            SendsSomewhereNew,
            &["only"],
            "Send \"Hello all\" to \"Everyone at work\" through WhatsApp."
        )]
    );
    // A blank reaches nobody. Filling it in names a place for the first time.
    let blank = applied(
        &sending,
        &give(
            "only",
            "to",
            Input::Blank {
                ask: "Who to?".to_owned(),
            },
        ),
    );
    assert_eq!(blank.widens, []);
    assert_eq!(
        widens(&blank.definition, &[give("only", "to", text("Family"))]),
        [one(
            SendsSomewhereNew,
            &["only"],
            "Send \"Hello\" to \"Family\" through WhatsApp."
        )]
    );
    // A new step that leaves this computer and names no place of its own is
    // still said: it hands over something this workflow did not hand over.
    let mut elsewhere = act("again", "weather.today");
    if let Step::Do(step) = &mut elsewhere {
        step.inputs.insert("place".to_owned(), text("London"));
    }
    let looking = one_step("weather.today");
    assert_eq!(
        widens(&looking, &[add(top(1), elsewhere)]),
        [one(
            SendsSomewhereNew,
            &["again"],
            "Look up today's weather in \"London\", sending it to the weather service."
        )]
    );
    assert_eq!(
        widens(&looking, &[give("only", "place", text("London"))]),
        []
    );
    // Nobody has said what this action does with what it is given, so
    // anything it is given may be where it sends.
    assert_eq!(
        widens(
            &asked_first("mystery.tool"),
            &[give("only", "anything", text("at all"))]
        ),
        [one(
            SendsSomewhereNew,
            &["only"],
            "Use \"mystery.tool\", and Sovra was not told what that does, giving it \
             \"anything\": \"at all\"."
        )]
    );
    // A second message, to someone else.
    let mut second = act("more", "message.send");
    if let Step::Do(step) = &mut second {
        step.inputs.insert("to".to_owned(), text("The neighbours"));
    }
    let mut twice = asked_first("message.send");
    twice.steps.insert(0, act("look", "weather.today"));
    assert_eq!(
        widens(
            &twice,
            &[
                add(top(0), approval("first")),
                add(top(1), second),
                // The old message now follows one that cannot be undone, so it goes.
                remove("only"),
                remove("ask"),
            ]
        ),
        // The question that went with the old message is not missed: the
        // message it covered is gone too.
        [one(
            SendsSomewhereNew,
            &["more"],
            "Send \"Hello\" to \"The neighbours\" through WhatsApp."
        )]
    );
    // The very same call under another name sends nothing new.
    assert_eq!(
        widens(
            &invoices(),
            &[
                remove("read"),
                add(top(0), act("read-again", "mail.newest_invoice"))
            ]
        ),
        []
    );
}

#[test]
fn a_step_that_can_do_more_or_can_no_longer_be_undone_is_a_widening() {
    use WideningKind::{LooserClass, NewAction, RunsInOtherCases, UndoChanged};
    assert_eq!(
        widens(
            &asked_first("files.move"),
            &[give("only", "replace", Input::Value(Value::YesNo(true)))]
        ),
        [one(
            LooserClass,
            &["only"],
            "Move the file \"a.pdf\" into \"Archive\", replacing any file of that name already \
             there, and that cannot be undone."
        )]
    );
    assert_eq!(
        widens(
            &asked_first("weather.today"),
            &[replace(act("only", "message.send"))]
        ),
        [one(
            NewAction,
            &["only"],
            "Send \"Hello\" to \"Family\" through WhatsApp, and that cannot be undone."
        )]
    );
    assert_eq!(
        widens(
            &one_step("mail.move"),
            &[replace(act("only", "files.move"))]
        ),
        [
            one(
                NewAction,
                &["only"],
                "Move the file \"a.pdf\" into \"Archive\"."
            ),
            one(
                UndoChanged,
                &["only"],
                "Have another way back after it moves the file \"a.pdf\" into \"Archive\"."
            ),
        ]
    );
    assert_eq!(
        widens(
            &one_step("mail.move"),
            &[replace(act("only", "notify.show"))]
        ),
        [
            one(
                NewAction,
                &["only"],
                "Show a notification saying \"Hello\"."
            ),
            one(
                UndoChanged,
                &["only"],
                "Leave no way back after it shows a notification saying \"Hello\"."
            ),
        ]
    );
    // Out of a branch, a step runs whichever way the If goes.
    let moved = one(
        RunsInOtherCases,
        &["tell"],
        "Show a notification saying \"Small invoice from [the sender]: [the total]\", in more \
         cases than before.",
    );
    for place in [top(0), under("large", 1)] {
        assert_eq!(
            widens(&invoices(), &[move_to("tell", place)]),
            std::slice::from_ref(&moved)
        );
    }
}

const RIGHT_BEFORE: &str = "Stop asking you \"Go ahead?\" right before it moves the email called \
                            \"Invoice 12\" to the label \"Paid\" through a Google account.";

#[test]
fn a_question_that_is_removed_moved_or_weakened_is_a_widening() {
    use WideningKind::{
        CarriesOnUnanswered, LongerToAnswer, MorePeopleMayAnswer, NotYesOrNo, QuestionMoved,
        QuestionRemoved,
    };
    assert_eq!(
        widens(&invoices(), &[remove("approve")]),
        [one(
            QuestionRemoved,
            &["approve"],
            "Stop asking you \"Pay [the sender] [the total]?\" before it moves the email called \
             (the subject) to the label \"Paid\" through a Google account."
        )]
    );
    assert_eq!(
        widens(&invoices(), &[replace(wait("approve"))]),
        [one(
            QuestionRemoved,
            &["approve"],
            "Stop asking you \"Pay [the sender] [the total]?\" before it moves the email called \
             (the subject) to the label \"Paid\" through a Google account."
        )]
    );
    // The step it covers can be undone, so the checker lets these through,
    // and the person is still told.
    let filing = asked_first("mail.move");
    assert_eq!(
        widens(&filing, &[move_to("ask", top(2))]),
        [one(QuestionMoved, &["ask", "only"], RIGHT_BEFORE)]
    );
    assert_eq!(
        widens(&filing, &[add(top(1), wait("pause"))]),
        [one(QuestionMoved, &["ask", "only"], RIGHT_BEFORE)]
    );
    assert_eq!(
        widens(
            &filing,
            &[replace(question("ask", |ask| {
                ask.answer = AskKind::Choice {
                    options: vec!["Now".to_owned(), "Later".to_owned()],
                };
            }))]
        ),
        [one(
            NotYesOrNo,
            &["ask"],
            "Take a choice as the answer to \"Go ahead?\", instead of a yes or a no."
        )]
    );
    assert_eq!(
        widens(
            &filing,
            &[replace(question("ask", |ask| ask.who.push(sam())))]
        ),
        [one(
            MorePeopleMayAnswer,
            &["ask"],
            "Let \"Sam\" answer \"Go ahead?\" too."
        )]
    );
    assert_eq!(
        widens(
            &filing,
            &[replace(question("ask", |ask| ask.expires_after_ms *= 2))]
        ),
        [one(
            LongerToAnswer,
            &["ask"],
            "Wait up to 20 minutes for an answer to \"Go ahead?\", instead of 10 minutes."
        )]
    );
    assert_eq!(
        widens(
            &filing,
            &[replace(
                question("ask", |ask| ask.on_expiry = OnExpiry::Skip)
            )]
        ),
        [one(
            CarriesOnUnanswered,
            &["ask"],
            "Carry on when nobody answers \"Go ahead?\", instead of stopping."
        )]
    );
    // Passing the question on gives it to more people, for longer.
    assert_eq!(
        widens(
            &filing,
            &[replace(question("ask", |ask| {
                ask.on_expiry = OnExpiry::AskSomeoneElse {
                    who: vec![sam(), Who::Me],
                    expires_after_ms: 600_000,
                };
            }))]
        ),
        [
            one(
                MorePeopleMayAnswer,
                &["ask"],
                "Let \"Sam\" answer \"Go ahead?\" too."
            ),
            one(
                LongerToAnswer,
                &["ask"],
                "Wait up to 20 minutes for an answer to \"Go ahead?\", instead of 10 minutes."
            ),
        ]
    );
    // Taken out together with the step it covered, nothing is left
    // uncovered, so nothing is widened. In either order, and as one change.
    assert_eq!(widens(&filing, &[remove("only"), remove("ask")]), []);
    assert_eq!(widens(&filing, &[remove("ask"), remove("only")]), []);
    // Taken out while its step stays, the step has lost its question.
    assert_eq!(
        widens(&filing, &[remove("ask")]),
        [one(
            QuestionRemoved,
            &["ask"],
            "Stop asking you \"Go ahead?\" before it moves the email called \"Invoice 12\" to the \
             label \"Paid\" through a Google account."
        )]
    );
    // A question that covered no step guarded everything after it, so
    // taking it out is said even when the step after it goes too.
    let mut choosing = asked_first("mail.move");
    choosing.steps[0] = question("ask", |ask| {
        ask.answer = AskKind::Choice {
            options: vec!["Now".to_owned(), "Later".to_owned()],
        };
    });
    assert_eq!(
        widens(&choosing, &[remove("only"), remove("ask")]),
        [one(
            QuestionRemoved,
            &["ask"],
            "Stop asking you \"Go ahead?\"."
        )]
    );
}

#[test]
fn a_raised_limit_a_changed_start_a_changed_test_and_a_removed_stop_are_widenings() {
    use WideningKind::{IfChanged, LimitRaised, StopRemoved, WhenChanged};
    let limits = |change: fn(&mut Limits)| {
        let mut limits = invoices().limits;
        change(&mut limits);
        widens(&invoices(), &[Edit::SetLimits { limits }])
            .into_iter()
            .map(|(kind, steps, words)| {
                assert_eq!(kind, LimitRaised);
                assert_eq!(steps.len(), 0);
                words
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(
        limits(|limits| limits.max_steps = 30),
        ["Do up to 30 steps in one run instead of 20."]
    );
    assert_eq!(
        limits(|limits| limits.step_time_ms = 300_000),
        ["Give one step up to 5 minutes instead of 1 minute."]
    );
    assert_eq!(
        limits(|limits| limits.run_time_ms *= 2),
        ["Take up to 4 days for one run instead of 2 days."]
    );
    assert_eq!(
        limits(|limits| limits.tries_per_step = 5),
        ["Try one step up to 5 times instead of 3."]
    );
    assert_eq!(
        limits(|limits| limits.queue_at_most = 6),
        ["Let up to 6 runs wait their turn instead of 5."]
    );
    assert_eq!(
        limits(|limits| limits.runs_per_day = 51),
        ["Run up to 51 times in one day instead of 50."]
    );
    assert_eq!(
        limits(|limits| limits.budgets.calls_per_action = 11),
        ["Do the same thing up to 11 times in one run instead of 10."]
    );
    assert_eq!(
        limits(|limits| limits.budgets.sends_per_run = 4),
        ["Send something out up to 4 times in one run instead of 3."]
    );
    assert_eq!(
        limits(|limits| limits.overlap = Overlap::Queue),
        ["Wait its turn when another run is still going, instead of leaving that run out."]
    );
    // Several at once, each said by itself; a lowered one is not said.
    assert_eq!(
        limits(|limits| {
            limits.max_steps = 25;
            limits.step_time_ms = 120_000;
            limits.runs_per_day = 1;
        }),
        [
            "Give one step up to 2 minutes instead of 1 minute.",
            "Do up to 25 steps in one run instead of 20.",
        ]
    );

    assert_eq!(
        widens(&invoices(), &[Edit::SetWhen { when: When::ByHand }]),
        [one(
            WhenChanged,
            &[],
            "Start only when you press Run, and no longer weekdays at 9:00."
        )]
    );
    let Some(Step::If(large)) = invoices().find(&id("large")).cloned() else {
        panic!("expected the If");
    };
    let lower = IfStep {
        test: Comparison::IsMoreThan {
            value: Input::Value(Value::Number(Number::from(300))),
        },
        ..large.clone()
    };
    let other_side = IfStep {
        left: Reference::new("read", ["sender"]),
        ..large
    };
    for (changed, words) in [
        (
            lower,
            "Decide by whether the total is more than 300, instead of whether the total is more \
             than 500.",
        ),
        (
            other_side,
            "Decide by whether the sender is more than 500, instead of whether the total is more \
             than 500.",
        ),
    ] {
        assert_eq!(
            widens(&invoices(), &[replace(Step::If(changed))]),
            [one(IfChanged, &["large"], words)]
        );
    }
    assert_eq!(
        widens(&morning(), &[remove("done")]),
        [one(
            StopRemoved,
            &["done"],
            "Carry on where it stopped before."
        )]
    );
}

/// The kind after `kind`. Exhaustive, so a new kind cannot be added without the
/// test below being told.
const fn kind_after(kind: Option<WideningKind>) -> Option<WideningKind> {
    use WideningKind as Kind;
    Some(match kind {
        None => Kind::NewAction,
        Some(Kind::NewAction) => Kind::NewConnection,
        Some(Kind::NewConnection) => Kind::LeavesThisComputer,
        Some(Kind::LeavesThisComputer) => Kind::SendsSomewhereNew,
        Some(Kind::SendsSomewhereNew) => Kind::ReadsSomewhereNew,
        Some(Kind::ReadsSomewhereNew) => Kind::ChangesSomewhereNew,
        Some(Kind::ChangesSomewhereNew) => Kind::LooserClass,
        Some(Kind::LooserClass) => Kind::UndoChanged,
        Some(Kind::UndoChanged) => Kind::RunsInOtherCases,
        Some(Kind::RunsInOtherCases) => Kind::RunsMoreOften,
        Some(Kind::RunsMoreOften) => Kind::QuestionRemoved,
        Some(Kind::QuestionRemoved) => Kind::QuestionMoved,
        Some(Kind::QuestionMoved) => Kind::NotYesOrNo,
        Some(Kind::NotYesOrNo) => Kind::MorePeopleMayAnswer,
        Some(Kind::MorePeopleMayAnswer) => Kind::LongerToAnswer,
        Some(Kind::LongerToAnswer) => Kind::CarriesOnUnanswered,
        Some(Kind::CarriesOnUnanswered) => Kind::RunsSooner,
        Some(Kind::RunsSooner) => Kind::StopRemoved,
        Some(Kind::StopRemoved) => Kind::IfChanged,
        Some(Kind::IfChanged) => Kind::LimitRaised,
        Some(Kind::LimitRaised) => Kind::WhenChanged,
        Some(Kind::WhenChanged) => Kind::OtherWords,
        Some(Kind::OtherWords) => Kind::OtherQuestion,
        Some(Kind::OtherQuestion) => return None,
    })
}

/// Everything that is new between `before` and `after` is said: each kind of it
/// has a sentence a person can read, merging leaves no words and no step out,
/// and what reaches outside Sovra is among what they are asked.
fn everything_new_is_said(
    before: &Definition,
    after: &Definition,
    actions: &ActionCatalogue,
) -> BTreeSet<WideningKind> {
    let every = every_widening(before, after, actions);
    let (said, any_cut) = widenings_and_words(before, after, actions);
    assert_eq!(any_cut, every.iter().any(|(_, cut)| *cut));
    let asked = new_outside_since(before, after, actions);
    let (was, now) = (Reach::of(before), Reach::of(after));
    let says = Says::new(after, actions).since(before);
    for (one, _) in &every {
        let words = &one.words;
        assert_plain(words);
        assert!(words.ends_with('.') && !words.contains('\n'), "{words}");
        assert!(words.starts_with(char::is_uppercase), "{words}");
        // What a workflow calls something in quotes may hold anything.
        let own: String = words.split('"').step_by(2).collect();
        let numbered = own
            .split_once(" step ")
            .is_some_and(|(_, rest)| rest.starts_with(|letter: char| letter.is_ascii_digit()));
        assert!(!numbered && !own.starts_with("Step"), "{words}");
        let merged: Vec<_> = said.iter().filter(|said| said.words == *words).collect();
        assert_eq!(merged.len(), 1, "said once: {words}");
        assert!(
            one.steps.iter().all(|step| merged[0].steps.contains(step)),
            "{one:?} in {merged:?}"
        );
        if reach::is_about_reach(one.kind) {
            for step in &one.steps {
                let Some(Step::Do(does)) = after.find(step) else {
                    panic!("{one:?} is about a step that does something");
                };
                if now.outside(step) {
                    let sentence = says.step(does, Folders::ByLastName);
                    assert!(asked.sentences.contains(&sentence), "{sentence}");
                }
            }
        } else if now.matters(one, &was, after.when) {
            assert!(asked.sentences.contains(words), "{words}");
        }
    }
    every.into_iter().map(|(one, _)| one.kind).collect()
}

#[test]
fn every_kind_of_widening_is_said_to_a_person() {
    let test = catalogue();
    let builtin = builtin_actions();
    let after = |before: &Definition, edits: &[Edit]| {
        apply_edits(before, edits, &test)
            .unwrap_or_else(|why| panic!("{edits:?} was refused: {why}"))
            .definition
    };
    let filing = asked_first("mail.move");
    let asking = |change: fn(&mut AskStep)| after(&filing, &[replace(question("ask", change))]);
    let changed = |before: &Definition, change: fn(&mut Definition)| {
        let mut after = before.clone();
        change(&mut after);
        after
    };
    let move_file = |into: &str| {
        let mut step = act("move", "files.move");
        if let Step::Do(step) = &mut step {
            step.inputs = [("file", "a.pdf"), ("from", "/home/sam/In"), ("into", into)]
                .map(|(name, value)| (name.to_owned(), text(value)))
                .into();
        }
        step
    };
    let list = |folder: &str| {
        let mut step = act("list", "files.move");
        if let Step::Do(step) = &mut step {
            step.action = ActionName::from("files.list");
            step.inputs = [("folder".to_owned(), text(folder))].into();
        }
        step
    };
    let files = workflow(vec![list("/home/sam/In"), move_file("/home/sam/Paid")]);
    let mut found = BTreeSet::new();
    let cases = [
        (
            one_step("notify.show"),
            after(
                &one_step("notify.show"),
                &[
                    add(top(1), approval("ok")),
                    add(top(2), act("send", "message.send")),
                ],
            ),
            &test,
        ),
        (
            invoices(),
            after(&invoices(), &[add(top(0), act("look", "weather.today"))]),
            &test,
        ),
        (
            files,
            workflow(vec![list("/home/sam/Out"), move_file("/home/sam/Bin")]),
            &builtin,
        ),
        (
            asked_first("files.move"),
            after(
                &asked_first("files.move"),
                &[give("only", "replace", Input::Value(Value::YesNo(true)))],
            ),
            &test,
        ),
        (
            one_step("mail.move"),
            after(
                &one_step("mail.move"),
                &[replace(act("only", "notify.show"))],
            ),
            &test,
        ),
        (
            invoices(),
            after(&invoices(), &[move_to("tell", top(0))]),
            &test,
        ),
        (
            one_step("weather.today"),
            after(
                &one_step("weather.today"),
                &[add(top(1), act("again", "weather.today"))],
            ),
            &test,
        ),
        (filing.clone(), after(&filing, &[remove("ask")]), &test),
        (
            workflow(vec![wait("pause"), act("tell", "notify.show")]),
            workflow(vec![act("tell", "notify.show"), wait("pause")]),
            &test,
        ),
        (
            filing.clone(),
            after(&filing, &[add(top(1), wait("pause"))]),
            &test,
        ),
        (
            filing.clone(),
            after(&filing, &[move_to("ask", top(2))]),
            &test,
        ),
        (
            filing.clone(),
            asking(|ask| {
                ask.answer = AskKind::Choice {
                    options: vec!["Now".to_owned(), "Later".to_owned()],
                };
            }),
            &test,
        ),
        (
            filing.clone(),
            asking(|ask| {
                ask.who.push(sam());
                ask.expires_after_ms *= 2;
                ask.on_expiry = OnExpiry::Skip;
            }),
            &test,
        ),
        (
            filing.clone(),
            asking(|ask| ask.question = Template::plain("Is it raining?")),
            &test,
        ),
        (morning(), after(&morning(), &[remove("done")]), &test),
        (
            invoices(),
            changed(&invoices(), |after| {
                after.when = When::ByHand;
                after.limits.runs_per_day += 1;
                after.limits.overlap = Overlap::Queue;
                let Some(Step::If(large)) = after.steps.get_mut(1) else {
                    panic!("expected the If");
                };
                large.left = Reference::new("read", ["sender"]);
            }),
            &test,
        ),
    ];
    for (before, after, actions) in cases {
        found.extend(everything_new_is_said(&before, &after, actions));
        // Taken back, whatever that lets it do is said as well.
        everything_new_is_said(&after, &before, actions);
    }
    let mut kind = None;
    while let Some(next) = kind_after(kind) {
        assert!(found.contains(&next), "no case for {next:?}");
        kind = Some(next);
    }
}

#[test]
fn whatever_the_edits_everything_new_is_said() {
    let mut kinds = BTreeSet::new();
    for seed in 0..200_u64 {
        let start = random_workflow(seed, seed % 2 == 0);
        let mut rng = Seeded(seed ^ 0x5A1D);
        let mut next = 900;
        let mut definition = start.clone();
        for _ in 0..6 {
            let edit = random_edit(&definition, &mut rng, &mut next);
            let Ok(applied) = apply_edits(&definition, &[edit], &catalogue()) else {
                continue;
            };
            kinds.extend(everything_new_is_said(
                &definition,
                &applied.definition,
                &catalogue(),
            ));
            definition = applied.definition;
        }
        // All of them at once, and against what a person last agreed to.
        kinds.extend(everything_new_is_said(&start, &definition, &catalogue()));
        everything_new_is_said(&start, &definition, &ActionCatalogue::default());
    }
    assert!(kinds.len() > 12, "{kinds:?}");
}

#[test]
fn a_change_that_tightens_or_only_rewords_widens_nothing() {
    let filing = asked_first("mail.move");
    let Some(Step::If(large)) = invoices().find(&id("large")).cloned() else {
        panic!("expected the If");
    };
    let cases: Vec<(Definition, Vec<Edit>)> = vec![
        // Words, labels and layout.
        (invoices(), vec![rename("Another name")]),
        (
            invoices(),
            vec![Edit::Rename {
                title: None,
                description: Some("Said another way.".to_owned()),
            }],
        ),
        (
            invoices(),
            vec![
                Edit::SetLabel {
                    step: id("file"),
                    label: "Filing".to_owned(),
                },
                Edit::SetNote {
                    step: id("file"),
                    note: "Ask Sam".to_owned(),
                },
            ],
        ),
        (
            decorated(invoices()),
            vec![Edit::ClearNote { step: id("read") }],
        ),
        // What a step that stays on this computer is told to say.
        (
            invoices(),
            vec![give("tell", "message", text("A small one"))],
        ),
        // The words of a question.
        (
            filing.clone(),
            vec![replace(question("ask", |ask| {
                ask.question = Template::plain("File this one?");
            }))],
        ),
        // Lower limits, and skipping where runs used to queue.
        (
            invoices(),
            vec![Edit::SetLimits {
                limits: Limits {
                    max_steps: 5,
                    step_time_ms: 30_000,
                    run_time_ms: 3_600_000,
                    tries_per_step: 1,
                    overlap: Overlap::Skip,
                    queue_at_most: 0,
                    runs_per_day: 1,
                    budgets: Budgets {
                        calls_per_action: 1,
                        sends_per_run: 2,
                    },
                },
            }],
        ),
        // An added question, an added wait, an added stop at the end.
        (invoices(), vec![add(top(2), approval("sure"))]),
        (invoices(), vec![add(top(0), wait("pause"))]),
        (invoices(), vec![add(top(3), stop("end"))]),
        // A step that uses nothing new and stays on this computer.
        (invoices(), vec![add(top(1), act("told", "notify.show"))]),
        // A question made stricter.
        (
            filing.clone(),
            vec![replace(question("ask", |ask| {
                ask.expires_after_ms = 60_000;
            }))],
        ),
        (
            morning(),
            vec![replace(question("plan", |ask| {
                ask.question = Template::plain("It will rain. What should the family do?");
                ask.answer = AskKind::Choice {
                    options: vec!["Take an umbrella".to_owned(), "Stay in".to_owned()],
                };
                // Fewer people, less time, and no second round.
                ask.who = vec![Who::Me];
                ask.expires_after_ms = 3_600_000;
            }))],
        ),
        // Steps taken out.
        (invoices(), vec![remove("file")]),
        (invoices(), vec![remove("tell")]),
        (invoices(), vec![remove("tell"), remove("file")]),
        // A step moved further in runs in fewer cases, never more.
        (invoices(), vec![move_to("file", under("large", 1))]),
        // A step that only reads, and stays here, may run in other cases.
        (
            workflow(vec![
                branch("check", vec![wait("pause")], vec![]),
                wait("end"),
            ]),
            vec![move_to("pause", top(0))],
        ),
        // The same If, written out again.
        (invoices(), vec![replace(Step::If(large))]),
        // The same workflow: nothing at all.
        (invoices(), vec![]),
    ];
    for (definition, edits) in cases {
        assert_eq!(widens(&definition, &edits), [], "{edits:?}");
        for edit in &edits {
            if let Ok(alone) = edit_widens(&definition, edit, &catalogue()) {
                assert!(!alone, "{edit:?}");
            }
        }
    }
    // Skip to refuse, and a second round taken away, are stricter.
    let lax = applied(
        &filing,
        &replace(question("ask", |ask| ask.on_expiry = OnExpiry::Skip)),
    )
    .definition;
    assert_eq!(widens(&lax, &[replace(approval("ask"))]), []);
}

#[test]
fn one_edit_can_be_asked_whether_it_widens() {
    let catalogue = catalogue();
    let definition = invoices();
    assert_eq!(
        edit_widens(&definition, &rename("Another name"), &catalogue),
        Ok(false)
    );
    assert_eq!(
        edit_widens(&definition, &remove("approve"), &catalogue),
        Ok(true)
    );
    assert_eq!(
        edit_widens(
            &definition,
            &Edit::SetWhen { when: When::ByHand },
            &catalogue
        ),
        Ok(true)
    );
    // A refused edit changes nothing, and says why.
    let refusal = edit_widens(&definition, &remove("nobody"), &catalogue).unwrap_err();
    assert_eq!(refusal.kind, RefusalKind::NoSuchStep);
    // Undo is told what it widens too: lowering a limit and taking that back.
    let lowered = applied(
        &definition,
        &Edit::SetLimits {
            limits: Limits {
                runs_per_day: 1,
                ..definition.limits
            },
        },
    );
    assert_eq!(lowered.widens, []);
    let raised = apply_reverse(&lowered.definition, &lowered.reverse, &catalogue).unwrap();
    assert_eq!(
        raised.widens,
        [Widening {
            kind: WideningKind::LimitRaised,
            steps: Vec::new(),
            words: "Run up to 50 times in one day instead of 1.".to_owned(),
        }]
    );
}

// ---------------------------------------------------------------------------
// Size
// ---------------------------------------------------------------------------

/// A workflow one step short of the most Sovra allows, and as deep as it
/// allows.
fn almost_the_largest() -> Definition {
    let most = usize::try_from(MAX_STEPS).unwrap();
    let mut inside: Vec<Step> = (0..40)
        .map(|index| act(&format!("deep{index}"), "notify.show"))
        .collect();
    for level in (1..=MAX_DEPTH).rev() {
        let mut then = vec![wait(&format!("before{level}"))];
        then.push(branch(&format!("if{level}"), inside, vec![]));
        inside = then;
    }
    let mut steps = inside;
    let mut index = 0;
    while workflow(steps.clone()).outline().len() < most - 1 {
        steps.push(act(&format!("top{index}"), "weather.today"));
        index += 1;
    }
    let definition = decorated(Definition {
        limits: Limits {
            max_steps: MAX_STEPS,
            budgets: Budgets {
                calls_per_action: 100,
                sends_per_run: 100,
            },
            ..Limits::starter()
        },
        ..workflow(steps)
    });
    let rows = definition.outline();
    assert_eq!(rows.len(), most - 1);
    assert_eq!(rows.iter().map(|row| row.depth).max(), Some(MAX_DEPTH));
    definition
}

#[test]
fn the_largest_workflow_takes_an_edit_quickly() {
    let catalogue = catalogue();
    let definition = almost_the_largest();
    let most = usize::try_from(MAX_STEPS).unwrap();
    let edits = [
        add(under("if5", 20), act("one-more", "notify.show")),
        remove("if1"),
        move_to("if3", top(60)),
        move_to("top0", under("if5", 0)),
        replace(act("deep39", "weather.today")),
        give("deep0", "message", text("Changed")),
        Edit::SetNote {
            step: id("top3"),
            note: "A note".to_owned(),
        },
    ];
    for edit in &edits {
        // The best of a few goes, so another program busy at the same moment
        // does not fail this.
        let best = (0..5)
            .map(|_| {
                let started = Instant::now();
                let made = apply_edit(&definition, edit, &catalogue);
                let took = started.elapsed();
                assert!(made.is_ok(), "{edit:?}");
                took
            })
            .min()
            .unwrap();
        assert!(best < Duration::from_millis(250), "{edit:?} took {best:?}");
        there_and_back(&definition, std::slice::from_ref(edit));
    }
    // It is full after one more step.
    let full = applied(&definition, &edits[0]).definition;
    assert_eq!(full.outline().len(), most);
    assert_eq!(
        refused(&full, &[add(top(0), wait("too-many"))]).kind,
        RefusalKind::TooManySteps
    );
    // An edit refused for what the checker finds costs two readings of the
    // workflow, and is still quick.
    let started = Instant::now();
    let refusal = refused(&full, &[add(top(0), act("send", "message.send"))]);
    assert!(started.elapsed() < Duration::from_secs(1));
    assert_eq!(refusal.kind, RefusalKind::TooManySteps);
}

/// Every call after the question that goes is held to every old one, and each of those
/// comes after other questions.
#[test]
fn a_question_is_quickly_taken_out_of_a_workflow_that_asks_all_the_time() {
    let catalogue = catalogue();
    let pairs = usize::try_from(MAX_STEPS).unwrap() / 2;
    let steps = (0..pairs).flat_map(|index| {
        let does = act(&format!("do{index}"), "notify.show");
        [approval(&format!("ask{index}")), does]
    });
    let definition = Definition {
        limits: Limits {
            max_steps: MAX_STEPS,
            ..Limits::starter()
        },
        ..workflow(steps.collect())
    };
    let next = as_edited(&definition, &[remove("ask0")]).unwrap();
    let started = Instant::now();
    let found = widenings(&definition, &next, &catalogue);
    let took = started.elapsed();
    // It took fifteen seconds when each two were held to each other again and again.
    assert!(took < Duration::from_secs(6), "{took:?}");
    let [stops_asking] = &found[..] else {
        panic!("{found:?}");
    };
    assert_eq!(stops_asking.kind, WideningKind::QuestionRemoved);
}

/// The most there is to compare: the same call in every step, all of them past the question
/// they came after, or put into other ways, under names nobody knows.
#[test]
fn the_same_call_in_every_step_is_compared_quickly() {
    let most = usize::try_from(MAX_STEPS).unwrap() - 2;
    let calls = |name: &str, count: usize| -> Vec<Step> {
        let each = (0..count).map(|index| act(&format!("{name}{index}"), "weather.today"));
        each.collect()
    };
    let behind = |gates: Vec<Step>, name: &str| {
        let count = most - gates.len();
        workflow(gates.into_iter().chain(calls(name, count)).collect())
    };
    let ahead = |name: &str| {
        let mut steps = calls(name, most - 1);
        steps.push(approval("ask"));
        workflow(steps)
    };
    let in_ways = |name: &str| {
        let half = |side: &str| calls(&format!("{name}-{side}-"), most / 2);
        workflow(vec![
            approval("ask"),
            branch("check", half("yes"), half("no")),
        ])
    };
    let halfway = |ahead: usize, name: &str| {
        let mut steps = calls(name, most - 1);
        steps.insert(ahead, approval("ask"));
        workflow(steps)
    };
    let agreed = behind(vec![approval("ask")], "old");
    let cases = [
        ("the question moved behind them", ahead("old")),
        ("and they have new names", ahead("new")),
        ("only new names", behind(vec![approval("ask")], "new")),
        ("in both ways of an If", in_ways("new")),
        (
            "half of them ahead of the question",
            halfway(most / 2, "new"),
        ),
    ];
    for (case, now) in &cases {
        // One more ahead of it makes all of them look for another one.
        let one_more = halfway(most / 2 + 1, "new");
        for (before, after) in [(&agreed, now), (now, &agreed), (now, &one_more)] {
            let best = (0..3)
                .map(|_| {
                    let started = Instant::now();
                    widenings_and_words(before, after, &catalogue());
                    started.elapsed()
                })
                .min()
                .unwrap();
            assert!(best < Duration::from_secs(1), "{case} took {best:?}");
        }
    }
}

// What a step can come to run ahead of.
mod order;
mod walks;
