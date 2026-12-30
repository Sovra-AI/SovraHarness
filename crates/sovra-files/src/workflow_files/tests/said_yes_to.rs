//! A yes covers the file a person was asked about. Another one under the same
//! name is left alone, and nothing is changed for it.

use std::sync::{Arc, Mutex};

use sovra_core::workflow_files::{WorkflowFiles as _, told_of_its_file};
use sovra_core::workflows::{Covered, FileSeen, FilesSeen, Occurrence, StepId};

use super::*;
use crate::workflow_files::faults::Point;

const CHANGED: &str = "This file has changed since the question was asked. Sovra left \"a.pdf\" \
                       in \"Inbox\" as it is.";
const NEVER_STARTED: &str = "Sovra has no record of starting this step, so nothing was changed.";

/// The step `call` carries out, as a question about it shows it.
fn covered(call: &ActionCall) -> Covered {
    Covered {
        step: StepId::from("file-it"),
        occurrence: Occurrence::default(),
        action: call.action.clone(),
        connection: None,
        inputs: call.inputs.clone(),
        class: call.class,
        leaves_computer: false,
        undo: None,
        stand_ins: BTreeMap::new(),
    }
}

fn look(desk: &Desk, call: &ActionCall) -> Option<FilesSeen> {
    desk.files.look(&covered(call), &CallWatch::new())
}

/// `call` as it is after a person was asked about it now and said yes.
fn said_yes(desk: &Desk, mut call: ActionCall) -> ActionCall {
    call.asked_about = look(desk, &call);
    assert!(
        call.asked_about.is_some(),
        "{} works on a file",
        call.action
    );
    call
}

fn there(content: &[u8]) -> FileSeen {
    FileSeen::There {
        mark: mark(content),
    }
}

/// An inbox with one invoice in it, and an empty archive.
fn an_invoice() -> Desk {
    let desk = Desk::new();
    desk.folder("Inbox");
    desk.folder("Archive");
    desk.write("Inbox", "a.pdf", b"invoice 93");
    desk
}

fn the_copy(desk: &Desk, number: u8) -> ActionCall {
    copy_call(desk, number, "a.pdf", "Inbox", "Archive", "a.pdf")
}

fn the_move(desk: &Desk, number: u8) -> ActionCall {
    move_call(desk, number, "a.pdf", "Inbox", "Archive")
}

// ---- the look ---------------------------------------------------------------

#[test]
fn a_look_finds_what_is_in_the_file_and_in_the_one_it_would_replace() {
    let desk = an_invoice();
    let only_the_file = Some(FilesSeen {
        file: Some(there(b"invoice 93")),
        replaces: None,
    });
    assert_eq!(look(&desk, &the_copy(&desk, 1)), only_the_file);
    // An ordinary move replaces nothing, so nobody looks for what it would.
    assert_eq!(look(&desk, &the_move(&desk, 2)), only_the_file);

    let replace = replacing(the_move(&desk, 3));
    assert_eq!(
        look(&desk, &replace),
        Some(FilesSeen {
            file: Some(there(b"invoice 93")),
            replaces: Some(FileSeen::NotThere),
        })
    );
    desk.write("Archive", "a.pdf", b"an older one");
    assert_eq!(
        look(&desk, &replace),
        Some(FilesSeen {
            file: Some(there(b"invoice 93")),
            replaces: Some(there(b"an older one")),
        })
    );
    // Looking changed nothing, and left no note of having begun anything.
    assert_eq!(desk.names("Inbox"), ["a.pdf"]);
    assert_eq!(desk.read("Archive", "a.pdf"), b"an older one");
    assert_eq!(
        did_not_happen(desk.files.already_happened(&replace)),
        NEVER_STARTED
    );
}

