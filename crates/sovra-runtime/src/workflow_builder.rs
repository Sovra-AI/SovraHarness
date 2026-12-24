//! The door Sovra's helper builds a workflow through: the chat tools' port,
//! answered by the workflow desk.
//!
//! `sovra_core::workflow_builder` says what the helper may ask and decides
//! everything that needs no IO. This file asks the desk, and keeps the one
//! thing a tool cannot know by itself: which turn of which chat it is in.
//!
//! - **One port for one turn.** [`ChatBuilders::turn`] is called where the
//!   runtime takes a message the person sent, and nowhere else. The port it
//!   hands out carries that chat and a number later than every turn before
//!   it. A tool has no way to claim another.
//! - **A plan, then a later turn.** The turn a plan was noted in is kept for
//!   each chat. A workflow is made only in a later one. The rule is
//!   [`Planning`]'s; this file only keeps its state.
//! - **Everything else is the desk's.** A change goes to
//!   [`DeskReader::ask`], which takes a `HelperRequest` and nothing else, so
//!   nothing here can turn a workflow on, accept a change, undo, restore,
//!   delete or run one. Whether a change is made, refused or kept for the
//!   person is reported as the desk decided it.
//! - **Reading is quiet.** A workflow and the list are read with
//!   [`DeskReader::read`] and [`DeskReader::list`], which tell no screen, so
//!   what the helper reads never changes what the person has open.
//! - **One list of actions.** The guide and the place check use
//!   [`DeskReader::catalogue`], the list the desk itself decides with.

use std::collections::BTreeMap;
use std::fmt;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use async_trait::async_trait;
use sovra_core::skills::SkillCatalog;
use sovra_core::workflow_builder::{
    BuilderAnswer, BuilderRequest, MAX_PLANS_KEPT, PlaceCheck, Planning, Refused, WorkflowBuilder,
    guide, place_faults,
};
use sovra_core::workflow_desk::{HelperAnswer, HelperRequest};
use sovra_core::workflows::{Edit, WorkflowId, pickable_actions};

use crate::workflow_desk::DeskReader;

/// The built-in skill that switches building workflows in chat on and off.
const SKILL: &str = "workflows";

/// Whether the helper in this chat is given the workflow tools for a turn.
fn offered(session_id: &str, skills: &SkillCatalog, unattended: bool) -> bool {
    let switched_on = skills
        .find(SKILL)
        .is_some_and(|skill| skill.builtin && skill.enabled);
    switched_on && !unattended && sovra_core::channel_of_session(session_id).is_none()
}

/// What every turn's port shares.
struct Shared {
    desk: DeskReader,
    /// The last turn handed out. Turns are numbered across every chat, so a
    /// later message always has a later number.
    turns: AtomicU64,
    /// Where each chat stands on the way to a new workflow.
    plans: Mutex<BTreeMap<String, Planning>>,
}

/// Hands the helper's chat tools their port, a turn at a time.
#[derive(Clone)]
pub(crate) struct ChatBuilders {
    shared: Arc<Shared>,
}

impl ChatBuilders {
    pub(crate) fn new(desk: DeskReader) -> Self {
        Self {
            shared: Arc::new(Shared {
                desk,
                turns: AtomicU64::new(0),
                plans: Mutex::new(BTreeMap::new()),
            }),
        }
    }

    /// The port for the turn this message starts, or `None` when the helper
    /// in this chat is not given the workflow tools.
    ///
    /// It is given them in the person's own chat on this computer or a
    /// paired phone, while the built-in **Automate a task** skill is on.
    /// A task that runs by itself has nobody to show a plan to, and a chat
    /// that arrives over `WhatsApp` or Telegram is not where a workflow is
    /// built, so neither has them.
    pub(crate) fn for_turn(
        &self,
        session_id: &str,
        skills: &SkillCatalog,
        unattended: bool,
    ) -> Option<Arc<dyn WorkflowBuilder>> {
        offered(session_id, skills, unattended).then(|| self.turn(session_id))
    }

    /// The port for the turn a message from the person starts in this chat.
    ///
    /// Call it once for each message the person sends, where that message is
    /// taken: the number it gives is what "the person has written since"
    /// means. Something Sovra asks the model by itself must reuse the port of
    /// the turn it belongs to, and never take a new one.
    fn turn(&self, session_id: &str) -> Arc<dyn WorkflowBuilder> {
        Arc::new(TurnBuilder {
            shared: Arc::clone(&self.shared),
            session: session_id.to_owned(),
            turn: self.shared.turns.fetch_add(1, Ordering::SeqCst) + 1,
        })
    }
}

