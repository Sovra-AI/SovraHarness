//! A question about a step that works on a file is asked once the file has
//! been looked at. What was found is in the question, and the step is handed
//! it with the yes.

use sovra_core::workflows::{
    ActedFrom, Answer, Choice, Definition, FileSeen, FilesSeen, Outcome, RunEvent, StopReason, Who,
};

use super::support::{
    Cue, MINUTE, Rig, act, ask, ended, kinds, question, say, tell, text, until, workflow,
};

/// The files of a step whose file had this content.
fn found(mark: &str) -> FilesSeen {
    FilesSeen {
        file: Some(FileSeen::There {
            mark: mark.to_owned(),
        }),
        replaces: None,
    }
}

/// Asks, then does the one thing here that works on a file.
fn asks_and_saves() -> Definition {
    workflow(
        "saves",
        vec![
            ask("ask"),
            act("save", "test.save", [("text", text("Paid"))]),
        ],
    )
}

fn rig_that_finds(files: FilesSeen) -> Rig {
    let rig = Rig::with(asks_and_saves());
    rig.world.finds("test.save", files);
    rig
}

#[tokio::test]
async fn a_yes_carries_what_was_in_the_file_to_the_step() {
    let rig = rig_that_finds(found("first"));
    let driver = rig.driver().await;
    let run = rig.press(&driver, "saves", "press-1").await;
    let asked = question(&driver, &run).await;
    assert_eq!(asked.files, Some(found("first")));
    // It was looked at once, and nothing was done meanwhile.
    assert_eq!(rig.world.looks(), ["test.save"]);
    assert_eq!(rig.world.calls(), []);

    // What is in the file now is for the runner to find out. It is told what
    // the person was asked about, after a restart too.
    rig.world.finds("test.save", found("second"));
    drop(driver);
    let driver = rig.driver().await;
    say(&driver, &run, &asked, Answer::Yes).await.unwrap();
    assert_eq!(ended(&driver, &run).await, Outcome::Done);
    let calls = rig.world.calls_of("test.save");
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].asked_about, Some(found("first")));
    assert_eq!(rig.world.looks(), ["test.save"]);
}

#[tokio::test]
async fn trying_again_is_a_yes_to_the_file_as_it_is_then() {
    let rig = rig_that_finds(found("first"));
    rig.world.cue("test.save", [Cue::Refuse]);
    let driver = rig.driver().await;
    let run = rig.press(&driver, "saves", "press-1").await;
    let asked = question(&driver, &run).await;
    rig.world.finds("test.save", found("second"));
    say(&driver, &run, &asked, Answer::Yes).await.unwrap();

    let trouble = until("the run to say the step did not work", async || {
        let open = driver.open_questions().await.unwrap();
        open.into_iter()
            .map(|open| open.wait)
            .find(|wait| wait.wait != asked.wait)
    })
    .await;
    assert_eq!(trouble.files, Some(found("second")));
    let again = Answer::Decision {
        choice: Choice::TryAgain,
    };
    say(&driver, &run, &trouble, again).await.unwrap();
    assert_eq!(ended(&driver, &run).await, Outcome::Done);
    let held_to: Vec<_> = rig
        .world
        .calls_of("test.save")
        .into_iter()
        .map(|call| call.asked_about)
        .collect();
    assert_eq!(held_to, [Some(found("first")), Some(found("second"))]);
}

#[tokio::test]
async fn a_question_about_anything_else_is_asked_as_it_always_was() {
    let rig = Rig::with(workflow("tells", vec![ask("ask"), tell("tell")]));
    // A look at a file would never end.
    rig.world.hold_looks(true);
    let driver = rig.driver().await;
    let run = rig.press(&driver, "tells", "press-1").await;
    let asked = question(&driver, &run).await;
    assert_eq!(asked.files, None);
    say(&driver, &run, &asked, Answer::Yes).await.unwrap();
    assert_eq!(ended(&driver, &run).await, Outcome::Done);
    assert_eq!(rig.world.calls_of("test.tell")[0].asked_about, None);
}

