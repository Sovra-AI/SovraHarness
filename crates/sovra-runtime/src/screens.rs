//! Screens an AI made for this person. Opens them, answers their requests and tells
//! the AI whether they really worked. The page is untrusted: every request is bound to
//! the screen Sovra opened, checked by the rules in `sovra_core::screens`, and anything
//! that may change something waits for the person.

mod packages;

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use async_channel::Sender;
use serde_json::{Value, json};
use sovra_core::Event;
use sovra_core::artifacts::{Artifact, ArtifactDraft, ArtifactKind, ArtifactSource};
use sovra_core::chat_group::{FromGroup, LEFT_OUT, may_read};
use sovra_core::mcp::{RemoteCall, RemoteToolCaller, TOOL_FAILED_TEXT, ToolAccess, ToolOffer};
use sovra_core::plugins::{PluginStore, WorkspaceOutcome, WorkspaceReply};
use sovra_core::screens::{
    MAX_SCREEN_ANSWER_BYTES, MAX_SCREEN_REQUESTS_PER_MINUTE, Permission, ScreenAction, ScreenBuilt,
    ScreenChange, ScreenCheck, ScreenCommand, ScreenDraft, ScreenEvent, ScreenMaker,
    ScreenQuestion, ScreenRequest, ScreenSource, ScreenSpec, ScreenStep, SeenAnswer,
    UNKEPT_SCREEN_DAYS, UNKEPT_SCREEN_MESSAGE, bind_sources, describe_request, design_notes,
    permission, screen_data_id, stray_details, unknown_detail,
};
use tokio::sync::oneshot;

use crate::artifacts::ArtifactRuntime;

const MAX_OPEN: usize = 4;
/// Away from plugin page sessions, so the two never share a browser origin.
const FIRST_SESSION: u64 = 1 << 40;
const CALL_TIMEOUT: Duration = Duration::from_secs(60);
/// With a call after it, still inside the page bridge's 200 second limit.
const ANSWER_TIMEOUT: Duration = Duration::from_secs(120);
/// How long a build waits to see the screen run before saying nobody looked.
const CHECK_TIMEOUT: Duration = Duration::from_secs(if cfg!(test) { 1 } else { 25 });

type Offers = Box<dyn Fn(&str) -> Vec<ToolOffer> + Send + Sync>;

/// The connected tools each chat has called, by service and tool name.
#[derive(Clone, Default)]
pub(crate) struct TriedTools(Arc<Mutex<BTreeSet<(String, String, String)>>>);

impl TriedTools {
    pub(crate) fn note(&self, call: &RemoteCall) {
        let mut tried = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        // A forgotten call costs one repeated look, so a full list just starts again.
        if tried.len() >= 4_096 {
            tried.clear();
        }
        tried.insert((
            call.session_id.clone(),
            call.service_id.clone(),
            call.tool.clone(),
        ));
    }

    fn has(&self, chat: &str, source: &ScreenSource) -> bool {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .contains(&(
                chat.to_owned(),
                source.service_id.clone(),
                source.tool.clone(),
            ))
    }
}

#[derive(Clone)]
pub(crate) struct ScreenRuntime {
    inner: Arc<Inner>,
    /// For the AI of one turn: the group whose words what it writes can hold.
    turn: Option<FromGroup>,
}

struct Inner {
    artifacts: ArtifactRuntime,
    store: Option<Arc<dyn PluginStore>>,
    offers: Offers,
    caller: Arc<dyn RemoteToolCaller>,
    events: Sender<Event>,
    tried: TriedTools,
    packages: packages::Packages,
    next: AtomicU64,
    state: Mutex<State>,
    tasks: Mutex<Vec<tokio::task::JoinHandle<()>>>,
}

#[derive(Default)]
struct State {
    sessions: BTreeMap<u64, Session>,
    /// Builds waiting to hear how their screen ran, by screen id.
    checks: BTreeMap<String, oneshot::Sender<ScreenCheck>>,
    /// The screen each chat last built, changed or opened.
    latest: BTreeMap<String, String>,
    /// How far each chat has come towards a new screen.
    steps: BTreeMap<String, Steps>,
    /// What the person allowed, when there is no storage to keep it in.
    allowed: BTreeMap<String, Vec<String>>,
}

