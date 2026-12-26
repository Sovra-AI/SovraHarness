//! The door Sovra's helper builds a workflow through: the chat tools' port,
//! answered by the workflow desk.
//!
//! `sovra_core::workflow_builder` says what the helper may ask and decides
//! everything that needs no IO. This file asks the desk, and keeps the one
//! thing a tool cannot know by itself: which chat it is in, and what the
//! person approved there.
//!
//! - **Approved by the person, on the plan's card.** [`ChatBuilders::answer`]
//!   takes a [`PlanCommand`], which the runtime's command loop hands over from
//!   a screen and nothing else makes. The port has no request for it. A
//!   workflow is made only from a plan approved in the same chat, and the
//!   approval is taken before the desk is asked, so it is used once. The rule
//!   is [`Planning`]'s; this file only keeps its state.
//! - **One port for one message.** [`ChatBuilders::for_turn`] is called where
//!   the runtime takes a message the person sent, and nowhere else. The port
//!   it hands out carries that chat. A tool has no way to claim another.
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
//!
//! Approvals live in memory for one run of Sovra. Nothing here is saved, so
//! nothing saved can be taken for an approval.

use std::collections::BTreeMap;
use std::fmt;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use async_channel::Sender;
use async_trait::async_trait;
use sovra_core::Event;
use sovra_core::skills::{SkillAction, SkillCatalog, SkillKind};
use sovra_core::workflow_builder::{
    ApprovedPlan, BUILD_IT, BuilderAnswer, BuilderRequest, MAX_PLANS_KEPT, NamedWorkflow,
    PlaceCheck, Plan, PlanCommand, PlanEvent, PlanFact, PlanId, PlanStanding, Planning, TurnFacts,
    WorkflowBuilder, guide, place_faults,
};
use sovra_core::workflow_chat::{is_workflow_chat, workflow_chat_id};
use sovra_core::workflow_desk::{HelperAnswer, HelperRequest, WorkflowRow};
use sovra_core::workflows::{Edit, WorkflowId, pickable_actions};
use tokio::runtime::Handle;
use tokio::sync::oneshot;
use tokio::task::JoinSet;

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

/// The person's own words, when they sent them with the shortcut that asks for
/// a workflow (`/workflows`, `/workflow` or `/automate`).
fn asked_for(skills: &SkillCatalog, prompt: &str) -> Option<String> {
    let invocation = skills.resolve(prompt).ok().flatten()?;
    (invocation.skill.builtin
        && invocation.skill.kind == SkillKind::Action(SkillAction::Workflows)
        && !invocation.arguments.is_empty())
    .then(|| invocation.arguments.to_owned())
}

/// What every port shares.
struct Shared {
    desk: DeskReader,
    /// Tells the screens where a plan stands.
    events: Sender<Event>,
    /// Counts up: a later plan, and a later request, has a later number.
    count: AtomicU64,
    /// Where each chat stands on the way to a new workflow.
    plans: Mutex<BTreeMap<String, Planning>>,
    /// Drafts that are being made. They end by themselves, and
    /// [`ChatBuilders::stop`] waits for them.
    making: Mutex<JoinSet<()>>,
    handle: Handle,
}

impl Shared {
    fn making(&self) -> MutexGuard<'_, JoinSet<()>> {
        self.making.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn plans(&self) -> MutexGuard<'_, BTreeMap<String, Planning>> {
        self.plans.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn next(&self) -> u64 {
        self.count.fetch_add(1, Ordering::SeqCst) + 1
    }

    async fn tell(
        &self,
        session_id: &str,
        plan: PlanId,
        standing: PlanStanding,
        assumptions: Option<Vec<String>>,
    ) {
        let _ = self
            .events
            .send(Event::WorkflowPlan(PlanEvent {
                session_id: session_id.to_owned(),
                plan,
                standing,
                assumptions,
            }))
            .await;
    }

