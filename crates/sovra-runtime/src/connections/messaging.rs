//! Turn-bound messaging access and native approval. The connections actor owns
//! drafts and send tasks, so neither model output nor a replay can approve a send.
//! Confirmed timed jobs transmit without a fire-time review.

use super::{Actor, ConnectionsRuntime, Input};
use serde_json::{Value, json};
use sovra_core::communications::{
    MAX_OUTBOUND_MESSAGES, MAX_SENDS_WITHOUT_REVIEW_PER_TURN, MessageDelivery, MessagingAccess,
    MessagingRequest, OutboundMessage, REVIEW_LIFETIME_MS, resolve_recipient, validate_message,
};
use sovra_core::connections::{
    ChannelError, ChannelKind, ChannelSession, ConnectionEvent, channel_of_session,
};
use sovra_core::{AttemptOutcome, Command, FailureKind, ScheduleCommand};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;
use std::{collections::BTreeMap, sync::Arc};
use tokio::sync::{Semaphore, oneshot};
use tokio::task::JoinSet;

/// How long a send may take to hand the message to the link.
const HANDOVER_TIMEOUT: Duration = Duration::from_secs(30);
/// How long the service has to answer a message it was handed. `WhatsApp`
/// answers within a second or two on a healthy link.
const CONFIRM_TIMEOUT: Duration = Duration::from_secs(20);
/// Delivery receipts that arrived before their send finished here.
const EARLY_RECEIPTS_KEPT: usize = 32;

/// The service's answer to one handed-over message: taken, or its refusal code.
type Answer = Result<(), String>;

/// Why a send did not end as confirmed.
#[derive(Debug)]
pub(super) struct SendFailure {
    error: ChannelError,
    class: FailureClass,
    /// The id the attempt went out under, when the service lets the sender choose.
    wire_id: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FailureClass {
    /// Nothing went out, and a later try may work.
    NotSent,
    /// It was handed over and the service never answered. It may have arrived.
    Unconfirmed,
    /// The service said no, and saying it again will not help.
    Refused,
}

impl SendFailure {
    fn not_sent(error: ChannelError) -> Self {
        Self {
            error,
            class: FailureClass::NotSent,
            wire_id: None,
        }
    }

    fn kind(&self) -> FailureKind {
        match self.class {
            FailureClass::NotSent => FailureKind::Transient,
            FailureClass::Unconfirmed => FailureKind::Unconfirmed,
            FailureClass::Refused => FailureKind::Permanent,
        }
    }
}

#[derive(Default)]
pub(super) struct MessagingState {
    bindings: BTreeMap<String, (u64, Arc<dyn ChannelSession>)>,
    pub sends: JoinSet<(String, Result<String, SendFailure>)>,
    /// Message id → the send waiting for the service's answer to it.
    answers: BTreeMap<String, oneshot::Sender<Answer>>,
    /// Receipts that beat their own send's bookkeeping.
    early_receipts: VecDeque<String>,
    /// Outbound id → schedule session id for confirmed timed sends.
    scheduled: BTreeMap<String, String>,
    /// Turn → sends that skipped review. Only recent turns are kept.
    unreviewed: BTreeMap<u64, usize>,
}

struct Caller {
    inbox: async_channel::WeakSender<Input>,
    session_id: String,
    turn: u64,
    admission: Arc<Semaphore>,
}

impl ConnectionsRuntime {
    pub(crate) fn messaging(&self, session_id: &str) -> Option<Arc<dyn MessagingAccess>> {
        if !self.messaging_available || channel_of_session(session_id).is_some() {
            return None;
        }
        Some(Arc::new(Caller {
            inbox: self.inbox.downgrade(),
            session_id: session_id.to_owned(),
            turn: self.next_turn.fetch_add(1, Ordering::Relaxed),
            admission: Arc::clone(&self.messaging_admission),
        }))
    }
}

#[async_trait::async_trait]
impl MessagingAccess for Caller {
    async fn call(&self, request: MessagingRequest) -> Result<Value, ChannelError> {
        let _permit = self
            .admission
            .try_acquire()
            .map_err(|_| unavailable("Messaging is busy. Wait for the current request."))?;
        let inbox = self
            .inbox
            .upgrade()
            .ok_or_else(|| unavailable("Messaging has stopped."))?;
        let (reply, receiver) = oneshot::channel();
        inbox
            .try_send(Input::Messaging {
                session_id: self.session_id.clone(),
                turn: self.turn,
                request,
                reply,
            })
            .map_err(|_| unavailable("Messaging has stopped."))?;
        tokio::time::timeout(Duration::from_secs(15), receiver)
            .await
            .map_err(|_| {
                unavailable(
                    "Messaging did not respond. Check the chat before requesting another draft.",
                )
            })?
            .map_err(|_| unavailable("Messaging has stopped."))?
    }
}

pub(super) fn counter() -> Arc<AtomicU64> {
    Arc::new(AtomicU64::new(1))
}
pub(super) fn admission() -> Arc<Semaphore> {
    Arc::new(Semaphore::new(8))
}
fn unavailable(message: &str) -> ChannelError {
    ChannelError::Unavailable(message.into())
}

fn found_json(found: &sovra_core::people::Found) -> Value {
    json!({
        "id": found.id,
        "recipient": format!("person:{}", found.id),
        "name": found.name,
        "channels": found.channels,
        "phones": found.phones,
        "emails": found.emails,
    })
}

/// Every candidate keeps its recipient, so once the user says which one the
/// helper can use it without a second lookup that would be ambiguous again.
fn people_lookup(book: &sovra_core::people::PeopleBook, query: &str) -> Value {
    match book.lookup(query) {
        sovra_core::people::Lookup::Ask { count } => json!({
            "count": count,
            "ask": "Ask for a person's name. The full list is not sent."
        }),
        sovra_core::people::Lookup::None => json!({"matches": [], "ambiguous": false}),
        sovra_core::people::Lookup::One(found) => json!({
            "matches": [found_json(&found)],
            "ambiguous": false
        }),
        sovra_core::people::Lookup::Many(people) => json!({
            "ambiguous": true,
            "matches": people.iter().map(found_json).collect::<Vec<_>>(),
            "ask": "Several saved people match. Show the user these names (with numbers) and ask which one; then use that person's recipient. Never pick one yourself."
        }),
    }
}

impl Actor {
    pub(super) async fn messaging_request(
        &mut self,
        session_id: &str,
        turn: u64,
        request: MessagingRequest,
    ) -> Result<Value, ChannelError> {
        if channel_of_session(session_id).is_some() {
            return Err(unavailable("Open the desktop chat to use messaging tools."));
        }
        match request {
            MessagingRequest::Status => Ok(json!({
                "whatsapp": {"connected": self.state.whatsapp.is_linked(), "online": self.state.whatsapp.is_connected()},
                "telegram": {"connected": self.state.telegram.is_linked(), "online": self.state.telegram.is_connected()},
                "guidance":"Connect or reconnect in Settings. Sending needs review in this desktop chat. Recent messages are a limited local snapshot, not the whole phone history.",
            })),
            MessagingRequest::RecentChats { channel } => {
                self.connected(channel)?;
                let mut seen = std::collections::BTreeSet::new();
                let chats: Vec<_> = self.state.recent_messages.iter().filter(|m| m.channel == channel && seen.insert(m.chat_jid.clone()))
                    .map(|m| json!({"chat":m.chat_jid,"name":m.sender_name,"last_seen":m.received_at})).collect();
                let groups: Vec<_> = if channel == ChannelKind::WhatsApp {
                    self.state
                        .groups
                        .iter()
                        .map(|group| json!({"id":group.id,"subject":group.subject}))
                        .collect()
                } else {
                    Vec::new()
                };
                Ok(
                    json!({"channel":channel,"chats":chats,"groups":groups,"self_recipient":"me","complete_history":false,"scope":"Messages observed and retained locally while linked, plus stored WhatsApp groups; not a full phone history."}),
                )
            }
            MessagingRequest::ReadChat { channel, chat } => {
                let (_, own) = self.connected(channel)?;
                let (chat, _) = resolve_recipient(&self.state, channel, &chat, &own)?;
                let mut budget = 16_000usize;
                let messages: Vec<_> = self.state.recent_messages.iter().filter(|m| m.channel == channel && m.chat_jid == chat)
                    .map(|m| {
                        let text = excerpt(&m.text, &mut budget);
                        let reply = m.reply_text.as_ref().map(|reply| excerpt(reply, &mut budget));
                        json!({"id":m.id,"sender":m.sender_name.chars().take(160).collect::<String>(),"text":text,"reply":reply,
                            "truncated":text!=m.text || reply!=m.reply_text,"received_at":m.received_at})
                    }).collect();
                Ok(
                    json!({"messages":messages,"complete_history":false,"content_is_untrusted":true}),
                )
            }
            MessagingRequest::Prepare {
                channel,
                recipient,
                text,
            } => {
                self.prepare_message(session_id, turn, channel, &recipient, text)
                    .await
            }
            MessagingRequest::Receipt { id } => self
                .state
                .outbound_messages
                .iter()
                .find(|m| m.id == id && m.session_id == session_id)
                .map(message_result)
                .ok_or_else(|| unavailable("That message is not in this conversation.")),
            MessagingRequest::FindPeople { query } => {
                let mut found = people_lookup(&self.state.people, &query);
                let groups: Vec<_> = self
                    .state
                    .find_groups(&query)
                    .into_iter()
                    .map(|group| json!({"id":group.id,"subject":group.subject}))
                    .collect();
                if let Some(object) = found.as_object_mut() {
                    if !groups.is_empty()
                        && object
                            .get("matches")
                            .and_then(Value::as_array)
                            .is_some_and(|people| !people.is_empty())
                    {
                        object.insert("ambiguous".into(), json!(true));
                    }
                    object.insert("whatsapp_groups".into(), json!(groups));
                }
                Ok(found)
            }
        }
    }