#[derive(Default)]
struct Steps {
    researched: bool,
    /// The turn the person was last asked in.
    asked: Option<String>,
    /// How many drafts went back from the design review.
    reviewed: u8,
}

struct Session {
    id: String,
    chat: String,
    spec: Arc<ScreenSpec>,
    last_request: u32,
    busy: bool,
    recent: VecDeque<Instant>,
    question: Option<(u32, oneshot::Sender<bool>)>,
    /// Its latest answers, so a question can name a record instead of a number.
    seen: VecDeque<SeenAnswer>,
}

impl std::fmt::Debug for ScreenRuntime {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("ScreenRuntime")
    }
}

impl ScreenRuntime {
    pub(crate) fn new(
        artifacts: ArtifactRuntime,
        store: Option<Arc<dyn PluginStore>>,
        offers: Offers,
        caller: Arc<dyn RemoteToolCaller>,
        events: Sender<Event>,
        packages: Option<std::path::PathBuf>,
    ) -> Self {
        Self {
            inner: Arc::new(Inner {
                artifacts,
                store,
                offers,
                caller,
                events,
                tried: TriedTools::default(),
                packages: packages::Packages {
                    directory: packages,
                },
                next: AtomicU64::new(FIRST_SESSION),
                state: Mutex::default(),
                tasks: Mutex::default(),
            }),
            turn: None,
        }
    }

    pub(crate) fn tried(&self) -> TriedTools {
        self.inner.tried.clone()
    }

