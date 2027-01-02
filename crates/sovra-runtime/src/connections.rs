//! Drives the personal messaging links (`WhatsApp`, Telegram) behind the core
//! `MessagingChannel` port: starts and resumes each link, turns adapter events into UI
//! events, persists the state, and answers incoming messages by running them through the
//! same prompt path as the chat window. One task owns the connection state. Stored
//! `WhatsApp` groups are also copied into a snapshot the schedule worker reads; that
//! snapshot is not cleared when `WhatsApp` disconnects.

mod messaging;

use std::collections::{BTreeMap, VecDeque};
use std::sync::Arc;

use async_channel::{Receiver, Sender};
use sovra_core::connection_catalogue::{
    CatalogueKind, LinkPhase, LinkProbe, PROBE_BOUND, ProbeReport,
};
use sovra_core::connections::{
    ANSWER_FAILED_REPLY, AddressBookSnapshot, BridgedMessage, ChannelError, ChannelEvent,
    ChannelKind, ChannelSession, ChannelSink, ChannelStartOptions, ConnectionCommand,
    ConnectionEvent, ConnectionsState, IncomingMessage, LinkedDevice, MessagingChannel,
    NO_MODEL_REPLY, PollOutcome, TELEGRAM_ASK_FOR_CODE_REPLY, TELEGRAM_LINKED_REPLY,
    TelegramStatus, WhatsAppQrTicket, WhatsAppStatus, channel_of_session, normalize_bot_token,
    normalize_phone_number, should_answer, should_record,
};
use sovra_core::people::PeopleTopic;
use sovra_core::{Command, Event, MemoryError, MemoryStore};

/// Message ids this computer sent recently; a service may mirror them back.
const SENT_IDS_REMEMBERED: usize = 200;

enum Input {
    /// The memory store, once the runtime has opened it.
    Store(Option<Arc<dyn MemoryStore>>),
    /// Sovra was unlocked, so what is saved can be read.
    Unlocked,
    Command(ConnectionCommand),
    PhoneReviews {
        chat: String,
        reply: tokio::sync::oneshot::Sender<Vec<serde_json::Value>>,
    },
    PhoneDecision {
        chat: String,
        id: String,
        choice: String,
        reply: tokio::sync::oneshot::Sender<bool>,
    },
    /// An event from a link's session, tagged with the session's generation so
    /// one from a session that was since stopped or replaced is dropped.
    Channel(ChannelKind, u64, ChannelEvent),
    /// Time to try a saved link again after it failed to come back.
    Retry {
        kind: ChannelKind,
        generation: u64,
    },
    /// A link finished opening (or failed to), off the actor's own task.
    Started {
        kind: ChannelKind,
        generation: u64,
        why: StartReason,
        result: Result<Arc<dyn ChannelSession>, ChannelError>,
        /// Dropped once the actor has taken (or stopped) the session. The
        /// starting task ends only then, and the link's next start waits for
        /// that task, so two sessions of one link are never open together.
        taken: tokio::sync::oneshot::Sender<()>,
    },
    Agent(Box<Event>),
    Messaging {
        session_id: String,
        turn: u64,
        request: sovra_core::communications::MessagingRequest,
        reply: tokio::sync::oneshot::Sender<Result<serde_json::Value, ChannelError>>,
    },
    ProbeDone {
        generation: u64,
        report: ProbeReport,
    },
    /// A background contact pull finished. A stale generation is ignored.
    ContactsPulled {
        generation: u64,
        pulled: Result<AddressBookSnapshot, ChannelError>,
    },
}

/// A saved messaging link, checked on its own during a catalogue refresh.
struct SavedLinkProbe {
    kind: CatalogueKind,
    channel: Arc<dyn MessagingChannel>,
}

#[async_trait::async_trait]
impl LinkProbe for SavedLinkProbe {
    fn kind(&self) -> CatalogueKind {
        self.kind
    }

    async fn probe(&self) -> Option<ProbeReport> {
        // The trait default, and any adapter that did not reach the service,
        // returns Ok(false). Reporting that as Linked would replace a live
        // "working on it" or "needs you" row until the next status event.
        let phase = match self.channel.check().await {
            Ok(false) => return None,
            Ok(true) => LinkPhase::Linked,
            Err(_) => LinkPhase::NeedsYou,
        };
        Some(ProbeReport {
            kind: self.kind,
            phase,
        })
    }
}

/// The adapters the composition root supplies; any may be missing in a build.
#[derive(Default, Clone)]
pub(crate) struct Channels {
    pub(crate) whatsapp: Option<Arc<dyn MessagingChannel>>,
    pub(crate) telegram: Option<Arc<dyn MessagingChannel>>,
}

/// Handle the runtime loop uses to hand work to the connections task.
#[derive(Clone)]
pub(crate) struct ConnectionsRuntime {
    inbox: Sender<Input>,
    messaging_available: bool,
    next_turn: Arc<std::sync::atomic::AtomicU64>,
    messaging_admission: Arc<tokio::sync::Semaphore>,
    owner_sessions: Arc<std::sync::RwLock<std::collections::BTreeSet<String>>>,
}

impl ConnectionsRuntime {
    pub(crate) fn start(
        channels: Channels,
        events: Sender<Event>,
        commands: Sender<Command>,
        handle: &tokio::runtime::Handle,
        probes: Vec<Arc<dyn LinkProbe>>,
        known_groups: Arc<tokio::sync::RwLock<Vec<sovra_core::connections::SyncedGroup>>>,
        known_people: Arc<tokio::sync::RwLock<sovra_core::people::PeopleBook>>,
    ) -> Self {
        let messaging_available = channels.whatsapp.is_some() || channels.telegram.is_some();
        let (inbox, rx) = async_channel::unbounded();
        let owner_sessions = Arc::new(std::sync::RwLock::new(std::collections::BTreeSet::new()));
        let actor = Actor {
            owner_sessions: owner_sessions.clone(),
            store: None,
            unread: false,
            events,
            commands,
            handle: handle.clone(),
            inbox: inbox.downgrade(),
            state: ConnectionsState::default(),
            whatsapp: Link::new(ChannelKind::WhatsApp, channels.whatsapp, &inbox),
            telegram: Link::new(ChannelKind::Telegram, channels.telegram, &inbox),
            pending_code: None,
            telegram_code: String::new(),
            telegram_guard: new_telegram_guard(),
            replies: BTreeMap::new(),
            queued: BTreeMap::new(),
            reply_sends: tokio::task::JoinSet::new(),
            people_burst: None,
            replies_leaving: Vec::new(),
            retries: BTreeMap::new(),
            messaging: messaging::MessagingState::default(),
            probes,
            refresh_generation: 0,
            refresh_tasks: Vec::new(),
            contact_generation: 0,
            contact_task: None,
            people_asked: false,
            known_groups,
            known_people,
        };
        drop(handle.spawn(actor.run(rx)));
        Self {
            inbox,
            messaging_available,
            next_turn: messaging::counter(),
            messaging_admission: messaging::admission(),
            owner_sessions,
        }
    }

    /// Runtime-authenticated own chats retain the owner's tools; other senders do not.
    pub(crate) fn private_access(&self, session_id: &str) -> bool {
        channel_of_session(session_id).is_none()
            || self
                .owner_sessions
                .read()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .contains(session_id)
    }

    /// The runtime opens its store after the event plumbing exists; saved state loads and
    /// saved links resume once it arrives.
    pub(crate) fn attach_store(&self, store: Option<Arc<dyn MemoryStore>>) {
        let _ = self.inbox.try_send(Input::Store(store));
    }

    /// For when Sovra is unlocked: reads the saved links if they could not be read before.
    pub(crate) fn unlocked(&self) -> impl Fn() + Send + Sync + 'static {
        let inbox = self.inbox.downgrade();
        move || {
            if let Some(inbox) = inbox.upgrade() {
                let _ = inbox.try_send(Input::Unlocked);
            }
        }
    }

    pub(crate) fn handle(&self, command: ConnectionCommand) {
        let _ = self.inbox.try_send(Input::Command(command));
    }

    /// Returns the sender the rest of the runtime emits on. Events for sessions that
    /// answer a linked service come here; everything else goes on to `ui_events` in order.
    pub(crate) fn route_events(
        &self,
        ui_events: Sender<Event>,
        handle: &tokio::runtime::Handle,
    ) -> Sender<Event> {
        let (tx, rx) = async_channel::unbounded::<Event>();
        let inbox = self.inbox.clone();
        drop(handle.spawn(async move {
            while let Ok(event) = rx.recv().await {
                if event
                    .session_id()
                    .is_some_and(|id| channel_of_session(id).is_some())
                {
                    let _ = inbox.try_send(Input::Agent(Box::new(event)));
                } else if ui_events.send(event).await.is_err() {
                    break;
                }
            }
        }));
        tx
    }
}

