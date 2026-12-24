//! Workflows the step list and step editor tests share.
//!
//! Every one is built the way a person builds one: an empty draft, then
//! checked edits against the built-in actions. Nothing here is a hand-written
//! file, so a change to how a workflow is stored cannot leave these behind.

#![allow(
    clippy::unwrap_used,
    reason = "a fixture the engine refuses must fail the test loudly"
)]

use sovra_core::LocalZone;
use sovra_core::workflows::{
    ActionCatalogue, AskKind, AskStep, BuiltinAction, Comparison, Definition, DoStep, Edit,
    FlowScene, IfStep, Input, OnExpiry, Reference, Report, Sentence, SequenceRef, Slot, Step,
    StepId, StopStep, Template, Value, WaitFor, WaitStep, Who, WorkflowId, apply_edits,
    builtin_actions, check, layout, sentences,
};

pub(super) const INBOX: &str = "/home/sam/Inbox";
pub(super) const PAID: &str = "/home/sam/Paid";

pub(super) fn catalogue() -> ActionCatalogue {
    builtin_actions()
}

pub(super) fn step(name: &str) -> StepId {
    StepId::from(name)
}

pub(super) fn text(words: &str) -> Input {
    Input::Value(Value::text(words))
}

pub(super) fn blank(ask: &str) -> Input {
    Input::Blank {
        ask: ask.to_owned(),
    }
}

pub(super) fn act(id: &str, action: BuiltinAction, inputs: &[(&str, Input)]) -> Step {
    Step::Do(DoStep {
        id: step(id),
        action: action.action_name(),
        connection: None,
        inputs: inputs
            .iter()
            .map(|(name, input)| ((*name).to_owned(), input.clone()))
            .collect(),
    })
}

pub(super) fn say(id: &str, words: &str) -> Step {
    act(id, BuiltinAction::ChatSay, &[("text", text(words))])
}

pub(super) fn ask(id: &str, question: &str) -> Step {
    Step::AskMeFirst(AskStep {
        id: step(id),
        question: Template::plain(question),
        answer: AskKind::Approval,
        who: vec![Who::Me],
        expires_after_ms: 600_000,
        on_expiry: OnExpiry::Refuse,
    })
}

pub(super) fn branch(id: &str, left: Reference, then: Vec<Step>, otherwise: Vec<Step>) -> Step {
    Step::If(IfStep {
        id: step(id),
        left,
        test: Comparison::IsEmpty,
        then,
        otherwise,
    })
}

/// A workflow made of `steps`, each added to the end by a checked edit.
pub(super) fn built(steps: Vec<Step>) -> Definition {
    let edits: Vec<Edit> = steps
        .into_iter()
        .enumerate()
        .map(|(index, step)| Edit::AddStep {
            at: Slot::new(SequenceRef::Top, index),
            step,
        })
        .collect();
    let draft = Definition::draft(WorkflowId::from("sample"), "Sample");
    if edits.is_empty() {
        return draft;
    }
    apply_edits(&draft, &edits, &catalogue())
        .unwrap()
        .definition
}

/// `definition` after `edits`, which the engine must accept.
pub(super) fn after(definition: &Definition, edits: &[Edit]) -> Definition {
    apply_edits(definition, edits, &catalogue())
        .unwrap()
        .definition
}

/// One of everything.
///
/// In reading order: `list` (1) lists a folder, `read` (2) reads a file and
/// is missing its file name, `check` (3) is an **If** on how many files were
/// listed, with `sure` (3.1) and `move` (3.2, which replaces and so cannot be
/// undone) under Then and `tell` (3.3, with a blank) under Otherwise, then
/// `pause` (4) waits and `end` (5) stops.
pub(super) fn family() -> Definition {
    built(vec![
        act(
            "list",
            BuiltinAction::FilesList,
            &[("folder", text(INBOX)), ("ending", text(".pdf"))],
        ),
        act(
            "read",
            BuiltinAction::FilesReadText,
            &[("folder", text(INBOX))],
        ),
        Step::If(IfStep {
            id: step("check"),
            left: Reference::new("list", ["count"]),
            test: Comparison::IsMoreThan {
                value: Input::Value(Value::number(3)),
            },
            then: vec![
                ask("sure", "Move the invoice into Paid?"),
                act(
                    "move",
                    BuiltinAction::FilesMove,
                    &[
                        ("file", text("invoice.pdf")),
                        ("from", text(INBOX)),
                        ("into", text(PAID)),
                        ("replace", Input::Value(Value::YesNo(true))),
                    ],
                ),
            ],
            otherwise: vec![act(
                "tell",
                BuiltinAction::ChatSay,
                &[("text", blank("What should it say?"))],
            )],
        }),
        Step::Wait(WaitStep {
            id: step("pause"),
            wait: WaitFor::Duration { ms: 600_000 },
        }),
        Step::Stop(StopStep {
            id: step("end"),
            message: Template::plain("All done"),
        }),
    ])
}

