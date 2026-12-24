//! The first actions a **Do** step can use, declared as data.
//!
//! The set is small on purpose. Every action here stays on this computer and
//! none can do lasting harm: nothing is sent to anyone, no program is run and
//! nothing is deleted for good. The gate that judges sending and content from
//! outside is a later piece, and actions that need it wait for it.
//!
//! This file only says what each action is. Carrying one out is the work of
//! an [`ActionRunner`](super::ActionRunner) in the runtime, and three rules
//! bind every runner of the file actions, so that no file name can talk one
//! out of its folder:
//!
//! - **A folder is one the person chose, named by its name.** A folder input
//!   holds the name of a folder the person added to Sovra, never a path. The
//!   runner looks that name up in the person's own list and takes the place
//!   on disk from the list. No folder of that name, or more than one, is
//!   "did not happen".
//! - **A file is one name directly inside that folder.** The runner checks
//!   the name again with [`TextRule::FileName`], opens it from the folder
//!   itself and never by gluing text into a path, and follows no link: a name
//!   that is a link, or that turns out to sit anywhere but directly inside
//!   the chosen folder, is refused. It checks what it opened, not what it
//!   looked at a moment earlier.
//! - **Nothing is ever written over.** A copy, a move and a new folder are
//!   made so that they fail when the name is taken, in one step and not by
//!   looking first. Only a move that was told to replace may replace, and
//!   that call is final.

use std::collections::BTreeMap;

use super::definition::{Shape, Value};
use super::effects::{
    ActionCatalogue, ActionName, ActionSpec, CallTest, EffectClass, InputSpec, Phrase,
    StricterCall, TextRule, UndoDeclaration, UndoSource,
};

/// The most files `files.list` gives back. A folder with more is listed up to
/// here in the order of the names, and the result says it was shortened. Five
/// hundred of the longest names a disk allows still fit in one step's result.
pub const MAX_FILES_LISTED: usize = 500;

/// The most of a file `files.read_text` gives back, in bytes of text. A
/// longer file is read up to here, ending on a whole character, and the
/// result says it was shortened.
pub const MAX_TEXT_READ_BYTES: usize = 128 * 1024;

const NOTIFICATIONS: &str = "notifications on this computer";
const CHAT: &str = "this workflow's chat";
const NOTES: &str = "notes in your Artifacts";
const FILES: &str = "files in folders you chose";

/// Every built-in action. A runner matches on this, so the compiler lists
/// each place to change when one is added.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum BuiltinAction {
    NotifyShow,
    ChatSay,
    NoteSave,
    /// The undo of [`Self::NoteSave`]. Not offered as a step.
    NoteRemove,
    FilesList,
    FilesReadText,
    FilesCopy,
    /// The undo of [`Self::FilesCopy`]. Not offered as a step.
    FilesRemoveCopy,
    FilesMove,
    /// The undo of [`Self::FilesMove`]. Not offered as a step.
    FilesMoveBack,
    FilesMakeFolder,
}

/// An action a person may pick for a **Do** step, with the words a picker
/// shows and a model is told.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PickableAction {
    pub action: BuiltinAction,
    /// A few words: "Move a file".
    pub title: &'static str,
    /// One line on what it does and what it will not do.
    pub description: &'static str,
}

impl BuiltinAction {
    /// Every built-in action, in the order a picker shows them, each undo
    /// directly after the action it puts back.
    pub const ALL: [Self; 11] = [
        Self::NotifyShow,
        Self::ChatSay,
        Self::NoteSave,
        Self::NoteRemove,
        Self::FilesList,
        Self::FilesReadText,
        Self::FilesCopy,
        Self::FilesRemoveCopy,
        Self::FilesMove,
        Self::FilesMoveBack,
        Self::FilesMakeFolder,
    ];

