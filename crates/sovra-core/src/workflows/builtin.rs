//! The first actions a **Do** step can use, declared as data.
//!
//! The set is small on purpose. None of these can do lasting harm: no program is
//! run, and nothing is deleted for good except a copy the same run made, and only
//! while it is still exactly that copy. All but one kind stay on this computer. A
//! question to the AI goes to the AI the person chose for their chats, which reads
//! and answers and has nothing to act with ([`BuiltinAction::asks_the_ai`]). What a
//! step does in a connected app is not here: see [`super::connected_action`].
//!
//! This file only says what each action is. Carrying one out is the work of
//! an [`ActionRunner`](super::ActionRunner) in the runtime, and three rules
//! bind every runner of the file actions, so that no file name can talk one
//! out of its folder:
//!
//! - **A folder is the one picked for this workflow, by its full location.**
//!   A folder input holds where the folder is on this computer
//!   ([`TextRule::FolderLocation`]): every part a plain name, no "." and no
//!   "..". It is a place, so it is written in the workflow and never taken
//!   from an earlier step, and the card lists it in full before the workflow
//!   is turned on. The runner checks the location again and opens that
//!   folder itself, following no link on the way and none at the end. A
//!   location that is not there, is not a folder, or is reached through a
//!   link is "did not happen".
//! - **A file is one name directly inside that folder.** The runner checks
//!   the name again with [`TextRule::FileName`] and opens it from the folder
//!   it has open, never by gluing text into a location, and follows no link:
//!   a name that is a link is refused. Nothing a file name holds can reach
//!   outside the folder, whatever an earlier step read. The runner checks
//!   what it opened, not what it looked at a moment earlier.
//! - **Nothing is ever written over.** A copy, a move and a new folder are
//!   made so that they fail when the name is taken, in one step and not by
//!   looking first. Only a move that was told to replace may replace, and
//!   that call is final.

use std::collections::BTreeMap;
use std::sync::{Arc, LazyLock};

