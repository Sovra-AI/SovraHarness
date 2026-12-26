//! Copy, remove the copy, move, move back and make a folder: what each does,
//! what each refuses and in which words, the same key twice, and each undo.

use sovra_core::workflow_files::{CallWatch, WorkflowFiles as _};
use sovra_core::workflows::{BuiltinAction, Value};

use super::*;
use crate::workflow_files::faults::Point;

const OUT_OF_TIME: &str =
    "The time this step was given ran out before it was finished, and nothing was changed.";

// ---- files.copy -----------------------------------------------------------

#[test]
fn a_copy_is_made_under_its_new_name_and_the_file_it_came_from_stays() {
    let desk = Desk::new();
    desk.folder("Inbox");
    desk.write("Inbox", "a.pdf", b"invoice 93");
    let copy = copy_call(&desk, 1, "a.pdf", "Inbox", "Archive", "a-copy.pdf");
    assert_eq!(
        happened(desk.run(&copy)),
        copied("a-copy.pdf", b"invoice 93")
    );
    assert_eq!(desk.read("Inbox", "a.pdf"), b"invoice 93");
    assert_eq!(desk.read("Archive", "a-copy.pdf"), b"invoice 93");
    // Nothing of Sovra's own is left beside it.
    assert_eq!(desk.names("Archive"), ["a-copy.pdf"]);
    assert_eq!(desk.names("Inbox"), ["a.pdf"]);

    // A copy into the folder the file is already in, under another name.
    let beside = copy_call(&desk, 2, "a.pdf", "Inbox", "Inbox", "b.pdf");
    assert_eq!(happened(desk.run(&beside)), copied("b.pdf", b"invoice 93"));
    assert_eq!(desk.names("Inbox"), ["a.pdf", "b.pdf"]);

    // An empty file is a file like any other.
    desk.write("Inbox", "empty.txt", b"");
    let empty = copy_call(&desk, 3, "empty.txt", "Inbox", "Archive", "empty.txt");
    assert_eq!(happened(desk.run(&empty)), copied("empty.txt", b""));
    assert_eq!(desk.read("Archive", "empty.txt"), b"");
}

#[cfg(unix)]
#[test]
fn a_copy_may_be_read_by_whoever_may_read_the_file_and_is_no_program_elsewhere() {
    use std::os::unix::fs::PermissionsExt as _;
    let desk = Desk::new();
    desk.folder("Inbox");
    desk.write("Inbox", "run.sh", b"#!/bin/sh\n");
    let set = |name: &str, mode: u32| {
        let path = desk.path("Inbox").join(name);
        fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
    };
    let mode = |folder: &str, name: &str| {
        let path = desk.path(folder).join(name);
        fs::metadata(path).unwrap().permissions().mode() & 0o7777
    };
    set("run.sh", 0o750);
    // In another folder the same people may read it, and nobody may run it.
    happened(desk.run(&copy_call(&desk, 1, "run.sh", "Inbox", "Archive", "run.sh")));
    assert_eq!(mode("Archive", "run.sh"), 0o640);
    // Beside the file it was made from, a script stays a script.
    happened(desk.run(&copy_call(&desk, 2, "run.sh", "Inbox", "Inbox", "again.sh")));
    assert_eq!(mode("Inbox", "again.sh"), 0o750);
    // No copy runs with the rights of whoever owns it, not even there.
    set("run.sh", 0o4755);
    happened(desk.run(&copy_call(&desk, 3, "run.sh", "Inbox", "Inbox", "third.sh")));
    assert_eq!(mode("Inbox", "third.sh"), 0o755);

    // A move is the same file somewhere else, on another disk too.
    set("run.sh", 0o750);
    desk.files.faults.pretend_other_disk();
    happened(desk.run(&move_call(&desk, 4, "run.sh", "Inbox", "Archive-two")));
    assert_eq!(mode("Archive-two", "run.sh"), 0o750);
}

#[cfg(unix)]
#[test]
fn a_file_that_is_being_written_can_be_read_by_nobody_else() {
    use std::os::unix::fs::PermissionsExt as _;
    use std::sync::{Arc, Mutex};
    let desk = Desk::new();
    desk.folder("Inbox");
    desk.write("Inbox", "a.pdf", b"invoice 93");
    let original = desk.path("Inbox").join("a.pdf");
    fs::set_permissions(original, fs::Permissions::from_mode(0o644)).unwrap();
    let archive = desk.path("Archive");
    let seen = Arc::new(Mutex::new(Vec::new()));
    let looked = Arc::clone(&seen);
    desk.files.faults.on_reach(move |point| {
        if matches!(
            point,
            Point::TempCreated | Point::TempPartWritten | Point::BeforePermissions
        ) {
            for entry in fs::read_dir(&archive).unwrap() {
                let mode = entry.unwrap().metadata().unwrap().permissions().mode();
                looked.lock().unwrap().push(mode & 0o777);
            }
        }
    });
    happened(desk.run(&copy_call(&desk, 1, "a.pdf", "Inbox", "Archive", "a.pdf")));
    assert_eq!(*seen.lock().unwrap(), [0o600, 0o600, 0o600]);
    let copy = fs::metadata(desk.path("Archive").join("a.pdf")).unwrap();
    assert_eq!(copy.permissions().mode() & 0o777, 0o644);
}

