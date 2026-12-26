//! Two computers, or two copies of Sovra's own folder, that carry out one and
//! the same call. A call's key says nothing of the computer, so a workflow
//! that starts at a set time on both has the same key at the same moment, and
//! both may write into one shared folder. Neither may touch what the other is
//! writing, and neither may give the file's own name to anything but what it
//! wrote itself.

use std::sync::Arc;

use sovra_core::workflow_files::WorkflowFiles as _;

use super::*;
use crate::workflow_files::faults::Point;

const NEVER_STARTED: &str = "Sovra has no record of starting this step, so nothing was changed.";

/// Three parts of a file, so that one can be cut off after the first.
fn large() -> Vec<u8> {
    (0..700 * 1024_u32)
        .map(|byte| u8::try_from(byte % 251).unwrap())
        .collect()
}

/// Sovra on another computer: records of its own, and the same folders.
fn other_computer(desk: &Desk) -> Arc<LocalWorkflowFiles> {
    Arc::new(LocalWorkflowFiles::new(
        desk.path("records-of-the-other"),
        vec![desk.path("Sovra of the other")],
        None,
        now(),
    ))
}

/// A folder with one large file, and an empty one that both computers reach.
fn shared() -> (Desk, Vec<u8>) {
    let desk = Desk::new();
    let content = large();
    desk.folder("Inbox");
    desk.write("Inbox", "large.bin", &content);
    desk.folder("Shared");
    (desk, content)
}

/// Does `what` when this computer passes `point`.
fn at(desk: &Desk, point: Point, mut what: impl FnMut() + Send + 'static) {
    desk.files.faults.on_reach(move |reached| {
        if reached == point {
            what();
        }
    });
}

#[test]
fn what_another_computer_is_writing_is_not_cleared_away() {
    let (desk, content) = shared();
    let copy = copy_call(&desk, 1, "large.bin", "Inbox", "Shared", "copy.bin");
    let other = other_computer(&desk);
    let (there, same) = (Arc::clone(&other), copy.clone());
    let folder = desk.path("Shared");
    at(&desk, Point::TempPartWritten, move || {
        let parts = || fs::read_dir(&folder).unwrap().count();
        assert_eq!(parts(), 1);
        // Asked about the call, told to clear up after it, and told to make
        // it: the other computer has nothing of its own there.
        assert_eq!(did_not_happen(there.already_happened(&same)), NEVER_STARTED);
        there.clear_away(&same);
        assert_eq!(parts(), 1);
        happened(run(&there, &same));
        assert_eq!(parts(), 2);
    });
    // It was the second to finish, so it is told that the name is taken.
    assert_eq!(
        did_not_happen(desk.run(&copy)),
        "There is already a file called \"copy.bin\" in \"Shared\", and Sovra never writes over \
         anything."
    );
    assert_eq!(desk.names("Shared"), ["copy.bin"]);
    assert_eq!(mark(&desk.read("Shared", "copy.bin")), mark(&content));
}

#[test]
fn half_a_file_of_another_computer_never_gets_the_files_own_name() {
    let (desk, content) = shared();
    let copy = copy_call(&desk, 1, "large.bin", "Inbox", "Shared", "copy.bin");
    let other = other_computer(&desk);
    other.faults.crash_at(Point::TempPartWritten);
    let (there, same) = (Arc::clone(&other), copy.clone());
    // The other computer begins the same copy just before this one is done
    // with its own, and is ended in the middle of it.
    at(&desk, Point::BeforePublish, move || {
        cannot_tell(run(&there, &same));
    });
    assert_eq!(happened(desk.run(&copy)), copied("copy.bin", &content));
    assert_eq!(mark(&desk.read("Shared", "copy.bin")), mark(&content));
    // The half is the other one's, and only that one clears it away.
    let half = desk.half_written("Shared");
    desk.files.clear_away(&copy);
    assert_eq!(desk.names("Shared"), [half.as_str(), "copy.bin"]);
    other.faults.clear();
    other.clear_away(&copy);
    assert_eq!(desk.names("Shared"), ["copy.bin"]);
}

#[test]
fn a_move_between_two_disks_never_loses_the_file_to_another_computers_half() {
    let (desk, content) = shared();
    for replace in [false, true] {
        desk.write("Inbox", "large.bin", &content);
        let mut moving = move_call(&desk, 1 + u8::from(replace), "large.bin", "Inbox", "Shared");
        if replace {
            moving = replacing(moving);
        }
        let other = other_computer(&desk);
        for files in [&desk.files, &*other] {
            files.faults.clear();
            files.faults.pretend_other_disk();
        }
        other.faults.crash_at(Point::TempPartWritten);
        let (there, same) = (Arc::clone(&other), moving.clone());
        at(&desk, Point::BeforePublish, move || {
            cannot_tell(run(&there, &same));
        });
        assert_eq!(happened(desk.run(&moving)), copied("large.bin", &content));
        // The original is gone, so what arrived has to be all of it.
        assert_eq!(desk.names("Inbox"), [] as [&str; 0]);
        assert_eq!(mark(&desk.read("Shared", "large.bin")), mark(&content));
        other.faults.clear();
        other.clear_away(&moving);
        assert_eq!(desk.names("Shared"), ["large.bin"]);
    }
}

