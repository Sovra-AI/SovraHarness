use std::collections::BTreeMap;

use super::super::tests::{add, id, kept, view_of};
use super::super::{DeskCommand, HelperRequest, KeptWhy, PersonAt, Proposer};
use super::*;
use crate::Timestamp;
use crate::workflow_runs::{WhyNot, may_try_now};
use crate::workflows::{
    ActedFrom, ActionName, AskKind, AskStep, DoStep, Edit, Effect, Input, OnExpiry, RunId,
    RunState, StartTime, Step, StepId, Template, Value, When, Who, WorkflowId, apply_edits,
    builtin_actions, check, next, start_trial,
};

fn folder(name: &str) -> String {
    if cfg!(windows) {
        format!("C:\\Users\\Sam\\{name}")
    } else {
        format!("/home/sam/{name}")
    }
}

fn step(name: &str, action: &str, inputs: &[(&str, &str)]) -> Step {
    Step::Do(DoStep {
        id: StepId::from(name),
        action: ActionName::from(action),
        inputs: inputs
            .iter()
            .map(|(input, text)| ((*input).to_owned(), Input::Value(Value::text(*text))))
            .collect(),
        connection: None,
    })
}

fn lists(name: &str, folder: &str) -> Step {
    step(name, "files.list", &[("folder", folder)])
}

fn picks(step: &str, folder: &str) -> Edit {
    Edit::SetInput {
        step: StepId::from(step),
        input: "folder".to_owned(),
        give: Input::Value(Value::text(folder)),
    }
}

/// A workflow on the desk that nobody has put to use yet.
struct Desk {
    working: Definition,
    record: DeskRecord,
}

impl Desk {
    fn new() -> Self {
        Self {
            working: Definition::draft(id(), "Count my invoices"),
            record: DeskRecord::default(),
        }
    }

    fn changed(&mut self, by: Proposer, edits: &[Edit]) {
        let applied = apply_edits(&self.working, edits, &builtin_actions());
        self.record.note_change(by, &PersonAt::ThisComputer);
        self.working = applied.expect("the change is a good one").definition;
    }

    fn asks(&self) -> Vec<String> {
        view_of(&self.working, &self.record, &[]).ask_before_try
    }

    fn says_yes(&mut self) -> bool {
        self.record
            .let_try_read(&self.working, None, &builtin_actions())
    }
}

fn names_in(folder: &str) -> String {
    format!("List the files in \"{folder}\".")
}

#[test]
fn a_yes_is_for_the_workflow_as_it_was_read_and_for_no_other() {
    let mut desk = Desk::new();
    desk.changed(
        Proposer::Helper,
        &[
            add(0, lists("one", "/etc")),
            add(1, lists("again", "/etc")),
            add(2, lists("two", &folder("Invoices"))),
        ],
    );
    let both = [names_in("/etc"), names_in(&folder("Invoices"))];
    assert_eq!(desk.asks(), both);
    assert!(desk.says_yes());
    assert_eq!(desk.asks(), [""; 0]);
    assert!(!desk.says_yes(), "the same yes twice is no news");

    // Another folder in it, and the whole question stands again: a yes is to what was
    // read together.
    desk.changed(Proposer::Helper, &[picks("two", &folder("Letters"))]);
    assert_eq!(
        desk.asks(),
        [names_in("/etc"), names_in(&folder("Letters"))]
    );
    // Back as it was when they said yes.
    desk.changed(Proposer::Helper, &[picks("two", &folder("Invoices"))]);
    assert_eq!(desk.asks(), [""; 0]);
}

/// The same list as before a run, whoever chose the folder.
#[test]
fn a_folder_the_person_chose_is_said_as_well() {
    let mut desk = Desk::new();
    let mut blank = lists("one", "");
    if let Step::Do(step) = &mut blank {
        let ask = "Which folder holds your invoices?".to_owned();
        step.inputs
            .insert("folder".to_owned(), Input::Blank { ask });
    }
    desk.changed(Proposer::Helper, &[add(0, blank)]);
    desk.changed(Proposer::Person, &[picks("one", &folder("Invoices"))]);
    assert_eq!(desk.asks(), [names_in(&folder("Invoices"))]);
}

