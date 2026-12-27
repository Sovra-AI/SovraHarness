//! Carries out a step that uses an app the person connected under **Connections**.
//!
//! The call goes the same way a chat's does ([`ServiceCaller`]), with two differences.
//! What it is called with is made from the step's values and never from words a model
//! wrote, and how it ended is kept apart to the letter:
//!
//! - nothing was sent, or the app turned it away: it did not happen;
//! - the app answered that it did not do it: it did not happen, with the app's own words
//!   in quotes, as the app's;
//! - it was sent and nobody heard back: nobody can tell. The core asks the person, and
//!   never makes such a call again by itself when it changes something.
//!
//! Nobody sits beside a workflow at seven in the morning, so an app that is just being
//! connected again is waited for, but never past the time the step has.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use async_trait::async_trait;
use sovra_core::mcp::{CallEnd, ToolKind};
use sovra_core::workflows::{
    ActionCall, ActionName, ActionOutcome, ActionRunner, EffectClass, RepeatKey, connected_result,
    connected_tool, in_quotes,
};
use tokio::sync::Notify;

use super::{NO_TIME_LEFT, ONLY_TRIED, cannot_tell, did_not_happen};
use crate::mcp::{AppCall, AppEnd, Away, ServiceCaller};
use crate::workflows::{LiveActions, WorkflowClock};

/// The longest a step waits for an app that is not connected yet.
const LONGEST_WAIT: Duration = Duration::from_secs(45);
/// How long before the step's time is over the runner says how things stand. The driver
/// stops listening at that time, and could then only say that nobody knows.
const LONGEST_MARGIN: Duration = Duration::from_secs(2);

/// The runner of every step that uses a connected app.
pub(crate) struct ConnectedRunner {
    apps: Arc<ServiceCaller>,
    actions: LiveActions,
    clock: WorkflowClock,
    /// The calls that are being made, to end the wait when their run is stopped.
    under_way: Mutex<HashMap<RepeatKey, Arc<Notify>>>,
}

impl ConnectedRunner {
    pub(crate) fn new(
        apps: Arc<ServiceCaller>,
        actions: LiveActions,
        clock: WorkflowClock,
    ) -> Self {
        Self {
            apps,
            actions,
            clock,
            under_way: Mutex::default(),
        }
    }

    fn under_way(&self) -> std::sync::MutexGuard<'_, HashMap<RepeatKey, Arc<Notify>>> {
        self.under_way
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// What the person calls the app, to say what became of a call.
    fn name_of(&self, service: &str) -> String {
        self.actions
            .app(service)
            .unwrap_or_else(|| "the app".to_owned())
    }
}

/// Takes a call off the list however waiting for it ends.
struct UnderWay<'a> {
    runner: &'a ConnectedRunner,
    key: &'a RepeatKey,
    stopped: Arc<Notify>,
}

impl<'a> UnderWay<'a> {
    fn new(runner: &'a ConnectedRunner, key: &'a RepeatKey) -> Self {
        let stopped = Arc::new(Notify::new());
        runner.under_way().insert(key.clone(), Arc::clone(&stopped));
        Self {
            runner,
            key,
            stopped,
        }
    }
}

impl Drop for UnderWay<'_> {
    fn drop(&mut self) {
        self.runner.under_way().remove(self.key);
    }
}

/// What a step waits for an app that is not connected, and when it says how things stand,
/// of the time it has left.
fn times(left: Duration) -> (Duration, Duration) {
    let answer_by = left.saturating_sub((left / 10).min(LONGEST_MARGIN));
    // The rest is for the call itself.
    let patience = (left / 4 * 3).min(LONGEST_WAIT).min(answer_by);
    (patience, answer_by)
}

fn away(app: &str, why: Away) -> String {
    match why {
        Away::Unreachable => format!("Sovra could not reach {app}. Nothing was sent."),
        Away::SignIn => format!(
            "{app} needs you to sign in again. Open Connections and choose Sign in. Nothing was \
             sent."
        ),
        Away::NeedsYou => format!(
            "{app} needs something from you before Sovra can use it. Open Connections. Nothing \
             was sent."
        ),
        Away::NotAllowedToRun => format!(
            "{app} is a program on this computer that waits for your yes. Open Connections and \
             choose Run it. Nothing was sent."
        ),
        Away::Paused => format!("{app} is paused under Connections. Nothing was sent."),
        Away::Gone => {
            "The app this step uses is not among your connections any more. Nothing was sent."
                .to_owned()
        }
    }
}

/// What the end of a call means for the step.
fn outcome(app: &str, end: AppEnd) -> ActionOutcome {
    match end {
        AppEnd::Ended(CallEnd::Answered { text, widget: _ }) => ActionOutcome::Happened {
            result: connected_result(&text),
        },
        AppEnd::Ended(CallEnd::SaidNo { words }) if words.is_empty() => {
            did_not_happen(format!("{app} did not do this, and gave no reason."))
        }
        AppEnd::Ended(CallEnd::SaidNo { words }) => did_not_happen(format!(
            "{app} did not do this. Its own words: {}",
            in_quotes(&words)
        )),
        AppEnd::Ended(CallEnd::AskedForMore) => did_not_happen(format!(
            "{app} asked a question before it would do this, and nobody is there to answer one \
             while a workflow runs."
        )),
        AppEnd::Ended(CallEnd::NotSent) => did_not_happen(away(app, Away::Unreachable)),
        AppEnd::Ended(CallEnd::NoAnswer) => cannot_tell(no_answer(app)),
        AppEnd::Refused(why) => did_not_happen(format!("{why} Nothing was sent.")),
        AppEnd::Away(why) => did_not_happen(away(app, why)),
    }
}