/// Three steps, the middle one an **If** with nothing under Otherwise:
/// `first` (1), `check` (2) with `inside` (2.1) under Then, and `last` (3).
pub(super) fn with_an_empty_branch() -> Definition {
    built(vec![
        act(
            "first",
            BuiltinAction::NoteSave,
            &[("title", text("Found")), ("text", text("Something"))],
        ),
        branch(
            "check",
            Reference::new("first", ["note"]),
            vec![say("inside", "It was there")],
            Vec::new(),
        ),
        say("last", "Finished"),
    ])
}

/// The largest workflow Sovra accepts: 200 steps, a fifth of them an **If**.
/// Each group is `a` (a note), `if` on that note, `b` and `c` under Then and
/// `d` under Otherwise.
pub(super) fn largest() -> Definition {
    built(
        (0..40)
            .flat_map(|group| {
                [
                    act(
                        &format!("a{group}"),
                        BuiltinAction::NoteSave,
                        &[
                            ("title", text("Found")),
                            ("text", text("Write down what was found")),
                        ],
                    ),
                    branch(
                        &format!("if{group}"),
                        Reference::new(&format!("a{group}"), ["note"]),
                        vec![
                            say(&format!("b{group}"), "Keep the first copy"),
                            say(&format!("c{group}"), "Keep the second copy"),
                        ],
                        vec![say(&format!("d{group}"), "Say there was nothing")],
                    ),
                ]
            })
            .collect(),
    )
}

/// A workflow for choosing earlier results from.
///
/// In reading order: `list` (1) lists a folder, `read` (2) reads a file,
/// `check` (3) is an **If** on how many files were listed with `inner` (3.1,
/// a note) under Then, `sure` (4) asks yes or no, `mv` (5) moves a file
/// directly after that question, and `say` (6) says a line.
pub(super) fn pipeline() -> Definition {
    built(vec![
        act("list", BuiltinAction::FilesList, &[("folder", text(INBOX))]),
        act(
            "read",
            BuiltinAction::FilesReadText,
            &[("file", text("notes.txt")), ("folder", text(INBOX))],
        ),
        Step::If(IfStep {
            id: step("check"),
            left: Reference::new("list", ["count"]),
            test: Comparison::IsMoreThan {
                value: Input::Value(Value::number(3)),
            },
            then: vec![act(
                "inner",
                BuiltinAction::NoteSave,
                &[("title", text("Many")), ("text", text("There were many"))],
            )],
            otherwise: Vec::new(),
        }),
        ask("sure", "Move the invoice into Paid?"),
        act(
            "mv",
            BuiltinAction::FilesMove,
            &[
                ("file", text("invoice.pdf")),
                ("from", text(INBOX)),
                ("into", text(PAID)),
            ],
        ),
        say("say", "Done for today"),
    ])
}

/// A question between two lines: `before` (1), `quest` (2), `after` (3).
pub(super) fn with_a_question() -> Definition {
    built(vec![
        say("before", "Starting"),
        ask("quest", "Carry on?"),
        say("after", "Carried on"),
    ])
}

/// Everything a view of `definition` is given.
pub(super) struct Shown {
    pub(super) definition: Definition,
    pub(super) sentences: Vec<Sentence>,
    pub(super) report: Report,
    pub(super) scene: FlowScene,
}

pub(super) fn shown(definition: &Definition) -> Shown {
    let (catalogue, zone) = (catalogue(), LocalZone::utc());
    Shown {
        definition: definition.clone(),
        sentences: sentences(definition, &catalogue, &zone),
        report: check(definition, &catalogue),
        scene: layout(definition, &catalogue, &zone),
    }
}

impl Shown {
    /// The position in the scene's drop targets of the gap at `slot`.
    pub(super) fn target(&self, slot: &Slot) -> usize {
        self.scene
            .drop_targets
            .iter()
            .position(|target| target.slot == *slot)
            .unwrap()
    }

    /// What the scene calls the gap at `slot`.
    pub(super) fn name(&self, slot: &Slot) -> &str {
        &self.scene.drop_targets[self.target(slot)].name
    }
}