    /// For the AI of a turn whose answer can hold `turn`. It reads and changes no screen
    /// that can hold another group's words.
    pub(crate) fn maker(&self, turn: Option<FromGroup>) -> Arc<dyn ScreenMaker> {
        Arc::new(Self {
            turn,
            ..self.clone()
        })
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.inner
            .state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    async fn emit(&self, event: ScreenEvent) {
        let _ = self.inner.events.send(Event::Screens(event)).await;
    }

    fn spawn(
        &self,
        handle: &tokio::runtime::Handle,
        job: impl Future<Output = ()> + Send + 'static,
    ) {
        let mut tasks = self
            .inner
            .tasks
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        tasks.retain(|task| !task.is_finished());
        tasks.push(handle.spawn(job));
    }

    pub(crate) fn stop(&self) {
        for task in self
            .inner
            .tasks
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .drain(..)
        {
            task.abort();
        }
    }

    /// Removes screens nobody chose to keep and nobody changed for a while.
    pub(crate) fn tidy(&self, handle: &tokio::runtime::Handle) {
        let artifacts = self.inner.artifacts.clone();
        self.spawn(handle, async move {
            let before = crate::now().millis() - UNKEPT_SCREEN_DAYS * 24 * 60 * 60 * 1000;
            for old in artifacts.screens().await.unwrap_or_default() {
                if old.source.message_id == UNKEPT_SCREEN_MESSAGE
                    && old.updated_at.millis() < before
                {
                    artifacts.delete(&old.id).await;
                }
            }
        });
    }

    /// Closing and answering happen at once; everything else has a task of its own.
    pub(crate) fn handle(&self, handle: &tokio::runtime::Handle, command: ScreenCommand) {
        let runtime = self.clone();
        match command {
            ScreenCommand::Close { session } => {
                self.state().sessions.remove(&session);
            }
            ScreenCommand::Answer {
                session,
                request,
                allow,
            } => {
                let question = self
                    .state()
                    .sessions
                    .get_mut(&session)
                    .and_then(|open| open.question.take_if(|(asked, _)| *asked == request));
                if let Some((_, answer)) = question {
                    let _ = answer.send(allow);
                }
            }
            ScreenCommand::Open {
                id,
                session_id,
                request_id,
            } => {
                self.spawn(handle, async move {
                    runtime.open(&id, &session_id, request_id).await;
                });
            }
            ScreenCommand::Allow {
                id,
                session_id,
                request_id,
            } => self.spawn(handle, async move {
                match runtime.allow(&id).await {
                    Ok(()) => runtime.open(&id, &session_id, request_id).await,
                    Err(message) => {
                        runtime
                            .emit(ScreenEvent::Failed {
                                request_id,
                                message,
                            })
                            .await;
                    }
                }
            }),
            ScreenCommand::Request { session, message } => {
                self.spawn(
                    handle,
                    async move { runtime.request(session, &message).await },
                );
            }
            ScreenCommand::Keep { id } => self.spawn(handle, async move {
                runtime
                    .inner
                    .artifacts
                    .update(&id, |screen| {
                        screen.source.message_id.clear();
                        Ok(())
                    })
                    .await
                    .ok();
            }),
            ScreenCommand::Restore { id, version } => self.spawn(handle, async move {
                let restored = runtime
                    .inner
                    .artifacts
                    .update(&id, |screen| {
                        let content = screen
                            .versions
                            .get(version)
                            .map(|old| old.content.clone())
                            .ok_or("That version is no longer here.")?;
                        ScreenSpec::parse(&content)?;
                        let title = screen.title.clone();
                        screen.edit(&title, &content, crate::now());
                        Ok(())
                    })
                    .await;
                if let Ok(screen) = restored {
                    runtime
                        .emit(ScreenEvent::Ready {
                            id: screen.id,
                            session_id: screen.source.session_id,
                        })
                        .await;
                }
            }),
        }
    }

    async fn load(&self, id: &str) -> Result<(Artifact, ScreenSpec), String> {
        let screen = self
            .inner
            .artifacts
            .get(id)
            .await
            .filter(|found| found.kind == ArtifactKind::Screen)
            .ok_or("This screen is no longer in your saved work.")?;
        let spec = ScreenSpec::parse(&screen.content)?;
        Ok((screen, spec))
    }

    async fn open(&self, id: &str, chat: &str, request_id: u64) {
        let failed = |message: String| ScreenEvent::Failed {
            request_id,
            message,
        };
        let opened = async {
            let (screen, spec) = self.load(id).await?;
            let allowed = self.allowed(id).await;
            let offers = (self.inner.offers)(chat);
            let waiting: Vec<_> = spec
                .waiting(|source| access(&offers, source), &allowed)
                .into_iter()
                .map(|source| {
                    (
                        source.label.clone(),
                        source.service_name.clone(),
                        access(&offers, source),
                    )
                })
                .collect();
            if !waiting.is_empty() {
                self.checked(id, ScreenCheck::WaitingForPermission);
                return Ok(ScreenEvent::NeedsPermission {
                    request_id,
                    id: id.to_owned(),
                    sources: waiting,
                });
            }
            let files = self.inner.packages.load(&spec.packages).await?;
            let page = Arc::new(spec.page(&screen.title, &files)?);
            let mut state = self.state();
            if state.sessions.len() >= MAX_OPEN {
                return Err("Four screens are already open. Close one first.".to_owned());
            }
            let session = self.inner.next.fetch_add(1, Ordering::Relaxed);
            state.latest.insert(chat.to_owned(), id.to_owned());
            state.sessions.insert(
                session,
                Session {
                    id: id.to_owned(),
                    chat: chat.to_owned(),
                    spec: Arc::new(spec),
                    last_request: 0,
                    busy: false,
                    recent: VecDeque::new(),
                    question: None,
                    seen: VecDeque::new(),
                },
            );
            Ok(ScreenEvent::Opened {
                request_id,
                session,
                id: id.to_owned(),
                page,
            })
        }
        .await;
        self.emit(opened.unwrap_or_else(failed)).await;
    }

    fn checked(&self, id: &str, outcome: ScreenCheck) {
        if let Some(waiting) = self.state().checks.remove(id) {
            let _ = waiting.send(outcome);
        }
    }

    async fn request(&self, session: u64, message: &str) {
        let request = match ScreenRequest::parse(message) {
            Ok(request) => request,
            Err(reason) => {
                // The page's own bridge sends only well-formed envelopes, so an
                // unreadable one means the page went around it.
                let Some(request_id) = request_number(message) else {
                    self.state().sessions.remove(&session);
                    self.emit(ScreenEvent::Closed { session, reason }).await;
                    return;
                };
                self.reply(session, request_id, Err(reason)).await;
                return;
            }
        };
        let request_id = request.request_id;
        let admitted = {
            let mut state = self.state();
            let Some(open) = state.sessions.get_mut(&session) else {
                return;
            };
            let now = Instant::now();
            while open
                .recent
                .front()
                .is_some_and(|at| now.duration_since(*at) > Duration::from_secs(60))
            {
                open.recent.pop_front();
            }
            if open.busy || request_id <= open.last_request {
                Err("Wait for the last request to finish.")
            } else if open.recent.len() >= MAX_SCREEN_REQUESTS_PER_MINUTE {
                open.last_request = request_id;
                Err("This screen is asking too often. Wait a minute, then try again.")
            } else {
                open.last_request = request_id;
                open.busy = true;
                open.recent.push_back(now);
                Ok((open.id.clone(), open.chat.clone(), Arc::clone(&open.spec)))
            }
        };
        let result = match admitted {
            Ok((id, chat, spec)) => {
                let result = self
                    .act(session, request_id, &id, &chat, &spec, request.action)
                    .await;
                if let Some(open) = self.state().sessions.get_mut(&session) {
                    open.busy = false;
                }
                result
            }
            Err(message) => Err(message.to_owned()),
        };
        self.reply(session, request_id, result).await;
    }

    async fn reply(&self, session: u64, request_id: u32, result: Result<Value, String>) {
        if !self.state().sessions.contains_key(&session) {
            return;
        }
        let outcome = match result {
            Ok(value) => WorkspaceOutcome::Ok { value },
            Err(message) => WorkspaceOutcome::Error { message },
        };
        self.emit(ScreenEvent::Replied {
            session,
            reply: WorkspaceReply {
                version: 1,
                request_id,
                outcome,
            },
        })
        .await;
    }

    async fn act(
        &self,
        session: u64,
        request: u32,
        id: &str,
        chat: &str,
        spec: &ScreenSpec,
        action: ScreenAction,
    ) -> Result<Value, String> {
        match action {
            ScreenAction::Data { name, arguments } => {
                let source = spec
                    .source(&name)
                    .ok_or_else(|| format!("This screen has no data called `{name}`."))?;
                self.data(session, request, id, chat, source, &arguments)
                    .await
            }
            ScreenAction::Recall {} => self.kept(screen_data_id(id)).await.map(|(_, value)| value),
            ScreenAction::Remember { value } => {
                self.keep(screen_data_id(id), value).await?;
                Ok(json!(true))
            }
            ScreenAction::Ask { text } => {
                self.emit(ScreenEvent::Draft { session, text }).await;
                Ok(json!(true))
            }
            ScreenAction::OpenLink { url } => {
                // The window opens the address itself when the person agrees.
                self.confirm(session, request, ScreenQuestion::Link(url))
                    .await?;
                Ok(json!(true))
            }
            ScreenAction::Loaded { problems } => {
                let outcome = if problems.is_empty() {
                    ScreenCheck::Working
                } else {
                    for message in &problems {
                        self.emit(ScreenEvent::Problem {
                            session,
                            message: message.clone(),
                        })
                        .await;
                    }
                    ScreenCheck::Problems(problems)
                };
                self.checked(id, outcome);
                Ok(json!(true))
            }
            ScreenAction::Problem { message } => {
                self.emit(ScreenEvent::Problem { session, message }).await;
                Ok(json!(true))
            }
            ScreenAction::Picked { part } => {
                self.emit(ScreenEvent::Picked { session, part }).await;
                Ok(json!(true))
            }
        }
    }

    async fn data(
        &self,
        session: u64,
        request: u32,
        id: &str,
        chat: &str,
        source: &ScreenSource,
        asked: &Value,
    ) -> Result<Value, String> {
        // Looked up for every request: a service may be paused or removed, or may say
        // something new about its tool, while the screen is open.
        let offers = (self.inner.offers)(chat);
        if !offers.iter().any(|offer| offers_source(offer, source)) {
            return Err(format!(
                "{} is not connected right now. Open Connections to turn it on.",
                source.service_name
            ));
        }
        let allowed = self.allowed(id).await;
        let arguments = source.arguments_with(asked);
        let schema = offers
            .iter()
            .find(|offer| offers_source(offer, source))
            .map(|offer| &offer.tool.input_schema);
        if let Some(problem) = schema.and_then(|schema| unknown_detail(schema, &arguments)) {
            return Err(format!("{}: {problem}", source.label));
        }
        match permission(source, access(&offers, source), asked, &allowed) {
            Permission::Run => {}
            Permission::Refuse => {
                return Err(format!(
                    "You have not allowed this screen to use {}. Reopen it to choose.",
                    source.service_name
                ));
            }
            Permission::Ask => {
                let seen: Vec<SeenAnswer> = self
                    .state()
                    .sessions
                    .get(&session)
                    .map(|open| open.seen.iter().cloned().collect())
                    .unwrap_or_default();
                let question = ScreenQuestion::Change(describe_request(source, &arguments, &seen));
                self.confirm(session, request, question).await?;
            }
        }
        // No chat id: the answer belongs to the screen, not to the conversation.
        let call = self.inner.caller.call(RemoteCall {
            service_id: source.service_id.clone(),
            tool: source.tool.clone(),
            arguments,
            session_id: String::new(),
        });
        let output = tokio::time::timeout(CALL_TIMEOUT, call)
            .await
            .map_err(|_| format!("{} took too long to answer.", source.service_name))??;
        let value = answer(&output.text, &source.service_name)?;
        if let Some(open) = self.state().sessions.get_mut(&session) {
            if open.seen.len() >= 6 {
                open.seen.pop_front();
            }
            open.seen.push_back(SeenAnswer {
                service_id: source.service_id.clone(),
                label: source.label.clone(),
                value: value.clone(),
            });
        }
        Ok(value)
    }

    /// Waits for the person. No answer, a closed screen and "no" all mean no.
    async fn confirm(
        &self,
        session: u64,
        request: u32,
        question: ScreenQuestion,
    ) -> Result<(), String> {
        let (answer, answered) = oneshot::channel();
        match self.state().sessions.get_mut(&session) {
            Some(open) => open.question = Some((request, answer)),
            None => return Err("This screen is closed.".into()),
        }
        self.emit(ScreenEvent::Ask {
            session,
            request,
            question,
        })
        .await;
        match tokio::time::timeout(ANSWER_TIMEOUT, answered).await {
            Ok(Ok(true)) => Ok(()),
            Ok(_) => Err("You chose not to do this.".into()),
            Err(_) => {
                if let Some(open) = self.state().sessions.get_mut(&session) {
                    open.question = None;
                }
                Err("Nobody answered, so nothing was sent.".into())
            }
        }
    }

    async fn kept(&self, name: String) -> Result<(u64, Value), String> {
        let store = self
            .inner
            .store
            .clone()
            .ok_or("Sovra cannot remember things for screens in this session.")?;
        tokio::task::spawn_blocking(move || store.workspace_data(&name, 1))
            .await
            .map_err(|_| "What this screen remembered could not be read.".to_owned())?
            .map(|data| (data.revision, data.value))
            .map_err(|error| error.to_string())
    }

    async fn keep(&self, name: String, value: Value) -> Result<(), String> {
        let (revision, _) = self.kept(name.clone()).await?;
        let store = self
            .inner
            .store
            .clone()
            .ok_or("Sovra cannot remember things for screens in this session.")?;
        tokio::task::spawn_blocking(move || store.save_workspace_data(&name, 1, revision, value))
            .await
            .map_err(|_| "This could not be remembered.".to_owned())?
            .map(|_| ())
            .map_err(|error| error.to_string())
    }

    /// What the person allowed this screen to look at. Kept apart from what the page
    /// can save, so a page can never allow itself anything.
    async fn allowed(&self, id: &str) -> Vec<String> {
        if let Some(allowed) = self.state().allowed.get(id) {
            return allowed.clone();
        }
        self.kept(allowed_id(id))
            .await
            .ok()
            .and_then(|(_, value)| serde_json::from_value(value.get("allowed")?.clone()).ok())
            .unwrap_or_default()
    }

    async fn allow(&self, id: &str) -> Result<(), String> {
        let (_, spec) = self.load(id).await?;
        let allowed: Vec<String> = spec.sources.iter().map(ScreenSource::digest).collect();
        if self.inner.store.is_some() {
            self.keep(allowed_id(id), json!({ "allowed": allowed }))
                .await?;
        } else {
            self.state().allowed.insert(id.to_owned(), allowed);
        }
        Ok(())
    }

    /// Puts a screen in front of the person and waits to hear how it ran.
    async fn show(&self, screen: Artifact, chat: &str) -> ScreenBuilt {
        let (tell, told) = oneshot::channel();
        {
            let mut state = self.state();
            state.checks.insert(screen.id.clone(), tell);
            state.latest.insert(chat.to_owned(), screen.id.clone());
        }
        self.emit(ScreenEvent::Ready {
            id: screen.id.clone(),
            session_id: chat.to_owned(),
        })
        .await;
        let outcome = if let Ok(Ok(outcome)) = tokio::time::timeout(CHECK_TIMEOUT, told).await {
            outcome
        } else {
            self.state().checks.remove(&screen.id);
            ScreenCheck::NotSeen
        };
        ScreenBuilt {
            id: screen.id,
            title: screen.title,
            outcome,
        }
    }

    async fn find(&self, chat: &str, which: &str) -> Result<Artifact, String> {
        let which = which.trim();
        let wanted = if which.is_empty() {
            self.state().latest.get(chat).cloned()
        } else {
            Some(which.to_owned())
        };
        let mut screens = self.inner.artifacts.screens().await?;
        screens.sort_by_key(|screen| std::cmp::Reverse(screen.updated_at));
        let found = match wanted {
            Some(wanted) => screens
                .iter()
                .find(|screen| screen.id == wanted)
                .or_else(|| {
                    screens
                        .iter()
                        .find(|screen| screen.title.eq_ignore_ascii_case(&wanted))
                }),
            // After a restart the chat's newest screen is the one meant.
            None => screens
                .iter()
                .find(|screen| screen.source.session_id == chat),
        };
        let may = |screen: &Artifact| may_read(self.turn, screen.source.from_group());
        if found.is_some_and(|screen| !may(screen)) {
            return Err(LEFT_OUT.to_owned());
        }
        found.cloned().ok_or_else(|| {
            let names: Vec<_> = screens
                .iter()
                .filter(|screen| may(screen))
                .take(20)
                .map(|screen| format!("“{}”", screen.title))
                .collect();
            if names.is_empty() {
                "There are no screens yet. Make one with build_screen.".to_owned()
            } else {
                format!("No such screen. These exist: {}.", names.join(", "))
            }
        })
    }
}

#[async_trait::async_trait]
impl ScreenMaker for ScreenRuntime {
    fn step(&self, session_id: &str, step: ScreenStep) {
        let mut state = self.state();
        let steps = state.steps.entry(session_id.to_owned()).or_default();
        match step {
            ScreenStep::Researched => steps.researched = true,
            ScreenStep::Asked { turn } => steps.asked = Some(turn),
        }
    }