    /// Notes the plan the helper made, in the place of an older one. Every
    /// screen has been told by the time this returns, so a plan's card is
    /// never on show before its plan can be answered.
    async fn note(&self, session: &str, plan: Plan) -> BuilderAnswer {
        let Ok(secret) = crate::private_storage::random_secret() else {
            return BuilderAnswer::Failed {
                message: "Sovra could not note the plan just now. Try again.".to_owned(),
            };
        };
        let id = PlanId::new(format!("plan-{secret}"));
        let mut told = Vec::new();
        {
            let mut plans = self.plans();
            let replaced =
                plans
                    .entry(session.to_owned())
                    .or_default()
                    .noted(id.clone(), plan, self.next());
            if let Some(older) = replaced {
                told.push((session.to_owned(), older, PlanStanding::Replaced));
            }
            // The chat whose plan was made longest ago is forgotten first. It
            // plans again before it builds, which is the safe way to forget.
            while plans.len() > MAX_PLANS_KEPT {
                let Some(oldest) = plans
                    .iter()
                    .min_by_key(|(_, planning)| planning.latest().map(|(noted, _)| noted))
                    .map(|(chat, _)| chat.clone())
                else {
                    break;
                };
                if let Some(planning) = plans.remove(&oldest)
                    && let Some((_, Some(plan))) = planning.latest()
                {
                    told.push((oldest, plan.clone(), PlanStanding::Forgotten));
                }
            }
        }
        for (chat, plan, standing) in told {
            self.tell(&chat, plan, standing, None).await;
        }
        self.tell(session, id.clone(), PlanStanding::Waiting, None)
            .await;
        BuilderAnswer::PlanNoted { plan: id }
    }

    /// Makes the one workflow plan `id` was approved for, and settles the
    /// approval by what the desk did.
    async fn make(
        &self,
        session: &str,
        (id, approved): (PlanId, ApprovedPlan),
        name: String,
        description: String,
    ) -> BuilderAnswer {
        let answer = self
            .desk
            .ask(HelperRequest::CreateDraft {
                // Sent, and announced, under the helper's mark
                // (`helper_request_id`), which the desk's request puts on
                // whatever number it is given.
                request_id: self.next(),
                title: name,
                description,
            })
            .await;
        let HelperAnswer::Created { view } = answer else {
            // Nothing was made, so the approval stands and the helper can try
            // again.
            if let Some(planning) = self.plans().get_mut(session) {
                planning.not_made(&id);
            }
            return BuilderAnswer::from_desk(answer);
        };
        if let Some(planning) = self.plans().get_mut(session) {
            planning.made(&id, view.id.clone());
        }
        // The desk answers its asker before it tells the screens, and works
        // through one queue. Once it has answered one thing more, the screens
        // have heard of the new workflow, and only then of which plan it is.
        let _ = self.desk.list().await;
        let built = PlanStanding::Built {
            workflow: view.id.clone(),
        };
        self.tell(session, id, built, None).await;
        BuilderAnswer::Created {
            view,
            from: Some(Box::new(approved)),
        }
    }
}

/// Hands the helper's chat tools their port, a message at a time, and takes
/// the person's answers to plans.
#[derive(Clone)]
pub(crate) struct ChatBuilders {
    shared: Arc<Shared>,
}

impl ChatBuilders {
    /// `events` must be the sender the desk itself was given: a screen then
    /// hears that a workflow was made before it hears which plan it is from.
    pub(crate) fn new(desk: DeskReader, events: Sender<Event>, handle: &Handle) -> Self {
        Self {
            shared: Arc::new(Shared {
                desk,
                events,
                count: AtomicU64::new(0),
                plans: Mutex::new(BTreeMap::new()),
                making: Mutex::new(JoinSet::new()),
                handle: handle.clone(),
            }),
        }
    }

    /// Lets a draft that is being made be finished. The desk must still be
    /// running.
    pub(crate) async fn stop(&self) {
        let mut making = std::mem::take(&mut *self.shared.making());
        while making.join_next().await.is_some() {}
    }

    /// What this message means for workflows, with the port for the turn it
    /// starts, or `None` when the helper in this chat is not given the
    /// workflow tools.
    ///
    /// It is given them in the person's own chat on this computer or a
    /// paired phone, while the built-in **Automate a task** skill is on. A
    /// workflow's own chat is one of those. A task that runs by itself has
    /// nobody to show a plan to, and a chat that arrives over `WhatsApp` or
    /// Telegram is not where a workflow is built, so neither has them.
    pub(crate) fn for_turn(
        &self,
        session_id: &str,
        skills: &SkillCatalog,
        unattended: bool,
        prompt: &str,
    ) -> Option<WorkflowTurn> {
        offered(session_id, skills, unattended).then(|| WorkflowTurn {
            builder: Arc::new(self.port(session_id)),
            words: asked_for(skills, prompt),
            goes_on: prompt.trim() == BUILD_IT,
        })
    }