/// One service's adapter and its open session.
struct Link {
    kind: ChannelKind,
    channel: Option<Arc<dyn MessagingChannel>>,
    session: Option<Arc<dyn ChannelSession>>,
    // Weak: the task owns the link, so a strong sender would keep its own inbox open
    // and the task alive after the runtime drops its handle at shutdown.
    inbox: async_channel::WeakSender<Input>,
    /// Counts starts and stops. Every session's events carry the number it was
    /// started under; anything older comes from a session that is gone.
    generation: u64,
    /// The task draining a polling service's queue, stopped with the session.
    poller: Option<tokio::task::AbortHandle>,
    sent_ids: VecDeque<String>,
    /// The latest task opening this link. It may still be running, or be one
    /// whose link was since stopped; the next start waits for it either way.
    opening: Option<tokio::task::JoinHandle<()>>,
    /// A start for the current generation has not reported back yet.
    starting: bool,
    /// `generation`, readable by the opening tasks.
    current: Arc<std::sync::atomic::AtomicU64>,
    /// The generation at which saved credentials were last removed. A start
    /// that finishes after a later removal may have saved them again.
    forgotten_at: u64,
}

/// Why a link is being opened, which decides what a failure means.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StartReason {
    /// A saved link coming back: a failure is tried again later.
    Resume,
    /// A new link the person is making right now: a failure is shown to them.
    New,
}

impl Link {
    fn new(
        kind: ChannelKind,
        channel: Option<Arc<dyn MessagingChannel>>,
        inbox: &Sender<Input>,
    ) -> Self {
        Self {
            kind,
            channel,
            session: None,
            inbox: inbox.downgrade(),
            generation: 0,
            poller: None,
            sent_ids: VecDeque::new(),
            opening: None,
            starting: false,
            current: Arc::new(std::sync::atomic::AtomicU64::new(0)),
            forgotten_at: 0,
        }
    }

    /// Makes everything the current session still says count as stale, and
    /// stops its poll loop.
    fn retire(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.current
            .store(self.generation, std::sync::atomic::Ordering::SeqCst);
        self.starting = false;
        if let Some(poller) = self.poller.take() {
            poller.abort();
        }
    }

    fn has_saved_link(&self) -> bool {
        self.channel
            .as_ref()
            .is_some_and(|channel| channel.has_saved_link())
    }

    async fn stop(&mut self) {
        self.retire();
        if let Some(session) = self.session.take() {
            session.stop().await;
        }
    }

    async fn logout(&mut self) {
        self.retire();
        if let Some(session) = self.session.take() {
            session.logout().await;
        }
    }

    fn forget(&mut self) {
        self.forgotten_at = self.generation;
        if let Some(channel) = &self.channel
            && let Err(error) = channel.forget()
        {
            tracing::warn!(%error, service = self.kind.label(), "failed to remove saved credentials");
        }
    }

    fn remember_sent(&mut self, id: String) {
        self.sent_ids.push_back(id);
        while self.sent_ids.len() > SENT_IDS_REMEMBERED {
            self.sent_ids.pop_front();
        }
    }

    /// Starts opening the link on a task of its own; the actor hears how it
    /// went as [`Input::Started`]. The service is often asked something first
    /// (Telegram checks the token), and the actor must keep hearing clicks,
    /// messages and tools while that answer is on its way.
    fn begin_start(
        &mut self,
        options: ChannelStartOptions,
        why: StartReason,
        handle: &tokio::runtime::Handle,
    ) -> Result<(), ChannelError> {
        let Some(channel) = self.channel.clone() else {
            return Err(ChannelError::Unavailable(format!(
                "{} linking is not available in this build.",
                self.kind.label()
            )));
        };
        self.retire();
        self.starting = true;
        let (kind, generation, inbox) = (self.kind, self.generation, self.inbox.clone());
        let sink_inbox = inbox.clone();
        let sink: ChannelSink = Arc::new(move |event| {
            if let Some(inbox) = sink_inbox.upgrade() {
                let _ = inbox.try_send(Input::Channel(kind, generation, event));
            }
        });
        let earlier = self.opening.take();
        let current = self.current.clone();
        self.opening = Some(handle.spawn(async move {
            // One at a time: an earlier start is finished, and its session
            // taken or stopped, before this one touches the same saved link.
            if let Some(earlier) = earlier {
                let _ = earlier.await;
            }
            if current.load(std::sync::atomic::Ordering::SeqCst) != generation {
                // Stopped or replaced while waiting its turn.
                return;
            }
            let result = channel.start(options, sink).await;
            let (taken, done) = tokio::sync::oneshot::channel();
            let told = Input::Started {
                kind,
                generation,
                why,
                result,
                taken,
            };
            let undelivered = match inbox.upgrade() {
                Some(inbox) => inbox
                    .try_send(told)
                    .err()
                    .map(async_channel::TrySendError::into_inner),
                None => Some(told),
            };
            match undelivered {
                // The actor has gone (shutdown): nobody else will close this.
                Some(Input::Started {
                    result: Ok(session),
                    ..
                }) => session.stop().await,
                Some(_) => {}
                None => {
                    let _ = done.await;
                }
            }
        }));
        Ok(())
    }

    /// Keeps a session that opened, and its queue drained for services that poll.
    fn attach(&mut self, session: Arc<dyn ChannelSession>, handle: &tokio::runtime::Handle) {
        let poller = session.clone();
        let task = handle.spawn(async move {
            loop {
                match poller.poll().await {
                    PollOutcome::Again => {}
                    PollOutcome::Wait(pause) => tokio::time::sleep(pause).await,
                    PollOutcome::Finished => break,
                }
            }
        });
        self.poller = Some(task.abort_handle());
        self.session = Some(session);
    }
}

/// An answer being produced for one incoming message.
struct PendingReply {
    kind: ChannelKind,
    chat: String,
    message_id: String,
    text: String,
    /// When its answer was asked for (set again when it leaves the queue).
    started: tokio::time::Instant,
}

/// An automatic reply or service message that was sent, or was not.
struct SentReply {
    kind: ChannelKind,
    chat: String,
    text: String,
    /// The incoming message this answers; `None` for a service message, which
    /// is not recorded.
    message_id: Option<String>,
    result: Result<String, String>,
}

/// How long one automatic reply may take to leave before it is given up on.
const REPLY_SEND_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(30);
/// The longest pause a service may ask for that a send still waits out.
const MAX_SLOW_DOWN_WAIT: std::time::Duration = std::time::Duration::from_mins(1);
/// How many times one message waits out a "slow down" before giving up.
const MAX_SLOW_DOWNS: usize = 3;

/// Sends `text`, and when the service asks for a pause part-way, waits that
/// long and sends the rest, so a long answer is not left half delivered.
/// Each try has `each` to leave; the waits in between are not counted in it.
/// `Err(None)` means a try ran out of time.
async fn send_patiently(
    session: &dyn ChannelSession,
    chat: &str,
    text: &str,
    each: std::time::Duration,
) -> Result<String, Option<ChannelError>> {
    let mut rest = text.to_owned();
    let mut sent_before = false;
    for slow_downs in 0.. {
        let error = match tokio::time::timeout(each, session.send_text(chat, &rest)).await {
            Ok(Ok(id)) => return Ok(id),
            Ok(Err(error)) => error,
            Err(_) => return Err(None),
        };
        let ChannelError::SlowDown {
            retry_after,
            sent_parts,
            unsent,
            message,
        } = error
        else {
            return Err(Some(error));
        };
        sent_before |= sent_parts > 0;
        if slow_downs >= MAX_SLOW_DOWNS || retry_after > MAX_SLOW_DOWN_WAIT || unsent.is_empty() {
            // The adapter counts parts within one try; after an earlier try
            // that count would understate what reached the chat.
            let message = if sent_before && sent_parts == 0 {
                format!("Part of this message was sent, the rest was not. {message}")
            } else {
                message
            };
            return Err(Some(ChannelError::Failed(message)));
        }
        tokio::time::sleep(retry_after).await;
        rest = unsent;
    }
    Err(None)
}
/// An answer that has produced nothing final for this long no longer holds
/// back the next message in its chat.
const REPLY_STUCK_AFTER: std::time::Duration = std::time::Duration::from_mins(5);
/// Messages kept waiting per chat while an earlier one is answered.
const MAX_QUEUED_PER_CHAT: usize = 8;
/// A burst of address-book changes is told to the screen and saved at the
/// latest this long after it began.
const PEOPLE_BURST: std::time::Duration = std::time::Duration::from_millis(250);
/// The longest wait between tries to bring a saved link back.
const MAX_RETRY_WAIT_SECS: u64 = 300;

/// How long to wait before try number `attempt` (from 0): 5 s, 10 s, 20 s, up
/// to five minutes.
fn retry_wait(attempt: u32) -> std::time::Duration {
    let secs = 5u64.saturating_mul(1u64 << attempt.min(8));
    std::time::Duration::from_secs(secs.min(MAX_RETRY_WAIT_SECS))
}