    fn has_screen(&self, session_id: &str) -> bool {
        self.state().latest.contains_key(session_id)
    }

    fn may_ask(&self, session_id: &str) -> Result<(), String> {
        let state = self.state();
        match state.steps.get(session_id) {
            Some(steps) if steps.asked.is_some() => Err("They already answered your questions. Do not ask again: settle the rest with sensible choices and call `build_screen` now, in this reply.".into()),
            _ => Ok(()),
        }
    }

    fn ready(&self, session_id: &str, turn: &str, just_build: bool) -> Result<(), String> {
        let state = self.state();
        let steps = state.steps.get(session_id);
        if !steps.is_some_and(|steps| steps.researched) {
            return Err("Not built yet. Call `research_screen` first: it finds how good screens of this kind look and gives you the design rules.".into());
        }
        match steps.and_then(|steps| steps.asked.as_deref()) {
            Some(asked) if asked == turn => Err("Not built yet. The person has not answered your questions. End your reply now with one short sentence, and build when they answer.".into()),
            None if !just_build => Err("Not built yet. Call `ask_about_screen` first, so they get what they want. Use `just_build: true` only if they told you not to ask.".into()),
            _ => Ok(()),
        }
    }

    async fn build(&self, session_id: &str, draft: ScreenDraft) -> Result<ScreenBuilt, String> {
        let offers = (self.inner.offers)(session_id);
        let sources = bind_sources(draft.data, &offers)?;
        // A model that has not seen an answer guesses its field names, and the person
        // gets a screen full of blanks. Only tools that just read are safe to try.
        if let Some(source) = sources.iter().find(|source| {
            access(&offers, source) == ToolAccess::Reads
                && !self.inner.tried.has(session_id, source)
        }) {
            return Err(format!(
                "Nothing was built yet, because you have not seen what `{}` answers. Call `{}` now, then build the screen using the exact field names in its answer.",
                source.name,
                sovra_core::mcp::tool_alias(&source.service_id, &source.tool)
            ));
        }
        let mut spec = ScreenSpec::new(
            &draft.summary,
            &draft.html,
            &draft.css,
            &draft.script,
            sources,
        )?;
        if let Some(problem) = stray_details(&spec.script, &spec.sources, &offers) {
            return Err(problem);
        }
        let notes = design_notes(&spec);
        // Twice at most: a plain form may be right as it is, and nobody waits forever.
        let sent_back = {
            let mut state = self.state();
            let steps = state.steps.entry(session_id.to_owned()).or_default();
            steps.reviewed = steps.reviewed.saturating_add(1);
            steps.reviewed <= 2
        };
        if sent_back && !notes.is_empty() {
            return Err(format!(
                "Good start, not shown yet. Improve the design, then call build_screen again with the whole screen:\n- {}",
                notes.join("\n- ")
            ));
        }
        spec.look = draft.look;
        let linked = ScreenSpec::linked_packages(&draft.html, &draft.css);
        let wanted = spec.wanted_packages(&draft.packages, linked);
        spec.packages = self
            .inner
            .packages
            .gather(&wanted, &spec.basic_packages(), &[])
            .await?;
        self.inner.packages.load(&spec.packages).await?;
        let screen = self
            .inner
            .artifacts
            .save(ArtifactDraft {
                title: draft.title,
                kind: ArtifactKind::Screen,
                language: String::new(),
                content: spec.to_content(),
                source: ArtifactSource {
                    session_id: session_id.to_owned(),
                    message_id: UNKEPT_SCREEN_MESSAGE.into(),
                    author: "Sovra".into(),
                    shared_from: String::new(),
                    from_group: self.turn.map(Box::new),
                },
            })
            .await?;
        // The next new screen in this chat starts from its own research and answers.
        self.state().steps.remove(session_id);
        Ok(self.show(screen, session_id).await)
    }

