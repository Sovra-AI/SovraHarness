//! What changed since the encrypted file was last written whole.
//!
//! A copy of the files is opened as the next Sovra would, and compared with the
//! database that is still open, row by row and definition by definition.

use std::ops::Range;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::Ordering;

use sovra_core::{MemoryError, MemorySearchHelper, MemoryStore as _, NewFact, SharedVaultCipher};
use surrealdb::Surreal;
use surrealdb::engine::any::Any;

use super::SurrealStore;
use super::changes::{MARKS, definitions};
use super::encrypted::{ENCRYPTED_SNAPSHOT_NAME, export_surrealql, import_surrealql};
use super::workflow_encryption_tests::{
    changes_file, changes_file_beside, copied, encrypted, killed_now, names_in, vault,
};
use super::workflows_tests::{Folder, open};

/// Everything in it, as text, without the notes about what is not saved yet.
async fn all_of(db: &Surreal<Any>) -> String {
    let exported = export_surrealql(db).await.expect("it is exported");
    let text = std::str::from_utf8(&exported).unwrap();
    let (before, notes) = text
        .split_once(&format!("-- TABLE DATA: {MARKS}"))
        .expect("the notes have a table");
    let after = notes.split_once("-- TABLE:").map_or("", |(_, after)| after);
    format!("{before}{after}")
}

/// Runs `sql` as one change that was saved.
async fn change(store: &SurrealStore, sql: &str) {
    super::ensure_ok(store.db.query(sql).await.expect("it runs")).expect("it is right");
    store.maybe_flush_encrypted().await.expect("it is saved");
}

async fn fact(store: &SurrealStore, content: &str) {
    store
        .save_fact(NewFact {
            content: content.to_owned(),
            entities: vec!["Grandma".to_owned(), "the `blue` house".to_owned()],
            source: None,
            embedding: None,
            valid_at: None,
            replaces: None,
        })
        .await
        .expect("a fact is saved");
}

/// A store whose encrypted file has been written, and an empty changes file.
async fn started(folder: &Folder, vault: &SharedVaultCipher) -> SurrealStore {
    let store = encrypted(&folder.store(), vault).await;
    fact(&store, "The key is under the pot.").await;
    let changes = changes_file(&folder.store());
    assert_eq!(std::fs::metadata(changes).unwrap().len(), 0);
    store
}

fn snapshot(folder: &Folder) -> Vec<u8> {
    std::fs::read(folder.store().join(ENCRYPTED_SNAPSHOT_NAME)).unwrap()
}

#[tokio::test]
async fn a_change_is_added_and_the_encrypted_file_is_left_as_it_is() {
    let folder = Folder::new("changes-added");
    let (mask, vault) = vault();
    let store = started(&folder, &vault).await;
    let before = snapshot(&folder);
    let changes = changes_file(&folder.store());
    let mut size = 0;
    for n in 0..5 {
        let writings = mask.encrypted.load(Ordering::SeqCst);
        fact(&store, &format!("Detail {n}")).await;
        assert_eq!(mask.encrypted.load(Ordering::SeqCst), writings + 1);
        let grown = std::fs::metadata(&changes).unwrap().len();
        assert!(grown > size, "{grown}");
        assert!(grown - size < 4_000, "one detail took {}", grown - size);
        size = grown;
        let after = killed_now(&folder, &vault, &format!("killed-{n}")).await;
        assert_eq!(all_of(&after.db).await, all_of(&store.db).await);
    }
    assert_eq!(snapshot(&folder), before);

    // The next one goes on in the same files, and finds what was said.
    drop(store);
    let store = encrypted(&folder.store(), &vault).await;
    fact(&store, "Another detail").await;
    assert_eq!(snapshot(&folder), before);
    assert_eq!(changes_file(&folder.store()), changes);
    let after = killed_now(&folder, &vault, "killed-last").await;
    assert_eq!(all_of(&after.db).await, all_of(&store.db).await);
    let words = after
        .query(
            "SELECT VALUE content FROM fact WHERE content @@ 'another';",
            surrealdb::types::Object::default(),
        )
        .await
        .unwrap()
        .take::<Vec<String>>(0)
        .unwrap();
    assert_eq!(words, ["Another detail"]);
}