    /// The name a workflow is saved with. It never changes: a saved workflow
    /// names its actions by it, and so does a run's history.
    pub const fn name(self) -> &'static str {
        match self {
            Self::NotifyShow => "notify.show",
            Self::ChatSay => "chat.say",
            Self::NoteSave => "note.save",
            Self::NoteRemove => "note.remove",
            Self::FilesList => "files.list",
            Self::FilesReadText => "files.read_text",
            Self::FilesCopy => "files.copy",
            Self::FilesRemoveCopy => "files.remove_copy",
            Self::FilesMove => "files.move",
            Self::FilesMoveBack => "files.move_back",
            Self::FilesMakeFolder => "files.make_folder",
        }
    }

    pub fn action_name(self) -> ActionName {
        ActionName::from(self.name())
    }

    /// The built-in action called `name`, when there is one.
    pub fn named(name: &ActionName) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|action| action.name() == name.as_str())
    }

    /// The words for a picker, or `None` for an action that exists only to
    /// put another one back. Such an action is never offered as a step: it
    /// is given what its step recorded and would have nothing to work on.
    pub const fn pick(self) -> Option<PickableAction> {
        let (title, description) = match self {
            Self::NotifyShow => (
                "Show a notification",
                "Shows a short message in Sovra's notifications on this computer.",
            ),
            Self::ChatSay => (
                "Say something in the chat",
                "Writes a line into this workflow's own chat, so you can see what it found or did.",
            ),
            Self::NoteSave => (
                "Save a note",
                "Saves text as a note you can find later under Artifacts.",
            ),
            Self::FilesList => (
                "List the files in a folder",
                "Looks in a folder you chose and gives back its files, with each one's name, \
                 size and when it last changed.",
            ),
            Self::FilesReadText => (
                "Read a text file",
                "Reads the words in a text file in a folder you chose.",
            ),
            Self::FilesCopy => (
                "Copy a file",
                "Copies a file into a folder you chose, under a name you give. It never replaces \
                 a file that is already there.",
            ),
            Self::FilesMove => (
                "Move a file",
                "Moves a file from one folder you chose into another. Replacing a file that is \
                 already there cannot be undone, so Sovra asks you first.",
            ),
            Self::FilesMakeFolder => (
                "Make a folder",
                "Makes a new folder inside a folder you chose, if it is not there already.",
            ),
            Self::NoteRemove | Self::FilesRemoveCopy | Self::FilesMoveBack => return None,
        };
        Some(PickableAction {
            action: self,
            title,
            description,
        })
    }

    /// What this action declares about itself.
    pub fn spec(self) -> ActionSpec {
        match self {
            // The call's key is the notification's own key, so a second
            // delivery replaces the first and the person sees one.
            Self::NotifyShow => ActionSpec {
                inputs: inputs([("title", text()), ("text", text())]),
                ..local(
                    self,
                    EffectClass::RepeatSafe,
                    NOTIFICATIONS,
                    vec![
                        words("show a notification called"),
                        input("title"),
                        words("saying"),
                        input("text"),
                    ],
                )
            },
            // The line is kept under the call's key, so it appears once.
            Self::ChatSay => ActionSpec {
                inputs: inputs([("text", text())]),
                ..local(
                    self,
                    EffectClass::RepeatSafe,
                    CHAT,
                    vec![
                        words("say"),
                        input("text"),
                        words("in this workflow's chat"),
                    ],
                )
            },
            // Gives back `note`, the name Sovra keeps the note under, which
            // is all its undo needs.
            Self::NoteSave => ActionSpec {
                inputs: inputs([("title", text()), ("text", text())]),
                output: shapes([("note", Shape::Text)]),
                undo: Some(undo(Self::NoteRemove, [("note", from_result("note"))])),
                ..local(
                    self,
                    EffectClass::CanBeUndone,
                    NOTES,
                    vec![
                        words("save a note called"),
                        input("title"),
                        words("with the text"),
                        input("text"),
                    ],
                )
            },
            // A soft delete: the note leaves Artifacts and is not destroyed.
            // The runner removes it only when the note's own record says this
            // run saved it. A note that is already gone counts as removed.
            Self::NoteRemove => ActionSpec {
                inputs: inputs([("note", text())]),
                ..local(
                    self,
                    EffectClass::RepeatSafe,
                    NOTES,
                    vec![words("remove the note"), input("note")],
                )
            },
            // Plain files directly inside the folder, in the order of their
            // names: no folders, no links, nothing from further in. `ending`
            // keeps only names that end with it, capitals and small letters
            // counting as the same, and is compared as written: it is never a
            // pattern. `count` is how many matched in all, `files` holds at
            // most [`MAX_FILES_LISTED`] of them, and `shortened` says whether
            // that left some out. `size` is in bytes and `changed_time` in
            // milliseconds, as a `Timestamp` counts them.
            Self::FilesList => ActionSpec {
                inputs: inputs([("folder", one_name()), ("ending", one_name_or_none())]),
                output: shapes([
                    (
                        "files",
                        Shape::List(Box::new(Shape::record([
                            ("name", Shape::Text),
                            ("size", Shape::Number),
                            ("changed_time", Shape::Number),
                        ]))),
                    ),
                    ("count", Shape::Number),
                    ("shortened", Shape::YesNo),
                ]),
                ..local(
                    self,
                    EffectClass::Reads,
                    FILES,
                    vec![
                        words("list the files in"),
                        input("folder"),
                        when_given("ending", "whose names end in"),
                    ],
                )
            },
            // At most [`MAX_TEXT_READ_BYTES`] of the file, and `shortened`
            // says whether there was more. A file that is not text is "did
            // not happen": nothing is guessed from its bytes.
            Self::FilesReadText => ActionSpec {
                inputs: inputs([("file", one_name()), ("folder", one_name())]),
                output: shapes([("text", Shape::Text), ("shortened", Shape::YesNo)]),
                ..local(
                    self,
                    EffectClass::Reads,
                    FILES,
                    vec![
                        words("read the text of"),
                        input("file"),
                        words("in"),
                        input("folder"),
                    ],
                )
            },
            // Never over a file that is there: a taken name is "did not
            // happen". Gives back `file`, the name of the copy, and
            // `fingerprint`, text by which the runner knows this exact copy
            // again. It changes when the copy's contents do.
            Self::FilesCopy => ActionSpec {
                inputs: inputs([
                    ("file", one_name()),
                    ("from", one_name()),
                    ("into", one_name()),
                    ("name", one_name()),
                ]),
                output: copied(),
                undo: Some(undo(
                    Self::FilesRemoveCopy,
                    [
                        ("file", from_input("name")),
                        ("folder", from_input("into")),
                        ("fingerprint", from_result("fingerprint")),
                    ],
                )),
                ..local(
                    self,
                    EffectClass::CanBeUndone,
                    FILES,
                    vec![
                        words("copy"),
                        input("file"),
                        words("from"),
                        input("from"),
                        words("into"),
                        input("into"),
                        words("as"),
                        input("name"),
                    ],
                )
            },
            // Removes the file only while its fingerprint is still the one
            // the copy was given: a file someone has changed since, or
            // another file that now has the name, is left alone and the undo
            // says so. It goes to the computer's bin where there is one. A
            // copy that is already gone counts as removed.
            Self::FilesRemoveCopy => ActionSpec {
                inputs: inputs([
                    ("file", one_name()),
                    ("folder", one_name()),
                    ("fingerprint", text()),
                ]),
                ..local(
                    self,
                    EffectClass::RepeatSafe,
                    FILES,
                    vec![
                        words("remove the copy"),
                        input("file"),
                        words("from"),
                        input("folder"),
                    ],
                )
            },
            // An ordinary move never lands on a file that is there, and can
            // be put back. A move told to replace destroys the file it lands
            // on, so that call is final: it has no undo and needs a yes.
            Self::FilesMove => ActionSpec {
                inputs: inputs([
                    ("file", one_name()),
                    ("from", one_name()),
                    ("into", one_name()),
                    ("replace", InputSpec::optional(Shape::YesNo)),
                ]),
                output: copied(),
                stricter: vec![StricterCall {
                    when: CallTest::InputIs {
                        input: "replace".to_owned(),
                        value: Value::YesNo(true),
                    },
                    class: EffectClass::Final,
                }],
                undo: Some(undo(
                    Self::FilesMoveBack,
                    [
                        ("file", from_input("file")),
                        ("out_of", from_input("into")),
                        ("back_into", from_input("from")),
                        ("fingerprint", from_result("fingerprint")),
                    ],
                )),
                ..local(
                    self,
                    EffectClass::CanBeUndone,
                    FILES,
                    vec![
                        words("move"),
                        input("file"),
                        words("from"),
                        input("from"),
                        words("into"),
                        input("into"),
                        // The call that cannot be put back must read as one.
                        when_yes("replace", ", replacing any file of that name already there"),
                    ],
                )
            },
            // Moves the file back only while its fingerprint is still the one
            // the move gave, and never onto a file that has since taken its
            // old name. A file that is already back counts as moved back.
            Self::FilesMoveBack => ActionSpec {
                inputs: inputs([
                    ("file", one_name()),
                    ("out_of", one_name()),
                    ("back_into", one_name()),
                    ("fingerprint", text()),
                ]),
                ..local(
                    self,
                    EffectClass::RepeatSafe,
                    FILES,
                    vec![
                        words("move"),
                        input("file"),
                        words("back out of"),
                        input("out_of"),
                        words("into"),
                        input("back_into"),
                    ],
                )
            },
            // `made` is no when the folder was already there. A file of that
            // name in the way is "did not happen".
            Self::FilesMakeFolder => ActionSpec {
                inputs: inputs([("name", one_name()), ("folder", one_name())]),
                output: shapes([("made", Shape::YesNo)]),
                ..local(
                    self,
                    EffectClass::RepeatSafe,
                    FILES,
                    vec![
                        words("make a folder called"),
                        input("name"),
                        words("in"),
                        input("folder"),
                    ],
                )
            },
        }
    }
}

/// The built-in actions, and no others.
///
/// An action with no words for a picker ([`BuiltinAction::pick`]) is in the
/// catalogue as one that only puts another action back, so what a picker
/// offers and what the checker lets be a step are one list and cannot drift
/// apart.
pub fn builtin_actions() -> ActionCatalogue {
    let (offered, only_undo): (Vec<BuiltinAction>, Vec<BuiltinAction>) = BuiltinAction::ALL
        .into_iter()
        .partition(|action| action.pick().is_some());
    ActionCatalogue::new(offered.into_iter().map(BuiltinAction::spec))
        .with_undo_only(only_undo.into_iter().map(BuiltinAction::spec))
}

/// The actions a person may pick for a step, in the order a picker shows
/// them. The actions that exist only as undos are not here.
pub fn pickable_actions() -> Vec<PickableAction> {
    BuiltinAction::ALL
        .into_iter()
        .filter_map(BuiltinAction::pick)
        .collect()
}

/// An action that stays on this computer and needs no connection, which is
/// every action in this file.
fn local(
    action: BuiltinAction,
    class: EffectClass,
    touches: &str,
    sentence: Vec<Phrase>,
) -> ActionSpec {
    ActionSpec {
        name: action.action_name(),
        sentence,
        touches: touches.to_owned(),
        sends_to: None,
        connection: None,
        inputs: BTreeMap::new(),
        output: BTreeMap::new(),
        declared_class: Some(class),
        stricter: Vec::new(),
        undo: None,
    }
}

fn words(text: &str) -> Phrase {
    Phrase::Words(text.to_owned())
}

fn input(name: &str) -> Phrase {
    Phrase::Input(name.to_owned())
}

