//! Reading a run back for whoever shows it: only what is new in its journal,
//! and always the same as reading the whole of it.

use sovra_core::workflows::{Answer, Outcome, RunId, RunState};
use sovra_runtime::workflows::WorkflowDriver;

use super::support::{
    Reading, Rig, all_waiting, ask, ended, question, read, say, tell, tell_the_total, workflow,
};

/// The run as the driver reads it back, which must be what its journal says.
async fn as_shown(rig: &Rig, driver: &WorkflowDriver, run: &RunId) -> std::sync::Arc<RunState> {
    let snapshot = driver.run(run).await.expect("the run can be read");
    assert_eq!(snapshot.damage, None);
    let stored = rig.disk.stored(run).state().expect("a sound journal");
    assert_eq!(*snapshot.state, stored);
    snapshot.state
}

fn reading(run: &RunId, from: u64, entries: usize) -> Reading {
    Reading {
        run: run.clone(),
        from,
        entries,
    }
}

#[tokio::test]
async fn a_run_that_is_shown_as_it_grows_is_read_on_from_where_it_was() {
    let rig = Rig::with(workflow(
        "long",
        vec![
            read(),
            tell_the_total("tell"),
            ask("first"),
            tell("then"),
            ask("second"),
            tell("after"),
        ],
    ));
    let driver = rig.driver().await;
    let run = rig.press(&driver, "long", "press-1").await;
    let asked = question(&driver, &run).await;
    all_waiting(&driver).await;

    let first = as_shown(&rig, &driver, &run).await;
    rig.disk.readings(&run);
    // It has not grown, and nothing of it is read again.
    as_shown(&rig, &driver, &run).await;
    let ends = first.position();
    assert_eq!(rig.disk.readings(&run), [reading(&run, ends, 0)]);

    // It goes on: only what is new is read.
    say(&driver, &run, &asked, Answer::Yes)
        .await
        .expect("the answer counts");
    let asked = question(&driver, &run).await;
    all_waiting(&driver).await;
    as_shown(&rig, &driver, &run).await;
    let shown: Vec<Reading> = rig
        .disk
        .readings(&run)
        .into_iter()
        // The task that takes the answer up reads the whole run, always.
        .filter(|reading| reading.from > 0)
        .collect();
    let grown = rig.disk.journal(&run).len();
    assert_eq!(
        shown.iter().map(|reading| reading.entries).sum::<usize>(),
        grown - usize::try_from(ends).unwrap(),
        "{shown:?}"
    );

    // One that is over is read whole: it is not kept for reading on.
    say(&driver, &run, &asked, Answer::Yes)
        .await
        .expect("the answer counts");
    assert_eq!(ended(&driver, &run).await, Outcome::Done);
    rig.disk.readings(&run);
    as_shown(&rig, &driver, &run).await;
    let whole = rig.disk.journal(&run).len();
    assert_eq!(rig.disk.readings(&run), [reading(&run, 0, whole)]);
}

#[tokio::test]
async fn a_run_whose_end_was_lost_since_it_was_shown_is_said_to_be_damaged() {
    let rig = Rig::with(workflow(
        "hurt",
        vec![read(), tell_the_total("tell"), ask("ask"), tell("after")],
    ));
    let driver = rig.driver().await;
    let run = rig.press(&driver, "hurt", "press-1").await;
    question(&driver, &run).await;
    all_waiting(&driver).await;
    as_shown(&rig, &driver, &run).await;

    // The next entry the run writes is lost: its record says there is one.
    let whole = rig.disk.journal(&run).len();
    let asked = question(&driver, &run).await;
    say(&driver, &run, &asked, Answer::No)
        .await
        .expect("the answer counts");
    super::support::until("the run to go on", async || {
        (rig.disk.journal(&run).len() > whole + 1).then_some(())
    })
    .await;
    all_waiting(&driver).await;
    rig.disk.lose_entry(&run, whole);
    let snapshot = driver.run(&run).await.expect("the run can be read");
    assert!(snapshot.damage.is_some());
}
