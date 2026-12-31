//! The workflow port with local encryption on.
//!
//! The database is in memory then, and what is on the disk is one encrypted
//! file and another one with what changed since. A run relies on more than
//! memory does: a step that cannot be repeated is carried out as soon as the
//! entry that announces it is written, so that entry has to be on the disk by
//! then. What a crash leaves is shown here by opening a copy of the files, taken
//! the moment a call returned.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use futures::future::join_all;
use sha2::{Digest as _, Sha256};
use sovra_core::vault::{SVE1_MAGIC, is_encrypted_blob};
use sovra_core::workflows::{
    Forget, Forgotten, JournalEntry, RunCursor, RunEvent, RunId, RunIndex, RunState, StartClaim,
    TriggerEventId, WorkflowError, WorkflowId, WorkflowStore, fold,
};
use sovra_core::{
    MemoryError, MemoryStore, NewFact, SharedVaultCipher, Timestamp, VaultCipher, VaultError,
};

use super::workflows_tests::{Folder, asked_first, begin, one_of_every_kind, open, write};
use super::{SurrealStore, changes::is_changes_file, encrypted::ENCRYPTED_SNAPSHOT_NAME};

/// Hides the words and notices what was changed or put elsewhere, which is all
/// these tests ask of a cipher, and counts how often something was encrypted.
#[derive(Default)]
pub(crate) struct Mask {
    pub(crate) encrypted: AtomicUsize,
}

fn masked(bytes: &[u8]) -> Vec<u8> {
    bytes.iter().map(|byte| byte ^ 0xA5).collect()
}

fn seal(domain: &str, aad: &[u8], plaintext: &[u8]) -> Vec<u8> {
    let mut hash = Sha256::new();
    for part in [domain.as_bytes(), aad, plaintext] {
        hash.update(part.len().to_le_bytes());
        hash.update(part);
    }
    hash.finalize().to_vec()
}

impl VaultCipher for Mask {
    fn encrypt(&self, domain: &str, aad: &[u8], plaintext: &[u8]) -> Result<Vec<u8>, VaultError> {
        self.encrypted.fetch_add(1, Ordering::SeqCst);
        let seal = seal(domain, aad, plaintext);
        Ok([SVE1_MAGIC.as_slice(), &seal, &masked(plaintext)].concat())
    }

    fn decrypt(&self, domain: &str, aad: &[u8], stored: &[u8]) -> Result<Vec<u8>, VaultError> {
        stored
            .strip_prefix(SVE1_MAGIC.as_slice())
            .and_then(|sealed| sealed.split_at_checked(32))
            .map(|(seal, words)| (seal, masked(words)))
            .filter(|(sealed, plaintext)| *sealed == seal(domain, aad, plaintext))
            .map(|(_, plaintext)| plaintext)
            .ok_or(VaultError::InvalidCiphertext)
    }
}

pub(crate) fn vault() -> (Arc<Mask>, SharedVaultCipher) {
    let mask = Arc::new(Mask::default());
    (Arc::clone(&mask), SharedVaultCipher::unlocked(mask))
}

pub(crate) async fn encrypted(directory: &Path, vault: &SharedVaultCipher) -> SurrealStore {
    SurrealStore::open_encrypted(directory, vault)
        .await
        .expect("the encrypted store opens")
}

/// What the next Sovra finds if this one is killed now.
pub(crate) async fn killed_now(
    folder: &Folder,
    vault: &SharedVaultCipher,
    label: &str,
) -> SurrealStore {
    let after = copied(folder, label);
    encrypted(&after, vault).await
}

/// A copy of the files that are there now.
pub(crate) fn copied(folder: &Folder, label: &str) -> PathBuf {
    let after = folder.store().with_file_name(label);
    std::fs::create_dir_all(&after).unwrap();
    for name in names_in(&folder.store()) {
        let file = folder.store().join(&name);
        if file.is_file() {
            std::fs::copy(file, after.join(name)).expect("a file is copied");
        }
    }
    after
}

