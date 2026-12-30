//! A step of a workflow that uses a program on this computer: the same runner and the
//! same rules as for a web address.

use std::collections::BTreeMap;

use sovra_core::Timestamp;
use sovra_core::group::ContentHash;
use sovra_core::workflows::{
    ActionCall, ActionOutcome, ActionRunner as _, EffectClass, RepeatKey, RunId, WorkflowId,
    connected_name, connected_result,
};

use super::*;
use crate::workflow_actions::ConnectedRunner;
use crate::workflows::WorkflowClock;

/// [`FAKE_SERVER`] with a tool that says it only looks, and one that ends the program in
/// the middle of its work.
pub(super) fn notes_program() -> String {
    let looks = FAKE_SERVER.replace(
        r#""name":"echo","#,
        r#""name":"echo","annotations":{"readOnlyHint":true},"#,
    );
    let program = looks.replace(
        r#"    *'"method":"tools/call"'*)"#,
        "    *'\"name\":\"wipe\"'*) exit 0 ;;\n    *'\"method\":\"tools/call\"'*)",
    );
    assert_ne!(
        program, looks,
        "the program has the case it is given another of"
    );
    program
}

pub(super) fn step(service: &str, tool: &str, class: EffectClass, number: u8) -> ActionCall {
    ActionCall {
        run: RunId::from("run-1"),
        workflow: WorkflowId::from("notes"),
        action: connected_name(service, tool),
        connection: None,
        inputs: BTreeMap::new(),
        key: RepeatKey(ContentHash([number; 32])),
        deadline: Timestamp(crate::now().0 + 20_000),
        class,
        leaves_computer: true,
        trial: false,
        asked_about: None,
        chat: None,
        said: Vec::new(),
    }
}

pub(super) fn not_done(outcome: ActionOutcome) -> String {
    match outcome {
        ActionOutcome::DidNotHappen { reason } => reason,
        other => panic!("it may not be done: {other:?}"),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_step_uses_a_program_on_this_computer_like_any_other_app() {
    let fixture = fixture_in(temp_dir("steps"));
    let args = vec!["-c".to_owned(), notes_program()];
    let id = program_id_for("sh", &args);
    fixture.runtime.handle(McpCommand::AddProgram {
        name: "Notes".into(),
        command: "sh".into(),
        args,
        env: vec![("TEST_TOKEN".into(), "tea".into())],
        working_dir: None,
    });
    fixture
        .service_where(&id, |s| s.phase == McpPhase::NeedsApproval)
        .await;
    let runner = ConnectedRunner::new(
        fixture.runtime.caller(),
        fixture.runtime.workflow_actions(),
        WorkflowClock::new(crate::now, |now| now),
    );
    let look = |number| step(&id, "echo", EffectClass::Reads, number);

    // A program nobody said yes to is not started by a workflow.
    let why = not_done(runner.carry_out(&look(1)).await);
    assert!(why.contains("waits for your yes"), "{why}");

    fixture
        .runtime
        .handle(McpCommand::Approve { id: id.clone() });
    let mut service = fixture
        .service_where(&id, |s| s.phase == McpPhase::Connected)
        .await;
    // Connected, and still closed to workflows until the person opens it.
    let why = not_done(runner.carry_out(&look(2)).await);
    assert!(why.contains("Notes"), "{why}");

    service.let_workflows(true, true);
    fixture.runtime.handle(McpCommand::LetWorkflows {
        id: id.clone(),
        access: service.workflows,
    });
    fixture
        .service_where(&id, |s| s.workflows.look && s.workflows.change)
        .await;
    let answered = ActionOutcome::Happened {
        result: connected_result("echoed:tea"),
    };
    assert_eq!(runner.carry_out(&look(3)).await, answered);

    // It was told to do something and ended: nobody can say whether it did.
    let wiped = runner
        .carry_out(&step(&id, "wipe", EffectClass::Final, 4))
        .await;
    assert_eq!(
        wiped,
        ActionOutcome::CannotTell {
            reason: "Sovra sent this to Notes and heard nothing back.".into()
        }
    );

    // It is not running now. A step that needs it starts it.
    assert_eq!(runner.carry_out(&look(5)).await, answered);
}