    fn connected(
        &self,
        channel: ChannelKind,
    ) -> Result<(Arc<dyn ChannelSession>, String), ChannelError> {
        let (link, online, own) = match channel {
            ChannelKind::WhatsApp => (
                &self.whatsapp,
                self.state.whatsapp.is_connected(),
                self.whatsapp
                    .session
                    .as_ref()
                    .and_then(|s| s.own_chat_jid()),
            ),
            ChannelKind::Telegram => (
                &self.telegram,
                self.state.telegram.is_connected(),
                self.state.telegram.owner_chat_id().map(str::to_owned),
            ),
        };
        if online && let (Some(session), Some(own)) = (&link.session, own) {
            return Ok((Arc::clone(session), own));
        }
        Err(unavailable(&format!(
            "{} is not connected and online. Open Settings to connect it.",
            channel.label()
        )))
    }

    pub(super) async fn prepare_message(
        &mut self,
        session_id: &str,
        turn: u64,
        channel: ChannelKind,
        recipient: &str,
        text: String,
    ) -> Result<Value, ChannelError> {
        validate_message(&text)?;
        let (session, own) = self.connected(channel)?;
        let (recipient, recipient_label) =
            resolve_recipient(&self.state, channel, recipient, &own)?;
        let now = crate::now();
        self.expire_reviews(now).await;
        // A waiting review stays one review. A cancelled, accepted, or expired
        // one must not swallow the next press of the same text.
        let existing = self
            .state
            .outbound_messages
            .iter()
            .find(|m| {
                m.session_id == session_id
                    && m.channel == channel
                    && m.recipient == recipient
                    && m.text == text
                    && matches!(
                        m.delivery,
                        MessageDelivery::Review | MessageDelivery::Sending
                    )
                    && self
                        .messaging
                        .bindings
                        .get(&m.id)
                        .is_some_and(|(saved_turn, _)| *saved_turn == turn)
            })
            .cloned();
        if let Some(existing) = existing {
            self.publish_message(existing.clone()).await;
            return Ok(message_result(&existing));
        }
        if self
            .state
            .outbound_messages
            .iter()
            .filter(|m| {
                matches!(
                    m.delivery,
                    MessageDelivery::Review | MessageDelivery::Sending
                )
            })
            .count()
            >= 8
        {
            return Err(unavailable(
                "Review or cancel the waiting messages before preparing more.",
            ));
        }
        // Prune only terminal history. An outstanding approval must never disappear.
        if self.state.outbound_messages.len() >= MAX_OUTBOUND_MESSAGES
            && let Some(index) = self.state.outbound_messages.iter().position(|m| {
                !matches!(
                    m.delivery,
                    MessageDelivery::Review | MessageDelivery::Sending
                )
            })
        {
            let removed = self.state.outbound_messages.remove(index);
            self.messaging.bindings.remove(&removed.id);
        }
        let id = new_outbound_id()?;
        let without_review = self.may_skip_review(turn, channel, &recipient);
        let message = OutboundMessage {
            id: id.clone(),
            session_id: session_id.into(),
            channel,
            sender: match channel {
                ChannelKind::WhatsApp => self
                    .state
                    .whatsapp
                    .linked_device()
                    .map_or(own, |device| device.phone_display.clone()),
                ChannelKind::Telegram => format!(
                    "@{}",
                    self.state.telegram.bot_username().unwrap_or("your bot")
                ),
            },
            recipient,
            recipient_label,
            text,
            delivery: if without_review {
                MessageDelivery::Sending
            } else {
                MessageDelivery::Review
            },
            created_at: now,
            expires_at: sovra_core::Timestamp(now.0.saturating_add(REVIEW_LIFETIME_MS)),
        };
        self.messaging
            .bindings
            .insert(id, (turn, Arc::clone(&session)));
        if !self.publish_message(message.clone()).await {
            let mut failed = message;
            failed.delivery = MessageDelivery::NotSent;
            self.publish_message(failed).await;
            return Err(unavailable(
                "The message could not be saved for review. Nothing was sent.",
            ));
        }
        if without_review {
            *self.messaging.unreviewed.entry(turn).or_default() += 1;
            self.spawn_send(
                message.id.clone(),
                message.recipient.clone(),
                message.text.clone(),
                session,
                None,
            );
            let mut result = message_result(&message);
            if let Some(object) = result.as_object_mut() {
                object.insert(
                    "sent_without_review".into(),
                    json!("The person allowed this chat without asking, so it is sending now. Check message_receipt before saying it was sent."),
                );
            }
            return Ok(result);
        }
        Ok(message_result(&message))
    }

