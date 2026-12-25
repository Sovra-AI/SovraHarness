//! What a run's journal cannot say and its snapshot does: that it waits its
//! turn, or that the driver has set it aside. And the one sentence a screen
//! shows for where a run stands.

use sovra_core::workflows::{ActedFrom, Answer, Outcome, Overlap, Who};
use sovra_runtime::workflows::{SetAsideWhy, WAITING_ITS_TURN};

use super::support::{Rig, all_waiting, ask, ended, pause, question, say, tell, workflow};

/// Asks, then tells, and lets a second run wait its turn.
fn line() -> Rig {
    let mut definition = workflow("line", vec![ask("ask"), tell("tell")]);
    definition.limits.overlap = Overlap::Queue;
    Rig::with(definition)
}

#[tokio::test]
async fn a_run_that_waits_its_turn_says_so_until_its_turn_comes() {
    let rig = line();
    let (first, second) = {
        let driver = rig.driver().await;
        let first = rig.press(&driver, "line", "press-1").await;
        rig.advance(1_000);
        let second = rig.press(&driver, "line", "press-2").await;
        question(&driver, &first).await;
        all_waiting(&driver).await;

        // The run that is going shows the core's own sentence.
        let going = driver.run(&first).await.unwrap();
        assert!(!going.waiting_its_turn);
        assert_eq!(going.set_aside, None);
        assert_eq!(going.status_words(), "Waiting for an answer.");
        assert_eq!(
            Some(going.status_words()),
            going.view.as_ref().map(|view| view.status.clone())
        );

        // The one behind it reads, by its journal, like a run that has just
        // started. Its snapshot says what it is really doing.
        let behind = driver.run(&second).await.unwrap();
        assert!(behind.waiting_its_turn);
        assert_eq!(behind.view.as_ref().unwrap().status, "Running.");
        assert_eq!(behind.status_words(), WAITING_ITS_TURN);
        assert_eq!(behind.status_words(), "Waiting for its turn.");
        (first, second)
    };

    // It still says so after a restart.
    let driver = rig.driver().await;
    all_waiting(&driver).await;
    let behind = driver.run(&second).await.unwrap();
    assert!(behind.waiting_its_turn);
    assert_eq!(behind.status_words(), "Waiting for its turn.");

    // Its turn comes when the run before it ends, and then it does not.
    let asked = question(&driver, &first).await;
    say(&driver, &first, &asked, Answer::No).await.unwrap();
    let outcome = ended(&driver, &first).await;
    let over = driver.run(&first).await.unwrap();
    assert_eq!(over.status_words(), outcome.words());
    assert_eq!(over.status_words(), "You said no, so it ended.");

    question(&driver, &second).await;
    let now_going = driver.run(&second).await.unwrap();
    assert!(!now_going.waiting_its_turn);
    assert_eq!(now_going.status_words(), "Waiting for an answer.");
}

/// Regression: it said "Waiting for its time." and not which time that is.
#[tokio::test]
async fn a_run_that_waits_for_a_time_says_until_when_on_the_persons_own_clock() {
    let rig = Rig::with(workflow(
        "pause",
        vec![pause("pause", 10 * 60_000), tell("tell")],
    ));
    let driver = rig.driver().await;
    let run = rig.press(&driver, "pause", "press-1").await;
    all_waiting(&driver).await;
    // Noon in UTC, for a person four hours east of it.
    let waiting = driver.run(&run).await.unwrap();
    assert_eq!(
        waiting.status_words(),
        "Waiting until 4 October 2024 at 16:10."
    );
}

#[tokio::test]
async fn a_run_that_is_set_aside_says_why() {
    let rig = Rig::with(workflow("hello", vec![ask("ask"), tell("tell")]));
    let run = {
        let driver = rig.driver().await;
        let run = rig.press(&driver, "hello", "press-1").await;
        question(&driver, &run).await;
        // Carried by this driver, it is not set aside.
        assert_eq!(driver.run(&run).await.unwrap().set_aside, None);
        run
    };

    // Taken over: the older of two drivers says so, and the newer does not.
    {
        let older = rig.driver().await;
        let newer = rig.driver().await;
        all_waiting(&newer).await;
        assert!(
            older
                .stop_run(&run, Who::Me, ActedFrom::ThisComputer)
                .await
                .is_err()
        );
        let lost = older.run(&run).await.unwrap();
        let aside = lost
            .set_aside
            .clone()
            .expect("the older driver set it aside");
        assert_eq!(aside.why, SetAsideWhy::TakenOver);
        assert_eq!(
            lost.status_words(),
            "Another copy of Sovra has taken over this run."
        );
        let kept = newer.run(&run).await.unwrap();
        assert_eq!(kept.set_aside, None);
        assert_eq!(kept.status_words(), "Waiting for an answer.");
    }

    // Its workflow is gone: there is no view to take a sentence from.
    rig.lose_the_workflows();
    {
        let driver = rig.driver().await;
        let adrift = driver.run(&run).await.unwrap();
        assert_eq!(adrift.view, None);
        let aside = adrift.set_aside.clone().expect("it is set aside");
        assert_eq!(aside.why, SetAsideWhy::NoDefinition);
        assert_eq!(
            adrift.status_words(),
            "Sovra no longer has the version of the workflow this run started with."
        );
    }

    // Its journal lost an entry.
    rig.disk.lose_entry(&run, 1);
    let driver = rig.driver().await;
    let hurt = driver.run(&run).await.unwrap();
    let aside = hurt.set_aside.clone().expect("it is set aside");
    assert_eq!(aside.why, SetAsideWhy::Damaged);
    assert_eq!(hurt.status_words(), aside.reason);
    assert!(
        hurt.status_words()
            .starts_with("Part of this run's history is missing"),
        "{}",
        hurt.status_words()
    );
    assert_eq!(hurt.damage, Some(aside.reason));
}

#[tokio::test]
async fn a_run_that_has_ended_says_how() {
    let rig = Rig::with(workflow("hello", vec![tell("tell")]));
    let driver = rig.driver().await;
    let run = rig.press(&driver, "hello", "press-1").await;
    assert_eq!(ended(&driver, &run).await, Outcome::Done);

    let over = driver.run(&run).await.unwrap();
    assert!(!over.waiting_its_turn);
    assert_eq!(over.set_aside, None);
    assert_eq!(over.damage, None);
    assert_eq!(
        over.status_words(),
        "It finished. Every step that should run has run."
    );
}
