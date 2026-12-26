//! The one row of each workflow while its newest run cannot be read. The
//! store is there, and tells of every run what it keeps beside it.

use sovra_core::workflows::{WaitFor, WaitStep};

use super::*;

#[tokio::test]
async fn a_row_is_given_without_the_run_and_made_whole_once_the_run_can_be_read() {
    for unread in [Unread::Refused, Unread::Unanswered] {
        let store = Arc::<InMemory>::default();
        let sovra = Sovra::ready_with(Arc::clone(&store)).await;
        let view = sovra
            .on_with(Step::Wait(WaitStep {
                id: StepId::from("wait"),
                wait: WaitFor::Duration { ms: 1_800_000 },
            }))
            .await;
        let reader = sovra.runs.reader();
        let waits = |event: &Event| match event {
            Event::Workflow(WorkflowEvent::Latest { rows, .. }) => rows
                .iter()
                .map(|row| row.last.status.clone())
                .find(|status| status.starts_with("Waiting")),
            _ => None,
        };

        *store
            .once_it_waits
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(unread);
        let run = started(&reader, &view, "press-1").await;
        // The row comes all the same, and soon, with what is kept beside the
        // run. So does the list for whoever asks for it.
        assert_eq!(
            sovra.told(waits).await,
            "Waiting for its time.",
            "{unread:?}"
        );
        let since = tokio::time::Instant::now();
        let overview = reader.overview().await.expect("the list is given");
        assert!(since.elapsed() < Duration::from_secs(5), "{unread:?}");
        assert_eq!(overview.latest[0].last.run, run);
        assert_eq!(overview.latest[0].last.status, "Waiting for its time.");

        // Nothing else happens to the run, and the next look makes it whole.
        store.works_again();
        store.reads.open();
        let row = sovra.told(waits).await;
        assert!(row.starts_with("Waiting until "), "{unread:?}: {row}");
        assert_eq!(row, reader.run(&run).await.unwrap().run.status);
    }
}
