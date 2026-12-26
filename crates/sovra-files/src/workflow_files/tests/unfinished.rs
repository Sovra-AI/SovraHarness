//! What is left in the folder when Sovra is ended while it writes a file
//! there: it is known by its exact name, it is cleared away, and nothing else
//! is.

use sovra_core::workflow_files::WorkflowFiles as _;

use super::*;
use crate::workflow_files::faults::Point;

const NEVER_STARTED: &str = "Sovra has no record of starting this step, so nothing was changed.";
const STOPPED: &str = "Sovra was stopped while it was writing \"film.bin\" into \"Invoice 17\".";

/// A film to copy, and the folder it is to go into.
fn a_film() -> (Desk, ActionCall) {
    let desk = Desk::new();
    desk.folder("Films");
    desk.write("Films", "film.bin", b"a long film");
    let copy = copy_call(&desk, 1, "film.bin", "Films", "Invoice 17", "film.bin");
    (desk, copy)
}

/// The same, ended hard while the copy was being written.
fn cut_off() -> (Desk, ActionCall, String) {
    let (desk, copy) = a_film();
    desk.files.faults.crash_at(Point::TempPartWritten);
    cannot_tell(desk.run(&copy));
    let part = desk.half_written("Invoice 17");
    assert_eq!(desk.names("Invoice 17"), [part.as_str()]);
    (desk, copy, part)
}

#[test]
fn a_copy_is_written_down_before_its_first_byte() {
    let (desk, copy) = a_film();
    let note = desk
        .path("sovra-records")
        .join(format!("{}.json", copy.key));
    let folder = desk.path("Invoice 17");
    let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let noted = std::sync::Arc::clone(&seen);
    desk.files.faults.on_reach(move |point| {
        let parts = fs::read_dir(&folder).unwrap().count();
        noted.lock().unwrap().push((point, note.is_file(), parts));
    });
    happened(desk.run(&copy));
    let seen = seen.lock().unwrap();
    // The note is there while the folder is still empty.
    assert!(seen.contains(&(Point::RecordWriting, true, 0)), "{seen:?}");
    let without: Vec<_> = seen
        .iter()
        .filter(|(_, noted, parts)| !noted && *parts > 0)
        .collect();
    assert_eq!(without, [] as [&(Point, bool, usize); 0]);
}

#[test]
fn what_stands_in_no_note_of_this_sovras_is_never_touched() {
    let (desk, copy, part) = cut_off();
    let note = desk
        .path("sovra-records")
        .join(format!("{}.json", copy.key));
    let whole_note = fs::read_to_string(&note).unwrap();
    // The note was lost. For all Sovra knows another computer is writing the
    // file at this moment.
    fs::remove_file(&note).unwrap();
    let restarted = desk.restarted();
    assert_eq!(
        did_not_happen(restarted.already_happened(&copy)),
        NEVER_STARTED
    );
    restarted.clear_away(&copy);
    assert_eq!(desk.names("Invoice 17"), [part.as_str()]);
    // It is not in the way of the same call either.
    happened(run(&restarted, &copy));
    assert_eq!(desk.names("Invoice 17"), [part.as_str(), "film.bin"]);

    // A note that names no file, as the build before this one wrote it.
    fs::remove_file(desk.path("Invoice 17").join("film.bin")).unwrap();
    let named = format!(",\"working\":\"{part}\"");
    assert!(whole_note.contains(&named), "{whole_note}");
    fs::write(&note, whole_note.replace(&named, "")).unwrap();
    assert_eq!(
        did_not_happen(restarted.already_happened(&copy)),
        format!("{STOPPED} A part of it may still be there.")
    );
    assert_eq!(desk.names("Invoice 17"), [part.as_str()]);

    // And one that names a file of the person's.
    desk.write("Invoice 17", "thesis.txt", b"years of work");
    fs::write(&note, whole_note.replace(&part, "thesis.txt")).unwrap();
    cannot_tell(restarted.already_happened(&copy));
    cannot_tell(run(&restarted, &copy));
    restarted.clear_away(&copy);
    assert_eq!(desk.read("Invoice 17", "thesis.txt"), b"years of work");
    assert_eq!(desk.names("Invoice 17"), [part.as_str(), "thesis.txt"]);
}

