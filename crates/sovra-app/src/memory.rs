//! How the one database is opened, in each of the ways it can be.
//!
//! One opening serves both memory and workflow runs: a folder has one owner at
//! a time. So every way to open it hands the store over twice, as the memory
//! that is returned and as the store of the runs. With local encryption it is
//! opened again after each unlocking, and as encryption is turned on or off.
//!
//! `tests/workflow_runs/locked.rs` starts Sovra with this very wiring.

use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};

use sovra_core::{MemoryStore, SharedVaultCipher};
use sovra_runtime::{
    MemoryFactory, MemoryStoreFuture, VaultFlushOp, VaultMemoryOp, WorkflowStoreGiver,
    WorkflowStoreTaker,
};
use sovra_store_surreal::{StoreConfig, SurrealStore};

/// Every way the runtime opens or closes the database.
pub(crate) struct Memory {
    /// Opens it unencrypted, once, when Sovra starts without encryption.
    pub(crate) open_plain: MemoryFactory,
    pub(crate) open_encrypted: VaultMemoryOp,
    pub(crate) to_encrypted: VaultMemoryOp,
    /// Opens it unencrypted again after encrypting it failed.
    pub(crate) reopen_plaintext: VaultMemoryOp,
    pub(crate) to_plaintext: VaultMemoryOp,
    /// Writes the encrypted database down and lets go of it.
    pub(crate) flush_encrypted: VaultFlushOp,
    /// Where workflow runs are kept, as often as the database is opened.
    pub(crate) runs: WorkflowStoreTaker,
}

#[derive(Clone)]
struct Opened {
    /// The encrypted store that is open, for as long as it is.
    encrypted: Arc<Mutex<Option<SurrealStore>>>,
    runs: WorkflowStoreGiver,
}

impl Opened {
    fn keep(&self, store: Option<SurrealStore>) {
        *self
            .encrypted
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = store;
    }

    fn take(&self) -> Option<SurrealStore> {
        self.encrypted
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
    }

    fn hand_over(&self, store: SurrealStore) -> Arc<dyn MemoryStore> {
        self.runs.give(Arc::new(store.clone()));
        Arc::new(store)
    }
}

/// The folder of the database, what encrypts it, and what is open.
type Place = (PathBuf, SharedVaultCipher, Opened);

/// A way to open it that can be gone more than once.
fn opening(place: &Place, open: fn(Place) -> MemoryStoreFuture) -> VaultMemoryOp {
    let place = place.clone();
    Arc::new(move || open(place.clone()))
}

/// `dir` is the folder the database is in, whichever form it has.
pub(crate) fn in_folder(dir: PathBuf, vault: &SharedVaultCipher) -> Memory {
    let (giver, runs) = sovra_runtime::workflow_store_handoff();
    let opened = Opened {
        encrypted: Arc::default(),
        runs: giver,
    };
    let place = (dir, vault.clone(), opened);
    Memory {
        open_plain: {
            let (dir, _, opened) = place.clone();
            Box::new(move || {
                Box::pin(async move {
                    match SurrealStore::open(StoreConfig::on_disk(dir)).await {
                        Ok(store) => Ok(opened.hand_over(store)),
                        Err(error) => {
                            // Whoever waits to run workflows waits no longer.
                            opened.runs.there_is_none();
                            Err(error)
                        }
                    }
                })
            })
        },
        open_encrypted: opening(&place, |(dir, vault, opened)| {
            Box::pin(async move {
                let store = SurrealStore::open_encrypted(&dir, &vault).await?;
                opened.keep(Some(store.clone()));
                Ok(opened.hand_over(store))
            })
        }),
        to_encrypted: opening(&place, |(dir, vault, opened)| {
            Box::pin(async move {
                let store = SurrealStore::migrate_plaintext_to_encrypted(&dir, &vault).await?;
                opened.keep(Some(store.clone()));
                Ok(opened.hand_over(store))
            })
        }),
        reopen_plaintext: opening(&place, |(dir, vault, opened)| {
            Box::pin(async move {
                opened.keep(None);
                let store = SurrealStore::reopen_plaintext(&dir, &vault).await?;
                Ok(opened.hand_over(store))
            })
        }),
        to_plaintext: opening(&place, |(dir, vault, opened)| {
            Box::pin(async move {
                let store = SurrealStore::migrate_encrypted_to_plaintext(&dir, &vault).await?;
                opened.keep(None);
                Ok(opened.hand_over(store))
            })
        }),
        flush_encrypted: {
            let opened = place.2;
            Arc::new(move |_store| {
                let opened = opened.clone();
                Box::pin(async move {
                    // Taken out, so that the database in memory goes away
                    // once it is written down.
                    match opened.take() {
                        Some(store) => store.close_encrypted().await,
                        None => Ok(()),
                    }
                })
            })
        },
        runs,
    }
}
