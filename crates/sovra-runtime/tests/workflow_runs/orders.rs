//! A workflow an earlier Sovra put to use, in which a file says what the AI is to do. It
//! opens and says what to put right, and until then the AI is not asked.

use sovra_core::artifacts::Artifact;
use sovra_core::workflow_desk::{DESK_RECORD, DeskRecord, saved_text};
use sovra_core::workflows::Reference;

use super::set_times::{AT_8, computer};
use super::*;

const PUT_RIGHT: &str = "Put that in \"Text to read\", and write in \"Question\" what you want to \
                         know from it.";

fn from_the_file() -> Input {
    Input::From(Reference::new("read", ["text"]))
}

/// Reads a file, asks the AI about it and says what it answered.
fn asks_about_a_file() -> Vec<Step> {
    vec![
        read_a_file("read"),
        Step::Do(DoStep {
            id: StepId::from("does"),
            action: ActionName::from("ai.answer"),
            connection: None,
            inputs: [
                (
                    "question".to_owned(),
                    Input::Value(Value::text("What is on it?")),
                ),
                ("text".to_owned(), from_the_file()),
            ]
            .into(),
        }),
        say("say", "Done"),
    ]
}

/// The workflow as a Sovra from before the rule could have saved it, in use as it is: the
/// file's own text is what the AI is to do.
fn as_an_earlier_sovra_kept_it(computer: &Computer, id: &WorkflowId) {
    let told = |text: &str| {
        let mut definition = Definition::from_json(text).expect("it is a workflow");
        for step in &mut definition.steps {
            if let Step::Do(step) = step
                && step.id == StepId::from("does")
            {
                step.inputs.insert("question".to_owned(), from_the_file());
            }
        }
        definition
    };
    let (_, saved) = computer.saved.as_ref().expect("workflows are kept");
    let work = async {
        let artifacts = saved.list_artifacts().await.expect("the test's disk");
        let mut artifact: Artifact = artifacts
            .into_iter()
            .find(|artifact| artifact.id == id.as_str())
            .expect("the workflow is saved");
        let now = told(&artifact.content);
        artifact.content = saved_text(&now).expect("it is written down");
        for version in &mut artifact.versions {
            version.content = saved_text(&told(&version.content)).expect("it is written down");
        }
        let record = saved.record(DESK_RECORD, id.as_str()).await;
        let record = record.expect("the test's disk").expect("it has a record");
        let mut desk = DeskRecord::from_json(&record).expect("the record is read");
        desk.in_use.as_mut().expect("it is in use").hash = now.hash();
        let before = desk.revision;
        desk.revision += 1;
        let row = desk.row(id).expect("the record is written");
        saved.save_artifact(&artifact).await.expect("it is saved");
        saved.save_record(&row, before).await.expect("it is saved");
    };
    tokio::runtime::Builder::new_current_thread()
        .build()
        .expect("a place to wait")
        .block_on(work);
}

fn asked_the_ai(computer: &Computer) -> Vec<Option<Value>> {
    let calls = computer.script.calls().into_iter();
    calls
        .filter(|call| call.action == "ai.answer")
        .map(|call| call.inputs.get("question").cloned())
        .collect()
}

#[test]
fn a_workflow_in_use_that_lets_a_file_tell_the_ai_what_to_do_runs_only_once_put_right() {
    let computer = Computer::that_keeps_workflows();
    let mut screen = computer.start();
    let made = screen.build("What is on it", asks_about_a_file());
    screen.put_to_use(&made);
    screen.close();
    as_an_earlier_sovra_kept_it(&computer, &made.id);

    let mut screen = computer.start();
    let kept = opened(&mut screen, &made.id);
    assert!(!kept.changes_not_in_use, "it is in use as it is");
    let faults: Vec<&str> = kept
        .report
        .errors()
        .map(|finding| finding.message.as_str())
        .collect();
    assert_eq!(
        faults,
        [format!(
            "Step 2 gives the AI something from a file, a folder or an app as its \"Question\". \
             {PUT_RIGHT}"
        )]
    );
    screen.press(&kept, "press-1");
    let refused = screen.refusal();
    assert_eq!(refused.kind, WhyNot::NotReady);
    assert!(
        refused.reason.contains(PUT_RIGHT)
            || refused.to_fix.iter().any(|one| one.contains(PUT_RIGHT)),
        "{refused:?}"
    );
    not_tried(&mut screen, &kept, "press-2");
    assert_eq!(computer.disk.runs(), []);
    assert_eq!(asked_the_ai(&computer), []);

    // The person does what it says, and it runs.
    let right = screen.change(
        &kept.id,
        vec![Edit::SetInput {
            step: "does".into(),
            input: "question".into(),
            give: Input::Value(Value::text("What shall I buy?")),
        }],
    );
    assert!(right.report.is_ready());
    let used = screen.put_to_use(&right);
    let run = screen.started(&used, "press-3");
    screen.ended(&run);
    assert_eq!(
        asked_the_ai(&computer),
        [Some(Value::text("What shall I buy?"))]
    );
    screen.close();
}

#[test]
fn one_that_is_on_does_not_start_at_its_time_and_the_list_of_runs_says_so() {
    let (computer, hands) = computer();
    let mut screen = computer.start();
    let on = screen.timed("What is on it", AT_8, asks_about_a_file());
    screen.first(&on.id);
    screen.close();
    as_an_earlier_sovra_kept_it(&computer, &on.id);

    let mut screen = computer.start();
    let first = screen.first(&on.id);
    hands.set(first);
    let not_run = screen.did_not_start(&on.id, 1);
    assert_eq!(
        not_run,
        [(
            first,
            "Sovra could not start it. Run it by hand to see why.".to_owned()
        )]
    );
    assert_eq!(computer.disk.runs(), []);
    assert_eq!(asked_the_ai(&computer), []);
    screen.close();
}