    async fn change(&self, session_id: &str, change: ScreenChange) -> Result<ScreenBuilt, String> {
        let screen = self.find(session_id, &change.screen).await?;
        // A model whose draft was sent back reaches for any older screen with a similar
        // name. That one is somebody's finished work, not the new screen.
        {
            let state = self.state();
            let making = state
                .steps
                .get(session_id)
                .is_some_and(|steps| steps.asked.is_some() || steps.reviewed > 0);
            if making && state.latest.get(session_id) != Some(&screen.id) {
                return Err("Nothing was changed. That is an older saved screen. You are making a new one, so call `build_screen` with the whole improved screen.".into());
            }
        }
        let now = ScreenSpec::parse(&screen.content)?;
        let mut next = now.edited(&change.edits)?;
        let linked = ScreenSpec::linked_packages(
            change.html.as_deref().unwrap_or_default(),
            change.css.as_deref().unwrap_or_default(),
        );
        let look = change.look.unwrap_or(now.look);
        // What it already had stays, less the fonts of a look it is leaving.
        let asked = change.packages.unwrap_or_else(|| {
            now.packages
                .iter()
                .map(|package| package.name.clone())
                .filter(|name| look == now.look || !now.look.fonts().contains(&name.as_str()))
                .collect()
        });
        next.html = change.html.unwrap_or(next.html);
        next.css = change.css.unwrap_or(next.css);
        next.script = change.script.unwrap_or(next.script);
        let offers = (self.inner.offers)(session_id);
        if let Some(drafts) = change.data {
            next.sources = bind_sources(drafts, &offers)?;
        }
        if let Some(problem) = stray_details(&next.script, &next.sources, &offers) {
            return Err(problem);
        }
        let summary = change.summary.unwrap_or(next.summary);
        let mut next =
            ScreenSpec::new(&summary, &next.html, &next.css, &next.script, next.sources)?;
        next.look = look;
        let wanted = next.wanted_packages(&asked, linked);
        next.packages = self
            .inner
            .packages
            .gather(&wanted, &next.basic_packages(), &now.packages)
            .await?;
        self.inner.packages.load(&next.packages).await?;
        let title = change.title.unwrap_or_else(|| screen.title.clone());
        let content = next.to_content();
        let (was, turn) = (screen.content, self.turn);
        let changed = self
            .inner
            .artifacts
            .update(&screen.id, move |saved| {
                if saved.content != was {
                    return Err("The screen changed meanwhile. Read it again first.".into());
                }
                // It was read for this turn, so a mark it has is of the same group.
                let mark = match (saved.source.from_group(), turn) {
                    (Some(held), Some(turn)) => {
                        Some(held.and(turn).ok_or_else(|| LEFT_OUT.to_owned())?)
                    }
                    (held, turn) => held.or(turn),
                };
                saved.source.mark_from(mark);
                saved.edit(&title, &content, crate::now());
                Ok(())
            })
            .await?;
        Ok(self.show(changed, session_id).await)
    }