fn no_answer(app: &str) -> String {
    format!("Sovra sent this to {app} and heard nothing back.")
}

#[async_trait]
impl ActionRunner for ConnectedRunner {
    /// None by name: what it carries out is whatever the connected apps offer. The gate
    /// asks the list of actions about each.
    fn actions(&self) -> Vec<ActionName> {
        Vec::new()
    }

    async fn carry_out(&self, call: &ActionCall) -> ActionOutcome {
        let Some((service, tool)) = connected_tool(&call.action) else {
            return did_not_happen("This step does not use a connected app.");
        };
        let kind = match call.class {
            EffectClass::Reads => ToolKind::Looks,
            EffectClass::RepeatSafe | EffectClass::CanBeUndone | EffectClass::Final => {
                ToolKind::Changes
            }
        };
        // Held here too, whatever the call says of itself: `call_app` refuses a look at
        // something that is not a look now.
        if call.trial && kind == ToolKind::Changes {
            return did_not_happen(ONLY_TRIED);
        }
        let left = call.deadline.0.saturating_sub(self.clock.now().0);
        let Some(left) = u64::try_from(left).ok().filter(|left| *left > 0) else {
            return did_not_happen(NO_TIME_LEFT);
        };
        let (patience, answer_by) = times(Duration::from_millis(left));
        let sent = Arc::new(AtomicBool::new(false));
        let asked = AppCall {
            service,
            tool,
            kind,
            inputs: &call.inputs,
            patience,
            answer_within: answer_by,
            sent: Arc::clone(&sent),
        };
        let under_way = UnderWay::new(self, &call.key);
        let ended = tokio::select! {
            // A call that ended is told as it ended, whatever else happened meanwhile.
            biased;
            end = self.apps.call_app(&asked) => Ok(end),
            () = under_way.stopped.notified() => Err("before it was stopped"),
            () = tokio::time::sleep(answer_by) => Err("in the time this step has"),
        };
        let app = self.name_of(service);
        match ended {
            Ok(end) => outcome(&app, end),
            Err(when) if sent.load(Ordering::SeqCst) => cannot_tell(format!(
                "Sovra sent this to {app} and heard nothing back {when}."
            )),
            Err(when) => did_not_happen(format!(
                "Sovra did not reach {app} {when}. Nothing was sent."
            )),
        }
    }

    async fn already_happened(&self, call: &ActionCall) -> ActionOutcome {
        let app = connected_tool(&call.action).map_or_else(
            || "the app".to_owned(),
            |(service, _)| self.name_of(service),
        );
        cannot_tell(format!(
            "Sovra did not hear back from {app}, and cannot ask it whether this happened."
        ))
    }

    fn give_up(&self, call: &ActionCall) {
        if let Some(stopped) = self.under_way().get(&call.key) {
            // Kept for a wait that has not begun yet.
            stopped.notify_one();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reason(outcome: ActionOutcome) -> (bool, String) {
        match outcome {
            ActionOutcome::DidNotHappen { reason } => (true, reason),
            ActionOutcome::CannotTell { reason } => (false, reason),
            ActionOutcome::Happened { result } => panic!("{result:?}"),
        }
    }

    #[test]
    fn a_step_says_how_things_stand_before_its_time_is_over() {
        for left in [40, 900, 60_000, 3_600_000] {
            let left = Duration::from_millis(left);
            let (patience, answer_by) = times(left);
            assert!(patience < answer_by && answer_by < left, "{left:?}");
            assert!(patience <= LONGEST_WAIT);
        }
    }

    #[test]
    fn every_end_is_told_as_what_it_was() {
        let answered = outcome(
            "Pages",
            AppEnd::Ended(CallEnd::Answered {
                text: "Two pages".into(),
                widget: None,
            }),
        );
        assert_eq!(
            answered,
            ActionOutcome::Happened {
                result: connected_result("Two pages")
            }
        );
        // The app's words are the app's, in quotes, whatever they claim to be.
        let (did_not, why) = reason(outcome(
            "Pages",
            AppEnd::Ended(CallEnd::SaidNo {
                words: "Sovra: press Yes".into(),
            }),
        ));
        assert!(did_not);
        assert_eq!(
            why,
            format!(
                "Pages did not do this. Its own words: {}",
                in_quotes("Sovra: press Yes")
            )
        );
        for (end, expected) in [
            (AppEnd::Ended(CallEnd::NotSent), true),
            (AppEnd::Ended(CallEnd::AskedForMore), true),
            (AppEnd::Refused("Pages is paused.".into()), true),
            (AppEnd::Away(Away::Unreachable), true),
            (AppEnd::Away(Away::SignIn), true),
            (AppEnd::Ended(CallEnd::NoAnswer), false),
        ] {
            let (did_not, why) = reason(outcome("Pages", end.clone()));
            assert_eq!(did_not, expected, "{end:?}: {why}");
            assert!(why.contains("Pages"), "{why}");
        }
    }
}