/// Puts another file in the place of the one Sovra is writing in `folder`, or
/// only takes that one away.
fn taken_from_under(folder: &Path, another: Option<&[u8]>) {
    let mut names: Vec<_> = fs::read_dir(folder)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .filter(|name| is_working_name(name))
        .collect();
    let name = names.pop().unwrap();
    fs::remove_file(folder.join(&name)).unwrap();
    if let Some(content) = another {
        fs::write(folder.join(&name), content).unwrap();
    }
}

#[test]
fn only_the_file_that_was_written_gets_the_files_own_name() {
    for link_only in [false, true] {
        for another in [Some(b"half of something".as_slice()), None] {
            let (desk, content) = shared();
            let copy = copy_call(&desk, 1, "large.bin", "Inbox", "Shared", "copy.bin");
            if link_only {
                desk.files.faults.pretend_link_only();
            }
            let folder = desk.path("Shared");
            at(&desk, Point::BeforePublish, move || {
                taken_from_under(&folder, another);
            });
            let why = did_not_happen(desk.run(&copy));
            assert!(!desk.has("Shared", "copy.bin"), "{why}");
            if let Some(another) = another {
                // It is not Sovra's, so it stays and is named.
                let name = desk.half_written("Shared");
                assert_eq!(
                    why,
                    format!(
                        "What is called \"{name}\" in \"Shared\" is no longer the file Sovra was \
                         writing, so Sovra left it there and did not put \"copy.bin\" in \
                         \"Shared\"."
                    )
                );
                assert_eq!(desk.read("Shared", &name), another);
            } else {
                assert_eq!(
                    why,
                    "The file Sovra was writing in \"Shared\" was taken away before it was \
                     finished, so Sovra did not put \"copy.bin\" in \"Shared\"."
                );
                assert_eq!(desk.names("Shared"), [] as [&str; 0]);
            }
            // Nothing of it is Sovra's any more.
            desk.files.faults.clear();
            assert_eq!(
                did_not_happen(desk.files.already_happened(&copy)),
                NEVER_STARTED
            );
            happened(desk.run(&copy));
            assert_eq!(mark(&desk.read("Shared", "copy.bin")), mark(&content));
        }
    }
}

#[test]
fn a_move_between_two_disks_that_lost_what_it_wrote_leaves_the_original() {
    for replace in [false, true] {
        for another in [Some(b"half of something".as_slice()), None] {
            let (desk, content) = shared();
            let mut moving = move_call(&desk, 1, "large.bin", "Inbox", "Shared");
            if replace {
                desk.write("Shared", "large.bin", b"the one before");
                moving = replacing(moving);
            }
            desk.files.faults.pretend_other_disk();
            let folder = desk.path("Shared");
            at(&desk, Point::BeforePublish, move || {
                taken_from_under(&folder, another);
            });
            let why = did_not_happen(desk.run(&moving));
            assert!(
                why.ends_with("so Sovra left \"large.bin\" in \"Inbox\".")
                    || why.ends_with("so Sovra left both it and \"large.bin\" where they are."),
                "{why}"
            );
            assert_eq!(mark(&desk.read("Inbox", "large.bin")), mark(&content));
            if replace {
                assert_eq!(desk.read("Shared", "large.bin"), b"the one before");
            } else {
                assert!(!desk.has("Shared", "large.bin"));
            }
        }
    }
}

#[test]
fn an_original_is_removed_only_while_what_arrived_is_what_was_written() {
    let (desk, content) = shared();
    let moving = move_call(&desk, 1, "large.bin", "Inbox", "Shared");
    desk.files.faults.pretend_other_disk();
    let arrived = desk.path("Shared").join("large.bin");
    // Another computer puts its own file there the moment after.
    at(&desk, Point::Published, move || {
        fs::remove_file(&arrived).unwrap();
        fs::write(&arrived, b"half of something").unwrap();
    });
    assert_eq!(
        cannot_tell(desk.run(&moving)),
        "Something else changed \"large.bin\" at the same moment, so Sovra cannot be sure what \
         is now in \"Shared\". It is still in \"Inbox\" too."
    );
    assert_eq!(mark(&desk.read("Inbox", "large.bin")), mark(&content));
    assert_eq!(desk.read("Shared", "large.bin"), b"half of something");
}