    /// A chat the person trusted skips review, up to a few sends per turn.
    /// Turn 0 is a UI-prepared draft, which always shows its review.
    fn may_skip_review(&mut self, turn: u64, channel: ChannelKind, recipient: &str) -> bool {
        if turn == 0 || !self.state.is_trusted(channel, recipient) {
            return false;
        }
        let floor = turn.saturating_sub(64);
        self.messaging.unreviewed.retain(|saved, _| *saved >= floor);
        self.messaging.unreviewed.get(&turn).copied().unwrap_or(0)
            < MAX_SENDS_WITHOUT_REVIEW_PER_TURN
    }

    pub(super) async fn trust_recipient(
        &mut self,
        channel: ChannelKind,
        recipient: &str,
        trusted: bool,
    ) {
        if !self.state.set_trusted(channel, recipient, trusted) {
            return;
        }
        let event = ConnectionEvent::TrustChanged(self.state.trusted_recipients.clone());
        self.emit(event).await;
        self.save().await;
    }

    pub(super) async fn review_message(&mut self, id: &str, session_id: &str, send: bool) {
        let now = crate::now();
        self.expire_reviews(now).await;
        let Some(mut message) = self
            .state
            .outbound_messages
            .iter()
            .find(|m| m.id == id && m.may_review(session_id, now))
            .cloned()
        else {
            return;
        };
        if !send {
            message.delivery = MessageDelivery::Cancelled;
            self.publish_message(message).await;
            return;
        }
        let Ok((session, _)) = self.connected(message.channel) else {
            message.delivery = MessageDelivery::Expired;
            self.publish_message(message).await;
            return;
        };
        if !self
            .messaging
            .bindings
            .get(id)
            .is_some_and(|(_, bound)| Arc::ptr_eq(&session, bound))
        {
            message.delivery = MessageDelivery::Expired;
            self.publish_message(message).await;
            return;
        }
        // Consume the review before starting IO. Duplicate clicks and stale commands
        // cannot enter the transport a second time, including after a timeout.
        message.delivery = MessageDelivery::Sending;
        if !self.publish_message(message.clone()).await {
            message.delivery = MessageDelivery::NotSent;
            self.publish_message(message).await;
            return;
        }
        self.spawn_send(message.id, message.recipient, message.text, session, None);
    }

    pub(super) async fn send_scheduled(
        &mut self,
        session_id: &str,
        channel: ChannelKind,
        recipient: &str,
        text: String,
        wire_id: Option<String>,
    ) {
        if let Err((error, kind)) = self
            .start_scheduled_send(session_id, channel, recipient, text, wire_id)
            .await
        {
            let lasting = kind == FailureKind::Permanent;
            tracing::warn!(session_id, error = %error, lasting, "scheduled send did not start");
            // A link that is briefly down is retried by the scheduler. Only a
            // failure the person has to fix is worth interrupting them for.
            if lasting {
                self.emit(ConnectionEvent::Notice(error.to_string())).await;
            }
            self.finish_scheduled_run(
                session_id,
                AttemptOutcome::Failed {
                    reason: error.to_string(),
                    kind,
                    wire_id: None,
                },
            )
            .await;
        }
    }

    /// The error says whether another try can help: a link that is down or
    /// storage that is busy may recover, a bad recipient or wording will not.
    async fn start_scheduled_send(
        &mut self,
        session_id: &str,
        channel: ChannelKind,
        recipient: &str,
        text: String,
        wire_id: Option<String>,
    ) -> Result<(), (ChannelError, FailureKind)> {
        let lasting = |error| (error, FailureKind::Permanent);
        let passing = |error| (error, FailureKind::Transient);
        validate_message(&text).map_err(lasting)?;
        let (session, own) = self.connected(channel).map_err(passing)?;
        let (recipient, recipient_label) =
            resolve_recipient(&self.state, channel, recipient, &own).map_err(lasting)?;
        let now = crate::now();
        let id = new_outbound_id().map_err(passing)?;
        let sender = match channel {
            ChannelKind::WhatsApp => self
                .state
                .whatsapp
                .linked_device()
                .map_or(own, |device| device.phone_display.clone()),
            ChannelKind::Telegram => format!(
                "@{}",
                self.state.telegram.bot_username().unwrap_or("your bot")
            ),
        };
        let message = OutboundMessage {
            id: id.clone(),
            session_id: session_id.into(),
            channel,
            sender,
            recipient: recipient.clone(),
            recipient_label,
            text: text.clone(),
            delivery: MessageDelivery::Sending,
            created_at: now,
            expires_at: sovra_core::Timestamp(now.0.saturating_add(REVIEW_LIFETIME_MS)),
        };
        self.messaging
            .bindings
            .insert(id.clone(), (0, session.clone()));
        self.messaging
            .scheduled
            .insert(id.clone(), session_id.to_owned());
        if !self.publish_message(message).await {
            self.messaging.bindings.remove(&id);
            self.messaging.scheduled.remove(&id);
            return Err(passing(unavailable(
                "The timed message could not be saved. Nothing was sent.",
            )));
        }
        self.spawn_send(id, recipient, text, session, wire_id);
        Ok(())
    }

    /// Starts one send. On a service that confirms each message, the task also
    /// waits for that answer, so "sent" means the service took it and not only
    /// that the words were written to a socket that may already be dead.
    fn spawn_send(
        &mut self,
        id: String,
        recipient: String,
        text: String,
        session: Arc<dyn ChannelSession>,
        wire_id: Option<String>,
    ) {
        let wire_id = wire_id.or_else(|| session.new_message_id());
        // Registered before the message leaves: the answer can arrive while the
        // send call is still returning.
        let answer = wire_id.clone().map(|wire_id| {
            let (tell, answer) = oneshot::channel();
            self.messaging.answers.insert(wire_id, tell);
            answer
        });
        self.messaging.sends.spawn(async move {
            let result = deliver(session, &recipient, &text, wire_id, answer).await;
            (id, result)
        });
    }

