//! How the store that workflow runs are kept in reaches the runtime, each time
//! the database is opened.
//!
//! The database is opened by the runtime, through what the composition root
//! gave it, and one opening serves both memory and workflow runs: a folder has
//! one owner at a time. So the composition root cannot have the store when it
//! describes the services. It puts the taker in
//! [`WorkflowServices`](crate::WorkflowServices) and a giver in everything that
//! opens the database, which gives a clone of the opened store.
//!
//! With local encryption the database is opened more than once in the life of
//! one Sovra: after each unlocking, and when encryption is turned on or off.
//! The store given before is let go of each time, and the next one is waited
//! for.

use std::sync::{Arc, Mutex, PoisonError};

use sovra_core::workflows::WorkflowStore;
use tokio::sync::watch;

#[derive(Clone, Default)]
enum Given {
    /// Nobody has opened the database yet, or it was closed since.
    #[default]
    NotYet,
    Store(Arc<dyn WorkflowStore>),
    /// There is none, and none will come until the database is opened again.
    None,
}

#[derive(Debug, Clone)]
pub(crate) struct WorkflowStorePlace {
    given: Arc<watch::Sender<Given>>,
    /// How many could still give a store.
    givers: Arc<Mutex<usize>>,
}

impl std::fmt::Debug for Given {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::NotYet => "NotYet",
            Self::Store(_) => "Store",
            Self::None => "None",
        })
    }
}

impl WorkflowStorePlace {
    /// Lets go of the store that was given. The next one is waited for, when
    /// there is anybody to give it.
    pub(crate) fn clear(&self) {
        let givers = self.givers.lock().unwrap_or_else(PoisonError::into_inner);
        self.given.send_replace(if *givers == 0 {
            Given::None
        } else {
            Given::NotYet
        });
    }

    /// Nobody is to wait for a store any more. One that is there stays.
    pub(crate) fn there_is_none(&self) {
        self.given.send_if_modified(|given| {
            let waited_for = matches!(given, Given::NotYet);
            if waited_for {
                *given = Given::None;
            }
            waited_for
        });
    }
}

/// The giving end of [`workflow_store_handoff`]. Everything that opens the
/// database has one.
#[derive(Debug)]
pub struct WorkflowStoreGiver(WorkflowStorePlace);

/// The store runs are kept in, once whoever opens the database has it.
#[derive(Debug, Clone)]
pub struct WorkflowStoreTaker(WorkflowStorePlace);

/// A way to hand the runtime the store workflow runs are kept in, later, and
/// again each time the database is opened anew.
///
/// When the last giver is dropped without giving, or one says that
/// [there is none](WorkflowStoreGiver::there_is_none), the runtime says that
/// workflows cannot run.
pub fn workflow_store_handoff() -> (WorkflowStoreGiver, WorkflowStoreTaker) {
    let place = WorkflowStorePlace {
        given: Arc::new(watch::Sender::new(Given::NotYet)),
        givers: Arc::new(Mutex::new(1)),
    };
    (WorkflowStoreGiver(place.clone()), WorkflowStoreTaker(place))
}

impl WorkflowStoreGiver {
    /// Hands the store over, in place of any that was given before.
    pub fn give(&self, store: Arc<dyn WorkflowStore>) {
        self.0.given.send_replace(Given::Store(store));
    }

    /// The database could not be opened.
    pub fn there_is_none(&self) {
        self.0.there_is_none();
    }
}

impl Clone for WorkflowStoreGiver {
    fn clone(&self) -> Self {
        *self.0.givers.lock().unwrap_or_else(PoisonError::into_inner) += 1;
        Self(self.0.clone())
    }
}

impl Drop for WorkflowStoreGiver {
    fn drop(&mut self) {
        let mut givers = self.0.givers.lock().unwrap_or_else(PoisonError::into_inner);
        *givers = givers.saturating_sub(1);
        if *givers == 0 {
            self.0.there_is_none();
        }
    }
}

impl WorkflowStoreTaker {
    /// A store that is there already.
    pub fn ready(store: Arc<dyn WorkflowStore>) -> Self {
        let (giver, taker) = workflow_store_handoff();
        giver.give(store);
        taker
    }

    /// There is none, and none will come until the database is opened again.
    pub(crate) fn has_none(&self) -> bool {
        matches!(*self.0.given.borrow(), Given::None)
    }

    /// The store, or `None` when there is none to wait for.
    pub(crate) async fn take(&self) -> Option<Arc<dyn WorkflowStore>> {
        let mut given = self.0.given.subscribe();
        let there = given
            .wait_for(|given| !matches!(given, Given::NotYet))
            .await
            .ok()?;
        match &*there {
            Given::Store(store) => Some(Arc::clone(store)),
            Given::NotYet | Given::None => None,
        }
    }

    pub(crate) fn place(&self) -> WorkflowStorePlace {
        self.0.clone()
    }
}