use super::definition::{Shape, Value};
use super::effects::{
    ActionCatalogue, ActionName, ActionSpec, CallTest, EffectClass, InputSpec, Phrase, PlaceKind,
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
const FILES: &str = "files in a folder";
const GIVEN_TO_THE_AI: &str = "what you give the AI to read";
/// Where a question to the AI goes. It may be a program on this computer: that is the
/// person's choice, made for their chats, and it can change after this was read.
const YOUR_AI: &str = "the AI you chose for your chats";

/// The least time a question to the AI is given. An AI on this computer can need
/// minutes for a long text, where any other step that takes that long is stuck.
pub(super) const AI_ANSWER_MS: u64 = 10 * 60 * 1_000;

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
    /// The AI reads a text and answers one question about it. It has nothing to act
    /// with: what it gives back is words.
    AiAnswer,
    /// The same, answered with yes or no.
    AiYesNo,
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

/// What one thing an action gives back is called, as [`InputSpec::label`] is
/// what an input is called.
///
/// Most things come before the step they are from: "the text", "the text from
/// step 1". A yes or no is a question with its answer, so it has words on
/// both sides: "whether the folder was new", "whether the folder from step 1
/// was new".
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OutputLabel {
    /// The words the step comes after.
    pub(super) before: &'static str,
    /// The words that come after the step. Empty for all but a yes or no.
    pub(super) after: &'static str,
}

impl OutputLabel {
    /// The label by itself: "whether the folder was new".
    pub fn words(self) -> String {
        if self.after.is_empty() {
            self.before.to_owned()
        } else {
            format!("{} {}", self.before, self.after)
        }
    }
}

impl BuiltinAction {
    /// Every built-in action, in the order a picker shows them, each undo
    /// directly after the action it puts back.
    pub const ALL: [Self; 13] = [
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
        Self::AiAnswer,
        Self::AiYesNo,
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
            Self::AiAnswer => "ai.answer",
            Self::AiYesNo => "ai.yes_no",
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
            Self::AiAnswer => (
                "Ask the AI about a text",
                "The AI you chose for your chats reads a text, such as what an app or a file \
                 gave, and answers your question about it. It can do nothing else.",
            ),
            Self::AiYesNo => (
                "Ask the AI yes or no",
                "The AI you chose for your chats reads a text and answers your question with \
                 yes or no, so that the workflow can go one way or the other.",
            ),
            Self::NoteRemove | Self::FilesRemoveCopy | Self::FilesMoveBack => return None,
        };
        Some(PickableAction {
            action: self,
            title,
            description,
        })
    }

    /// Whether `field` of what this action gives back is a mark Sovra puts on
    /// a file to know it again when a step is put back. It says nothing to a
    /// person, so no list offers it. A workflow may use it all the same.
    pub fn is_a_mark(self, field: &str) -> bool {
        match self {
            Self::FilesCopy | Self::FilesMove => field == "fingerprint",
            Self::NotifyShow
            | Self::ChatSay
            | Self::NoteSave
            | Self::NoteRemove
            | Self::FilesList
            | Self::FilesReadText
            | Self::FilesRemoveCopy
            | Self::FilesMoveBack
            | Self::FilesMakeFolder
            | Self::AiAnswer
            | Self::AiYesNo => false,
        }
    }

    /// What `field` of what this action gives back is called, or `None` when
    /// it gives back nothing of that name.
    ///
    /// Every sentence, picker and guide takes the words from here. The name
    /// of the field is what a workflow is saved with, and no person reads it.
    pub fn output_label(self, field: &str) -> Option<OutputLabel> {
        let whether = |before, after| Some(OutputLabel { before, after });
        let thing = |before| whether(before, "");
        match self {
            Self::NoteSave => match field {
                "note" => thing("the note"),
                _ => None,
            },
            Self::FilesList => match field {
                "files" => thing("the files"),
                "count" => thing("the number of files"),
                "shortened" => whether("whether the list", "was cut short"),
                _ => None,
            },
            Self::FilesReadText => match field {
                "text" => thing("the text"),
                "shortened" => whether("whether the text", "was cut short"),
                _ => None,
            },
            // `file` is the name the copy has, which is not the file's own.
            Self::FilesCopy => match field {
                "file" => thing("the copy"),
                "fingerprint" => thing("the mark of the copy"),
                _ => None,
            },
            Self::FilesMove => match field {
                "file" => thing("the file"),
                "fingerprint" => thing("the mark of the file"),
                _ => None,
            },
            Self::AiAnswer => match field {
                "answer" => thing("the AI's answer"),
                _ => None,
            },
            Self::AiYesNo => match field {
                "yes" => whether("whether the AI's answer", "was yes"),
                _ => None,
            },
            Self::FilesMakeFolder => match field {
                "made" => whether("whether the folder", "was new"),
                "folder" => thing("the folder"),
                _ => None,
            },
            Self::NotifyShow
            | Self::ChatSay
            | Self::NoteRemove
            | Self::FilesRemoveCopy
            | Self::FilesMoveBack => None,
        }
    }

    /// The input that names one file, and the input for the folder it is in,
    /// when a person can choose both at once by choosing the file.
    pub const fn file_and_folder(self) -> Option<(&'static str, &'static str)> {
        match self {
            Self::FilesReadText => Some(("file", "folder")),
            Self::FilesCopy | Self::FilesMove => Some(("file", "from")),
            // The ways back are given what the step before them did.
            Self::FilesRemoveCopy
            | Self::FilesMoveBack
            | Self::NotifyShow
            | Self::ChatSay
            | Self::NoteSave
            | Self::NoteRemove
            | Self::FilesList
            | Self::FilesMakeFolder
            | Self::AiAnswer
            | Self::AiYesNo => None,
        }
    }

    /// The one thing this action gives back that it is used for. A list of
    /// what a step gives back starts with it.
    pub const fn main_output(self) -> Option<&'static str> {
        match self {
            Self::NoteSave => Some("note"),
            Self::FilesList => Some("files"),
            Self::FilesReadText => Some("text"),
            Self::FilesCopy | Self::FilesMove => Some("file"),
            Self::FilesMakeFolder => Some("folder"),
            Self::AiAnswer => Some("answer"),
            Self::AiYesNo => Some("yes"),
            Self::NotifyShow
            | Self::ChatSay
            | Self::NoteRemove
            | Self::FilesRemoveCopy
            | Self::FilesMoveBack => None,
        }
    }

    /// Whether this is a question to the AI. It is the one thing Sovra does by itself
    /// that may leave this computer: to the AI the person chose for their chats, which
    /// may be a program here or a service elsewhere, and to nobody else.
    pub const fn asks_the_ai(self) -> bool {
        match self {
            Self::AiAnswer | Self::AiYesNo => true,
            Self::NotifyShow
            | Self::ChatSay
            | Self::NoteSave
            | Self::NoteRemove
            | Self::FilesList
            | Self::FilesReadText
            | Self::FilesCopy
            | Self::FilesRemoveCopy
            | Self::FilesMove
            | Self::FilesMoveBack
            | Self::FilesMakeFolder => false,
        }
    }

    /// What this action declares about itself.
    pub fn spec(self) -> ActionSpec {
        match self {
            // The call's key is the notification's own key, so a second
            // delivery replaces the first and the person sees one.
            Self::NotifyShow => ActionSpec {
                inputs: inputs([
                    (
                        "title",
                        text("Title", "The few words at the top of the notification."),
                    ),
                    ("text", text("Message", "What the notification says.")),
                ]),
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
                inputs: inputs([(
                    "text",
                    text("What to say", "The line written into this workflow's chat.")
                        .with_several_lines(),
                )]),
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
                inputs: inputs([
                    ("title", text("Title", "What the note is called.")),
                    (
                        "text",
                        text("Text", "What the note says.").with_several_lines(),
                    ),
                ]),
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
                inputs: inputs([(
                    "note",
                    text(
                        "Note",
                        "The note to remove, as the step that saved it gave it back.",
                    ),
                )]),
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
                inputs: inputs([
                    (
                        "folder",
                        folder(PlaceKind::ReadsFrom, "Folder", "The folder to look in."),
                    ),
                    (
                        "ending",
                        InputSpec::optional(Shape::Text)
                            .with_rule(TextRule::FileName)
                            .described(
                                "Ending",
                                "Only files whose names end with this, such as .pdf. Leave it \
                                 out to list every file.",
                            ),
                    ),
                ]),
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
                inputs: inputs([
                    ("file", one_name("File", "The name of the file to read.")),
                    (
                        "folder",
                        folder(PlaceKind::ReadsFrom, "Folder", "The folder the file is in."),
                    ),
                ]),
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
                    ("file", one_name("File", "The name of the file to copy.")),
                    (
                        "from",
                        folder(
                            PlaceKind::ReadsFrom,
                            "Folder to copy from",
                            "The folder the file is in.",
                        ),
                    ),
                    (
                        "into",
                        folder(
                            PlaceKind::Changes,
                            "Folder to copy into",
                            "The folder the copy is put in.",
                        ),
                    ),
                    (
                        "name",
                        one_name("Name of the copy", "What the copy is called."),
                    ),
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
            // says so. The copy is deleted and not put in the computer's bin,
            // because nothing in the workspace reaches a bin yet. A copy that
            // is already gone counts as removed.
            Self::FilesRemoveCopy => ActionSpec {
                inputs: inputs([
                    ("file", one_name("Copy", "The name of the copy to remove.")),
                    (
                        "folder",
                        folder(PlaceKind::Changes, "Folder", "The folder the copy is in."),
                    ),
                    ("fingerprint", fingerprint("the copy it made")),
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
                    ("file", one_name("File", "The name of the file to move.")),
                    (
                        "from",
                        folder(
                            PlaceKind::Changes,
                            "Folder to move from",
                            "The folder the file is in.",
                        ),
                    ),
                    (
                        "into",
                        folder(
                            PlaceKind::Changes,
                            "Folder to move into",
                            "The folder the file is moved to.",
                        ),
                    ),
                    (
                        "replace",
                        InputSpec::optional(Shape::YesNo).described(
                            "Replace a file of the same name",
                            "Yes replaces a file of that name that is already there, which \
                             cannot be undone. Leave it out to never replace one.",
                        ),
                    ),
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
                    (
                        "file",
                        one_name("File", "The name of the file to move back."),
                    ),
                    (
                        "out_of",
                        folder(
                            PlaceKind::Changes,
                            "Folder it is in now",
                            "The folder the file was moved to.",
                        ),
                    ),
                    (
                        "back_into",
                        folder(
                            PlaceKind::Changes,
                            "Folder it came from",
                            "The folder the file is moved back to.",
                        ),
                    ),
                    ("fingerprint", fingerprint("the file it moved")),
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
            // name in the way is "did not happen". `folder` is the full
            // location of the folder, new or already there, so a person can
            // see where it is and pick it for a later step. A later step
            // still names it as a place written in the workflow: no step
            // takes a place from what an earlier one gave back.
            Self::FilesMakeFolder => ActionSpec {
                inputs: inputs([
                    ("name", one_name("Name", "What the new folder is called.")),
                    (
                        "folder",
                        folder(
                            PlaceKind::Changes,
                            "Folder to make it in",
                            "The folder the new folder is made inside.",
                        ),
                    ),
                ]),
                output: shapes([("made", Shape::YesNo), ("folder", Shape::Text)]),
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
            // Gives back `answer`, which comes from outside like the text it is about:
            // it can fill in words and never names a place.
            Self::AiAnswer => ActionSpec {
                output: shapes([("answer", Shape::Text)]),
                ..ask_the_ai(self, words("ask the AI"))
            },
            // An answer that is neither is "did not happen": nothing is guessed.
            Self::AiYesNo => ActionSpec {
                output: shapes([("yes", Shape::YesNo)]),
                ..ask_the_ai(self, words("ask the AI for a yes or no to"))
            },
        }
    }
}

/// A question to the AI about a text.
fn ask_the_ai(action: BuiltinAction, asks: Phrase) -> ActionSpec {
    ActionSpec {
        sends_to: Some(YOUR_AI.to_owned()),
        inputs: inputs([
            (
                "question",
                text(
                    "Question",
                    "What you want to know from the text, such as which tasks are due this week.",
                )
                .with_several_lines(),
            ),
            (
                "text",
                text(
                    "Text to read",
                    "What the AI reads to answer it. Pick what an earlier step gave.",
                )
                .with_several_lines(),
            ),
        ]),
        ..local(
            action,
            EffectClass::Reads,
            GIVEN_TO_THE_AI,
            vec![asks, input("question"), words("about"), input("text")],
        )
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

/// [`builtin_actions`], made once and shared. The list is the same for as long
/// as Sovra runs, and whoever keeps workflows asks for it at every message.
pub fn shared_builtin_actions() -> Arc<ActionCatalogue> {
    static ACTIONS: LazyLock<Arc<ActionCatalogue>> = LazyLock::new(|| Arc::new(builtin_actions()));
    Arc::clone(&ACTIONS)
}

/// The actions a person may pick for a step, in the order a picker shows
/// them. The actions that exist only as undos are not here.
pub fn pickable_actions() -> Vec<PickableAction> {
    BuiltinAction::ALL
        .into_iter()
        .filter_map(BuiltinAction::pick)
        .collect()
}

/// An action that needs no connection and, unless it says so, stays on this computer.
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
fn text(label: &str, help: &str) -> InputSpec {
    InputSpec::required(Shape::Text).described(label, help)
}

/// The name of a file, or of a folder to make: one name, with no folder in
/// it. A name that came from an earlier step is checked at the moment it is
/// used.
fn one_name(label: &str, help: &str) -> InputSpec {
    InputSpec::required(Shape::Text)
        .with_rule(TextRule::FileName)
        .described(label, &format!("{help} One name, with no folder in it."))
}

/// A folder picked for this workflow, by its full location, and what the
/// action does there. It is a place, so it is written in the workflow and
/// never taken from an earlier step.
fn folder(place: PlaceKind, label: &str, help: &str) -> InputSpec {
    InputSpec::required(Shape::Text)
        .with_rule(TextRule::FolderLocation)
        .with_place(place)
        .described(label, &format!("{help} Pick it for this workflow."))
}

/// The text by which a runner knows again the exact file its step made or
/// moved. It is filled in from what that step gave back, never by a person.
fn fingerprint(of: &str) -> InputSpec {
    InputSpec::required(Shape::Text).described(
        "Mark of the file",
        &format!("Text by which Sovra knows {of}, as that step gave it back."),
    )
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
    use crate::workflows::WorkflowError;
    use crate::workflows::acted_from::ActedFrom;
    use crate::workflows::actions::{ActionCall, ActionOutcome};
    use crate::workflows::check::{Finding, FindingKind, Severity, check};
    use crate::workflows::definition::{
        AskKind, AskStep, Comparison, Definition, DoStep, EditorOnly, IfStep, Input, Limits,
        OnExpiry, Part, Reference, SCHEMA_VERSION, Step, StepId, Template, When, Who, WorkflowId,
    };
    use crate::workflows::edit::{Edit, RefusalKind, apply_edit};
    use crate::workflows::effects::MAX_FOLDER_LOCATION_BYTES;
    use crate::workflows::flow::layout;
    use crate::workflows::run::{
        Answer, Covered, Effect, JournalEntry, Occurrence, Outcome, RunEvent, RunId, RunState,
        StartedBy, StepPlanned, TriggerEventId, UndoStarted, fold, next, start, undo_key,
    };
    use crate::workflows::summary::{can_do_card, result_words, sentences};

    fn fixed(text: &str) -> Input {
        Input::Value(Value::text(text))
    }

    /// The full location of a folder called `name`, as this computer writes
    /// one.
    fn place(name: &str) -> String {
        if cfg!(windows) {
            format!("C:\\Users\\Sam\\{name}")
        } else {
            format!("/home/sam/{name}")
        }
    }

    /// The full location of the folder called `name` inside [`place`]`(inside)`.
    fn place_under(inside: &str, name: &str) -> String {
        let separator = if cfg!(windows) { '\\' } else { '/' };
        format!("{}{separator}{name}", place(inside))
    }

    /// A folder of the same name somewhere else on this computer.
    fn place_elsewhere(name: &str) -> String {
        if cfg!(windows) {
            format!("D:\\Kim\\{name}")
        } else {
            format!("/home/kim/{name}")
        }
    }

    /// Inputs a person might give `action`, every required one and no other.
    /// A folder is given by its last name below and filled out to its full
    /// location here.
    fn sample(action: BuiltinAction) -> BTreeMap<String, Input> {
        let spec = action.spec();
        named_sample(action)
            .into_iter()
            .map(|(name, value)| {
                let is_folder = spec.inputs[name].rule == Some(TextRule::FolderLocation);
                let value = if is_folder {
                    fixed(&place(value))
                } else {
                    fixed(value)
                };
                (name.to_owned(), value)
            })
            .collect()
    }

    fn named_sample(action: BuiltinAction) -> Vec<(&'static str, &'static str)> {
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
            BuiltinAction::AiAnswer => {
                &[("question", "Which are due?"), ("text", "Rent, on Monday")]
            }
            BuiltinAction::AiYesNo => &[
                ("question", "Is anything due?"),
                ("text", "Rent, on Monday"),
            ],
        };
        given.to_vec()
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
            BuiltinAction::FilesMakeFolder => Value::record([
                ("made", Value::YesNo(true)),
                ("folder", Value::text(place_under("Paid", "2026"))),
            ]),
            BuiltinAction::AiAnswer => Value::record([("answer", Value::text("The rent."))]),
            BuiltinAction::AiYesNo => Value::record([("yes", Value::YesNo(true))]),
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
                StartedBy::ByHand {
                    by: Who::Me,
                    from: ActedFrom::ThisComputer,
                    chat: None,
                },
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
                "ai.answer",
                "ai.yes_no",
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
                        StartedBy::ByHand {
                            by: Who::Me,
                            from: ActedFrom::ThisComputer,
                            chat: None,
                        },
                    ),
                    Err(WorkflowError::NotReady(_))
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
            "The new step would use \"files.move_back\", which exists only to put \
             another step back. It is given what that step made, so it cannot be a step of its \
             own."
        );
        assert_eq!(
            refusal.fix.as_deref(),
            Some("Pick another action for the new step.")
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
            (
                BuiltinAction::AiAnswer,
                "Do: ask the AI \"Which are due?\" about \"Rent, on Monday\".",
            ),
            (
                BuiltinAction::AiYesNo,
                "Do: ask the AI for a yes or no to \"Is anything due?\" about \"Rent, on \
                 Monday\".",
            ),
        ];
        assert_eq!(cases.map(|(action, _)| action), BuiltinAction::ALL);
        for (action, expected) in cases {
            assert_eq!(sentence(action), format!("1. {expected}"));
        }
    }

    #[test]
    fn a_file_that_can_be_chosen_is_a_name_and_the_folder_beside_it() {
        let mut chosen = Vec::new();
        for action in BuiltinAction::ALL {
            let Some((file, folder)) = action.file_and_folder() else {
                continue;
            };
            chosen.push(action);
            let spec = action.spec();
            assert_eq!(
                spec.inputs[file].rule,
                Some(TextRule::FileName),
                "{action:?}"
            );
            assert!(spec.inputs[folder].place.is_some(), "{action:?}");
        }
        assert_eq!(
            chosen,
            [
                BuiltinAction::FilesReadText,
                BuiltinAction::FilesCopy,
                BuiltinAction::FilesMove,
            ]
        );
    }

    #[test]
    fn what_an_action_is_used_for_is_one_of_the_things_it_gives_back() {
        for action in BuiltinAction::ALL {
            let gives: Vec<String> = action.spec().output.into_keys().collect();
            match action.main_output() {
                Some(main) => {
                    assert!(gives.iter().any(|field| field == main), "{action:?}");
                    assert!(!action.is_a_mark(main), "{action:?}");
                }
                // One that only puts another back is no step, and what it
                // says is used by nobody.
                None => assert!(gives.is_empty() || action.pick().is_none(), "{action:?}"),
            }
        }
        // Every mark is a file's, and nothing else is one.
        let marks: Vec<(BuiltinAction, String)> = BuiltinAction::ALL
            .into_iter()
            .flat_map(|action| {
                action
                    .spec()
                    .output
                    .into_keys()
                    .map(move |field| (action, field))
            })
            .filter(|(action, field)| action.is_a_mark(field))
            .collect();
        assert_eq!(
            marks,
            [BuiltinAction::FilesCopy, BuiltinAction::FilesMove]
                .map(|action| (action, "fingerprint".to_owned()))
        );
    }

    /// Regression: only inputs had labels, so what an action gives back was
    /// called by the name it is saved with: "the made from step 1".
    #[test]
    fn everything_an_action_gives_back_has_a_name_that_reads_well() {
        let mut read = Vec::new();
        for action in BuiltinAction::ALL {
            let definition = one_step(action);
            let mut called = BTreeSet::new();
            for (field, shape) in action.spec().output {
                let label = action
                    .output_label(&field)
                    .unwrap_or_else(|| panic!("{}.{field} has no label", action.name()));
                let alone = label.words();
                // Nothing of how it is saved shows, and no two things one
                // step gives back are called the same.
                assert!(!alone.contains('_'), "{alone}");
                assert_eq!(alone, alone.trim(), "{alone}");
                assert!(called.insert(alone.clone()), "{alone} is there twice");
                // A yes or no is asked about, and a thing is named.
                let opening = if shape == Shape::YesNo {
                    "whether the "
                } else {
                    "the "
                };
                assert!(alone.starts_with(opening), "{alone}");
                assert_eq!(label.after.is_empty(), shape != Shape::YesNo, "{alone}");
                read.push(result_words(
                    &definition,
                    &Reference::new("only", [field.as_str()]),
                ));
            }
            // A name nothing goes by has no label.
            assert_eq!(action.output_label("nothing"), None);
            assert_eq!(action.output_label(""), None);
        }
        assert_eq!(
            read,
            [
                "the note from step 1",
                "the number of files from step 1",
                "the files from step 1",
                "whether the list from step 1 was cut short",
                "whether the text from step 1 was cut short",
                "the text from step 1",
                "the copy from step 1",
                "the mark of the copy from step 1",
                "the file from step 1",
                "the mark of the file from step 1",
                "the folder from step 1",
                "whether the folder from step 1 was new",
                "the AI's answer from step 1",
                "whether the AI's answer from step 1 was yes",
            ]
        );
    }

    #[test]
    fn a_yes_or_no_from_an_earlier_step_reads_as_one_wherever_it_is_used() {
        let look = |id: &str, field: &str| {
            Step::If(IfStep {
                id: StepId::from(id),
                left: Reference::new("make", [field]),
                test: Comparison::Equals {
                    value: Input::Value(Value::YesNo(true)),
                },
                then: Vec::new(),
                otherwise: Vec::new(),
            })
        };
        let told = BTreeMap::from([(
            "text".to_owned(),
            Input::Template(Template(vec![
                Part::Text("New: ".to_owned()),
                Part::From(Reference::new("make", ["made"])),
            ])),
        )]);
        let definition = workflow(vec![
            do_step(
                "make",
                BuiltinAction::FilesMakeFolder,
                sample(BuiltinAction::FilesMakeFolder),
            ),
            look("new", "made"),
            do_step("tell", BuiltinAction::ChatSay, told),
        ]);
        assert_eq!(
            lines(&definition)[2..],
            [
                "2. If [whether the folder from step 1 was new] is yes:",
                "3. Do: say \"New: [whether the folder from step 1 was new]\" in this \
                 workflow's chat.",
            ]
        );
    }

    #[test]
    fn a_step_that_uses_an_earlier_result_reads_naturally() {
        let mut moving = sample(BuiltinAction::FilesMove);
        moving.insert(
            "file".to_owned(),
            Input::From(Reference::new("copy", ["file"])),
        );
        moving.insert("from".to_owned(), fixed(&place("Archive")));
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
                "2. Do: move [the copy from step 1] from \"Archive\" into \"Paid\".",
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
             already there if [the replace from a step that was removed] is yes."
        );
        assert_eq!(
            moving(Some(Input::Blank {
                ask: "Replace a file that is there?".to_owned()
            })),
            "1. Do: move \"a.pdf\" from \"Inbox\" into \"Paid\", replacing any file of that name \
             already there if (to fill in: \"Replace a file that is there?\") is yes."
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
            stand_ins: BTreeMap::new(),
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
            Some(TextRule::OwnForm) => Value::text("[]"),
            Some(TextRule::FolderLocation) => Value::text(place(&format!("Other-{name}"))),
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
                    stand_ins: BTreeMap::new(),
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
    fn only_a_question_to_the_ai_leaves_this_computer_and_nothing_needs_a_connection() {
        for action in BuiltinAction::ALL {
            let spec = action.spec();
            let name = action.name();
            let asks = action.asks_the_ai();
            assert_eq!(spec.sends_to.as_deref(), asks.then_some(YOUR_AI), "{name}");
            assert_eq!(spec.connection, None, "{name}");
            assert!(spec.declared_class.is_some(), "{name}");
            assert_eq!(spec.leaves_computer(), asks, "{name}");
            assert_eq!(spec.facts().leaves_computer, asks, "{name}");
            assert!(!spec.touches.is_empty(), "{name}");
        }
        // The card for a workflow that uses all of them names the one place that
        // anything goes to.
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
        assert_eq!(card.sends, ["The AI you chose for your chats"]);
        // Every folder is listed in full, under what is done there. A copy
        // reads the folder it copies from and changes the one it copies into.
        let at = |name: &str| format!("Files in a folder: \"{}\"", place(name));
        assert_eq!(
            card.reads,
            [at("Inbox"), "What you give the AI to read".to_owned()]
        );
        assert_eq!(
            card.changes,
            [
                "Notifications on this computer. This cannot be put back".to_owned(),
                "This workflow's chat. This cannot be put back".to_owned(),
                "Notes in your Artifacts. There is a way back, but Sovra cannot do it for you yet"
                    .to_owned(),
                format!(
                    "{}. There is a way back, but Sovra cannot do it for you yet",
                    at("Archive")
                ),
                format!(
                    "{}. There is a way back, but Sovra cannot do it for you yet",
                    at("Inbox")
                ),
                format!(
                    "{}. There is a way back, but Sovra cannot do it for you yet",
                    at("Paid")
                ),
                format!("{}. This cannot be put back", at("Paid")),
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
            (BuiltinAction::AiAnswer, Reads),
            (BuiltinAction::AiYesNo, Reads),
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
            assert_eq!(planned.leaves_computer, action.asks_the_ai(), "{name}");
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
                assert_eq!(
                    run.state().undo_for(&planned.step),
                    Err(WorkflowError::NothingToPutBack),
                    "{name}"
                );
                continue;
            };
            // The journal fills the undo in, and the fold takes that entry.
            let undo = run
                .state()
                .undo_for(&planned.step)
                .unwrap_or_else(|why| panic!("the undo of {name} could not be filled in: {why}"));
            assert_eq!(undo.action, declared.action, "{name}");
            let back = BuiltinAction::named(&declared.action).unwrap().spec();
            let taken: BTreeSet<&String> = back.inputs.keys().collect();
            assert_eq!(undo.inputs.keys().collect::<BTreeSet<_>>(), taken, "{name}");
            for (input, wanted) in &back.inputs {
                assert_eq!(wanted.refuses(&undo.inputs[input]), None, "{name}: {input}");
            }
            run.write(RunEvent::UndoStarted(undo.clone()));
            // The call a runner is handed: the undo action under the class
            // the run recorded for it when it started.
            let call = ActionCall::for_undo(&run.state(), &undo, Timestamp(9_000)).unwrap();
            assert_eq!(call.action, declared.action, "{name}");
            assert_eq!(call.inputs, undo.inputs, "{name}");
            assert_eq!(call.class, EffectClass::RepeatSafe, "{name}");
            assert!(!call.leaves_computer, "{name}");
            assert_eq!(
                run.state().action_facts(&declared.action),
                back.facts(),
                "{name}"
            );
        }
    }

    #[test]
    fn each_undo_is_given_what_its_step_made() {
        let step = StepId::from("only");
        let undo_of = |action: BuiltinAction| {
            let mut run = Run::new(one_step(action));
            let planned = run.run_step();
            run.write(RunEvent::finished(&planned, sample_result(action)));
            run.state().undo_for(&step).unwrap()
        };
        let text = |pairs: &[(&str, String)]| -> BTreeMap<String, Value> {
            pairs
                .iter()
                .map(|(name, value)| ((*name).to_owned(), Value::text(value.clone())))
                .collect()
        };
        // The note the step saved.
        assert_eq!(
            undo_of(BuiltinAction::NoteSave).inputs,
            text(&[("note", "note-1".to_owned())])
        );
        // The copy, where the step put it, by the mark the step gave back.
        assert_eq!(
            undo_of(BuiltinAction::FilesCopy).inputs,
            text(&[
                ("file", "a-copy.pdf".to_owned()),
                ("folder", place("Archive")),
                ("fingerprint", "c0ffee".to_owned()),
            ])
        );
        // The file, out of where it went and back to where it came from.
        assert_eq!(
            undo_of(BuiltinAction::FilesMove).inputs,
            text(&[
                ("file", "a.pdf".to_owned()),
                ("out_of", place("Paid")),
                ("back_into", place("Inbox")),
                ("fingerprint", "c0ffee".to_owned()),
            ])
        );
    }

    #[test]
    fn an_undo_that_cannot_be_filled_in_is_refused_in_plain_words() {
        fn cannot<T>(why: &str) -> Result<T, WorkflowError> {
            Err(WorkflowError::CannotPutBack(format!(
                "Sovra cannot put this step back: {why}."
            )))
        }
        let step = StepId::from("only");
        // Nobody ever learnt what the copy gave back, and its undo needs the
        // mark of the copy to know which file it may remove.
        let mut run = Run::new(one_step(BuiltinAction::FilesCopy));
        let planned = run.run_step();
        run.write(RunEvent::unknown(&planned, "No answer came back."));
        let never_learnt =
            cannot("Sovra never learnt what the step gave back, and putting it back needs that");
        assert_eq!(run.state().undo_for(&step), never_learnt);
        // A driver that fills the entry in by hand is refused by the journal
        // for the same reason.
        let state = run.state();
        let by_hand = UndoStarted {
            step: step.clone(),
            occurrence: Occurrence::default(),
            key: undo_key(
                state.workflow().unwrap(),
                state.trigger().unwrap(),
                &planned.path,
                &Occurrence::default(),
            ),
            action: BuiltinAction::FilesRemoveCopy.action_name(),
            inputs: BTreeMap::from([
                ("file".to_owned(), Value::text("a-copy.pdf")),
                ("folder".to_owned(), Value::text(place("Archive"))),
                ("fingerprint".to_owned(), Value::text("anything")),
            ]),
        };
        let entry = state.entry(1, Timestamp(1_000), RunEvent::UndoStarted(by_hand.clone()));
        assert_eq!(state.check(&entry).map(|()| by_hand.clone()), never_learnt);
        assert_eq!(
            ActionCall::for_undo(&state, &by_hand, Timestamp(9_000)).map(|_| by_hand),
            never_learnt
        );

        // What the step gave back does not hold what the undo needs.
        let mut run = Run::new(one_step(BuiltinAction::FilesCopy));
        let planned = run.run_step();
        run.write(RunEvent::finished(
            &planned,
            Value::record([("file", Value::text("a-copy.pdf"))]),
        ));
        assert_eq!(
            run.state().undo_for(&step),
            cannot(
                "what the step gave back does not hold the fingerprint, and putting it back \
                 needs that"
            )
        );
        // It holds it, and it is not what the undo action takes.
        let mut run = Run::new(one_step(BuiltinAction::FilesCopy));
        let planned = run.run_step();
        run.write(RunEvent::finished(
            &planned,
            Value::record([
                ("file", Value::text("a-copy.pdf")),
                ("fingerprint", Value::number(7)),
            ]),
        ));
        assert_eq!(
            run.state().undo_for(&step),
            cannot(
                "what it would be given for \"fingerprint\" cannot be used, because it must be \
                 text and it is a number"
            )
        );

        // The pure rule, part by part.
        let declared = BuiltinAction::FilesCopy.spec().undo.unwrap();
        let rules = BuiltinAction::FilesRemoveCopy.spec().facts().inputs;
        let given = resolved(&sample(BuiltinAction::FilesCopy));
        let result = sample_result(BuiltinAction::FilesCopy);
        assert_eq!(
            declared
                .fill(&given, Some(&result), &rules)
                .map(|filled| filled.into_keys().collect::<Vec<_>>()),
            Ok(vec![
                "file".to_owned(),
                "fingerprint".to_owned(),
                "folder".to_owned()
            ])
        );
        let mut without = given.clone();
        without.remove("into");
        assert_eq!(
            declared.fill(&without, Some(&result), &rules),
            cannot("the step was not given its \"into\", and putting it back needs that")
        );
        // A step that was given a folder its undo may not use.
        let mut outside = given.clone();
        outside.insert("into".to_owned(), Value::text("Archive/../.."));
        assert!(matches!(
            declared.fill(&outside, Some(&result), &rules),
            Err(WorkflowError::CannotPutBack(reason))
                if reason.starts_with(
                    "Sovra cannot put this step back: what it would be given for \"folder\" \
                     cannot be used, because a folder is given by its full location"
                )
        ));
        // An undo action that needs something its declaration never fills.
        let mut needy = rules;
        needy.insert("reason".to_owned(), InputSpec::required(Shape::Text));
        assert_eq!(
            declared.fill(&given, Some(&result), &needy),
            cannot("nothing says where the \"reason\" it needs comes from")
        );
        // With no rules recorded there is nothing to check against.
        assert!(
            declared
                .fill(&given, Some(&result), &BTreeMap::new())
                .is_ok()
        );
    }

    #[test]
    fn the_way_back_reads_as_a_sentence_beside_its_step() {
        let cases = [
            (
                BuiltinAction::NoteSave,
                "The way back: remove the note from step 1.",
            ),
            (
                BuiltinAction::FilesCopy,
                "The way back: remove the copy \"a-copy.pdf\" from \"Archive\".",
            ),
            (
                BuiltinAction::FilesMove,
                "The way back: move \"a.pdf\" back out of \"Paid\" into \"Inbox\".",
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
            from: ActedFrom::ThisComputer,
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

    /// What the checker says about what the one step of `action` is given,
    /// when its input `name` is `value`.
    fn about_input(action: BuiltinAction, name: &str, value: &str) -> Vec<String> {
        let mut definition = one_step(action);
        only(&mut definition)
            .inputs
            .insert(name.to_owned(), fixed(value));
        // An action that only puts another back is refused as a step too;
        // this is about what it is given.
        check(&definition, &builtin_actions())
            .findings
            .into_iter()
            .filter(|finding| finding.kind == FindingKind::Input)
            .map(|finding| finding.message)
            .collect()
    }

    #[test]
    fn a_file_is_one_name_and_a_folder_is_a_full_location() {
        let folders = ["folder", "from", "into", "out_of", "back_into"];
        // Text that is read as it is.
        let free_text = ["title", "text", "note", "fingerprint", "question"];
        for action in BuiltinAction::ALL {
            for (name, input) in &action.spec().inputs {
                let name = name.as_str();
                let expected = if input.shape != Shape::Text || free_text.contains(&name) {
                    None
                } else if folders.contains(&name) {
                    Some(TextRule::FolderLocation)
                } else {
                    Some(TextRule::FileName)
                };
                assert_eq!(input.rule, expected, "{}: {name}", action.name());
                // A folder is a place, and nothing else here is one.
                assert_eq!(
                    input.place.is_some(),
                    folders.contains(&name),
                    "{}: {name}",
                    action.name()
                );
            }
        }
        // No file name takes a folder, a drive or a way out of its folder.
        for action in BuiltinAction::ALL {
            let spec = action.spec();
            let names = spec
                .inputs
                .iter()
                .filter(|(_, input)| input.rule == Some(TextRule::FileName));
            for (name, input) in names {
                let label = &input.label;
                for path in ["../Paid", "Paid/2026", "C:\\Paid", "/home/sam", "..", ""] {
                    assert_eq!(
                        about_input(action, name, path),
                        [format!(
                            "Step 1 cannot use what it is given for \"{label}\": a file name may \
                             not be empty or name a folder."
                        )],
                        "{}: {name} = {path:?}",
                        action.name()
                    );
                }
            }
        }
        // No folder takes anything but the full location of one folder.
        let separator = if cfg!(windows) { '\\' } else { '/' };
        let inbox = place("Inbox");
        let not_full = if cfg!(windows) {
            "a folder is given by its full location, which starts with a drive such as \"C:\\\""
        } else {
            "a folder is given by its full location, which starts with \"/\""
        };
        let not_plain = "a folder's location may not hold \".\", \"..\" or an empty part";
        let cases = [
            // A name alone is not where a folder is.
            ("Paid".to_owned(), not_full),
            (String::new(), not_full),
            (format!("..{separator}Paid"), not_full),
            (format!("~{separator}Paid"), not_full),
            // No way up, no way round, and no part left empty.
            (format!("{inbox}{separator}..{separator}Kim"), not_plain),
            (format!("{inbox}{separator}."), not_plain),
            (format!("{inbox}{separator}{separator}Paid"), not_plain),
            (format!("{inbox}{separator}"), not_plain),
            (
                format!("{inbox}{separator}Pa\u{200B}id"),
                "it holds characters that do not show",
            ),
            (
                format!("{inbox}\nPaid"),
                "a folder's location may not hold a line break or a tab",
            ),
            (
                format!(
                    "{inbox}{separator}{}",
                    "n".repeat(MAX_FOLDER_LOCATION_BYTES)
                ),
                "that folder's location is too long for Sovra to keep",
            ),
        ];
        for action in BuiltinAction::ALL {
            let spec = action.spec();
            for (name, input) in spec
                .inputs
                .iter()
                .filter(|(_, input)| input.place.is_some())
            {
                let label = &input.label;
                for (location, why) in &cases {
                    assert_eq!(
                        about_input(action, name, location),
                        [format!(
                            "Step 1 cannot use what it is given for \"{label}\": {why}."
                        )],
                        "{}: {name} = {location:?}",
                        action.name()
                    );
                }
                // The full location of a folder is taken, the top folder too.
                let top = if cfg!(windows) { "C:\\" } else { "/" };
                for good in [inbox.as_str(), top] {
                    assert_eq!(
                        about_input(action, name, good),
                        [] as [&str; 0],
                        "{}: {name} = {good:?}",
                        action.name()
                    );
                }
            }
        }
    }

    /// What can be wrong with one input, and what gives rise to it. `None`
    /// leaves the input out.
    fn faults_of(input: &InputSpec) -> Vec<(FindingKind, Option<Input>)> {
        let from = |step: &str, field: &str| Reference::new(step, [field]);
        let wrong_kind = match input.shape {
            Shape::YesNo => Value::text("yes"),
            Shape::Text | Shape::Number | Shape::List(_) | Shape::Record(_) => Value::YesNo(true),
        };
        let mut faults = vec![
            (FindingKind::Input, Some(Input::Value(wrong_kind))),
            (
                FindingKind::Blank,
                Some(Input::Blank {
                    ask: "Which one?".to_owned(),
                }),
            ),
            (
                FindingKind::Reference,
                Some(Input::From(from("ghost", "folder"))),
            ),
            (
                FindingKind::Reference,
                Some(Input::From(from("made", "nothing"))),
            ),
            (
                FindingKind::Reference,
                Some(Input::Template(Template(vec![
                    Part::Text("In ".to_owned()),
                    Part::From(from("ghost", "folder")),
                ]))),
            ),
            (FindingKind::HiddenCharacters, Some(fixed("Pa\u{200B}id"))),
            (
                FindingKind::SecretLooking,
                Some(fixed("sk-live-4f9a8b7c6d5e4f3a2b1c")),
            ),
        ];
        if input.required {
            faults.push((FindingKind::Input, None));
        }
        if input.place.is_some() {
            let earlier = Input::From(from("made", "folder"));
            faults.push((FindingKind::PlaceFromEarlierStep, Some(earlier)));
        }
        if !input.several_lines {
            faults.push((FindingKind::LineBreak, Some(fixed("one\ntwo"))));
        }
        faults
    }

    /// Whoever shows a finding beside its field goes by this name and by
    /// nothing else.
    #[test]
    fn every_finding_about_an_input_names_it() {
        let catalogue = builtin_actions();
        for action in BuiltinAction::ALL {
            let found = |name: &str, given: Option<&Input>| -> Vec<Finding> {
                let mut inputs = sample(action);
                inputs.remove(name);
                inputs.extend(given.map(|given| (name.to_owned(), given.clone())));
                let made = BuiltinAction::FilesMakeFolder;
                let steps = workflow(vec![
                    do_step("made", made, sample(made)),
                    do_step("only", action, inputs),
                ]);
                check(&steps, &catalogue).findings
            };
            let mut all: Vec<(String, FindingKind, Option<Input>)> = action
                .spec()
                .inputs
                .iter()
                .flat_map(|(name, input)| {
                    faults_of(input)
                        .into_iter()
                        .map(|(kind, given)| (name.clone(), kind, given))
                })
                .collect();
            // Names the action does not take.
            all.push(("colour".to_owned(), FindingKind::Input, Some(fixed("red"))));
            let key = "api_key".to_owned();
            all.push((key, FindingKind::SecretLooking, Some(fixed("x"))));
            for (name, kind, given) in all {
                let about = format!("{}: {name} = {given:?}", action.name());
                let findings = found(&name, given.as_ref());
                assert!(
                    findings.iter().any(|finding| finding.kind == kind),
                    "{about}: no {kind:?} in {findings:?}"
                );
                for finding in findings {
                    // These two are about the step as a whole: it may be no
                    // step at all, and it could now replace a file.
                    let whole = matches!(
                        finding.kind,
                        FindingKind::UndoOnlyAction | FindingKind::NeedsAskFirst
                    );
                    let expected = (!whole).then(|| name.clone());
                    assert_eq!(finding.input, expected, "{about}: {}", finding.message);
                    assert_eq!(finding.step, Some(StepId::from("only")), "{about}");
                }
            }
        }
    }

    #[test]
    fn a_word_spelled_like_another_fields_label_does_not_lead_to_that_field() {
        let catalogue = builtin_actions();
        // A blank whose question is the label of another field.
        for action in BuiltinAction::ALL {
            let spec = action.spec();
            for asked in spec.inputs.keys() {
                for (other, alike) in &spec.inputs {
                    if other == asked {
                        continue;
                    }
                    let mut definition = one_step(action);
                    only(&mut definition).inputs.insert(
                        asked.clone(),
                        Input::Blank {
                            ask: alike.label.clone(),
                        },
                    );
                    let blanks: Vec<Finding> = check(&definition, &catalogue)
                        .findings
                        .into_iter()
                        .filter(|finding| finding.kind == FindingKind::Blank)
                        .collect();
                    let [blank] = blanks.as_slice() else {
                        panic!("{}: {asked}: {blanks:?}", action.name());
                    };
                    let quoted = format!("\"{}\"", alike.label);
                    assert!(blank.message.contains(&quoted), "{}", blank.message);
                    assert_eq!(blank.input.as_ref(), Some(asked), "{}", action.name());
                }
            }
        }

        // A step called like a field, and a file called like another one. The
        // step's name is in no sentence: nobody but the helper knows it.
        let mut definition = one_step(BuiltinAction::FilesMove);
        let step = only(&mut definition);
        step.inputs
            .insert("file".to_owned(), fixed("Folder to move into"));
        step.inputs.insert(
            "replace".to_owned(),
            Input::From(Reference::new("Folder to move from", ["folder"])),
        );
        let found: Vec<Finding> = check(&definition, &catalogue)
            .findings
            .into_iter()
            .filter(|finding| finding.kind == FindingKind::Reference)
            .collect();
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(!found[0].message.contains("Folder to move from"));
        assert_eq!(found[0].input.as_deref(), Some("replace"));
        only(&mut definition).inputs.remove("into");
        let missing: Vec<Option<String>> = check(&definition, &catalogue)
            .findings
            .into_iter()
            .filter(|finding| finding.kind == FindingKind::Input)
            .map(|finding| finding.input)
            .collect();
        assert_eq!(missing, [Some("into".to_owned())]);
    }

    #[test]
    fn a_folder_is_written_in_the_workflow_and_never_handed_on_by_a_step() {
        let catalogue = builtin_actions();
        for pick in pickable_actions() {
            let action = pick.action;
            let spec = action.spec();
            for (name, _) in spec.places() {
                let label = &spec.inputs[name].label;
                let steps = |given: Input| {
                    let mut inputs = sample(action);
                    inputs.insert(name.to_owned(), given);
                    workflow(vec![
                        do_step(
                            "made",
                            BuiltinAction::FilesMakeFolder,
                            sample(BuiltinAction::FilesMakeFolder),
                        ),
                        do_step("only", action, inputs),
                    ])
                };
                let found = |given: Input| -> Vec<(FindingKind, String)> {
                    check(&steps(given), &catalogue)
                        .findings
                        .into_iter()
                        .map(|finding| (finding.kind, finding.message))
                        .collect()
                };
                let refused = [(
                    FindingKind::PlaceFromEarlierStep,
                    format!(
                        "Step 2 is given its folder (\"{label}\") by an earlier step. Type or \
                         pick the folder for step 2; a folder cannot come from an earlier step."
                    ),
                )];
                // The folder an earlier step made, and text built round one.
                let from_earlier = Input::From(Reference::new("made", ["folder"]));
                assert_eq!(found(from_earlier.clone()), refused, "{}", pick.title);
                let built = Input::Template(Template(vec![
                    Part::From(Reference::new("made", ["folder"])),
                    Part::Text("/more".to_owned()),
                ]));
                assert_eq!(found(built), refused, "{}", pick.title);
                // Even a template of fixed words: a place is a value or a blank.
                assert_eq!(
                    found(Input::Template(Template::plain(place("Inbox")))),
                    refused,
                    "{}",
                    pick.title
                );
                // A blank is allowed: the person picks the folder later.
                let blank = found(Input::Blank {
                    ask: "Which folder?".to_owned(),
                });
                assert_eq!(
                    blank.iter().map(|(kind, _)| *kind).collect::<Vec<_>>(),
                    [FindingKind::Blank],
                    "{}",
                    pick.title
                );
                // An edit that would bring it in is refused, with what to do.
                let refusal = apply_edit(
                    &steps(fixed(&place("Inbox"))),
                    &Edit::SetInput {
                        step: StepId::from("only"),
                        input: name.to_owned(),
                        give: from_earlier,
                    },
                    &catalogue,
                )
                .unwrap_err();
                assert_eq!(refusal.kind, RefusalKind::PlaceFromEarlierStep);
                assert_eq!(
                    refusal.to_string(),
                    "Step 2 would be given its folder by an earlier step. A folder is written \
                     in the workflow, so that nothing a step reads can change where the \
                     workflow reaches. Type or pick the folder for step 2."
                );
                assert_eq!(refusal.steps, [StepId::from("only")]);
            }
        }
    }

    #[test]
    fn a_run_started_some_other_way_never_takes_a_folder_from_a_step() {
        // The checker refuses this workflow, so it is started by hand here,
        // as a driver that skipped the checker would.
        let catalogue = builtin_actions();
        let mut moving = sample(BuiltinAction::FilesMove);
        moving.insert(
            "into".to_owned(),
            Input::From(Reference::new("made", ["folder"])),
        );
        let definition = workflow(vec![
            do_step(
                "made",
                BuiltinAction::FilesMakeFolder,
                sample(BuiltinAction::FilesMakeFolder),
            ),
            do_step("move", BuiltinAction::FilesMove, moving),
        ]);
        assert!(!check(&definition, &catalogue).is_ready());
        let first = RunEvent::Started {
            run: RunId::from("run-1"),
            workflow: definition.id.clone(),
            definition: definition.hash(),
            trigger: TriggerEventId::by_hand("press-1"),
            input: BTreeMap::new(),
            started_by: StartedBy::ByHand {
                by: Who::Me,
                from: ActedFrom::ThisComputer,
                chat: None,
            },
            run_time_ms: definition.limits.run_time_ms,
            actions: definition
                .actions()
                .into_iter()
                .map(|name| (name.clone(), catalogue.facts(name)))
                .collect(),
            trial: None,
        };
        let mut run = Run {
            definition,
            entries: Vec::new(),
        };
        run.write(first);
        let planned = run.run_step();
        run.write(RunEvent::finished(
            &planned,
            sample_result(BuiltinAction::FilesMakeFolder),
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
                    "Step 2 is given its folder (\"Folder to move into\") by an earlier step, \
                     and a folder must be written in the workflow, so Sovra did not start it."
                );
            }
            other => panic!("expected the run to end at the move, got {other:?}"),
        }
    }

    #[test]
    fn making_a_folder_gives_back_where_it_is() {
        let spec = BuiltinAction::FilesMakeFolder.spec();
        assert_eq!(
            spec.output,
            shapes([("made", Shape::YesNo), ("folder", Shape::Text)])
        );
        let result = sample_result(BuiltinAction::FilesMakeFolder);
        assert_eq!(
            ActionOutcome::happened(&spec, result.clone()),
            ActionOutcome::Happened {
                result: result.clone()
            }
        );
        // What it gives back is a location a later step may be given: a
        // person picks it, and it is written into that step as a value.
        let made = result
            .at(&["folder".to_owned()])
            .cloned()
            .expect("the result holds the folder");
        assert_eq!(made, Value::text(place_under("Paid", "2026")));
        for action in [BuiltinAction::FilesList, BuiltinAction::FilesMove] {
            for (name, _) in action.spec().places() {
                let Value::Text(location) = &made else {
                    panic!("a location is text");
                };
                assert_eq!(about_input(action, name, location), [] as [&str; 0]);
            }
        }
    }

    #[test]
    fn every_input_has_a_label_and_a_line_of_help() {
        for action in BuiltinAction::ALL {
            let spec = action.spec();
            let mut labels = BTreeSet::new();
            for (name, input) in &spec.inputs {
                let about = format!("{}: {name}", action.name());
                assert!(!input.label.trim().is_empty(), "{about} has no label");
                assert!(input.label.len() <= 40, "{about}: {}", input.label);
                assert!(
                    input.label.starts_with(char::is_uppercase) && !input.label.ends_with('.'),
                    "{about}: {}",
                    input.label
                );
                assert!(
                    labels.insert(input.label.as_str()),
                    "{about}: label used twice"
                );
                // One line, whole sentences, and none of the code's own words.
                assert!(input.help.ends_with('.'), "{about}: {}", input.help);
                assert!(!input.help.contains('\n'), "{about}");
                assert!(input.help.len() <= 160, "{about}: {}", input.help);
                let lowered = format!("{} {}", input.label, input.help).to_lowercase();
                for word in [
                    "node", "saga", "payload", "dag", "path", "string", "boolean", "input",
                ] {
                    assert!(
                        !lowered
                            .split(|letter: char| !letter.is_alphanumeric())
                            .any(|part| part == word),
                        "{about} says \"{word}\""
                    );
                }
            }
            // A run keeps what an input must be and not the words for it, so
            // rewording one never changes a journal.
            for (name, recorded) in &spec.facts().inputs {
                let declared = &spec.inputs[name];
                assert_eq!(recorded.label, "");
                assert_eq!(recorded.help, "");
                assert_eq!(recorded.shape, declared.shape);
                assert_eq!(recorded.required, declared.required);
                assert_eq!(recorded.rule, declared.rule);
                assert_eq!(recorded.place, declared.place);
            }
        }
        let saved = serde_json::to_string(&BuiltinAction::FilesMove.spec().facts().inputs).unwrap();
        assert_eq!(
            saved,
            r#"{"file":{"shape":"text","required":true,"rule":"file_name"},"from":{"shape":"text","required":true,"rule":"folder_location","place":"changes"},"into":{"shape":"text","required":true,"rule":"folder_location","place":"changes"},"replace":{"shape":"yes_no","required":false}}"#
        );
    }

    #[test]
    fn the_card_and_the_yes_show_every_folder_in_full() {
        let catalogue = builtin_actions();
        let zone = LocalZone::utc();
        // Two folders of one name read the same in a sentence, which shows a
        // folder by the name a person calls it.
        let moving = |into: &str| {
            let mut inputs = sample(BuiltinAction::FilesMove);
            inputs.insert("into".to_owned(), fixed(into));
            inputs
        };
        let here = workflow(vec![do_step(
            "only",
            BuiltinAction::FilesMove,
            moving(&place("Paid")),
        )]);
        let there = workflow(vec![do_step(
            "only",
            BuiltinAction::FilesMove,
            moving(&place_elsewhere("Paid")),
        )]);
        assert_eq!(lines(&here), lines(&there));
        // The card tells them apart, and so does what is shown beside a yes.
        let card = can_do_card(&there, &catalogue, &zone);
        assert_eq!(card.reads, [] as [&str; 0]);
        assert_eq!(
            card.changes,
            [
                format!(
                    "Files in a folder: \"{}\". There is a way back, but Sovra cannot do it for you yet",
                    place("Inbox")
                ),
                format!(
                    "Files in a folder: \"{}\". There is a way back, but Sovra cannot do it for you yet",
                    place_elsewhere("Paid")
                ),
            ]
        );
        assert_ne!(card, can_do_card(&here, &catalogue, &zone));
        let covered = |into: &str| Covered {
            step: StepId::from("only"),
            occurrence: Occurrence::default(),
            action: BuiltinAction::FilesMove.action_name(),
            connection: None,
            inputs: resolved(&moving(into)),
            class: EffectClass::CanBeUndone,
            leaves_computer: false,
            undo: None,
            stand_ins: BTreeMap::new(),
        };
        let elsewhere = covered(&place_elsewhere("Paid"));
        assert_eq!(
            elsewhere.words(&catalogue),
            covered(&place("Paid")).words(&catalogue)
        );
        assert_eq!(
            elsewhere.places(&catalogue),
            [
                format!(
                    "Folder to move from: it can change things in \"{}\".",
                    place("Inbox")
                ),
                format!(
                    "Folder to move into: it can change things in \"{}\".",
                    place_elsewhere("Paid")
                ),
            ]
        );
        // A copy reads one folder and changes another.
        let copy = Covered {
            action: BuiltinAction::FilesCopy.action_name(),
            inputs: resolved(&sample(BuiltinAction::FilesCopy)),
            ..covered(&place("Paid"))
        };
        assert_eq!(
            copy.places(&catalogue),
            [
                format!(
                    "Folder to copy from: it can read from \"{}\".",
                    place("Inbox")
                ),
                format!(
                    "Folder to copy into: it can change things in \"{}\".",
                    place("Archive")
                ),
            ]
        );
        // A folder still to be picked, and one a step would hand on, are
        // listed for what they are.
        let mut unpicked = here.clone();
        only(&mut unpicked).inputs.insert(
            "into".to_owned(),
            Input::Blank {
                ask: "Which folder?".to_owned(),
            },
        );
        assert_eq!(
            can_do_card(&unpicked, &catalogue, &zone).changes[1],
            "Files in a folder: not chosen yet. There is a way back, but Sovra cannot do it for you yet"
        );
        // The top folder has no name of its own, so it is shown as it is.
        let top = if cfg!(windows) { "C:\\" } else { "/" };
        let mut whole_disk = here;
        only(&mut whole_disk)
            .inputs
            .insert("into".to_owned(), fixed(top));
        assert_eq!(
            lines(&whole_disk).remove(1),
            format!("1. Do: move \"a.pdf\" from \"Inbox\" into \"{top}\".")
        );
    }

    #[test]
    fn another_folder_of_the_same_name_is_told_apart_wherever_it_is_listed_in_full() {
        let catalogue = builtin_actions();
        let zone = LocalZone::utc();
        let mut folders = 0;
        for action in BuiltinAction::ALL {
            let spec = action.spec();
            let covered = |inputs: &BTreeMap<String, Input>| Covered {
                step: StepId::from("only"),
                occurrence: Occurrence::default(),
                action: action.action_name(),
                connection: None,
                inputs: resolved(inputs),
                class: EffectClass::Final,
                leaves_computer: false,
                undo: None,
                stand_ins: BTreeMap::new(),
            };
            let base = sample(action);
            for (name, last_name) in named_sample(action) {
                if spec.inputs[name].place.is_none() {
                    continue;
                }
                folders += 1;
                let mut elsewhere = base.clone();
                elsewhere.insert(name.to_owned(), fixed(&place_elsewhere(last_name)));
                let about = format!("{}: {name}", action.name());
                // The sentence names a folder as a person does, so it reads
                // the same.
                let here = workflow(vec![do_step("only", action, base.clone())]);
                let there = workflow(vec![do_step("only", action, elsewhere.clone())]);
                assert_eq!(lines(&here), lines(&there), "{about}");
                assert_eq!(
                    covered(&base).words(&catalogue),
                    covered(&elsewhere).words(&catalogue),
                    "{about}"
                );
                // The card and the lines beside a yes give it in full.
                assert_ne!(
                    can_do_card(&here, &catalogue, &zone),
                    can_do_card(&there, &catalogue, &zone),
                    "{about}"
                );
                let places = covered(&elsewhere).places(&catalogue);
                assert_ne!(covered(&base).places(&catalogue), places, "{about}");
                assert!(
                    places
                        .iter()
                        .any(|line| line.contains(&place_elsewhere(last_name))),
                    "{about}: {places:?}"
                );
            }
        }
        assert_eq!(folders, 10);
    }

    #[test]
    fn a_place_a_step_did_not_name_before_is_said_exactly() {
        use crate::workflows::edit::{WideningKind, widenings};
        let catalogue = builtin_actions();
        let before = one_step(BuiltinAction::FilesMove);
        let widened = |after: &Definition| -> Vec<(WideningKind, String)> {
            widenings(&before, after, &catalogue)
                .into_iter()
                .map(|widening| (widening.kind, widening.words))
                .collect()
        };
        // Another folder to move into: which kind of place, and where.
        let mut other = before.clone();
        only(&mut other)
            .inputs
            .insert("into".to_owned(), fixed(&place_elsewhere("Paid")));
        assert_eq!(
            widened(&other),
            [(
                WideningKind::ChangesSomewhereNew,
                format!(
                    "Step 1 can now change things in \"{}\".",
                    place_elsewhere("Paid")
                )
            )]
        );
        // Another file from the same folders reaches nowhere new.
        let mut renamed = before.clone();
        only(&mut renamed)
            .inputs
            .insert("file".to_owned(), fixed("b.pdf"));
        assert_eq!(widened(&renamed), []);
        // A new step that reads a folder.
        let mut longer = before.clone();
        longer.steps.push(do_step(
            "look",
            BuiltinAction::FilesList,
            sample(BuiltinAction::FilesList),
        ));
        assert_eq!(
            widened(&longer),
            [
                (
                    WideningKind::NewAction,
                    "Step 2 does something this workflow did not do before: list the files in …"
                        .to_owned()
                ),
                (
                    WideningKind::ReadsSomewhereNew,
                    format!("Step 2 can now read from \"{}\".", place("Inbox"))
                ),
            ]
        );
        // A blank reaches nowhere until it is filled in, and filling it in
        // is said then.
        let mut unpicked = before.clone();
        only(&mut unpicked).inputs.insert(
            "into".to_owned(),
            Input::Blank {
                ask: "Which folder?".to_owned(),
            },
        );
        assert_eq!(widened(&unpicked), []);
        assert_eq!(
            widenings(&unpicked, &before, &catalogue)
                .into_iter()
                .map(|widening| widening.words)
                .collect::<Vec<_>>(),
            [format!(
                "Step 1 can now change things in \"{}\".",
                place("Paid")
            )]
        );
    }

    #[test]
    fn a_name_that_arrives_from_an_earlier_step_is_checked_when_it_is_used() {
        let mut moving = sample(BuiltinAction::FilesMove);
        moving.insert(
            "file".to_owned(),
            Input::From(Reference::new("copy", ["file"])),
        );
        moving.insert("from".to_owned(), fixed(&place("Archive")));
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
                    "Step 2 could not use its \"File\": a file name may not be empty or name a \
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
                "ai.answer",
                "ai.yes_no",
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
                "Ask the AI about a text",
                "Ask the AI yes or no",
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