#[test]
fn a_copy_nobody_can_say_who_may_use_is_not_put_there() {
    let desk = Desk::new();
    desk.folder("Inbox");
    desk.write("Inbox", "a.pdf", b"invoice 93");
    let copy = copy_call(&desk, 1, "a.pdf", "Inbox", "Archive", "a.pdf");
    desk.files.faults.fail_at(Point::BeforePermissions);
    assert_eq!(
        did_not_happen(desk.run(&copy)),
        "Sovra could not set who may use \"a.pdf\" in \"Archive\", so it did not put it there."
    );
    // Nothing is left behind, and the same step works once the disk does.
    assert_eq!(desk.names("Archive"), Vec::<String>::new());
    desk.files.faults.clear();
    assert_eq!(happened(desk.run(&copy)), copied("a.pdf", b"invoice 93"));
}

#[test]
fn a_copy_never_lands_on_anything_that_is_there() {
    let desk = Desk::new();
    desk.folder("Inbox");
    desk.folder("Archive/taken-folder");
    desk.write("Inbox", "a.pdf", b"new");
    desk.write("Archive", "taken.pdf", b"old");
    let refused = |number: u8, name: &str| {
        did_not_happen(desk.run(&copy_call(&desk, number, "a.pdf", "Inbox", "Archive", name)))
    };
    assert_eq!(
        refused(1, "taken.pdf"),
        "There is already a file called \"taken.pdf\" in \"Archive\", and Sovra never writes \
         over anything."
    );
    assert_eq!(desk.read("Archive", "taken.pdf"), b"old");
    assert_eq!(
        refused(2, "taken-folder"),
        "There is already a folder called \"taken-folder\" in \"Archive\", and Sovra never \
         writes over anything."
    );
    #[cfg(unix)]
    {
        // A link is in the way like anything else, and is not followed: the
        // file it points at is not written to.
        desk.folder("Elsewhere");
        desk.write("Elsewhere", "target.pdf", b"outside");
        std::os::unix::fs::symlink(
            desk.path("Elsewhere").join("target.pdf"),
            desk.path("Archive").join("link.pdf"),
        )
        .unwrap();
        assert_eq!(
            refused(3, "link.pdf"),
            "There is already a link called \"link.pdf\" in \"Archive\", and Sovra never writes \
             over anything."
        );
        assert_eq!(desk.read("Elsewhere", "target.pdf"), b"outside");
        // A link that leads nowhere is still a name that is taken.
        std::os::unix::fs::symlink(
            desk.path("Elsewhere").join("not-there.pdf"),
            desk.path("Archive").join("dangling.pdf"),
        )
        .unwrap();
        assert_eq!(
            refused(4, "dangling.pdf"),
            "There is already a link called \"dangling.pdf\" in \"Archive\", and Sovra never \
             writes over anything."
        );
        assert!(!desk.has("Elsewhere", "not-there.pdf"));
    }
    // The name is refused by the step that gives it, not only by the look
    // before: a file that takes the name in between is still not written over.
    let racing = copy_call(&desk, 5, "a.pdf", "Inbox", "Archive", "late.pdf");
    let late = desk.path("Archive").join("late.pdf");
    desk.files.faults.on_reach(move |point| {
        if point == Point::BeforePublish {
            fs::write(&late, b"got there first").unwrap();
        }
    });
    assert_eq!(
        did_not_happen(desk.run(&racing)),
        "There is already a file called \"late.pdf\" in \"Archive\", and Sovra never writes \
         over anything."
    );
    desk.files.faults.clear();
    assert_eq!(desk.read("Archive", "late.pdf"), b"got there first");
    // Nothing of the try is left, in the folder or in Sovra's own record.
    assert!(
        !desk
            .names("Archive")
            .iter()
            .any(|name| is_working_name(name))
    );
    assert_eq!(
        did_not_happen(desk.files.already_happened(&racing)),
        "Sovra has no record of starting this step, so nothing was changed."
    );
}

