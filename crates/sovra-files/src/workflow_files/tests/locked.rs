//! The records of the file actions with local encryption: what they say is
//! nowhere to be read, survives turning encryption on and off, and is out of
//! reach while Sovra is locked. A step whose record is out of reach changes
//! nothing.

use std::sync::Arc;
use std::time::{Duration, SystemTime};

use sovra_core::vault::{SVE1_MAGIC, is_encrypted_blob};
use sovra_core::workflow_files::WorkflowFiles as _;
use sovra_core::{SharedVaultCipher, VaultCipher, VaultError};

use super::*;

/// Hides the words, and binds them to what they were encrypted for.
struct Mask;

fn mark_of(domain: &str, aad: &[u8]) -> [u8; 32] {
    *blake3::hash(&[domain.as_bytes(), b"|", aad].concat()).as_bytes()
}

fn masked(bytes: &[u8]) -> Vec<u8> {
    bytes.iter().map(|byte| byte ^ 0xA5).collect()
}

impl VaultCipher for Mask {
    fn encrypt(&self, domain: &str, aad: &[u8], text: &[u8]) -> Result<Vec<u8>, VaultError> {
        Ok([SVE1_MAGIC.as_slice(), &mark_of(domain, aad), &masked(text)].concat())
    }

    fn decrypt(&self, domain: &str, aad: &[u8], kept: &[u8]) -> Result<Vec<u8>, VaultError> {
        kept.strip_prefix(SVE1_MAGIC.as_slice())
            .and_then(|kept| kept.strip_prefix(&mark_of(domain, aad)))
            .map(masked)
            .ok_or(VaultError::InvalidCiphertext)
    }
}

const RECORDS: &str = "sovra-records";

fn with(desk: &Desk, vault: &SharedVaultCipher) -> LocalWorkflowFiles {
    desk.restarted().with_vault(vault.clone())
}

fn unlocked() -> SharedVaultCipher {
    SharedVaultCipher::unlocked(Arc::new(Mask))
}

/// Every record as it lies on the disk.
fn on_the_disk(desk: &Desk) -> Vec<Vec<u8>> {
    let names = desk.names(RECORDS);
    names.iter().map(|name| desk.read(RECORDS, name)).collect()
}

fn can_be_read(records: &[Vec<u8>], word: &str) -> bool {
    records.iter().any(|record| {
        record
            .windows(word.len())
            .any(|part| part == word.as_bytes())
    })
}

#[test]
fn a_record_is_encrypted_from_the_start_and_answers_as_before() {
    let desk = Desk::new();
    let vault = unlocked();
    let files = with(&desk, &vault);
    let make = make_folder_call(&desk, 1, "Quokka", "Inbox");
    let made = happened(run(&files, &make));
    let records = on_the_disk(&desk);
    assert_eq!(records.len(), 1);
    assert!(records.iter().all(|record| is_encrypted_blob(record)));
    assert!(!can_be_read(&records, "Quokka"));

    // Asked again after a restart, it is the same call: nothing is made twice.
    let restarted = with(&desk, &vault);
    assert_eq!(happened(restarted.already_happened(&make)), made);
    assert_eq!(happened(run(&restarted, &make)), made);
    assert_eq!(desk.names("Inbox"), ["Quokka"]);

    // The record of one call put in the place of another's is not believed.
    let other = make_folder_call(&desk, 2, "Numbat", "Inbox");
    let [kept] = desk.names(RECORDS).try_into().unwrap();
    let record = desk.read(RECORDS, &kept);
    happened(run(&restarted, &other));
    let place = desk
        .names(RECORDS)
        .into_iter()
        .find(|name| *name != kept)
        .unwrap();
    desk.write(RECORDS, &place, &record);
    cannot_tell(restarted.already_happened(&other));
}

#[test]
fn turning_encryption_on_and_off_takes_every_record_along() {
    let desk = Desk::new();
    let vault = SharedVaultCipher::plaintext();
    let files = with(&desk, &vault);
    let make = make_folder_call(&desk, 1, "Quokka", "Inbox");
    let made = happened(run(&files, &make));
    let plain = on_the_disk(&desk);
    assert!(can_be_read(&plain, "Quokka"));
    // Made a while ago, and one that an earlier Sovra did not finish writing.
    let [name] = desk.names(RECORDS).try_into().unwrap();
    let long_ago = SystemTime::now() - Duration::from_hours(5 * 24);
    fs::File::options()
        .write(true)
        .open(desk.path(RECORDS).join(&name))
        .unwrap()
        .set_modified(long_ago)
        .unwrap();
    desk.write(RECORDS, "left-over.tmp", b"{\"Quokka\":");

    vault.unlock(Arc::new(Mask));
    files.migrate_vault(true).unwrap();
    assert_eq!(desk.names(RECORDS), [name.as_str()]);
    let records = on_the_disk(&desk);
    assert!(is_encrypted_blob(&records[0]) && !can_be_read(&records, "Quokka"));
    assert_eq!(happened(run(&files, &make)), made);
    // Its age decides when it is cleared away, so that stays what it was.
    let age = |name: &str| {
        let place = desk.path(RECORDS).join(name);
        place.metadata().unwrap().modified().unwrap()
    };
    let apart = age(&name).duration_since(long_ago).unwrap_or_default();
    assert!(apart < Duration::from_secs(2), "{apart:?}");
    // Done again after it was cut short, it changes nothing.
    files.migrate_vault(true).unwrap();
    assert_eq!(on_the_disk(&desk), records);

    files.migrate_vault(false).unwrap();
    assert_eq!(on_the_disk(&desk), plain);
    let restarted = desk.restarted();
    assert_eq!(happened(restarted.already_happened(&make)), made);
}

#[test]
fn while_sovra_is_locked_a_step_changes_nothing_and_no_record_is_lost() {
    let desk = Desk::new();
    let vault = unlocked();
    let make = make_folder_call(&desk, 1, "Quokka", "Inbox");
    happened(run(&with(&desk, &vault), &make));
    let before = on_the_disk(&desk);

    vault.lock();
    let files = with(&desk, &vault);
    let another = make_folder_call(&desk, 2, "Numbat", "Inbox");
    match run(&files, &another) {
        ActionOutcome::DidNotHappen { .. } | ActionOutcome::CannotTell { .. } => {}
        done @ ActionOutcome::Happened { .. } => {
            panic!("nothing can be written down, so nothing is done: {done:?}")
        }
    }
    assert_eq!(desk.names("Inbox"), ["Quokka"]);
    // What happened before cannot be read now, which is not "never happened".
    cannot_tell(files.already_happened(&make));
    assert_eq!(on_the_disk(&desk), before);

    vault.unlock(Arc::new(Mask));
    happened(files.already_happened(&make));
    happened(run(&files, &another));
}