    /// Whether this message has to reach the helper with its workflow tools,
    /// though files are attached to the chat: answering from files has none.
    pub(crate) fn takes(
        &self,
        session_id: &str,
        skills: &SkillCatalog,
        unattended: bool,
        prompt: &str,
    ) -> bool {
        self.for_turn(session_id, skills, unattended, prompt)
            .is_some_and(|turn| turn.builds())
    }

    /// The person answered a plan on its card. This is the only way a plan is
    /// approved. Every screen is told where the plan then stands, which is
    /// also how one that was too late, or was never this chat's, is answered.
    ///
    /// `Ok` says this answer did it, and where the plan now stands. `Err` is
    /// where it stood already, and nothing was done.
    pub(crate) async fn answer(&self, command: PlanCommand) -> Result<PlanStanding, PlanStanding> {
        let declines = match &command {
            PlanCommand::NotNow { .. } => true,
            PlanCommand::Build { .. } => false,
        };
        let (session, plan, standing, left) = match command {
            PlanCommand::Build {
                session_id,
                plan,
                assumptions,
            } => {
                let answered = self
                    .shared
                    .plans()
                    .get_mut(&session_id)
                    .map_or(Err(PlanStanding::Forgotten), |planning| {
                        planning.approve(&plan, &assumptions)
                    });
                match answered {
                    Ok(approved) => {
                        tracing::info!(%session_id, "a plan for a workflow was approved");
                        let left = Some(approved.assumptions);
                        (session_id, plan, PlanStanding::Approved, left)
                    }
                    Err(standing) => (session_id, plan, standing, None),
                }
            }
            PlanCommand::NotNow { session_id, plan } => {
                let standing = self
                    .shared
                    .plans()
                    .get_mut(&session_id)
                    .map_or(PlanStanding::Forgotten, |planning| planning.decline(&plan));
                (session_id, plan, standing, None)
            }
        };
        let done = left.is_some() || (declines && standing == PlanStanding::Declined);
        self.shared
            .tell(&session, plan, standing.clone(), left)
            .await;
        if done { Ok(standing) } else { Err(standing) }
    }

    /// Where `plan` stands, when it is the latest of this chat. Of an older
    /// one only its saved card says what became of it.
    pub(crate) fn known(&self, session_id: &str, plan: &PlanId) -> Option<PlanStanding> {
        let plans = self.shared.plans();
        let planning = plans.get(session_id)?;
        let (_, latest) = planning.latest()?;
        (latest == Some(plan)).then(|| planning.standing(plan))
    }

    /// The person deleted this chat, and its plan goes with it.
    pub(crate) fn forget(&self, session_id: &str) {
        self.shared.plans().remove(session_id);
    }

    fn port(&self, session_id: &str) -> ChatPort {
        ChatPort {
            shared: Arc::clone(&self.shared),
            session: session_id.to_owned(),
        }
    }
}

/// One message from the person, in a chat whose helper has the workflow tools.
pub(crate) struct WorkflowTurn {
    builder: Arc<ChatPort>,
    /// What the person asked for, when they used the shortcut.
    words: Option<String>,
    /// Whether this is the message a press on **Build it** or **Carry on**
    /// sends. It approves nothing: it says which message an approval is for.
    goes_on: bool,
}

impl WorkflowTurn {
    pub(crate) fn port(&self) -> Arc<dyn WorkflowBuilder> {
        Arc::clone(&self.builder) as Arc<dyn WorkflowBuilder>
    }

    /// The person's own words without the shortcut, when they used it.
    pub(crate) fn words(&self) -> Option<&str> {
        self.words.as_deref()
    }

    /// Whether this turn is there to plan or build a workflow: the person
    /// asked for one, or approved a plan and this is the message that sends
    /// the helper on. It goes to the helper's workflow tools, whatever else its
    /// words could be taken for.
    pub(crate) fn builds(&self) -> bool {
        self.words.is_some() || self.approved().is_some()
    }