#[test]
fn a_copy_of_what_is_not_there_or_not_a_file_is_refused_in_plain_words() {
    let desk = Desk::new();
    desk.folder("Inbox/Folder");
    desk.folder("Archive");
    let refused = |file: &str| {
        did_not_happen(desk.run(&copy_call(&desk, 1, file, "Inbox", "Archive", "copy")))
    };
    assert_eq!(
        refused("a.pdf"),
        "There is no file called \"a.pdf\" in \"Inbox\"."
    );
    assert_eq!(
        refused("Folder"),
        "\"Folder\" in \"Inbox\" is a folder, not a file."
    );
    assert_eq!(desk.names("Archive"), [] as [&str; 0]);
    // A folder to copy into that is not there is not made.
    desk.write("Inbox", "a.pdf", b"x");
    let nowhere = location(&desk.path("Nowhere"));
    let call = call(
        BuiltinAction::FilesCopy,
        2,
        &[
            ("file", text("a.pdf")),
            ("from", text(&desk.folder("Inbox"))),
            ("into", text(&nowhere)),
            ("name", text("a.pdf")),
        ],
    );
    assert_eq!(
        did_not_happen(desk.run(&call)),
        format!("There is no folder at \"{nowhere}\".")
    );
    assert!(!desk.path("Nowhere").exists());
}

#[test]
fn the_same_copy_twice_under_one_key_is_one_copy() {
    let desk = Desk::new();
    desk.folder("Inbox");
    desk.write("Inbox", "a.pdf", b"invoice 93");
    let copy = copy_call(&desk, 1, "a.pdf", "Inbox", "Archive", "a-copy.pdf");
    let first = happened(desk.run(&copy));
    // Again: the name is taken now, by this call's own copy. It is not
    // refused and nothing more is made.
    assert_eq!(happened(desk.run(&copy)), first);
    assert_eq!(desk.names("Archive"), ["a-copy.pdf"]);
    // After Sovra was closed and opened again, too.
    assert_eq!(happened(run(&desk.restarted(), &copy)), first);
    // Even when the copy has since been taken away again: the key was
    // carried out, and carrying it out again would be a second action.
    fs::remove_file(desk.path("Archive").join("a-copy.pdf")).unwrap();
    assert_eq!(happened(desk.run(&copy)), first);
    assert!(!desk.has("Archive", "a-copy.pdf"));

    // Another key is another action, and finds the name free again.
    let another = copy_call(&desk, 2, "a.pdf", "Inbox", "Archive", "a-copy.pdf");
    assert_eq!(happened(desk.run(&another)), first);
    assert!(desk.has("Archive", "a-copy.pdf"));
    // And a third finds it taken.
    let third = copy_call(&desk, 3, "a.pdf", "Inbox", "Archive", "a-copy.pdf");
    assert_eq!(
        did_not_happen(desk.run(&third)),
        "There is already a file called \"a-copy.pdf\" in \"Archive\", and Sovra never writes \
         over anything."
    );
}

#[test]
fn a_copy_that_runs_out_of_time_changed_nothing_and_leaves_nothing() {
    let desk = Desk::new();
    desk.folder("Inbox");
    // Larger than one part, so the time can run out between two of them.
    let large = vec![7_u8; 700 * 1024];
    desk.write("Inbox", "large.bin", &large);
    let copy = copy_call(&desk, 1, "large.bin", "Inbox", "Archive", "large.bin");

    // Nobody waits any more before the call has changed anything.
    let gone = CallWatch::new();
    gone.stop();
    assert_eq!(
        did_not_happen(desk.files.carry_out(&copy, &gone)),
        OUT_OF_TIME
    );
    assert_eq!(desk.names("Archive"), [] as [&str; 0]);

    // Whoever waited stops while the copy is being written. From where they
    // stand nobody can tell; the worker takes back the part it wrote.
    let watch = std::sync::Arc::new(CallWatch::new());
    let stopper = watch.clone();
    let stopped = std::sync::Arc::new(std::sync::Mutex::new(None));
    let seen = stopped.clone();
    desk.files.faults.on_reach(move |point| {
        if point == Point::TempPartWritten {
            *seen.lock().unwrap() = Some(stopper.stop());
        }
    });
    assert_eq!(
        did_not_happen(desk.files.carry_out(&copy, &watch)),
        OUT_OF_TIME
    );
    desk.files.faults.clear();
    assert_eq!(
        *stopped.lock().unwrap(),
        Some(sovra_core::workflow_files::StoppedWhen::AfterChangesBegan)
    );
    assert_eq!(desk.names("Archive"), [] as [&str; 0]);
    // Asked afterwards, Sovra knows: it never got as far as the copy's name.
    assert_eq!(
        did_not_happen(desk.files.already_happened(&copy)),
        "Sovra has no record of starting this step, so nothing was changed."
    );
    // And the same call can simply be made again.
    assert_eq!(happened(desk.run(&copy)), copied("large.bin", &large));
    assert_eq!(desk.read("Archive", "large.bin"), large);
}