#[tokio::test]
async fn every_kind_of_change_comes_back_as_it_was() {
    every_kind_of_change(false).await;
}

/// Each change is then to rows that are in the encrypted file.
#[tokio::test]
async fn every_kind_of_change_to_what_was_written_whole_comes_back_as_it_was() {
    every_kind_of_change(true).await;
}

async fn every_kind_of_change(whole_between: bool) {
    let folder = Folder::new("changes-kinds");
    let (_, vault) = vault();
    let store = started(&folder, &vault).await;
    let mut before = snapshot(&folder);
    let steps = [
        // Every kind of value, and names that need quoting.
        "CREATE artifact:values SET a = 1, b = 1.5, c = 1f, d = 12.30dec, e = NONE, f = NULL,
            g = true, h = d'2026-12-31T10:20:30.123456789Z', i = 1w2d3h,
            j = u'018f0000-0000-7000-8000-000000000000', k = <bytes>'raw', l = [1, [2.5, 'x']],
            m = { inner: { deep: fact:x } }, n = 'It\\'s \"quoted\"\n; DELETE fact; \\\\ -- \u{1F511}',
            o = 9223372036854775807, p = -0.1, q = 1e300, r = 0.1 + 0.2, searchable = 'values';",
        "CREATE artifact:⟨a name: with `marks`⟩ SET searchable = 'named';
         CREATE artifact:[1, 'two', d'2026-01-01T00:00:00Z'] SET searchable = 'listed';
         CREATE artifact:{ of: 'parts' } SET searchable = 'parts'; CREATE artifact:7 SET x = 1;",
        "UPDATE artifact:values SET a = 2, g = NONE; UPDATE artifact:7 UNSET x;",
        "DELETE artifact:7;",
        // Made, changed and removed before it was ever saved.
        "CREATE artifact:brief SET x = 1; UPDATE artifact:brief SET x = 2; DELETE artifact:brief;",
        // Links: made, changed, removed, and made anew with other ends.
        "CREATE fact:one SET content = 'one'; CREATE fact:two SET content = 'two';
         CREATE fact:three SET content = 'three';
         RELATE fact:one->supersedes:first->fact:two SET why = 'newer';
         RELATE fact:two->supersedes:second->fact:three;
         RELATE fact:one->mentions->entity:somebody;",
        "UPDATE supersedes:first SET why = 'better';",
        "DELETE supersedes:second; RELATE fact:three->supersedes:second->fact:one;",
        // A row that goes takes its links along, and one that comes back has none.
        "DELETE fact:two;",
        "CREATE fact:two SET content = 'two again';",
        "DELETE fact:three; CREATE fact:three SET content = 'three again';
         RELATE fact:three->supersedes:third->fact:one;",
        // Two rows trade a value that only one row may have.
        "CREATE company_record:a SET record_key = 'a', kind = 'k', sort = 1;
         CREATE company_record:b SET record_key = 'b', kind = 'k', sort = 2;",
        "BEGIN; UPDATE company_record:a SET record_key = 'for a moment';
         UPDATE company_record:b SET record_key = 'a'; UPDATE company_record:a SET record_key = 'b';
         COMMIT;",
    ];
    for (n, step) in steps.iter().enumerate() {
        if whole_between {
            store.flush_encrypted().await.unwrap();
            before = snapshot(&folder);
        }
        change(&store, step).await;
        assert_eq!(snapshot(&folder), before, "it was added: {step}");
        let after = killed_now(&folder, &vault, &format!("killed-{n}")).await;
        assert_eq!(all_of(&after.db).await, all_of(&store.db).await, "{step}");
        // The links lead both ways again, not only as rows.
        for (db, name) in [(&store, "open"), (&after, "opened")] {
            let linked: Vec<i64> = db
                .query(
                    "RETURN [array::len(array::flatten((SELECT VALUE ->supersedes->fact FROM fact))),
                             array::len(array::flatten((SELECT VALUE <-supersedes<-fact FROM fact))),
                             array::len((SELECT * FROM supersedes))];",
                    surrealdb::types::Object::default(),
                )
                .await
                .unwrap()
                .take(0)
                .unwrap();
            assert!(
                linked.iter().all(|n| *n == linked[2]),
                "{name} {step}: {linked:?}"
            );
        }
    }
}