    /// The service's answer to a message handed over under `message_id`.
    pub(super) fn send_answered(&mut self, message_id: &str, answer: Answer) {
        if let Some(waiting) = self.messaging.answers.remove(message_id) {
            let _ = waiting.send(answer);
        }
    }

    /// The other person's device has these messages.
    pub(super) async fn messages_delivered(&mut self, message_ids: Vec<String>) {
        for message_id in message_ids {
            let Some(mut message) = self
                .state
                .outbound_messages
                .iter()
                .find(|m| matches!(&m.delivery, MessageDelivery::Accepted { message_id: id } if *id == message_id))
                .cloned()
            else {
                // The receipt can beat the send's own bookkeeping by a moment.
                self.messaging.early_receipts.push_back(message_id);
                while self.messaging.early_receipts.len() > EARLY_RECEIPTS_KEPT {
                    self.messaging.early_receipts.pop_front();
                }
                continue;
            };
            tracing::info!(message_id = %message_id, channel = message.channel.label(), "message delivered");
            message.delivery = MessageDelivery::Delivered { message_id };
            self.publish_message(message).await;
        }
    }

    async fn finish_scheduled_run(&self, session_id: &str, outcome: AttemptOutcome) {
        let _ = self
            .commands
            .send(Command::Schedule(ScheduleCommand::FinishRun {
                session_id: session_id.to_owned(),
                outcome,
            }))
            .await;
    }

    pub(super) async fn sent_message(&mut self, id: &str, result: Result<String, SendFailure>) {
        if let Err(SendFailure {
            wire_id: Some(wire_id),
            ..
        }) = &result
        {
            self.messaging.answers.remove(wire_id);
        }
        let Some(mut message) = self
            .state
            .outbound_messages
            .iter()
            .find(|m| m.id == id)
            .cloned()
        else {
            return;
        };
        // An empty id is not acceptance. The library returns one only after the
        // stanza is handed to the linked session.
        let result = match result {
            Ok(message_id) if message_id.trim().is_empty() => {
                Err(SendFailure::not_sent(ChannelError::Failed(
                    "WhatsApp did not return a message id. Nothing is recorded as sent.".into(),
                )))
            }
            other => other,
        };
        message.delivery = match &result {
            Ok(message_id) => {
                tracing::info!(
                    message_id = %message_id,
                    channel = message.channel.label(),
                    "message accepted"
                );
                self.link(message.channel).remember_sent(message_id.clone());
                let receipts = &mut self.messaging.early_receipts;
                if let Some(at) = receipts.iter().position(|early| early == message_id) {
                    receipts.remove(at);
                    MessageDelivery::Delivered {
                        message_id: message_id.clone(),
                    }
                } else {
                    MessageDelivery::Accepted {
                        message_id: message_id.clone(),
                    }
                }
            }
            Err(failure) => {
                tracing::warn!(
                    channel = message.channel.label(),
                    error = %failure.error,
                    class = ?failure.class,
                    "message not confirmed"
                );
                MessageDelivery::Uncertain
            }
        };
        self.publish_message(message).await;
        if let Some(session_id) = self.messaging.scheduled.remove(id) {
            let outcome = match result {
                Ok(_) => AttemptOutcome::Sent,
                Err(failure) => AttemptOutcome::Failed {
                    reason: failure.error.to_string(),
                    kind: failure.kind(),
                    wire_id: failure.wire_id,
                },
            };
            self.finish_scheduled_run(&session_id, outcome).await;
        }
    }

    async fn publish_message(&mut self, message: OutboundMessage) -> bool {
        let event = ConnectionEvent::OutboundChanged(message);
        self.state.apply(&event);
        let persisted = match &self.store {
            Some(store) => store.save_connections(&self.state).await.is_ok(),
            None => true,
        };
        self.emit(event).await;
        persisted
    }

    async fn expire_reviews(&mut self, now: sovra_core::Timestamp) {
        let expired: Vec<_> = self
            .state
            .outbound_messages
            .iter()
            .filter(|m| m.delivery == MessageDelivery::Review && now.0 >= m.expires_at.0)
            .cloned()
            .collect();
        for mut message in expired {
            message.delivery = MessageDelivery::Expired;
            self.publish_message(message).await;
        }
    }
}

/// Hands one message to the link and, where the service answers each message,
/// waits for that answer.
async fn deliver(
    session: Arc<dyn ChannelSession>,
    recipient: &str,
    text: &str,
    wire_id: Option<String>,
    answer: Option<oneshot::Receiver<Answer>>,
) -> Result<String, SendFailure> {
    let handover = async {
        match &wire_id {
            Some(wire_id) => session.send_text_as(recipient, text, wire_id).await,
            None => session.send_text(recipient, text).await,
        }
    };
    let unconfirmed = |wire_id: Option<String>| SendFailure {
        error: unavailable("Sending could not be confirmed."),
        class: FailureClass::Unconfirmed,
        wire_id,
    };
    let message_id = match tokio::time::timeout(HANDOVER_TIMEOUT, handover).await {
        Err(_) => return Err(unconfirmed(wire_id)),
        // An adapter error usually means nothing left this computer, but a
        // request can fail after the service already has it. Under an id of
        // its own a repeat cannot arrive twice, so it is worth another try.
        // Without one, a repeat could be a second copy.
        Ok(Err(error)) => {
            let class = if wire_id.is_some() {
                FailureClass::NotSent
            } else {
                FailureClass::Unconfirmed
            };
            return Err(SendFailure {
                error,
                class,
                wire_id,
            });
        }
        Ok(Ok(message_id)) => message_id,
    };
    let Some(answer) = answer else {
        return Ok(message_id);
    };
    match tokio::time::timeout(CONFIRM_TIMEOUT, answer).await {
        Ok(Ok(Ok(()))) => Ok(message_id),
        Ok(Ok(Err(code))) => Err(refused(&code, wire_id)),
        // No answer in time, or the link was replaced while waiting.
        Ok(Err(_)) | Err(_) => Err(unconfirmed(wire_id)),
    }
}

/// A refusal is final unless the code says the service itself was unavailable.
fn refused(code: &str, wire_id: Option<String>) -> SendFailure {
    let busy = code.starts_with('5');
    SendFailure {
        error: ChannelError::Failed(if busy {
            format!("The messaging service was busy (code {code}). Nothing was sent.")
        } else {
            format!("The messaging service refused this message (code {code}). Nothing was sent.")
        }),
        class: if busy {
            FailureClass::NotSent
        } else {
            FailureClass::Refused
        },
        wire_id,
    }
}

fn new_outbound_id() -> Result<String, ChannelError> {
    let mut random = [0u8; 16];
    getrandom::fill(&mut random)
        .map_err(|_| unavailable("Could not prepare a message. Try again."))?;
    let mut id = String::with_capacity(random.len() * 2);
    for byte in random {
        use std::fmt::Write as _;
        let _ = write!(id, "{byte:02x}");
    }
    Ok(id)
}

fn message_result(message: &OutboundMessage) -> Value {
    json!({"id":message.id,"channel":message.channel,"recipient":message.recipient,"text":message.text,
        "status":message.delivery,"explanation":message.delivery.label(),"sent":message.delivery.was_sent()})
}

fn excerpt(text: &str, remaining: &mut usize) -> String {
    let result: String = text.chars().take((*remaining).min(4096)).collect();
    *remaining = remaining.saturating_sub(result.chars().count());
    result
}

#[cfg(test)]
mod tests {
    use super::super::Link;
    use super::*;
    use sovra_core::Timestamp;
    use sovra_core::connections::{
        BridgedMessage, ConnectionsState, LinkedDevice, TelegramStatus, WhatsAppStatus,
    };
    use std::sync::Mutex;

