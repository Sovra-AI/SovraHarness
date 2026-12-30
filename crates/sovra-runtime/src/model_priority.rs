//! Defer new memory model calls while interactive turns own the model, and end those that
//! are under way where the model answers one at a time.

use std::sync::OnceLock;
use tokio::sync::watch;

fn activity() -> &'static watch::Sender<usize> {
    static ACTIVE: OnceLock<watch::Sender<usize>> = OnceLock::new();
    ACTIVE.get_or_init(|| watch::channel(0).0)
}

pub(crate) struct Interactive(watch::Sender<usize>);

impl Interactive {
    fn acquire(sender: watch::Sender<usize>) -> Self {
        sender.send_modify(|count| *count += 1);
        Self(sender)
    }
}

impl Drop for Interactive {
    fn drop(&mut self) {
        self.0.send_modify(|count| *count -= 1);
    }
}

pub(crate) fn interactive() -> Interactive {
    Interactive::acquire(activity().clone())
}

pub(crate) fn busy() -> bool {
    *activity().borrow() > 0
}

pub(crate) fn subscribe() -> watch::Receiver<usize> {
    activity().subscribe()
}

pub(crate) async fn background_ready() {
    wait_idle(subscribe()).await;
}

/// What `work` gives, or `None` as soon as a chat's turn begins. For work that is asked of an
/// AI which answers one after the other: the turn would wait until this is answered.
pub(crate) async fn unless_a_turn_begins<T>(work: impl Future<Output = T>) -> Option<T> {
    unless_busy(work, subscribe()).await
}

async fn unless_busy<T>(
    work: impl Future<Output = T>,
    mut activity: watch::Receiver<usize>,
) -> Option<T> {
    let begins = async {
        while *activity.borrow_and_update() == 0 {
            if activity.changed().await.is_err() {
                std::future::pending::<()>().await;
            }
        }
    };
    tokio::select! {
        biased;
        given = work => Some(given),
        () = begins => None,
    }
}

async fn wait_idle(mut activity: watch::Receiver<usize>) {
    while *activity.borrow_and_update() > 0 {
        if activity.changed().await.is_err() {
            break;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn work_under_way_ends_when_a_turn_begins_and_not_before() {
        let (sender, receiver) = watch::channel(0);
        assert_eq!(unless_busy(async { 7 }, receiver.clone()).await, Some(7));
        let long = unless_busy(std::future::pending::<()>(), receiver.clone());
        let background = tokio::runtime::Handle::current().spawn(long);
        tokio::task::yield_now().await;
        assert!(!background.is_finished());
        let turn = Interactive::acquire(sender);
        let ended = tokio::time::timeout(std::time::Duration::from_secs(1), background);
        assert_eq!(ended.await.unwrap().unwrap(), None);
        // Nothing is begun during a turn either.
        assert_eq!(
            unless_busy(std::future::pending::<()>(), receiver).await,
            None
        );
        drop(turn);
    }

    #[tokio::test]
    async fn background_waits_for_all_interactive_turns_including_cancellation() {
        let (sender, receiver) = watch::channel(0);
        let first = Interactive::acquire(sender.clone());
        let second = Interactive::acquire(sender);
        let background = tokio::runtime::Handle::current().spawn(wait_idle(receiver));
        tokio::task::yield_now().await;
        assert!(!background.is_finished());
        drop(first);
        tokio::task::yield_now().await;
        assert!(!background.is_finished());
        let owner = tokio::runtime::Handle::current().spawn(async move {
            let _guard = second;
            std::future::pending::<()>().await;
        });
        owner.abort();
        let _ = owner.await;
        tokio::time::timeout(std::time::Duration::from_secs(1), background)
            .await
            .unwrap()
            .unwrap();
    }
}
