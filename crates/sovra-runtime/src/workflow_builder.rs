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
//! - **The easy form is read here, and decides nothing.** A call is read as the
//!   edits it means on the workflow as it is ([`edits_asked`]), and from there on
//!   it is any other change.
//! - **Sovra makes the empty workflow of an approved plan itself**
//!   ([`WorkflowTurn::made_ready`]), so that a helper has one call to make and
//!   not three. It takes the person's approval for that exactly as a helper's
//!   own call does, and only on the message that a press on **Build it** sends.
//! - **Reading is quiet.** A workflow and the list are read with
//!   [`DeskReader::read`] and [`DeskReader::list`], which tell no screen, so
//!   what the helper reads never changes what the person has open.
//! - **One list of actions.** The guide and the place check use
//!   [`DeskReader::catalogue`], the list the desk itself decides with.
//!
//! Approvals live in memory for one run of Sovra. Nothing here is saved, so
//! nothing saved can be taken for an approval.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use async_channel::Sender;
use async_trait::async_trait;
use serde_json::Value as Json;
use sovra_core::chat_group::FromGroup;
use sovra_core::mcp::McpService;
use sovra_core::skills::{SkillAction, SkillCatalog, SkillKind};
use sovra_core::workflow_builder::{
    ApprovedPlan, AppsTold, AskedFirst, BUILD_IT, BuilderAnswer, BuilderRequest, ChangeAsked,
    ComparePlan, EasyWorkflow, EditsAsked, Gone, LeftOut, MAX_PLANS_KEPT, MayMake, NamedWorkflow,
    Needs, On, Plan, PlanAsk, PlanCommand, PlanEvent, PlanFact, PlanId, PlanStanding, Planning,
    Refused, Request, TurnFacts, WorkflowBuilder, app_guides, apps_in_words, apps_said,
    asks_for_a_plan, asks_in_plain_words, asks_to_make, built_words, connected_apps, does_all,
    easy_guide, easy_step_schema, edits_asked, guide, is_only_words, left_out, place_faults,
    sounds_like_every_time, steps_gone, steps_twice, waiting_words, waits_for_an_app,
    wants_it_done_in_any_way,
};
use sovra_core::workflow_chat::{is_workflow_chat, workflow_chat_id};
use sovra_core::workflow_desk::{
    Decision, HelperAnswer, HelperRequest, Proposer, WorkflowView, decide,
};
use sovra_core::workflows::{
    ActionCatalogue, Definition, Edit, Step, StepId, When, WorkflowId, apply_edits, connected_tool,
    pickable_actions, sentences,
};
use sovra_core::{ConversationContext, Event, LocalZone};
use tokio::runtime::Handle;
use tokio::sync::oneshot;
use tokio::task::JoinSet;

use crate::chat_group::TurnMark;
use crate::mcp::ServicesNow;
use crate::workflow_desk::DeskReader;

/// What a workflow is called that nobody has a name for.
const NEW_WORKFLOW: &str = "New workflow";
/// Stands in for the name of a workflow while a call is read that will make it.
const NOT_MADE: &str = "new";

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
    /// The person's connections, for what a plan needs and what an app can do.
    services: ServicesNow,
    /// Tells the screens where a plan stands.
    events: Sender<Event>,
    /// Counts up: a later plan, and a later request, has a later number.
    count: AtomicU64,
    /// Where each chat stands on the way to a new workflow.
    plans: Mutex<BTreeMap<String, Planning>>,
    /// The group whose words the plan of a chat can hold, for the plans that can.
    plans_from: Mutex<BTreeMap<String, FromGroup>>,
    /// The chats whose helper was sent to ask whether a step is to be there twice.
    twice: Mutex<BTreeMap<String, AskTwice>>,
    /// Drafts that are being made. They end by themselves, and
    /// [`ChatBuilders::stop`] waits for them.
    making: Mutex<JoinSet<()>>,
    /// Held while the screens are told how far a workflow has come. Whoever
    /// holds it reads that first, so the last thing told is what is true, and
    /// no screen is left saying that the helper is at work.
    telling: tokio::sync::Mutex<()>,
    handle: Handle,
}

/// Steps the helper wanted to add although the workflow has them. It may once
/// the person has written again: the reply to their very next message, and no
/// later one.
struct AskTwice {
    workflow: WorkflowId,
    /// The steps that are there and would be there twice.
    steps: Vec<StepId>,
    /// The turn it was sent to ask in.
    asked_in: u64,
    /// The turn after that.
    answered_in: Option<u64>,
}

impl Shared {
    fn twice(&self) -> MutexGuard<'_, BTreeMap<String, AskTwice>> {
        self.twice.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn making(&self) -> MutexGuard<'_, JoinSet<()>> {
        self.making.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn plans(&self) -> MutexGuard<'_, BTreeMap<String, Planning>> {
        self.plans.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn plans_from(&self) -> MutexGuard<'_, BTreeMap<String, FromGroup>> {
        (self.plans_from.lock()).unwrap_or_else(PoisonError::into_inner)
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

    /// Tells every screen where `plan`, whose workflow was made, stands now.
    /// `heard` is where it stood a moment ago. That is told of a plan that is
    /// no longer the last one of its chat: nothing about it changes any more.
    async fn tell_where_it_stands(&self, session_id: &str, plan: PlanId, heard: PlanStanding) {
        let _one = self.telling.lock().await;
        let now = self
            .plans()
            .get(session_id)
            .map(|planning| planning.standing(&plan));
        let standing = match now {
            Some(now @ PlanStanding::Built { .. }) => now,
            Some(
                PlanStanding::Waiting
                | PlanStanding::Approved
                | PlanStanding::Declined
                | PlanStanding::Replaced
                | PlanStanding::Forgotten,
            )
            | None => heard.done_with(),
        };
        self.tell(session_id, plan, standing, None).await;
    }

    /// Does `work` in a task of its own, which [`ChatBuilders::stop`] waits
    /// for.
    fn on_the_side(&self, work: impl Future<Output = ()> + Send + 'static) {
        let mut making = self.making();
        while making.try_join_next().is_some() {}
        making.spawn_on(work, &self.handle);
    }

    /// Notes the plan the helper made, in the place of an older one. Every
    /// screen has been told by the time this returns, so a plan's card is
    /// never on show before its plan can be answered.
    ///
    /// `apps` are the apps the person named on the way to it.
    async fn note(&self, session: &str, plan: Plan, apps: Vec<String>) -> BuilderAnswer {
        let Ok(secret) = crate::private_storage::random_secret() else {
            return BuilderAnswer::Failed {
                message: "Sovra could not note the plan just now. Try again.".to_owned(),
            };
        };
        let id = PlanId::new(format!("plan-{secret}"));
        let mut told = Vec::new();
        {
            let mut plans = self.plans();
            let planning = plans.entry(session.to_owned()).or_default();
            let replaced = planning.noted(id.clone(), plan.clone(), self.next());
            planning.about(apps.clone());
            if let Some((older, standing)) = replaced {
                told.push((session.to_owned(), older, standing));
            }
            told.extend(forget_the_oldest(&mut plans));
        }
        for (chat, plan, standing) in told {
            self.tell(&chat, plan, standing, None).await;
        }
        self.tell(session, id.clone(), PlanStanding::Waiting, None)
            .await;
        BuilderAnswer::PlanNoted {
            plan: id,
            noted: plan,
            apps,
        }
    }

    /// What the desk answered, in the words of the list of actions it decides
    /// with.
    fn in_words(&self, answer: HelperAnswer) -> BuilderAnswer {
        BuilderAnswer::from_desk(answer, &self.desk.catalogue())
    }