/// Sovra wrote down why it cannot tell, was closed, and asks once it is open
/// again. The file was taken away in between.
#[test]
fn a_question_about_a_move_nobody_knows_of_never_says_two_things_at_once() {
    let desk = an_invoice();
    let moving = the_move(&desk, 1);
    desk.files.faults.crash_at(Point::BeforePlace);
    cannot_tell(desk.run(&moving));
    desk.write("Archive", "a.pdf", b"invoice 93");
    let reason = cannot_tell(desk.restarted().already_happened(&moving));
    assert!(
        reason.ends_with("\"a.pdf\" is in both \"Inbox\" and \"Archive\"."),
        "{reason}"
    );
    let told = || {
        let files = look(&desk, &moving).expect("a move works on a file");
        told_of_its_file(&covered(&moving), &files, true)
    };
    // Asked right after it, the file is there, and nothing more is said.
    assert_eq!(told(), None);
    fs::remove_file(desk.path("Inbox").join("a.pdf")).expect("somebody takes it away");
    assert_eq!(
        told().as_deref(),
        Some(
            "Sovra looked again as it asked you this, and there was no file of that name in the \
             folder \"Inbox\"."
        )
    );
}

#[test]
fn no_other_step_has_a_file_looked_at() {
    let desk = an_invoice();
    let inbox = desk.folder("Inbox");
    for call in [
        call(BuiltinAction::FilesList, 1, &[("folder", text(&inbox))]),
        call(
            BuiltinAction::FilesReadText,
            2,
            &[("file", text("a.pdf")), ("folder", text(&inbox))],
        ),
        remove_copy_call(&desk, 3, "a.pdf", "Inbox", &mark(b"x")),
        move_back_call(&desk, 4, "a.pdf", "Inbox", "Archive", &mark(b"x")),
        make_folder_call(&desk, 5, "Paid", "Inbox"),
        call(BuiltinAction::ChatSay, 6, &[("text", text("a.pdf"))]),
    ] {
        assert_eq!(look(&desk, &call), None, "{}", call.action);
    }
}

#[test]
fn what_a_step_may_not_open_is_not_opened_for_a_question_either() {
    let desk = an_invoice();
    let seen = |call: &ActionCall| look(&desk, call).and_then(|files| files.file);

    let gone = copy_call(&desk, 1, "gone.pdf", "Inbox", "Archive", "gone.pdf");
    assert_eq!(seen(&gone), Some(FileSeen::NotThere));

    // A folder of that name, Sovra's own folder, one of Sovra's working
    // files, and a name that is no name.
    desk.folder("Inbox/2026");
    desk.folder("Sovra");
    desk.write("Sovra", "key", b"secret");
    let working = format!(".sovra-{}.part", "0".repeat(32));
    desk.write("Inbox", &working, b"half a file");
    for (name, folder) in [
        ("2026", "Inbox"),
        ("key", "Sovra"),
        (working.as_str(), "Inbox"),
        ("../Inbox/a.pdf", "Inbox"),
    ] {
        let call = copy_call(&desk, 2, name, folder, "Archive", "x");
        assert_eq!(seen(&call), Some(FileSeen::NotRead), "{name}");
        // And a yes to it lets nothing through.
        did_not_happen(desk.run(&said_yes(&desk, call)));
    }
    assert_eq!(desk.names("Archive"), Vec::<String>::new());

    #[cfg(unix)]
    {
        let inbox = desk.path("Inbox");
        std::os::unix::fs::symlink(inbox.join("a.pdf"), inbox.join("link.pdf")).unwrap();
        let linked = copy_call(&desk, 3, "link.pdf", "Inbox", "Archive", "x");
        assert_eq!(seen(&linked), Some(FileSeen::NotRead));
    }
}

#[test]
fn a_look_nobody_waits_for_any_more_stops() {
    let desk = an_invoice();
    let watch = CallWatch::new();
    watch.stop();
    let covers = covered(&the_copy(&desk, 1));
    assert_eq!(
        desk.files
            .look(&covers, &watch)
            .and_then(|files| files.file),
        Some(FileSeen::NotRead)
    );
}

// ---- the file itself --------------------------------------------------------

#[test]
fn a_file_that_is_as_it_was_is_copied_and_moved() {
    let desk = an_invoice();
    let copy = said_yes(&desk, the_copy(&desk, 1));
    let moving = said_yes(
        &desk,
        move_call(&desk, 2, "a.pdf", "Inbox", "Another archive"),
    );
    // Saved again with the same content: another file on the disk and another
    // date, and still what the person was asked about.
    fs::remove_file(desk.path("Inbox").join("a.pdf")).unwrap();
    desk.write("Inbox", "a.pdf", b"invoice 93");
    assert_eq!(happened(desk.run(&copy)), copied("a.pdf", b"invoice 93"));
    assert_eq!(happened(desk.run(&moving)), copied("a.pdf", b"invoice 93"));
    assert_eq!(desk.read("Archive", "a.pdf"), b"invoice 93");
    assert_eq!(desk.read("Another archive", "a.pdf"), b"invoice 93");
}

