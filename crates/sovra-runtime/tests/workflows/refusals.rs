//! What the gate refuses whatever anyone allows: a call that leaves this
//! computer for anywhere but a connected app, and an action no runner offers.
//! The step is written down, then refused, and no runner ever hears of it.
//! What it refuses of a connected app is in `workflow_runs/connected.rs`.

use sovra_core::workflows::{Answer, Outcome, RunEvent, StepId};

use super::support::{
    CrashPoint, Life, Rig, act, ask, ended, kinds, question, read, say, tell, text, workflow,
};

const LEAVES: &str = "Only an app that is connected under Connections can be reached from a workflow, and this step \
     reaches something else.";

#[tokio::test]
async fn a_step_that_leaves_this_computer_is_refused_and_no_runner_is_called() {
    // The runner offers "web.fetch": it is refused for where it goes.
    let rig = Rig::with(workflow(
        "fetches",
        vec![
            read(),
            act("fetch", "web.fetch", [("address", text("example.org"))]),
            tell("tell"),
        ],
    ));
    let driver = rig.driver().await;
    let run = rig.press(&driver, "fetches", "press-1").await;

    assert_eq!(
        ended(&driver, &run).await,
        Outcome::RefusedByGate {
            step: StepId::from("fetch"),
            reason: LEAVES.to_owned(),
        }
    );
    let events = rig.disk.events(&run);
    // Planned first, then refused: the journal shows what was not allowed.
    assert_eq!(
        kinds(&events),
        [
            "started",
            "planned",
            "finished-step",
            "planned",
            "refused",
            "ended"
        ]
    );
    assert!(events.iter().any(|event| matches!(
        event,
        RunEvent::StepPlanned(planned) if planned.step.as_str() == "fetch" && planned.leaves_computer
    )));
    // Only the read before it ever reached the runner, and nothing after it.
    assert_eq!(rig.world.calls_of("web.fetch"), []);
    assert_eq!(rig.world.calls_of("test.tell"), []);
    assert_eq!(rig.world.calls().len(), 1);
    assert_eq!(rig.world.asked(), []);
}

#[tokio::test]
async fn an_action_no_runner_offers_is_refused_and_no_runner_is_called() {
    let rig = Rig::with(workflow(
        "ghost",
        vec![act("ghost", "test.ghost", [("message", text("Boo"))])],
    ));
    let driver = rig.driver().await;
    let run = rig.press(&driver, "ghost", "press-1").await;

    let outcome = ended(&driver, &run).await;
    assert_eq!(
        outcome,
        Outcome::RefusedByGate {
            step: StepId::from("ghost"),
            reason: "This version of Sovra has nothing that can carry out this step.".to_owned(),
        }
    );
    assert_eq!(
        outcome.words(),
        "It ended because a step was not allowed. This version of Sovra has nothing that can \
         carry out this step."
    );
    assert_eq!(
        kinds(&rig.disk.events(&run)),
        ["started", "planned", "refused", "ended"]
    );
    assert_eq!(rig.world.calls(), []);
    assert_eq!(rig.world.asked(), []);
}

/// Sovra dies between writing the step down and refusing it. The next driver
/// knows no runner was called for it, so it refuses it too, and neither calls
/// a runner nor asks one, nor asks a person whether it happened.
#[tokio::test]
async fn a_refusal_cut_short_by_a_restart_is_still_a_refusal() {
    let rig = Rig::with(workflow(
        "fetches",
        vec![act(
            "fetch",
            "web.fetch",
            [("address", text("example.org"))],
        )],
    ));
    // Two entries: started, and the step planned.
    let life = Life::until(CrashPoint::AfterWrite(2));
    let run = {
        let driver = rig.driver_for(&life).await;
        let run = rig.press(&driver, "fetches", "press-1").await;
        life.died().await;
        run
    };
    assert_eq!(kinds(&rig.disk.events(&run)), ["started", "planned"]);

    let driver = rig.driver().await;
    assert_eq!(
        ended(&driver, &run).await,
        Outcome::RefusedByGate {
            step: StepId::from("fetch"),
            reason: LEAVES.to_owned(),
        }
    );
    // A look-up is safe to plan again, and the second try is refused as the
    // first would have been.
    assert_eq!(
        kinds(&rig.disk.events(&run)),
        [
            "started", "planned", "resumed", "planned", "refused", "ended"
        ]
    );
    assert_eq!(rig.world.calls(), []);
    assert_eq!(rig.world.asked(), []);
    assert_eq!(driver.open_questions().await.unwrap(), []);
}

/// The same, for a step that cannot be put back. Left alone, a try of such a
/// step that was cut off is asked about: "Sovra cannot tell whether this
/// happened". Here Sovra can tell, because it refuses the call before any
/// runner hears of it.
#[tokio::test]
async fn a_refused_send_cut_short_by_a_restart_is_not_asked_about() {
    let rig = Rig::with(workflow(
        "mails",
        vec![
            ask("ask"),
            act("send", "mail.send", [("text", text("Hello"))]),
        ],
    ));
    // Four entries: started, asked, answered, and the send planned.
    let life = Life::until(CrashPoint::AfterWrite(4));
    let run = {
        let driver = rig.driver_for(&life).await;
        let run = rig.press(&driver, "mails", "press-1").await;
        let asked = question(&driver, &run).await;
        tokio::select! {
            () = life.died() => {}
            _ = say(&driver, &run, &asked, Answer::Yes) => life.died().await,
        }
        run
    };
    assert_eq!(
        kinds(&rig.disk.events(&run)),
        ["started", "asked", "answered", "planned"]
    );

    let driver = rig.driver().await;
    assert_eq!(
        ended(&driver, &run).await,
        Outcome::RefusedByGate {
            step: StepId::from("send"),
            reason: LEAVES.to_owned(),
        }
    );
    assert_eq!(
        kinds(&rig.disk.events(&run)),
        [
            "started", "asked", "answered", "planned", "resumed", "refused", "ended"
        ]
    );
    assert_eq!(rig.world.calls(), []);
    assert_eq!(rig.world.asked(), []);
    assert_eq!(driver.open_questions().await.unwrap(), []);
}
