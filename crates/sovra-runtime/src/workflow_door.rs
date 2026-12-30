//! Whether workflows may run just now, and who is still busy with them.
//!
//! Sovra can be locked, and turning local encryption on or off moves the saved
//! data from one form to another. While either is so, no run starts, goes on
//! or is answered. The service that runs workflows asks here before it opens
//! anything, holds an [`Inside`] for as long as it has something open, and lets
//! go of everything it had when the door shuts.
//!
//! **Going in is one step with the look at the door.** Whoever moves the saved
//! data first shuts the door and then waits until nobody is inside
//! ([`WorkflowDoor::clear`]), so nothing can slip in between the two and write
//! to data that is being moved, or hold the database open while its folder is
//! taken over.

use std::sync::Arc;
use std::time::Duration;

use sovra_core::workflow_runs::WhyWaiting;
use tokio::sync::watch;

use crate::workflow_store::WorkflowStorePlace;

/// The two things that shut the door, and how many are inside.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct State {
    locked: bool,
    /// The saved data is being moved, or is about to be.
    moving: bool,
    inside: usize,
}

impl State {
    fn why_shut(&self) -> Option<WhyWaiting> {
        if self.locked {
            Some(WhyWaiting::Locked)
        } else if self.moving {
            Some(WhyWaiting::MovingData)
        } else {
            None
        }
    }
}

/// The door. Every clone is the same one.
#[derive(Clone)]
pub(crate) struct WorkflowDoor {
    state: Arc<watch::Sender<State>>,
    /// Where the store of the runs is put once the database is open. It is
    /// emptied here, because a store that is still held keeps the database
    /// open.
    place: Option<WorkflowStorePlace>,
}

/// Held by a part that has something open. Dropping it says that it has let
/// go of everything.
#[derive(Debug)]
pub(crate) struct Inside {
    state: Arc<watch::Sender<State>>,
}

impl Drop for Inside {
    fn drop(&mut self) {
        self.state.send_modify(|state| {
            state.inside = state.inside.saturating_sub(1);
        });
    }
}

impl WorkflowDoor {
    /// A door that is open until one of the two shuts it.
    pub(crate) fn new(place: Option<WorkflowStorePlace>) -> Self {
        Self {
            state: Arc::new(watch::Sender::new(State {
                locked: false,
                moving: false,
                inside: 0,
            })),
            place,
        }
    }

    pub(crate) fn set_locked(&self, locked: bool) {
        self.state
            .send_if_modified(|state| std::mem::replace(&mut state.locked, locked) != locked);
    }

    /// Why no workflow can go on now. `None` while one can.
    pub(crate) fn why_shut(&self) -> Option<WhyWaiting> {
        self.state.borrow().why_shut()
    }

    /// Goes in, unless the door is shut.
    pub(crate) fn try_enter(&self) -> Result<Inside, WhyWaiting> {
        let mut shut = None;
        self.state.send_if_modified(|state| {
            shut = state.why_shut();
            if shut.is_none() {
                state.inside += 1;
            }
            shut.is_none()
        });
        match shut {
            None => Ok(Inside {
                state: Arc::clone(&self.state),
            }),
            Some(why) => Err(why),
        }
    }

    /// Goes in as soon as the door is open.
    pub(crate) async fn enter(&self) -> Inside {
        let mut state = self.state.subscribe();
        loop {
            if let Ok(inside) = self.try_enter() {
                return inside;
            }
            if state
                .wait_for(|state| state.why_shut().is_none())
                .await
                .is_err()
            {
                // The sender lives in `self`, so this cannot come to pass.
                std::future::pending::<()>().await;
            }
        }
    }

    /// Returns once the door is shut.
    pub(crate) async fn shut(&self) {
        let mut state = self.state.subscribe();
        if state
            .wait_for(|state| state.why_shut().is_some())
            .await
            .is_err()
        {
            std::future::pending::<()>().await;
        }
    }

    /// Shuts the door for whoever moves the saved data, and waits until
    /// everyone inside has let go of it, `at_most` that long: locking Sovra
    /// must never hang on a workflow. False when somebody was still inside.
    pub(crate) async fn clear(&self, at_most: Duration) -> bool {
        self.state
            .send_if_modified(|state| !std::mem::replace(&mut state.moving, true));
        let mut state = self.state.subscribe();
        tokio::time::timeout(at_most, state.wait_for(|state| state.inside == 0))
            .await
            .is_ok()
    }

    /// Lets go of the store of the runs. It has to be given again before a
    /// workflow can run.
    pub(crate) fn let_go(&self) {
        if let Some(place) = &self.place {
            place.clear();
        }
    }

    /// The saved data stays where it is again. `there` says whether there is
    /// any to work with; without it nobody waits for a store that will not
    /// come.
    pub(crate) fn moved(&self, there: bool) {
        if !there && let Some(place) = &self.place {
            place.there_is_none();
        }
        self.state
            .send_if_modified(|state| std::mem::replace(&mut state.moving, false));
    }
}

#[cfg(test)]
mod tests {
    use tokio::task::JoinSet;

    use super::*;

    const LONG: Duration = Duration::from_secs(30);

    #[tokio::test(start_paused = true)]
    async fn nobody_goes_in_while_the_data_is_moved_and_moving_waits_for_whoever_is_inside() {
        let door = WorkflowDoor::new(None);
        let inside = door.try_enter().unwrap();
        let mut tasks = JoinSet::new();
        tasks.spawn({
            let door = door.clone();
            async move { assert!(door.clear(LONG).await) }
        });
        door.shut().await;
        assert_eq!(door.try_enter().unwrap_err(), WhyWaiting::MovingData);
        tokio::time::sleep(Duration::from_secs(1)).await;
        assert!(tasks.try_join_next().is_none(), "somebody is still inside");
        drop(inside);
        tasks.join_next().await.unwrap().unwrap();
        // Still shut: whoever moves the data says when it is done.
        assert_eq!(door.why_shut(), Some(WhyWaiting::MovingData));
        tasks.spawn({
            let door = door.clone();
            async move { drop(door.enter().await) }
        });
        door.moved(true);
        tasks.join_next().await.unwrap().unwrap();
        // A lock is said before anything else, and shuts it again.
        door.set_locked(true);
        assert_eq!(door.why_shut(), Some(WhyWaiting::Locked));
        door.set_locked(false);
        assert_eq!(door.why_shut(), None);
    }

    #[tokio::test(start_paused = true)]
    async fn a_lock_does_not_wait_for_ever_for_somebody_inside() {
        let door = WorkflowDoor::new(None);
        let _inside = door.try_enter().unwrap();
        assert!(!door.clear(LONG).await);
    }
}