fn new_telegram_guard() -> sovra_core::connections::TelegramLinkGuard {
    sovra_core::connections::TelegramLinkGuard::new(crate::now())
}

/// A fresh link code from the operating system's secure random source; `None`
/// when that source fails, in which case no code is offered at all.
fn random_telegram_code() -> Option<String> {
    let mut bytes = [0u8; 8];
    getrandom::fill(&mut bytes).ok()?;
    Some(sovra_core::connections::telegram_link_code_from_random(
        bytes,
    ))
}

struct Actor {
    store: Option<Arc<dyn MemoryStore>>,
    /// What is saved could not be reached, because Sovra is locked. `state` is then no
    /// more than a start, and is not saved over it.
    unread: bool,
    events: Sender<Event>,
    commands: Sender<Command>,
    handle: tokio::runtime::Handle,
    state: ConnectionsState,
    whatsapp: Link,
    telegram: Link,
    /// A `WhatsApp` phone-number code that arrived before the first QR code.
    pending_code: Option<String>,
    /// The code the Telegram bot's owner must send; set when a token is connected.
    telegram_code: String,
    /// The code's expiry, wrong-guess count and reply limit. In memory only: a
    /// restart always issues a fresh code with a fresh guard.
    telegram_guard: sovra_core::connections::TelegramLinkGuard,
    replies: BTreeMap<String, PendingReply>,
    /// Messages that arrived in a chat while its earlier message was still being
    /// answered, oldest first. Each gets its own answer, in order.
    queued: BTreeMap<String, VecDeque<(PendingReply, String)>>,
    /// Automatic replies and service messages on their way out. Sent off the
    /// actor's own task, each with a deadline, so a slow network never stops
    /// the actor from hearing clicks, messages and tools.
    reply_sends: tokio::task::JoinSet<SentReply>,
    /// Since when the address book has changes the screen and the store have
    /// not been told about. A burst of contact events is published once.
    /// When the current burst of contact events began, and whether any of
    /// them changed the book.
    people_burst: Option<(tokio::time::Instant, bool)>,
    /// Automatic replies being sent right now: service, chat and text.
    replies_leaving: Vec<(ChannelKind, String, String)>,
    /// The next try, and how many were made, for a saved link that failed to
    /// come back. Dropped when the link starts, stops or is replaced.
    retries: BTreeMap<ChannelKind, (u32, tokio::task::AbortHandle)>,
    messaging: messaging::MessagingState,
    owner_sessions: Arc<std::sync::RwLock<std::collections::BTreeSet<String>>>,
    // A strong self-sender would prevent shutdown from closing the actor.
    inbox: async_channel::WeakSender<Input>,
    probes: Vec<Arc<dyn LinkProbe>>,
    refresh_generation: u64,
    refresh_tasks: Vec<tokio::task::AbortHandle>,
    /// Bumped when a contact pull is replaced or cancelled, so a late result is dropped.
    contact_generation: u64,
    contact_task: Option<tokio::task::AbortHandle>,
    /// A person pressed for the people and waits to hear what came of it.
    people_asked: bool,
    /// Groups a saved search-then-send job may name. Written before the UI hears
    /// about them, and left in place when the link drops.
    known_groups: Arc<tokio::sync::RwLock<Vec<sovra_core::connections::SyncedGroup>>>,
    /// Saved people a timed message may name. Written before the UI hears about
    /// them, and left in place when the link drops.
    known_people: Arc<tokio::sync::RwLock<sovra_core::people::PeopleBook>>,
}

impl Actor {
    async fn run(mut self, inbox: Receiver<Input>) {
        loop {
            // A burst of contact events is one screen update and one save.
            if let Some((since, _)) = &self.people_burst
                && (inbox.is_empty() || since.elapsed() >= PEOPLE_BURST)
            {
                self.end_people_burst().await;
            }
            let expiry = self.next_review_expiry();
            let input = tokio::select! {
                // Finished sends first: the id of a reply must be known before
                // its own echo is looked at.
                biased;
                result = self.reply_sends.join_next(), if !self.reply_sends.is_empty() => {
                    if let Some(Ok(sent)) = result { self.reply_sent(sent).await; }
                    continue;
                }
                result = self.messaging.sends.join_next_with_id(), if !self.messaging.sends.is_empty() => {
                    match result {
                        Some(Ok((task, (id, result)))) => {
                            self.messaging.sending.remove(&task);
                            self.sent_message(&id, result).await;
                        }
                        // A send task that died still ends its message, so it
                        // is not left "Sending" (and counted) for ever.
                        Some(Err(error)) => {
                            if let Some(id) = self.messaging.sending.remove(&error.id()) {
                                let failed = Err(messaging::SendFailure::lost(
                                    ChannelError::Unavailable(
                                        "The message may not have been sent.".into(),
                                    ),
                                ));
                                self.sent_message(&id, failed).await;
                            }
                        }
                        None => {}
                    }
                    continue;
                }
                () = tokio::time::sleep(expiry.unwrap_or_default()), if expiry.is_some() => {
                    self.expire_reviews(crate::now()).await;
                    continue;
                }
                input = inbox.recv() => {
                    let Ok(input) = input else {
                        self.stop_contact_pull();
                        break;
                    };
                    input
                },
            };
            match input {
                Input::Store(store) => {
                    self.store = store;
                    self.load().await;
                    self.resume_saved_links().await;
                }
                Input::Unlocked => self.read_if_unread().await,
                Input::Command(command) => self.command(command).await,
                Input::PhoneReviews { chat, reply } => {
                    let _ = reply.send(self.phone_reviews(&chat));
                }
                Input::PhoneDecision {
                    chat,
                    id,
                    choice,
                    reply,
                } => {
                    if !reply.is_closed() {
                        let _ = reply.send(self.phone_decision(&chat, &id, &choice).await);
                    }
                }
                Input::Channel(kind, generation, event) => {
                    // Whatever a stopped or replaced session still says is not
                    // about the link that exists now.
                    if generation != self.link(kind).generation {
                        continue;
                    }
                    match kind {
                        ChannelKind::WhatsApp => self.whatsapp_event(event).await,
                        ChannelKind::Telegram => self.telegram_event(event).await,
                    }
                }
                Input::Retry { kind, generation } => {
                    let linked = match kind {
                        ChannelKind::WhatsApp => self.state.whatsapp.is_linked(),
                        ChannelKind::Telegram => self.state.telegram.is_linked(),
                    };
                    let link = self.link(kind);
                    if generation == link.generation
                        && link.session.is_none()
                        && !link.starting
                        && link.has_saved_link()
                        && linked
                    {
                        self.resume(kind).await;
                    }
                }
                Input::Started {
                    kind,
                    generation,
                    why,
                    result,
                    taken,
                } => {
                    self.started(kind, generation, why, result).await;
                    // Only now may the link's next start begin.
                    drop(taken);
                }
                Input::Agent(event) => self.agent_event(*event).await,
                Input::Messaging {
                    session_id,
                    turn,
                    request,
                    reply,
                } => {
                    if !reply.is_closed() {
                        let result = self.messaging_request(&session_id, turn, request).await;
                        let _ = reply.send(result);
                    }
                }
                Input::ContactsPulled { generation, pulled } => {
                    if generation == self.contact_generation {
                        self.contacts_pulled(pulled).await;
                    }
                }
                Input::ProbeDone { generation, report } => {
                    if generation == self.refresh_generation {
                        self.emit(ConnectionEvent::KindProbed(report)).await;
                    }
                }
            }
        }
        self.stop_refresh();
        for (_, (_, task)) in std::mem::take(&mut self.retries) {
            task.abort();
        }
        self.whatsapp.stop().await;
        self.telegram.stop().await;
        // A start still asking the service would only hold the shutdown.
        for link in [&mut self.whatsapp, &mut self.telegram] {
            if let Some(opening) = link.opening.take() {
                opening.abort();
            }
        }
        // A session that opened just as the actor stopped is closed too.
        inbox.close();
        while let Ok(input) = inbox.try_recv() {
            if let Input::Started {
                result: Ok(session),
                ..
            } = input
            {
                session.stop().await;
            }
        }
    }

    /// Hears how a start begun with [`Link::begin_start`] went.
    async fn started(
        &mut self,
        kind: ChannelKind,
        generation: u64,
        why: StartReason,
        result: Result<Arc<dyn ChannelSession>, ChannelError>,
    ) {
        let handle = self.handle.clone();
        let link = self.link(kind);
        if generation != link.generation {
            // Stopped or replaced while it was opening: this session belongs
            // to nobody. If the link was also forgotten meanwhile, opening it
            // may have saved its credentials again.
            if let Ok(session) = result {
                session.stop().await;
            }
            if link.forgotten_at > generation
                && let Some(channel) = &link.channel
                && let Err(error) = channel.forget()
            {
                tracing::warn!(%error, service = kind.label(), "failed to remove saved credentials");
            }
            return;
        }
        link.starting = false;
        match result {
            Ok(session) => link.attach(session, &handle),
            Err(error) => self.start_failed(kind, why, error).await,
        }
    }

