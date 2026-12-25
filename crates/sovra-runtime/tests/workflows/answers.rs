//! Answers the core refuses are refused by the driver in the core's words,
//! with nothing written for them and no step run because of them.

use sovra_core::group::ContentHash;
use sovra_core::workflows::{
    ActedFrom, Answer, Choice, Outcome, RunId, StepId, WaitId, Who, WorkflowError,
};
use sovra_runtime::workflows::{DriverError, WorkflowDriver};

use super::support::{
    Cue, MINUTE, Rig, all_waiting, ask, ended, kinds, question, say, tell, until, workflow,
};

fn refused(why: WorkflowError) -> Result<(), DriverError> {
    Err(DriverError::Workflow(why))
}

/// A run of "asks, then tells" that waits on its question.
async fn waiting_run(rig: &Rig, driver: &WorkflowDriver) -> RunId {
    let run = rig.press(driver, "asks", "press-1").await;
    question(driver, &run).await;
    all_waiting(driver).await;
    run
}

fn asks() -> Rig {
    Rig::with(workflow("asks", vec![ask("ask"), tell("tell")]))
}

#[tokio::test]
async fn an_answer_to_another_question_is_refused() {
    let rig = asks();
    let driver = rig.driver().await;
    let run = waiting_run(&rig, &driver).await;
    let asked = question(&driver, &run).await;

    // The hash of something else the person might have been shown.
    let other = ContentHash::of(b"another question");
    assert_eq!(
        driver
            .answer(
                &run,
                asked.wait.clone(),
                Who::Me,
                ActedFrom::ThisComputer,
                Answer::Yes,
                other
            )
            .await,
        refused(WorkflowError::ContentChanged)
    );
    // A question this run never asked.
    let nowhere = WaitId::question(&StepId::from("nowhere"), 1);
    assert_eq!(
        driver
            .answer(
                &run,
                nowhere,
                Who::Me,
                ActedFrom::ThisComputer,
                Answer::Yes,
                asked.content
            )
            .await,
        refused(WorkflowError::UnknownWait)
    );
    // An answer that does not fit a yes-or-no question.
    let decision = Answer::Decision {
        choice: Choice::TryAgain,
    };
    assert_eq!(
        say(&driver, &run, &asked, decision).await,
        refused(WorkflowError::AnswerDoesNotFit)
    );

    all_waiting(&driver).await;
    assert_eq!(kinds(&rig.disk.events(&run)), ["started", "asked"]);
    assert_eq!(rig.world.calls(), []);
    // The question is still open, and a real answer still works.
    say(&driver, &run, &asked, Answer::Yes).await.unwrap();
    assert_eq!(ended(&driver, &run).await, Outcome::Done);
}

#[tokio::test]
async fn an_answer_from_someone_who_may_not_answer_is_refused() {
    let rig = asks();
    let driver = rig.driver().await;
    let run = waiting_run(&rig, &driver).await;
    let asked = question(&driver, &run).await;

    let sam = Who::Person {
        name: "Sam".to_owned(),
    };
    assert_eq!(
        driver
            .answer(
                &run,
                asked.wait.clone(),
                sam,
                ActedFrom::ThisComputer,
                Answer::Yes,
                asked.content
            )
            .await,
        refused(WorkflowError::NotAllowedToAnswer)
    );
    all_waiting(&driver).await;
    assert_eq!(kinds(&rig.disk.events(&run)), ["started", "asked"]);
    assert_eq!(rig.world.calls(), []);
}

#[tokio::test]
async fn a_late_answer_is_refused_and_silence_stays_a_no() {
    let rig = asks();
    let driver = rig.driver().await;
    let run = waiting_run(&rig, &driver).await;
    let asked = question(&driver, &run).await;

    // The time is up, and nobody has rung the timer yet.
    rig.advance(10 * MINUTE);
    assert_eq!(
        say(&driver, &run, &asked, Answer::Yes).await,
        refused(WorkflowError::QuestionExpired)
    );
    assert_eq!(
        ended(&driver, &run).await,
        Outcome::NobodyAnswered {
            step: StepId::from("ask")
        }
    );
    assert_eq!(
        kinds(&rig.disk.events(&run)),
        ["started", "asked", "expired", "ended"]
    );
    assert_eq!(rig.world.calls(), []);
}

#[tokio::test]
async fn a_second_answer_is_refused_and_the_first_stands() {
    let rig = asks();
    // The step after the question is held, so the run is still going when
    // the second answer arrives.
    rig.world.cue("test.tell", [Cue::Hold]);
    let driver = rig.driver().await;
    let run = waiting_run(&rig, &driver).await;
    let asked = question(&driver, &run).await;

    say(&driver, &run, &asked, Answer::Yes).await.unwrap();
    until("the step to be called", async || {
        (rig.world.calls_of("test.tell").len() == 1).then_some(())
    })
    .await;
    assert_eq!(
        say(&driver, &run, &asked, Answer::No).await,
        refused(WorkflowError::AlreadyAnswered)
    );
    assert_eq!(
        kinds(&rig.disk.events(&run)),
        ["started", "asked", "answered", "planned"]
    );

    rig.world.let_go();
    assert_eq!(ended(&driver, &run).await, Outcome::Done);
    assert_eq!(rig.world.calls_of("test.tell").len(), 1);
    // Once the run is over, an answer has nowhere to go.
    assert_eq!(
        say(&driver, &run, &asked, Answer::Yes).await,
        refused(WorkflowError::RunFinished)
    );
}

#[tokio::test]
async fn an_answer_for_a_run_nobody_has_heard_of_is_refused() {
    let rig = asks();
    let driver = rig.driver().await;
    let run = waiting_run(&rig, &driver).await;
    let asked = question(&driver, &run).await;

    let nobody = RunId::from("run-nobody");
    assert_eq!(
        say(&driver, &nobody, &asked, Answer::Yes).await,
        refused(WorkflowError::NotFound("run-nobody".to_owned()))
    );
    assert_eq!(
        driver
            .stop_run(&nobody, Who::Me, ActedFrom::ThisComputer)
            .await,
        refused(WorkflowError::NotFound("run-nobody".to_owned()))
    );
    all_waiting(&driver).await;
    assert_eq!(kinds(&rig.disk.events(&run)), ["started", "asked"]);
}