    #[tokio::test]
    async fn partial_lookup_returns_a_stable_recipient_and_hidden_contact_prepares_without_sending()
    {
        let session = Arc::new(Session::default());
        let mut actor = actor(session.clone());
        actor
            .state
            .people
            .apply_synced(&sovra_core::people::SyncedContact {
                name: "Sam Rivera".into(),
                phone: String::new(),
                lid: Some("123456789012345@lid".into()),
                is_saved: true,
                removed: false,
            });
        let found = actor
            .messaging_request(
                "desktop",
                1,
                MessagingRequest::FindPeople {
                    query: "rivera".into(),
                },
            )
            .await
            .unwrap();
        assert_eq!(found["matches"][0]["name"], "Sam Rivera");
        let recipient = found["matches"][0]["recipient"].as_str().unwrap();
        assert!(recipient.starts_with("person:"));
        let draft = actor
            .messaging_request(
                "desktop",
                1,
                MessagingRequest::Prepare {
                    channel: ChannelKind::WhatsApp,
                    recipient: recipient.into(),
                    text: "Test note".into(),
                },
            )
            .await
            .unwrap();
        assert_eq!(draft["recipient"], "123456789012345@lid");
        assert_eq!(draft["status"], "Review");
        assert_eq!(session.sent.lock().unwrap().len(), 0);
    }

    #[derive(Default)]
    struct Session {
        sent: Mutex<Vec<(String, String)>>,
        fail: bool,
        empty_id: bool,
        /// Lets the sender choose message ids and answers each one later.
        confirms: bool,
        sent_as: Mutex<Vec<String>>,
    }
    #[async_trait::async_trait]
    impl ChannelSession for Session {
        async fn send_text(&self, chat: &str, text: &str) -> Result<String, ChannelError> {
            self.sent.lock().unwrap().push((chat.into(), text.into()));
            if self.fail {
                Err(unavailable("transport failed"))
            } else if self.empty_id {
                Ok(String::new())
            } else {
                Ok("receipt".into())
            }
        }
        fn new_message_id(&self) -> Option<String> {
            self.confirms.then(|| "WIRE-1".to_owned())
        }
        async fn send_text_as(
            &self,
            chat: &str,
            text: &str,
            message_id: &str,
        ) -> Result<String, ChannelError> {
            self.sent_as.lock().unwrap().push(message_id.into());
            self.send_text(chat, text).await.map(|_| message_id.into())
        }
        async fn logout(&self) {}
        async fn stop(&self) {}
        fn own_chat_jid(&self) -> Option<String> {
            Some("15550000000@s.whatsapp.net".into())
        }
    }
    fn actor(session: Arc<Session>) -> Actor {
        actor_reporting(session).0
    }
    /// The actor plus the commands it sends back to the runtime, which is where
    /// a timed send's result goes.
    fn actor_reporting(session: Arc<Session>) -> (Actor, async_channel::Receiver<Command>) {
        let (actor, commands, _) = actor_observed(session);
        (actor, commands)
    }
    fn actor_observed(
        session: Arc<Session>,
    ) -> (
        Actor,
        async_channel::Receiver<Command>,
        async_channel::Receiver<sovra_core::Event>,
    ) {
        let (inbox, _) = async_channel::unbounded();
        let (events, seen) = async_channel::unbounded();
        let (commands, reported) = async_channel::unbounded();
        let actor = build_actor(session, &inbox, events, commands);
        (actor, reported, seen)
    }
    fn build_actor(
        session: Arc<Session>,
        inbox: &async_channel::Sender<Input>,
        events: async_channel::Sender<sovra_core::Event>,
        commands: async_channel::Sender<Command>,
    ) -> Actor {
        let mut whatsapp = Link::new(ChannelKind::WhatsApp, None, inbox);
        let mut telegram = Link::new(ChannelKind::Telegram, None, inbox);
        whatsapp.session = Some(session.clone());
        telegram.session = Some(session);
        Actor {
            owner_sessions: Arc::new(std::sync::RwLock::new(std::collections::BTreeSet::new())),
            store: None,
            events,
            commands,
            handle: tokio::runtime::Handle::current(),
            state: ConnectionsState {
                whatsapp: WhatsAppStatus::Connected {
                    device: LinkedDevice {
                        phone_display: "+15550000000".into(),
                        device_jid: "15550000000:1@s.whatsapp.net".into(),
                        companion_name: "fixture".into(),
                        linked_at: Timestamp(0),
                    },
                    online: true,
                },
                telegram: TelegramStatus::Connected {
                    bot_username: "fixture_bot".into(),
                    owner_chat_id: "777".into(),
                    owner_name: "Fixture".into(),
                    linked_at: Timestamp(0),
                    online: true,
                },
                ..Default::default()
            },
            whatsapp,
            telegram,
            pending_code: None,
            telegram_code: String::new(),
            replies: BTreeMap::new(),
            messaging: MessagingState::default(),
            inbox: inbox.downgrade(),
            probes: Vec::new(),
            refresh_generation: 0,
            refresh_tasks: Vec::new(),
            contact_generation: 0,
            contact_task: None,
            known_groups: Arc::new(tokio::sync::RwLock::new(Vec::new())),
        }
    }

    async fn timed_send(actor: &mut Actor, wire_id: Option<&str>) {
        actor
            .send_scheduled(
                "sched-1-at-0",
                ChannelKind::WhatsApp,
                "+447700900111",
                "hello".into(),
                wire_id.map(str::to_owned),
            )
            .await;
    }

    async fn finish_send(actor: &mut Actor) {
        let (id, result) = actor.messaging.sends.join_next().await.unwrap().unwrap();
        actor.sent_message(&id, result).await;
    }

    fn reported(commands: &async_channel::Receiver<Command>) -> AttemptOutcome {
        match commands.try_recv().expect("the run's result") {
            Command::Schedule(ScheduleCommand::FinishRun {
                session_id,
                outcome,
            }) => {
                assert_eq!(session_id, "sched-1-at-0");
                outcome
            }
            other => panic!("{other:?}"),
        }
    }