    async fn start_failed(&mut self, kind: ChannelKind, why: StartReason, error: ChannelError) {
        tracing::warn!(%error, service = kind.label(), ?why, "link failed to start");
        match (why, kind) {
            (StartReason::Resume, _) => {
                // Often the network is simply not up yet. Keep trying in the
                // background, and say so once, not on every try.
                if self.schedule_retry(kind, std::time::Duration::ZERO) {
                    self.emit(ConnectionEvent::Notice(format!(
                        "{} could not reconnect: {error}. Sovra will keep trying.",
                        kind.label()
                    )))
                    .await;
                }
            }
            (StartReason::New, ChannelKind::WhatsApp) => {
                self.set_whatsapp(WhatsAppStatus::Error {
                    message: error.to_string(),
                })
                .await;
            }
            (StartReason::New, ChannelKind::Telegram) => {
                self.set_telegram(TelegramStatus::Error {
                    message: error.to_string(),
                })
                .await;
            }
        }
    }

    /// Tries a saved link again after a growing wait. Returns whether this is
    /// the first try of the streak (the one worth telling the person about).
    /// The wait is never shorter than `at_least` (a pause the service named).
    fn schedule_retry(&mut self, kind: ChannelKind, at_least: std::time::Duration) -> bool {
        let attempt = self.retries.get(&kind).map_or(0, |(attempt, _)| *attempt);
        let generation = self.link(kind).generation;
        let inbox = self.inbox.clone();
        let wait = retry_wait(attempt).max(at_least);
        let task = self.handle.spawn(async move {
            tokio::time::sleep(wait).await;
            if let Some(inbox) = inbox.upgrade() {
                let _ = inbox.try_send(Input::Retry { kind, generation });
            }
        });
        let next = (attempt.saturating_add(1), task.abort_handle());
        if let Some((_, old)) = self.retries.insert(kind, next) {
            old.abort();
        }
        attempt == 0
    }

    fn clear_retry(&mut self, kind: ChannelKind) {
        if let Some((_, task)) = self.retries.remove(&kind) {
            task.abort();
        }
    }

    /// Forgets every answer in progress or waiting for `kind`.
    fn drop_replies(&mut self, kind: ChannelKind) {
        self.replies.retain(|_, reply| reply.kind != kind);
        self.queued
            .retain(|session, _| channel_of_session(session) != Some(kind));
    }

    /// A new Telegram link code and a fresh guard for it. Returns false when
    /// the secure random source failed; then there is no code to accept.
    fn new_telegram_code(&mut self) -> bool {
        self.telegram_guard = new_telegram_guard();
        if let Some(code) = random_telegram_code() {
            self.telegram_code = code;
            true
        } else {
            self.telegram_code.clear();
            false
        }
    }

    /// Drop every probe from the current refresh. A result that already landed stays.
    fn stop_refresh(&mut self) {
        for task in self.refresh_tasks.drain(..) {
            task.abort();
        }
        self.refresh_generation = self.refresh_generation.wrapping_add(1);
    }

    /// Probe installed links together, at most [`PROBE_BOUND`] at once.
    ///
    /// Each probe is its own task, so a stalled link cannot delay another. Aborting
    /// the tasks drops their futures, which is what cancels an in-flight check.
    fn begin_refresh(&mut self) {
        self.stop_refresh();
        let generation = self.refresh_generation;
        let bound = Arc::new(tokio::sync::Semaphore::new(PROBE_BOUND));
        for probe in self.installed_probes() {
            let bound = Arc::clone(&bound);
            let inbox = self.inbox.clone();
            let task = self.handle.spawn(async move {
                let Ok(_permit) = bound.acquire_owned().await else {
                    return;
                };
                let Some(report) = probe.probe().await else {
                    return;
                };
                if let Some(inbox) = inbox.upgrade() {
                    let _ = inbox.try_send(Input::ProbeDone { generation, report });
                }
            });
            self.refresh_tasks.push(task.abort_handle());
        }
    }

    fn installed_probes(&self) -> Vec<Arc<dyn LinkProbe>> {
        let mut probes = self.probes.clone();
        if let Some(channel) = self.whatsapp.channel.clone()
            && channel.has_saved_link()
        {
            probes.push(Arc::new(SavedLinkProbe {
                kind: CatalogueKind::WhatsApp,
                channel,
            }));
        }
        if let Some(channel) = self.telegram.channel.clone()
            && channel.has_saved_link()
        {
            probes.push(Arc::new(SavedLinkProbe {
                kind: CatalogueKind::Telegram,
                channel,
            }));
        }
        probes
    }

    fn link(&mut self, kind: ChannelKind) -> &mut Link {
        match kind {
            ChannelKind::WhatsApp => &mut self.whatsapp,
            ChannelKind::Telegram => &mut self.telegram,
        }
    }

    async fn read_if_unread(&mut self) {
        if self.unread {
            self.load().await;
            self.resume_saved_links().await;
        }
    }

    async fn load(&mut self) {
        let Some(store) = &self.store else { return };
        let found = store.load_connections().await;
        self.unread = matches!(found, Err(MemoryError::Unavailable(_)));
        match found {
            Ok(Some(saved)) => {
                self.state = saved;
                for message in &mut self.state.outbound_messages {
                    use sovra_core::communications::MessageDelivery;
                    message.delivery = match &message.delivery {
                        MessageDelivery::Review => MessageDelivery::Expired,
                        MessageDelivery::Sending => MessageDelivery::Uncertain,
                        other => other.clone(),
                    };
                }
                self.state.qr_modal_open = false;
                self.state.notice = None;
                // Only saved links survive a restart; anything else starts over.
                self.state.whatsapp = match &self.state.whatsapp {
                    WhatsAppStatus::Connected { device, .. } => WhatsAppStatus::Connected {
                        device: device.clone(),
                        online: false,
                    },
                    WhatsAppStatus::Disconnected
                    | WhatsAppStatus::Connecting { .. }
                    | WhatsAppStatus::AwaitingQrScan { .. }
                    | WhatsAppStatus::VerifyingHandshake { .. }
                    | WhatsAppStatus::Error { .. } => WhatsAppStatus::Disconnected,
                };
                self.state.telegram = match &self.state.telegram {
                    TelegramStatus::Connected {
                        bot_username,
                        owner_chat_id,
                        owner_name,
                        linked_at,
                        ..
                    } => TelegramStatus::Connected {
                        bot_username: bot_username.clone(),
                        owner_chat_id: owner_chat_id.clone(),
                        owner_name: owner_name.clone(),
                        linked_at: *linked_at,
                        online: false,
                    },
                    // A code shown before the restart is never accepted again:
                    // it gets a fresh one (and a fresh time limit) or none.
                    TelegramStatus::AwaitingOwner { bot_username, .. } => {
                        let bot_username = bot_username.clone();
                        if self.new_telegram_code() {
                            TelegramStatus::AwaitingOwner {
                                bot_username,
                                code: self.telegram_code.clone(),
                            }
                        } else {
                            TelegramStatus::Disconnected
                        }
                    }
                    TelegramStatus::Disconnected
                    | TelegramStatus::Connecting
                    | TelegramStatus::Error { .. } => TelegramStatus::Disconnected,
                };
                self.remember_groups().await;
                self.remember_people().await;
            }
            Ok(None) => {}
            Err(MemoryError::Unavailable(error)) => {
                tracing::info!(%error, "saved connections cannot be read yet");
            }
            Err(error) => {
                // A record from an older shape (the mock pairing screen) cannot be read;
                // replace it once so the warning does not repeat on every launch.
                tracing::warn!(%error, "saved connections state unreadable; starting over");
                self.save().await;
            }
        }
    }

    /// Links saved by an earlier run reconnect in the background.
    async fn resume_saved_links(&mut self) {
        if self.state.whatsapp.is_linked() {
            if self.whatsapp.has_saved_link() {
                self.resume(ChannelKind::WhatsApp).await;
            } else {
                self.set_whatsapp(WhatsAppStatus::Disconnected).await;
                self.save().await;
            }
        }
        if self.state.telegram.is_linked() {
            if self.telegram.has_saved_link() {
                self.resume(ChannelKind::Telegram).await;
            } else {
                self.set_telegram(TelegramStatus::Disconnected).await;
                self.save().await;
            }
        }
    }

    async fn resume(&mut self, kind: ChannelKind) {
        let handle = self.handle.clone();
        if let Err(error) = self.link(kind).begin_start(
            ChannelStartOptions::default(),
            StartReason::Resume,
            &handle,
        ) {
            self.start_failed(kind, StartReason::Resume, error).await;
        }
    }

    /// Whether Sovra has stopped bringing `kind` back by itself, told to the
    /// screen only when it changes.
    async fn set_waiting_for_reconnect(&mut self, kind: ChannelKind, waiting: bool) {
        if self.state.waiting_for_reconnect.contains(&kind) != waiting {
            let event = ConnectionEvent::WaitingForReconnect {
                channel: kind,
                waiting,
            };
            self.state.apply(&event);
            self.emit(event).await;
        }
    }