// ---- files.remove_copy ----------------------------------------------------

#[test]
fn a_copy_is_removed_while_it_is_still_the_copy_that_was_made() {
    let desk = Desk::new();
    desk.folder("Inbox");
    desk.write("Inbox", "a.pdf", b"invoice 93");
    let result = happened(desk.run(&copy_call(&desk, 1, "a.pdf", "Inbox", "Archive", "b.pdf")));
    let mark = text_of(part(&result, "fingerprint")).to_owned();

    let undo = remove_copy_call(&desk, 2, "b.pdf", "Archive", &mark);
    assert_eq!(happened(desk.run(&undo)), nothing());
    assert!(!desk.has("Archive", "b.pdf"));
    // The file it was copied from is untouched.
    assert_eq!(desk.read("Inbox", "a.pdf"), b"invoice 93");

    // The same undo again changes nothing more, even when a new file with
    // the same name and the same content has appeared since.
    desk.write("Archive", "b.pdf", b"invoice 93");
    assert_eq!(happened(desk.run(&undo)), nothing());
    assert_eq!(desk.read("Archive", "b.pdf"), b"invoice 93");
    assert_eq!(happened(run(&desk.restarted(), &undo)), nothing());
    assert!(desk.has("Archive", "b.pdf"));
}

#[test]
fn a_copy_that_is_already_gone_counts_as_removed() {
    let desk = Desk::new();
    desk.folder("Archive");
    let undo = remove_copy_call(&desk, 1, "b.pdf", "Archive", &mark(b"invoice 93"));
    assert_eq!(happened(desk.run(&undo)), nothing());
    assert_eq!(happened(desk.run(&undo)), nothing());
}

#[test]
fn a_copy_someone_has_changed_since_is_left_alone() {
    let desk = Desk::new();
    desk.folder("Inbox");
    desk.folder("Archive/Folder");
    desk.write("Inbox", "a.pdf", b"invoice 93");
    let result = happened(desk.run(&copy_call(&desk, 1, "a.pdf", "Inbox", "Archive", "b.pdf")));
    let mark = text_of(part(&result, "fingerprint")).to_owned();

    // One byte different, at the same length.
    desk.write("Archive", "b.pdf", b"invoice 94");
    let undo = remove_copy_call(&desk, 2, "b.pdf", "Archive", &mark);
    assert_eq!(
        did_not_happen(desk.run(&undo)),
        "\"b.pdf\" in \"Archive\" has changed since Sovra copied it there, so Sovra left it \
         alone."
    );
    assert_eq!(desk.read("Archive", "b.pdf"), b"invoice 94");
    // Longer, too.
    desk.write("Archive", "b.pdf", b"invoice 93 and more");
    assert_eq!(
        did_not_happen(desk.run(&remove_copy_call(&desk, 3, "b.pdf", "Archive", &mark))),
        "\"b.pdf\" in \"Archive\" has changed since Sovra copied it there, so Sovra left it \
         alone."
    );
    assert!(desk.has("Archive", "b.pdf"));

    // A mark Sovra never gave is no mark at all.
    assert_eq!(
        did_not_happen(desk.run(&remove_copy_call(&desk, 4, "b.pdf", "Archive", "c0ffee"))),
        "Sovra cannot tell which file this step made, so it left \"b.pdf\" in \"Archive\" \
         alone."
    );
    // Something that is not a file is never removed, whatever the mark says.
    assert_eq!(
        did_not_happen(desk.run(&remove_copy_call(&desk, 5, "Folder", "Archive", &mark))),
        "\"Folder\" in \"Archive\" is a folder, not a file."
    );
    assert!(desk.has("Archive", "Folder"));
}

#[test]
fn a_removal_that_the_disk_refuses_did_not_happen() {
    let desk = Desk::new();
    desk.folder("Archive");
    desk.write("Archive", "b.pdf", b"copy");
    let undo = remove_copy_call(&desk, 1, "b.pdf", "Archive", &mark(b"copy"));
    desk.files.faults.fail_at(Point::BeforeRemove);
    assert_eq!(
        did_not_happen(desk.run(&undo)),
        "Sovra could not remove \"b.pdf\" from \"Archive\"."
    );
    desk.files.faults.clear();
    assert_eq!(desk.read("Archive", "b.pdf"), b"copy");
    // Nothing was changed, so Sovra's record says so too, and the same undo
    // can be tried again.
    assert_eq!(
        did_not_happen(desk.files.already_happened(&undo)),
        "Sovra has no record of starting this step, so nothing was changed."
    );
    assert_eq!(happened(desk.run(&undo)), nothing());
    assert!(!desk.has("Archive", "b.pdf"));
}

