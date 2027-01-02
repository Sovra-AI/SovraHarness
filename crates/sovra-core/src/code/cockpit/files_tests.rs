use super::*;

#[test]
fn the_heading_counts_the_files_or_says_none() {
    assert_eq!(files_count(0), "none");
    assert_eq!(files_count(4), "4");
    assert_eq!(NO_FILES, "Nothing changed yet.");
}

#[test]
fn changes_are_said_only_when_there_is_something_to_say() {
    let saved = "All changes saved";
    assert_eq!(changes_note(saved, Save::Nothing, "checkout", 0), None);
    assert_eq!(
        changes_note(saved, Save::Nothing, "checkout", 2).as_deref(),
        Some(saved),
        "a session that edited files is told they are saved"
    );
    // Sovra has not looked yet, or the folder keeps no saves: said either way.
    assert_eq!(
        changes_note(CHECKING, Save::Checking, PROJECT_FOLDER, 0).as_deref(),
        Some(CHECKING)
    );
    assert_eq!(
        changes_note(NO_CHECKPOINTS, Save::NoCheckpoints, PROJECT_FOLDER, 0).as_deref(),
        Some(NO_CHECKPOINTS)
    );
}

#[test]
fn unsaved_changes_say_where_they_are() {
    let line = "Not saved yet: 4 files changed";
    assert_eq!(
        changes_note(line, Save::Ready, "checkout-validation", 4).as_deref(),
        Some("Not saved yet: 4 files changed in checkout-validation.")
    );
    // Git can report changes the board saw no file of: still said.
    assert_eq!(
        changes_note(line, Save::Clashing, PROJECT_FOLDER, 0).as_deref(),
        Some("Not saved yet: 4 files changed in the project folder.")
    );
}

/// The session's own edit steps and the folder's state are two sources. With
/// no file of its own and changes in the folder, "Nothing changed yet" over
/// "Not saved yet: 1 file changed" would contradict itself.
#[test]
fn files_edited_never_says_nothing_changed_over_changes_in_the_folder() {
    for dirty in [Save::Ready, Save::Clashing] {
        assert_eq!(files_part(0, dirty), FilesPart::Hidden, "{dirty:?}");
        // Changes speaks alone, and still says what is there.
        assert_eq!(
            changes_note("Not saved yet: 1 file changed", dirty, PROJECT_FOLDER, 0).as_deref(),
            Some("Not saved yet: 1 file changed in the project folder.")
        );
        assert_eq!(files_part(2, dirty), FilesPart::List);
    }
    // Nothing of its own and nothing in the folder: that is said.
    for clean in [Save::Nothing, Save::Checking, Save::NoCheckpoints] {
        assert_eq!(files_part(0, clean), FilesPart::Nothing, "{clean:?}");
        assert_eq!(files_part(3, clean), FilesPart::List, "{clean:?}");
    }
}

#[test]
fn the_rail_in_one_line_is_as_true_as_its_parts() {
    let dirty = "Not saved yet: 1 file changed";
    assert_eq!(rail_line(0, Save::Ready, dirty), dirty);
    assert_eq!(rail_line(0, Save::Clashing, dirty), dirty);
    assert_eq!(
        rail_line(6, Save::Ready, "Not saved yet: 6 files changed"),
        "Files edited 6 · Not saved yet: 6 files changed"
    );
    assert_eq!(
        rail_line(0, Save::Nothing, "All changes saved"),
        "No files edited · All changes saved"
    );
    assert_eq!(
        rail_line(0, Save::Checking, CHECKING),
        format!("No files edited · {CHECKING}")
    );
}