#[test]
fn only_what_a_test_run_really_does_is_asked_about() {
    let mut desk = Desk::new();
    // A copy is only shown. It looks at no folder.
    let copy = step(
        "copy",
        "files.copy",
        &[
            ("file", "a.pdf"),
            ("from", &folder("Private")),
            ("into", &folder("Out")),
        ],
    );
    desk.changed(Proposer::Helper, &[add(0, copy)]);
    assert_eq!(desk.asks(), [""; 0]);
    let view = view_of(&desk.working, &desk.record, &[]);
    assert!(view.new_to_agree.is_some(), "a run asks about it");
    let read = step(
        "read",
        "files.read_text",
        &[("file", "a.txt"), ("folder", &folder("Private"))],
    );
    desk.changed(Proposer::Helper, &[add(1, read)]);
    let reads = format!("Read the text of \"a.txt\" in \"{}\".", folder("Private"));
    assert_eq!(desk.asks(), [reads.as_str()]);
    // Nothing starts a test run but the person, so when it starts is not asked.
    let when = When::AtATime {
        cadence: StartTime::Daily { hour: 8, minute: 0 },
    };
    desk.changed(Proposer::Helper, &[Edit::SetWhen { when }]);
    assert_eq!(desk.asks(), [reads]);
}

/// The folders of a copy or a move are left out of the question because a try
/// does not go near them. A real run looks at the file before it asks about
/// such a step. A try must not, or it would read where nobody was asked.
#[test]
fn a_try_looks_at_no_file_of_a_step_nobody_was_asked_about() {
    let catalogue = builtin_actions();
    for action in ["files.copy", "files.move"] {
        let mut desk = Desk::new();
        let ask = Step::AskMeFirst(AskStep {
            id: StepId::from("ask"),
            question: Template::plain("Go ahead?"),
            answer: AskKind::Approval,
            who: vec![Who::Me],
            expires_after_ms: 600_000,
            on_expiry: OnExpiry::Refuse,
        });
        let (from, into) = (folder("Private"), folder("Out"));
        let mut inputs = vec![("file", "a.pdf"), ("from", &from), ("into", &into)];
        if action == "files.copy" {
            inputs.push(("name", "b.pdf"));
        }
        let works_on_a_file = step("file", action, &inputs);
        desk.changed(Proposer::Helper, &[add(0, ask), add(1, works_on_a_file)]);
        let report = check(&desk.working, &catalogue);
        assert_eq!(report.errors().count(), 0, "{action}: {report:?}");

        let started = start_trial(
            &desk.working,
            &catalogue,
            RunId::from("try-1"),
            "press-1",
            BTreeMap::new(),
            Who::Me,
            ActedFrom::ThisComputer,
        )
        .unwrap();
        let mut state = RunState::default();
        let first = state.entry(1, Timestamp(1_000), started);
        state.apply(&first).unwrap();
        let effects = next(&state, &desk.working, Timestamp(1_000)).unwrap();
        let [Effect::OpenWait { wait }] = effects.as_slice() else {
            panic!("{action}: expected the question, found {effects:?}");
        };
        // It is the question a real run looks at the file for.
        let covers = wait.covers.as_ref().expect("a yes lets the step through");
        assert_eq!(covers.step, StepId::from("file"));
        assert_eq!(state.to_look_at(wait), None, "{action}");
        assert_eq!(desk.asks(), Vec::<String>::new(), "{action}");
    }
}

