//! What is asked right before every call of a workflow.
//!
//! The rule is the core's ([`decide`]): a function of what the run wrote down, what the
//! person said yes to, and what Sovra may use **at this moment**. This file brings those
//! together, after the step is written into the journal and before the runner is called.

use std::collections::BTreeSet;

use sovra_core::workflows::{
    ActionCall, ActionCatalogue, ActionName, Definition, GateAnswer, StepId, connected_tool, decide,
};

/// Why this version of Sovra never makes a call like this one, or `None` when it could.
///
/// These reasons are the same whenever they are asked for, so a call they refuse now was
/// not made before either. That is what may be said of a try nobody heard the end of. What
/// [`refused_now`] says of a connected app may not: the app may have been allowed when the
/// call went out.
pub(super) fn never_made(
    call: &ActionCall,
    offered: &BTreeSet<ActionName>,
) -> Option<&'static str> {
    if connected_tool(&call.action).is_some() {
        return None;
    }
    if call.leaves_computer {
        return Some(
            "Only an app that is connected under Connections can be reached from a workflow, and \
             this step reaches something else.",
        );
    }
    (!offered.contains(&call.action))
        .then_some("This version of Sovra has nothing that can carry out this step.")
}

/// Why this call may not be made as things are now, or `None` when it may.
///
/// A call of a trial run is held to a look by what Sovra knows of the action today,
/// whatever the trial recorded when it started. Then every call is held to [`decide`].
/// Without the version of the workflow it belongs to, no call is made.
pub(super) fn refused_now(
    call: &ActionCall,
    definition: Option<&Definition>,
    step: &StepId,
    said_yes: bool,
    offered: &BTreeSet<ActionName>,
    actions: &ActionCatalogue,
) -> Option<String> {
    if let Some(why) = call
        .refused_in_a_trial(actions)
        .or_else(|| never_made(call, offered).map(str::to_owned))
    {
        return Some(why);
    }
    let Some(definition) = definition else {
        return Some(
            "Sovra does not have the version of the workflow this step belongs to. Nothing was \
             sent."
                .to_owned(),
        );
    };
    match decide(call, definition, step, said_yes, actions) {
        GateAnswer::Allow => None,
        GateAnswer::Refuse(why) => Some(why),
    }
}