    /// Whether what is written in this chat is likely about a workflow, so it
    /// is not taken for a request to write a program.
    pub(crate) fn about_a_workflow(&self) -> bool {
        self.builds()
            || is_workflow_chat(&self.builder.session)
            || self
                .builder
                .shared
                .plans()
                .get(&self.builder.session)
                .is_some_and(Planning::open)
    }

    /// What the difficulty of this turn is judged by, when it is not the
    /// message itself. "Build it" is two easy words, and the work is the plan.
    pub(crate) fn judged_by(&self) -> Option<String> {
        self.approved()
            .map(|plan| [plan.lines, plan.assumptions].concat().join("\n"))
    }

    /// The approved plan this very message is to build. An approval whose
    /// workflow was not made stays, and a later message about something else is
    /// not one to build it.
    fn approved(&self) -> Option<ApprovedPlan> {
        self.goes_on
            .then(|| {
                self.builder
                    .shared
                    .plans()
                    .get(&self.builder.session)
                    .and_then(|planning| planning.approved().cloned())
            })
            .flatten()
    }

    /// What is true of this chat as the turn begins, for the helper: the plan
    /// as the person left it, and the workflow a chat is about. The list is
    /// read only for a chat that has a workflow, and tells no screen.
    pub(crate) async fn facts(&self) -> TurnFacts {
        let ChatPort { shared, session } = &*self.builder;
        let plan = shared.plans().get(session).and_then(Planning::fact);
        let made = if let Some(PlanFact::Built(id)) = &plan {
            Some(id.clone())
        } else {
            None
        };
        let mut rows = Vec::new();
        if (is_workflow_chat(session) || made.is_some())
            && let HelperAnswer::Listed { workflows } = shared.desk.list().await
        {
            rows = workflows;
        }
        let named = |wanted: &dyn Fn(&WorkflowRow) -> bool| {
            rows.iter()
                .find(|row| wanted(row))
                .map(|row| NamedWorkflow {
                    id: row.id.clone(),
                    title: row.title.clone(),
                })
        };
        let belongs_to = named(&|row| workflow_chat_id(&row.id) == *session);
        let made_here = named(&|row| Some(&row.id) == made.as_ref())
            .filter(|made| belongs_to.as_ref() != Some(made));
        TurnFacts {
            asked_for_one: self.words.is_some(),
            build_now: self.approved().is_some(),
            plan,
            belongs_to,
            made_here,
        }
    }
}

/// The port of one chat.
struct ChatPort {
    shared: Arc<Shared>,
    session: String,
}

impl fmt::Debug for ChatPort {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ChatPort")
            .field("session", &self.session)
            .finish_non_exhaustive()
    }
}

impl ChatPort {
    /// Makes an empty draft when the person approved a plan here. The approval
    /// is taken first, so a second call finds none.
    async fn create(&self, name: String, description: String) -> BuilderAnswer {
        let taken = self
            .shared
            .plans()
            .get_mut(&self.session)
            .map_or_else(|| Planning::default().take(), Planning::take);
        let taken = match taken {
            Ok(taken) => taken,
            Err(refused) => return BuilderAnswer::Refused(refused),
        };
        // In a task of its own. Stop drops this reply wherever it is, and an
        // approval that was taken has to end as a workflow that was made or
        // one that was not. It waits for the desk's one answer and ends.
        let (reply, answer) = oneshot::channel();
        let (shared, session) = (Arc::clone(&self.shared), self.session.clone());
        {
            let mut making = self.shared.making();
            while making.try_join_next().is_some() {}
            making.spawn_on(
                async move {
                    let made = shared.make(&session, taken, name, description).await;
                    // Nobody listens when the reply was stopped.
                    let _ = reply.send(made);
                },
                &self.shared.handle,
            );
        }
        answer.await.unwrap_or_else(|_| BuilderAnswer::Failed {
            message: "Sovra could not make the workflow just now. Try again.".to_owned(),
        })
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
impl WorkflowBuilder for ChatPort {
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
            BuilderRequest::Plan(plan) => self.shared.note(&self.session, plan).await,
            BuilderRequest::Create { name, description } => self.create(name, description).await,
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
