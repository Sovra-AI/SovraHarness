//! The list of actions a workflow may use, as it is at this moment.
//!
//! Sovra's own actions stay the same for as long as it runs. What a connected app offers
//! does not: a person pauses it, takes back what they allowed, or the app changes one of
//! its own. Whatever decides or shows something about a workflow asks [`LiveActions::now`]
//! at the moment it does so. That costs one count. The list is made again only when
//! something in it changed (see `crate::mcp`), never because somebody asked.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use sovra_core::workflows::{ActionCatalogue, shared_builtin_actions};
use tokio::sync::watch;

#[derive(Clone)]
struct Listed {
    actions: Arc<ActionCatalogue>,
    /// What the person calls each connected app, by its id.
    apps: Arc<BTreeMap<String, String>>,
    /// The connected apps were read from where Sovra keeps them.
    read: bool,
}

/// The list as it is now, for whoever goes by it.
#[derive(Clone)]
pub struct LiveActions(watch::Receiver<Listed>);

/// The one place that changes the list.
pub(crate) struct ActionsKeeper(watch::Sender<Listed>);

impl std::fmt::Debug for LiveActions {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LiveActions").finish_non_exhaustive()
    }
}

impl LiveActions {
    /// A list that never changes, for where no app can be connected.
    pub fn fixed(actions: impl Into<Arc<ActionCatalogue>>) -> Self {
        Self(
            watch::channel(Listed {
                actions: actions.into(),
                apps: Arc::default(),
                read: true,
            })
            .1,
        )
    }

    pub fn now(&self) -> Arc<ActionCatalogue> {
        Arc::clone(&self.0.borrow().actions)
    }

    /// What the person calls the app with this id.
    pub(crate) fn app(&self, id: &str) -> Option<String> {
        self.0.borrow().apps.get(id).cloned()
    }

    /// Returns once the list changed since this last returned. Dropping it before then
    /// misses nothing.
    pub(crate) async fn changed(&mut self) {
        if self.0.changed().await.is_err() {
            // Nobody is left who could change it.
            std::future::pending::<()>().await;
        }
    }

    /// Waits until the connected apps were read, and no longer than `longest`. Before
    /// that, a workflow that uses one would be taken for one that uses something unknown.
    pub(crate) async fn read(&self, longest: Duration) {
        let mut list = self.0.clone();
        let read = list.wait_for(|list| list.read);
        if tokio::time::timeout(longest, read).await.is_err() {
            tracing::warn!("the connected apps were not read in time; going on without them");
        }
    }
}

impl ActionsKeeper {
    /// Sovra's own actions, until the connected apps are read.
    pub(crate) fn new() -> Self {
        Self(
            watch::channel(Listed {
                actions: shared_builtin_actions(),
                apps: Arc::default(),
                read: false,
            })
            .0,
        )
    }

    pub(crate) fn list(&self) -> LiveActions {
        LiveActions(self.0.subscribe())
    }

    pub(crate) fn put(&self, actions: ActionCatalogue, apps: BTreeMap<String, String>) {
        self.0.send_replace(Listed {
            actions: Arc::new(actions),
            apps: Arc::new(apps),
            read: true,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test(start_paused = true)]
    async fn a_change_is_seen_at_once_and_waited_for() {
        let keeper = ActionsKeeper::new();
        let mut list = keeper.list();
        assert!(Arc::ptr_eq(&list.now(), &shared_builtin_actions()));
        // Nothing was read: the wait is over after a while all the same.
        list.read(Duration::from_secs(1)).await;
        keeper.put(
            ActionCatalogue::default(),
            BTreeMap::from([("svc-1".to_owned(), "Pages".to_owned())]),
        );
        list.changed().await;
        list.read(Duration::MAX).await;
        assert_eq!(*list.now(), ActionCatalogue::default());
        assert_eq!(list.app("svc-1").as_deref(), Some("Pages"));
        assert_eq!(list.app("svc-2"), None);
        // With nobody left to change it, nothing is ever waited for in vain.
        drop(keeper);
        let waited = tokio::time::timeout(Duration::from_secs(9), list.changed()).await;
        assert!(waited.is_err());
        assert_eq!(*list.now(), ActionCatalogue::default());
    }
}