#[test]
fn a_part_that_cannot_be_removed_is_named_with_its_folder() {
    let (desk, copy, part) = cut_off();
    let restarted = desk.restarted();
    restarted.faults.fail_at(Point::BeforeClear);
    let left = format!(
        "Sovra could not remove the part it had written, \"{part}\" in \"Invoice 17\". You can \
         delete that file."
    );
    // As often as it is asked, for the note stays as long as the part does.
    for _ in 0..2 {
        assert_eq!(
            did_not_happen(restarted.already_happened(&copy)),
            format!("{STOPPED} {left}")
        );
    }
    // The same call again does nothing on top of it.
    assert_eq!(did_not_happen(run(&restarted, &copy)), left);
    assert_eq!(desk.names("Invoice 17"), [part.as_str()]);
    // Once it can be, it is, and the copy is made.
    restarted.faults.clear();
    assert_eq!(
        happened(run(&restarted, &copy)),
        copied("film.bin", b"a long film")
    );
    assert_eq!(desk.names("Invoice 17"), ["film.bin"]);
}

#[test]
fn a_call_that_ends_itself_says_so_when_its_part_stays() {
    let (desk, copy) = a_film();
    let watch = std::sync::Arc::new(CallWatch::new());
    let nobody_waits = std::sync::Arc::clone(&watch);
    desk.files.faults.on_reach(move |point| {
        if point == Point::TempPartWritten {
            nobody_waits.stop();
        }
    });
    desk.files.faults.fail_at(Point::BeforeClear);
    let why = did_not_happen(desk.files.carry_out(&copy, &watch));
    let part = desk.half_written("Invoice 17");
    assert_eq!(
        why,
        format!(
            "The time this step was given ran out before it was finished. Sovra could not remove \
             the part it had written, \"{part}\" in \"Invoice 17\". You can delete that file."
        )
    );
    // It is still written down, so it is cleared away when it can be.
    desk.files.faults.clear();
    did_not_happen(desk.restarted().already_happened(&copy));
    assert_eq!(desk.names("Invoice 17"), [] as [&str; 0]);
}

#[test]
fn a_folder_that_cannot_be_opened_is_named_with_what_may_be_in_it() {
    let (desk, copy, part) = cut_off();
    // A memory stick that was taken out.
    let away = desk.path("away");
    fs::rename(desk.path("Invoice 17"), &away).unwrap();
    let restarted = desk.restarted();
    assert_eq!(
        did_not_happen(restarted.already_happened(&copy)),
        format!(
            "{STOPPED} Sovra could not look in \"Invoice 17\" for the part it had written, \
             \"{part}\"."
        )
    );
    // And put in again.
    fs::rename(&away, desk.path("Invoice 17")).unwrap();
    assert_eq!(
        did_not_happen(restarted.already_happened(&copy)),
        format!("{STOPPED} Nothing of it is left there.")
    );
    assert_eq!(desk.names("Invoice 17"), [] as [&str; 0]);
}

#[cfg(unix)]
#[test]
fn what_is_not_the_file_sovra_was_writing_stays() {
    let (desk, copy, part) = cut_off();
    desk.folder("Elsewhere");
    desk.write("Elsewhere", "thesis.txt", b"years of work");
    let place = desk.path("Invoice 17").join(&part);
    let left = format!(
        "{STOPPED} What is called \"{part}\" in \"Invoice 17\" is not the file Sovra was writing, \
         so Sovra left it there."
    );
    let restarted = desk.restarted();
    // A link of that name, and a folder of that name.
    fs::remove_file(&place).unwrap();
    std::os::unix::fs::symlink(desk.path("Elsewhere").join("thesis.txt"), &place).unwrap();
    assert_eq!(did_not_happen(restarted.already_happened(&copy)), left);
    did_not_happen(run(&restarted, &copy));
    assert!(place.symlink_metadata().unwrap().is_symlink());
    assert_eq!(desk.read("Elsewhere", "thesis.txt"), b"years of work");

    fs::remove_file(&place).unwrap();
    fs::create_dir(&place).unwrap();
    assert_eq!(did_not_happen(restarted.already_happened(&copy)), left);
    assert!(place.is_dir());
}