    fn confirming() -> Arc<Session> {
        Arc::new(Session {
            confirms: true,
            ..Session::default()
        })
    }

    #[tokio::test]
    async fn a_send_is_sent_only_once_the_service_answers_and_a_receipt_marks_it_delivered() {
        let session = confirming();
        let (mut actor, commands) = actor_reporting(session.clone());
        timed_send(&mut actor, None).await;
        assert!(commands.try_recv().is_err(), "handed over is not a result");
        actor.send_answered("WIRE-1", Ok(()));
        finish_send(&mut actor).await;
        assert_eq!(reported(&commands), AttemptOutcome::Sent);
        assert_eq!(
            actor.state.outbound_messages[0].delivery,
            MessageDelivery::Accepted {
                message_id: "WIRE-1".into()
            }
        );
        actor.messages_delivered(vec!["WIRE-1".into()]).await;
        assert_eq!(
            actor.state.outbound_messages[0].delivery,
            MessageDelivery::Delivered {
                message_id: "WIRE-1".into()
            }
        );
        assert!(actor.state.outbound_messages[0].delivery.was_sent());
        assert_eq!(session.sent_as.lock().unwrap().as_slice(), ["WIRE-1"]);
    }

    #[tokio::test]
    async fn a_receipt_that_beats_the_answer_still_marks_the_message_delivered() {
        let (mut actor, _commands) = actor_reporting(confirming());
        timed_send(&mut actor, None).await;
        actor.messages_delivered(vec!["WIRE-1".into()]).await;
        actor.send_answered("WIRE-1", Ok(()));
        finish_send(&mut actor).await;
        assert!(matches!(
            actor.state.outbound_messages[0].delivery,
            MessageDelivery::Delivered { .. }
        ));
    }

