import sys; sys.path.insert(0,'/home/shaun/.cache/wf-main')
from lib import sub
sub('crates/sovra-store-surreal/src/encrypted.rs',[
('''//! bytes ever touch disk. Mutations flush an atomic `SVE1`-encrypted `SurrealQL`
//! snapshot to `<dir>/memory.sve1` and zeroize exported plaintext bytes in memory.
''','''//! bytes ever touch disk. Mutations flush an atomic `SVE1`-encrypted `SurrealQL`
//! snapshot to `<dir>/memory.sve1` and zeroize exported plaintext bytes in memory.
//!
//! **A change that returned is on the disk.** Every flush writes the whole
//! database, so changes that arrive while one is being written share the next
//! one instead of each writing it again ([`SurrealStore::flush_what_changed`]).
//!
//! **What is in memory only is never taken for saved.** A workflow run reads its
//! journal back to know what it has done. When a flush failed, the entry it was
//! for is still in the database in memory, and a crash would lose it. So those
//! reads flush first, or fail ([`SurrealStore::nothing_unkept`]).
'''),
('''use std::sync::atomic::AtomicI64;
''','''use std::sync::atomic::{AtomicI64, AtomicU64, Ordering};
'''),
('''    pub(crate) flush_lock: futures::lock::Mutex<()>,
}
''','''    pub(crate) flush_lock: futures::lock::Mutex<()>,
    /// How many changes have been made in the database in memory. A change is
    /// counted once it is there, so a flush that begins afterwards has it.
    made: AtomicU64,
    /// How many of them a finished flush is known to have had.
    kept: AtomicU64,
    /// Changes of workflow runs that have begun and are not known to be on the
    /// disk. One whose caller went away in the middle of it stays counted: the
    /// database may carry it out all the same, at any later moment.
    unkept: AtomicU64,
    /// Those among them that have ended, so that the next flush has them.
    unkept_ended: AtomicU64,
}
'''),
('''            flush_lock: futures::lock::Mutex::new(()),
        }
    }
''','''            flush_lock: futures::lock::Mutex::new(()),
            made: AtomicU64::new(0),
            kept: AtomicU64::new(0),
            unkept: AtomicU64::new(0),
            unkept_ended: AtomicU64::new(0),
        }
    }
'''),
('''        let _guard = enc.flush_lock.lock().await;
        enc.ensure_unlocked()?;
        let exported = export_surrealql(&self.db).await?;
        let ciphertext = enc
            .vault
            .encrypt_for(VAULT_DOMAIN, VAULT_AAD, &exported)
            .map_err(vault_error)?;
        drop(exported);
        write_encrypted_snapshot(&enc.dir, &ciphertext)
    }

    pub(crate) async fn maybe_flush_encrypted(&self) -> Result<(), MemoryError> {
        if self.encrypted.is_some() {
            self.flush_encrypted().await?;
        }
        Ok(())
    }
''','''        let _one_at_a_time = enc.flush_lock.lock().await;
        self.write_snapshot(enc).await
    }

    /// Writes the whole database down. The caller holds `flush_lock`.
    async fn write_snapshot(&self, enc: &EncryptedPersistence) -> Result<(), MemoryError> {
        enc.ensure_unlocked()?;
        // Read before the export: what is counted by now is in it.
        let made = enc.made.load(Ordering::SeqCst);
        let ended = enc.unkept_ended.swap(0, Ordering::SeqCst);
        let written = async {
            let exported = export_surrealql(&self.db).await?;
            let ciphertext = enc
                .vault
                .encrypt_for(VAULT_DOMAIN, VAULT_AAD, &exported)
                .map_err(vault_error)?;
            drop(exported);
            write_encrypted_snapshot(&enc.dir, &ciphertext)
        }
        .await;
        match written {
            Ok(()) => {
                enc.kept.store(made, Ordering::SeqCst);
                enc.unkept.fetch_sub(ended, Ordering::SeqCst);
                Ok(())
            }
            Err(error) => {
                enc.unkept_ended.fetch_add(ended, Ordering::SeqCst);
                Err(error)
            }
        }
    }

    /// Returns once the change its caller just made is on the disk. Changes that
    /// arrive while the database is being written wait for that to end, and one
    /// more writing has them all.
    pub(crate) async fn maybe_flush_encrypted(&self) -> Result<(), MemoryError> {
        let Some(enc) = &self.encrypted else {
            return Ok(());
        };
        let mine = enc.made.fetch_add(1, Ordering::SeqCst) + 1;
        let _one_at_a_time = enc.flush_lock.lock().await;
        if enc.kept.load(Ordering::SeqCst) >= mine {
            return Ok(());
        }
        self.write_snapshot(enc).await
    }

    /// Carries out a change of a workflow run, and returns once it is on the
    /// disk. `change` says whether it changed anything.
    ///
    /// An error says that it is not known to be kept, whichever half failed.
    pub(crate) async fn change_and_keep<T, E>(
        &self,
        change: impl Future<Output = Result<T, E>>,
        changed: impl FnOnce(&T) -> bool,
        failed: impl Fn(&MemoryError) -> E,
    ) -> Result<T, E> {
        let Some(enc) = &self.encrypted else {
            return change.await;
        };
        enc.ensure_unlocked().map_err(|error| failed(&error))?;
        enc.unkept.fetch_add(1, Ordering::SeqCst);
        let done = change.await;
        if done.as_ref().is_ok_and(|done| !changed(done)) {
            enc.unkept.fetch_sub(1, Ordering::SeqCst);
            return done;
        }
        enc.unkept_ended.fetch_add(1, Ordering::SeqCst);
        let done = done?;
        self.maybe_flush_encrypted()
            .await
            .map_err(|error| failed(&error))?;
        Ok(done)
    }

    /// Returns once nothing a caller just read about a workflow run is in memory
    /// alone. Called after the read: what it saw was made before that, so a
    /// flush that begins now has it.
    pub(crate) async fn nothing_unkept(&self) -> Result<(), MemoryError> {
        let Some(enc) = &self.encrypted else {
            return Ok(());
        };
        if enc.unkept.load(Ordering::SeqCst) == 0 {
            return Ok(());
        }
        let _one_at_a_time = enc.flush_lock.lock().await;
        // The flush that was waited for may have had it.
        if enc.unkept.load(Ordering::SeqCst) == 0 {
            return Ok(());
        }
        self.write_snapshot(enc).await
    }
'''),
])