#[tokio::test]
async fn a_long_look_takes_none_of_the_time_there_is_to_answer() {
    let rig = rig_that_finds(found("first"));
    rig.world.hold_looks(true);
    let driver = rig.driver().await;
    let run = rig.press(&driver, "saves", "press-1").await;
    until("the file to be looked at", async || {
        (rig.world.looks().len() == 1).then_some(())
    })
    .await;
    // Nothing is asked before the look is over.
    assert_eq!(kinds(&rig.disk.events(&run)), ["started"]);
    rig.advance(MINUTE / 2);
    rig.world.let_go_of_a_look();
    let asked = question(&driver, &run).await;
    assert_eq!(asked.files, Some(found("first")));
    assert_eq!(
        asked.expires_at().map(|at| at.0),
        Some(rig.now().0 + 10 * MINUTE)
    );
}

#[tokio::test]
async fn a_look_that_takes_longer_than_the_step_may_is_given_up() {
    let rig = rig_that_finds(found("first"));
    rig.world.hold_looks(true);
    let driver = rig.driver().await;
    let run = rig.press(&driver, "saves", "press-1").await;
    until("the file to be looked at", async || {
        (rig.world.looks().len() == 1).then_some(())
    })
    .await;
    // A new workflow gives each step a minute.
    rig.advance(MINUTE);
    let asked = question(&driver, &run).await;
    assert_eq!(asked.files, Some(FilesSeen::NOT_READ));
    say(&driver, &run, &asked, Answer::Yes).await.unwrap();
    assert_eq!(ended(&driver, &run).await, Outcome::Done);
    assert_eq!(
        rig.world.calls_of("test.save")[0].asked_about,
        Some(FilesSeen::NOT_READ)
    );
}

#[tokio::test]
async fn a_stop_does_not_wait_for_a_look_and_nothing_is_asked() {
    let rig = rig_that_finds(found("first"));
    rig.world.hold_looks(true);
    let driver = rig.driver().await;
    let run = rig.press(&driver, "saves", "press-1").await;
    until("the file to be looked at", async || {
        (rig.world.looks().len() == 1).then_some(())
    })
    .await;
    driver
        .stop_run(&run, Who::Me, ActedFrom::ThisComputer)
        .await
        .unwrap();
    assert_eq!(
        ended(&driver, &run).await,
        Outcome::Stopped {
            why: StopReason::ByPerson {
                by: Who::Me,
                from: ActedFrom::ThisComputer,
            },
        }
    );
    assert_eq!(
        kinds(&rig.disk.events(&run)),
        ["started", "stopped", "ended"]
    );
    assert_eq!(rig.world.calls(), []);
}

#[tokio::test]
async fn sovra_closed_during_a_look_looks_again_and_then_asks() {
    let rig = rig_that_finds(found("first"));
    rig.world.hold_looks(true);
    let driver = rig.driver().await;
    let run = rig.press(&driver, "saves", "press-1").await;
    until("the file to be looked at", async || {
        (rig.world.looks().len() == 1).then_some(())
    })
    .await;
    drop(driver);
    rig.world.hold_looks(false);
    rig.world.finds("test.save", found("second"));

    let driver = rig.driver().await;
    let asked = question(&driver, &run).await;
    assert_eq!(asked.files, Some(found("second")));
    let questions = rig
        .disk
        .events(&run)
        .iter()
        .filter(|event| matches!(event, RunEvent::WaitOpened(_)))
        .count();
    assert_eq!(questions, 1);
}

#[tokio::test]
async fn a_try_has_no_file_looked_at() {
    let rig = rig_that_finds(found("first"));
    let driver = rig.driver().await;
    let run = rig.try_it(&driver, "saves", "try-1").await;
    let asked = question(&driver, &run).await;
    assert_eq!(asked.files, None);
    assert_eq!(rig.world.looks(), Vec::<String>::new());
}