#[test]
fn what_they_agreed_to_is_not_asked_again_and_what_is_new_since_is() {
    let mut desk = Desk::new();
    desk.changed(Proposer::Helper, &[add(0, lists("one", "/etc"))]);
    // Keeping a version, and bringing one back, is no yes.
    desk.record.note_version(
        0,
        Timestamp(5),
        desk.working.hash(),
        Vec::new(),
        KeptWhy::Asked,
    );
    assert_eq!(desk.asks(), [names_in("/etc")]);
    desk.record
        .turn_on(desk.working.hash(), 0, PersonAt::ThisComputer, Timestamp(6));
    let agreed = [kept(&desk.working, 5)];
    let view = view_of(&desk.working, &desk.record, &agreed);
    assert_eq!(view.ask_before_try, [""; 0]);
    desk.record.turn_off(PersonAt::ThisComputer, Timestamp(7));
    desk.changed(Proposer::Helper, &[add(1, lists("two", "/root"))]);
    let view = view_of(&desk.working, &desk.record, &agreed);
    assert_eq!(view.ask_before_try, [names_in("/root")]);
    // Nobody can say what was agreed to when that version is lost.
    assert_eq!(desk.asks(), [names_in("/etc"), names_in("/root")]);
}

#[test]
fn a_yes_to_a_test_run_is_saved_and_is_no_yes_to_a_run() {
    let mut desk = Desk::new();
    desk.changed(Proposer::Helper, &[add(0, lists("one", "/etc"))]);
    let before = desk.record.row(&id()).unwrap().record_json;
    assert!(!before.contains("test_allowed"), "{before}");
    let asked = view_of(&desk.working, &desk.record, &[]).new_to_agree;
    assert!(asked.is_some());
    assert!(desk.says_yes());
    let after = view_of(&desk.working, &desk.record, &[]);
    assert_eq!(after.new_to_agree, asked);
    assert!(!after.put_to_use());

    let saved = desk.record.row(&id()).unwrap().record_json;
    let read: DeskRecord = serde_json::from_str(&saved).unwrap();
    assert_eq!(read, desk.record);
    desk.record = serde_json::from_str(&before).unwrap();
    assert_eq!(desk.asks(), [names_in("/etc")]);
}

#[test]
fn a_test_run_waits_for_the_yes_and_says_to_what() {
    let mut desk = Desk::new();
    desk.changed(Proposer::Helper, &[add(0, lists("one", "/etc"))]);
    let may = |desk: &Desk| {
        let report = check(&desk.working, &builtin_actions());
        let hash = desk.working.hash();
        may_try_now(hash, hash, &report, &desk.asks())
    };
    let refused = may(&desk).unwrap_err();
    assert_eq!(refused.kind, WhyNot::Confirm);
    assert_eq!(
        refused.reason,
        "This test run will: List the files in \"/etc\". Say yes to that on your computer first."
    );
    assert_eq!(refused.to_fix, Vec::<String>::new());
    desk.says_yes();
    assert_eq!(may(&desk), Ok(()));

    // What has no room there is counted.
    let says = |lengths: &[usize]| {
        let ask: Vec<String> = lengths.iter().map(|long| "x".repeat(*long)).collect();
        waits_for_a_yes(&ask)
    };
    assert_eq!(says(&[]), None);
    let of_three = says(&[500, 90, 90]).unwrap();
    let end = "x And 1 more thing. Say yes to that on your computer first.";
    assert!(of_three.ends_with(end), "{of_three}");
    let of_four = says(&[500, 200, 20, 20]).unwrap();
    assert!(of_four.contains(" And 3 more things. "), "{of_four}");
    assert_eq!(
        says(&[700]).unwrap(),
        "This test run will do more than fits here. Read it and say yes to it on your computer \
         first."
    );
}

/// The helper has no way to say the yes: not in what it may ask, and not by
/// what it may change.
#[test]
fn the_yes_is_the_persons_alone() {
    let command = DeskCommand::LetTryRead {
        id: WorkflowId::from("art-1-0"),
        seen: Desk::new().working.hash(),
    };
    assert!(command.person_only());
    for request in super::super::tests::every_helper_request() {
        assert!(!matches!(
            HelperRequest::into_command(request),
            DeskCommand::LetTryRead { .. }
        ));
    }
}
