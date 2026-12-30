//! How the one database is opened, in each of the ways it can be.
//!
//! One opening serves both memory and workflow runs: a folder has one owner at
//! a time. The runs' store is handed over once the database is open.
//!
//! `tests/workflow_runs/locked.rs` starts Sovra with this very wiring.

use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};

use sovra_core::{MemoryStore, SharedVaultCipher};
use sovra_runtime::{
    MemoryFactory, MemoryStoreFuture, VaultFlushOp, VaultMemoryOp, WorkflowStoreTaker,
};
use sovra_store_surreal::{StoreConfig, SurrealStore};

/// Every way the runtime opens or closes the database.
pub(crate) struct Memory {
    /// Opens it unencrypted, once, when Sovra starts without encryption.
    pub(crate) open_plain: MemoryFactory,
    pub(crate) open_encrypted: VaultMemoryOp,
    pub(crate) to_encrypted: VaultMemoryOp,
    pub(crate) to_plaintext: VaultMemoryOp,
    /// Writes the encrypted database down and lets go of it.
    pub(crate) flush_encrypted: VaultFlushOp,
    /// Where workflow runs are kept, as often as the database is opened.
    pub(crate) runs: WorkflowStoreTaker,
}

/// The encrypted store that is open, for as long as it is.
#[derive(Clone, Default)]
struct Opened(Arc<Mutex<Option<SurrealStore>>>);

impl Opened {
    fn keep(&self, store: Option<SurrealStore>) {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = store;
    }

    fn take(&self) -> Option<SurrealStore> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).take()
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
    let place = (dir, vault.clone(), Opened::default());
    Memory {
        open_plain: {
            let dir = place.0.clone();
            Box::new(move || {
                Box::pin(async move {
                    let store = SurrealStore::open(StoreConfig::on_disk(dir)).await?;
                    giver.give(Arc::new(store.clone()));
                    Ok(Arc::new(store) as Arc<dyn MemoryStore>)
                })
            })
        },
        open_encrypted: opening(&place, |(dir, vault, opened)| {
            Box::pin(async move {
                let store = SurrealStore::open(StoreConfig::encrypted_on_disk(dir, vault)).await?;
                opened.keep(Some(store.clone()));
                Ok(Arc::new(store) as Arc<dyn MemoryStore>)
            })
        }),
        to_encrypted: opening(&place, |(dir, vault, opened)| {
            Box::pin(async move {
                let store = SurrealStore::migrate_plaintext_to_encrypted(&dir, &vault).await?;
                opened.keep(Some(store.clone()));
                Ok(Arc::new(store) as Arc<dyn MemoryStore>)
            })
        }),
        to_plaintext: opening(&place, |(dir, vault, opened)| {
            Box::pin(async move {
                let store = SurrealStore::migrate_encrypted_to_plaintext(&dir, &vault).await?;
                opened.keep(None);
                Ok(Arc::new(store) as Arc<dyn MemoryStore>)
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
                        Some(store) => store.flush_encrypted().await,
                        None => Ok(()),
                    }
                })
            })
        },
        runs,
    }
}