#[test]
fn a_file_that_was_changed_after_the_question_is_left_alone() {
    for other_disk in [false, true] {
        let desk = an_invoice();
        let copy = said_yes(&desk, the_copy(&desk, 1));
        let moving = said_yes(&desk, the_move(&desk, 2));
        if other_disk {
            desk.files.faults.pretend_other_disk();
        }
        // As many bytes, and one of them different.
        desk.write("Inbox", "a.pdf", b"invoice 94");
        // Nothing at all is written for it, not even a working file.
        let written = Arc::new(Mutex::new(Vec::new()));
        let noted = Arc::clone(&written);
        desk.files.faults.on_reach(move |point| {
            if point != Point::BeforeOpen {
                noted.lock().unwrap().push(point);
            }
        });
        for call in [&copy, &moving] {
            assert_eq!(did_not_happen(desk.run(call)), CHANGED, "{}", call.action);
            assert_eq!(
                did_not_happen(desk.files.already_happened(call)),
                NEVER_STARTED
            );
        }
        assert_eq!(*written.lock().unwrap(), []);
        assert_eq!(desk.read("Inbox", "a.pdf"), b"invoice 94");
        assert_eq!(desk.names("Archive"), Vec::<String>::new());

        // The person looks at it and says yes to it as it is now.
        let again = said_yes(&desk, moving);
        assert_eq!(happened(desk.run(&again)), copied("a.pdf", b"invoice 94"));
    }
}

#[test]
fn a_file_that_was_not_there_when_it_was_asked_is_not_taken_for_the_one_meant() {
    let desk = Desk::new();
    desk.folder("Inbox");
    desk.folder("Archive");
    let moving = said_yes(&desk, the_move(&desk, 1));
    // Nobody has put it there yet: the step says so, as it always did.
    assert_eq!(
        did_not_happen(desk.run(&moving)),
        "There is no file called \"a.pdf\" in \"Inbox\"."
    );
    desk.write("Inbox", "a.pdf", b"from somebody else");
    assert_eq!(
        did_not_happen(desk.run(&moving)),
        "There was no file called \"a.pdf\" in \"Inbox\" when the question was asked, and there \
         is one now. Sovra left it as it is."
    );
    assert_eq!(desk.names("Archive"), Vec::<String>::new());
}

#[test]
fn a_file_that_is_written_to_while_it_is_copied_is_not_kept() {
    let desk = an_invoice();
    let copy = said_yes(&desk, the_copy(&desk, 1));
    let original = desk.path("Inbox").join("a.pdf");
    // After it was read and found to be the same, and before it is copied.
    desk.files.faults.on_reach(move |point| {
        if point == Point::TempCreated {
            fs::write(&original, b"invoice 94").unwrap();
        }
    });
    assert_eq!(did_not_happen(desk.run(&copy)), CHANGED);
    assert_eq!(desk.names("Archive"), Vec::<String>::new());
    assert_eq!(
        did_not_happen(desk.files.already_happened(&copy)),
        NEVER_STARTED
    );
}

#[test]
fn a_file_that_is_written_to_at_the_last_moment_is_not_moved() {
    let desk = an_invoice();
    let moving = said_yes(&desk, the_move(&desk, 1));
    let original = desk.path("Inbox").join("a.pdf");
    desk.files.faults.on_reach(move |point| {
        if point == Point::BeforePlace {
            fs::write(&original, b"invoice 93, corrected").unwrap();
        }
    });
    assert_eq!(
        did_not_happen(desk.run(&moving)),
        "\"a.pdf\" in \"Inbox\" was changed at the last moment, so Sovra left it alone."
    );
    assert_eq!(desk.read("Inbox", "a.pdf"), b"invoice 93, corrected");
    assert_eq!(desk.names("Archive"), Vec::<String>::new());
    assert_eq!(
        did_not_happen(desk.files.already_happened(&moving)),
        NEVER_STARTED
    );
}

