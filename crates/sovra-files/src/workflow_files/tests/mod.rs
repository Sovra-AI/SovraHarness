//! Tests of the workflow file actions against real folders on a real disk.
//!
//! Every test makes its folders under the system's temporary folder, which
//! must be on a disk and must not be reached through a link (the actions
//! refuse a folder that is). Run on Linux. What is not tested on macOS and
//! Windows is said beside the test it concerns.

mod asked;
mod changes;
mod crashes;
mod escapes;
mod locked;
mod said_yes_to;
// Windows has no folder or file of the names these tests need.
#[cfg(unix)]
mod names;
mod original;
mod own;
mod reads;
mod sequences;
mod timings;
mod trial;
mod two_computers;
mod unfinished;

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use sovra_core::Timestamp;
use sovra_core::group::ContentHash;
use sovra_core::workflow_files::{CallWatch, WorkflowFiles as _};
use sovra_core::workflows::{
    ActionCall, ActionOutcome, BuiltinAction, RepeatKey, RunId, Value, WorkflowId,
};

use super::{LocalWorkflowFiles, is_working_name};

/// A scratch place with Sovra's own record folder in it, and the file
/// actions working over it.
struct Desk {
    /// Held so the folders live as long as the test.
    _scratch: tempfile::TempDir,
    root: PathBuf,
    files: LocalWorkflowFiles,
}

impl Desk {
    fn new() -> Self {
        let scratch = tempfile::tempdir().expect("a scratch folder");
        // The real location: a temporary folder reached through a link (as
        // `/tmp` is on a Mac) would be refused by the very rule under test.
        let root = fs::canonicalize(scratch.path()).expect("the scratch folder is there");
        let files = LocalWorkflowFiles::new(
            root.join("sovra-records"),
            vec![root.join("Sovra")],
            None,
            now(),
        );
        Self {
            _scratch: scratch,
            root,
            files,
        }
    }

    /// Sovra as it is after being closed and opened again: nothing kept in
    /// memory, the same records on the disk.
    fn restarted(&self) -> LocalWorkflowFiles {
        LocalWorkflowFiles::new(
            self.root.join("sovra-records"),
            vec![self.root.join("Sovra")],
            None,
            now(),
        )
    }

    fn path(&self, folder: &str) -> PathBuf {
        self.root.join(folder)
    }

    /// Makes the folder `name` and gives back its full location.
    fn folder(&self, name: &str) -> String {
        let path = self.path(name);
        fs::create_dir_all(&path).expect("the folder can be made");
        location(&path)
    }

    fn write(&self, folder: &str, name: &str, content: &[u8]) {
        fs::write(self.path(folder).join(name), content).expect("the file can be written");
    }

    fn read(&self, folder: &str, name: &str) -> Vec<u8> {
        fs::read(self.path(folder).join(name)).expect("the file is there")
    }

    fn has(&self, folder: &str, name: &str) -> bool {
        self.path(folder).join(name).symlink_metadata().is_ok()
    }

    /// The one file in `folder` that Sovra is still writing.
    fn half_written(&self, folder: &str) -> String {
        let mut names = self.names(folder);
        names.retain(|name| is_working_name(name));
        match names.as_slice() {
            [name] => name.clone(),
            other => panic!("expected one file that is still being written, got {other:?}"),
        }
    }

    /// Every name in `folder`, in order.
    fn names(&self, folder: &str) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(self.path(folder))
            .expect("the folder is there")
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }

    fn run(&self, call: &ActionCall) -> ActionOutcome {
        run(&self.files, call)
    }
}

fn location(path: &Path) -> String {
    path.to_str().expect("a location in text").to_owned()
}

/// This moment, as Sovra counts time.
fn now() -> Timestamp {
    let since = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("a clock after 1970");
    Timestamp(i64::try_from(since.as_millis()).expect("a time that fits"))
}

fn run(files: &LocalWorkflowFiles, call: &ActionCall) -> ActionOutcome {
    files.carry_out(call, &CallWatch::new())
}

/// A name of the kind Sovra keeps for a file it is still writing.
fn a_working_name() -> String {
    format!(".sovra-{}.part", "0a".repeat(16))
}

fn key(number: u8) -> RepeatKey {
    RepeatKey(ContentHash([number; 32]))
}

fn text(value: &str) -> Value {
    Value::text(value)
}