// ---- files.move -----------------------------------------------------------

#[test]
fn a_file_is_moved_out_of_one_folder_and_into_another() {
    let desk = Desk::new();
    desk.folder("Inbox");
    desk.write("Inbox", "a.pdf", b"invoice 93");
    desk.write("Inbox", "other.pdf", b"stays");
    let moving = move_call(&desk, 1, "a.pdf", "Inbox", "Paid");
    assert_eq!(happened(desk.run(&moving)), copied("a.pdf", b"invoice 93"));
    assert_eq!(desk.names("Inbox"), ["other.pdf"]);
    assert_eq!(desk.names("Paid"), ["a.pdf"]);
    assert_eq!(desk.read("Paid", "a.pdf"), b"invoice 93");

    // The same key again: the file is no longer in Inbox, and that is not
    // a failure, because this call is what moved it.
    assert_eq!(happened(desk.run(&moving)), copied("a.pdf", b"invoice 93"));
    assert_eq!(
        happened(run(&desk.restarted(), &moving)),
        copied("a.pdf", b"invoice 93")
    );
    assert_eq!(desk.names("Paid"), ["a.pdf"]);
}

#[test]
fn an_ordinary_move_never_lands_on_anything_that_is_there() {
    let desk = Desk::new();
    desk.folder("Inbox");
    desk.folder("Paid/b.pdf");
    desk.write("Inbox", "a.pdf", b"new");
    desk.write("Inbox", "b.pdf", b"new");
    desk.write("Paid", "a.pdf", b"old");
    assert_eq!(
        did_not_happen(desk.run(&move_call(&desk, 1, "a.pdf", "Inbox", "Paid"))),
        "There is already a file called \"a.pdf\" in \"Paid\", and Sovra never writes over \
         anything."
    );
    assert_eq!(desk.read("Inbox", "a.pdf"), b"new");
    assert_eq!(desk.read("Paid", "a.pdf"), b"old");
    assert_eq!(
        did_not_happen(desk.run(&move_call(&desk, 2, "b.pdf", "Inbox", "Paid"))),
        "There is already a folder called \"b.pdf\" in \"Paid\", and Sovra never writes over \
         anything."
    );
    // A file that takes the name between the look and the move is still not
    // written over: the move itself refuses.
    desk.write("Inbox", "c.pdf", b"new");
    let racing = move_call(&desk, 3, "c.pdf", "Inbox", "Paid");
    let late = desk.path("Paid").join("c.pdf");
    desk.files.faults.on_reach(move |point| {
        if point == Point::BeforePlace {
            fs::write(&late, b"got there first").unwrap();
        }
    });
    assert_eq!(
        did_not_happen(desk.run(&racing)),
        "There is already a file called \"c.pdf\" in \"Paid\", and Sovra never writes over \
         anything."
    );
    desk.files.faults.clear();
    assert_eq!(desk.read("Inbox", "c.pdf"), b"new");
    assert_eq!(desk.read("Paid", "c.pdf"), b"got there first");
    assert_eq!(
        did_not_happen(desk.files.already_happened(&racing)),
        "Sovra has no record of starting this step, so nothing was changed."
    );
}

#[test]
fn a_move_of_what_is_not_there_or_is_there_already_is_refused_in_plain_words() {
    let desk = Desk::new();
    desk.folder("Inbox/Folder");
    desk.write("Inbox", "a.pdf", b"x");
    assert_eq!(
        did_not_happen(desk.run(&move_call(&desk, 1, "missing.pdf", "Inbox", "Paid"))),
        "There is no file called \"missing.pdf\" in \"Inbox\"."
    );
    assert_eq!(
        did_not_happen(desk.run(&move_call(&desk, 2, "Folder", "Inbox", "Paid"))),
        "\"Folder\" in \"Inbox\" is a folder, not a file."
    );
    assert_eq!(
        did_not_happen(desk.run(&move_call(&desk, 3, "a.pdf", "Inbox", "Inbox"))),
        "\"a.pdf\" is already in \"Inbox\"."
    );
    assert_eq!(desk.read("Inbox", "a.pdf"), b"x");
}