#[test]
fn a_run_clears_away_what_its_own_call_left_and_nothing_else() {
    let (desk, copy, part) = cut_off();
    let restarted = desk.restarted();
    // The same step of a trial run, and another call into the same folder.
    restarted.clear_away(&tried(copy.clone()));
    restarted.clear_away(&copy_call(
        &desk,
        2,
        "film.bin",
        "Films",
        "Invoice 17",
        "film.bin",
    ));
    assert_eq!(desk.names("Invoice 17"), [part.as_str()]);
    restarted.clear_away(&copy);
    assert_eq!(desk.names("Invoice 17"), [] as [&str; 0]);
    assert_eq!(
        did_not_happen(restarted.already_happened(&copy)),
        NEVER_STARTED
    );
    // A copy that was made is not what a call left behind.
    happened(run(&restarted, &copy));
    restarted.clear_away(&copy);
    assert_eq!(desk.names("Invoice 17"), ["film.bin"]);
    assert_eq!(
        happened(restarted.already_happened(&copy)),
        copied("film.bin", b"a long film")
    );
}

#[test]
fn a_file_that_was_written_whole_goes_only_while_there_is_another() {
    let (desk, copy) = a_film();
    desk.files.faults.crash_at(Point::BeforePublish);
    cannot_tell(desk.run(&copy));
    let part = desk.half_written("Invoice 17");
    let restarted = desk.restarted();
    // Somebody deleted the film. What Sovra wrote is all there is.
    fs::remove_file(desk.path("Films").join("film.bin")).unwrap();
    restarted.clear_away(&copy);
    assert_eq!(desk.read("Invoice 17", &part), b"a long film");
    assert_eq!(
        cannot_tell(restarted.already_happened(&copy)),
        format!(
            "Sovra started this step earlier and did not hear how it ended. There is no \
             file called \"film.bin\" in \"Invoice 17\" now. What Sovra had written is still in \
             \"Invoice 17\", as \"{part}\"."
        )
    );
    desk.write("Films", "film.bin", b"a long film");
    restarted.clear_away(&copy);
    assert_eq!(desk.names("Invoice 17"), [] as [&str; 0]);
}

#[test]
fn a_copy_that_is_still_being_written_is_left_alone() {
    let (desk, copy) = a_film();
    let (reached, half_way) = std::sync::mpsc::channel();
    let (go_on, waits) = std::sync::mpsc::channel::<()>();
    desk.files.faults.on_reach(move |point| {
        if point == Point::TempPartWritten {
            reached.send(()).unwrap();
            waits.recv().unwrap();
        }
    });
    std::thread::scope(|scope| {
        let copying = scope.spawn(|| desk.run(&copy));
        half_way.recv().unwrap();
        let part = desk.half_written("Invoice 17");
        desk.files.clear_away(&copy);
        assert!(desk.has("Invoice 17", &part));
        go_on.send(()).unwrap();
        assert_eq!(
            happened(copying.join().unwrap()),
            copied("film.bin", b"a long film")
        );
    });
    assert_eq!(desk.names("Invoice 17"), ["film.bin"]);
}

#[test]
fn a_part_that_a_second_start_could_not_clear_away_is_known_afterwards_too() {
    let (desk, copy) = a_film();
    // The first start wrote the whole file and was ended before it gave it
    // its name. Its note says that it had started.
    desk.files.faults.crash_at(Point::BeforePublish);
    cannot_tell(desk.run(&copy));
    let first = desk.half_written("Invoice 17");
    // The second is stopped half way, and cannot clear up after itself.
    let restarted = std::sync::Arc::new(desk.restarted());
    let watch = std::sync::Arc::new(CallWatch::new());
    let nobody_waits = std::sync::Arc::clone(&watch);
    let same = std::sync::Arc::clone(&restarted);
    restarted.faults.on_reach(move |point| {
        if point == Point::TempPartWritten {
            nobody_waits.stop();
            same.faults.fail_at(Point::BeforeClear);
        }
    });
    let why = cannot_tell(restarted.carry_out(&copy, &watch));
    let part = desk.half_written("Invoice 17");
    assert_ne!(part, first);
    assert_eq!(why.matches(&part).count(), 1, "{why}");
    // It is still in the note, so it goes when it can.
    desk.restarted().clear_away(&copy);
    assert_eq!(desk.names("Invoice 17"), [] as [&str; 0]);
}