#[tokio::test]
async fn a_change_that_was_cut_short_is_passed_over_and_the_ones_before_it_stay() {
    let folder = Folder::new("changes-cut-short");
    let (_, vault) = vault();
    let store = started(&folder, &vault).await;
    fact(&store, "First").await;
    let one = std::fs::metadata(changes_file(&folder.store()))
        .unwrap()
        .len();
    let first = all_of(&store.db).await;
    fact(&store, "Second").await;
    let two = std::fs::metadata(changes_file(&folder.store()))
        .unwrap()
        .len();
    drop(store);

    let of = |bytes: u64| usize::try_from(bytes).unwrap();
    let places: Range<usize> = of(one)..of(two);
    let some = [0, 1, 7, 8, 15, 16, 17, 60];
    let last = [1, 2, 40].map(|back| places.len() - back);
    for (n, written) in some.into_iter().chain(last).enumerate() {
        // Stopped after so many bytes of it. A disk may also have kept the length
        // of the file and not what was in it.
        for zeroes in [false, true] {
            let after = copied(&folder, &format!("cut-{n}-{zeroes}"));
            let file = changes_file(&after);
            let mut bytes = std::fs::read(&file).unwrap();
            if zeroes {
                bytes[places.start + written..].fill(0);
            } else {
                bytes.truncate(places.start + written);
            }
            std::fs::write(&file, bytes).unwrap();
            let opened = encrypted(&after, &vault).await;
            assert_eq!(all_of(&opened.db).await, first, "{written} {zeroes}");
            // It goes on from there, and what it saves is not behind the ruins.
            fact(&opened, "Third").await;
            let expected = all_of(&opened.db).await;
            drop(opened);
            let again = encrypted(&after, &vault).await;
            assert_eq!(all_of(&again.db).await, expected, "{written} {zeroes}");
        }
    }
}

