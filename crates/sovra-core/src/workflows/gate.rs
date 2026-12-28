//! Whether one call of a workflow may go out now.
//!
//! The checker looks at a workflow before it is turned on, and a run keeps to what it
//! wrote down when it started. Between that and the moment of a call a service can be
//! paused, a tool can turn into another one, and a person can change their mind. So the
//! driver asks [`decide`] right before each call, with what Sovra knows **then**.
//!
//! It is a function of facts and nothing else. No AI is asked, nothing a service or a
//! letter says is read as a reason, and what cannot be decided is refused.

use super::actions::ActionCall;
use super::builtin::BuiltinAction;
use super::connected::may_leave;
use super::definition::{Definition, Step, StepId, carried_out};
use super::effects::{ActionCatalogue, EffectClass};

/// What the gate says about one call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GateAnswer {
    Allow,
    /// The call is not made, and this sentence stands beside the step.
    Refuse(String),
}

/// Said of a step that would leave this computer for a place nobody connected.
pub const REACHES_SOMETHING_ELSE: &str = "Only an app that is connected under Connections can be \
    reached from a workflow, and this step reaches something else.";

/// Whether `call`, which carries out the step `step` of `definition`, may be made.
///
/// `said_yes` is whether a person said yes to exactly this call. The journal holds that
/// to the content that was shown, so here it is a plain yes or no.
///
/// A call that stays on this computer is held to the rules of the run alone. One that
/// leaves it needs all of these:
///
/// 1. it is a tool of a connected service that workflows may use at this moment;
/// 2. it still is what the run took it for: never stricter now than when it started;
/// 3. a person said yes to it when it changes something, or when it hands over what an
///    earlier step gave back.
pub fn decide(
    call: &ActionCall,
    definition: &Definition,
    step: &StepId,
    said_yes: bool,
    catalogue: &ActionCatalogue,
) -> GateAnswer {
    let refuse = |why: &str| GateAnswer::Refuse(why.to_owned());
    let now = catalogue.get(&call.action);
    if !call.leaves_computer && now.is_none_or(|spec| !spec.leaves_computer()) {
        return GateAnswer::Allow;
    }
    // The AI the person chose for their chats has nothing to act with, and is told on the
    // card as the place this step sends to.
    if BuiltinAction::named(&call.action).is_some_and(BuiltinAction::asks_the_ai) {
        return GateAnswer::Allow;
    }
    if !may_leave(&call.action) {
        return refuse(REACHES_SOMETHING_ELSE);
    }
    let Some(spec) = now else {
        return refuse(
            "The app this step uses is not connected here any more, or does not offer this any \
             more. Nothing was sent.",
        );
    };
    if let Some(why) = catalogue.why_closed(&call.action) {
        return GateAnswer::Refuse(format!("{why} Nothing was sent."));
    }
    if spec.facts().class_of_call(&call.inputs) > call.class {
        return refuse(
            "What this step does in the app has changed since this run started. Nothing was sent.",
        );
    }
    let Some(Step::Do(written)) = definition.find(step) else {
        return refuse("This step is not in the workflow this run is of. Nothing was sent.");
    };
    if written.action != call.action {
        return refuse("This step is another one in the workflow. Nothing was sent.");
    }
    if said_yes {
        return GateAnswer::Allow;
    }
    match call.class {
        EffectClass::Reads if carried_out(definition, written).is_empty() => GateAnswer::Allow,
        EffectClass::Reads => refuse(
            "This would hand on something an earlier step read, and nobody said yes to it. \
             Nothing was sent.",
        ),
        EffectClass::RepeatSafe | EffectClass::CanBeUndone | EffectClass::Final => {
            refuse("This changes something in an app, and nobody said yes to it. Nothing was sent.")
        }
    }
}