pub(crate) fn names_in(directory: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(directory)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

pub(crate) fn changes_file_beside(directory: &Path) -> PathBuf {
    let name = names_in(directory)
        .into_iter()
        .find(|name| is_changes_file(std::ffi::OsStr::new(name)));
    directory.join(name.expect("there is a changes file"))
}

/// The changes file. There is one, and beside it only the encrypted file.
pub(crate) fn changes_file(directory: &Path) -> PathBuf {
    let names = names_in(directory);
    let [changes, snapshot] = names.as_slice() else {
        panic!("{names:?}");
    };
    assert_eq!(snapshot, ENCRYPTED_SNAPSHOT_NAME);
    assert!(is_changes_file(std::ffi::OsStr::new(changes)), "{changes}");
    directory.join(changes)
}

/// Writes one entry of every kind and hands `each` the journal after each.
async fn write_every_kind(
    store: &SurrealStore,
    run: &RunId,
    mut each: impl AsyncFnMut(&[JournalEntry]),
) -> Vec<JournalEntry> {
    let definition = asked_first("notify.show");
    let trigger = TriggerEventId::new("mail:msg-\u{1F4E7}-77");
    let mut state = RunState::default();
    let mut written = Vec::new();
    for (owner, event) in (1_u64..).zip(one_of_every_kind(run, &definition)) {
        let entry = state.entry(owner, Timestamp(1_000), event);
        let _refused = state.apply(&entry);
        let index = RunIndex::of(&state);
        if written.is_empty() {
            let claim = store
                .start_run(&definition.id, &trigger, run, entry.clone(), index)
                .await
                .unwrap();
            assert_eq!(claim, StartClaim::Started);
        } else {
            store.append(run, entry.clone(), index).await.unwrap();
        }
        written.push(entry);
        each(&written).await;
    }
    written
}

/// The journal reads back as it was written, to the byte.
async fn holds(store: &SurrealStore, run: &RunId, written: &[JournalEntry]) {
    let stored = store.load(run).await.expect("the run loads");
    assert_eq!(stored.entries.len(), written.len());
    for (back, entry) in stored.entries.iter().zip(written) {
        assert_eq!(
            serde_json::to_string(back).unwrap(),
            serde_json::to_string(entry).unwrap(),
            "entry {} came back changed",
            entry.seq
        );
        assert_eq!(back.hash(), entry.hash(), "entry {}", entry.seq);
    }
    // The chain and its head agree, or this is an error.
    stored.state().expect("the journal is sound");
}

#[tokio::test]
async fn every_entry_is_on_the_disk_by_the_time_its_write_returns() {
    let folder = Folder::new("encrypted-kept");
    let (_, vault) = vault();
    let store = encrypted(&folder.store(), &vault).await;
    let run = RunId::from("run-\u{e9}-1");
    let written = write_every_kind(&store, &run, async |so_far| {
        let label = format!("killed-{}", so_far.len());
        let after = killed_now(&folder, &vault, &label).await;
        holds(&after, &run, so_far).await;
    })
    .await;
    holds(&store, &run, &written).await;

    // A number a driver was given is never given again, after a crash either.
    let owner = store.next_owner().await.unwrap();
    let after = killed_now(&folder, &vault, "owner").await;
    assert!(after.next_owner().await.unwrap() > owner);

    // A run that was deleted stays deleted, and its event stays used.
    let definition = asked_first("notify.show");
    let trigger = TriggerEventId::by_hand("press-forgotten");
    let gone = RunId::from("forgotten");
    begin(&store, &definition, "forgotten", &trigger, 1, 1).await;
    assert_eq!(
        store
            .forget_run(&gone, Forget::EvenUnfinished)
            .await
            .unwrap(),
        Forgotten::Gone
    );
    let after = killed_now(&folder, &vault, "forgotten").await;
    assert!(matches!(
        after.load(&gone).await,
        Err(WorkflowError::NotFound(_))
    ));
}

#[tokio::test]
async fn turning_encryption_on_and_off_brings_every_entry_along_unchanged() {
    let folder = Folder::new("encrypted-there-and-back");
    let directory = folder.store();
    let (_, vault) = vault();
    let run = RunId::from("run-\u{e9}-1");
    let plain = open(&directory).await;
    let mut written = write_every_kind(&plain, &run, async |_| {}).await;
    drop(plain);

    let store = encrypted_from_plain(&directory, &vault).await;
    changes_file(&directory);
    let file = std::fs::read(directory.join(ENCRYPTED_SNAPSHOT_NAME)).unwrap();
    assert!(is_encrypted_blob(&file));
    holds(&store, &run, &written).await;

    // The run goes on in the encrypted store, and then in the plain one.
    let next = fold(&written).entry(90, Timestamp(9_000), RunEvent::Resumed);
    let mut state = fold(&written);
    let _refused = state.apply(&next);
    store
        .append(&run, next.clone(), RunIndex::of(&state))
        .await
        .unwrap();
    written.push(next);
    drop(store);

    let plain = SurrealStore::migrate_encrypted_to_plaintext(&directory, &vault)
        .await
        .expect("encryption is turned off");
    assert!(!directory.join(ENCRYPTED_SNAPSHOT_NAME).exists());
    holds(&plain, &run, &written).await;
    drop(plain);
    holds(&open(&directory).await, &run, &written).await;
}

/// Opens it, once the engine has let go of the plain files.
async fn once_let_go(
    mut open: impl AsyncFnMut() -> Result<SurrealStore, MemoryError>,
) -> SurrealStore {
    let give_up = Instant::now() + Duration::from_secs(60);
    loop {
        match open().await {
            Err(MemoryError::Unavailable(_)) if Instant::now() < give_up => {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            opened => return opened.expect("the store opens"),
        }
    }
}

async fn encrypted_from_plain(directory: &Path, vault: &SharedVaultCipher) -> SurrealStore {
    once_let_go(async || SurrealStore::open_encrypted(directory, vault).await).await
}

#[tokio::test]
async fn what_could_not_be_written_down_is_an_error_and_is_never_read_as_kept() {
    let folder = Folder::new("encrypted-full-disk");
    let (_, vault) = vault();
    let store = encrypted(&folder.store(), &vault).await;
    let definition = asked_first("notify.show");
    let run = RunId::from("run-1");
    let trigger = TriggerEventId::by_hand("press-1");
    begin(&store, &definition, "run-1", &trigger, 1, 1_000).await;

    // Nothing can be written: a folder stands where the file is prepared, and the
    // changes file cannot be added to.
    let in_the_way = folder.store().join(".memory.sve1.tmp");
    std::fs::create_dir_all(in_the_way.join("x")).unwrap();
    let changes = changes_file_beside(&folder.store());
    let kept_changes = std::fs::read(&changes).unwrap();
    std::fs::write(&changes, [kept_changes.as_slice(), b"x"].concat()).unwrap();
    let entry = {
        let state = store.load(&run).await.unwrap().state().unwrap();
        state.entry(2, Timestamp(2_000), RunEvent::Resumed)
    };
    let index = {
        let mut state = store.load(&run).await.unwrap().state().unwrap();
        state.apply(&entry).unwrap();
        RunIndex::of(&state)
    };
    store
        .append(&run, entry.clone(), index.clone())
        .await
        .expect_err("an entry that is in memory only is not written");
    // A crash now would lose that entry. So nobody is told of it, nor of a
    // run, a number or a start that hangs on a write that failed.
    store
        .load(&run)
        .await
        .expect_err("it is not known to be kept");
    store.load_from(&run, 1).await.expect_err("nor its end");
    store.next_owner().await.expect_err("nor a new number");
    let again = first_of(&definition, "run-2", &trigger);
    store
        .start_run(
            &definition.id,
            &trigger,
            &RunId::from("run-2"),
            again.0,
            again.1,
        )
        .await
        .expect_err("nor which run an event has started");
    std::fs::write(&changes, kept_changes).unwrap();
    let after = killed_now(&folder, &vault, "killed").await;
    assert_eq!(after.load(&run).await.unwrap().entries.len(), 1);

    // Once there is room again, reading it writes it down first.
    std::fs::remove_dir_all(&in_the_way).unwrap();
    assert_eq!(store.load(&run).await.unwrap().entries.len(), 2);
    let after = killed_now(&folder, &vault, "killed-later").await;
    assert_eq!(after.load(&run).await.unwrap().entries.len(), 2);
    // The same entry a second time is refused as any other writer's would be.
    store
        .append(&run, entry, index)
        .await
        .expect_err("its place is taken");
}

fn first_of(
    definition: &sovra_core::workflows::Definition,
    run: &str,
    trigger: &TriggerEventId,
) -> (JournalEntry, RunIndex) {
    let entry = super::workflows_tests::first_entry(definition, run, trigger, 1, 1_000);
    let index = RunIndex::of(&fold(std::slice::from_ref(&entry)));
    (entry, index)
}

#[tokio::test]
async fn a_refused_write_and_a_read_write_nothing_down() {
    let folder = Folder::new("encrypted-refused");
    let (mask, vault) = vault();
    let store = encrypted(&folder.store(), &vault).await;
    let definition = asked_first("notify.show");
    let run = RunId::from("run-1");
    let trigger = TriggerEventId::by_hand("press-1");
    let first = begin(&store, &definition, "run-1", &trigger, 1, 1_000).await;
    let before = mask.encrypted.load(Ordering::SeqCst);
    let index = RunIndex::of(&fold(std::slice::from_ref(&first)));
    store
        .append(&run, first, index)
        .await
        .expect_err("the place is taken");
    let again = first_of(&definition, "run-2", &trigger);
    let claim = store
        .start_run(
            &definition.id,
            &trigger,
            &RunId::from("run-2"),
            again.0,
            again.1,
        )
        .await
        .unwrap();
    assert!(matches!(claim, StartClaim::AlreadyUsed { .. }), "{claim:?}");
    store.load(&run).await.unwrap();
    store.list_runs(&definition.id, 7, None).await.unwrap();
    store.runs_in_progress().await.unwrap();
    assert_eq!(mask.encrypted.load(Ordering::SeqCst), before);
}

#[tokio::test]
async fn runs_that_write_side_by_side_share_the_writing_of_the_file() {
    const RUNS: usize = 40;
    let folder = Folder::new("encrypted-side-by-side");
    let (mask, vault) = vault();
    let store = encrypted(&folder.store(), &vault).await;
    let definition = asked_first("notify.show");
    let names: Vec<String> = (0..RUNS).map(|n| format!("run-{n}")).collect();
    for name in &names {
        begin(
            &store,
            &definition,
            name,
            &TriggerEventId::by_hand(name),
            1,
            1,
        )
        .await;
    }
    let before = mask.encrypted.load(Ordering::SeqCst);
    join_all(names.iter().map(async |name| {
        write(&store, &RunId::from(name.as_str()), 2, 2, RunEvent::Resumed)
            .await
            .expect("the entry is written");
    }))
    .await;
    let written = mask.encrypted.load(Ordering::SeqCst) - before;
    assert!(written < RUNS / 2, "the file was written {written} times");
    let after = killed_now(&folder, &vault, "killed").await;
    for name in &names {
        let stored = after.load(&RunId::from(name.as_str())).await.unwrap();
        assert_eq!(stored.entries.len(), 2, "{name}");
    }
}

#[tokio::test]
async fn what_a_stop_in_the_middle_of_turning_encryption_on_left_is_finished() {
    let folder = Folder::new("encrypted-half-way");
    let directory = folder.store();
    let (_, vault) = vault();
    let definition = asked_first("notify.show");
    let trigger = TriggerEventId::by_hand("press-1");
    let run = RunId::from("run-1");
    let plain = open(&directory).await;
    let first = begin(&plain, &definition, "run-1", &trigger, 1, 1_000).await;
    drop(plain);
    let kept = directory.with_file_name("plain-copy");
    // Stopped before the encrypted file was written: the plain files are all
    // there is.
    let store = encrypted_from_plain(&directory, &vault).await;
    holds(&store, &run, std::slice::from_ref(&first)).await;
    changes_file(&directory);
    write(&store, &run, 2, 2_000, RunEvent::Resumed)
        .await
        .unwrap();
    drop(store);

    // Stopped after it: the plain files beside it are older, and are only a
    // copy anybody could read.
    let older = open(&kept).await;
    begin(&older, &definition, "run-1", &trigger, 1, 1_000).await;
    drop(older);
    for name in names_in(&kept) {
        std::fs::rename(kept.join(&name), directory.join(&name)).unwrap();
    }
    assert!(names_in(&directory).len() > 1);
    let store = encrypted(&directory, &vault).await;
    assert_eq!(store.load(&run).await.unwrap().entries.len(), 2);
    changes_file(&directory);

    // A locked one touches nothing, and says that it is locked.
    let before = std::fs::read(directory.join(ENCRYPTED_SNAPSHOT_NAME)).unwrap();
    let opened = SurrealStore::open_encrypted(&directory, &SharedVaultCipher::locked()).await;
    assert!(matches!(opened, Err(MemoryError::Unavailable(_))));
    assert_eq!(
        std::fs::read(directory.join(ENCRYPTED_SNAPSHOT_NAME)).unwrap(),
        before
    );
}

#[tokio::test]
async fn it_opens_unencrypted_again_wherever_encrypting_it_stopped() {
    let folder = Folder::new("encrypted-undone");
    let directory = folder.store();
    let (_, vault) = vault();
    let definition = asked_first("notify.show");
    let trigger = TriggerEventId::by_hand("press-1");
    let run = RunId::from("run-1");
    let plain = open(&directory).await;
    let first = begin(&plain, &definition, "run-1", &trigger, 1, 1_000).await;
    drop(plain);

    // Before anything was written. An encrypted file that another key made
    // says nothing about what is saved now.
    let foreign = directory.join(ENCRYPTED_SNAPSHOT_NAME);
    std::fs::write(&foreign, b"made with a key that is gone").unwrap();
    let plain =
        once_let_go(async || SurrealStore::reopen_plaintext(&directory, &vault).await).await;
    holds(&plain, &run, std::slice::from_ref(&first)).await;
    assert!(
        foreign.exists(),
        "nothing is removed that could not be read"
    );
    drop(plain);

    // After it was written, with some of the plain files gone already.
    let store = once_let_go(async || {
        SurrealStore::migrate_plaintext_to_encrypted(&directory, &vault).await
    })
    .await;
    drop(store);
    std::fs::write(directory.join("a-plain-file"), b"what is left of them").unwrap();
    let plain = SurrealStore::reopen_plaintext(&directory, &vault)
        .await
        .expect("it opens unencrypted");
    holds(&plain, &run, std::slice::from_ref(&first)).await;
    assert!(!directory.join(ENCRYPTED_SNAPSHOT_NAME).exists());
    assert!(!directory.join("a-plain-file").exists());
}

#[tokio::test]
async fn once_it_is_locked_nothing_of_a_run_is_read_or_written() {
    let folder = Folder::new("encrypted-locked");
    let (_, vault) = vault();
    let store = encrypted(&folder.store(), &vault).await;
    let definition = asked_first("notify.show");
    let run = RunId::from("run-1");
    let trigger = TriggerEventId::by_hand("press-1");
    let first = begin(&store, &definition, "run-1", &trigger, 1, 1_000).await;
    let listed = store.list_runs(&definition.id, 1, None).await.unwrap();
    let cursor: RunCursor = listed[0].cursor();
    vault.lock();

    let of = |id: &WorkflowId| vec![id.clone()];
    let index = RunIndex::of(&fold(std::slice::from_ref(&first)));
    let locked = [
        store.next_owner().await.err(),
        store
            .start_run(
                &definition.id,
                &TriggerEventId::by_hand("press-2"),
                &RunId::from("run-2"),
                first.clone(),
                index.clone(),
            )
            .await
            .err(),
        store.append(&run, first, index).await.err(),
        store.load(&run).await.err(),
        store.load_from(&run, 1).await.err(),
        store.runs_in_progress().await.err(),
        store
            .runs_started_since(&definition.id, Timestamp(0))
            .await
            .err(),
        store.list_runs(&definition.id, 1, None).await.err(),
        store.latest_runs(&of(&definition.id)).await.err(),
        store.count_runs(&definition.id).await.err(),
        store.count_runs_after(&definition.id, &cursor).await.err(),
        store.workflows_with_runs().await.err(),
        store.ended_runs(&definition.id, 1).await.err(),
        store.forget_run(&run, Forget::EvenUnfinished).await.err(),
        store.open_waits().await.err(),
        store.due_timers(Timestamp(i64::MAX)).await.err(),
    ];
    for (which, error) in locked.into_iter().enumerate() {
        let error = error.unwrap_or_else(|| panic!("question {which} was answered"));
        assert!(error.to_string().contains("locked"), "{which}: {error}");
    }
}

/// Only copies: this crate is not optimised in a test build, and a cipher
/// written here would be what is measured.
struct Copies;

impl VaultCipher for Copies {
    fn encrypt(&self, _: &str, _: &[u8], plaintext: &[u8]) -> Result<Vec<u8>, VaultError> {
        Ok([SVE1_MAGIC.as_slice(), plaintext].concat())
    }

    fn decrypt(&self, _: &str, _: &[u8], ciphertext: &[u8]) -> Result<Vec<u8>, VaultError> {
        ciphertext
            .strip_prefix(SVE1_MAGIC.as_slice())
            .map(<[u8]>::to_vec)
            .ok_or(VaultError::InvalidCiphertext)
    }
}

/// What one entry of a run costs while encryption is on, by how much Sovra has
/// saved, what writing everything whole costs, and what opening it does. Run it by
/// name, with `TMPDIR` on a real disk. On many threads, as the app is: the database
/// goes on building its index of vectors beside what is measured.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "a measurement, to be run by name"]
async fn what_an_entry_costs_with_encryption_on() {
    let folder = Folder::new("encrypted-cost");
    let directory: PathBuf = folder.store();
    let vault = SharedVaultCipher::unlocked(Arc::new(Copies));
    let definition = asked_first("notify.show");
    // About 1 KB each.
    let text = "What somebody told Sovra once, in a sentence or two. ".repeat(18);
    let mut facts = 0;
    for goal in [0, 200, 2_000, 10_000] {
        // Filled as a plain store, which is far faster.
        let plain = open(&directory).await;
        while facts < goal {
            plain
                .save_fact(NewFact {
                    content: format!("{facts}: {text}"),
                    entities: vec![format!("Somebody {}", facts % 97)],
                    source: None,
                    embedding: Some(vector(facts)),
                    valid_at: None,
                    replaces: None,
                })
                .await
                .expect("a fact is saved");
            facts += 1;
        }
        let name = format!("run-{goal}");
        begin(
            &plain,
            &definition,
            &name,
            &TriggerEventId::by_hand(&name),
            1,
            1,
        )
        .await;
        let run = RunId::from(name.as_str());
        let plainly = time_of(&plain, &run, 10).await;
        drop(plain);

        let store = encrypted_from_plain(&directory, &vault).await;
        let kept = time_of(&store, &run, 30).await;
        let size = std::fs::metadata(directory.join(ENCRYPTED_SNAPSHOT_NAME))
            .unwrap()
            .len();
        println!(
            "{facts} facts, {} KB encrypted: an entry takes {plainly:?} plain and {kept:?} \
             encrypted",
            size / 1_000
        );
        // It stays that way over a long day.
        for owner in 50..1_050 {
            write(&store, &run, owner, 2, RunEvent::Resumed)
                .await
                .unwrap();
        }
        let later = time_of(&store, &run, 2_000).await;
        let from = Instant::now();
        store.flush_encrypted().await.unwrap();
        let whole = from.elapsed();
        drop(store);
        let from = Instant::now();
        let store = encrypted(&directory, &vault).await;
        let opened = from.elapsed();
        println!(
            "after 1,000 more entries {later:?}; everything whole {whole:?}; opened in {opened:?}"
        );
        drop(store);
        drop(
            SurrealStore::migrate_encrypted_to_plaintext(&directory, &vault)
                .await
                .unwrap(),
        );
    }
}

/// As long as the store takes them.
fn vector(n: usize) -> sovra_core::Embedding {
    let values = (0..768_u16)
        .map(|at| (f32::from(at) * 0.37 + f32::from(u16::try_from(n % 60_000).unwrap())).sin())
        .collect();
    sovra_core::Embedding {
        model: "measured".to_owned(),
        vector: values,
    }
}

/// The middle one of eleven writes.
async fn time_of(store: &SurrealStore, run: &RunId, first_owner: u64) -> Duration {
    let mut took = Vec::new();
    for owner in first_owner..first_owner + 11 {
        let state = store.load(run).await.unwrap().state().unwrap();
        let entry = state.entry(owner, Timestamp(2), RunEvent::Resumed);
        let mut after = state;
        after.apply(&entry).unwrap();
        let index = RunIndex::of(&after);
        let from = Instant::now();
        store.append(run, entry, index).await.unwrap();
        took.push(from.elapsed());
    }
    took.sort_unstable();
    took[took.len() / 2]
}