    async fn read(
        &self,
        session_id: &str,
        which: &str,
    ) -> Result<(String, String, ScreenSpec), String> {
        let screen = self.find(session_id, which).await?;
        let spec = ScreenSpec::parse(&screen.content)?;
        Ok((screen.id, screen.title, spec))
    }
}

fn allowed_id(id: &str) -> String {
    format!("ai.sovra.screen-allowed-{id}")
}

fn offers_source(offer: &ToolOffer, source: &ScreenSource) -> bool {
    offer.service_id == source.service_id && offer.tool.name == source.tool
}

fn access(offers: &[ToolOffer], source: &ScreenSource) -> ToolAccess {
    offers
        .iter()
        .find(|offer| offers_source(offer, source))
        .map_or(ToolAccess::Unknown, |offer| offer.tool.access)
}

fn request_number(message: &str) -> Option<u32> {
    let message: Value = serde_json::from_str(message).ok()?;
    u32::try_from(message.get("request_id")?.as_u64()?).ok()
}

/// Services answer in text. JSON becomes values the page can use; a failure notice
/// becomes an error, so a screen never shows it as if it were data.
fn answer(text: &str, service: &str) -> Result<Value, String> {
    if text == TOOL_FAILED_TEXT {
        return Err(format!("{service} could not do that. Try again."));
    }
    if text.len() > MAX_SCREEN_ANSWER_BYTES {
        return Err(format!(
            "{service} sent more than a screen can show. Ask for fewer at a time."
        ));
    }
    Ok(serde_json::from_str(text).unwrap_or_else(|_| Value::String(text.to_owned())))
}

#[cfg(test)]
mod tests;