    /// What the list of workflows calls this one. When another one has its name too, a
    /// number tells the two apart there.
    async fn called(&self, view: &WorkflowView) -> String {
        let rows = match self.desk.list().await {
            HelperAnswer::Listed { workflows } => workflows,
            // Its name alone is right too.
            HelperAnswer::Opened { .. }
            | HelperAnswer::Created { .. }
            | HelperAnswer::Changed { .. }
            | HelperAnswer::WaitingForPerson { .. }
            | HelperAnswer::Refused(_)
            | HelperAnswer::Failed { .. } => Vec::new(),
        };
        rows.into_iter()
            .find(|row| row.id == view.id)
            .map_or_else(|| view.definition.title.clone(), |row| row.shown_as)
    }

    /// One workflow as it is now. No screen is told that it was read.
    async fn read(
        &self,
        desk: &DeskReader,
        workflow: &WorkflowId,
    ) -> Result<Box<WorkflowView>, BuilderAnswer> {
        match desk.read(workflow).await {
            HelperAnswer::Opened { view } => Ok(view),
            // The desk says in its own words why it cannot be read.
            other @ (HelperAnswer::Listed { .. }
            | HelperAnswer::Created { .. }
            | HelperAnswer::Changed { .. }
            | HelperAnswer::WaitingForPerson { .. }
            | HelperAnswer::Refused(_)
            | HelperAnswer::Failed { .. }) => Err(self.in_words(other)),
        }
    }

    /// Makes the one workflow plan `id` was approved for, and settles the
    /// approval by what the desk did.
    async fn make(
        &self,
        session: &str,
        turn: &Turn,
        (id, approved): (PlanId, ApprovedPlan),
        name: String,
        description: String,
    ) -> BuilderAnswer {
        let answer = turn
            .desk
            .ask(HelperRequest::CreateDraft {
                // Sent, and announced, under the helper's mark
                // (`helper_request_id`), which the desk's request puts on
                // whatever number it is given.
                request_id: self.next(),
                title: name,
                description,
                // What it has to say it says here, until it is run from another chat.
                chat: Some(session.to_owned()),
            })
            .await;
        let HelperAnswer::Created { view } = answer else {
            // Nothing was made, so the approval stands and the helper can try
            // again.
            if let Some(planning) = self.plans().get_mut(session) {
                planning.not_made(&id);
            }
            return self.in_words(answer);
        };
        let made = {
            let mut plans = self.plans();
            // Read while the plans are held, as a reply that ends does it.
            let going = !turn.over.load(Ordering::SeqCst);
            // A chat that was forgotten meanwhile has nothing to go on with.
            let mut forgotten = Planning::default();
            plans.get_mut(session).unwrap_or(&mut forgotten).made(
                &id,
                view.id.clone(),
                turn.number,
                going,
            )
        };
        // The desk answers its asker before it tells the screens, and works
        // through one queue. Once it has answered one thing more, the screens
        // have heard of the new workflow, and only then of which plan it is.
        let _ = self.desk.list().await;
        self.tell_where_it_stands(session, id, made).await;
        BuilderAnswer::Created {
            view,
            from: Some(Box::new(approved)),
        }
    }
}

impl Shared {
    /// Makes the one workflow the person asked for in their message, with everything the
    /// first change puts into it. Gives back the workflow as it was made, empty, and what
    /// the desk said to the change.
    async fn make_as_asked(
        &self,
        session: &str,
        turn: &Turn,
        request: Request,
        edits: Vec<Edit>,
    ) -> Result<(Box<WorkflowView>, HelperAnswer), BuilderAnswer> {
        let names = edits.iter().find_map(|edit| {
            if let Edit::Rename { title, .. } = edit {
                title.clone()
            } else {
                None
            }
        });
        // A name the desk will not have is given up for a plain one.
        let names = [
            names.unwrap_or_else(|| request.asks().name()),
            NEW_WORKFLOW.to_owned(),
        ];
        let mut made = None;
        let mut why_not = None;
        for title in names {
            let answer = turn
                .desk
                .ask(HelperRequest::CreateDraft {
                    request_id: self.next(),
                    title,
                    description: String::new(),
                    chat: Some(session.to_owned()),
                })
                .await;
            match answer {
                HelperAnswer::Created { view } => {
                    made = Some(view);
                    break;
                }
                other @ HelperAnswer::Refused(_) => why_not = Some(other),
                other @ (HelperAnswer::Listed { .. }
                | HelperAnswer::Opened { .. }
                | HelperAnswer::Changed { .. }
                | HelperAnswer::WaitingForPerson { .. }
                | HelperAnswer::Failed { .. }) => {
                    why_not = Some(other);
                    break;
                }
            }
        }
        let Some(empty) = made else {
            // Nothing was made, so the same reply can try again.
            if let Some(planning) = self.plans().get_mut(session)
                && !turn.over.load(Ordering::SeqCst)
            {
                planning.put_back(request);
            }
            return Err(match why_not {
                Some(answer) => self.in_words(answer),
                None => BuilderAnswer::Failed {
                    message: "Sovra could not make the workflow just now. Try again.".to_owned(),
                },
            });
        };
        let (plan, id) = (request.id().clone(), empty.id.clone());
        let (standing, forgotten) = {
            let mut plans = self.plans();
            // Read while the plans are held, as a reply that ends does it.
            let going = !turn.over.load(Ordering::SeqCst);
            let planning = plans.entry(session.to_owned()).or_default();
            let (standing, older) = planning.made_as_asked(request, id.clone(), going);
            let older = older.map(|(plan, standing)| (session.to_owned(), plan, standing));
            let mut over = forget_the_oldest(&mut plans);
            over.extend(older);
            (standing, over)
        };
        for (chat, plan, standing) in forgotten {
            self.tell(&chat, plan, standing, None).await;
        }
        // As for a plan's workflow: the screens have heard of it by then.
        let _ = self.desk.list().await;
        self.tell_where_it_stands(session, plan, standing).await;
        let answer = turn
            .desk
            .ask(HelperRequest::ApplyEdits {
                id: id.clone(),
                edits,
            })
            .await;
        if matches!(answer, HelperAnswer::Changed { .. })
            && let Some(planning) = self.plans().get_mut(session)
        {
            planning.changed(&id);
        }
        Ok((empty, answer))
    }
}