    /// The person asked for a linked account to be brought back now. The saved
    /// link is kept: no new QR code, no new token.
    async fn reconnect(&mut self, kind: ChannelKind) {
        let linked = match kind {
            ChannelKind::WhatsApp => self.state.whatsapp.is_linked(),
            ChannelKind::Telegram => self.state.telegram.is_linked(),
        };
        if !linked || !self.link(kind).has_saved_link() {
            self.emit(ConnectionEvent::Notice(format!(
                "{} is not linked on this computer. Link it again first.",
                kind.label()
            )))
            .await;
            return;
        }
        // A fresh streak: the waits start short again.
        self.clear_retry(kind);
        self.set_waiting_for_reconnect(kind, false).await;
        if kind == ChannelKind::WhatsApp {
            self.end_contact_pull().await;
        }
        self.link(kind).stop().await;
        self.resume(kind).await;
    }

    /// A linked account's session ended by itself. It is shown as not
    /// connected, and brought back later when the cause passes on its own.
    async fn linked_session_failed(
        &mut self,
        kind: ChannelKind,
        message: String,
        retry_after: Option<std::time::Duration>,
    ) {
        if let Some(wait) = retry_after {
            if self.schedule_retry(kind, wait) {
                self.emit(ConnectionEvent::Notice(message)).await;
            }
        } else {
            // Trying again would meet the same refusal: say what to do
            // and wait for the person.
            self.clear_retry(kind);
            self.set_waiting_for_reconnect(kind, true).await;
            self.emit(ConnectionEvent::Notice(message)).await;
        }
    }

    async fn command(&mut self, command: ConnectionCommand) {
        match command {
            ConnectionCommand::RenewReview { id, session_id } => {
                self.renew_review(&id, &session_id).await;
            }
            ConnectionCommand::ReviewMessage {
                id,
                session_id,
                send,
            } => {
                self.review_message(&id, &session_id, send).await;
            }
            ConnectionCommand::TrustRecipient {
                channel,
                recipient,
                trusted,
            } => self.trust_recipient(channel, &recipient, trusted).await,
            ConnectionCommand::Load => {
                self.read_if_unread().await;
                self.emit(ConnectionEvent::Loaded(Box::new(self.state.clone())))
                    .await;
            }
            ConnectionCommand::StartWhatsAppPairing | ConnectionCommand::RefreshWhatsAppQr => {
                self.start_whatsapp_pairing(None).await;
            }
            ConnectionCommand::RequestPairingCode { phone_number } => {
                match normalize_phone_number(&phone_number) {
                    Ok(digits) => self.start_whatsapp_pairing(Some(digits)).await,
                    Err(message) => self.emit(ConnectionEvent::Notice(message)).await,
                }
            }
            ConnectionCommand::CancelPairing => {
                self.whatsapp.stop().await;
                self.whatsapp.forget();
                self.set_whatsapp(WhatsAppStatus::Disconnected).await;
                self.save().await;
            }
            ConnectionCommand::UpdateWhatsAppSettings { settings } => {
                self.state.settings = settings;
                self.emit(ConnectionEvent::SettingsUpdated(settings)).await;
                self.save().await;
            }
            ConnectionCommand::PrepareMessage {
                session_id,
                channel,
                recipient,
                text,
            } => {
                if let Err(error) = self
                    .prepare_message(&session_id, 0, channel, &recipient, text)
                    .await
                {
                    self.emit(ConnectionEvent::Notice(error.to_string())).await;
                    self.people_problem(PeopleTopic::Message { recipient }, error.to_string())
                        .await;
                }
            }
            ConnectionCommand::SendScheduled {
                session_id,
                channel,
                recipient,
                text,
                wire_id,
            } => {
                self.send_scheduled(&session_id, channel, &recipient, text, wire_id)
                    .await;
            }
            ConnectionCommand::AttachHandle {
                person_id,
                reach,
                value,
            } => match self.state.people.attach(&person_id, reach, &value) {
                Ok(_) => self.publish_people().await,
                Err(message) => {
                    self.people_problem(PeopleTopic::Reach { person_id, reach }, message)
                        .await;
                }
            },
            ConnectionCommand::LinkPeople { keep, merge } => {
                let joined = self.state.people.link_people(&keep, &merge).is_some();
                self.people_told(
                    joined,
                    keep,
                    "One of these two is not in the list any more, so nothing was joined.",
                )
                .await;
            }
            ConnectionCommand::SeparatePeople { card } => {
                let separated = self.state.people.separate(&card).is_some();
                self.people_told(
                    separated,
                    card,
                    "These two could not be separated. Nothing was changed.",
                )
                .await;
            }
            ConnectionCommand::TellPeopleApart { a, b, different } => {
                // Saying it twice is no problem, and there is nothing to save.
                if self.state.people.set_different(&a, &b, different) {
                    self.publish_people().await;
                }
            }
            ConnectionCommand::AskForPeople => {
                self.people_asked = true;
                if self.state.whatsapp.is_connected() {
                    self.begin_contact_pull().await;
                } else {
                    self.end_contact_pull().await;
                }
            }
            ConnectionCommand::DisconnectWhatsApp => {
                self.end_contact_pull().await;
                self.clear_retry(ChannelKind::WhatsApp);
                self.whatsapp.logout().await;
                self.whatsapp.forget();
                self.drop_replies(ChannelKind::WhatsApp);
                self.set_whatsapp(WhatsAppStatus::Disconnected).await;
                self.emit(ConnectionEvent::Notice(
                    "WhatsApp is unlinked from this computer.".into(),
                ))
                .await;
                self.save().await;
            }
            ConnectionCommand::ConnectTelegram { token } => match normalize_bot_token(&token) {
                Ok(token) => self.connect_telegram(token).await,
                Err(message) => self.emit(ConnectionEvent::Notice(message)).await,
            },
            ConnectionCommand::UpdateTelegramSettings { settings } => {
                self.state.telegram_settings = settings;
                self.emit(ConnectionEvent::TelegramSettingsUpdated(settings))
                    .await;
                self.save().await;
            }
            ConnectionCommand::Reconnect { channel } => self.reconnect(channel).await,
            ConnectionCommand::Refresh => self.begin_refresh(),
            ConnectionCommand::CancelRefresh => self.stop_refresh(),
            ConnectionCommand::DisconnectTelegram => {
                self.clear_retry(ChannelKind::Telegram);
                self.telegram.logout().await;
                self.telegram.forget();
                self.drop_replies(ChannelKind::Telegram);
                self.set_telegram(TelegramStatus::Disconnected).await;
                self.emit(ConnectionEvent::Notice(
                    "The Telegram bot is disconnected and its token forgotten.".into(),
                ))
                .await;
                self.save().await;
            }
        }
    }

    async fn start_whatsapp_pairing(&mut self, phone_number: Option<String>) {
        self.clear_retry(ChannelKind::WhatsApp);
        self.whatsapp.stop().await;
        // A new link always starts from fresh keys; stale ones make WhatsApp refuse.
        self.whatsapp.forget();
        self.pending_code = None;
        self.set_whatsapp(WhatsAppStatus::Connecting { pairing: true })
            .await;
        let options = ChannelStartOptions {
            phone_number,
            token: None,
        };
        let handle = self.handle.clone();
        if let Err(error) = self
            .whatsapp
            .begin_start(options, StartReason::New, &handle)
        {
            self.start_failed(ChannelKind::WhatsApp, StartReason::New, error)
                .await;
        }
    }

    async fn connect_telegram(&mut self, token: String) {
        self.clear_retry(ChannelKind::Telegram);
        self.telegram.stop().await;
        self.telegram.forget();
        // The code makes whoever sends it the owner, with the owner's tools:
        // it comes from the secure random source or the link does not start.
        if !self.new_telegram_code() {
            self.set_telegram(TelegramStatus::Error {
                message: "This computer couldn't make a safe link code. Try again.".into(),
            })
            .await;
            return;
        }
        self.set_telegram(TelegramStatus::Connecting).await;
        let options = ChannelStartOptions {
            phone_number: None,
            token: Some(token),
        };
        let handle = self.handle.clone();
        if let Err(error) = self
            .telegram
            .begin_start(options, StartReason::New, &handle)
        {
            self.start_failed(ChannelKind::Telegram, StartReason::New, error)
                .await;
        }
    }

