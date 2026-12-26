//! What the pane beside the chat shows of a workflow while Sovra's helper builds
//! it, and what it says first once that is over.
//!
//! The plan's card in the chat and the pane speak of the same thing, so both ask
//! [`PlanFace`] where it stands: [`watching`] says nothing of its own about
//! that, and never offers a way on that the card does not. Nothing a model wrote
//! is in a sentence of Sovra's here. A line of the plan, a question and the last
//! words of the helper are handed over apart, for a screen to set apart too.
//!
//! Pure: the pane keeps the time and the picture.

use super::{MAX_LINE_CHARS, PlanFace};
use crate::agui::{ChatMessage, MessageRole};
use crate::workflow_desk::{NextStep, StaysOff, WorkflowView};
use crate::workflows::{Definition, Finding, FindingKind, Input, Step, StepId};

/// How long nothing new comes before the pane says that this can take a while.
pub const QUIET_AFTER_SECONDS: u64 = 20;

/// What the pane knows when it is drawn.
#[derive(Debug, Clone, Copy)]
pub struct Watched<'a> {
    /// What the plan's card says now.
    pub face: &'a PlanFace,
    /// The workflow, once the helper has made it and the desk has opened it.
    pub draft: Option<&'a Definition>,
    /// Nothing new came for [`QUIET_AFTER_SECONDS`].
    pub quiet: bool,
    /// The AI that answers in this chat runs on this computer.
    pub ai_here: bool,
}

/// Where the building stands, for as long as the pane shows the building and
/// not simply the workflow.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Building {
    /// The helper is at work, or about to be.
    Going,
    /// It stopped before there was anything to show. The helper can be sent on.
    NothingYet,
}

/// What the pane says and shows while a workflow is being built.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BuildView {
    pub stands: Building,
    /// What is going on. It changes once for each step that comes, so a screen
    /// reader has one line to read out for each.
    pub says: String,
    /// The same in three or four words, for a pane with no room for more.
    pub short: String,
    /// Said as well when nothing new came for a while.
    pub patience: Option<&'static str>,
    /// Whether there are steps to draw. Until then the plan is shown.
    pub has_steps: bool,
    /// What the quiet box after the last step says.
    pub coming: &'static str,
}

/// The title of the pane while a workflow is being built.
pub const BUILDING_TITLE: &str = "Building your workflow";

/// What the pane shows of a workflow that is being built. `None` when it is not
/// being built: there is no approved plan, or the workflow is there and is shown
/// for itself ([`first_look`]).
pub fn watching(watched: &Watched<'_>) -> Option<BuildView> {
    let stands = match watched.face {
        PlanFace::Building { .. } => Building::Going,
        PlanFace::NotMadeYet => Building::NothingYet,
        PlanFace::Waiting
        | PlanFace::Built { .. }
        | PlanFace::StoppedShort { .. }
        | PlanFace::Declined
        | PlanFace::Replaced
        | PlanFace::FromBefore
        | PlanFace::StoppedBefore
        | PlanFace::Forgotten => return None,
    };
    let steps = watched.draft.map_or(0, |draft| draft.outline().len());
    let short = match steps {
        0 => "No steps yet.".to_owned(),
        1 => "1 step so far.".to_owned(),
        more => format!("{more} steps so far."),
    };
    let says = match (stands, steps) {
        (Building::NothingYet, _) => watched.face.said().to_owned(),
        (Building::Going, 0) => "Sovra's helper is building it.".to_owned(),
        (Building::Going, _) => format!("Sovra's helper is building it. {short}"),
    };
    let patience = (stands == Building::Going && watched.quiet).then_some(if watched.ai_here {
        "An AI on your own computer can take a few minutes."
    } else {
        "This can take a minute."
    });
    Some(BuildView {
        stands,
        says,
        short,
        patience,
        has_steps: steps > 0,
        coming: "Sovra is adding the next step…",
    })
}

/// Something the helper left for the person to choose, with its question.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToChoose {
    pub step: StepId,
    pub input: String,
    /// Written by whoever built the step: shown apart, and never as Sovra's.
    pub asks: String,
}

/// Everything that is left for the person to choose, in reading order.
pub fn to_choose(definition: &Definition) -> Vec<ToChoose> {
    let mut found = Vec::new();
    for row in definition.outline() {
        let Step::Do(step) = row.step else {
            continue;
        };
        for (input, value) in &step.inputs {
            if let Input::Blank { ask } = value {
                found.push(ToChoose {
                    step: step.id.clone(),
                    input: input.clone(),
                    asks: ask.trim().to_owned(),
                });
            }
        }
    }
    found
}

