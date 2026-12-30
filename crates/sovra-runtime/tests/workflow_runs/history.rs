//! What becomes of the history of a workflow's runs once the workflow is
//! deleted, from the press of **Delete** to the disk, with the real desk.

use sovra_core::Timestamp;
use sovra_core::workflow_desk::{DESK_RECORD, Deleted, DeskRecord};

use super::*;

/// How many runs are kept of `workflow`, tries included.
fn kept(computer: &Computer, workflow: &WorkflowId) -> usize {
    computer.disk.listed(workflow).len()
}

/// Turns the workflow off and deletes it, as a person does.
fn delete(screen: &mut Screen, id: &WorkflowId) {
    let by = PersonAt::ThisComputer;
    for command in [
        DeskCommand::TurnOff {
            id: id.clone(),
            by: by.clone(),
        },
        DeskCommand::Delete { id: id.clone(), by },
    ] {
        screen
            .client
            .send(Command::WorkflowDesk(command))
            .expect("the runtime takes desk commands");
    }
    loop {
        if let Event::WorkflowDesk(DeskEvent::Deleted { id: gone }) = screen.take_one() {
            assert_eq!(gone, *id);
            return;
        }
    }
}

/// Presses **Run**, says yes, and waits until the run is over.
fn run_through(screen: &mut Screen, on: &WorkflowView, press: &str) -> RunId {
    let run = screen.started(on, press);
    let question = screen.question(&run);
    screen.answer(&question, Answer::Yes);
    screen.ended(&run);
    run
}

#[test]
fn deleting_a_workflow_deletes_the_history_of_its_runs_and_of_no_other() {
    let computer = Computer::that_keeps_workflows();
    let mut screen = computer.start();
    let stays = screen.asking_workflow("Evening note");
    let gone = screen.asking_workflow("Morning note");
    run_through(&mut screen, &stays, "press-1");
    let over = run_through(&mut screen, &gone, "press-1");
    let waits = screen.started(&gone, "press-2");
    screen.question(&waits);
    assert_eq!(kept(&computer, &stays.id), 1);
    assert_eq!(kept(&computer, &gone.id), 2);
    let said = computer.script.said();

    delete(&mut screen, &gone.id);
    wait_for("the history to go", || kept(&computer, &gone.id) == 0);
    screen.quiet();
    screen.until("the question to leave the screen", |screen| {
        screen.runs.questions.is_empty().then_some(())
    });
    assert_eq!(kept(&computer, &stays.id), 1);
    assert_eq!(computer.script.said(), said, "nothing more was done");
    // The events that started its runs stay used.
    for (press, run) in [("press-1", over), ("press-2", waits)] {
        assert_eq!(computer.disk.used_by(&gone.id, press), Some(run));
    }
    screen.close();
}

/// Sovra closes after the delete and before the history has gone. It knows
/// from the workflow's own record, at the next start, what is left to do.
#[test]
fn a_history_that_was_not_removed_in_time_goes_at_the_next_start() {
    let computer = Computer::that_keeps_workflows();
    let mut screen = computer.start();
    let gone = screen.asking_workflow("Morning note");
    run_through(&mut screen, &gone, "press-1");
    computer.disk.break_forgetting(true);
    delete(&mut screen, &gone.id);
    screen.close();
    assert_eq!(kept(&computer, &gone.id), 1);

    computer.disk.break_forgetting(false);
    let screen = computer.start();
    wait_for("the history to go", || kept(&computer, &gone.id) == 0);
    screen.close();
}

/// Sovra closed between writing down that a workflow was deleted and deleting
/// it. The workflow is still here, so its history is too.
#[test]
fn a_workflow_that_is_still_here_keeps_its_history_whatever_its_record_says() {
    let computer = Computer::that_keeps_workflows();
    let mut screen = computer.start();
    let stays = screen.asking_workflow("Evening note");
    let gone = screen.asking_workflow("Morning note");
    for view in [&stays, &gone] {
        run_through(&mut screen, view, "press-1");
    }
    screen.close();
    let (_, saved) = computer.saved.as_ref().expect("workflows are kept");
    let clock = tokio::runtime::Builder::new_current_thread()
        .build()
        .expect("a place to wait");
    clock.block_on(async {
        let json = saved.record(DESK_RECORD, stays.id.as_str()).await.unwrap();
        let mut record = DeskRecord::from_json(&json.unwrap()).unwrap();
        record.deleted = Some(Deleted {
            by: Some(PersonAt::ThisComputer),
            at: Timestamp(1),
        });
        record.revision += 1;
        let row = record.row(&stays.id).unwrap();
        saved.save_record(&row, row.revision - 1).await.unwrap();
    });

    let mut screen = computer.start();
    // The one that was made first is looked at first, so by the time the
    // other's history has gone this one's was let be.
    assert!(stays.id < gone.id);
    delete(&mut screen, &gone.id);
    wait_for("the other history to go", || kept(&computer, &gone.id) == 0);
    assert_eq!(kept(&computer, &stays.id), 1);
    screen.close();
}
