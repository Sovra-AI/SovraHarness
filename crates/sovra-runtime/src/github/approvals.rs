//! Allow cards for GitHub changes that matter: the tool call waits here until the
//! person answers on screen, the wait runs out, or GitHub is disconnected.
//!
//! The card leaves the screen whatever ends the wait, including the reply being
//! stopped, because the guard that removes it lives in the waiting call.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use async_channel::Sender;
use sovra_core::Event;
use sovra_core::github::{ApprovalOutcome, GitHubApproval, GitHubEvent};
use tokio::sync::oneshot;

pub(crate) struct Approvals {
    next: AtomicU64,
    waiting: Mutex<HashMap<u64, oneshot::Sender<bool>>>,
    events: Sender<Event>,
    wait: Duration,
}

impl Approvals {
    pub(crate) fn new(events: Sender<Event>, wait: Duration) -> Self {
        Self {
            next: AtomicU64::new(1),
            waiting: Mutex::new(HashMap::new()),
            events,
            wait,
        }
    }

    pub(crate) fn next_id(&self) -> u64 {
        self.next.fetch_add(1, Ordering::Relaxed)
    }

    /// Shows `card` and waits for the person's answer.
    pub(crate) async fn ask(&self, card: GitHubApproval) -> ApprovalOutcome {
        let id = card.id;
        let (answer, answered) = oneshot::channel();
        self.lock().insert(id, answer);
        let _shown = Shown {
            approvals: self,
            id,
        };
        let _ = self
            .events
            .send(Event::GitHub(GitHubEvent::ApprovalAsked(card)))
            .await;
        match tokio::time::timeout(self.wait, answered).await {
            Ok(Ok(true)) => ApprovalOutcome::Allowed,
            Ok(Ok(false)) => ApprovalOutcome::Refused,
            Ok(Err(_)) => ApprovalOutcome::Disconnected,
            Err(_) => ApprovalOutcome::NoAnswer,
        }
    }

    /// The person pressed Allow or Don't allow. A late answer to a card that is
    /// gone does nothing.
    pub(crate) fn answer(&self, id: u64, allow: bool) {
        if let Some(answer) = self.lock().remove(&id) {
            let _ = answer.send(allow);
        }
    }

    /// GitHub was disconnected: every waiting change is called off.
    pub(crate) fn call_off_all(&self) {
        self.lock().clear();
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<u64, oneshot::Sender<bool>>> {
        self.waiting.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Takes the card off the screen when the wait ends for any reason.
struct Shown<'a> {
    approvals: &'a Approvals,
    id: u64,
}

impl Drop for Shown<'_> {
    fn drop(&mut self) {
        self.approvals.lock().remove(&self.id);
        let _ = self
            .approvals
            .events
            .try_send(Event::GitHub(GitHubEvent::ApprovalEnded { id: self.id }));
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use sovra_core::github::{GitHubRequest, MergeMethod, RepoName, approval_for};

    fn card(approvals: &Approvals) -> GitHubApproval {
        approval_for(
            approvals.next_id(),
            &GitHubRequest::Merge {
                repo: RepoName::parse("a/b").expect("repo"),
                number: 3,
                method: MergeMethod::Merge,
                head: None,
            },
        )
        .expect("merging asks first")
    }

    async fn shown(events: &async_channel::Receiver<Event>) -> u64 {
        match events.recv().await.expect("event") {
            Event::GitHub(GitHubEvent::ApprovalAsked(card)) => card.id,
            other => panic!("expected a card, got {other:?}"),
        }
    }

    async fn ended(events: &async_channel::Receiver<Event>, id: u64) {
        assert!(matches!(
            events.recv().await.expect("event"),
            Event::GitHub(GitHubEvent::ApprovalEnded { id: ended }) if ended == id
        ));
    }

    #[tokio::test(start_paused = true)]
    async fn allow_and_dont_allow_are_the_persons_answer() {
        let (tx, rx) = async_channel::unbounded();
        let approvals = Arc::new(Approvals::new(tx, Duration::from_secs(600)));
        for (allow, outcome) in [
            (true, ApprovalOutcome::Allowed),
            (false, ApprovalOutcome::Refused),
        ] {
            let waiting = tokio::runtime::Handle::current().spawn({
                let approvals = approvals.clone();
                async move {
                    let card = card(&approvals);
                    approvals.ask(card).await
                }
            });
            let id = shown(&rx).await;
            approvals.answer(id + 100, true);
            approvals.answer(id, allow);
            assert_eq!(waiting.await.expect("joined"), outcome);
            ended(&rx, id).await;
        }
    }

    #[tokio::test(start_paused = true)]
    async fn no_answer_and_disconnect_change_nothing() {
        let (tx, rx) = async_channel::unbounded();
        let approvals = Arc::new(Approvals::new(tx, Duration::from_secs(600)));
        let waiting = tokio::runtime::Handle::current().spawn({
            let approvals = approvals.clone();
            async move { approvals.ask(card(&approvals)).await }
        });
        let id = shown(&rx).await;
        tokio::time::advance(Duration::from_secs(601)).await;
        assert_eq!(waiting.await.expect("joined"), ApprovalOutcome::NoAnswer);
        ended(&rx, id).await;
        // A late click on a card that ran out does nothing.
        approvals.answer(id, true);

        let waiting = tokio::runtime::Handle::current().spawn({
            let approvals = approvals.clone();
            async move { approvals.ask(card(&approvals)).await }
        });
        let id = shown(&rx).await;
        approvals.call_off_all();
        assert_eq!(
            waiting.await.expect("joined"),
            ApprovalOutcome::Disconnected
        );
        ended(&rx, id).await;
    }

    #[tokio::test(start_paused = true)]
    async fn label_removal_and_bulk_mark_read_stop_on_denial_or_timeout() {
        let (tx, rx) = async_channel::unbounded();
        let approvals = Arc::new(Approvals::new(tx, Duration::from_secs(600)));
        let requests = [
            GitHubRequest::Label {
                repo: RepoName::parse("octocat/hello").expect("repo"),
                number: 4,
                add: vec!["needs-review".into()],
                remove: vec!["approved".into()],
            },
            GitHubRequest::MarkNotificationsRead,
        ];
        for request in requests {
            for answer in [Some(false), None] {
                let card = approval_for(approvals.next_id(), &request)
                    .expect("this existing-state change needs Allow");
                let waiting = tokio::runtime::Handle::current().spawn({
                    let approvals = approvals.clone();
                    async move { approvals.ask(card).await }
                });
                let id = shown(&rx).await;
                if let Some(allow) = answer {
                    approvals.answer(id, allow);
                } else {
                    tokio::time::advance(Duration::from_secs(601)).await;
                }
                let outcome = waiting.await.expect("joined");
                assert!(matches!(
                    outcome,
                    ApprovalOutcome::Refused | ApprovalOutcome::NoAnswer
                ));
                assert!(outcome.refusal().is_some());
                ended(&rx, id).await;
                // A late Allow after timeout or denial cannot authorize the action.
                approvals.answer(id, true);
            }
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_stopped_reply_takes_its_card_away() {
        let (tx, rx) = async_channel::unbounded();
        let approvals = Arc::new(Approvals::new(tx, Duration::from_secs(600)));
        let waiting = tokio::runtime::Handle::current().spawn({
            let approvals = approvals.clone();
            async move { approvals.ask(card(&approvals)).await }
        });
        let id = shown(&rx).await;
        waiting.abort();
        let _ = waiting.await;
        ended(&rx, id).await;
        assert!(approvals.lock().is_empty());
    }
}