/// Keeps the plans of [`MAX_PLANS_KEPT`] chats. The chat whose plan was made longest ago is
/// forgotten first: it plans again before it builds, which is the safe way to forget. Gives
/// back what the screens are to be told of the ones that are gone.
fn forget_the_oldest(
    plans: &mut BTreeMap<String, Planning>,
) -> Vec<(String, PlanId, PlanStanding)> {
    let mut told = Vec::new();
    while plans.len() > MAX_PLANS_KEPT {
        let Some(oldest) = plans
            .iter()
            .min_by_key(|(_, planning)| planning.noted_at())
            .map(|(chat, _)| chat.clone())
        else {
            break;
        };
        if let Some((plan, now)) = plans
            .remove(&oldest)
            .and_then(|planning| planning.forgotten())
        {
            told.push((oldest, plan, now));
        }
    }
    told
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
    pub(crate) fn new(
        desk: DeskReader,
        services: ServicesNow,
        events: Sender<Event>,
        handle: &Handle,
    ) -> Self {
        Self {
            shared: Arc::new(Shared {
                desk,
                services,
                events,
                count: AtomicU64::new(0),
                plans: Mutex::new(BTreeMap::new()),
                plans_from: Mutex::default(),
                twice: Mutex::new(BTreeMap::new()),
                making: Mutex::new(JoinSet::new()),
                telling: tokio::sync::Mutex::new(()),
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
    /// workflow tools. `context` is the chat as it was when the message was
    /// sent.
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
        context: Option<&ConversationContext>,
        mark: impl Into<TurnMark>,
    ) -> Option<WorkflowTurn> {
        let mark = mark.into();
        self.forget_a_plan_of_another_group(session_id, &mark);
        self.turn_of(session_id, skills, unattended, prompt, context, mark)
    }

    /// The person chose another group for this chat, or none, since its plan was made.
    /// The plan can hold words of the group from before, so the helper does not get it.
    fn forget_a_plan_of_another_group(&self, session_id: &str, mark: &TurnMark) {
        let from = self.shared.plans_from().get(session_id).copied();
        if mark.may_read(from) {
            return;
        }
        self.shared.plans_from().remove(session_id);
        let planning = self.shared.plans().remove(session_id);
        if let Some((plan, now)) = planning.and_then(|planning| planning.forgotten()) {
            let (told, session) = (Arc::clone(&self.shared), session_id.to_owned());
            self.shared.on_the_side(async move {
                told.tell_where_it_stands(&session, plan, now).await;
            });
        }
    }

    fn turn_of(
        &self,
        session_id: &str,
        skills: &SkillCatalog,
        unattended: bool,
        prompt: &str,
        context: Option<&ConversationContext>,
        mark: TurnMark,
    ) -> Option<WorkflowTurn> {
        offered(session_id, skills, unattended).then(|| {
            // An answer on the way to a plan is one more message of that turn.
            let open = context
                .and_then(ConversationContext::open_ask)
                .filter(|_| asks_for_a_plan(prompt, None).is_none());
            let beside = context.and_then(ConversationContext::open_workflow);
            let about_it = beside.is_some() && is_only_words(prompt);
            // A message about a workflow that is there may be for that one. A plan that waits
            // is in nobody's way: one that is asked for now takes its place.
            let asks = || !about_it && !is_workflow_chat(session_id) && asks_in_plain_words(prompt);
            let plans = asks_for_a_plan(prompt, open.map(|open| open.ask))
                .or_else(|| asks().then_some(PlanAsk::New));
            let before = open.map(|open| open.said.clone());
            let apps = self.apps_named(session_id, plans, before.as_deref(), prompt);
            let services = self.shared.services.now();
            // Read out of the person's own message alone. One that waits for an app has a
            // plan on a card, with the button for it.
            let request = asks_to_make(prompt, open)
                .filter(|_| plans == Some(PlanAsk::New))
                .filter(|request| !waits_for_an_app(request, &apps, &services));
            let may_make = if plans.is_none() && !about_it {
                MayMake::of(prompt, &apps, &services)
            } else {
                MayMake::No
            };
            let gives_way =
                request.is_some() && wants_it_done_in_any_way(before.as_deref().unwrap_or(prompt));
            let message = Message {
                said: prompt.to_owned(),
                before: context.map(written_before),
                beside: beside.cloned(),
                about_it,
                apps,
                plans: plans.is_some(),
                request,
                gives_way,
                may_make,
            };
            WorkflowTurn {
                builder: Arc::new(self.port(session_id, message, mark)),
                words: asked_for(skills, prompt),
                plans,
                before,
                message: prompt.to_owned(),
            }
        })
    }

    /// The apps a plan made in this turn is about, as the person said it. A plan that is
    /// still waiting and is changed keeps the ones it had, unless one is to be left out.
    fn apps_named(
        &self,
        session_id: &str,
        plans: Option<PlanAsk>,
        before: Option<&str>,
        prompt: &str,
    ) -> Vec<String> {
        let had = match plans {
            Some(PlanAsk::New) => Vec::new(),
            Some(PlanAsk::Changed) | None => self
                .shared
                .plans()
                .get(session_id)
                .map_or_else(Vec::new, Planning::apps_of_the_waiting),
        };
        let said = before.into_iter().chain([prompt]);
        apps_said(had, said, &self.shared.services.now())
    }

    /// Why this press of **Build it** does nothing yet: an app the plan needs is not there.
    pub(crate) fn why_it_waits(&self, command: &PlanCommand) -> Option<String> {
        let PlanCommand::Build {
            session_id,
            plan,
            assumptions,
        } = command
        else {
            return None;
        };
        self.shared.plans().get(session_id)?.why_it_waits(
            plan,
            assumptions,
            &self.shared.services.now(),
        )
    }

    /// Whether this message has to reach the helper with its workflow tools,
    /// though files are attached to the chat: answering from files has none.
    pub(crate) fn takes(
        &self,
        session_id: &str,
        skills: &SkillCatalog,
        unattended: bool,
        prompt: &str,
        context: Option<&ConversationContext>,
    ) -> bool {
        let mark = TurnMark::default();
        self.turn_of(session_id, skills, unattended, prompt, context, mark)
            .is_some_and(|turn| turn.builds() || turn.builder.turn.message.about_it)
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
                let services = self.shared.services.now();
                let answered = self.shared.plans().get_mut(&session_id).map_or(
                    Err(PlanStanding::Forgotten),
                    |planning| {
                        // The card holds its button back for the same reason. A press can
                        // come from an older screen, and an app can go away meanwhile.
                        if planning
                            .why_it_waits(&plan, &assumptions, &services)
                            .is_some()
                        {
                            tracing::info!(%session_id, "a plan waits for an app it needs");
                            return Err(PlanStanding::Waiting);
                        }
                        planning.approve(&plan, &assumptions)
                    },
                );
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
        let (latest, standing) = planning.latest()?;
        (latest == plan).then_some(standing)
    }

    /// The person deleted this chat, and its plan goes with it. A workflow
    /// that is being built there is on screen beside other chats too, so the
    /// screens hear that nobody will say any more when that is over.
    pub(crate) fn forget(&self, session_id: &str) {
        self.shared.plans_from().remove(session_id);
        let planning = self.shared.plans().remove(session_id);
        if let Some((plan, now @ PlanStanding::Built { .. })) =
            planning.and_then(|planning| planning.forgotten())
        {
            let (told, session) = (Arc::clone(&self.shared), session_id.to_owned());
            self.shared.on_the_side(async move {
                told.tell_where_it_stands(&session, plan, now).await;
            });
        }
    }

    fn port(&self, session_id: &str, message: Message, mark: TurnMark) -> ChatPort {
        ChatPort {
            shared: Arc::clone(&self.shared),
            session: session_id.to_owned(),
            turn: Arc::new(Turn {
                number: self.shared.next(),
                desk: self.shared.desk.for_turn(mark.clone()),
                mark,
                over: AtomicBool::new(false),
                gave_way: AtomicBool::new(false),
                goes_on: message.said.trim() == BUILD_IT,
                message,
                making: tokio::sync::Mutex::new(()),
                compared: Mutex::new(Vec::new()),
                left_out: Mutex::new(BTreeSet::new()),
                unheard: Mutex::new(BTreeSet::new()),
            }),
        }
    }
}

/// What the person wrote in the chat before the message that is answered now.
fn written_before(context: &ConversationContext) -> String {
    let theirs = context
        .messages()
        .iter()
        .filter(|message| message.speaker == sovra_core::SaidBy::Person);
    let theirs: Vec<_> = theirs.map(|message| message.text()).collect();
    theirs.join("\n")
}

/// A message of the person's, as a turn begins with it.
#[derive(Debug, Default)]
struct Message {
    said: String,
    /// What the person wrote in this chat before it, a message on each line. `None` when
    /// the chat did not come with the message.
    before: Option<String>,
    /// The workflow that was on the screen beside the chat when the message
    /// was sent, with the mark on that says the message is about it.
    beside: Option<WorkflowId>,
    /// Whether the message is about that workflow and nothing else.
    about_it: bool,
    /// The apps the person named on the way to a plan, this message included.
    apps: Vec<String>,
    /// Whether the person asked for a plan or a workflow in it.
    plans: bool,
    /// What the person asked for in it, when it asks for a workflow and that is made at
    /// once ([`asks_to_make`]).
    request: Option<String>,
    /// Whether that names no workflow, so that something else will do when a workflow
    /// cannot ([`TurnFacts::gives_way`]).
    gives_way: bool,
    /// Whether the helper may make a workflow by itself, when it asks for none.
    may_make: MayMake,
}

/// One turn of the helper's: the reply to one message.
struct Turn {
    /// Later for a later turn.
    number: u64,
    /// What it may read and what its answer can hold, and the desk as it may read it.
    mark: TurnMark,
    desk: DeskReader,
    /// Whether its reply is over. Set and read while the plans are held.
    over: AtomicBool,
    /// Whether a workflow was tried and cannot do what the message asks for
    /// ([`WorkflowTurn::gives_way`]).
    gave_way: AtomicBool,
    /// Whether this is the message a press on **Build it** or **Carry on**
    /// sends. It approves nothing: it says which message an approval is for.
    goes_on: bool,
    /// The message this answers.
    message: Message,
    /// Held while a change is made that may make the workflow, so that two calls at once
    /// make one.
    making: tokio::sync::Mutex<()>,
    /// How many steps there were each time the helper was asked in this turn to compare
    /// the plan with what it made.
    compared: Mutex<Vec<usize>>,
    /// The steps the helper was told it left out, or made into another thing, when it
    /// wrote them all again. When it does the same once more it means to.
    left_out: Mutex<BTreeSet<Gone>>,
    /// What the helper was told its call leaves out of the person's words about a
    /// question. Each is told once.
    unheard: Mutex<BTreeSet<LeftOut>>,
}

impl Turn {
    /// What the person asked for, while a workflow may still come of it.
    fn request(&self) -> Option<&str> {
        let request = self.message.request.as_deref();
        request.filter(|_| !self.gave_way.load(Ordering::SeqCst))
    }
}

/// The reply of one turn while it is being written. Whatever ends it ends
/// this: a plan's card says that the helper is building its workflow for
/// exactly as long. Dropped by itself it broke off, which is how Stop, an
/// error and a newer message end a reply.
pub(crate) struct Writing {
    port: Arc<ChatPort>,
    well: bool,
}

impl Writing {
    /// The reply is over. `well` says whether it came to its end by itself.
    pub(crate) fn ended(mut self, well: bool) {
        self.well = well;
    }
}

impl Drop for Writing {
    fn drop(&mut self) {
        let ChatPort {
            shared,
            session,
            turn,
        } = &*self.port;
        let news = {
            let mut plans = shared.plans();
            turn.over.store(true, Ordering::SeqCst);
            let news = plans
                .get_mut(session)
                .and_then(|planning| planning.turn_over(turn.number, self.well));
            if plans.get(session).is_some_and(Planning::is_empty) {
                plans.remove(session);
            }
            news
        };
        if let Some((plan, now)) = news {
            let (told, session) = (Arc::clone(shared), session.clone());
            shared.on_the_side(async move {
                told.tell_where_it_stands(&session, plan, now).await;
            });
        }
    }
}

/// One message from the person, in a chat whose helper has the workflow tools.
pub(crate) struct WorkflowTurn {
    builder: Arc<ChatPort>,
    /// What the person asked for, when they used the shortcut.
    words: Option<String>,
    /// The plan this message asks for, by itself or as an answer on the way.
    plans: Option<PlanAsk>,
    /// What the person wrote since they asked, when this is such an answer.
    before: Option<String>,
    message: String,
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
    /// asked for a plan or answers a question on the way to one, or approved a
    /// plan and this is the message that sends the helper on. It goes to the
    /// helper's workflow tools, whatever else its words could be taken for.
    pub(crate) fn builds(&self) -> bool {
        self.plans.is_some() || self.to_build().is_some()
    }

    /// What is said when the chosen AI can use no tools. The press on **Build
    /// it** is not to be sent again as a message: that would build nothing, and
    /// the plan's card has the way on.
    pub(crate) fn needs_tools(&self) -> &'static str {
        if self.to_build().is_some() {
            "The AI you chose cannot build a workflow, because it cannot use Sovra’s tools. \
             Choose another AI in Models."
        } else {
            "The AI you chose cannot build a workflow, because it cannot use Sovra’s tools. \
             Choose another AI in Models, then send your message again."
        }
    }

    /// Whether the message was written under the mark **About** a workflow. It is about
    /// that workflow alone, also where its words sound like a question about files.
    pub(crate) fn about_it(&self) -> bool {
        self.builder.turn.message.about_it
    }

    /// Whether what is written in this chat is likely about a workflow, so it
    /// is not taken for a request to write a program.
    pub(crate) fn about_a_workflow(&self) -> bool {
        self.builds()
            || self.builder.turn.message.about_it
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
    /// So it is with a change of the plan, and with an answer on the way to one.
    pub(crate) fn judged_by(&self) -> Option<String> {
        if let Some(plan) = self.to_build() {
            return Some([plan.lines, plan.assumptions].concat().join("\n"));
        }
        let mut work = match self.plans? {
            PlanAsk::New => Vec::new(),
            PlanAsk::Changed => self
                .waiting()
                .map_or_else(Vec::new, |plan| [plan.lines, plan.assumptions].concat()),
        };
        work.extend(self.before.clone());
        if work.is_empty() {
            return None;
        }
        work.push(self.message.clone());
        Some(work.join("\n"))
    }

    /// The plan on this chat's card, when the person has not answered it.
    fn waiting(&self) -> Option<Plan> {
        match self.builder.fact()? {
            PlanFact::Waiting(plan) => Some(plan),
            PlanFact::Approved(_) | PlanFact::Built { .. } | PlanFact::Declined(_) => None,
        }
    }

    /// The reply to this message begins. It is over when what this gives back
    /// is.
    pub(crate) async fn writing(&self) -> Writing {
        // Held from here on, so nothing that follows can leave a card saying
        // that the helper is at work.
        let writing = Writing {
            port: Arc::clone(&self.builder),
            well: false,
        };
        if self.builder.turn.goes_on {
            self.builder.worked_on(true).await;
        }
        self.builder.heard_from_the_person();
        self.builder.notes_the_request();
        writing
    }

    /// Whether this turn has made a workflow of the message.
    pub(crate) fn made_one(&self) -> bool {
        self.builder.made_now().is_some()
    }

    /// No workflow comes of this message, so nothing in this turn makes one any more: it is
    /// answered as an ordinary one ([`TurnFacts::without_the_request`]).
    pub(crate) fn gives_way(&self) {
        self.builder.turn.gave_way.store(true, Ordering::SeqCst);
        let mut plans = self.builder.shared.plans();
        if let Some(planning) = plans.get_mut(&self.builder.session) {
            planning.drop_request(self.builder.turn.number);
        }
    }

    /// The approved plan this very message is to build, or to go on building.
    /// An approval whose workflow was not made stays, and a later message
    /// about something else is not one to build it.
    fn to_build(&self) -> Option<ApprovedPlan> {
        self.builder
            .turn
            .goes_on
            .then(|| {
                self.builder
                    .shared
                    .plans()
                    .get(&self.builder.session)
                    .and_then(|planning| planning.to_build().cloned())
            })
            .flatten()
    }

    /// Makes the empty workflow of the plan the person has just approved, when
    /// this message is the one their press sent. The helper is then handed the
    /// workflow, the plan and how steps are written at once, and has one call
    /// to make. When the desk makes none, the approval stands and the helper
    /// can still ask for it with `workflow_create`.
    ///
    /// Called when it is known that an AI with tools is about to answer:
    /// nothing is made for one that could not fill it.
    pub(crate) async fn made_ready(&self) {
        let name = {
            let plans = self.builder.shared.plans();
            plans
                .get(&self.builder.session)
                .filter(|_| self.builder.turn.goes_on)
                .and_then(|planning| planning.approved().map(ApprovedPlan::name))
        };
        let Some(name) = name else { return };
        // Its words are the plan's first line, or the helper's, or the
        // person's: a name the desk will not have is given up for a plain one.
        for name in [name, NEW_WORKFLOW.to_owned()] {
            match self.builder.create(name, String::new()).await {
                BuilderAnswer::Refused(_) => {}
                BuilderAnswer::Failed { message } => {
                    tracing::warn!(%message, "the workflow of an approved plan was not made");
                    return;
                }
                BuilderAnswer::Created { .. }
                | BuilderAnswer::Listed { .. }
                | BuilderAnswer::Read { .. }
                | BuilderAnswer::Actions(_)
                | BuilderAnswer::SavedForms(_)
                | BuilderAnswer::PlanNoted { .. }
                | BuilderAnswer::Applied { .. }
                | BuilderAnswer::WaitingForPerson { .. } => return,
            }
        }
    }

    /// What is true of this chat as the turn begins, for the helper: the plan
    /// as the person left it, and the workflows "it" can mean, each as it is
    /// now. The desk is asked only for a chat that has a workflow, and tells no
    /// screen.
    pub(crate) async fn facts(&self) -> TurnFacts {
        let ChatPort { shared, turn, .. } = &*self.builder;
        let plan = self.builder.fact();
        let made = match &plan {
            Some(PlanFact::Built { workflow, .. }) => Some(workflow.clone()),
            Some(PlanFact::Waiting(_) | PlanFact::Approved(_) | PlanFact::Declined(_)) | None => {
                None
            }
        };
        let build_now = self.to_build().is_some();
        let own = self.builder.own_workflow().await;
        let catalogue = shared.desk.catalogue();
        let easy = |view: &WorkflowView| EasyWorkflow::of(&view.definition, &catalogue);
        let mut facts = TurnFacts {
            plans: self.plans,
            build_now,
            about_it: turn.message.about_it,
            request: turn.message.request.clone(),
            gives_way: turn.message.gives_way,
            may_make: turn.message.may_make,
            plan,
            ..TurnFacts::default()
        };
        if build_now
            && let Some(workflow) = &made
            && let Ok(view) = self.builder.read(workflow).await
        {
            facts.to_fill = Some(easy(&view));
        }
        let known = |workflow: Option<WorkflowId>| async {
            let view = self.builder.read(&workflow?).await.ok()?;
            Some(NamedWorkflow {
                is: Some(easy(&view)),
                title: view.definition.title.clone(),
                on: view.on,
                undone: view.can_redo,
                id: view.id,
            })
        };
        facts.belongs_to = known(own).await;
        facts.open = known(turn.message.beside.clone()).await;
        facts.made_here = known(made).await;
        let services = shared.services.now();
        facts.needs = self.needs(&services, &facts);
        if facts.needs.is_empty()
            && facts.changes().is_none()
            && !build_now
            && sounds_like_every_time(&self.message)
        {
            facts.needs = Needs::of_plan(&turn.message.apps, &[], &services, &BTreeSet::new());
            facts.may_plan = facts.needs.why_it_waits().is_some();
        }
        // A plan is made on these turns, or steps are likely to be written. On
        // any other the helper asks for this with a tool, and most need none of
        // it.
        if facts.planning().is_some()
            || facts.makes().is_some()
            || facts.to_fill.is_some()
            || facts.belongs_to.is_some()
            || facts.open.is_some()
            || facts.may_make_one()
        {
            facts.guide = Some(easy_guide(&catalogue, &pickable_actions(), None));
        }
        let mut about = facts.needs.services();
        if !facts.ends_with_a_plan() {
            about.extend(Needs::services_named(&self.message, &services));
            for known in [&facts.belongs_to, &facts.open, &facts.made_here] {
                if let Some(workflow) = known
                    && let Ok(view) = self.builder.read(&workflow.id).await
                {
                    about.extend(apps_used(&view));
                }
            }
        }
        let apps = app_guides(&catalogue, &services, &about, None);
        facts.apps = match apps_in_words(&apps, &catalogue) {
            Some(words) => AppsTold::Told(words),
            None if connected_apps(&catalogue).is_empty() => AppsTold::NoneThere,
            None => AppsTold::NoneNamed,
        };
        // How a step is written is most of what the tools say, and a plan has no steps.
        // Where a workflow is changed after all, `workflow_actions` tells it.
        // On an ordinary turn the note tells it, so that the tools read the same each time.
        if (facts.guide.is_some() || facts.only_workflows())
            && !facts.ends_with_a_plan()
            && !facts.may_make_one()
        {
            facts.step_schema = Some(easy_step_schema(&catalogue, &pickable_actions(), &apps));
        }
        facts
    }

    /// What this turn needs of the person's apps: the ones of the plan it makes or builds,
    /// and otherwise the ones the message asks for.
    fn needs(&self, services: &[McpService], facts: &TurnFacts) -> Needs {
        let opened = BTreeSet::new();
        if facts.planning().is_some() || facts.makes().is_some() {
            return Needs::of_plan(&self.builder.turn.message.apps, &[], services, &opened);
        }
        if facts.build_now {
            let plans = self.builder.shared.plans();
            return plans
                .get(&self.builder.session)
                .map_or_else(Needs::default, |planning| planning.needs_to_build(services));
        }
        let about_a_workflow = facts.open.is_some() || facts.belongs_to.is_some();
        Needs::of_message(&self.message, about_a_workflow, services, &opened)
    }
}

/// The connections the steps of a workflow use, by what they are saved under.
fn apps_used(view: &WorkflowView) -> BTreeSet<String> {
    view.definition
        .outline()
        .iter()
        .filter_map(|row| match row.step {
            Step::Do(step) => connected_tool(&step.action).map(|(service, _)| service.to_owned()),
            Step::AskMeFirst(_) | Step::If(_) | Step::Wait(_) | Step::Stop(_) => None,
        })
        .collect()
}

/// Why no plan is shown. The helper goes on in the same reply.
fn no_plan_first() -> Refused {
    Refused::plain("No plan is shown: nothing has to be connected first.").with_fix(
        "When the person asks for something regular or for a workflow, make it now, in this reply: \
         one call of workflow_edit with \"name\", \"when\" and \"steps\". Otherwise answer their \
         message.",
    )
}

/// Why the helper makes no workflow of a message by itself.
fn nobody_asked() -> Refused {
    Refused::plain(
        "No workflow was made: the person's message asks for nothing that is done regularly.",
    )
    .with_fix(
        "Do what they ask now, with your other tools, and answer them. When you think that a \
         workflow would help, ask in one short question whether you shall make one.",
    )
}

/// Whether a part of a call holds anything.
fn says_something(part: &Json) -> bool {
    match part {
        Json::Null => false,
        Json::Bool(_) | Json::Number(_) => true,
        Json::String(words) => !words.trim().is_empty(),
        Json::Array(items) => !items.is_empty(),
        Json::Object(parts) => !parts.is_empty(),
    }
}

/// The port of one chat.
struct ChatPort {
    shared: Arc<Shared>,
    session: String,
    turn: Arc<Turn>,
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
    /// The latest plan of this chat, as it stands.
    fn fact(&self) -> Option<PlanFact> {
        self.shared
            .plans()
            .get(&self.session)
            .and_then(Planning::fact)
    }

    /// This turn goes on building the workflow of this chat's plan, because
    /// the person `asked` for that or because it changes it.
    async fn worked_on(&self, asked: bool) {
        let news = self
            .shared
            .plans()
            .get_mut(&self.session)
            .and_then(|planning| planning.worked_on(self.turn.number, asked));
        if let Some((plan, now)) = news {
            self.shared
                .tell_where_it_stands(&self.session, plan, now)
                .await;
        }
    }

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
        let turn = Arc::clone(&self.turn);
        self.shared.on_the_side(async move {
            let made = shared.make(&session, &turn, taken, name, description).await;
            // Nobody listens when the reply was stopped.
            let _ = reply.send(made);
        });
        answer.await.unwrap_or_else(|_| BuilderAnswer::Failed {
            message: "Sovra could not make the workflow just now. Try again.".to_owned(),
        })
    }

    /// One workflow as it is now, if this turn may read it.
    async fn read(&self, workflow: &WorkflowId) -> Result<Box<WorkflowView>, BuilderAnswer> {
        self.shared.read(&self.turn.desk, workflow).await
    }

    /// The workflow whose own chat this is.
    async fn own_workflow(&self) -> Option<WorkflowId> {
        if !is_workflow_chat(&self.session) {
            return None;
        }
        let HelperAnswer::Listed { workflows } = self.turn.desk.list().await else {
            return None;
        };
        workflows
            .into_iter()
            .map(|row| row.id)
            .find(|id| workflow_chat_id(id) == self.session)
    }

    /// The workflow that was made from this chat's plan.
    fn made_here(&self) -> Option<WorkflowId> {
        self.shared
            .plans()
            .get(&self.session)
            .and_then(|planning| planning.workflow().cloned())
    }

    /// Notes what the person asks for in the message this turn answers, so that the first
    /// change it makes can make a workflow of it.
    fn notes_the_request(&self) {
        if let Some(request) = &self.turn.message.request {
            self.notes(request);
        }
    }

    fn notes(&self, request: &str) {
        let message = &self.turn.message;
        let Ok(secret) = crate::private_storage::random_secret() else {
            tracing::warn!("a request for a workflow could not be noted");
            return;
        };
        let id = PlanId::new(format!("plan-{secret}"));
        let noted = self.shared.next();
        self.shared
            .plans()
            .entry(self.session.clone())
            .or_default()
            .asked_for(id, request, message.apps.clone(), noted, self.turn.number);
    }

    /// The workflow this turn has made of the person's message.
    fn made_now(&self) -> Option<WorkflowId> {
        let plans = self.shared.plans();
        let planning = plans.get(&self.session)?;
        planning.made_in(self.turn.number).cloned()
    }

    /// Whether this turn is there to put everything into a new workflow, or has made one.
    fn builds(&self) -> bool {
        self.turn.goes_on || self.turn.request().is_some() || self.made_now().is_some()
    }

    /// The one workflow this turn is there for: the one of the plan it builds, the one it
    /// has made, or the one the person's message is about.
    fn for_one(&self) -> Option<WorkflowId> {
        let made = self.made_now();
        if made.is_some() || self.turn.request().is_some() {
            made
        } else if self.turn.goes_on {
            self.made_here()
        } else {
            self.turn
                .message
                .beside
                .clone()
                .filter(|_| self.turn.message.about_it)
        }
    }

    /// The workflow a call is for: the one it names, and otherwise the only one
    /// "it" can mean here. When this chat has two, the helper has to say which.
    async fn meant(&self, named: Option<WorkflowId>) -> Result<Box<WorkflowView>, BuilderAnswer> {
        let made = self.made_here();
        let mut meant: Vec<WorkflowId> = Vec::new();
        let for_one = self.for_one();
        let has_one = for_one.is_some();
        if let Some(one) = for_one {
            meant.push(one);
        } else {
            let own = self.own_workflow().await;
            for one in [own, self.turn.message.beside.clone(), made]
                .into_iter()
                .flatten()
            {
                if !meant.contains(&one) {
                    meant.push(one);
                }
            }
        }
        if let Some(named) = named {
            let read = self.read(&named).await;
            // This turn is there for one workflow, and no other has the name that
            // was given: an id is long, and easily copied wrong.
            return match meant.as_slice() {
                [one] if read.is_err() && has_one => self.read(one).await,
                _ => read,
            };
        }
        match meant.as_slice() {
            [one] => self.read(one).await,
            several => {
                let reason = if several.is_empty() {
                    "This chat has no workflow of its own, and the call does not say which one \
                     it is for in \"workflow\"."
                } else {
                    "This chat has more than one workflow, and the call does not say which one \
                     it is for in \"workflow\"."
                };
                Err(BuilderAnswer::Refused(Refused::plain(reason).with_fix(
                    "Give the workflow's id, which workflow_list gives back.",
                )))
            }
        }
    }

    /// What the person told in this chat: what they wrote, and the plan as they approved
    /// it. `None` when Sovra does not know all of it.
    fn told(&self) -> Option<String> {
        let mut told = vec![
            self.turn.message.before.clone()?,
            self.turn.message.said.clone(),
        ];
        let plans = self.shared.plans();
        if let Some(plan) = plans.get(&self.session).and_then(Planning::to_build) {
            told.extend(plan.lines.iter().chain(&plan.assumptions).cloned());
        }
        Some(told.join("\n"))
    }

    /// The edits a call means, with Sovra's own questions among them. A place the helper
    /// made up is refused, and once so is what leaves out the person's words.
    fn read_call(&self, asked: &ChangeAsked, on: &On<'_>) -> Result<EditsAsked, Refused> {
        let made = edits_asked(asked, on)?;
        place_faults(on.workflow, &made.edits, on.catalogue)?;
        match self.is_unheard(asked, &made, on) {
            Some(refused) => Err(refused),
            None => Ok(made),
        }
    }

    /// Whether a call on an ordinary turn is there to make a workflow: it holds steps, changes
    /// none that is there, and names no workflow this can mean.
    async fn is_a_new_one(&self, named: Option<&WorkflowId>, asked: &ChangeAsked) -> bool {
        let message = &self.turn.message;
        let gave_way = self.turn.gave_way.load(Ordering::SeqCst);
        if (message.plans && !gave_way) || message.about_it || self.turn.goes_on {
            return false;
        }
        let is_whole = says_something(&asked.steps)
            && [&asked.edits, &asked.after, &asked.before]
                .iter()
                .all(|part| !says_something(part));
        let is_there = if let Some(named) = named {
            self.read(named).await.is_ok()
        } else {
            // The one "it" can mean in this chat, unless this has a name of its own and the
            // person asks for something regular.
            let is_one_here = message.beside.is_some()
                || self.made_here().is_some()
                || is_workflow_chat(&self.session);
            is_one_here && !(says_something(&asked.name) && message.may_make == MayMake::Yes)
        };
        is_whole && !is_there
    }

    /// Whether a plan would only be one more thing to read and to press: the person did not
    /// ask to see one, no card is there, and nothing has to be connected first.
    fn needs_no_plan(&self, plan: &Plan, apps: &[String]) -> bool {
        let services = self.shared.services.now();
        let lines: Vec<&str> = plan.lines.iter().map(String::as_str).collect();
        let needs = Needs::of_plan(apps, &lines, &services, &BTreeSet::new());
        let is_there = matches!(
            self.fact(),
            Some(PlanFact::Waiting(_) | PlanFact::Declined(_))
        );
        !self.turn.message.plans && !is_there && needs.why_it_waits().is_none()
    }

    /// The first change of a reply to a message that asks for a workflow. It makes the
    /// workflow and all that goes into it, so a call Sovra does not take, and a reply that
    /// only asks something, leave nothing behind.
    async fn make_as_asked(&self, named: Option<WorkflowId>, asked: &ChangeAsked) -> BuilderAnswer {
        // A name that is no workflow's is one the helper made up for the new one.
        if let Some(named) = named
            && self.read(&named).await.is_ok()
        {
            return BuilderAnswer::Refused(
                Refused::plain(
                    "This message asks for a new workflow, and the call names one that is there \
                     in \"workflow\".",
                )
                .with_fix(
                    "Leave \"workflow\" out. To change the other one, the person opens it first.",
                ),
            );
        }
        let catalogue = self.shared.desk.catalogue();
        let zone = crate::local_zone().unwrap_or_else(LocalZone::utc);
        let told = self.told();
        let nothing_yet = Definition::draft(WorkflowId::from(NOT_MADE), "");
        let on = On {
            workflow: &nothing_yet,
            catalogue: &catalogue,
            now: crate::now(),
            zone: &zone,
            steps_are_all: false,
            told: told.as_deref(),
        };
        let EditsAsked { edits, asked_first } = match self.read_call(asked, &on) {
            Ok(made) => made,
            Err(refused) => return BuilderAnswer::Refused(refused),
        };
        // What the desk would refuse makes nothing either.
        let only_by_itself = self.turn.message.may_make == MayMake::IfItStartsByItself;
        let decision = decide(
            &nothing_yet,
            &edits,
            Proposer::Helper,
            // Nothing that does not exist yet starts by itself.
            false,
            0,
            &catalogue,
        );
        let has_steps = match decision {
            Decision::Apply(applied) | Decision::Wait(applied) => {
                if only_by_itself && applied.definition.when == When::ByHand {
                    return BuilderAnswer::Refused(nobody_asked());
                }
                !applied.definition.steps.is_empty()
            }
            Decision::Refuse(refusal) => {
                return self.shared.in_words(HelperAnswer::Refused(refusal));
            }
        };
        if !has_steps {
            return BuilderAnswer::Refused(
                Refused::plain("No workflow is made yet: the call has no steps.")
                    .with_fix("Send the whole call again, with every step in \"steps\"."),
            );
        }
        let taken = self
            .shared
            .plans()
            .get_mut(&self.session)
            .and_then(|planning| planning.take_request(self.turn.number));
        let Some(request) = taken else {
            return BuilderAnswer::Refused(
                Refused::plain("No workflow was made: the person asks for none now.")
                    .with_fix("Answer the message they wrote, and end your reply."),
            );
        };
        // In a task of its own, for the same reason as in `create`.
        let (reply, answer) = oneshot::channel();
        let (shared, session) = (Arc::clone(&self.shared), self.session.clone());
        let turn = Arc::clone(&self.turn);
        self.shared.on_the_side(async move {
            let made = shared.make_as_asked(&session, &turn, request, edits).await;
            let _ = reply.send(made);
        });
        match answer.await {
            Ok(Ok((empty, answer))) => self.answered(&empty, answer, asked_first, &on).await,
            Ok(Err(answer)) => answer,
            Err(_) => BuilderAnswer::Failed {
                message: "Sovra could not make the workflow just now. Try again.".to_owned(),
            },
        }
    }

    /// Makes one change: the call is read as the edits it means, and the desk decides the
    /// rest.
    async fn change(&self, named: Option<WorkflowId>, asked: &ChangeAsked) -> BuilderAnswer {
        // Held also where it is not yet known whether this makes one.
        let _one_at_a_time = self.turn.making.lock().await;
        if self.made_now().is_none() {
            if self.turn.request().is_some() {
                return self.make_as_asked(named, asked).await;
            }
            if self.is_a_new_one(named.as_ref(), asked).await {
                if self.turn.message.may_make == MayMake::No {
                    return BuilderAnswer::Refused(nobody_asked());
                }
                self.notes(&self.turn.message.said);
                return self.make_as_asked(None, asked).await;
            }
        }
        let view = match self.meant(named).await {
            Ok(view) => view,
            Err(answer) => return answer,
        };
        // Another one can be read. The person sees which one is changed.
        if self.for_one().is_some_and(|one| one != view.id) {
            return BuilderAnswer::Refused(
                Refused::plain(
                    "This message is about one workflow, and the call names another one in \
                     \"workflow\".",
                )
                .with_fix(
                    "Leave \"workflow\" out. To change the other one, the person opens it first.",
                ),
            );
        }
        let desk = &self.turn.desk;
        // The list of actions the desk will decide this change with.
        let catalogue = desk.catalogue();
        let zone = crate::local_zone().unwrap_or_else(LocalZone::utc);
        let told = self.told();
        let on = On {
            workflow: &view.definition,
            catalogue: &catalogue,
            now: crate::now(),
            zone: &zone,
            // As the words of this turn say it (`TurnFacts::told`).
            steps_are_all: self.turn.message.about_it
                && EasyWorkflow::of(&view.definition, &catalogue).is_written_again(),
            told: told.as_deref(),
        };
        let EditsAsked {
            edits,
            asked_first: questions,
        } = match self.read_call(asked, &on) {
            Ok(made) => made,
            Err(refused) => return BuilderAnswer::Refused(refused),
        };
        if let Some(refused) = self.is_there_already(&view, &edits, &questions, &on) {
            return BuilderAnswer::Refused(refused);
        }
        // A call that does nothing but take a step out is made for that. An empty list
        // can also be a list that was forgotten.
        let is_a_list = on.steps_are_all
            && !says_something(&asked.edits)
            && (asked.steps.as_array().is_some_and(Vec::is_empty)
                || edits
                    .iter()
                    .any(|edit| !matches!(edit, Edit::RemoveStep { .. })));
        if is_a_list
            && let Some(refused) = self.is_forgotten(&view, asked, &edits, &catalogue, &zone)
        {
            return BuilderAnswer::Refused(refused);
        }
        let workflow = view.id.clone();
        let answer = desk
            .ask(HelperRequest::ApplyEdits {
                id: workflow.clone(),
                edits,
            })
            .await;
        if matches!(answer, HelperAnswer::Changed { .. }) {
            let own = self
                .shared
                .plans()
                .get_mut(&self.session)
                .is_some_and(|planning| {
                    planning.changed(&workflow);
                    planning.workflow() == Some(&workflow)
                });
            if own {
                self.worked_on(false).await;
            }
        }
        self.answered(&view, answer, questions, &on).await
    }

    /// What the desk answered to a change of `before`, with what Sovra has to add.
    async fn answered(
        &self,
        before: &WorkflowView,
        answer: HelperAnswer,
        questions: Vec<AskedFirst>,
        on: &On<'_>,
    ) -> BuilderAnswer {
        let waits = match &answer {
            HelperAnswer::WaitingForPerson { view, proposal } => view
                .proposals
                .iter()
                .find(|waiting| waiting.id == *proposal)
                .map(|waiting| {
                    let would_be = &waiting.would_be;
                    waiting_words(&before.definition, would_be, on.catalogue, on.zone)
                }),
            HelperAnswer::Listed { .. }
            | HelperAnswer::Opened { .. }
            | HelperAnswer::Created { .. }
            | HelperAnswer::Changed { .. }
            | HelperAnswer::Refused(_)
            | HelperAnswer::Failed { .. } => None,
        };
        let mut told = self.shared.in_words(answer);
        if let (BuilderAnswer::WaitingForPerson { says, .. }, Some(waits)) = (&mut told, waits) {
            *says = waits;
        }
        if let BuilderAnswer::Applied {
            view: now,
            compare,
            taken_out,
            asked_first,
            all_done,
            says,
            ..
        } = &mut told
        {
            *asked_first = questions;
            *compare = self.to_compare(now, on.catalogue).map(Box::new);
            *all_done = compare.is_none()
                && !now.report.needs_mending()
                && (self.is_filled(before, now) || self.is_changed(before, now, on));
            let called = self.shared.called(now).await;
            let asked = &self.turn.message.said;
            *says = built_words(
                asked,
                &before.definition,
                now,
                &called,
                on.catalogue,
                on.zone,
            );
            if on.steps_are_all {
                *taken_out = sentences(&before.definition, on.catalogue, on.zone)
                    .into_iter()
                    .filter(|line| {
                        let step = line.step.as_ref();
                        step.is_some_and(|step| now.definition.find(step).is_none())
                    })
                    .map(|line| line.to_string())
                    .collect();
            }
        }
        told
    }

    /// A reply to a message of the person begins, so what the helper was to ask them
    /// before can have been asked.
    fn heard_from_the_person(&self) {
        let now = self.turn.number;
        let mut twice = self.shared.twice();
        let Some(asked) = twice.get_mut(&self.session) else {
            return;
        };
        match asked.answered_in {
            None if asked.asked_in < now => asked.answered_in = Some(now),
            Some(before) if before < now => {
                twice.remove(&self.session);
            }
            None | Some(_) => {}
        }
    }

    /// Why a call is not taken the first time that leaves out what the person said about a
    /// question: that they answer in their own words, or what comes after a yes or a no.
    fn is_unheard(&self, asked: &ChangeAsked, made: &EditsAsked, on: &On<'_>) -> Option<Refused> {
        let mut told = self
            .turn
            .unheard
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let (lacks, refused) = left_out(asked, made, on, &self.asked_now(), &told)?;
        told.extend(lacks);
        Some(refused)
    }

    /// What this change is for, in the person's own words: the message of this turn, or
    /// the plan while it is built.
    fn asked_now(&self) -> String {
        let plans = self.shared.plans();
        let plan = plans.get(&self.session).filter(|_| self.turn.goes_on);
        if let Some(plan) = plan.and_then(Planning::to_build) {
            return plan.lines.join("\n");
        }
        let message = &self.turn.message;
        message.request.as_ref().unwrap_or(&message.said).clone()
    }

    /// Why a list of all steps that leaves some out or makes them into other ones, and is
    /// there for something else, is not taken the first time in a reply. A small AI
    /// forgets a step as easily as it takes one out, and then says that it is still there.
    fn is_forgotten(
        &self,
        view: &WorkflowView,
        asked: &ChangeAsked,
        edits: &[Edit],
        catalogue: &ActionCatalogue,
        zone: &LocalZone,
    ) -> Option<Refused> {
        let working = &view.definition;
        let applied = apply_edits(working, edits, catalogue).ok()?;
        let gone = steps_gone(working, &applied.definition);
        let mut told = self
            .turn
            .left_out
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if gone.iter().all(|step| told.contains(step)) {
            return None;
        }
        told.extend(gone.iter().cloned());
        // What is really different besides the steps, in the helper's own words.
        let starts = |edit: &Edit| matches!(edit, Edit::SetWhen { .. });
        let names = |edit: &Edit| matches!(edit, Edit::Rename { .. });
        let mut rest = serde_json::Map::new();
        if edits.iter().any(starts) {
            rest.insert("when".to_owned(), asked.when.clone());
        }
        if edits.iter().any(names) {
            rest.insert("name".to_owned(), asked.name.clone());
        }
        let rest = (!rest.is_empty()).then_some(Json::Object(rest));
        Some(Refused::for_gone(
            &gone,
            &sentences(working, catalogue, zone),
            &sentences(&applied.definition, catalogue, zone),
            &self.turn.message.said,
            rest.as_ref(),
        ))
    }

    /// Why a change is not made that puts a step into the workflow once more, unless
    /// the person has written since the helper was sent to ask them about it. `questions`
    /// are Sovra's own, and two of them can say the same.
    fn is_there_already(
        &self,
        view: &WorkflowView,
        edits: &[Edit],
        questions: &[AskedFirst],
        on: &On<'_>,
    ) -> Option<Refused> {
        let (working, catalogue) = (&view.definition, on.catalogue);
        // What the desk refuses it refuses in its own words.
        let applied = apply_edits(working, edits, catalogue).ok()?;
        let mut found = steps_twice(working, &applied.definition);
        found.retain(|twice| !questions.iter().any(|one| one.question == twice.step));
        if found.is_empty() {
            return None;
        }
        let steps: Vec<StepId> = found.iter().map(|twice| twice.like.clone()).collect();
        let mut asked = self.shared.twice();
        let may = asked.get(&self.session).is_some_and(|asked| {
            asked.workflow == view.id
                && asked.answered_in == Some(self.turn.number)
                && steps.iter().all(|step| asked.steps.contains(step))
        });
        if may {
            return None;
        }
        // As many chats as there are plans kept, the oldest goes.
        if asked.len() >= MAX_PLANS_KEPT
            && !asked.contains_key(&self.session)
            && let Some(oldest) = asked
                .iter()
                .min_by_key(|(_, asked)| asked.asked_in)
                .map(|(session, _)| session.clone())
        {
            asked.remove(&oldest);
        }
        asked.insert(
            self.session.clone(),
            AskTwice {
                workflow: view.id.clone(),
                steps,
                asked_in: self.turn.number,
                answered_in: None,
            },
        );
        Some(Refused::for_twice(
            &found,
            &sentences(working, catalogue, on.zone),
        ))
    }

    /// Whether one call has put the whole plan into its empty workflow: a step for every
    /// line. The line that says when it starts wants one too, so that a helper whose steps
    /// come one call at a time is not taken to be done.
    fn is_filled(&self, before: &WorkflowView, now: &WorkflowView) -> bool {
        if !self.builds() || !before.definition.steps.is_empty() {
            return false;
        }
        let lines = self
            .shared
            .plans()
            .get(&self.session)
            .filter(|planning| planning.workflow() == Some(&now.id))
            .and_then(Planning::to_build)
            .map(|plan| plan.lines.len());
        lines.is_some_and(|lines| now.definition.outline().len() >= lines)
    }

    /// Whether one call has made every change that the message asks for about the one
    /// workflow it is about.
    fn is_changed(&self, before: &WorkflowView, now: &WorkflowView, on: &On<'_>) -> bool {
        let (was, is) = (&before.definition, &now.definition);
        self.turn.message.about_it && does_all(&self.asked_now(), was, is, on.catalogue, on.zone)
    }

    /// The plan this turn builds, when the workflow may not do all of it yet and the
    /// helper is still to be asked to look at that. What is wrong in it comes first.
    fn to_compare(&self, view: &WorkflowView, catalogue: &ActionCatalogue) -> Option<ComparePlan> {
        if !self.builds() || view.report.needs_mending() {
            return None;
        }
        let compare = {
            let plans = self.shared.plans();
            let planning = plans.get(&self.session)?;
            let built = planning.workflow() == Some(&view.id);
            ComparePlan::of(
                planning.to_build().filter(|_| built)?,
                &view.definition,
                catalogue,
            )?
        };
        let mut before = self
            .turn
            .compared
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        // Asked again only when nothing was added since, and never a third time. Seen
        // live: the helper used the call after the first time to put a folder right.
        let again = match before.as_slice() {
            [] => true,
            [steps] => *steps == compare.steps,
            _ => false,
        };
        again.then(|| {
            before.push(compare.steps);
            compare
        })
    }
}

#[async_trait]
impl WorkflowBuilder for ChatPort {
    async fn ask(&self, request: BuilderRequest) -> BuilderAnswer {
        let desk = &self.turn.desk;
        let listed = || (desk.catalogue(), pickable_actions());
        match request {
            // Both read quietly: the screens are told nothing, so what the
            // person has open stays open.
            BuilderRequest::List => self.shared.in_words(desk.list().await),
            BuilderRequest::Read { workflow } => match self.meant(workflow).await {
                Ok(view) => self.shared.in_words(HelperAnswer::Opened { view }),
                Err(answer) => answer,
            },
            BuilderRequest::Actions { find, saved } => {
                let ((actions, pickable), find) = (listed(), find.as_deref());
                if saved {
                    BuilderAnswer::SavedForms(Box::new(guide(&actions, &pickable, find)))
                } else {
                    let services = self.shared.services.now();
                    // Without a word to look for, the apps this chat is about are told of
                    // at the start of the turn, and here is only which there are.
                    let apps = match find {
                        Some(find) => app_guides(&actions, &services, &BTreeSet::new(), Some(find)),
                        None => Vec::new(),
                    };
                    let connected = match find {
                        Some(_) => Vec::new(),
                        None => connected_apps(&actions),
                    };
                    let guide = easy_guide(&actions, &pickable, find).with_apps(apps, &connected);
                    BuilderAnswer::Actions(Box::new(guide))
                }
            }
            BuilderRequest::Plan(plan) => {
                let plan = plan.without_examples(self.told().as_deref());
                let apps = self.turn.message.apps.clone();
                if self.needs_no_plan(&plan, &apps) {
                    return BuilderAnswer::Refused(no_plan_first());
                }
                match self.turn.mark.holds() {
                    Some(from) => (self.shared.plans_from()).insert(self.session.clone(), from),
                    None => self.shared.plans_from().remove(&self.session),
                };
                self.shared.note(&self.session, plan, apps).await
            }
            BuilderRequest::Create { name, description } => self.create(name, description).await,
            BuilderRequest::Change { workflow, asked } => self.change(workflow, &asked).await,
        }
    }
}

#[cfg(test)]
mod tests;