    async fn whatsapp_event(&mut self, event: ChannelEvent) {
        match event {
            ChannelEvent::Connecting => {}
            ChannelEvent::QrCode {
                payload,
                matrix,
                expires_in_secs,
            } => {
                let pairing_code = match &self.state.whatsapp {
                    WhatsAppStatus::AwaitingQrScan { ticket } => ticket.pairing_code.clone(),
                    WhatsAppStatus::Disconnected
                    | WhatsAppStatus::Connecting { .. }
                    | WhatsAppStatus::VerifyingHandshake { .. }
                    | WhatsAppStatus::Connected { .. }
                    | WhatsAppStatus::Error { .. } => None,
                }
                .or_else(|| self.pending_code.take());
                self.set_whatsapp(WhatsAppStatus::AwaitingQrScan {
                    ticket: WhatsAppQrTicket {
                        qr_payload: payload,
                        qr_matrix: matrix,
                        expires_in_secs,
                        pairing_code,
                    },
                })
                .await;
            }
            ChannelEvent::PairingCode { code, .. } => {
                let status = match &self.state.whatsapp {
                    WhatsAppStatus::AwaitingQrScan { ticket } => WhatsAppStatus::AwaitingQrScan {
                        ticket: WhatsAppQrTicket {
                            pairing_code: Some(code),
                            ..ticket.clone()
                        },
                    },
                    WhatsAppStatus::Connecting { .. } => WhatsAppStatus::AwaitingQrScan {
                        ticket: WhatsAppQrTicket {
                            pairing_code: Some(code),
                            ..WhatsAppQrTicket::pending()
                        },
                    },
                    WhatsAppStatus::Disconnected
                    | WhatsAppStatus::VerifyingHandshake { .. }
                    | WhatsAppStatus::Connected { .. }
                    | WhatsAppStatus::Error { .. } => {
                        self.pending_code = Some(code);
                        return;
                    }
                };
                self.set_whatsapp(status).await;
            }
            ChannelEvent::PairingCodeFailed { message } => {
                self.emit(ConnectionEvent::Notice(message)).await;
            }
            ChannelEvent::Scanned { device_label } => {
                self.set_whatsapp(WhatsAppStatus::VerifyingHandshake { device_label })
                    .await;
            }
            ChannelEvent::Connected { device } => {
                self.clear_retry(ChannelKind::WhatsApp);
                let freshly_linked = !self.state.whatsapp.is_linked();
                let device = LinkedDevice {
                    linked_at: self
                        .state
                        .whatsapp
                        .linked_device()
                        .map_or_else(crate::now, |saved| saved.linked_at),
                    ..device
                };
                self.set_whatsapp(WhatsAppStatus::Connected {
                    device,
                    online: true,
                })
                .await;
                if freshly_linked {
                    self.emit(ConnectionEvent::Notice(
                        "WhatsApp is linked. Message yourself on WhatsApp to talk to Sovra from your phone."
                            .into(),
                    ))
                    .await;
                }
                self.save().await;
                self.begin_contact_pull().await;
            }
            ChannelEvent::Offline { reason } => {
                self.end_contact_pull().await;
                tracing::info!(%reason, "whatsapp link offline");
                if let WhatsAppStatus::Connected { device, .. } = &self.state.whatsapp {
                    let device = device.clone();
                    self.set_whatsapp(WhatsAppStatus::Connected {
                        device,
                        online: false,
                    })
                    .await;
                }
            }
            ChannelEvent::LoggedOut { reason } => {
                tracing::info!(%reason, "whatsapp link removed");
                self.end_contact_pull().await;
                self.clear_retry(ChannelKind::WhatsApp);
                self.whatsapp.stop().await;
                self.whatsapp.forget();
                self.drop_replies(ChannelKind::WhatsApp);
                self.set_whatsapp(WhatsAppStatus::Disconnected).await;
                self.emit(ConnectionEvent::Notice(
                    "WhatsApp unlinked this computer. Click Connect WhatsApp to link again.".into(),
                ))
                .await;
                self.save().await;
            }
            ChannelEvent::Failed {
                message,
                retry_after,
            } => {
                tracing::warn!(%message, ?retry_after, "whatsapp link failed");
                self.end_contact_pull().await;
                self.whatsapp.stop().await;
                if let WhatsAppStatus::Connected { device, .. } = &self.state.whatsapp {
                    // The session is gone, so the link is not online whatever
                    // was shown before; and a linked account comes back on its
                    // own instead of needing a restart or a new QR code.
                    let device = device.clone();
                    self.set_whatsapp(WhatsAppStatus::Connected {
                        device,
                        online: false,
                    })
                    .await;
                    self.linked_session_failed(ChannelKind::WhatsApp, message, retry_after)
                        .await;
                } else {
                    self.set_whatsapp(WhatsAppStatus::Error { message }).await;
                }
            }
            ChannelEvent::Message(message) => self.whatsapp_message(message).await,
            ChannelEvent::Contacts(contacts) => self.fold_contacts(&contacts),
            ChannelEvent::Groups(groups) => self.fold_groups(groups).await,
            ChannelEvent::SendConfirmed { message_id } => self.send_answered(&message_id, Ok(())),
            ChannelEvent::SendRejected { message_id, code } => {
                self.send_answered(&message_id, Err(code));
            }
            ChannelEvent::Delivered { message_ids } => self.messages_delivered(message_ids).await,
        }
    }

    async fn whatsapp_message(&mut self, message: IncomingMessage) {
        let sending_echo = message.from_me
            && self.state.outbound_messages.iter().any(|outbound| {
                outbound.channel == ChannelKind::WhatsApp
                    && outbound.delivery == sovra_core::communications::MessageDelivery::Sending
                    && outbound.recipient == message.chat_jid
                    && outbound.text == message.text
            });
        // A reply on its way out can come back as an incoming message before
        // its send has returned the id it will be known by.
        let reply_echo = message.from_me
            && self.replies_leaving.iter().any(|(kind, chat, text)| {
                *kind == ChannelKind::WhatsApp && *chat == message.chat_jid && *text == message.text
            });
        if sending_echo
            || reply_echo
            || self.whatsapp.sent_ids.contains(&message.id)
            || !should_record(&message)
        {
            return;
        }
        let answer = should_answer(&message, &self.state.settings);
        let sender_name = if message.is_self_chat() {
            "You (WhatsApp)".to_owned()
        } else if message.sender_name.is_empty() {
            message.sender_jid.clone()
        } else {
            message.sender_name.clone()
        };
        self.record_and_answer(ChannelKind::WhatsApp, message, sender_name, answer)
            .await;
    }

    async fn telegram_event(&mut self, event: ChannelEvent) {
        // Telegram has no address book, so a contact event must not invent chats.
        match event {
            ChannelEvent::Connecting
            | ChannelEvent::QrCode { .. }
            | ChannelEvent::PairingCode { .. }
            | ChannelEvent::PairingCodeFailed { .. }
            | ChannelEvent::Scanned { .. }
            | ChannelEvent::Contacts(_)
            | ChannelEvent::Groups(_)
            // The Bot API answers each send in the same call, so it reports none of these.
            | ChannelEvent::SendConfirmed { .. }
            | ChannelEvent::SendRejected { .. }
            | ChannelEvent::Delivered { .. } => {}
            ChannelEvent::Connected { device } => {
                self.clear_retry(ChannelKind::Telegram);
                let bot_username = device.phone_display.trim_start_matches('@').to_owned();
                let status = match &self.state.telegram {
                    TelegramStatus::Connected {
                        owner_chat_id,
                        owner_name,
                        linked_at,
                        ..
                    } => TelegramStatus::Connected {
                        bot_username,
                        owner_chat_id: owner_chat_id.clone(),
                        owner_name: owner_name.clone(),
                        linked_at: *linked_at,
                        online: true,
                    },
                    TelegramStatus::AwaitingOwner { .. }
                    | TelegramStatus::Disconnected
                    | TelegramStatus::Connecting
                    | TelegramStatus::Error { .. } => {
                        // Only ever the code this run made; never one read back.
                        if self.telegram_code.is_empty() && !self.new_telegram_code() {
                            TelegramStatus::Error {
                                message: "This computer couldn't make a safe link code. Try again."
                                    .into(),
                            }
                        } else {
                            TelegramStatus::AwaitingOwner {
                                bot_username,
                                code: self.telegram_code.clone(),
                            }
                        }
                    }
                };
                self.set_telegram(status).await;
                self.save().await;
            }
            ChannelEvent::Offline { reason } => {
                tracing::info!(%reason, "telegram bot offline");
                if let TelegramStatus::Connected {
                    bot_username,
                    owner_chat_id,
                    owner_name,
                    linked_at,
                    ..
                } = &self.state.telegram
                {
                    let status = TelegramStatus::Connected {
                        bot_username: bot_username.clone(),
                        owner_chat_id: owner_chat_id.clone(),
                        owner_name: owner_name.clone(),
                        linked_at: *linked_at,
                        online: false,
                    };
                    self.set_telegram(status).await;
                }
            }
            ChannelEvent::LoggedOut { reason } => {
                tracing::info!(%reason, "telegram token no longer accepted");
                self.clear_retry(ChannelKind::Telegram);
                self.telegram.stop().await;
                self.telegram.forget();
                self.drop_replies(ChannelKind::Telegram);
                self.set_telegram(TelegramStatus::Error {
                    message: "Telegram no longer accepts the bot token. Get a new one from @BotFather and connect again.".into(),
                })
                .await;
                self.save().await;
            }
            ChannelEvent::Failed {
                message,
                retry_after,
            } => {
                tracing::warn!(%message, ?retry_after, "telegram bot failed");
                self.telegram.stop().await;
                if let TelegramStatus::Connected {
                    bot_username,
                    owner_chat_id,
                    owner_name,
                    linked_at,
                    ..
                } = &self.state.telegram
                {
                    // An owner is linked: keep the link, shown as not connected.
                    let status = TelegramStatus::Connected {
                        bot_username: bot_username.clone(),
                        owner_chat_id: owner_chat_id.clone(),
                        owner_name: owner_name.clone(),
                        linked_at: *linked_at,
                        online: false,
                    };
                    self.set_telegram(status).await;
                    self.linked_session_failed(ChannelKind::Telegram, message, retry_after)
                        .await;
                } else {
                    self.set_telegram(TelegramStatus::Error { message }).await;
                }
            }
            ChannelEvent::Message(message) => self.telegram_message(message).await,
        }
    }

