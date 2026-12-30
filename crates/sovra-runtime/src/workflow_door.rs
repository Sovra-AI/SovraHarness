//! Whether workflows may run just now, and who is still busy with them.
//!
//! Sovra can be locked, everybody can be signed out of it, and turning local
//! encryption on or off moves the saved data from one form to another. While
//! any of that is so, no workflow starts, goes on, is answered, changed or
//! shown. Two parts keep workflows: the desk, with the workflows themselves,
//! and the service that runs them. Both ask here before they open anything,
//! hold an [`Inside`] for as long as they have something open, and let go of
//! everything they had when the door shuts.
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

/// What is known of the three things that shut the door, and how many are
/// inside.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct State {
    locked: bool,
    /// Whether everybody is signed out. `None` until the saved sign-in has
    /// been read: a run must not go on for a moment before Sovra finds out
    /// that nobody is signed in.
    signed_out: Option<bool>,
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
            match self.signed_out {
                Some(true) => Some(WhyWaiting::SignedOut),
                Some(false) => None,
                None => Some(WhyWaiting::StartingUp),
            }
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
    /// A door that opens once it is known that somebody may use Sovra.
    pub(crate) fn new(place: Option<WorkflowStorePlace>) -> Self {
        Self {
            state: Arc::new(watch::Sender::new(State {
                locked: false,
                signed_out: None,
                moving: false,
                inside: 0,
            })),
            place,
        }
    }

    /// A door that is open, for a test of a part behind it.
    #[cfg(test)]
    pub(crate) fn open() -> Self {
        let door = Self::new(None);
        door.set_signed_out(false);
        door
    }

    pub(crate) fn set_locked(&self, locked: bool) {
        self.state.send_if_modified(|state| {
            let was = std::mem::replace(&mut state.locked, locked);
            // Who is signed in is read again after unlocking, from what was
            // saved. Until then it is not known.
            if locked && !was {
                state.signed_out = None;
            }
            was != locked
        });
    }

    pub(crate) fn set_signed_out(&self, signed_out: bool) {
        self.state
            .send_if_modified(|state| state.signed_out.replace(signed_out) != Some(signed_out));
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

    /// Goes in once it is known whether that is allowed, and waits until `by`
    /// to know. Just after Sovra opened or was unlocked, the saved sign-in is
    /// being read, and a person who asks then is not turned away.
    pub(crate) async fn enter_once_known(
        &self,
        by: tokio::time::Instant,
    ) -> Result<Inside, WhyWaiting> {
        let mut state = self.state.subscribe();
        let known = state.wait_for(|state| state.why_shut() != Some(WhyWaiting::StartingUp));
        let _ = tokio::time::timeout_at(by, known).await;
        self.try_enter()
    }

    /// Returns once it is shut for another reason than this one, or open, and
    /// says how it is then.
    pub(crate) async fn no_longer(&self, why: Option<WhyWaiting>) -> Option<WhyWaiting> {
        let mut state = self.state.subscribe();
        let other = state.wait_for(|state| state.why_shut() != why).await;
        // What it read is let go of before anything else is waited for.
        match other.map(|state| state.why_shut()) {
            Ok(why) => why,
            Err(_) => std::future::pending().await,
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

    #[test]
    fn a_lock_is_said_before_a_sign_out_and_who_is_signed_in_is_read_again_after_it() {
        let door = WorkflowDoor::new(None);
        assert_eq!(door.why_shut(), Some(WhyWaiting::StartingUp));
        door.set_signed_out(false);
        assert_eq!(door.why_shut(), None);
        door.set_signed_out(true);
        assert_eq!(door.why_shut(), Some(WhyWaiting::SignedOut));
        door.set_locked(true);
        assert_eq!(door.why_shut(), Some(WhyWaiting::Locked));
        door.set_locked(false);
        assert_eq!(door.why_shut(), Some(WhyWaiting::StartingUp));
        door.set_signed_out(false);
        assert_eq!(door.why_shut(), None);
    }

    #[tokio::test(start_paused = true)]
    async fn nobody_goes_in_while_the_data_is_moved_and_moving_waits_for_whoever_is_inside() {
        let door = WorkflowDoor::open();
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
    }

    #[tokio::test(start_paused = true)]
    async fn each_reason_it_is_shut_for_is_heard_of_after_the_other() {
        let door = WorkflowDoor::open();
        door.set_locked(true);
        let mut tasks = JoinSet::new();
        tasks.spawn({
            let door = door.clone();
            async move {
                let mut heard = Vec::new();
                let mut why = door.why_shut();
                while why.is_some() {
                    heard.push(why);
                    why = door.no_longer(why).await;
                }
                heard
            }
        });
        tokio::time::sleep(Duration::from_secs(1)).await;
        door.set_locked(false);
        tokio::time::sleep(Duration::from_secs(1)).await;
        door.set_signed_out(true);
        tokio::time::sleep(Duration::from_secs(1)).await;
        door.set_signed_out(false);
        assert_eq!(
            tasks.join_next().await.unwrap().unwrap(),
            [
                Some(WhyWaiting::Locked),
                Some(WhyWaiting::StartingUp),
                Some(WhyWaiting::SignedOut),
            ]
        );
    }

    #[tokio::test(start_paused = true)]
    async fn who_asks_while_the_sign_in_is_read_waits_for_it_and_is_told_the_truth() {
        let door = WorkflowDoor::new(None);
        let by = tokio::time::Instant::now() + LONG;
        let mut tasks = JoinSet::new();
        tasks.spawn({
            let door = door.clone();
            async move { door.enter_once_known(by).await.map(|_| ()) }
        });
        tokio::time::sleep(Duration::from_millis(10)).await;
        door.set_signed_out(true);
        let told = tasks.join_next().await.unwrap().unwrap();
        assert_eq!(told, Err(WhyWaiting::SignedOut));
        // Nobody waits for ever for a sign-in that cannot be read.
        let door = WorkflowDoor::new(None);
        assert_eq!(
            door.enter_once_known(by).await.map(|_| ()),
            Err(WhyWaiting::StartingUp)
        );
    }

    #[tokio::test(start_paused = true)]
    async fn a_lock_does_not_wait_for_ever_for_somebody_inside() {
        let door = WorkflowDoor::open();
        let _inside = door.try_enter().unwrap();
        assert!(!door.clear(LONG).await);
    }
}
