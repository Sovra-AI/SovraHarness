//! A run whose journal lost or changed an entry is listed as damaged and left
//! exactly as it is: never carried on, never written to.

use sovra_core::workflows::{ActedFrom, Answer, JournalEntry, RunId, Who, WorkflowId};
use sovra_runtime::workflows::{DriverError, SetAsideWhy};

use super::support::{
    DAY, Rig, all_waiting, ask, ended, question, read, say, tell, tell_the_total, workflow,
};

/// Two runs that wait on a question: one to damage, and one to show that the
/// other is still carried on. Gives back the damaged-to-be run, its journal
/// and the healthy run.
async fn two_waiting_runs(rig: &Rig) -> (RunId, Vec<JournalEntry>, RunId) {
    rig.keep(workflow(
        "hurt",
        vec![read(), tell_the_total("tell"), ask("ask"), tell("after")],
    ));
    rig.keep(workflow("well", vec![ask("ask"), tell("after")]));
    let driver = rig.driver().await;
    let hurt = rig.press(&driver, "hurt", "press-1").await;
    let well = rig.press(&driver, "well", "press-1").await;
    question(&driver, &hurt).await;
    question(&driver, &well).await;
    all_waiting(&driver).await;
    (hurt.clone(), rig.disk.journal(&hurt), well)
}

/// What must hold of a damaged run on a new driver, whatever the damage.
async fn is_set_aside_and_left_alone(rig: &Rig, hurt: &RunId, well: &RunId, expect: &str) {
    let as_found = rig.disk.journal(hurt);
    let calls_before = rig.world.calls().len();
    let driver = rig.driver().await;
    all_waiting(&driver).await;

    // Listed, with the reason in words a person can read.
    let report = driver.report().await.expect("the driver answers");
    assert_eq!(report.set_aside.len(), 1);
    let listed = &report.set_aside[0];
    assert_eq!(listed.run, *hurt);
    assert_eq!(listed.workflow, WorkflowId::from("hurt"));
    assert_eq!(listed.why, SetAsideWhy::Damaged);
    assert!(listed.reason.contains(expect), "{}", listed.reason);
    assert!(
        listed
            .reason
            .ends_with("Sovra does nothing more with this run.")
    );
    // Read back, it says so too.
    let snapshot = driver.run(hurt).await.expect("the run can be read");
    assert!(snapshot.damage.is_some());

    // An answer and a stop are both turned away.
    let asked = question(&driver, hurt).await;
    let turned_away = say(&driver, hurt, &asked, Answer::Yes).await;
    assert!(
        matches!(
            turned_away,
            Err(DriverError::SetAside {
                why: SetAsideWhy::Damaged,
                ..
            })
        ),
        "{turned_away:?}"
    );
    assert!(matches!(
        driver
            .stop_run(hurt, Who::Me, ActedFrom::ThisComputer)
            .await,
        Err(DriverError::SetAside { .. })
    ));
    // Every time it was waiting for comes and goes.
    rig.advance(3 * DAY);
    driver.look_at_timers().await.expect("the driver answers");

    // The healthy run beside it is carried on as ever: its time ran out.
    ended(&driver, well).await;
    all_waiting(&driver).await;
    // Not one entry was added to the damaged run, and no step of it ran.
    assert_eq!(rig.disk.journal(hurt), as_found);
    assert_eq!(rig.world.calls().len(), calls_before);
    let report = driver.report().await.expect("the driver answers");
    assert_eq!(report.set_aside.len(), 1);
}

#[tokio::test]
async fn a_journal_that_lost_an_entry_is_listed_as_damaged_and_not_driven() {
    let rig = Rig::new();
    let (hurt, whole, well) = two_waiting_runs(&rig).await;
    assert_eq!(whole.len(), 6);
    rig.disk.lose_entry(&hurt, 2);
    is_set_aside_and_left_alone(&rig, &hurt, &well, "history is missing").await;
}

#[tokio::test]
async fn a_journal_cut_short_at_its_end_is_listed_as_damaged_and_not_driven() {
    let rig = Rig::new();
    let (hurt, whole, well) = two_waiting_runs(&rig).await;
    // The last entry is the question: without it, the run would ask again.
    rig.disk.lose_entry(&hurt, whole.len() - 1);
    is_set_aside_and_left_alone(&rig, &hurt, &well, "does not match its record").await;
}

#[tokio::test]
async fn a_journal_with_a_changed_entry_is_listed_as_damaged_and_not_driven() {
    let rig = Rig::new();
    let (hurt, _, well) = two_waiting_runs(&rig).await;
    rig.disk.change_entry(&hurt, 2);
    is_set_aside_and_left_alone(&rig, &hurt, &well, "does not hold together").await;
}

#[tokio::test]
async fn a_journal_whose_last_entry_was_changed_is_listed_as_damaged_and_not_driven() {
    let rig = Rig::new();
    let (hurt, whole, well) = two_waiting_runs(&rig).await;
    rig.disk.change_entry(&hurt, whole.len() - 1);
    is_set_aside_and_left_alone(&rig, &hurt, &well, "does not hold together").await;
}

/// A damaged run must not keep its workflow from ever running again.
#[tokio::test]
async fn a_damaged_run_does_not_hold_up_its_workflow() {
    let rig = Rig::new();
    let (hurt, _, _) = two_waiting_runs(&rig).await;
    rig.disk.lose_entry(&hurt, 1);

    let driver = rig.driver().await;
    let fresh = rig.press(&driver, "hurt", "press-2").await;
    assert_ne!(fresh, hurt);
    question(&driver, &fresh).await;
}