#[tokio::test]
async fn a_change_that_was_altered_moved_or_taken_away_is_an_error_and_nothing_is_deleted() {
    let folder = Folder::new("changes-altered");
    let (_, vault) = vault();
    let store = started(&folder, &vault).await;
    let mut ends = vec![0];
    for content in ["First", "Second", "Third"] {
        fact(&store, content).await;
        let size = std::fs::metadata(changes_file(&folder.store()))
            .unwrap()
            .len();
        ends.push(usize::try_from(size).unwrap());
    }
    drop(store);
    let whole = std::fs::read(changes_file(&folder.store())).unwrap();
    let part = |n: usize| &whole[ends[n]..ends[n + 1]];

    let flipped = |at: usize| {
        let mut bytes = whole.clone();
        bytes[at] ^= 1;
        bytes
    };
    let altered = [
        ("the length of the first", flipped(3)),
        ("the first", flipped(ends[1] - 1)),
        ("the second", flipped(ends[1] + 40)),
        ("the order", [part(1), part(0), part(2)].concat()),
        ("the first is left out", [part(1), part(2)].concat()),
        (
            "the second is left out",
            [part(0), part(2), part(2)].concat(),
        ),
        (
            "the first is there twice",
            [part(0), part(0), part(1)].concat(),
        ),
    ];
    for (n, (what, bytes)) in altered.into_iter().enumerate() {
        let after = copied(&folder, &format!("altered-{n}"));
        std::fs::write(changes_file(&after), &bytes).unwrap();
        let error = SurrealStore::open_encrypted(&after, &vault)
            .await
            .expect_err(what);
        assert!(error.to_string().contains("damaged"), "{what}: {error}");
        assert_eq!(std::fs::read(changes_file(&after)).unwrap(), bytes);
    }

    let after = copied(&folder, "gone");
    std::fs::remove_file(changes_file(&after)).unwrap();
    let error = SurrealStore::open_encrypted(&after, &vault)
        .await
        .expect_err("changes are missing");
    assert!(error.to_string().contains("missing"), "{error}");
    assert_eq!(names_in(&after), [ENCRYPTED_SNAPSHOT_NAME]);

    // Without the encrypted file they belong to, Sovra does not start empty.
    let after = copied(&folder, "only-changes");
    std::fs::remove_file(after.join(ENCRYPTED_SNAPSHOT_NAME)).unwrap();
    let error = SurrealStore::open_encrypted(&after, &vault)
        .await
        .expect_err("the encrypted file is missing");
    assert!(error.to_string().contains("missing"), "{error}");
    assert_eq!(std::fs::read(changes_file_beside(&after)).unwrap(), whole);

    // Nor when some program left a file of its own there, which is no database.
    std::fs::write(after.join(".DS_Store"), "x").unwrap();
    let error = SurrealStore::open_encrypted(&after, &vault)
        .await
        .expect_err("the encrypted file is missing all the same");
    assert!(error.to_string().contains("missing"), "{error}");
    assert_eq!(std::fs::read(changes_file_beside(&after)).unwrap(), whole);

    // The changes of another encrypted file do not pass for the ones of this.
    let other = Folder::new("changes-other");
    let store = started(&other, &vault).await;
    fact(&store, "Somebody else's").await;
    fact(&store, "And another").await;
    drop(store);
    let after = copied(&folder, "exchanged");
    std::fs::copy(changes_file(&other.store()), changes_file(&after)).unwrap();
    let error = SurrealStore::open_encrypted(&after, &vault)
        .await
        .expect_err("they belong to another file");
    assert!(error.to_string().contains("damaged"), "{error}");
}

/// After a power cut a file may have its new size and only some of what was written.
#[tokio::test]
async fn a_change_whose_length_is_only_partly_on_the_disk_is_passed_over() {
    let folder = Folder::new("changes-torn-header");
    let (_, vault) = vault();
    let store = started(&folder, &vault).await;
    fact(&store, "First").await;
    let start = std::fs::read(changes_file(&folder.store())).unwrap().len();
    let first = all_of(&store.db).await;
    fact(&store, "Second").await;
    drop(store);
    let whole = std::fs::read(changes_file(&folder.store())).unwrap();
    // What comes after some of the length, or the part of the disk the length is on
    // and not what follows it.
    let mut lost: Vec<Range<usize>> = (1..16).map(|n| start + n..whole.len()).collect();
    lost.extend([start..start + 16, start..start + 200]);
    for (n, lost) in lost.into_iter().enumerate() {
        let after = copied(&folder, &format!("torn-{n}"));
        let mut bytes = whole.clone();
        bytes[lost].fill(0);
        std::fs::write(changes_file(&after), bytes).unwrap();
        let opened = encrypted(&after, &vault).await;
        assert_eq!(all_of(&opened.db).await, first, "{n}");
        fact(&opened, "Third").await;
        let expected = all_of(&opened.db).await;
        drop(opened);
        let opened = encrypted(&after, &vault).await;
        assert_eq!(all_of(&opened.db).await, expected, "{n}");
    }
}

/// A new version of Sovra may rewrite rows as it opens, and no definition.
#[tokio::test]
async fn what_opening_changed_is_saved_with_the_next_change() {
    let folder = Folder::new("changes-while-opening");
    let (_, vault) = vault();
    let store = started(&folder, &vault).await;
    change(
        &store,
        r#"CREATE artifact:letter SET artifact_json = '{"title":"Letter","content":"Dear Sam"}';
           UPDATE meta:schema SET version = 13;"#,
    )
    .await;
    drop(store);
    let store = encrypted(&folder.store(), &vault).await;
    change(&store, "UPDATE meta:schema SET semantic = 'other';").await;
    let after = killed_now(&folder, &vault, "killed").await;
    assert_eq!(all_of(&after.db).await, all_of(&store.db).await);
}

