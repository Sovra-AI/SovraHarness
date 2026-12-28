use super::super::tests::{add, id, kept, view_of};
use super::super::{DeskCommand, HelperRequest, KeptWhy, PersonAt, Proposer};
use super::*;
use crate::Timestamp;
use crate::workflow_runs::{WhyNot, may_try_now};
use crate::workflows::{
    ActedFrom, ActionName, AskKind, AskStep, DoStep, Edit, Effect, OnExpiry, RunId, RunState,
    Template, Who, WorkflowId, apply_edits, builtin_actions, check, next, start_trial,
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

/// A workflow on the desk, changed by one or the other.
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

    /// As the desk does it: who changed it, and what the person chose.
    fn changed(&mut self, by: Proposer, edits: &[Edit]) {
        let catalogue = builtin_actions();
        let after = apply_edits(&self.working, edits, &catalogue)
            .expect("the change is a good one")
            .definition;
        if by == Proposer::Person {
            self.record
                .note_folders_chosen(&self.working, &after, &catalogue);
        }
        self.record.note_change(by, &PersonAt::ThisComputer);
        self.working = after;
    }

    fn helper(&mut self, edits: &[Edit]) {
        self.changed(Proposer::Helper, edits);
    }

    fn person(&mut self, edits: &[Edit]) {
        self.changed(Proposer::Person, edits);
    }

    fn asks(&self) -> Vec<String> {
        let view = view_of(&self.working, &self.record, &[]);
        let catalogue = builtin_actions();
        assert_eq!(
            view.ask_before_try,
            self.record.folders_to_ask(&self.working, None, &catalogue)
        );
        view.ask_before_try
    }

    fn says_yes(&mut self) -> bool {
        self.record
            .let_try_read(&self.working, None, &builtin_actions())
    }
}

#[test]
fn a_folder_the_helper_chose_is_asked_about_once_and_another_one_again() {
    let mut desk = Desk::new();
    desk.helper(&[
        add(0, lists("one", "/etc")),
        add(1, lists("again", "/etc")),
        add(2, lists("two", &folder("Invoices"))),
    ]);
    assert_eq!(desk.asks(), ["/etc".to_owned(), folder("Invoices")]);
    assert!(desk.says_yes());
    assert_eq!(desk.asks(), Vec::<String>::new());
    assert!(!desk.says_yes(), "the same yes twice is no news");

    // What the helper then changes elsewhere is not asked about, and the same
    // folder in another step is not either.
    desk.helper(&[
        Edit::Rename {
            title: Some("Look around".to_owned()),
            description: None,
        },
        add(3, lists("three", "/etc")),
    ]);
    assert_eq!(desk.asks(), Vec::<String>::new());

    // Another folder is another question, and only that one.
    desk.helper(&[picks("two", &folder("Letters"))]);
    assert_eq!(desk.asks(), [folder("Letters")]);
    assert!(desk.says_yes());
    // Back to one that was agreed to.
    desk.helper(&[picks("two", &folder("Invoices"))]);
    assert_eq!(desk.asks(), Vec::<String>::new());
}

#[test]
fn a_folder_the_person_chose_is_never_asked_about_and_one_they_left_alone_is() {
    // The helper asks which folder, and the person picks it.
    let mut desk = Desk::new();
    let blank = Step::Do(DoStep {
        id: StepId::from("one"),
        action: ActionName::from("files.list"),
        inputs: [(
            "folder".to_owned(),
            Input::Blank {
                ask: "Which folder holds your invoices?".to_owned(),
            },
        )]
        .into(),
        connection: None,
    });
    desk.helper(&[add(0, blank)]);
    assert_eq!(desk.asks(), Vec::<String>::new(), "nothing is chosen yet");
    desk.person(&[picks("one", &folder("Invoices"))]);
    assert_eq!(desk.asks(), Vec::<String>::new());

    // The helper adds a step with a folder of its own. The person changes
    // something else of it: that is no yes to the folder.
    desk.helper(&[add(1, lists("two", "/etc"))]);
    assert_eq!(desk.asks(), ["/etc"]);
    desk.person(&[
        Edit::Rename {
            title: Some("Mine".to_owned()),
            description: None,
        },
        Edit::SetLabel {
            step: StepId::from("two"),
            label: "Look".to_owned(),
        },
        Edit::ReplaceStep {
            step: StepId::from("two"),
            with: step(
                "two",
                "files.list",
                &[("folder", "/etc"), ("ending", ".pdf")],
            ),
        },
    ]);
    assert_eq!(desk.asks(), ["/etc"]);

    // A step of their own that names the very same folder is.
    desk.person(&[add(2, lists("three", "/etc"))]);
    assert_eq!(desk.asks(), Vec::<String>::new());
}