#[test]
fn a_move_told_to_replace_replaces_an_ordinary_file_and_nothing_else() {
    let desk = Desk::new();
    desk.folder("Inbox");
    desk.folder("Paid/folder.pdf");
    desk.write("Inbox", "a.pdf", b"new");
    desk.write("Paid", "a.pdf", b"old");
    let replace = replacing(move_call(&desk, 1, "a.pdf", "Inbox", "Paid"));
    // It is the call the catalogue declares final.
    assert_eq!(replace.class, sovra_core::workflows::EffectClass::Final);
    assert_eq!(happened(desk.run(&replace)), copied("a.pdf", b"new"));
    assert_eq!(desk.read("Paid", "a.pdf"), b"new");
    assert!(!desk.has("Inbox", "a.pdf"));
    // The same key again does not replace anything a second time.
    desk.write("Inbox", "a.pdf", b"newer");
    assert_eq!(happened(desk.run(&replace)), copied("a.pdf", b"new"));
    assert_eq!(desk.read("Paid", "a.pdf"), b"new");
    assert_eq!(desk.read("Inbox", "a.pdf"), b"newer");

    // Where nothing has the name it is an ordinary move.
    desk.write("Inbox", "b.pdf", b"b");
    let free = replacing(move_call(&desk, 2, "b.pdf", "Inbox", "Paid"));
    assert_eq!(happened(desk.run(&free)), copied("b.pdf", b"b"));

    // A folder or a link is never replaced.
    desk.write("Inbox", "folder.pdf", b"file");
    assert_eq!(
        did_not_happen(desk.run(&replacing(move_call(
            &desk,
            3,
            "folder.pdf",
            "Inbox",
            "Paid"
        )))),
        "\"folder.pdf\" in \"Paid\" is not an ordinary file, so Sovra will not replace it."
    );
    #[cfg(unix)]
    {
        desk.folder("Elsewhere");
        desk.write("Elsewhere", "target.pdf", b"outside");
        desk.write("Inbox", "link.pdf", b"file");
        std::os::unix::fs::symlink(
            desk.path("Elsewhere").join("target.pdf"),
            desk.path("Paid").join("link.pdf"),
        )
        .unwrap();
        assert_eq!(
            did_not_happen(desk.run(&replacing(move_call(&desk, 4, "link.pdf", "Inbox", "Paid")))),
            "\"link.pdf\" in \"Paid\" is not an ordinary file, so Sovra will not replace it."
        );
        assert_eq!(desk.read("Elsewhere", "target.pdf"), b"outside");
        assert_eq!(desk.read("Inbox", "link.pdf"), b"file");
    }
}

#[test]
fn a_move_that_runs_out_of_time_before_it_moves_changed_nothing() {
    let desk = Desk::new();
    desk.folder("Inbox");
    desk.write("Inbox", "a.pdf", b"invoice");
    let moving = move_call(&desk, 1, "a.pdf", "Inbox", "Paid");
    // Whoever waited stops after Sovra wrote down what it was about to do
    // and before it did it.
    let watch = std::sync::Arc::new(CallWatch::new());
    let stopper = watch.clone();
    desk.files.faults.on_reach(move |point| {
        if point == Point::RecordStarted {
            assert_eq!(
                stopper.stop(),
                sovra_core::workflow_files::StoppedWhen::BeforeAnyChange
            );
        }
    });
    assert_eq!(
        did_not_happen(desk.files.carry_out(&moving, &watch)),
        OUT_OF_TIME
    );
    desk.files.faults.clear();
    assert_eq!(desk.names("Inbox"), ["a.pdf"]);
    assert_eq!(desk.names("Paid"), [] as [&str; 0]);
    // The note that it was about to move was taken back again.
    assert_eq!(
        did_not_happen(desk.files.already_happened(&moving)),
        "Sovra has no record of starting this step, so nothing was changed."
    );
}

// ---- files.move_back ------------------------------------------------------

#[test]
fn a_moved_file_is_moved_back_while_it_is_still_the_file_that_was_moved() {
    let desk = Desk::new();
    desk.folder("Inbox");
    desk.write("Inbox", "a.pdf", b"invoice 93");
    let result = happened(desk.run(&move_call(&desk, 1, "a.pdf", "Inbox", "Paid")));
    let mark = text_of(part(&result, "fingerprint")).to_owned();

    let back = move_back_call(&desk, 2, "a.pdf", "Paid", "Inbox", &mark);
    assert_eq!(happened(desk.run(&back)), nothing());
    assert_eq!(desk.read("Inbox", "a.pdf"), b"invoice 93");
    assert_eq!(desk.names("Paid"), [] as [&str; 0]);
    // Again, and after Sovra was opened again: nothing more.
    assert_eq!(happened(desk.run(&back)), nothing());
    assert_eq!(happened(run(&desk.restarted(), &back)), nothing());
    assert_eq!(desk.names("Inbox"), ["a.pdf"]);

    // A file that someone already put back by hand counts as moved back,
    // under a key that never ran.
    let by_hand = move_back_call(&desk, 3, "a.pdf", "Paid", "Inbox", &mark);
    assert_eq!(happened(desk.run(&by_hand)), nothing());
    assert_eq!(desk.names("Inbox"), ["a.pdf"]);
}