/// The one thing to do next with a workflow the helper made.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FirstThing<'a> {
    /// Send the helper on. The plan's card offers the same.
    CarryOn,
    /// Choose what the helper left open, or put something right.
    Finish(&'a Finding),
    Try,
    TurnOn,
    /// Whatever the workflow itself says.
    Nothing,
}

/// What stands over a workflow Sovra's helper made, for as long as it was never
/// turned on: one sentence, and the one next thing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FirstLook<'a> {
    pub says: String,
    pub next: FirstThing<'a>,
}

const OFF: &str = "It is off until you turn it on.";

/// The first thing to say of the workflow in `view`. `None` when the workflow
/// speaks for itself: it was turned on before, or the helper had no part in it.
///
/// `face` is what the plan's card says, where the workflow stands beside the chat
/// it was built in. `carry_on` is whether that card offers **Carry on**.
pub fn first_look<'a>(
    view: &'a WorkflowView,
    face: Option<&PlanFace>,
    carry_on: bool,
) -> Option<FirstLook<'a>> {
    let stopped = matches!(face, Some(PlanFace::StoppedShort { .. }));
    if stopped && carry_on {
        return Some(FirstLook {
            says: "Building stopped. What was made is kept.".to_owned(),
            next: FirstThing::CarryOn,
        });
    }
    if carry_on {
        return Some(FirstLook {
            says: "Sovra's helper ended without adding a step.".to_owned(),
            next: FirstThing::CarryOn,
        });
    }
    if !view.helper_built || view.on {
        return None;
    }
    let start = if stopped {
        "Building stopped. What was made is kept. To go on, tell Sovra's helper in the chat what \
         is missing."
    } else {
        OFF
    };
    let (rest, next) = match view.next {
        Some(NextStep::Finish) => {
            // What only the person can know comes before what is wrong, and a
            // limit is neither theirs to know nor the first thing to read.
            let choose = |finding: &&Finding| finding.kind == FindingKind::Blank;
            let choices = view.report.errors().filter(choose).count();
            let first = view
                .report
                .errors()
                .find(choose)
                .or_else(|| view.report.errors().next())?;
            let rest = match (choices, view.report.errors().count()) {
                (0, 1) => "One thing has to be put right first.".to_owned(),
                (0, more) => format!("{more} things have to be put right first."),
                (1, _) => "One thing is left for you to choose.".to_owned(),
                (more, _) => format!("{more} things are left for you to choose."),
            };
            (rest, FirstThing::Finish(first))
        }
        Some(NextStep::Try) => {
            let went_wrong = view.turn_on_blockers.iter().find(|reason| {
                matches!(
                    reason.kind,
                    StaysOff::TryFailed | StaysOff::TryEndedEarly | StaysOff::CannotTry
                )
            });
            let rest = went_wrong.map_or_else(
                || "Read its steps, then try it. A try changes nothing.".to_owned(),
                |reason| reason.text.clone(),
            );
            (rest, FirstThing::Try)
        }
        Some(NextStep::TurnOn) => (
            "The try worked. Read what it can do before you turn it on.".to_owned(),
            FirstThing::TurnOn,
        ),
        None => return None,
    };
    Some(FirstLook {
        says: format!("{start} {rest}"),
        next,
    })
}

/// The last words of the helper, for a pane that covers the chat.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatNow {
    /// Written by a model: one line, plain.
    pub text: String,
    /// It ended with a question, so the person is needed in the chat.
    pub asks: bool,
}

/// What the helper says now, in answer to the last thing the person sent.
/// `going` is whether it is still writing. `None` while it has said nothing.
pub fn chat_now(messages: &[ChatMessage], going: bool) -> Option<ChatNow> {
    let last = messages.last()?;
    if last.role != MessageRole::Assistant {
        return None;
    }
    let line = last
        .text
        .lines()
        .rev()
        .map(plain)
        .find(|line| !line.is_empty())?;
    let asks = !going
        && line
            .trim_end_matches(['"', '”', '\'', '’', ')', ' '])
            .ends_with(['?', '？', '؟']);
    let mut text: String = line.chars().take(MAX_LINE_CHARS).collect();
    if text.len() < line.len() {
        text.push('…');
    }
    Some(ChatNow { text, asks })
}

/// A line without the marks a model writes to start a list or make words bold.
fn plain(line: &str) -> String {
    line.trim()
        .trim_start_matches(['#', '>', '-', '*', ' '])
        .replace("**", "")
        .replace(['`', '_'], "")
        .trim_end_matches('*')
        .trim()
        .to_owned()
}

#[cfg(test)]
mod tests;