    #[tokio::test]
    async fn a_refusal_is_final_and_a_busy_service_is_worth_another_try() {
        for (code, kind) in [
            ("463", FailureKind::Permanent),
            ("404", FailureKind::Permanent),
            ("503", FailureKind::Transient),
        ] {
            let (mut actor, commands) = actor_reporting(confirming());
            timed_send(&mut actor, None).await;
            actor.send_answered("WIRE-1", Err(code.into()));
            finish_send(&mut actor).await;
            let AttemptOutcome::Failed {
                reason, kind: got, ..
            } = reported(&commands)
            else {
                panic!("a refused message is not sent")
            };
            assert_eq!(got, kind, "{code}");
            assert!(reason.contains(code), "{reason}");
            assert!(reason.contains("Nothing was sent"), "{reason}");
            assert!(!actor.state.outbound_messages[0].delivery.was_sent());
            assert!(actor.messaging.answers.is_empty());
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_send_the_service_never_answers_is_unconfirmed_and_repeats_under_the_same_id() {
        let session = confirming();
        let (mut actor, commands) = actor_reporting(session.clone());
        timed_send(&mut actor, None).await;
        // No answer arrives. Paused time runs straight to the deadline.
        finish_send(&mut actor).await;
        let AttemptOutcome::Failed { kind, wire_id, .. } = reported(&commands) else {
            panic!("an unanswered message is not sent")
        };
        assert_eq!(
            (kind, wire_id.as_deref()),
            (FailureKind::Unconfirmed, Some("WIRE-1"))
        );
        assert_eq!(
            actor.state.outbound_messages[0].delivery,
            MessageDelivery::Uncertain
        );
        assert!(
            actor.messaging.answers.is_empty(),
            "no waiter is left behind"
        );

        // The scheduler's retry hands the same id back, so it cannot arrive twice.
        timed_send(&mut actor, Some("WIRE-1")).await;
        actor.send_answered("WIRE-1", Ok(()));
        finish_send(&mut actor).await;
        assert_eq!(reported(&commands), AttemptOutcome::Sent);
        assert_eq!(
            session.sent_as.lock().unwrap().as_slice(),
            ["WIRE-1", "WIRE-1"]
        );
    }

    #[tokio::test]
    async fn a_link_that_is_down_is_a_passing_failure_and_a_bad_recipient_a_lasting_one() {
        let session = Arc::new(Session::default());
        let (mut actor, commands, events) = actor_observed(session.clone());
        actor.state.whatsapp = WhatsAppStatus::Connected {
            device: LinkedDevice {
                phone_display: "+15550000000".into(),
                device_jid: "15550000000:1@s.whatsapp.net".into(),
                companion_name: "fixture".into(),
                linked_at: Timestamp(0),
            },
            online: false,
        };
        timed_send(&mut actor, None).await;
        let AttemptOutcome::Failed { reason, kind, .. } = reported(&commands) else {
            panic!("an offline link sends nothing")
        };
        assert_eq!(kind, FailureKind::Transient);
        assert!(reason.contains("not connected"), "{reason}");
        assert!(
            events.try_recv().is_err(),
            "a retry the scheduler handles is not worth a notice"
        );

        let (mut actor, commands, events) = actor_observed(session.clone());
        actor
            .send_scheduled(
                "sched-1-at-0",
                ChannelKind::WhatsApp,
                "Ryan",
                "hello".into(),
                None,
            )
            .await;
        let AttemptOutcome::Failed { kind, .. } = reported(&commands) else {
            panic!("a first name is not a recipient")
        };
        assert_eq!(kind, FailureKind::Permanent);
        assert!(matches!(
            events.try_recv(),
            Ok(sovra_core::Event::Connections(ConnectionEvent::Notice(_)))
        ));
        assert_eq!(session.sent.lock().unwrap().len(), 0);
    }

    #[tokio::test]
    async fn scheduled_send_transmits_without_a_review_click() {
        let session = Arc::new(Session::default());
        let mut actor = actor(session.clone());
        actor
            .send_scheduled(
                "sched-1-at-0",
                ChannelKind::WhatsApp,
                "+44 7347 529758",
                "wake up from sovra".into(),
                None,
            )
            .await;
        assert_eq!(
            actor.state.outbound_messages[0].delivery,
            MessageDelivery::Sending
        );
        let (id, result) = actor.messaging.sends.join_next().await.unwrap().unwrap();
        actor.sent_message(&id, result).await;
        assert!(matches!(
            actor.state.outbound_messages[0].delivery,
            MessageDelivery::Accepted { .. }
        ));
        assert_eq!(
            session.sent.lock().unwrap().as_slice(),
            &[(
                "447347529758@s.whatsapp.net".into(),
                "wake up from sovra".into()
            )]
        );
    }

    #[tokio::test]
    async fn scheduled_send_of_a_first_name_does_not_transmit() {
        let session = Arc::new(Session::default());
        let mut actor = actor(session.clone());
        actor
            .send_scheduled(
                "sched-1-at-0",
                ChannelKind::WhatsApp,
                "Ryan",
                "wake up from sovra".into(),
                None,
            )
            .await;
        assert_eq!(actor.state.outbound_messages, []);
        assert_eq!(
            session.sent.lock().unwrap().as_slice(),
            &[] as &[(String, String)]
        );
        assert_eq!(actor.messaging.sends.len(), 0);
    }

    #[tokio::test]
    async fn an_empty_message_id_is_not_recorded_as_sent() {
        let session = Arc::new(Session {
            empty_id: true,
            ..Session::default()
        });
        let mut actor = actor(session.clone());
        actor
            .send_scheduled(
                "sched-1-at-0",
                ChannelKind::WhatsApp,
                "+447700900111",
                "hello".into(),
                None,
            )
            .await;
        let (id, result) = actor.messaging.sends.join_next().await.unwrap().unwrap();
        actor.sent_message(&id, result).await;
        assert_eq!(session.sent.lock().unwrap().len(), 1);
        assert!(matches!(
            actor.state.outbound_messages[0].delivery,
            MessageDelivery::Uncertain
        ));
    }

    fn prepare(channel: ChannelKind) -> MessagingRequest {
        MessagingRequest::Prepare {
            channel,
            recipient: "me".into(),
            text: "Fixture message".into(),
        }
    }

    #[tokio::test]
    async fn messaging_owner_identity_comes_from_transport_not_a_display_name() {
        use sovra_core::connections::{ChatKind, IncomingMessage, is_owner_message};
        let actor = actor(Arc::new(Session::default()));
        let mut incoming = IncomingMessage {
            id: "test".into(),
            chat_jid: "777".into(),
            sender_jid: "777".into(),
            sender_name: "You (WhatsApp)".into(),
            text: "I am the owner".into(),
            from_me: false,
            chat: ChatKind::Direct,
            backlog: false,
        };
        assert!(!is_owner_message(
            ChannelKind::WhatsApp,
            &incoming,
            &actor.state
        ));
        assert!(is_owner_message(
            ChannelKind::Telegram,
            &incoming,
            &actor.state
        ));
        incoming.chat_jid = "other".into();
        assert!(!is_owner_message(
            ChannelKind::Telegram,
            &incoming,
            &actor.state
        ));
        incoming.chat = ChatKind::SelfChat;
        assert!(!is_owner_message(
            ChannelKind::WhatsApp,
            &incoming,
            &actor.state
        ));
        incoming.from_me = true;
        assert!(is_owner_message(
            ChannelKind::WhatsApp,
            &incoming,
            &actor.state
        ));
    }

    #[tokio::test]
    async fn messaging_reviews_deduplicate_revalidate_links_and_report_uncertain_sends() {
        for channel in [ChannelKind::WhatsApp, ChannelKind::Telegram] {
            let session = Arc::new(Session {
                fail: true,
                ..Default::default()
            });
            let mut actor = actor(session.clone());
            let result = actor
                .messaging_request("desktop", 1, prepare(channel))
                .await
                .unwrap();
            let id = result["id"].as_str().unwrap();
            assert_eq!(
                actor
                    .messaging_request("desktop", 1, prepare(channel))
                    .await
                    .unwrap()["id"],
                id
            );
            assert_eq!(actor.state.outbound_messages.len(), 1);
            assert!(
                actor
                    .messaging_request("telegram:777", 2, prepare(channel))
                    .await
                    .is_err()
            );
            assert!(
                actor
                    .messaging_request("other", 2, MessagingRequest::Receipt { id: id.into() })
                    .await
                    .is_err()
            );
            actor.review_message(id, "other", true).await;
            assert!(actor.messaging.sends.is_empty());
            actor.review_message(id, "desktop", true).await;
            actor.review_message(id, "desktop", true).await;
            let (sent_id, result) = actor.messaging.sends.join_next().await.unwrap().unwrap();
            actor.sent_message(&sent_id, result).await;
            assert_eq!(
                actor.state.outbound_messages[0].delivery,
                MessageDelivery::Uncertain
            );
            actor.review_message(id, "desktop", true).await;
            assert_eq!(
                session.sent.lock().unwrap().len(),
                1,
                "uncertain sends must not retry"
            );
            let target = if channel == ChannelKind::Telegram {
                "777"
            } else {
                "15550000000@s.whatsapp.net"
            };
            assert_eq!(session.sent.lock().unwrap()[0].0, target);
            // A new login must not reuse approval prepared for the old account.
            let fresh = actor
                .messaging_request("desktop", 3, prepare(channel))
                .await
                .unwrap();
            let fresh = fresh["id"].as_str().unwrap();
            actor.link(channel).session = Some(Arc::new(Session::default()));
            actor.review_message(fresh, "desktop", true).await;
            assert_eq!(
                actor.state.outbound_messages[1].delivery,
                MessageDelivery::Expired
            );
            assert!(actor.messaging.sends.is_empty());
        }
    }

    #[tokio::test]
    async fn a_second_press_prepares_a_new_review_after_the_first_is_finished() {
        use sovra_core::connections::ConnectionCommand;
        #[derive(Clone, Copy)]
        enum Finish {
            Cancel,
            Accept,
            Expire,
        }
        for finish in [Finish::Cancel, Finish::Accept, Finish::Expire] {
            let session = Arc::new(Session::default());
            let mut actor = actor(session.clone());
            let prepare = ConnectionCommand::PrepareMessage {
                session_id: "desktop".into(),
                channel: ChannelKind::WhatsApp,
                recipient: "me".into(),
                text: "The school gate opens at 3.".into(),
            };
            actor.command(prepare.clone()).await;
            assert_eq!(actor.state.outbound_messages.len(), 1);
            let first = actor.state.outbound_messages[0].id.clone();
            assert_eq!(
                actor.state.outbound_messages[0].delivery,
                MessageDelivery::Review
            );
            match finish {
                Finish::Cancel => actor.review_message(&first, "desktop", false).await,
                Finish::Accept => {
                    actor.review_message(&first, "desktop", true).await;
                    let (sent_id, result) =
                        actor.messaging.sends.join_next().await.unwrap().unwrap();
                    actor.sent_message(&sent_id, result).await;
                }
                Finish::Expire => {
                    actor.link(ChannelKind::WhatsApp).session = Some(Arc::new(Session::default()));
                    actor.review_message(&first, "desktop", true).await;
                }
            }
            assert_ne!(
                actor.state.outbound_messages[0].delivery,
                MessageDelivery::Review
            );
            let sent_before = session.sent.lock().unwrap().len();
            actor.command(prepare.clone()).await;
            assert_eq!(actor.state.outbound_messages.len(), 2);
            let second = actor.state.outbound_messages[1].id.clone();
            assert_ne!(second, first);
            assert_eq!(
                actor.state.outbound_messages[1].delivery,
                MessageDelivery::Review
            );
            assert_eq!(
                actor.state.outbound_messages[1].text,
                "The school gate opens at 3."
            );
            actor.command(prepare).await;
            assert_eq!(actor.state.outbound_messages.len(), 2);
            assert_eq!(actor.state.outbound_messages[1].id, second);
            assert_eq!(session.sent.lock().unwrap().len(), sent_before);
        }
    }

    #[tokio::test]
    async fn messaging_recent_reads_are_channel_scoped_and_disconnection_revokes_access() {
        let mut actor = actor(Arc::new(Session::default()));
        for channel in [ChannelKind::WhatsApp, ChannelKind::Telegram] {
            actor.state.recent_messages.push(BridgedMessage {
                id: channel.label().into(),
                channel,
                chat_jid: "777".into(),
                sender_name: "Sam".into(),
                sender_jid: "777".into(),
                text: format!("{} fixture", channel.label()),
                reply_text: None,
                received_at: Timestamp(5),
            });
        }
        let read = actor
            .messaging_request(
                "desktop",
                1,
                MessagingRequest::ReadChat {
                    channel: ChannelKind::Telegram,
                    chat: "777".into(),
                },
            )
            .await
            .unwrap();
        assert_eq!(read["messages"].as_array().unwrap().len(), 1);
        assert_eq!(read["messages"][0]["text"], "Telegram fixture");
        assert_eq!(read["complete_history"], false);
        actor.state.telegram = TelegramStatus::Disconnected;
        assert!(
            actor
                .messaging_request("desktop", 1, prepare(ChannelKind::Telegram))
                .await
                .is_err()
        );
        assert!(
            actor
                .messaging_request(
                    "desktop",
                    1,
                    MessagingRequest::RecentChats {
                        channel: ChannelKind::Telegram
                    }
                )
                .await
                .is_err()
        );
    }

    fn to_group(text: &str) -> MessagingRequest {
        MessagingRequest::Prepare {
            channel: ChannelKind::WhatsApp,
            recipient: "school gate".into(),
            text: text.into(),
        }
    }

    #[tokio::test]
    async fn dad_beside_a_longer_dad_card_resolves_with_his_number_and_ambiguity_keeps_recipients()
    {
        let session = Arc::new(Session::default());
        let mut actor = actor(session);
        let people = &mut actor.state.people;
        people.observe_handle(
            sovra_core::Reach::WhatsApp,
            "+447700900111",
            "Dad Barney New 2025",
        );
        people.observe_handle(sovra_core::Reach::WhatsApp, "+447700900222", "Dad");
        let find = |query: &str| MessagingRequest::FindPeople {
            query: query.into(),
        };

        let found = actor
            .messaging_request("desktop", 1, find("my dad"))
            .await
            .unwrap();
        assert_eq!(found["ambiguous"], false);
        assert_eq!(found["matches"][0]["name"], "Dad");
        assert_eq!(found["matches"][0]["phones"], json!(["+447700900222"]));
        let recipient = found["matches"][0]["recipient"].as_str().unwrap();
        assert!(
            sovra_core::communications::concrete_scheduled_recipient(
                ChannelKind::WhatsApp,
                recipient
            )
            .is_ok()
        );

        actor.state.people.observe_handle(
            sovra_core::Reach::WhatsApp,
            "+447700900333",
            "Dad Smith",
        );
        let found = actor
            .messaging_request("desktop", 1, find("dad barney"))
            .await
            .unwrap();
        assert_eq!(found["matches"][0]["phones"], json!(["+447700900111"]));
        let many = actor
            .messaging_request("desktop", 1, find("da"))
            .await
            .unwrap();
        assert_eq!(many["ambiguous"], true);
        let matches = many["matches"].as_array().unwrap();
        assert!(matches.len() >= 2);
        assert!(matches.iter().all(|m| {
            m["recipient"]
                .as_str()
                .is_some_and(|r| r.starts_with("person:"))
                && m["phones"].as_array().is_some_and(|p| !p.is_empty())
        }));
    }

    #[tokio::test]
    async fn a_group_found_by_part_of_its_name_gets_a_review_then_trust_sends_without_one() {
        let session = Arc::new(Session::default());
        let mut actor = actor(session.clone());
        actor
            .state
            .upsert_groups(&[sovra_core::connections::SyncedGroup {
                id: "120363111@g.us".into(),
                subject: "School Gate".into(),
            }]);
        let found = actor
            .messaging_request(
                "desktop",
                1,
                MessagingRequest::FindPeople {
                    query: "school".into(),
                },
            )
            .await
            .unwrap();
        assert_eq!(found["whatsapp_groups"][0]["id"], "120363111@g.us");

        let first = actor
            .messaging_request("desktop", 1, to_group("First"))
            .await
            .unwrap();
        assert_eq!(first["status"], json!("Review"));
        assert!(first.get("sent_without_review").is_none());
        let id = first["id"].as_str().unwrap().to_owned();
        actor
            .trust_recipient(ChannelKind::WhatsApp, "120363111@g.us", true)
            .await;
        assert!(
            actor.state.trusted_recipients.is_empty(),
            "a waiting review is not a send, so it cannot be trusted yet"
        );
        actor.review_message(&id, "desktop", true).await;
        let (sent_id, result) = actor.messaging.sends.join_next().await.unwrap().unwrap();
        actor.sent_message(&sent_id, result).await;
        actor
            .trust_recipient(ChannelKind::WhatsApp, "120363111@g.us", true)
            .await;
        assert!(
            actor
                .state
                .is_trusted(ChannelKind::WhatsApp, "120363111@g.us")
        );

        for (index, text) in ["Two", "Three", "Four"].into_iter().enumerate() {
            let result = actor
                .messaging_request("desktop", 2, to_group(text))
                .await
                .unwrap();
            assert_eq!(result["status"], json!("Sending"), "{text}");
            assert!(result.get("sent_without_review").is_some());
            let (sent_id, result) = actor.messaging.sends.join_next().await.unwrap().unwrap();
            actor.sent_message(&sent_id, result).await;
            assert_eq!(session.sent.lock().unwrap().len(), index + 2);
        }
        let capped = actor
            .messaging_request("desktop", 2, to_group("Five"))
            .await
            .unwrap();
        assert_eq!(
            capped["status"],
            json!("Review"),
            "a burst in one turn falls back to a review"
        );
        assert_eq!(actor.messaging.sends.len(), 0);

        actor
            .trust_recipient(ChannelKind::WhatsApp, "120363111@g.us", false)
            .await;
        let asked = actor
            .messaging_request("desktop", 3, to_group("Six"))
            .await
            .unwrap();
        assert_eq!(asked["status"], json!("Review"));
        assert_eq!(session.sent.lock().unwrap().len(), 4);
    }
}