#[test]
fn a_moved_file_someone_has_changed_or_replaced_is_left_where_it_is() {
    let desk = Desk::new();
    desk.folder("Inbox");
    desk.write("Inbox", "a.pdf", b"invoice 93");
    let result = happened(desk.run(&move_call(&desk, 1, "a.pdf", "Inbox", "Paid")));
    let mark = text_of(part(&result, "fingerprint")).to_owned();

    // Another file has taken its old name since.
    desk.write("Inbox", "a.pdf", b"a newer invoice");
    assert_eq!(
        did_not_happen(desk.run(&move_back_call(&desk, 2, "a.pdf", "Paid", "Inbox", &mark))),
        "Something else called \"a.pdf\" is now in \"Inbox\", so Sovra left the one in \"Paid\" \
         where it is."
    );
    assert_eq!(desk.read("Inbox", "a.pdf"), b"a newer invoice");
    assert_eq!(desk.read("Paid", "a.pdf"), b"invoice 93");
    fs::remove_file(desk.path("Inbox").join("a.pdf")).unwrap();

    // The moved file itself was changed.
    desk.write("Paid", "a.pdf", b"invoice 93, edited");
    assert_eq!(
        did_not_happen(desk.run(&move_back_call(&desk, 3, "a.pdf", "Paid", "Inbox", &mark))),
        "\"a.pdf\" in \"Paid\" has changed since Sovra moved it there, so Sovra left it where \
         it is."
    );
    assert_eq!(desk.names("Inbox"), [] as [&str; 0]);

    // It is gone from where it was moved to, and not back either.
    fs::remove_file(desk.path("Paid").join("a.pdf")).unwrap();
    assert_eq!(
        did_not_happen(desk.run(&move_back_call(&desk, 4, "a.pdf", "Paid", "Inbox", &mark))),
        "There is no file called \"a.pdf\" in \"Paid\" any more, so there is nothing to move \
         back."
    );
    // A mark Sovra never gave.
    assert_eq!(
        did_not_happen(desk.run(&move_back_call(
            &desk, 5, "a.pdf", "Paid", "Inbox", "c0ffee"
        ))),
        "Sovra cannot tell which file this step moved, so it left \"a.pdf\" where it is."
    );
}

// ---- files.make_folder ----------------------------------------------------

#[test]
fn a_folder_is_made_once_and_is_fine_when_it_is_already_there() {
    let desk = Desk::new();
    let paid = desk.folder("Paid");
    let make = make_folder_call(&desk, 1, "2026", "Paid");
    let made = Value::record([
        ("made", Value::YesNo(true)),
        ("folder", text(&format!("{paid}/2026"))),
    ]);
    assert_eq!(happened(desk.run(&make)), made);
    assert!(desk.path("Paid").join("2026").is_dir());
    // The same key again gives back what the first call gave.
    assert_eq!(happened(desk.run(&make)), made);
    assert_eq!(happened(run(&desk.restarted(), &make)), made);

    // Another key finds it there: that is not a failure, and it says it did
    // not make it.
    let again = make_folder_call(&desk, 2, "2026", "Paid");
    let there = Value::record([
        ("made", Value::YesNo(false)),
        ("folder", text(&format!("{paid}/2026"))),
    ]);
    assert_eq!(happened(desk.run(&again)), there);
    assert_eq!(happened(desk.run(&again)), there);
    // The location it gives back is one a later step can be pointed at.
    desk.write("Paid/2026", "a.pdf", b"x");
    let listing = call(
        BuiltinAction::FilesList,
        3,
        &[("folder", text(&format!("{paid}/2026")))],
    );
    assert_eq!(
        part(&happened(desk.run(&listing)), "count"),
        &Value::number(1)
    );
}

#[test]
fn a_folder_is_not_made_where_something_else_has_the_name() {
    let desk = Desk::new();
    desk.folder("Paid");
    desk.write("Paid", "2026", b"a file");
    assert_eq!(
        did_not_happen(desk.run(&make_folder_call(&desk, 1, "2026", "Paid"))),
        "There is already a file called \"2026\" in \"Paid\", so a folder of that name cannot \
         be made."
    );
    assert_eq!(desk.read("Paid", "2026"), b"a file");
    #[cfg(unix)]
    {
        desk.folder("Elsewhere");
        std::os::unix::fs::symlink(desk.path("Elsewhere"), desk.path("Paid").join("linked"))
            .unwrap();
        assert_eq!(
            did_not_happen(desk.run(&make_folder_call(&desk, 2, "linked", "Paid"))),
            "\"linked\" in \"Paid\" is a link to somewhere else, and Sovra does not follow \
             links."
        );
        assert_eq!(desk.names("Elsewhere"), [] as [&str; 0]);
    }
    // A name of Sovra's own.
    let working = a_working_name();
    assert_eq!(
        did_not_happen(desk.run(&make_folder_call(&desk, 3, &working, "Paid"))),
        format!(
            "\"{working}\" is a name Sovra keeps for a file it is still writing, so no step may \
             use it."
        )
    );
}

