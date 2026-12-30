//! Connected apps and local encryption. A workflow's step goes to an app the same way
//! as a chat's call, so it finds the app as soon as Sovra is unlocked, also when Sovra
//! was started locked and nobody has opened a window since. What is kept about an app is
//! encrypted, and a list that could not be read is never taken for an empty one.

use sovra_core::SharedVaultCipher;
use sovra_core::vault::is_encrypted_blob;
use sovra_core::workflows::{ActionOutcome, ActionRunner as _, EffectClass, connected_result};
use sovra_providers::vault::AesGcmVaultCipher;

use super::program_steps::{not_done, step};
use super::*;
use crate::workflow_actions::ConnectedRunner;
use crate::workflows::WorkflowClock;

fn fixture_with(dir: PathBuf, vault: &SharedVaultCipher) -> Fixture {
    let (events_tx, events) = async_channel::unbounded();
    let runtime = McpRuntime::start_with_vault(
        None,
        Some(dir.join("services.json")),
        None,
        None,
        events_tx,
        &tokio::runtime::Handle::current(),
        vault.clone(),
    );
    Fixture {
        runtime,
        events,
        dir,
    }
}

fn runner(fixture: &Fixture) -> ConnectedRunner {
    ConnectedRunner::new(
        fixture.runtime.caller(),
        fixture.runtime.workflow_actions(),
        WorkflowClock::new(crate::now, |now| now),
    )
}

fn key() -> Arc<AesGcmVaultCipher> {
    Arc::new(AesGcmVaultCipher::new([7; 32]))
}

#[tokio::test(flavor = "multi_thread")]
async fn a_step_finds_its_app_once_a_sovra_that_started_locked_is_unlocked() {
    let dir = temp_dir("locked");
    // Both have this folder, which goes when they do, at the end.
    let mut fixture = fixture_with(dir.clone(), &SharedVaultCipher::unlocked(key()));
    let args = vec!["-c".to_owned(), program_steps::notes_program()];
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
    fixture
        .runtime
        .handle(McpCommand::Approve { id: id.clone() });
    let mut service = fixture
        .service_where(&id, |s| s.phase == McpPhase::Connected)
        .await;
    service.let_workflows(true, true);
    fixture.runtime.handle(McpCommand::LetWorkflows {
        id: id.clone(),
        access: service.workflows,
    });
    fixture
        .service_where(&id, |s| s.workflows.look && s.workflows.change)
        .await;
    let look = |number| step(&id, "echo", EffectClass::Reads, number);
    let answered = ActionOutcome::Happened {
        result: connected_result("echoed:tea"),
    };
    assert_eq!(runner(&fixture).carry_out(&look(1)).await, answered);
    fixture.runtime.stop().await;

    // Neither what is connected nor what it offers can be read.
    let kept = || {
        ["services.json", "services-offered.json"]
            .map(|name| std::fs::read(dir.join(name)).expect("it is kept"))
    };
    let before = kept();
    for file in &before {
        assert!(is_encrypted_blob(file));
    }

    // Started again, and locked.
    let vault = SharedVaultCipher::locked();
    let mut again = fixture_with(dir.clone(), &vault);
    again.runtime.begin();
    let unlocked = again.runtime.unlocked();
    let why = not_done(runner(&again).carry_out(&look(2)).await);
    assert!(!why.is_empty());
    // Asking for the list, or changing something in it, does not save an empty one.
    again.runtime.handle(McpCommand::Load);
    again.runtime.handle(McpCommand::Remove { id: id.clone() });
    not_done(runner(&again).carry_out(&look(3)).await);
    assert!(kept() == before, "a list that was never read was written over");

    // Unlocked: nothing else happens, and the step finds its app, as open to workflows
    // as the person left it.
    vault.unlock(key());
    unlocked();
    assert_eq!(runner(&again).carry_out(&look(4)).await, answered);
    // One that needs the person's yes in a chat is asked about in a workflow too: it is
    // in no doubt what kind of call it is.
    let actions = again.runtime.workflow_actions().now();
    let wipe = actions
        .get(&sovra_core::workflows::connected_name(&id, "wipe"))
        .expect("the other tool is known too");
    assert_eq!(wipe.facts().class, EffectClass::Final);
    again.runtime.stop().await;
}