/// Words said only when the input called `name` is given, then its value.
fn when_given(name: &str, text: &str) -> Phrase {
    Phrase::WhenGiven {
        input: name.to_owned(),
        words: text.to_owned(),
    }
}

/// Words said only when the yes-or-no input called `name` is yes.
fn when_yes(name: &str, text: &str) -> Phrase {
    Phrase::WhenYes {
        input: name.to_owned(),
        words: text.to_owned(),
    }
}

/// Text that is read as it is: a title, a line to show.
const fn text() -> InputSpec {
    InputSpec::required(Shape::Text)
}

/// The name of a file or of a folder: one name, never a path. A name that
/// came from an earlier step is checked at the moment it is used.
fn one_name() -> InputSpec {
    InputSpec::required(Shape::Text).with_rule(TextRule::FileName)
}

/// A name, or part of one, that a step may leave out.
fn one_name_or_none() -> InputSpec {
    InputSpec::optional(Shape::Text).with_rule(TextRule::FileName)
}

fn inputs<const N: usize>(specs: [(&str, InputSpec); N]) -> BTreeMap<String, InputSpec> {
    specs
        .into_iter()
        .map(|(name, spec)| (name.to_owned(), spec))
        .collect()
}

fn shapes<const N: usize>(fields: [(&str, Shape); N]) -> BTreeMap<String, Shape> {
    fields
        .into_iter()
        .map(|(name, shape)| (name.to_owned(), shape))
        .collect()
}

/// What a copy and a move give back: the name the file has where it now is,
/// and the text its undo knows it by.
fn copied() -> BTreeMap<String, Shape> {
    shapes([("file", Shape::Text), ("fingerprint", Shape::Text)])
}

fn undo<const N: usize>(
    action: BuiltinAction,
    sources: [(&str, UndoSource); N],
) -> UndoDeclaration {
    UndoDeclaration {
        action: action.action_name(),
        inputs: sources
            .into_iter()
            .map(|(name, source)| (name.to_owned(), source))
            .collect(),
    }
}

/// An undo input that is what the step itself was given.
fn from_input(name: &str) -> UndoSource {
    UndoSource::Input(name.to_owned())
}