#[cfg(unix)]
#[test]
fn what_the_person_may_not_change_is_refused_in_plain_words() {
    use std::os::unix::fs::PermissionsExt as _;
    let desk = Desk::new();
    desk.folder("Inbox");
    desk.folder("Locked");
    desk.write("Inbox", "a.pdf", b"x");
    let locked = desk.path("Locked");
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o555)).unwrap();
    // Someone who may do anything on this computer is not stopped by this.
    if fs::write(locked.join("probe"), b"").is_ok() {
        fs::remove_file(locked.join("probe")).unwrap();
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o755)).unwrap();
        return;
    }
    assert_eq!(
        did_not_happen(desk.run(&copy_call(&desk, 1, "a.pdf", "Inbox", "Locked", "a.pdf"))),
        "Sovra is not allowed to put files in \"Locked\"."
    );
    assert_eq!(
        did_not_happen(desk.run(&move_call(&desk, 2, "a.pdf", "Inbox", "Locked"))),
        "Sovra is not allowed to move \"a.pdf\" out of \"Inbox\" or into \"Locked\"."
    );
    assert_eq!(
        did_not_happen(desk.run(&make_folder_call(&desk, 3, "2026", "Locked"))),
        "Sovra is not allowed to make a folder in \"Locked\"."
    );
    assert_eq!(desk.read("Inbox", "a.pdf"), b"x");
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(desk.names("Locked"), [] as [&str; 0]);
}

// ---- undo chains ----------------------------------------------------------

#[test]
fn a_copy_and_its_undo_leave_the_folders_as_they_were() {
    let desk = Desk::new();
    desk.folder("Inbox");
    desk.folder("Archive");
    desk.write("Inbox", "a.pdf", b"invoice 93");
    desk.write("Archive", "kept.pdf", b"kept");
    let result = happened(desk.run(&copy_call(&desk, 1, "a.pdf", "Inbox", "Archive", "a.pdf")));
    // The undo is filled in from what the step was given and gave back, the
    // way the journal fills it.
    let undo = remove_copy_call(
        &desk,
        2,
        "a.pdf",
        "Archive",
        text_of(part(&result, "fingerprint")),
    );
    assert_eq!(happened(desk.run(&undo)), nothing());
    assert_eq!(desk.names("Inbox"), ["a.pdf"]);
    assert_eq!(desk.names("Archive"), ["kept.pdf"]);
    assert_eq!(desk.read("Inbox", "a.pdf"), b"invoice 93");
}

#[test]
fn a_move_and_its_undo_leave_the_folders_as_they_were() {
    let desk = Desk::new();
    desk.folder("Inbox");
    desk.folder("Paid");
    desk.write("Inbox", "a.pdf", b"invoice 93");
    desk.write("Paid", "kept.pdf", b"kept");
    let result = happened(desk.run(&move_call(&desk, 1, "a.pdf", "Inbox", "Paid")));
    let undo = move_back_call(
        &desk,
        2,
        "a.pdf",
        "Paid",
        "Inbox",
        text_of(part(&result, "fingerprint")),
    );
    assert_eq!(happened(desk.run(&undo)), nothing());
    assert_eq!(desk.names("Inbox"), ["a.pdf"]);
    assert_eq!(desk.names("Paid"), ["kept.pdf"]);
    assert_eq!(desk.read("Inbox", "a.pdf"), b"invoice 93");
}

#[test]
fn one_key_is_never_worked_on_twice_at_once() {
    let desk = Desk::new();
    desk.folder("Inbox");
    desk.write("Inbox", "a.pdf", b"x");
    let copy = copy_call(&desk, 1, "a.pdf", "Inbox", "Archive", "a.pdf");
    let running = desk.files.enter(copy.key).expect("nothing has the key yet");
    assert_eq!(
        cannot_tell(desk.run(&copy)),
        "This step is still being carried out."
    );
    assert_eq!(
        cannot_tell(desk.files.already_happened(&copy)),
        "This step is still being carried out."
    );
    assert_eq!(desk.names("Archive"), [] as [&str; 0]);
    drop(running);
    assert_eq!(happened(desk.run(&copy)), copied("a.pdf", b"x"));
}