#[test]
fn only_what_a_try_really_reads_is_asked_about() {
    let mut desk = Desk::new();
    // A copy is only shown in a try. It looks at no folder.
    desk.helper(&[add(
        0,
        step(
            "copy",
            "files.copy",
            &[
                ("file", "a.pdf"),
                ("from", &folder("Private")),
                ("into", &folder("Out")),
            ],
        ),
    )]);
    assert_eq!(desk.asks(), Vec::<String>::new());
    // Inside an If it is read as well, when the run gets there.
    desk.helper(&[add(
        1,
        step(
            "read",
            "files.read_text",
            &[("file", "a.txt"), ("folder", &folder("Private"))],
        ),
    )]);
    assert_eq!(desk.asks(), [folder("Private")]);

    // Every action that a try carries out names its folder by the rule this
    // reads, or reads nothing on the disk.
    let catalogue = builtin_actions();
    for name in catalogue.names() {
        let spec = catalogue.get(name).unwrap();
        if !may_be_a_real_look(spec) {
            continue;
        }
        let folders = spec
            .places()
            .filter(|(input, _)| spec.inputs[*input].rule == Some(TextRule::FolderLocation))
            .count();
        assert_eq!(
            folders,
            spec.places().count(),
            "{name:?} names another place"
        );
        assert!(
            folders > 0,
            "{name:?} reads something nobody is asked about"
        );
    }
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
        desk.helper(&[add(0, ask), add(1, works_on_a_file)]);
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
fn nothing_is_asked_about_what_the_person_made_or_said_yes_to_and_more_is() {
    let mut own = Desk::new();
    own.person(&[add(0, lists("one", "/etc"))]);
    assert_eq!(own.asks(), Vec::<String>::new());

    let mut desk = Desk::new();
    desk.helper(&[add(0, lists("one", "/etc"))]);
    // Keeping a version, and bringing one back, is no yes.
    desk.record.note_version(
        0,
        Timestamp(5),
        desk.working.hash(),
        Vec::new(),
        KeptWhy::Asked,
    );
    assert_eq!(desk.asks(), ["/etc"]);
    desk.record
        .turn_on(desk.working.hash(), 0, PersonAt::ThisComputer, Timestamp(6));
    let view = view_of(&desk.working, &desk.record, &[kept(&desk.working, 5)]);
    assert_eq!(view.ask_before_try, Vec::<String>::new());
    desk.record.turn_off(PersonAt::ThisComputer, Timestamp(7));
    // The helper changes it on without asking, now that it is not on. Another
    // folder is one nobody said yes to, whatever they agreed to before.
    let agreed = [kept(&desk.working, 5)];
    desk.helper(&[add(1, lists("two", "/root"))]);
    let view = view_of(&desk.working, &desk.record, &agreed);
    assert_eq!(view.ask_before_try, ["/root"]);
    // Nobody can say what was agreed to when that version is lost.
    assert_eq!(desk.asks(), ["/etc", "/root"]);
}

#[test]
fn a_yes_is_saved_and_an_older_record_has_none() {
    let mut desk = Desk::new();
    desk.helper(&[add(0, lists("one", "/etc"))]);
    let before = desk.record.row(&id()).unwrap().record_json;
    assert!(!before.contains("folders_known"), "{before}");
    assert!(desk.says_yes());
    let saved = desk.record.row(&id()).unwrap().record_json;
    let read: DeskRecord = serde_json::from_str(&saved).unwrap();
    assert_eq!(read, desk.record);
    assert_eq!(
        read.folders_to_ask(&desk.working, None, &builtin_actions()),
        [""; 0]
    );
    let older: DeskRecord = serde_json::from_str(&before).unwrap();
    assert_eq!(
        older.folders_to_ask(&desk.working, None, &builtin_actions()),
        ["/etc"]
    );
}

#[test]
fn a_try_waits_for_the_yes_and_says_which_folder() {
    let mut desk = Desk::new();
    desk.helper(&[add(0, lists("one", "/etc"))]);
    let may = |desk: &Desk| {
        let report = check(&desk.working, &builtin_actions());
        let hash = desk.working.hash();
        may_try_now(hash, hash, &report, &desk.asks())
    };
    let refused = may(&desk).unwrap_err();
    assert_eq!(refused.kind, WhyNot::Confirm);
    assert_eq!(
        refused.reason,
        "Sovra's helper chose a folder this reads: \"/etc\". Try it on your computer first."
    );
    assert_eq!(refused.to_fix, Vec::<String>::new());
    desk.says_yes();
    assert_eq!(may(&desk), Ok(()));

    // More than one, and one that has no room in a sentence.
    let long = folder(&"a".repeat(MAX_FOLDER_IN_A_SENTENCE));
    let says = |folders: &[&str]| {
        let folders: Vec<String> = folders.iter().map(|one| (*one).to_owned()).collect();
        waits_for_a_yes(&folders)
    };
    assert_eq!(says(&[]), None);
    assert_eq!(
        says(&["/etc", "/var"]).unwrap(),
        "Sovra's helper chose 2 folders this reads, \"/etc\" among them. Try it on your \
         computer first."
    );
    assert_eq!(
        says(&[&long]).unwrap(),
        "Sovra's helper chose a folder this reads. Try it on your computer first."
    );
    assert_eq!(
        says(&["/home/sam/\u{202e}gpj", "/var"]).unwrap(),
        "Sovra's helper chose 2 folders this reads. Try it on your computer first."
    );
}

#[test]
fn only_so_many_folders_are_remembered_and_never_fewer_than_are_asked_about() {
    let mut desk = Desk::new();
    desk.record.folders_known = (0..MAX_FOLDERS_KNOWN)
        .map(|at| folder(&format!("Old {at}")))
        .collect();
    desk.helper(&[
        add(0, lists("kept", &folder("Old 0"))),
        add(1, lists("one", "/etc")),
    ]);
    assert!(desk.says_yes());
    assert_eq!(desk.record.folders_known.len(), MAX_FOLDERS_KNOWN);
    assert_eq!(desk.asks(), Vec::<String>::new());
    assert!(!desk.record.folders_known.contains(&folder("Old 1")));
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
