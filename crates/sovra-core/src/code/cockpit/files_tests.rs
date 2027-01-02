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