/// A call that was going on when Sovra locked may end after it was unlocked again.
#[tokio::test]
async fn a_store_that_was_closed_writes_nothing_over_what_the_next_one_saved() {
    let folder = Folder::new("changes-closed");
    let (_, vault) = vault();
    let old = started(&folder, &vault).await;
    fact(&old, "Before locking").await;
    old.close_encrypted().await.unwrap();
    let new = encrypted(&folder.store(), &vault).await;
    assert_eq!(all_of(&new.db).await, all_of(&old.db).await);
    fact(&new, "After unlocking").await;
    old.maybe_flush_encrypted()
        .await
        .expect_err("it is not said to be saved");
    let after = killed_now(&folder, &vault, "killed").await;
    assert_eq!(all_of(&after.db).await, all_of(&new.db).await);
}

/// The very first writing makes the changes file and then the encrypted one.
#[tokio::test]
async fn a_stop_in_the_very_first_writing_leaves_a_folder_that_opens_empty() {
    let folder = Folder::new("changes-first");
    let (_, vault) = vault();
    std::fs::create_dir_all(folder.store()).unwrap();
    std::fs::write(
        folder.store().join("memory.changes-0123456789abcdef.sve1"),
        "",
    )
    .unwrap();
    let store = encrypted(&folder.store(), &vault).await;
    assert_eq!(names_in(&folder.store()), [""; 0]);
    fact(&store, "The first").await;
    let after = killed_now(&folder, &vault, "killed").await;
    assert_eq!(all_of(&after.db).await, all_of(&store.db).await);
}

/// Makes the next change find the changes file full.
async fn fill(store: &SurrealStore) {
    let enc = store.encrypted.as_ref().unwrap();
    enc.file.lock().await.as_mut().unwrap().full_at = 1;
}

#[tokio::test]
async fn everything_is_written_whole_again_once_the_changes_have_grown() {
    let folder = Folder::new("changes-full");
    let (_, vault) = vault();
    let store = started(&folder, &vault).await;
    fact(&store, "First").await;
    let (before, changes) = (snapshot(&folder), changes_file(&folder.store()));

    // It cannot be written whole now. The change is saved all the same, and the
    // next ones do not try again each time.
    let in_the_way = folder.store().join(".memory.sve1.tmp");
    std::fs::create_dir_all(in_the_way.join("x")).unwrap();
    fill(&store).await;
    fact(&store, "Second").await;
    let full_at = store
        .encrypted
        .as_ref()
        .unwrap()
        .file
        .lock()
        .await
        .as_ref()
        .unwrap()
        .full_at;
    assert_eq!(full_at, 2);
    std::fs::remove_dir_all(&in_the_way).unwrap();
    assert_eq!(snapshot(&folder), before);
    assert_eq!(changes_file(&folder.store()), changes);
    let after = killed_now(&folder, &vault, "killed-between").await;
    assert_eq!(all_of(&after.db).await, all_of(&store.db).await);

    fact(&store, "Third").await;
    assert_ne!(snapshot(&folder), before);
    let now = changes_file(&folder.store());
    assert_ne!(now, changes, "the old changes are gone");
    assert_eq!(std::fs::metadata(&now).unwrap().len(), 0);
    fact(&store, "Fourth").await;
    assert_ne!(std::fs::metadata(&now).unwrap().len(), 0);
    let after = killed_now(&folder, &vault, "killed-after").await;
    assert_eq!(all_of(&after.db).await, all_of(&store.db).await);
}

