use super::*;
use crate::code::store::held;
use sovra_core::Event;
use sovra_core::code::PermissionMode;

fn session(folder: &str) -> CodeSessionSummary {
    serde_json::from_value(serde_json::json!({
        "id": "a".repeat(64), "title": "Test", "folder": folder, "mode": PermissionMode::Manual,
        "model": null, "draft": "", "archived": false,
    }))
    .unwrap()
}

struct Agent {
    store: Store,
    session: CodeSessionSummary,
    events: Events,
    shared: Arc<Shared>,
    order: Order,
}

impl Agent {
    fn new(code: &std::path::Path) -> Self {
        let session = session("/project");
        let (outgoing, _) = async_channel::unbounded();
        Self {
            store: Store::open(code.to_owned()).unwrap().0,
            events: outgoing.into(),
            shared: Arc::new(Shared::new(
                &session.id,
                &session.folder,
                PermissionMode::Manual,
            )),
            session,
            order: Order::default(),
        }
    }

    fn tell(&self, event: CodeEvent) {
        let _ = self.events.try_send(Event::Code(event));
    }

    fn save(&self) -> Save {
        Save::new(
            &self.order,
            self.store.clone(),
            self.session.clone(),
            self.events.clone(),
            Arc::clone(&self.shared),
            Arc::default(),
            History::Kept(None),
        )
    }

    fn working(&self) {
        self.tell(CodeEvent::TurnStarted {
            session_id: self.session.id.clone(),
            prompt: "Go".into(),
        });
    }

    fn last(&self) -> Save {
        let mut last = self.save();
        last.ending = Some(CodeEvent::TurnEnded {
            session_id: self.session.id.clone(),
            error: None,
            undoable: false,
        });
        last
    }

    async fn running(&self) -> bool {
        let saved = self.store.conversation(&self.session).await;
        saved.unwrap().unwrap().transcript.running
    }
}

#[tokio::test]
async fn a_slow_early_save_never_replaces_the_last_one() {
    let temp = tempfile::tempdir().unwrap();
    let agent = Agent::new(&temp.path().join("code"));
    agent.working();
    // Begun first and hung in the disk while the last one is asked for.
    let hung = held::hold(&temp.path().join("code"));
    let early = tokio::runtime::Handle::current().spawn(agent.save().write());
    tokio::time::sleep(Duration::from_millis(50)).await;
    let last = tokio::runtime::Handle::current().spawn(agent.last().write());
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert!(!early.is_finished() && !last.is_finished());
    drop(hung);
    early.await.unwrap().unwrap();
    last.await.unwrap().unwrap();
    assert!(!agent.running().await);

    // Asked for first, but reached the disk only after it.
    let late = agent.save();
    agent.last().write().await.unwrap();
    assert_eq!(late.write().await, Ok(Duration::ZERO));
    assert!(!agent.running().await);
}

#[test]
fn a_long_conversation_on_a_slow_disk_is_saved_less_often() {
    assert_eq!(gap(true, Duration::ZERO), SOON);
    assert_eq!(gap(false, Duration::ZERO), LATER);
    assert_eq!(gap(true, Duration::from_secs(3)), Duration::from_secs(30));
}

/// A save that keeps failing, say a conversation over its size limit, is tried less
/// and less often instead of being put together every few seconds.
#[test]
fn a_save_that_keeps_failing_is_tried_less_often() {
    let quick = Duration::from_millis(1);
    let mut took = Duration::ZERO;
    let mut gaps = Vec::new();
    for _ in 0..6 {
        took = failed(took, quick);
        gaps.push(gap(true, took));
    }
    assert!(gaps[0] >= SOON, "{gaps:?}");
    assert!(gaps.windows(2).all(|pair| pair[1] > pair[0]), "{gaps:?}");
    // A slow failure counts as fully as a slow success.
    assert_eq!(
        failed(Duration::ZERO, Duration::from_secs(3)),
        Duration::from_secs(3)
    );
    // It never waits more than a few minutes, so a disk that is freed is used again.
    let mut took = Duration::ZERO;
    for _ in 0..64 {
        took = failed(took, quick);
    }
    assert!(gap(false, took) <= Duration::from_secs(600), "{took:?}");
}