/// An undo input that is one named part of what the step gave back.
fn from_result(field: &str) -> UndoSource {
    UndoSource::Result(vec![field.to_owned()])
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;
    use crate::Timestamp;
    use crate::time_zone::LocalZone;
    use crate::workflows::actions::ActionOutcome;
    use crate::workflows::check::{Finding, FindingKind, Severity, check};
    use crate::workflows::definition::{
        AskKind, AskStep, Definition, DoStep, EditorOnly, Input, Limits, OnExpiry, Reference,
        SCHEMA_VERSION, Step, StepId, Template, When, Who, WorkflowId,
    };
    use crate::workflows::flow::layout;
    use crate::workflows::run::{
        Answer, Covered, Effect, JournalEntry, Occurrence, Outcome, RunEvent, RunId, RunState,
        StartedBy, StepPlanned, TriggerEventId, fold, next, start,
    };
    use crate::workflows::summary::{can_do_card, sentences};

    fn fixed(text: &str) -> Input {
        Input::Value(Value::text(text))
    }

    /// Inputs a person might give `action`, every required one and no other.
    fn sample(action: BuiltinAction) -> BTreeMap<String, Input> {
        let given: &[(&str, &str)] = match action {
            BuiltinAction::NotifyShow => &[("title", "Invoices"), ("text", "Three new files")],
            BuiltinAction::ChatSay => &[("text", "All done")],
            BuiltinAction::NoteSave => &[
                ("title", "Weekly summary"),
                ("text", "Nothing new this week"),
            ],
            BuiltinAction::NoteRemove => &[("note", "note-1")],
            BuiltinAction::FilesList => &[("folder", "Inbox")],
            BuiltinAction::FilesReadText => &[("file", "notes.txt"), ("folder", "Inbox")],
            BuiltinAction::FilesCopy => &[
                ("file", "a.pdf"),
                ("from", "Inbox"),
                ("into", "Archive"),
                ("name", "a-copy.pdf"),
            ],
            BuiltinAction::FilesRemoveCopy => &[
                ("file", "a-copy.pdf"),
                ("folder", "Archive"),
                ("fingerprint", "c0ffee"),
            ],
            BuiltinAction::FilesMove => &[("file", "a.pdf"), ("from", "Inbox"), ("into", "Paid")],
            BuiltinAction::FilesMoveBack => &[
                ("file", "a.pdf"),
                ("out_of", "Paid"),
                ("back_into", "Inbox"),
                ("fingerprint", "c0ffee"),
            ],
            BuiltinAction::FilesMakeFolder => &[("name", "2026"), ("folder", "Paid")],
        };
        given
            .iter()
            .map(|(name, value)| ((*name).to_owned(), fixed(value)))
            .collect()
    }

    /// What a runner might give back for [`sample`].
    fn sample_result(action: BuiltinAction) -> Value {
        match action {
            BuiltinAction::NotifyShow
            | BuiltinAction::ChatSay
            | BuiltinAction::NoteRemove
            | BuiltinAction::FilesRemoveCopy
            | BuiltinAction::FilesMoveBack => Value::record([]),
            BuiltinAction::NoteSave => Value::record([("note", Value::text("note-1"))]),
            BuiltinAction::FilesList => Value::record([
                (
                    "files",
                    Value::List(vec![Value::record([
                        ("name", Value::text("a.pdf")),
                        ("size", Value::number(1_024)),
                        ("changed_time", Value::number(1_798_189_200_000)),
                    ])]),
                ),
                ("count", Value::number(1)),
                ("shortened", Value::YesNo(false)),
            ]),
            BuiltinAction::FilesReadText => Value::record([
                ("text", Value::text("Buy milk")),
                ("shortened", Value::YesNo(false)),
            ]),
            BuiltinAction::FilesCopy => Value::record([
                ("file", Value::text("a-copy.pdf")),
                ("fingerprint", Value::text("c0ffee")),
            ]),
            BuiltinAction::FilesMove => Value::record([
                ("file", Value::text("a.pdf")),
                ("fingerprint", Value::text("c0ffee")),
            ]),
            BuiltinAction::FilesMakeFolder => Value::record([("made", Value::YesNo(true))]),
        }
    }

    fn do_step(id: &str, action: BuiltinAction, inputs: BTreeMap<String, Input>) -> Step {
        Step::Do(DoStep {
            id: StepId::from(id),
            action: action.action_name(),
            connection: None,
            inputs,
        })
    }

    fn workflow(steps: Vec<Step>) -> Definition {
        Definition {
            schema_version: SCHEMA_VERSION,
            id: WorkflowId::from("built-in"),
            title: "Built-in actions".to_owned(),
            description: String::new(),
            when: When::ByHand,
            steps,
            limits: Limits::starter(),
            editor: EditorOnly::default(),
        }
    }

    /// A workflow with one step, called "only", built on `action`.
    fn one_step(action: BuiltinAction) -> Definition {
        workflow(vec![do_step("only", action, sample(action))])
    }

    fn approval(id: &str) -> Step {
        Step::AskMeFirst(AskStep {
            id: StepId::from(id),
            question: Template::plain("Replace the file that is there?"),
            answer: AskKind::Approval,
            who: vec![Who::Me],
            expires_after_ms: 600_000,
            on_expiry: OnExpiry::Refuse,
        })
    }

    /// The one step of `definition`, to change what it is given.
    fn only(definition: &mut Definition) -> &mut DoStep {
        match definition.steps.last_mut() {
            Some(Step::Do(step)) => step,
            other => panic!("expected a Do step last, got {other:?}"),
        }
    }

    fn lines(definition: &Definition) -> Vec<String> {
        sentences(definition, &builtin_actions(), &LocalZone::utc())
            .iter()
            .map(ToString::to_string)
            .collect()
    }

    /// The sentence of the one step of [`one_step`].
    fn sentence(action: BuiltinAction) -> String {
        lines(&one_step(action)).remove(1)
    }

    fn messages(definition: &Definition) -> Vec<String> {
        check(definition, &builtin_actions())
            .findings
            .into_iter()
            .map(|finding| finding.message)
            .collect()
    }

    /// A run kept in memory and driven by hand, against the built-in actions.
    struct Run {
        definition: Definition,
        entries: Vec<JournalEntry>,
    }

    impl Run {
        fn new(definition: Definition) -> Self {
            let first = start(
                &definition,
                &builtin_actions(),
                RunId::from("run-1"),
                TriggerEventId::by_hand("press-1"),
                BTreeMap::new(),
                StartedBy::ByHand { by: Who::Me },
            )
            .expect("the checker lets this workflow start");
            let mut run = Self {
                definition,
                entries: Vec::new(),
            };
            run.write(first);
            run
        }

        fn state(&self) -> RunState {
            fold(&self.entries)
        }

        /// Appends `event`, which the fold must accept.
        fn write(&mut self, event: RunEvent) {
            let state = self.state();
            let entry = state.entry(1, Timestamp(1_000), event);
            state
                .check(&entry)
                .unwrap_or_else(|why| panic!("{:?} was refused: {why}", entry.event));
            self.entries.push(entry);
        }

        fn act(&mut self) -> Vec<Effect> {
            let effects = next(&self.state(), &self.definition, Timestamp(1_000)).unwrap();
            for effect in &effects {
                self.write(effect.event());
            }
            effects
        }

        fn run_step(&mut self) -> StepPlanned {
            match self.act().as_slice() {
                [Effect::RunStep { planned }] => planned.clone(),
                other => panic!("expected one step to run, got {other:?}"),
            }
        }
    }

    /// The inputs of an undo, filled in from what its step was given and
    /// gave back. `None` when one of them cannot be.
    fn undo_inputs(
        declared: &UndoDeclaration,
        given: &BTreeMap<String, Value>,
        result: &Value,
    ) -> Option<BTreeMap<String, Value>> {
        declared
            .inputs
            .iter()
            .map(|(name, source)| {
                let value = match source {
                    UndoSource::Input(input) => given.get(input)?,
                    UndoSource::Result(field) => result.at(field)?,
                };
                Some((name.clone(), value.clone()))
            })
            .collect()
    }

    #[test]
    fn the_names_are_pinned() {
        // A saved workflow and a run's history name actions by these. A
        // change here strands both.
        assert_eq!(
            BuiltinAction::ALL.map(BuiltinAction::name),
            [
                "notify.show",
                "chat.say",
                "note.save",
                "note.remove",
                "files.list",
                "files.read_text",
                "files.copy",
                "files.remove_copy",
                "files.move",
                "files.move_back",
                "files.make_folder",
            ]
        );
        let catalogue = builtin_actions();
        // The catalogue lists its own names: every built-in action, once.
        let names: Vec<&ActionName> = catalogue.names().collect();
        assert_eq!(names.len(), BuiltinAction::ALL.len());
        let listed: BTreeSet<&str> = names.iter().map(|name| name.as_str()).collect();
        let built_in: BTreeSet<&str> = BuiltinAction::ALL.map(BuiltinAction::name).into();
        assert_eq!(listed, built_in);
        for action in BuiltinAction::ALL {
            let name = action.action_name();
            assert_eq!(BuiltinAction::named(&name), Some(action));
            let spec = catalogue
                .get(&name)
                .expect("every name is in the catalogue");
            assert_eq!(spec, &action.spec());
            assert_eq!(spec.name, name);
        }
        assert_eq!(
            BuiltinAction::named(&ActionName::from("message.send")),
            None
        );
        assert_eq!(BuiltinAction::named(&ActionName::from("Files.Move")), None);
    }

    #[test]
    fn every_action_a_person_may_pick_may_be_the_one_step_of_a_workflow() {
        for pick in pickable_actions() {
            let definition = one_step(pick.action);
            assert_eq!(messages(&definition), [] as [&str; 0], "{}", pick.title);
        }
    }

    #[test]
    fn an_action_that_only_puts_another_back_may_not_be_a_step() {
        let catalogue = builtin_actions();
        let hidden = [
            BuiltinAction::NoteRemove,
            BuiltinAction::FilesRemoveCopy,
            BuiltinAction::FilesMoveBack,
        ];
        for action in BuiltinAction::ALL {
            let undo_only = hidden.contains(&action);
            let name = action.name();
            // One list decides both: no words for a picker means no step.
            assert_eq!(action.pick().is_none(), undo_only, "{name}");
            assert_eq!(
                catalogue.is_undo_only(&action.action_name()),
                undo_only,
                "{name}"
            );
            let report = check(&one_step(action), &catalogue);
            let found: Vec<&Finding> = report
                .findings
                .iter()
                .filter(|finding| finding.kind == FindingKind::UndoOnlyAction)
                .collect();
            if undo_only {
                assert_eq!(found.len(), 1, "{name}");
                assert_eq!(found[0].severity, Severity::Error);
                assert_eq!(found[0].step, Some(StepId::from("only")));
                assert_eq!(
                    found[0].message,
                    format!(
                        "Step 1 uses \"{name}\", which exists only to put another step back and \
                         cannot be a step of its own. Pick another action for step 1, or remove \
                         it."
                    )
                );
                // So a run of it never starts.
                assert!(matches!(
                    start(
                        &one_step(action),
                        &catalogue,
                        RunId::from("run-1"),
                        TriggerEventId::by_hand("press-1"),
                        BTreeMap::new(),
                        StartedBy::ByHand { by: Who::Me },
                    ),
                    Err(crate::workflows::WorkflowError::NotReady(_))
                ));
            } else {
                assert_eq!(found.len(), 0, "{name}");
            }
        }
        // What a picker offers is exactly what the catalogue lets be a step.
        let offered: BTreeSet<&str> = pickable_actions()
            .iter()
            .map(|pick| pick.action.name())
            .collect();
        let pickable: BTreeSet<&str> = catalogue
            .pickable()
            .map(|spec| spec.name.as_str())
            .collect();
        assert_eq!(offered, pickable);
        assert_eq!(offered.len() + hidden.len(), BuiltinAction::ALL.len());
    }

    #[test]
    fn an_edit_that_makes_an_undo_a_step_is_refused() {
        use crate::workflows::address::{SequenceRef, Slot};
        use crate::workflows::edit::{Edit, RefusalKind, apply_edit};
        let catalogue = builtin_actions();
        let definition = one_step(BuiltinAction::FilesMove);
        let edit = Edit::AddStep {
            at: Slot::new(SequenceRef::Top, 1),
            step: do_step(
                "back",
                BuiltinAction::FilesMoveBack,
                sample(BuiltinAction::FilesMoveBack),
            ),
        };
        let refusal = apply_edit(&definition, &edit, &catalogue).unwrap_err();
        assert_eq!(refusal.kind, RefusalKind::UndoOnlyAction);
        assert_eq!(
            refusal.reason,
            "The new step \"back\" would use \"files.move_back\", which exists only to put \
             another step back. It is given what that step made, so it cannot be a step of its \
             own."
        );
        assert_eq!(
            refusal.fix.as_deref(),
            Some("Pick another action for the new step \"back\".")
        );
        assert_eq!(refusal.steps, [StepId::from("back")]);
        // A workflow from a file that already has one can still be mended.
        let mut broken = one_step(BuiltinAction::FilesMoveBack);
        broken.steps.push(do_step(
            "tell",
            BuiltinAction::ChatSay,
            sample(BuiltinAction::ChatSay),
        ));
        let mended = apply_edit(
            &broken,
            &Edit::RemoveStep {
                step: StepId::from("only"),
            },
            &catalogue,
        )
        .unwrap();
        assert!(mended.report.is_ready());
    }

    #[test]
    fn each_action_reads_as_a_plain_sentence() {
        let cases = [
            (
                BuiltinAction::NotifyShow,
                "Do: show a notification called \"Invoices\" saying \"Three new files\".",
            ),
            (
                BuiltinAction::ChatSay,
                "Do: say \"All done\" in this workflow's chat.",
            ),
            (
                BuiltinAction::NoteSave,
                "Do: save a note called \"Weekly summary\" with the text \"Nothing new this \
                 week\".",
            ),
            (BuiltinAction::NoteRemove, "Do: remove the note \"note-1\"."),
            (BuiltinAction::FilesList, "Do: list the files in \"Inbox\"."),
            (
                BuiltinAction::FilesReadText,
                "Do: read the text of \"notes.txt\" in \"Inbox\".",
            ),
            (
                BuiltinAction::FilesCopy,
                "Do: copy \"a.pdf\" from \"Inbox\" into \"Archive\" as \"a-copy.pdf\".",
            ),
            (
                BuiltinAction::FilesRemoveCopy,
                "Do: remove the copy \"a-copy.pdf\" from \"Archive\".",
            ),
            (
                BuiltinAction::FilesMove,
                "Do: move \"a.pdf\" from \"Inbox\" into \"Paid\".",
            ),
            (
                BuiltinAction::FilesMoveBack,
                "Do: move \"a.pdf\" back out of \"Paid\" into \"Inbox\".",
            ),
            (
                BuiltinAction::FilesMakeFolder,
                "Do: make a folder called \"2026\" in \"Paid\".",
            ),
        ];
        assert_eq!(cases.map(|(action, _)| action), BuiltinAction::ALL);
        for (action, expected) in cases {
            assert_eq!(sentence(action), format!("1. {expected}"));
        }
    }

    #[test]
    fn a_step_that_uses_an_earlier_result_reads_naturally() {
        let mut moving = sample(BuiltinAction::FilesMove);
        moving.insert(
            "file".to_owned(),
            Input::From(Reference::new("copy", ["file"])),
        );
        moving.insert("from".to_owned(), fixed("Archive"));
        let definition = workflow(vec![
            do_step(
                "copy",
                BuiltinAction::FilesCopy,
                sample(BuiltinAction::FilesCopy),
            ),
            do_step("move", BuiltinAction::FilesMove, moving),
        ]);
        assert_eq!(messages(&definition), [] as [&str; 0]);
        assert_eq!(
            lines(&definition),
            [
                "When: I press Run.",
                "1. Do: copy \"a.pdf\" from \"Inbox\" into \"Archive\" as \"a-copy.pdf\".",
                "2. Do: move [the file from step 1] from \"Archive\" into \"Paid\".",
            ]
        );
    }

    /// The inputs a sentence always reads out, and those it reads out only
    /// when they are given.
    fn read_out(spec: &ActionSpec) -> (BTreeSet<&str>, BTreeSet<&str>) {
        let mut always = BTreeSet::new();
        let mut when_given = BTreeSet::new();
        for phrase in &spec.sentence {
            match phrase {
                Phrase::Words(_) => {}
                Phrase::Input(name) => {
                    always.insert(name.as_str());
                }
                Phrase::WhenGiven { input, .. } | Phrase::WhenYes { input, .. } => {
                    when_given.insert(input.as_str());
                }
            }
        }
        (always, when_given)
    }

    #[test]
    fn a_sentence_reads_out_every_input_a_person_must_give() {
        for action in BuiltinAction::ALL {
            let spec = action.spec();
            let (always, when_given) = read_out(&spec);
            // An input that is left out reads as "…", so a sentence only
            // names in that way inputs that are always there.
            for name in &always {
                let named = spec.inputs.get(*name);
                assert!(
                    named.is_some_and(|input| input.required),
                    "{} reads out \"{name}\"",
                    action.name()
                );
            }
            // And words that are said only when an input is given are for an
            // input that may be left out.
            for name in &when_given {
                let named = spec.inputs.get(*name);
                assert!(
                    named.is_some_and(|input| !input.required),
                    "{} reads out \"{name}\" only when it is given",
                    action.name()
                );
            }
            for phrase in &spec.sentence {
                if let Phrase::WhenYes { input, .. } = phrase {
                    assert_eq!(spec.inputs[input].shape, Shape::YesNo, "{}", action.name());
                }
            }
            if action.pick().is_some() {
                let required: BTreeSet<&str> = spec
                    .inputs
                    .iter()
                    .filter(|(_, input)| input.required)
                    .map(|(name, _)| name.as_str())
                    .collect();
                assert_eq!(always, required, "{}", action.name());
            }
        }
    }

    #[test]
    fn a_sentence_says_what_an_input_that_may_be_left_out_holds() {
        let moving = |replace: Option<Input>| {
            let mut definition = one_step(BuiltinAction::FilesMove);
            if let Some(replace) = replace {
                only(&mut definition)
                    .inputs
                    .insert("replace".to_owned(), replace);
            }
            lines(&definition).remove(1)
        };
        let plain = "1. Do: move \"a.pdf\" from \"Inbox\" into \"Paid\".";
        assert_eq!(moving(None), plain);
        // A move that replaces never reads like an ordinary one.
        assert_eq!(
            moving(Some(Input::Value(Value::YesNo(true)))),
            "1. Do: move \"a.pdf\" from \"Inbox\" into \"Paid\", replacing any file of that name \
             already there."
        );
        // Told not to replace, it is an ordinary one.
        assert_eq!(moving(Some(Input::Value(Value::YesNo(false)))), plain);
        // An answer that is only known once the workflow runs may be a yes,
        // so what a yes would do is said, with what decides it.
        assert_eq!(
            moving(Some(Input::From(Reference::new("earlier", ["replace"])))),
            "1. Do: move \"a.pdf\" from \"Inbox\" into \"Paid\", replacing any file of that name \
             already there if [the replace from \"earlier\"] is yes."
        );
        assert_eq!(
            moving(Some(Input::Blank {
                ask: "Replace a file that is there?".to_owned()
            })),
            "1. Do: move \"a.pdf\" from \"Inbox\" into \"Paid\", replacing any file of that name \
             already there if (Replace a file that is there?) is yes."
        );

        assert_eq!(
            sentence(BuiltinAction::FilesList),
            "1. Do: list the files in \"Inbox\"."
        );
        let mut definition = one_step(BuiltinAction::FilesList);
        only(&mut definition)
            .inputs
            .insert("ending".to_owned(), fixed(".pdf"));
        assert_eq!(messages(&definition), [] as [&str; 0]);
        assert_eq!(
            lines(&definition).remove(1),
            "1. Do: list the files in \"Inbox\" whose names end in \".pdf\"."
        );
    }

    #[test]
    fn the_picture_the_card_and_the_yes_say_what_the_sentence_says() {
        let catalogue = builtin_actions();
        let zone = LocalZone::utc();
        let mut definition = one_step(BuiltinAction::FilesMove);
        only(&mut definition)
            .inputs
            .insert("replace".to_owned(), Input::Value(Value::YesNo(true)));
        definition.steps.insert(0, approval("ask"));
        let said = "move \"a.pdf\" from \"Inbox\" into \"Paid\", replacing any file of that name \
                    already there";
        // The step list.
        assert_eq!(lines(&definition).remove(2), format!("2. Do: {said}."));
        // The box in the picture: the same words without the kind, which the
        // box shows as its heading.
        let scene = layout(&definition, &catalogue, &zone);
        let in_box = &scene.boxes[2].sentence;
        assert_eq!(in_box.to_lowercase(), format!("{said}.").to_lowercase());
        // The card: the step cannot be put back.
        let card = can_do_card(&definition, &catalogue, &zone);
        assert!(
            card.changes
                .iter()
                .any(|line| line.ends_with("This cannot be put back")),
            "{:?}",
            card.changes
        );
        // And the action a person says yes to.
        let mut run = Run::new(definition);
        let wait = match run.act().as_slice() {
            [Effect::OpenWait { wait }] => wait.clone(),
            other => panic!("expected the question, got {other:?}"),
        };
        let covers = wait.covers.expect("the question stands before the move");
        assert_eq!(covers.words(&catalogue), said);

        // The same question before an ordinary move covers an ordinary move.
        let mut ordinary = one_step(BuiltinAction::FilesMove);
        ordinary.steps.insert(0, approval("ask"));
        let mut run = Run::new(ordinary);
        let wait = match run.act().as_slice() {
            [Effect::OpenWait { wait }] => wait.clone(),
            other => panic!("expected the question, got {other:?}"),
        };
        assert_eq!(
            wait.covers
                .expect("a move changes something")
                .words(&catalogue),
            "move \"a.pdf\" from \"Inbox\" into \"Paid\""
        );
        // Listing with an ending is read out to whoever is asked, too.
        let listing = Covered {
            step: StepId::from("only"),
            occurrence: Occurrence::default(),
            action: BuiltinAction::FilesList.action_name(),
            connection: None,
            inputs: resolved(&{
                let mut inputs = sample(BuiltinAction::FilesList);
                inputs.insert("ending".to_owned(), fixed(".pdf"));
                inputs
            }),
            class: EffectClass::Reads,
            leaves_computer: false,
            undo: None,
        };
        assert_eq!(
            listing.words(&catalogue),
            "list the files in \"Inbox\" whose names end in \".pdf\""
        );
    }

    /// Inputs that are all fixed values, as a run has them once they are
    /// looked up.
    fn resolved(inputs: &BTreeMap<String, Input>) -> BTreeMap<String, Value> {
        inputs
            .iter()
            .map(|(name, input)| match input {
                Input::Value(value) => (name.clone(), value.clone()),
                other => panic!("\"{name}\" is not a fixed value: {other:?}"),
            })
            .collect()
    }

    /// Text `spec` takes that no sample holds.
    fn another_text(name: &str, spec: &InputSpec) -> Value {
        match spec.rule {
            Some(TextRule::FileName) => Value::text(format!("other-{name}.txt")),
            Some(TextRule::EmailAddress) => Value::text("other@example.com"),
            None => Value::text(format!("Another {name}")),
        }
    }

    /// A value `spec` takes that is not `now`.
    fn another(name: &str, spec: &InputSpec, now: Option<&Value>) -> Value {
        match (&spec.shape, now) {
            (Shape::YesNo, Some(Value::YesNo(yes))) => Value::YesNo(!yes),
            (Shape::YesNo, _) => Value::YesNo(true),
            (Shape::Number, _) => Value::number(7),
            (Shape::Text, _) => another_text(name, spec),
            (Shape::List(_) | Shape::Record(_), _) => {
                panic!("no built-in action takes a list or a group for \"{name}\"")
            }
        }
    }

    #[test]
    fn changing_any_input_changes_what_a_person_reads() {
        // Inputs a sentence leaves out on purpose, each with the reason. Any
        // other input that a sentence does not read out fails this test.
        let not_read_out = [
            (
                BuiltinAction::FilesRemoveCopy,
                "fingerprint",
                "text only the runner can read, by which it knows the copy it made; the sentence \
                 names the file and the folder, and the runner refuses any other file",
            ),
            (
                BuiltinAction::FilesMoveBack,
                "fingerprint",
                "text only the runner can read, by which it knows the file it moved; the \
                 sentence names the file and both folders, and the runner refuses any other file",
            ),
        ];
        let catalogue = builtin_actions();
        let mut left_out = BTreeSet::new();
        for action in BuiltinAction::ALL {
            let spec = action.spec();
            let base = sample(action);
            let words_of = |inputs: &BTreeMap<String, Input>| {
                let step = workflow(vec![do_step("only", action, inputs.clone())]);
                // What the step list says, and what a person asked for a yes
                // is shown. One writer makes both, and both are checked.
                let line = lines(&step).remove(1);
                let covered = Covered {
                    step: StepId::from("only"),
                    occurrence: Occurrence::default(),
                    action: action.action_name(),
                    connection: None,
                    inputs: resolved(inputs),
                    class: EffectClass::Final,
                    leaves_computer: false,
                    undo: None,
                }
                .words(&catalogue);
                assert_eq!(line, format!("1. Do: {covered}."), "{}", action.name());
                line
            };
            for (name, input) in &spec.inputs {
                let now = match base.get(name) {
                    Some(Input::Value(value)) => Some(value),
                    Some(other) => panic!("the sample for \"{name}\" is {other:?}"),
                    None => None,
                };
                let mut changed = base.clone();
                changed.insert(name.clone(), Input::Value(another(name, input, now)));
                let reads_the_same = words_of(&base) == words_of(&changed);
                let excused = not_read_out
                    .iter()
                    .any(|(excused, input, _)| *excused == action && input == name);
                assert_eq!(
                    reads_the_same,
                    excused,
                    "{}: changing \"{name}\" {} the sentence",
                    action.name(),
                    if reads_the_same {
                        "does not change"
                    } else {
                        "changes"
                    }
                );
                if excused {
                    left_out.insert((action, name.clone()));
                }
            }
        }
        // Every excuse is for an input that is there, and has its reason.
        assert_eq!(left_out.len(), not_read_out.len());
        for (_, _, reason) in not_read_out {
            assert!(reason.len() > 20);
        }
    }

    #[test]
    fn nothing_leaves_this_computer_or_needs_a_connection() {
        for action in BuiltinAction::ALL {
            let spec = action.spec();
            let name = action.name();
            assert_eq!(spec.sends_to, None, "{name}");
            assert_eq!(spec.connection, None, "{name}");
            assert!(spec.declared_class.is_some(), "{name}");
            assert!(!spec.leaves_computer(), "{name}");
            assert!(!spec.facts().leaves_computer, "{name}");
            assert!(!spec.touches.is_empty(), "{name}");
        }
        // The card for a workflow that uses all of them sends nowhere.
        let steps = BuiltinAction::ALL
            .into_iter()
            .filter(|action| action.pick().is_some())
            .map(|action| {
                do_step(
                    action.name().replace('.', "-").as_str(),
                    action,
                    sample(action),
                )
            })
            .collect();
        let card = can_do_card(&workflow(steps), &builtin_actions(), &LocalZone::utc());
        assert_eq!(card.sends, [] as [&str; 0]);
        assert_eq!(card.reads, ["Files in folders you chose"]);
        assert_eq!(
            card.changes,
            [
                "Notifications on this computer. This cannot be put back",
                "This workflow's chat. This cannot be put back",
                "Notes in your Artifacts. This can be put back",
                "Files in folders you chose. This can be put back",
                "Files in folders you chose. This cannot be put back",
            ]
        );
    }

    #[test]
    fn each_action_has_the_class_it_was_given() {
        use EffectClass::{CanBeUndone, Reads, RepeatSafe};
        let cases = [
            (BuiltinAction::NotifyShow, RepeatSafe),
            (BuiltinAction::ChatSay, RepeatSafe),
            (BuiltinAction::NoteSave, CanBeUndone),
            (BuiltinAction::NoteRemove, RepeatSafe),
            (BuiltinAction::FilesList, Reads),
            (BuiltinAction::FilesReadText, Reads),
            (BuiltinAction::FilesCopy, CanBeUndone),
            (BuiltinAction::FilesRemoveCopy, RepeatSafe),
            (BuiltinAction::FilesMove, CanBeUndone),
            (BuiltinAction::FilesMoveBack, RepeatSafe),
            (BuiltinAction::FilesMakeFolder, RepeatSafe),
        ];
        assert_eq!(cases.map(|(action, _)| action), BuiltinAction::ALL);
        for (action, class) in cases {
            let spec = action.spec();
            assert_eq!(spec.declared_class, Some(class), "{}", action.name());
            // "Can be undone" with no undo named would quietly be final.
            assert_eq!(spec.class(), class, "{}", action.name());
            assert_eq!(
                spec.undo.is_some(),
                class == CanBeUndone,
                "{}",
                action.name()
            );
            // Only moving a file has a stricter case.
            assert_eq!(
                spec.stricter.is_empty(),
                action != BuiltinAction::FilesMove,
                "{}",
                action.name()
            );
        }
    }

    #[test]
    fn each_undo_is_in_the_catalogue_and_can_be_filled_in() {
        let catalogue = builtin_actions();
        let mut undos = BTreeSet::new();
        for action in BuiltinAction::ALL {
            let spec = action.spec();
            let Some(declared) = &spec.undo else { continue };
            let name = action.name();
            let back = BuiltinAction::named(&declared.action)
                .unwrap_or_else(|| panic!("{name} names an undo that is not built in"));
            let back_spec = catalogue.get(&declared.action).unwrap();
            undos.insert(back);
            // Putting a step back is tried once and may be delivered twice,
            // so the undo itself must be safe to repeat, and it ends there.
            assert_eq!(back_spec.class(), EffectClass::RepeatSafe, "{name}");
            assert_eq!(back_spec.undo, None, "{name}");
            assert_eq!(back.pick(), None, "{name}");
            // Every input of the undo is filled, and with nothing else.
            let filled: BTreeSet<&String> = declared.inputs.keys().collect();
            let taken: BTreeSet<&String> = back_spec.inputs.keys().collect();
            assert_eq!(filled, taken, "{name}");
            for (input, source) in &declared.inputs {
                let wanted = &back_spec.inputs[input];
                match source {
                    // What the step was given is always there to hand on,
                    // and was already checked by the same rule.
                    UndoSource::Input(given) => {
                        let given = spec
                            .inputs
                            .get(given)
                            .unwrap_or_else(|| panic!("{name} has no input \"{given}\""));
                        assert!(given.required, "{name}: {input}");
                        assert_eq!(given.shape, wanted.shape, "{name}: {input}");
                        assert_eq!(given.rule, wanted.rule, "{name}: {input}");
                    }
                    UndoSource::Result(field) => {
                        assert_eq!(
                            spec.output_shape().at(field),
                            Some(&wanted.shape),
                            "{name}: {input}"
                        );
                    }
                }
            }
        }
        // Each action that is not offered as a step is the undo of one that is.
        let not_offered: BTreeSet<BuiltinAction> = BuiltinAction::ALL
            .into_iter()
            .filter(|action| action.pick().is_none())
            .collect();
        assert_eq!(undos, not_offered);
    }

    #[test]
    fn each_action_runs_through_the_journal_and_its_undo_is_filled_from_what_it_did() {
        // Only an action a person may pick is ever a step of a run.
        for action in pickable_actions().into_iter().map(|pick| pick.action) {
            let name = action.name();
            let spec = action.spec();
            let mut run = Run::new(one_step(action));
            let planned = run.run_step();
            assert_eq!(planned.action, action.action_name(), "{name}");
            assert_eq!(Some(planned.class), spec.declared_class, "{name}");
            assert!(!planned.leaves_computer, "{name}");
            assert_eq!(planned.connection, None, "{name}");
            assert_eq!(planned.approved_by, None, "{name}");
            // The way back is written down before the action is called.
            assert_eq!(planned.undo, spec.undo, "{name}");

            let result = sample_result(action);
            let outcome = ActionOutcome::happened(&spec, result.clone());
            assert_eq!(
                outcome,
                ActionOutcome::Happened {
                    result: result.clone()
                },
                "{name}"
            );
            run.write(outcome.event(&planned));
            assert_eq!(
                run.act(),
                [Effect::Finish {
                    outcome: Outcome::Done
                }],
                "{name}"
            );

            let Some(declared) = &planned.undo else {
                continue;
            };
            let filled = undo_inputs(declared, &planned.inputs, &result)
                .unwrap_or_else(|| panic!("the undo of {name} could not be filled in"));
            let back = BuiltinAction::named(&declared.action).unwrap().spec();
            for (input, wanted) in &back.inputs {
                let value = filled
                    .get(input)
                    .unwrap_or_else(|| panic!("the undo of {name} has no \"{input}\""));
                assert_eq!(wanted.refuses(value), None, "{name}: {input}");
            }
        }
    }

    #[test]
    fn the_way_back_reads_as_a_sentence_beside_its_step() {
        let cases = [
            (
                BuiltinAction::NoteSave,
                "Put it back: remove the note [the note from step 1].",
            ),
            (
                BuiltinAction::FilesCopy,
                "Put it back: remove the copy \"a-copy.pdf\" from \"Archive\".",
            ),
            (
                BuiltinAction::FilesMove,
                "Put it back: move \"a.pdf\" back out of \"Paid\" into \"Inbox\".",
            ),
        ];
        for (action, expected) in cases {
            let scene = layout(&one_step(action), &builtin_actions(), &LocalZone::utc());
            let lane = scene.undo_lane.expect("the step can be put back");
            let texts: Vec<&str> = lane.items.iter().map(|item| item.text.as_str()).collect();
            assert_eq!(texts, [expected], "{}", action.name());
        }
        // A step that reads, or is safe to repeat, has nothing to put back.
        for action in [BuiltinAction::FilesList, BuiltinAction::NotifyShow] {
            let scene = layout(&one_step(action), &builtin_actions(), &LocalZone::utc());
            assert_eq!(scene.undo_lane, None, "{}", action.name());
        }
    }

    #[test]
    fn a_move_that_replaces_is_final_and_needs_a_yes_first() {
        let facts = BuiltinAction::FilesMove.spec().facts();
        let call = |replace: Option<bool>| {
            let mut inputs = BTreeMap::from([
                ("file".to_owned(), Value::text("a.pdf")),
                ("from".to_owned(), Value::text("Inbox")),
                ("into".to_owned(), Value::text("Paid")),
            ]);
            if let Some(replace) = replace {
                inputs.insert("replace".to_owned(), Value::YesNo(replace));
            }
            inputs
        };
        assert_eq!(facts.class_of_call(&call(None)), EffectClass::CanBeUndone);
        assert_eq!(
            facts.class_of_call(&call(Some(false))),
            EffectClass::CanBeUndone
        );
        assert_eq!(facts.class_of_call(&call(Some(true))), EffectClass::Final);
        // The file it lands on is gone, so there is no way back to declare.
        assert_eq!(facts.undo_of_call(EffectClass::Final), None);

        let mut definition = one_step(BuiltinAction::FilesMove);
        only(&mut definition)
            .inputs
            .insert("replace".to_owned(), Input::Value(Value::YesNo(true)));
        let report = check(&definition, &builtin_actions());
        let kinds: Vec<FindingKind> = report.errors().map(|finding| finding.kind).collect();
        assert_eq!(kinds, [FindingKind::NeedsAskFirst]);
        assert_eq!(
            messages(&definition),
            [
                "Step 1 cannot be put back once it is done, so the step right before it must be \
              an \"Ask me first\". Add one directly before step 1."
            ]
        );
        let scene = layout(&definition, &builtin_actions(), &LocalZone::utc());
        assert_eq!(scene.undo_lane, None);

        // With a yes-or-no question directly before it, it may be turned on,
        // and the try is written down as final, with no undo, on that yes.
        definition.steps.insert(0, approval("ask"));
        assert_eq!(messages(&definition), [] as [&str; 0]);
        let mut run = Run::new(definition);
        let wait = match run.act().as_slice() {
            [Effect::OpenWait { wait }] => wait.clone(),
            other => panic!("expected the question, got {other:?}"),
        };
        run.write(RunEvent::WaitAnswered {
            wait: wait.wait.clone(),
            by: Who::Me,
            answer: Answer::Yes,
            content: wait.content,
        });
        let planned = run.run_step();
        assert_eq!(planned.class, EffectClass::Final);
        assert_eq!(planned.undo, None);
        assert_eq!(planned.approved_by, Some(wait.wait));

        // A replace that is filled in later could be a yes, so it is judged
        // as one before any value is known.
        let mut definition = one_step(BuiltinAction::FilesMove);
        only(&mut definition).inputs.insert(
            "replace".to_owned(),
            Input::From(Reference::new("earlier", ["replace"])),
        );
        let written = &only(&mut definition).inputs;
        assert_eq!(facts.strictest_class(written), EffectClass::Final);
        // And a move told not to replace is an ordinary one.
        let mut definition = one_step(BuiltinAction::FilesMove);
        only(&mut definition)
            .inputs
            .insert("replace".to_owned(), Input::Value(Value::YesNo(false)));
        assert_eq!(messages(&definition), [] as [&str; 0]);
    }

    #[test]
    fn every_input_that_names_a_file_or_a_folder_is_one_name() {
        // Text that is read as it is. Every other text input names a place.
        let free_text = ["title", "text", "note", "fingerprint"];
        for action in BuiltinAction::ALL {
            for (name, input) in &action.spec().inputs {
                let is_text = input.shape == Shape::Text;
                let expected =
                    (is_text && !free_text.contains(&name.as_str())).then_some(TextRule::FileName);
                assert_eq!(input.rule, expected, "{}: {name}", action.name());
            }
        }
        // So no input takes a path, a drive or a way out of its folder.
        for action in BuiltinAction::ALL {
            let spec = action.spec();
            for (name, _) in spec.inputs.iter().filter(|(_, input)| input.rule.is_some()) {
                for path in ["../Paid", "Paid/2026", "C:\\Paid", "/home/sam", "..", ""] {
                    let mut definition = one_step(action);
                    only(&mut definition)
                        .inputs
                        .insert(name.clone(), fixed(path));
                    // An action that only puts another back is refused as a
                    // step too; this is about what it is given.
                    let about_inputs: Vec<String> = check(&definition, &builtin_actions())
                        .findings
                        .into_iter()
                        .filter(|finding| finding.kind == FindingKind::Input)
                        .map(|finding| finding.message)
                        .collect();
                    assert_eq!(
                        about_inputs,
                        [format!(
                            "Step 1 cannot use what it is given for \"{name}\": a file name may \
                             not be empty or name a folder."
                        )],
                        "{}: {name} = {path:?}",
                        action.name()
                    );
                }
            }
        }
    }

    #[test]
    fn a_name_that_arrives_from_an_earlier_step_is_checked_when_it_is_used() {
        let mut moving = sample(BuiltinAction::FilesMove);
        moving.insert(
            "file".to_owned(),
            Input::From(Reference::new("copy", ["file"])),
        );
        moving.insert("from".to_owned(), fixed("Archive"));
        let mut run = Run::new(workflow(vec![
            do_step(
                "copy",
                BuiltinAction::FilesCopy,
                sample(BuiltinAction::FilesCopy),
            ),
            do_step("move", BuiltinAction::FilesMove, moving),
        ]));
        let planned = run.run_step();
        // A runner that was fooled, or a result that was tampered with.
        run.write(RunEvent::finished(
            &planned,
            Value::record([
                ("file", Value::text("../../etc/passwd")),
                ("fingerprint", Value::text("c0ffee")),
            ]),
        ));
        match run.act().as_slice() {
            [
                Effect::Finish {
                    outcome: Outcome::Failed { step, reason },
                },
            ] => {
                assert_eq!(step, &StepId::from("move"));
                assert_eq!(
                    reason,
                    "Step 2 could not use its \"file\": a file name may not be empty or name a \
                     folder."
                );
            }
            other => panic!("expected the run to end at the move, got {other:?}"),
        }
    }

    #[test]
    fn the_most_a_step_may_give_back_fits_in_a_result() {
        // The longest name a disk allows, for every file listed.
        let longest = "n".repeat(255);
        let files = (0..MAX_FILES_LISTED)
            .map(|_| {
                Value::record([
                    ("name", Value::text(longest.clone())),
                    ("size", Value::number(i64::MAX)),
                    ("changed_time", Value::number(i64::MAX)),
                ])
            })
            .collect();
        let listed = Value::record([
            ("files", Value::List(files)),
            ("count", Value::number(1_000_000)),
            ("shortened", Value::YesNo(true)),
        ]);
        let spec = BuiltinAction::FilesList.spec();
        assert_eq!(
            ActionOutcome::happened(&spec, listed.clone()),
            ActionOutcome::Happened { result: listed }
        );
        // An empty folder gives an empty list, which fits too.
        let none = Value::record([
            ("files", Value::List(Vec::new())),
            ("count", Value::number(0)),
            ("shortened", Value::YesNo(false)),
        ]);
        assert!(none.fits(&spec.output_shape()));

        let read = Value::record([
            ("text", Value::text("x".repeat(MAX_TEXT_READ_BYTES))),
            ("shortened", Value::YesNo(true)),
        ]);
        let spec = BuiltinAction::FilesReadText.spec();
        assert_eq!(
            ActionOutcome::happened(&spec, read.clone()),
            ActionOutcome::Happened { result: read }
        );
    }

    #[test]
    fn the_picker_lists_what_a_person_may_choose_in_order() {
        let offered = pickable_actions();
        let names: Vec<&str> = offered.iter().map(|pick| pick.action.name()).collect();
        assert_eq!(
            names,
            [
                "notify.show",
                "chat.say",
                "note.save",
                "files.list",
                "files.read_text",
                "files.copy",
                "files.move",
                "files.make_folder",
            ]
        );
        let titles: Vec<&str> = offered.iter().map(|pick| pick.title).collect();
        assert_eq!(
            titles,
            [
                "Show a notification",
                "Say something in the chat",
                "Save a note",
                "List the files in a folder",
                "Read a text file",
                "Copy a file",
                "Move a file",
                "Make a folder",
            ]
        );
        for pick in &offered {
            // One line, a whole sentence, and none of the code's own words.
            assert!(pick.description.ends_with('.'), "{}", pick.title);
            assert!(!pick.description.contains('\n'), "{}", pick.title);
            assert!(pick.description.len() <= 160, "{}", pick.title);
            let lowered = format!("{} {}", pick.title, pick.description).to_lowercase();
            for word in [
                "node",
                "saga",
                "payload",
                "dag",
                "idempot",
                "undo-only",
                "path",
            ] {
                assert!(
                    !lowered
                        .split(|letter: char| !letter.is_alphanumeric())
                        .any(|part| part == word),
                    "{} says \"{word}\"",
                    pick.title
                );
            }
            assert_eq!(pick.action.pick(), Some(*pick));
        }
        for hidden in ["note.remove", "files.remove_copy", "files.move_back"] {
            assert!(!names.contains(&hidden), "{hidden}");
        }
    }
}
