//! What the driver refuses by itself, until the gate exists.

use std::collections::BTreeSet;

use sovra_core::workflows::{ActionCall, ActionName};

/// Why this call may not be made, or `None` when it may.
///
/// **The gate will replace this function.** This version of Sovra has no gate:
/// nothing yet decides, call by call, what may leave this computer, to where
/// and with what. So the driver refuses the two things it cannot answer for.
/// A call whose facts say it leaves this computer is refused, a look-up on
/// another computer included, because it hands over what it asks for. An
/// action the runner does not list is refused too: nothing could carry it out.
///
/// It is asked after the step is written into the journal and before the
/// runner is called, and again before a runner is asked whether a lost call
/// already happened. Everything else in the driver goes by its answer and
/// knows nothing of the reasons, so when the gate arrives only this changes.
pub(super) fn refused_before_the_gate(
    call: &ActionCall,
    offered: &BTreeSet<ActionName>,
) -> Option<&'static str> {
    if call.leaves_computer {
        return Some(
            "Sovra cannot do things that leave this computer from a workflow in this version.",
        );
    }
    if !offered.contains(&call.action) {
        return Some("This version of Sovra has nothing that can carry out this step.");
    }
    None
}
