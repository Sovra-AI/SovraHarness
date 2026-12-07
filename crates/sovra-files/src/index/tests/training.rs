//! The "OK to train on" mark and the text a training run reads from a folder.

use super::*;

#[test]
fn a_folder_starts_unmarked_and_its_mark_survives_a_scan_and_a_reopen() {
    let fixture = Fixture::new();
    fixture.write("notes.md", "Water the basil every morning.");
    let store = fixture.store();
    let root = store.add_root(&fixture.source()).unwrap();
    assert!(!root.train_ok);
    assert!(!store.list().unwrap()[0].train_ok);

    store.set_train_ok(&root.id, true).unwrap();
    // The scan read the folder before the mark changed in a real race; saving
    // its copy must keep the stored mark.
    let scanned = store.scan(&root.id, &Observer::default()).unwrap();
    assert_eq!(scanned.status, IndexStatus::Ready);
    assert!(fixture.store().list().unwrap()[0].train_ok);

    let mut stale = fixture.store().list().unwrap().remove(0);
    stale.train_ok = false;
    let db = fixture.store().connect().unwrap();
    save_root(&db, &stale).unwrap();
    assert!(fixture.store().list().unwrap()[0].train_ok);

    fixture.store().set_train_ok(&root.id, false).unwrap();
    assert!(!fixture.store().list().unwrap()[0].train_ok);
    assert!(fixture.store().set_train_ok("missing", true).is_err());
}

#[test]
fn training_text_is_each_current_file_without_search_headers() {
    let fixture = Fixture::new();
    let long = (0..400).fold(String::new(), |mut long, n| {
        use std::fmt::Write as _;
        let _ = writeln!(long, "Line {n} about tomatoes and basil.");
        long
    });
    fixture.write("a/long.txt", &long);
    fixture.write("b.md", "# Basil\n\nPinch the tips.");
    let store = fixture.store();
    let root = store.add_root(&fixture.source()).unwrap();
    store.scan(&root.id, &Observer::default()).unwrap();

    let files = store.training_text(&root.id, usize::MAX).unwrap();
    assert_eq!(files.len(), 2);
    // Path order, and a long file comes back whole although it was stored in pieces.
    assert_eq!(files[0], long);
    assert!(files[1].contains("Pinch the tips."));
    assert!(files.iter().all(|text| !text.contains("Source: ")));
    let size = store.training_size(&root.id).unwrap();
    assert!(size >= (long.len() + "Pinch the tips.".len()) as u64);

    let bounded = store.training_text(&root.id, 100).unwrap();
    assert_eq!(bounded.concat().len(), 100);
    assert_eq!(bounded, vec![long[..100].to_owned()]);
}

#[test]
fn removed_files_are_not_training_text() {
    let fixture = Fixture::new();
    fixture.write("keep.txt", "Keep this sentence about roses.");
    fixture.write("gone.txt", "This file is deleted before training.");
    let store = fixture.store();
    let root = store.add_root(&fixture.source()).unwrap();
    store.scan(&root.id, &Observer::default()).unwrap();
    std::fs::remove_file(fixture.source().join("gone.txt")).unwrap();
    store.scan(&root.id, &Observer::default()).unwrap();
    assert_eq!(
        store.training_text(&root.id, usize::MAX).unwrap(),
        vec!["Keep this sentence about roses.".to_owned()]
    );
    assert_eq!(
        store.training_text("missing", usize::MAX).unwrap(),
        Vec::<String>::new()
    );
}