/// One call of `action` under the key numbered `number`.
fn call(action: BuiltinAction, number: u8, given: &[(&str, Value)]) -> ActionCall {
    let inputs: BTreeMap<String, Value> = given
        .iter()
        .map(|(name, value)| ((*name).to_owned(), value.clone()))
        .collect();
    ActionCall {
        run: RunId::from("run-1"),
        workflow: WorkflowId::from("tidy-invoices"),
        action: action.action_name(),
        connection: None,
        class: action.spec().facts().class_of_call(&inputs),
        inputs,
        key: key(number),
        deadline: Timestamp(i64::MAX),
        leaves_computer: false,
        trial: false,
        asked_about: None,
        chat: None,
        said: Vec::new(),
    }
}

/// The same call, as a trial run would make it.
fn tried(mut call: ActionCall) -> ActionCall {
    call.trial = true;
    call
}

fn happened(outcome: ActionOutcome) -> Value {
    match outcome {
        ActionOutcome::Happened { result } => result,
        other => panic!("expected it to happen, got {other:?}"),
    }
}

fn did_not_happen(outcome: ActionOutcome) -> String {
    match outcome {
        ActionOutcome::DidNotHappen { reason } => reason,
        other => panic!("expected it not to happen, got {other:?}"),
    }
}

fn cannot_tell(outcome: ActionOutcome) -> String {
    match outcome {
        ActionOutcome::CannotTell { reason } => reason,
        other => panic!("expected nobody to be able to tell, got {other:?}"),
    }
}

/// One named part of what a step gave back.
fn part<'a>(result: &'a Value, name: &str) -> &'a Value {
    result
        .at(&[name.to_owned()])
        .unwrap_or_else(|| panic!("{name} is in {result:?}"))
}

fn text_of(value: &Value) -> &str {
    match value {
        Value::Text(text) => text,
        other => panic!("expected text, got {other:?}"),
    }
}

/// The mark `content` has, worked out apart from the code under test.
fn mark(content: &[u8]) -> String {
    format!("b3-{}-{}", content.len(), blake3::hash(content).to_hex())
}

fn copy_call(
    desk: &Desk,
    number: u8,
    file: &str,
    from: &str,
    into: &str,
    name: &str,
) -> ActionCall {
    call(
        BuiltinAction::FilesCopy,
        number,
        &[
            ("file", text(file)),
            ("from", text(&desk.folder(from))),
            ("into", text(&desk.folder(into))),
            ("name", text(name)),
        ],
    )
}

fn move_call(desk: &Desk, number: u8, file: &str, from: &str, into: &str) -> ActionCall {
    call(
        BuiltinAction::FilesMove,
        number,
        &[
            ("file", text(file)),
            ("from", text(&desk.folder(from))),
            ("into", text(&desk.folder(into))),
        ],
    )
}

fn replacing(mut call: ActionCall) -> ActionCall {
    call.inputs.insert("replace".to_owned(), Value::YesNo(true));
    // The class belongs to the call: this one is final.
    call.class = BuiltinAction::FilesMove
        .spec()
        .facts()
        .class_of_call(&call.inputs);
    call
}

fn remove_copy_call(desk: &Desk, number: u8, file: &str, folder: &str, mark: &str) -> ActionCall {
    call(
        BuiltinAction::FilesRemoveCopy,
        number,
        &[
            ("file", text(file)),
            ("folder", text(&desk.folder(folder))),
            ("fingerprint", text(mark)),
        ],
    )
}

fn move_back_call(
    desk: &Desk,
    number: u8,
    file: &str,
    out_of: &str,
    back_into: &str,
    mark: &str,
) -> ActionCall {
    call(
        BuiltinAction::FilesMoveBack,
        number,
        &[
            ("file", text(file)),
            ("out_of", text(&desk.folder(out_of))),
            ("back_into", text(&desk.folder(back_into))),
            ("fingerprint", text(mark)),
        ],
    )
}

fn make_folder_call(desk: &Desk, number: u8, name: &str, folder: &str) -> ActionCall {
    call(
        BuiltinAction::FilesMakeFolder,
        number,
        &[("name", text(name)), ("folder", text(&desk.folder(folder)))],
    )
}

/// The result a copy or a move of `content` under `name` gives back.
fn copied(name: &str, content: &[u8]) -> Value {
    Value::record([("file", text(name)), ("fingerprint", text(&mark(content)))])
}

fn nothing() -> Value {
    Value::record([])
}