/// Stopped at any place while everything is written whole again.
#[tokio::test]
async fn a_stop_while_everything_is_written_whole_leaves_one_state_or_the_other() {
    let folder = Folder::new("changes-stopped");
    let (_, vault) = vault();
    let store = started(&folder, &vault).await;
    fact(&store, "First").await;
    let expected = all_of(&store.db).await;
    let before = copied(&folder, "before");
    let old = changes_file(&before);
    store.flush_encrypted().await.unwrap();
    let new = changes_file(&folder.store());
    assert_ne!(old.file_name(), new.file_name());

    // The new changes file is there, and the new encrypted file is half written.
    std::fs::copy(&new, before.join(new.file_name().unwrap())).unwrap();
    let whole = snapshot(&folder);
    std::fs::write(before.join(".memory.sve1.tmp"), &whole[..whole.len() / 2]).unwrap();
    let opened = encrypted(&before, &vault).await;
    assert_eq!(all_of(&opened.db).await, expected);
    assert!(!before.join(new.file_name().unwrap()).exists());
    assert!(old.exists());

    // The new encrypted file is in its place, and the old changes are still there.
    let after = copied(&folder, "after");
    std::fs::copy(&old, after.join(old.file_name().unwrap())).unwrap();
    let opened = encrypted(&after, &vault).await;
    assert_eq!(all_of(&opened.db).await, expected);
    assert_eq!(changes_file(&after).file_name(), new.file_name());
}

#[tokio::test]
async fn a_new_definition_is_on_the_disk_by_the_time_it_is_used() {
    let folder = Folder::new("changes-definitions");
    let (_, vault) = vault();
    let store = started(&folder, &vault).await;
    let before = snapshot(&folder);
    let helper = MemorySearchHelper::BuiltIn {
        model: "built-in-search".to_owned(),
    };
    store
        .configure_memory_semantics(Some(helper))
        .await
        .expect("a search helper is chosen");
    assert_ne!(snapshot(&folder), before, "it was written whole");
    let after = killed_now(&folder, &vault, "killed").await;
    assert_eq!(all_of(&after.db).await, all_of(&store.db).await);

    // Its new table notes its changes like any other, from its first row on.
    let before = snapshot(&folder);
    change(
        &store,
        "CREATE memory_vectors_1:one SET fact = fact:one, vector = [0.5];",
    )
    .await;
    assert_eq!(snapshot(&folder), before, "it was added");
    let after = killed_now(&folder, &vault, "killed-later").await;
    assert_eq!(all_of(&after.db).await, all_of(&store.db).await);

    // A table nobody defined notes nothing at first. So everything is written
    // whole until it does.
    for n in 0..3 {
        change(&store, &format!("CREATE a_new_table SET n = {n};")).await;
        let after = killed_now(&folder, &vault, &format!("killed-new-{n}")).await;
        assert_eq!(all_of(&after.db).await, all_of(&store.db).await);
    }
    let before = snapshot(&folder);
    change(&store, "UPDATE a_new_table SET n += 1;").await;
    assert_eq!(snapshot(&folder), before, "it was added");
    let after = killed_now(&folder, &vault, "killed-new").await;
    assert_eq!(all_of(&after.db).await, all_of(&store.db).await);
}

#[tokio::test]
async fn closing_or_locking_leaves_no_old_wording_on_the_disk() {
    let folder = Folder::new("changes-closed");
    let (mask, vault) = vault();
    let store = started(&folder, &vault).await;
    change(
        &store,
        "CREATE artifact:letter SET searchable = 'first wording';",
    )
    .await;
    change(
        &store,
        "UPDATE artifact:letter SET searchable = 'second wording';",
    )
    .await;
    store.flush_encrypted().await.unwrap();
    let expected = all_of(&store.db).await;
    let changes = changes_file(&folder.store());
    assert_eq!(std::fs::metadata(&changes).unwrap().len(), 0);
    let read: String = snapshot(&folder)
        .iter()
        .map(|byte| char::from(byte ^ 0xA5))
        .collect();
    assert!(read.contains("second wording"));
    assert!(!read.contains("first wording"));

    // With nothing changed since, there is nothing to write.
    let writings = mask.encrypted.load(Ordering::SeqCst);
    store.flush_encrypted().await.unwrap();
    assert_eq!(mask.encrypted.load(Ordering::SeqCst), writings);
    drop(store);
    let store = encrypted(&folder.store(), &vault).await;
    assert_eq!(all_of(&store.db).await, expected);
    store.flush_encrypted().await.unwrap();
    assert_eq!(mask.encrypted.load(Ordering::SeqCst), writings);
}