    async fn telegram_message(&mut self, message: IncomingMessage) {
        use sovra_core::connections::TelegramLinkDecision;
        if self.telegram.sent_ids.contains(&message.id) {
            return;
        }
        let decision = self.telegram_guard.decide(
            &message,
            &self.state.telegram,
            &self.state.telegram_settings,
            crate::now(),
        );
        match decision {
            TelegramLinkDecision::Ignore => {}
            TelegramLinkDecision::AskForCode { reply } => {
                // One hint per chat per minute: wrong guesses get no feedback
                // to work with and cannot make the bot send a flood.
                if reply {
                    self.send_plain(
                        ChannelKind::Telegram,
                        &message.chat_jid,
                        TELEGRAM_ASK_FOR_CODE_REPLY,
                    );
                }
            }
            TelegramLinkDecision::RotateCode { reply } => {
                // Too old, or guessed at too often: nobody is linked, and
                // Settings shows a new code.
                let bot_username = self
                    .state
                    .telegram
                    .bot_username()
                    .unwrap_or_default()
                    .to_owned();
                if self.new_telegram_code() {
                    self.telegram_guard.rotate(crate::now());
                    self.set_telegram(TelegramStatus::AwaitingOwner {
                        bot_username,
                        code: self.telegram_code.clone(),
                    })
                    .await;
                } else {
                    self.telegram.stop().await;
                    self.set_telegram(TelegramStatus::Error {
                        message:
                            "This computer couldn't make a safe link code. Connect the bot again."
                                .into(),
                    })
                    .await;
                }
                self.save().await;
                if reply {
                    self.send_plain(
                        ChannelKind::Telegram,
                        &message.chat_jid,
                        sovra_core::connections::TELEGRAM_CODE_EXPIRED_REPLY,
                    );
                }
            }
            TelegramLinkDecision::LinkOwner => {
                let bot_username = self
                    .state
                    .telegram
                    .bot_username()
                    .unwrap_or_default()
                    .to_owned();
                self.set_telegram(TelegramStatus::Connected {
                    bot_username,
                    owner_chat_id: message.chat_jid.clone(),
                    owner_name: message.sender_name.clone(),
                    linked_at: crate::now(),
                    online: true,
                })
                .await;
                // The code has done its job and is never accepted again.
                self.telegram_code.clear();
                self.emit(ConnectionEvent::Notice(
                    "Telegram is linked. Message your bot to talk to Sovra from your phone.".into(),
                ))
                .await;
                self.save().await;
                self.send_plain(
                    ChannelKind::Telegram,
                    &message.chat_jid,
                    TELEGRAM_LINKED_REPLY,
                );
            }
            TelegramLinkDecision::Record { answer } => {
                let from_owner =
                    self.state.telegram.owner_chat_id() == Some(message.chat_jid.as_str());
                let sender_name = if from_owner {
                    "You (Telegram)".to_owned()
                } else if message.sender_name.is_empty() {
                    message.sender_jid.clone()
                } else {
                    message.sender_name.clone()
                };
                self.record_and_answer(ChannelKind::Telegram, message, sender_name, answer)
                    .await;
            }
        }
    }

    /// Records the message for the Connections page and, when wanted, asks the helpers for
    /// an answer on the service's own session.
    async fn record_and_answer(
        &mut self,
        kind: ChannelKind,
        message: IncomingMessage,
        sender_name: String,
        answer: bool,
    ) {
        let bridged = BridgedMessage {
            id: message.id.clone(),
            channel: kind,
            chat_jid: message.chat_jid.clone(),
            sender_name,
            sender_jid: message.sender_jid.clone(),
            text: message.text.clone(),
            reply_text: None,
            received_at: crate::now(),
        };
        self.state
            .apply(&ConnectionEvent::MessageBridged(bridged.clone()));
        self.emit(ConnectionEvent::MessageBridged(bridged)).await;
        self.save().await;
        if !answer {
            return;
        }
        let session_id = kind.session_id(&message.chat_jid);
        let owner = sovra_core::connections::is_owner_message(kind, &message, &self.state);
        if owner {
            self.owner_sessions
                .write()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .insert(session_id.clone());
        }
        let pending = PendingReply {
            kind,
            chat: message.chat_jid,
            message_id: message.id,
            text: String::new(),
            started: tokio::time::Instant::now(),
        };
        // People type two quick messages. While the first is being answered the
        // second waits its turn: starting it now would cut the first answer off
        // and mix what was already written into the second one's reply.
        if self
            .replies
            .get(&session_id)
            .is_some_and(|current| current.started.elapsed() < REPLY_STUCK_AFTER)
        {
            let queue = self.queued.entry(session_id).or_default();
            if queue.len() >= MAX_QUEUED_PER_CHAT {
                queue.pop_front();
            }
            queue.push_back((pending, message.text));
            return;
        }
        self.start_answer(session_id, pending, message.text).await;
    }

    async fn start_answer(&mut self, session_id: String, pending: PendingReply, prompt: String) {
        self.replies.insert(session_id.clone(), pending);
        let _ = self
            .commands
            .send(Command::RunPrompt {
                context: None,
                session_id,
                prompt,
            })
            .await;
    }

    /// Starts the answer to the next message waiting in this chat, if any.
    async fn answer_next(&mut self, session_id: &str) {
        let Some(queue) = self.queued.get_mut(session_id) else {
            return;
        };
        let next = queue.pop_front();
        if queue.is_empty() {
            self.queued.remove(session_id);
        }
        if let Some((mut pending, prompt)) = next {
            pending.started = tokio::time::Instant::now();
            self.start_answer(session_id.to_owned(), pending, prompt)
                .await;
        }
    }

    async fn agent_event(&mut self, event: Event) {
        let Some(session_id) = event.session_id().map(str::to_owned) else {
            return;
        };
        match event {
            Event::AgentChunk { text, .. } => {
                if let Some(reply) = self.replies.get_mut(&session_id) {
                    reply.text.push_str(&text);
                }
            }
            Event::AgentCompleted { .. } => {
                let Some(reply) = self.replies.remove(&session_id) else {
                    return;
                };
                let text = if reply.text.trim().is_empty() {
                    NO_MODEL_REPLY.to_owned()
                } else {
                    reply.text.trim().to_owned()
                };
                self.send_reply(&reply, text);
                self.answer_next(&session_id).await;
            }
            Event::AgentError { message, .. } => {
                tracing::warn!(%message, %session_id, "linked service answer failed");
                self.emit(ConnectionEvent::Notice(format!(
                    "Could not answer a message: {message}"
                )))
                .await;
                if let Some(reply) = self.replies.remove(&session_id) {
                    self.send_reply(&reply, ANSWER_FAILED_REPLY.to_owned());
                    self.answer_next(&session_id).await;
                }
            }
            Event::AgUi { .. }
            | Event::AgentReconnecting { .. }
            | Event::AgentResponseStarted { .. }
            | Event::AgentThinkingChunk { .. }
            | Event::AgUiSurface { .. }
            | Event::ChatTitleGenerated { .. }
            | Event::FilePrepared(_)
            | Event::Auth(_)
            | Event::Memory(_)
            | Event::Models(_)
            | Event::KnowledgeMapped { .. }
            | Event::MapTileLoaded { .. }
            | Event::ProjectPrepared(_)
            | Event::Explored { .. }
            | Event::FileIndex(_)
            | Event::Skills(_)
            | Event::Plugins(_)
            | Event::Voice(_)
            | Event::Teams(_)
            | Event::Artifacts(_)
            | Event::Screens(_)
            | Event::Decisions(_)
            | Event::Records(_)
            | Event::Projects(_)
            | Event::Connections(_)
            | Event::RemoteControl(_)
            | Event::PhoneInstall(_)
            | Event::Development(_)
            | Event::Notifications(_)
            | Event::Updates(_)
            | Event::Presence(_)
            | Event::Chrome(_)
            | Event::Vault(_)
            | Event::Google(_)
            | Event::GitHub(_)
            | Event::Microsoft(_)
            | Event::NotebookLm(_)
            | Event::Storage(_)
            | Event::Mcp(_)
            | Event::Terminal(_)
            | Event::Schedule(_)
            | Event::WorkflowDesk(_)
            | Event::WorkflowPlan(_)
            | Event::Workflow(_)
            | Event::WorkflowLine(_)
            | Event::Code(_)
            | Event::Training(_)
            | Event::Group(_)
            | Event::ChatGroup(_)
            | Event::ChatHistoryLoaded { .. }
            | Event::ChatHistoryNotice { .. }
            | Event::MediaPlayback(_)
            | Event::MediaPreviewLoaded { .. }
            | Event::Ready { .. }
            | Event::Pong
            | Event::RouteEvaluated { .. }
            | Event::Stopped => {}
        }
    }