/// One turn of one chat.
struct TurnBuilder {
    shared: Arc<Shared>,
    session: String,
    turn: u64,
}

impl fmt::Debug for TurnBuilder {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("TurnBuilder")
            .field("session", &self.session)
            .field("turn", &self.turn)
            .finish_non_exhaustive()
    }
}

impl TurnBuilder {
    fn plans(&self) -> std::sync::MutexGuard<'_, BTreeMap<String, Planning>> {
        self.shared
            .plans
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    fn note_plan(&self) {
        let mut plans = self.plans();
        plans
            .entry(self.session.clone())
            .or_default()
            .planned(self.turn);
        // A chat whose plan was made longest ago is forgotten first. It
        // plans again before it builds, which is the safe way to forget.
        while plans.len() > MAX_PLANS_KEPT {
            let Some(oldest) = plans
                .iter()
                .min_by_key(|(_, planning)| planning.planned_in())
                .map(|(session, _)| session.clone())
            else {
                break;
            };
            plans.remove(&oldest);
        }
    }

    fn may_create(&self) -> Result<(), Refused> {
        self.plans()
            .get(&self.session)
            .copied()
            .unwrap_or_default()
            .may_create(self.turn)
    }

    fn plan_used(&self) {
        self.plans().remove(&self.session);
    }

    /// A place the helper made up is refused before the desk is asked. The
    /// workflow is read only when an edit names a step that is already in it.
    async fn made_up_place(&self, workflow: &WorkflowId, edits: &[Edit]) -> Option<BuilderAnswer> {
        // The list of actions the desk will decide this change with.
        let catalogue = self.shared.desk.catalogue();
        let check = match place_faults(None, edits, &catalogue) {
            PlaceCheck::NeedsWorkflow => {
                // Read quietly: checking a change opens nothing on a screen.
                match self.shared.desk.read(workflow).await {
                    HelperAnswer::Opened { view } => {
                        place_faults(Some(&view.definition), edits, &catalogue)
                    }
                    // The desk says in its own words why it cannot be read.
                    other @ (HelperAnswer::Listed { .. }
                    | HelperAnswer::Created { .. }
                    | HelperAnswer::Changed { .. }
                    | HelperAnswer::WaitingForPerson { .. }
                    | HelperAnswer::Refused(_)
                    | HelperAnswer::Failed { .. }) => {
                        return Some(BuilderAnswer::from_desk(other));
                    }
                }
            }
            check @ (PlaceCheck::Clear | PlaceCheck::Refused(_)) => check,
        };
        match check {
            PlaceCheck::Refused(refused) => Some(BuilderAnswer::Refused(refused)),
            PlaceCheck::Clear | PlaceCheck::NeedsWorkflow => None,
        }
    }
}

#[async_trait]
impl WorkflowBuilder for TurnBuilder {
    async fn ask(&self, request: BuilderRequest) -> BuilderAnswer {
        let desk = &self.shared.desk;
        match request {
            // Both read quietly: the screens are told nothing, so what the
            // person has open stays open.
            BuilderRequest::List => BuilderAnswer::from_desk(desk.list().await),
            BuilderRequest::Read { workflow } => {
                BuilderAnswer::from_desk(desk.read(&workflow).await)
            }
            BuilderRequest::Actions { find } => BuilderAnswer::Actions(Box::new(guide(
                &desk.catalogue(),
                &pickable_actions(),
                find.as_deref(),
            ))),
            BuilderRequest::Plan(_) => {
                self.note_plan();
                BuilderAnswer::PlanNoted
            }
            BuilderRequest::Create { name, description } => {
                if let Err(refused) = self.may_create() {
                    return BuilderAnswer::Refused(refused);
                }
                let answer = desk
                    .ask(HelperRequest::CreateDraft {
                        // Sent, and announced, under the helper's mark
                        // (`helper_request_id`), which the desk's request
                        // puts on whatever number it is given.
                        request_id: self.turn,
                        title: name,
                        description,
                    })
                    .await;
                // One plan makes one workflow. A draft that was not made
                // leaves the plan standing, so the helper can try again.
                if matches!(answer, HelperAnswer::Created { .. }) {
                    self.plan_used();
                }
                BuilderAnswer::from_desk(answer)
            }
            BuilderRequest::Edit { workflow, edits } => {
                if let Some(refused) = self.made_up_place(&workflow, &edits).await {
                    return refused;
                }
                BuilderAnswer::from_desk(
                    desk.ask(HelperRequest::ApplyEdits {
                        id: workflow,
                        edits,
                    })
                    .await,
                )
            }
        }
    }
}

#[cfg(test)]
mod tests;