#[tokio::test]
async fn a_file_from_before_there_were_changes_files_opens_and_is_brought_up_to_date() {
    let folder = Folder::new("changes-older");
    let (_, vault) = vault();
    let store = started(&folder, &vault).await;
    let expected = all_of(&store.db).await;
    let exported = export_surrealql(&store.db).await.unwrap();
    drop(store);
    std::fs::remove_file(changes_file(&folder.store())).unwrap();
    let older = vault
        .encrypt_for("memory/snapshot", b"memory.sve1", &exported)
        .unwrap();
    std::fs::write(folder.store().join(ENCRYPTED_SNAPSHOT_NAME), &older).unwrap();

    let store = encrypted(&folder.store(), &vault).await;
    assert_eq!(all_of(&store.db).await, expected);
    assert_eq!(snapshot(&folder), older, "opening it changes nothing");
    fact(&store, "Newer").await;
    // The older Sovra cannot open it now, so it cannot miss what is beside it.
    vault
        .decrypt_strict("memory/snapshot", b"memory.sve1", &snapshot(&folder))
        .expect_err("it is sealed as another kind of file");
    fact(&store, "Newest").await;
    let after = killed_now(&folder, &vault, "killed").await;
    assert_eq!(all_of(&after.db).await, all_of(&store.db).await);
}

#[tokio::test]
async fn turning_encryption_off_brings_the_changes_along_and_leaves_no_notes() {
    let folder = Folder::new("changes-off");
    let (_, vault) = vault();
    let directory = folder.store();
    let store = started(&folder, &vault).await;
    fact(&store, "Only among the changes").await;
    drop(store);

    let plain = SurrealStore::migrate_encrypted_to_plaintext(&directory, &vault)
        .await
        .expect("encryption is turned off");
    let clean = async |store: &SurrealStore| {
        let text = export_surrealql(&store.db).await.unwrap();
        let text = String::from_utf8(text.to_vec()).unwrap();
        assert!(text.contains("Only among the changes"));
        assert!(!text.contains(MARKS), "{text}");
    };
    clean(&plain).await;
    fact(&plain, "Afterwards").await;
    clean(&plain).await;
    drop(plain);
    let sealed = |name: &String| Path::new(name).extension().is_some_and(|end| end == "sve1");
    assert!(!names_in(&directory).iter().any(sealed));
    clean(&open(&directory).await).await;
}

#[tokio::test]
async fn a_lock_in_the_middle_writes_nothing_readable_and_loses_nothing() {
    let folder = Folder::new("changes-locked");
    let (mask, vault) = vault();
    let store = started(&folder, &vault).await;
    let changes = changes_file(&folder.store());
    vault.lock();
    let refused = store.maybe_flush_encrypted().await;
    assert!(matches!(refused, Err(MemoryError::Unavailable(_))));
    assert_eq!(std::fs::metadata(&changes).unwrap().len(), 0);
    vault.unlock(Arc::clone(&mask) as _);
    fact(&store, "After it").await;
    let after = killed_now(&folder, &vault, "killed").await;
    assert_eq!(all_of(&after.db).await, all_of(&store.db).await);
}

/// The definitions of an encrypted store and of what its files say are the same,
/// so opening it does not make everything be written whole.
#[tokio::test]
async fn opening_leaves_the_definitions_as_they_are() {
    let folder = Folder::new("changes-definitions-kept");
    let (_, vault) = vault();
    let store = started(&folder, &vault).await;
    let exported = export_surrealql(&store.db).await.unwrap();
    let other = surrealdb::engine::any::connect("mem://").await.unwrap();
    other.use_ns("sovra").use_db("memory").await.unwrap();
    import_surrealql(&other, exported).await.unwrap();
    assert_eq!(
        definitions(&other).await.unwrap(),
        definitions(&store.db).await.unwrap()
    );
}