    /// Sends a service message (link confirmation, instructions) without recording it.
    fn send_plain(&mut self, kind: ChannelKind, chat: &str, text: &str) {
        self.send_off(kind, chat.to_owned(), text.to_owned(), None);
    }

    fn send_reply(&mut self, reply: &PendingReply, text: String) {
        self.send_off(
            reply.kind,
            reply.chat.clone(),
            text,
            Some(reply.message_id.clone()),
        );
    }

    /// Sends on a task of its own with a deadline; [`Self::reply_sent`] hears
    /// how it went. The actor never waits on the network itself.
    fn send_off(
        &mut self,
        kind: ChannelKind,
        chat: String,
        text: String,
        message_id: Option<String>,
    ) {
        let Some(session) = self.link(kind).session.clone() else {
            return;
        };
        self.replies_leaving
            .push((kind, chat.clone(), text.clone()));
        self.reply_sends.spawn_on(
            async move {
                let sent = send_patiently(session.as_ref(), &chat, &text, REPLY_SEND_TIMEOUT).await;
                let result = match sent {
                    Ok(id) => Ok(id),
                    Err(Some(error)) => Err(error.to_string()),
                    Err(None) => Err("it did not go out in time".to_owned()),
                };
                SentReply {
                    kind,
                    chat,
                    text,
                    message_id,
                    result,
                }
            },
            &self.handle,
        );
    }

    async fn reply_sent(&mut self, sent: SentReply) {
        let SentReply {
            kind,
            chat,
            text,
            message_id,
            result,
        } = sent;
        if let Some(at) = self
            .replies_leaving
            .iter()
            .position(|(k, c, t)| *k == kind && *c == chat && *t == text)
        {
            self.replies_leaving.swap_remove(at);
        }
        match (result, message_id) {
            (Ok(id), None) => self.link(kind).remember_sent(id),
            (Ok(id), Some(message_id)) => {
                self.link(kind).remember_sent(id);
                let event = ConnectionEvent::ReplySent {
                    message_id,
                    reply: text,
                };
                self.state.apply(&event);
                self.emit(event).await;
                self.save().await;
            }
            (Err(error), None) => {
                tracing::warn!(%error, service = kind.label(), "message not sent");
            }
            (Err(error), Some(_)) => {
                tracing::warn!(%error, service = kind.label(), "reply not sent");
                self.emit(ConnectionEvent::Notice(format!(
                    "Could not send a reply over {}: {error}",
                    kind.label()
                )))
                .await;
            }
        }
    }

    async fn set_whatsapp(&mut self, status: WhatsAppStatus) {
        if !status.is_linked() {
            self.owner_sessions
                .write()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .retain(|id| channel_of_session(id) != Some(ChannelKind::WhatsApp));
        }
        let event = ConnectionEvent::StatusChanged(status);
        self.state.apply(&event);
        self.emit(event).await;
    }

    async fn set_telegram(&mut self, status: TelegramStatus) {
        if !status.is_connected() {
            self.owner_sessions
                .write()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .retain(|id| channel_of_session(id) != Some(ChannelKind::Telegram));
        }
        let event = ConnectionEvent::TelegramStatusChanged(status);
        self.state.apply(&event);
        self.emit(event).await;
    }

    /// Replace any in-flight contact pull. The actor keeps serving other links.
    /// Whoever asked for the one before hears what comes of this one.
    async fn begin_contact_pull(&mut self) {
        self.stop_contact_pull();
        let Some(channel) = self.whatsapp.channel.clone() else {
            self.end_contact_pull().await;
            return;
        };
        let generation = self.contact_generation;
        let inbox = self.inbox.clone();
        let task = self.handle.spawn(async move {
            let pulled = channel.pull_contacts().await;
            if let Some(inbox) = inbox.upgrade() {
                let _ = inbox.try_send(Input::ContactsPulled { generation, pulled });
            }
        });
        self.contact_task = Some(task.abort_handle());
    }

    fn stop_contact_pull(&mut self) {
        if let Some(task) = self.contact_task.take() {
            task.abort();
        }
        self.contact_generation = self.contact_generation.wrapping_add(1);
    }

    /// The contact pull cannot go on, and no other one takes its place. Nobody
    /// else would tell a person who waits for it, and the page would say that
    /// it is asking for good.
    async fn end_contact_pull(&mut self) {
        self.stop_contact_pull();
        if self.people_asked {
            self.state.people.note_pull_failed();
            self.publish_people().await;
        }
    }

    /// `WhatsApp` answered. Whoever asked is told, whatever it brought; else
    /// only what is new is told. Either way it is told once.
    async fn contacts_pulled(&mut self, pulled: Result<AddressBookSnapshot, ChannelError>) {
        let Ok(snapshot) = pulled else {
            self.state.people.note_pull_failed();
            self.publish_people().await;
            return;
        };
        let worked = self.state.people.note_pull_worked();
        self.fold_contacts(&snapshot.contacts);
        // Contacts without a number Sovra can use bring nobody either.
        let nobody = self.state.people.people.is_empty();
        if nobody {
            self.state.people.note_empty_sync();
        }
        if worked || self.people_asked || (nobody && snapshot.contacts.is_empty()) {
            self.publish_people().await;
        }
        self.fold_groups(snapshot.groups).await;
    }

    fn fold_contacts(&mut self, contacts: &[sovra_core::people::SyncedContact]) {
        if contacts.is_empty() {
            return;
        }
        // A phone's address book arrives one contact at a time, mostly ones
        // already here. The screen and the store are told once when the burst
        // is over (see `run`), and only if a contact changed something.
        let mut changed = false;
        for contact in contacts {
            changed |= self.state.people.apply_synced_changed(contact);
        }
        let (_, burst_changed) = self
            .people_burst
            .get_or_insert((tokio::time::Instant::now(), false));
        *burst_changed |= changed;
    }

    /// Tells the screen and the store about a finished burst of contact events,
    /// when it changed anything.
    async fn end_people_burst(&mut self) {
        if let Some((_, true)) = self.people_burst.take() {
            self.publish_people().await;
        }
    }

    async fn fold_groups(&mut self, groups: Vec<sovra_core::connections::SyncedGroup>) {
        if groups.is_empty() {
            return;
        }
        if self.state.upsert_groups(&groups) {
            // People first, as they arrived: the screen hears the address book
            // before the groups that came with it.
            self.end_people_burst().await;
            self.publish_groups().await;
        }
    }

    /// What came of something asked for about one card.
    async fn people_told(&mut self, done: bool, person_id: String, problem: &str) {
        if done {
            self.publish_people().await;
        } else {
            self.people_problem(PeopleTopic::Card { person_id }, problem.to_owned())
                .await;
        }
    }

    async fn people_problem(&self, about: PeopleTopic, message: String) {
        self.emit(ConnectionEvent::PeopleProblem { about, message })
            .await;
    }

    async fn publish_people(&mut self) {
        self.remember_people().await;
        // Everything up to now is in this update.
        self.people_burst = None;
        self.people_asked = false;
        self.emit(ConnectionEvent::PeopleChanged(self.state.people.clone()))
            .await;
        self.save().await;
    }

    async fn publish_groups(&mut self) {
        // The schedule worker must see the group before a test (or a tool call)
        // that waited for this event tries to save a job.
        self.remember_groups().await;
        self.emit(ConnectionEvent::GroupsChanged(self.state.groups.clone()))
            .await;
        self.save().await;
    }

    async fn remember_groups(&self) {
        *self.known_groups.write().await = self.state.groups.clone();
    }

    async fn remember_people(&self) {
        *self.known_people.write().await = self.state.people.clone();
    }

    async fn emit(&self, event: ConnectionEvent) {
        let _ = self.events.send(Event::Connections(event)).await;
    }

    async fn save(&self) {
        if self.unread {
            return;
        }
        if let Some(store) = &self.store
            && let Err(error) = store.save_connections(&self.state).await
        {
            tracing::warn!(%error, "failed to persist connections state");
        }
    }
}
