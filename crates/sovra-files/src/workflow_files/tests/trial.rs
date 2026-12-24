//! A call of a trial run changes no file and no folder: only the two reads
//! are carried out. Whoever hands a call to these actions refuses a change
//! for a trial already; this is the same line held where the change would be
//! made.

use sovra_core::workflow_files::WorkflowFiles as _;
use sovra_core::workflows::{BuiltinAction, EffectClass};

use super::*;

const ONLY_TRIED: &str = "This was only being tried, so Sovra did not change anything.";

/// Every folder and file under `root`, with what each file holds: the whole
/// disk as a test sees it, Sovra's own records included.
fn everything_under(root: &Path) -> BTreeMap<PathBuf, Option<Vec<u8>>> {
    let mut found = BTreeMap::new();
    let mut to_look_in = vec![root.to_path_buf()];
    while let Some(folder) = to_look_in.pop() {
        for entry in fs::read_dir(&folder).expect("the folder can be looked into") {
            let path = entry.expect("an entry").path();
            let kind = path.symlink_metadata().expect("the entry is there");
            let name = path
                .strip_prefix(root)
                .expect("under the root")
                .to_path_buf();
            if kind.is_dir() {
                found.insert(name, None);
                to_look_in.push(path);
            } else {
                found.insert(name, fs::read(&path).ok());
            }
        }
    }
    found
}

/// One call of each of the seven file actions, each of which a real run
/// could carry out on the desk as it stands.
fn one_of_each(desk: &Desk) -> Vec<ActionCall> {
    vec![
        call(
            BuiltinAction::FilesList,
            10,
            &[("folder", text(&desk.folder("Inbox")))],
        ),
        call(
            BuiltinAction::FilesReadText,
            11,
            &[
                ("file", text("notes.txt")),
                ("folder", text(&desk.folder("Inbox"))),
            ],
        ),
        copy_call(desk, 12, "a.pdf", "Inbox", "Paid", "d.pdf"),
        remove_copy_call(desk, 13, "b.pdf", "Paid", &mark(b"invoice")),
        move_call(desk, 14, "a.pdf", "Inbox", "Paid"),
        move_back_call(desk, 15, "c.pdf", "Paid", "Inbox", &mark(b"receipt")),
        make_folder_call(desk, 16, "2026", "Inbox"),
    ]
}

fn only_reads(call: &ActionCall) -> bool {
    ["files.list", "files.read_text"].contains(&call.action.as_str())
}

#[test]
fn a_trial_run_changes_no_file_and_no_folder_and_only_the_reads_answer() {
    let desk = Desk::new();
    desk.folder("Inbox");
    desk.folder("Paid");
    desk.write("Inbox", "a.pdf", b"invoice");
    desk.write("Inbox", "c.pdf", b"receipt");
    desk.write("Inbox", "notes.txt", b"hello");
    // A real run copies one file and moves another, so a trial has a copy
    // it could remove and a move it could take back.
    happened(desk.run(&copy_call(&desk, 1, "a.pdf", "Inbox", "Paid", "b.pdf")));
    happened(desk.run(&move_call(&desk, 2, "c.pdf", "Inbox", "Paid")));
    let calls = one_of_each(&desk);
    assert_eq!(calls.len(), 7);
    let before = everything_under(&desk.root);

    for call in &calls {
        let outcome = desk.run(&tried(call.clone()));
        if only_reads(call) {
            happened(outcome);
        } else {
            assert_eq!(did_not_happen(outcome), ONLY_TRIED, "{}", call.action);
        }
    }
    // A move that replaces is refused like any move.
    let replace = tried(replacing(move_call(&desk, 17, "a.pdf", "Inbox", "Paid")));
    assert_eq!(did_not_happen(desk.run(&replace)), ONLY_TRIED);
    // What a call says of itself does not matter: one that claims to be a
    // read and names an action that changes something is refused too.
    for call in calls.iter().filter(|call| !only_reads(call)) {
        let mut claims_to_read = tried(call.clone());
        claims_to_read.class = EffectClass::Reads;
        assert_eq!(
            did_not_happen(desk.run(&claims_to_read)),
            ONLY_TRIED,
            "{}",
            call.action
        );
    }
    // Asked afterwards, a trial is answered without a look at any folder or
    // any record.
    for call in &calls {
        assert_eq!(
            cannot_tell(desk.files.already_happened(&tried(call.clone()))),
            "This was only being tried, so Sovra changed nothing and has nothing to look for.",
            "{}",
            call.action
        );
    }

    // Not a file, not a folder and not one of Sovra's own records is
    // different, by so much as a letter.
    assert_eq!(everything_under(&desk.root), before);

    // The same calls from a real run are carried out as they always were.
    for call in &calls {
        happened(desk.run(call));
    }
    assert_ne!(everything_under(&desk.root), before);
    assert!(desk.has("Paid", "d.pdf"));
    assert!(!desk.has("Paid", "b.pdf"));
    assert!(desk.has("Paid", "a.pdf"));
    assert!(desk.has("Inbox", "c.pdf"));
    assert!(desk.path("Inbox").join("2026").is_dir());
}