// ---- the file that would be replaced ----------------------------------------

#[test]
fn only_the_file_a_person_was_asked_about_is_replaced() {
    let desk = an_invoice();
    desk.write("Archive", "a.pdf", b"an older one");
    let replace = said_yes(&desk, replacing(the_move(&desk, 1)));
    // Somebody works on the one that would be lost.
    desk.write("Archive", "a.pdf", b"an older one, with notes");
    assert_eq!(
        did_not_happen(desk.run(&replace)),
        "The file this step would replace has changed since the question was asked. Sovra left \
         \"a.pdf\" in \"Archive\" as it is."
    );
    assert_eq!(desk.read("Archive", "a.pdf"), b"an older one, with notes");
    assert_eq!(desk.read("Inbox", "a.pdf"), b"invoice 93");

    // As it was when it was asked about, it is replaced.
    desk.write("Archive", "a.pdf", b"an older one");
    assert_eq!(happened(desk.run(&replace)), copied("a.pdf", b"invoice 93"));
    assert_eq!(desk.read("Archive", "a.pdf"), b"invoice 93");
    assert_eq!(desk.names("Inbox"), Vec::<String>::new());
}

#[test]
fn a_file_nobody_was_asked_about_is_not_replaced() {
    let desk = an_invoice();
    let replace = said_yes(&desk, replacing(the_move(&desk, 1)));
    desk.write("Archive", "a.pdf", b"new work");
    assert_eq!(
        did_not_happen(desk.run(&replace)),
        "There was no file called \"a.pdf\" in \"Archive\" when the question was asked, and \
         there is one now. This step would replace it, so Sovra left both files as they are."
    );
    assert_eq!(desk.read("Archive", "a.pdf"), b"new work");
    assert_eq!(desk.read("Inbox", "a.pdf"), b"invoice 93");
}

#[test]
fn a_file_that_is_no_longer_in_the_way_is_no_reason_to_stop() {
    let desk = an_invoice();
    desk.write("Archive", "a.pdf", b"an older one");
    let replace = said_yes(&desk, replacing(the_move(&desk, 1)));
    fs::remove_file(desk.path("Archive").join("a.pdf")).unwrap();
    assert_eq!(happened(desk.run(&replace)), copied("a.pdf", b"invoice 93"));
    assert_eq!(desk.read("Archive", "a.pdf"), b"invoice 93");
}

#[test]
fn what_would_be_replaced_is_looked_at_once_more_at_the_last_moment() {
    // On one disk directly before the move, and on two after the file was
    // written across, which can take long.
    for (other_disk, moment) in [(false, Point::BeforePlace), (true, Point::BeforePublish)] {
        for before in [Some(b"an older one"), None] {
            let desk = an_invoice();
            if let Some(before) = before {
                desk.write("Archive", "a.pdf", before);
            }
            let replace = said_yes(&desk, replacing(the_move(&desk, 1)));
            if other_disk {
                desk.files.faults.pretend_other_disk();
            }
            let in_the_way = desk.path("Archive").join("a.pdf");
            desk.files.faults.on_reach(move |point| {
                if point == moment {
                    fs::write(&in_the_way, b"written just now").unwrap();
                }
            });
            assert_eq!(
                did_not_happen(desk.run(&replace)),
                "\"a.pdf\" in \"Archive\" was changed at the last moment, so Sovra left it alone.",
                "{moment:?}"
            );
            assert_eq!(desk.read("Archive", "a.pdf"), b"written just now");
            assert_eq!(desk.read("Inbox", "a.pdf"), b"invoice 93");
            // No working file is left beside it either.
            assert_eq!(desk.names("Archive"), ["a.pdf"]);
        }
    }
}

// ---- a step nobody was asked about ------------------------------------------

#[test]
fn a_step_no_yes_stands_behind_takes_the_file_as_it_is() {
    let desk = an_invoice();
    let copy = the_copy(&desk, 1);
    let moving = move_call(&desk, 2, "a.pdf", "Inbox", "Another archive");
    desk.write("Inbox", "a.pdf", b"invoice 94");
    assert_eq!(happened(desk.run(&copy)), copied("a.pdf", b"invoice 94"));
    assert_eq!(happened(desk.run(&moving)), copied("a.pdf", b"invoice 94"));
}
