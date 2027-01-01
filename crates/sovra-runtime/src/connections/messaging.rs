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
    /// A send whose task ended without an answer. It may have gone out, and
    /// its id is lost with the task, so it is never repeated.
    pub(super) fn lost(error: ChannelError) -> Self {
        Self {
            error,
            class: FailureClass::Unconfirmed,
            wire_id: None,
        }
    }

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
    /// Which message each send task carries, so a task that dies without
    /// returning still ends its message.
    pub sending: BTreeMap<tokio::task::Id, String>,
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
    pub(crate) async fn phone_reviews(&self, chat: String) -> Vec<Value> {
        let (reply, answer) = oneshot::channel();
        if self
            .inbox
            .try_send(Input::PhoneReviews { chat, reply })
            .is_err()
        {
            return Vec::new();
        }
        tokio::time::timeout(Duration::from_secs(2), answer)
            .await
            .ok()
            .and_then(Result::ok)
            .unwrap_or_default()
    }

    pub(crate) async fn phone_decision(&self, chat: String, id: String, choice: String) -> bool {
        let (reply, answer) = oneshot::channel();
        if self
            .inbox
            .try_send(Input::PhoneDecision {
                chat,
                id,
                choice,
                reply,
            })
            .is_err()
        {
            return false;
        }
        answer.await.unwrap_or(false)
    }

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

fn people_lookup(book: &sovra_core::people::PeopleBook, query: &str) -> Value {
    match book.lookup(query) {
        sovra_core::people::Lookup::Ask { count } => json!({
            "count": count,
            "ask": format!("{count} people are saved. Say a name, or part of a name, and I will look through all of them.")
        }),
        sovra_core::people::Lookup::None { searched } => json!({
            "searched": searched,
            "matches": [],
            "ambiguous": false,
            "note": format!("I looked through all {searched} saved people. Nobody matches that.")
        }),
        sovra_core::people::Lookup::One {
            id,
            name,
            channels,
            phones,
            emails,
        } => json!({
            "searched": book.people.len(),
            "matches": [{"id": format!("person:{id}"), "name": name, "channels": channels, "phones": phones, "emails": emails}],
            "ambiguous": false,
            "note": format!("Looked through all {} saved people. One matches. Use id person:{id}.", book.people.len())
        }),
        sovra_core::people::Lookup::Many {
            searched,
            total,
            people,
        } => {
            let shown = people.len();
            let note = if shown < total {
                format!(
                    "Looked through all {searched} saved people. Showing {shown} of {total} matches. Say more of the name. Do not pick the first."
                )
            } else {
                format!(
                    "Looked through all {searched} saved people. {total} match. Ask which one. Do not pick the first."
                )
            };
            json!({
                "searched": searched,
                "ambiguous": true,
                "total": total,
                "matches": people.iter().map(|person| json!({
                    "id": format!("person:{}", person.id),
                    "name": person.name,
                    "channels": person.channels,
                    "phones": person.phones,
                    "emails": person.emails,
                })).collect::<Vec<_>>(),
                "note": note,
            })
        }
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
                "guidance":"Connect or reconnect in Settings. Review drafts in this chat on the computer or a paired phone. Recent messages are a limited local snapshot, not the whole phone history.",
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
            "{} is not connected and online. Open Connections to connect it.",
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
        self.prepare_resolved(
            session_id,
            turn,
            channel,
            (recipient, recipient_label),
            text,
            (session, own),
        )
        .await
    }

    async fn prepare_resolved(
        &mut self,
        session_id: &str,
        turn: u64,
        channel: ChannelKind,
        (recipient, recipient_label): (String, String),
        text: String,
        (session, own): (Arc<dyn ChannelSession>, String),
    ) -> Result<Value, ChannelError> {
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

    pub(super) fn phone_reviews(&self, chat: &str) -> Vec<Value> {
        use sovra_core::terminal::{CHOICE_ALLOW_ONCE, CHOICE_DENY};
        let now = crate::now();
        let mut cards = Vec::new();
        let mut expired = 0;
        for m in self
            .state
            .outbound_messages
            .iter()
            .rev()
            .filter(|m| m.session_id == chat)
        {
            let (id, choices) = match m.delivery {
                MessageDelivery::Review if m.may_review(chat, now) => (
                    format!("send:{}", m.id),
                    json!([{"id":CHOICE_ALLOW_ONCE,"label":"Send"},{"id":CHOICE_DENY,"label":"Cancel"}]),
                ),
                MessageDelivery::Expired | MessageDelivery::Review if expired < 8 => {
                    expired += 1;
                    (
                        format!("renew:{}", m.id),
                        json!([{"id":CHOICE_ALLOW_ONCE,"label":"Review again"}]),
                    )
                }
                _ => continue,
            };
            cards.push(json!({
                "id":id,
                "command":format!("{} message\nFrom: {}\nTo: {} ({})",m.channel.label(),m.sender,m.recipient_label,m.recipient_display()),
                "reason":m.text, "choices":choices,
            }));
        }
        cards.reverse();
        cards
    }

    pub(super) async fn phone_decision(&mut self, chat: &str, id: &str, choice: &str) -> bool {
        use sovra_core::terminal::{CHOICE_ALLOW_ONCE, CHOICE_DENY};
        match (id.split_once(':'), choice) {
            (Some(("renew", id)), CHOICE_ALLOW_ONCE) => self.renew_review(id, chat).await,
            (Some(("send", id)), CHOICE_ALLOW_ONCE | CHOICE_DENY) => {
                self.review_message(id, chat, choice == CHOICE_ALLOW_ONCE)
                    .await
            }
            _ => false,
        }
    }

    pub(super) fn next_review_expiry(&self) -> Option<Duration> {
        self.state
            .outbound_messages
            .iter()
            .filter(|m| m.delivery == MessageDelivery::Review)
            .map(|m| m.expires_at.0)
            .min()
            .map(|end| {
                Duration::from_millis(
                    u64::try_from(end.saturating_sub(crate::now().0)).unwrap_or_default(),
                )
            })
    }

    pub(super) async fn renew_review(&mut self, id: &str, chat: &str) -> bool {
        self.expire_reviews(crate::now()).await;
        let Some(mut draft) = self
            .state
            .outbound_messages
            .iter()
            .find(|m| m.id == id && m.session_id == chat && m.delivery == MessageDelivery::Expired)
            .cloned()
        else {
            return false;
        };
        let (session, own) = match self.connected(draft.channel) {
            Ok(pair) => pair,
            Err(error) => {
                self.emit(ConnectionEvent::Notice(error.to_string())).await;
                return false;
            }
        };
        // Keep the exact address, even if the contact has since been renamed.
        // A new id makes every old Send command permanently invalid.
        if let Err(error) = self
            .prepare_resolved(
                chat,
                0,
                draft.channel,
                (draft.recipient.clone(), draft.recipient_label.clone()),
                draft.text.clone(),
                (session, own),
            )
            .await
        {
            self.emit(ConnectionEvent::Notice(error.to_string())).await;
            return false;
        }
        if self.state.outbound_messages.iter().any(|m| m.id == id) {
            draft.delivery = MessageDelivery::Cancelled;
            self.publish_message(draft).await;
        }
        true
    }

    pub(super) async fn review_message(&mut self, id: &str, session_id: &str, send: bool) -> bool {
        let now = crate::now();
        self.expire_reviews(now).await;
        let Some(mut message) = self
            .state
            .outbound_messages
            .iter()
            .find(|m| m.id == id && m.may_review(session_id, now))
            .cloned()
        else {
            return false;
        };
        if !send {
            message.delivery = MessageDelivery::Cancelled;
            self.publish_message(message).await;
            return true;
        }
        let Ok((session, _)) = self.connected(message.channel) else {
            message.delivery = MessageDelivery::Expired;
            self.publish_message(message).await;
            return false;
        };
        if !self
            .messaging
            .bindings
            .get(id)
            .is_some_and(|(_, bound)| Arc::ptr_eq(&session, bound))
        {
            message.delivery = MessageDelivery::Expired;
            self.publish_message(message).await;
            return false;
        }
        // Consume the review before starting IO. Duplicate clicks and stale commands
        // cannot enter the transport a second time, including after a timeout.
        message.delivery = MessageDelivery::Sending;
        if !self.publish_message(message.clone()).await {
            message.delivery = MessageDelivery::NotSent;
            self.publish_message(message).await;
            return false;
        }
        self.spawn_send(message.id, message.recipient, message.text, session, None);
        true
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
        let carried = id.clone();
        let task = self.messaging.sends.spawn(async move {
            let result = deliver(session, &recipient, &text, wire_id, answer).await;
            (id, result)
        });
        self.messaging.sending.insert(task.id(), carried);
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
        // A binding is only needed while its message waits for a review or is
        // being sent. Each one holds its session open, so none outlives that.
        let waiting: std::collections::BTreeSet<&str> = self
            .state
            .outbound_messages
            .iter()
            .filter(|m| {
                matches!(
                    m.delivery,
                    MessageDelivery::Review | MessageDelivery::Sending
                )
            })
            .map(|m| m.id.as_str())
            .collect();
        self.messaging
            .bindings
            .retain(|id, _| waiting.contains(id.as_str()));
        let persisted = match &self.store {
            Some(store) => store.save_connections(&self.state).await.is_ok(),
            None => true,
        };
        self.emit(event).await;
        persisted
    }

    pub(super) async fn expire_reviews(&mut self, now: sovra_core::Timestamp) {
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
    let handed = match &wire_id {
        Some(wire_id) => tokio::time::timeout(
            HANDOVER_TIMEOUT,
            session.send_text_as(recipient, text, wire_id),
        )
        .await
        .map_or(Err(None), |result| result.map_err(Some)),
        // A service that paces long messages asks to slow down; wait it out.
        None => super::send_patiently(session.as_ref(), recipient, text, HANDOVER_TIMEOUT).await,
    };
    let unconfirmed = |wire_id: Option<String>| SendFailure {
        error: unavailable("Sending could not be confirmed."),
        class: FailureClass::Unconfirmed,
        wire_id,
    };
    let message_id = match handed {
        Err(None) => return Err(unconfirmed(wire_id)),
        // An adapter error usually means nothing left this computer, but a
        // request can fail after the service already has it. Under an id of
        // its own a repeat cannot arrive twice, so it is worth another try.
        // Without one, a repeat could be a second copy.
        Err(Some(error)) => {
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
        Ok(message_id) => message_id,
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

    #[derive(Default)]
    struct Session {
        sent: Mutex<Vec<(String, String)>>,
        fail: bool,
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
    /// The actor and everything it tells the screen.
    fn actor_with_events(
        session: Arc<Session>,
    ) -> (Actor, async_channel::Receiver<sovra_core::Event>) {
        let (actor, _, told) = actor_observed(session);
        (actor, told)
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
            unread: false,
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
            telegram_guard: super::super::new_telegram_guard(),
            replies: BTreeMap::new(),
            queued: BTreeMap::new(),
            reply_sends: JoinSet::new(),
            people_burst: None,
            replies_leaving: Vec::new(),
            retries: BTreeMap::new(),
            messaging: MessagingState::default(),
            inbox: inbox.downgrade(),
            probes: Vec::new(),
            refresh_generation: 0,
            refresh_tasks: Vec::new(),
            contact_generation: 0,
            contact_task: None,
            people_asked: false,
            known_groups: Arc::new(tokio::sync::RwLock::new(Vec::new())),
            known_people: Arc::new(tokio::sync::RwLock::new(
                sovra_core::people::PeopleBook::default(),
            )),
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

    fn telegram_message(id: &str, text: &str) -> sovra_core::connections::IncomingMessage {
        sovra_core::connections::IncomingMessage {
            id: id.into(),
            chat_jid: "777".into(),
            sender_jid: "777".into(),
            sender_name: "Sam".into(),
            text: text.into(),
            from_me: false,
            chat: sovra_core::connections::ChatKind::Direct,
            backlog: false,
        }
    }

    #[tokio::test]
    async fn a_second_message_in_a_chat_waits_and_gets_an_answer_of_its_own() {
        let session = Arc::new(Session::default());
        let mut actor = actor(session.clone());
        let chat = ChannelKind::Telegram.session_id("777");
        let chunk = |text: &str| sovra_core::Event::AgentChunk {
            session_id: chat.clone(),
            text: text.into(),
        };
        let done = || sovra_core::Event::AgentCompleted {
            session_id: chat.clone(),
        };
        actor
            .record_and_answer(
                ChannelKind::Telegram,
                telegram_message("a", "Hi"),
                "Sam".into(),
                true,
            )
            .await;
        actor.agent_event(chunk("aaa")).await;
        // The second message arrives while the first is still being answered.
        actor
            .record_and_answer(
                ChannelKind::Telegram,
                telegram_message("b", "What's on my calendar?"),
                "Sam".into(),
                true,
            )
            .await;
        actor.agent_event(chunk("aaa")).await;
        actor.agent_event(done()).await;
        let first = actor.reply_sends.join_next().await.unwrap().unwrap();
        assert_eq!(first.message_id.as_deref(), Some("a"));
        actor.reply_sent(first).await;
        // Only now is the second one answered, from a clean start.
        actor.agent_event(chunk("bbb")).await;
        actor.agent_event(done()).await;
        let second = actor.reply_sends.join_next().await.unwrap().unwrap();
        assert_eq!(second.message_id.as_deref(), Some("b"));
        actor.reply_sent(second).await;
        assert_eq!(
            *session.sent.lock().unwrap(),
            [
                ("777".to_owned(), "aaaaaa".to_owned()),
                ("777".to_owned(), "bbb".to_owned())
            ],
            "each message gets its whole answer and nothing of the other's"
        );
        assert!(actor.replies.is_empty() && actor.queued.is_empty());
    }

    #[tokio::test]
    async fn a_burst_of_contacts_is_told_and_saved_once() {
        let (mut actor, told) = actor_with_events(Arc::new(Session::default()));
        for n in 0..500 {
            actor.fold_contacts(&[sovra_core::people::SyncedContact {
                name: format!("Person {n}"),
                phone: format!("+4479460{n:05}"),
                removed: false,
            }]);
        }
        actor.end_people_burst().await;
        // The same contacts again (a reconnect replays them) change nothing.
        for n in 0..500 {
            actor.fold_contacts(&[sovra_core::people::SyncedContact {
                name: format!("Person {n}"),
                phone: format!("+4479460{n:05}"),
                removed: false,
            }]);
        }
        actor.end_people_burst().await;
        let mut updates = 0;
        while let Ok(event) = told.try_recv() {
            if matches!(
                event,
                sovra_core::Event::Connections(ConnectionEvent::PeopleChanged(_))
            ) {
                updates += 1;
            }
        }
        assert_eq!(
            updates, 1,
            "one update for the whole burst, none for a replay"
        );
        assert_eq!(actor.state.people.people.len(), 500);
    }

    /// What the People page heard: the newest list, and what went wrong.
    fn people_heard(
        told: &async_channel::Receiver<sovra_core::Event>,
    ) -> (
        Option<sovra_core::people::PeopleBook>,
        Vec<(sovra_core::people::PeopleTopic, String)>,
    ) {
        let (mut book, mut problems) = (None, Vec::new());
        while let Ok(event) = told.try_recv() {
            match event {
                sovra_core::Event::Connections(ConnectionEvent::PeopleChanged(now)) => {
                    book = Some(now);
                }
                sovra_core::Event::Connections(ConnectionEvent::PeopleProblem {
                    about,
                    message,
                }) => problems.push((about, message)),
                _ => {}
            }
        }
        (book, problems)
    }

    #[tokio::test]
    async fn people_are_joined_separated_and_told_apart_and_the_page_hears_it() {
        use sovra_core::connections::ConnectionCommand;
        use sovra_core::people::{PeopleTopic, Reach};
        let (mut actor, told) = actor_with_events(Arc::new(Session::default()));
        for (number, name) in [
            ("+447700900111", "Mia Ito"),
            ("+447700900222", "Mia Ito new"),
        ] {
            actor
                .state
                .people
                .observe_handle(Reach::WhatsApp, number, name);
        }
        let join = ConnectionCommand::LinkPeople {
            keep: "person-1".into(),
            merge: "person-2".into(),
        };
        actor.command(join.clone()).await;
        let (book, problems) = people_heard(&told);
        assert_eq!(book.expect("the page hears of it").people.len(), 1);
        assert_eq!(problems, [] as [(PeopleTopic, String); 0]);
        assert_eq!(
            actor.known_people.read().await.people.len(),
            1,
            "a timed message sees the same people"
        );
        // A second press changes nothing, and says so where it was pressed.
        actor.command(join).await;
        let (book, problems) = people_heard(&told);
        assert!(book.is_none());
        assert_eq!(
            problems[0].0,
            PeopleTopic::Card {
                person_id: "person-1".into()
            }
        );

        let separate = ConnectionCommand::SeparatePeople {
            card: "person-2".into(),
        };
        actor.command(separate.clone()).await;
        assert_eq!(people_heard(&told).0.expect("separated").people.len(), 2);
        actor.command(separate).await;
        assert_eq!(people_heard(&told).1.len(), 1);

        let apart = |different| ConnectionCommand::TellPeopleApart {
            a: "person-2".into(),
            b: "person-1".into(),
            different,
        };
        actor.command(apart(true)).await;
        let book = people_heard(&told).0.expect("kept");
        assert_eq!(book.possible_duplicates("person-1", 5).len(), 0);
        actor.command(apart(true)).await;
        let (book, problems) = people_heard(&told);
        assert!(
            book.is_none() && problems.is_empty(),
            "said twice is no problem"
        );
        actor.command(apart(false)).await;
        let book = people_heard(&told).0.expect("kept");
        assert_eq!(book.possible_duplicates("person-1", 5).len(), 1);
    }

    #[tokio::test]
    async fn what_did_not_work_is_told_to_the_page_it_was_asked_on() {
        use sovra_core::connections::ConnectionCommand;
        use sovra_core::people::{PeopleTopic, Reach};
        let (mut actor, told) = actor_with_events(Arc::new(Session::default()));
        actor
            .state
            .people
            .observe_handle(Reach::WhatsApp, "+447700900111", "Mia Ito");
        actor
            .command(ConnectionCommand::AttachHandle {
                person_id: "person-1".into(),
                reach: Reach::Email,
                value: "mia at home".into(),
            })
            .await;
        let (book, problems) = people_heard(&told);
        assert!(book.is_none());
        assert_eq!(
            problems,
            [(
                PeopleTopic::Reach {
                    person_id: "person-1".into(),
                    reach: Reach::Email
                },
                "Enter an email address like sam@example.com.".to_owned()
            )]
        );
        assert!(
            actor.state.notice.is_none(),
            "Connections says nothing of it"
        );
        actor
            .command(ConnectionCommand::PrepareMessage {
                session_id: "desktop".into(),
                channel: ChannelKind::WhatsApp,
                recipient: "person:person-1".into(),
                text: "  ".into(),
            })
            .await;
        let (_, problems) = people_heard(&told);
        assert_eq!(
            problems[0].0,
            PeopleTopic::Message {
                recipient: "person:person-1".into()
            }
        );
        assert!(problems[0].1.contains("Write a message"));

        // Asked again for its people while it is not connected: that did not
        // work, and who is already here stays.
        actor.state.whatsapp = WhatsAppStatus::Disconnected;
        actor.command(ConnectionCommand::AskForPeople).await;
        let book = people_heard(&told).0.expect("the page hears of it");
        assert!(book.pull_failed());
        assert_eq!(book.people.len(), 1);
    }

    /// An account that is asked for its people and never answers.
    struct NoAnswer;
    #[async_trait::async_trait]
    impl sovra_core::connections::MessagingChannel for NoAnswer {
        async fn start(
            &self,
            _: sovra_core::connections::ChannelStartOptions,
            _: sovra_core::connections::ChannelSink,
        ) -> Result<Arc<dyn ChannelSession>, ChannelError> {
            Err(unavailable("not in this test"))
        }
        fn has_saved_link(&self) -> bool {
            true
        }
        fn forget(&self) -> Result<(), ChannelError> {
            Ok(())
        }
        async fn pull_contacts(
            &self,
        ) -> Result<sovra_core::connections::AddressBookSnapshot, ChannelError> {
            std::future::pending().await
        }
    }

    /// How often the page was given the list, and the newest one.
    fn lists_heard(
        told: &async_channel::Receiver<sovra_core::Event>,
    ) -> Vec<sovra_core::people::PeopleBook> {
        std::iter::from_fn(|| told.try_recv().ok())
            .filter_map(|event| match event {
                sovra_core::Event::Connections(ConnectionEvent::PeopleChanged(book)) => Some(book),
                _ => None,
            })
            .collect()
    }

    /// Regression: the page said "Asking `WhatsApp` for your people…" for good,
    /// without a button, when the request was cut off on its way.
    #[tokio::test]
    async fn a_request_for_people_that_is_cut_off_is_told_to_whoever_asked() {
        use sovra_core::connections::{ChannelEvent, ConnectionCommand};

        enum CutOff {
            Told(ChannelEvent),
            Pressed(ConnectionCommand),
        }
        let ways = || {
            [
                CutOff::Told(ChannelEvent::Offline {
                    reason: "no network".into(),
                }),
                CutOff::Told(ChannelEvent::LoggedOut {
                    reason: "unlinked on the phone".into(),
                }),
                CutOff::Told(ChannelEvent::Failed {
                    message: "stopped".into(),
                    retry_after: None,
                }),
                CutOff::Pressed(ConnectionCommand::DisconnectWhatsApp),
                CutOff::Pressed(ConnectionCommand::Reconnect {
                    channel: ChannelKind::WhatsApp,
                }),
            ]
        };
        for asked in [true, false] {
            for (at, way) in ways().into_iter().enumerate() {
                let (mut actor, told) = actor_with_events(Arc::new(Session::default()));
                actor.whatsapp.channel = Some(Arc::new(NoAnswer));
                if asked {
                    actor.command(ConnectionCommand::AskForPeople).await;
                } else {
                    // What Sovra does by itself when the account connects.
                    actor.begin_contact_pull().await;
                }
                assert!(lists_heard(&told).is_empty(), "it is on its way");
                match way {
                    CutOff::Told(event) => actor.whatsapp_event(event).await,
                    CutOff::Pressed(command) => actor.command(command).await,
                }
                let lists = lists_heard(&told);
                assert_eq!(lists.len(), usize::from(asked), "way {at}, asked: {asked}");
                assert!(
                    lists
                        .iter()
                        .all(sovra_core::people::PeopleBook::pull_failed),
                    "way {at}: the page offers to try again"
                );
            }
        }

        // Pressed while there is nothing that could be asked.
        let (mut actor, told) = actor_with_events(Arc::new(Session::default()));
        actor.command(ConnectionCommand::AskForPeople).await;
        let lists = lists_heard(&told);
        assert!(lists.len() == 1 && lists[0].pull_failed());

        // The account coming back asks again, and that answer is the one told.
        let (mut actor, told) = actor_with_events(Arc::new(Session::default()));
        actor.whatsapp.channel = Some(Arc::new(NoAnswer));
        actor.command(ConnectionCommand::AskForPeople).await;
        actor.begin_contact_pull().await;
        assert_eq!(lists_heard(&told), []);
        actor
            .contacts_pulled(Ok(sovra_core::connections::AddressBookSnapshot::default()))
            .await;
        assert_eq!(lists_heard(&told).len(), 1);
    }

    /// Regression: an answer without one usable number was told to nobody.
    #[tokio::test]
    async fn an_answer_that_brings_nobody_is_told_once_and_only_when_asked_for() {
        use sovra_core::connections::{AddressBookSnapshot, ConnectionCommand};

        let contact = |phone: &str| sovra_core::people::SyncedContact {
            name: "Sam Rivera".into(),
            phone: phone.into(),
            removed: false,
        };
        let useless = || AddressBookSnapshot {
            contacts: vec![contact("nobody"), contact("")],
            groups: vec![],
        };
        let (mut actor, told) = actor_with_events(Arc::new(Session::default()));
        actor.whatsapp.channel = Some(Arc::new(NoAnswer));
        actor.contacts_pulled(Ok(useless())).await;
        actor.end_people_burst().await;
        assert!(lists_heard(&told).is_empty(), "nobody asked");

        actor.command(ConnectionCommand::AskForPeople).await;
        actor.contacts_pulled(Ok(useless())).await;
        actor.end_people_burst().await;
        let lists = lists_heard(&told);
        assert_eq!(lists.len(), 1);
        assert!(lists[0].people.is_empty() && !lists[0].pull_failed());
        assert_eq!(
            lists[0].note.as_deref(),
            Some(sovra_core::EMPTY_PEOPLE_NOTE),
            "it brought nobody, and the page says so"
        );

        // Everybody it brings is in the one list that is told.
        actor.command(ConnectionCommand::AskForPeople).await;
        actor
            .contacts_pulled(Ok(AddressBookSnapshot {
                contacts: vec![contact("+447700900111"), contact("+447700900112")],
                groups: vec![],
            }))
            .await;
        actor.end_people_burst().await;
        let lists = lists_heard(&told);
        assert_eq!(lists.len(), 1);
        assert_eq!(lists[0].people.len(), 2);

        // The same people again are nothing new, but whoever asked is told.
        actor.command(ConnectionCommand::AskForPeople).await;
        actor
            .contacts_pulled(Ok(AddressBookSnapshot {
                contacts: vec![contact("+447700900111")],
                groups: vec![],
            }))
            .await;
        actor.end_people_burst().await;
        assert_eq!(lists_heard(&told).len(), 1);
    }

    #[tokio::test]
    async fn a_binding_goes_when_its_message_is_no_longer_waiting() {
        let session = Arc::new(Session::default());
        let mut actor = actor(session);
        for n in 0..30 {
            actor
                .send_scheduled(
                    &format!("sched-{n}-at-0"),
                    ChannelKind::WhatsApp,
                    "+44 7347 529758",
                    format!("message {n}"),
                    None,
                )
                .await;
            let (id, result) = actor.messaging.sends.join_next().await.unwrap().unwrap();
            actor.sent_message(&id, result).await;
        }
        assert!(
            actor.messaging.bindings.is_empty(),
            "{} bindings still hold their session",
            actor.messaging.bindings.len()
        );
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
    async fn phone_cards_bind_the_chat_action_and_exact_draft() {
        use sovra_core::terminal::{CHOICE_ALLOW_ONCE, CHOICE_ALWAYS_ALLOW, CHOICE_DENY};
        let mut actor = actor(Arc::new(Session::default()));
        actor
            .messaging_request("chat", 1, prepare(ChannelKind::WhatsApp))
            .await
            .unwrap();
        assert_eq!(actor.phone_reviews("wrong"), Vec::<Value>::new());
        let card = &actor.phone_reviews("chat")[0];
        assert_eq!(card["reason"], "Fixture message");
        assert_eq!(card["choices"][0]["label"], "Send");
        let id = card["id"].as_str().unwrap();
        assert!(!actor.phone_decision("wrong", id, CHOICE_ALLOW_ONCE).await);
        assert!(!actor.phone_decision("chat", id, CHOICE_ALWAYS_ALLOW).await);
        actor.state.outbound_messages[0].expires_at = Timestamp(0);
        assert!(!actor.phone_decision("chat", id, CHOICE_ALLOW_ONCE).await);
        let expired = &actor.phone_reviews("chat")[0];
        assert_eq!(expired["choices"][0]["label"], "Review again");
        let renew = expired["id"].as_str().unwrap();
        assert!(actor.phone_decision("chat", renew, CHOICE_ALLOW_ONCE).await);
        assert!(!actor.phone_decision("chat", renew, CHOICE_ALLOW_ONCE).await);
        let next = &actor.phone_reviews("chat")[0];
        assert!(
            actor
                .phone_decision("chat", next["id"].as_str().unwrap(), CHOICE_DENY)
                .await
        );
        assert_eq!(actor.phone_reviews("chat"), Vec::<Value>::new());
        assert!(actor.messaging.sends.is_empty());
    }

    #[tokio::test]
    async fn expired_review_requires_a_new_explicit_single_use_decision() {
        let session = Arc::new(Session::default());
        let mut actor = actor(session.clone());
        let channel = ChannelKind::WhatsApp;
        actor
            .messaging_request("desktop", 1, prepare(channel))
            .await
            .unwrap();
        let old = actor.state.outbound_messages[0].id.clone();
        actor.state.outbound_messages[0].expires_at = Timestamp(0);
        assert!(!actor.review_message(&old, "desktop", true).await);
        assert!(!actor.renew_review(&old, "other").await);
        assert!(actor.renew_review(&old, "desktop").await);
        assert!(!actor.renew_review(&old, "desktop").await);
        let fresh = actor.state.outbound_messages.last().unwrap().clone();
        assert_ne!(fresh.id, old);
        assert_eq!(fresh.text, "Fixture message");
        assert_eq!(fresh.delivery, MessageDelivery::Review);
        assert!(!actor.review_message(&old, "desktop", true).await);
        assert!(actor.messaging.sends.is_empty());
        assert!(actor.review_message(&fresh.id, "desktop", true).await);
        assert!(!actor.review_message(&fresh.id, "desktop", true).await);
        let (_, sent) = actor.messaging.sends.join_next().await.unwrap().unwrap();
        sent.unwrap();
        assert_eq!(session.sent.lock().unwrap().len(), 1);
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
                Finish::Cancel => {
                    actor.review_message(&first, "desktop", false).await;
                }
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
    async fn dad_beside_a_longer_dad_card_resolves_with_his_number() {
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
        for asked in ["Dad", "my dad"] {
            let found = actor
                .messaging_request("desktop", 1, find(asked))
                .await
                .unwrap();
            assert_eq!(found["ambiguous"], false, "{asked}");
            assert_eq!(found["matches"][0]["name"], "Dad");
            assert_eq!(found["matches"][0]["phones"], json!(["+447700900222"]));
            let recipient = found["matches"][0]["id"].as_str().unwrap();
            assert!(recipient.starts_with("person:"));
        }
        let many = actor
            .messaging_request("desktop", 1, find("da"))
            .await
            .unwrap();
        assert_eq!(many["ambiguous"], true);
        let matches = many["matches"].as_array().unwrap();
        assert_eq!(matches.len(), 2);
        assert!(matches.iter().all(|m| {
            m["id"].as_str().is_some_and(|r| r.starts_with("person:"))
                && m["phones"].as_array().is_some_and(|p| p.len() == 1)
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

    /// Asks for a pause on its first `slow` calls, having "sent" the first
    /// line of whatever it was given.
    struct Throttled {
        slow: Mutex<usize>,
        wait: Duration,
        calls: Mutex<Vec<String>>,
    }
    #[async_trait::async_trait]
    impl ChannelSession for Throttled {
        async fn send_text(&self, _chat: &str, text: &str) -> Result<String, ChannelError> {
            self.calls.lock().unwrap().push(text.to_owned());
            let mut slow = self.slow.lock().unwrap();
            if *slow == 0 {
                return Ok("last".into());
            }
            *slow -= 1;
            let (_, unsent) = text.split_once('\n').unwrap_or(("", text));
            Err(ChannelError::SlowDown {
                retry_after: self.wait,
                sent_parts: usize::from(unsent.len() < text.len()),
                unsent: unsent.to_owned(),
                message: "Slow down.".into(),
            })
        }
        async fn logout(&self) {}
        async fn stop(&self) {}
        fn own_chat_jid(&self) -> Option<String> {
            None
        }
    }

    /// Regression: a long answer cut short by the service's rate limit was
    /// left half sent and reported as failed.
    #[tokio::test(start_paused = true)]
    async fn a_send_asked_to_slow_down_waits_and_sends_the_rest() {
        let session = Throttled {
            slow: Mutex::new(2),
            wait: Duration::from_secs(7),
            calls: Mutex::new(Vec::new()),
        };
        let started = tokio::time::Instant::now();
        let sent =
            super::super::send_patiently(&session, "5", "one\ntwo\nthree", Duration::from_secs(30))
                .await
                .expect("the whole answer goes out");
        assert_eq!(sent, "last");
        assert_eq!(
            *session.calls.lock().unwrap(),
            ["one\ntwo\nthree", "two\nthree", "three"],
            "only what was not sent yet is sent again"
        );
        assert!(
            started.elapsed() >= Duration::from_secs(14),
            "it waited as asked"
        );

        // A service that keeps saying no, or asks for a long pause, is not
        // waited on for ever: the person hears that part did not go out.
        let stubborn = Throttled {
            slow: Mutex::new(usize::MAX),
            wait: Duration::from_secs(1),
            calls: Mutex::new(Vec::new()),
        };
        let error =
            super::super::send_patiently(&stubborn, "5", "one\ntwo", Duration::from_secs(30))
                .await
                .expect_err("gives up")
                .expect("with the service's reason");
        assert!(matches!(error, ChannelError::Failed(_)), "{error:?}");
        assert!(
            error.to_string().contains("Part of this message was sent"),
            "{error}"
        );
        assert_eq!(
            stubborn.calls.lock().unwrap().len(),
            super::super::MAX_SLOW_DOWNS + 1
        );
        let long = Throttled {
            slow: Mutex::new(1),
            wait: Duration::from_hours(1),
            calls: Mutex::new(Vec::new()),
        };
        let error = super::super::send_patiently(&long, "5", "one", Duration::from_secs(30))
            .await
            .expect_err("an hour is not waited out");
        assert_eq!(error, Some(ChannelError::Failed("Slow down.".into())));
        assert_eq!(long.calls.lock().unwrap().len(), 1);
    }

    fn whatsapp_failed(retry_after: Option<Duration>) -> sovra_core::connections::ChannelEvent {
        sovra_core::connections::ChannelEvent::Failed {
            message: "WhatsApp paused this account.".into(),
            retry_after,
        }
    }

    /// Regression: a failure on a linked account left it shown as connected
    /// with no session, and nothing tried again.
    #[tokio::test(start_paused = true)]
    async fn a_passing_failure_on_a_linked_account_is_tried_again_and_a_lasting_one_waits() {
        let (mut actor, told) = actor_with_events(Arc::new(Session::default()));
        actor
            .whatsapp_event(whatsapp_failed(Some(Duration::from_mins(30))))
            .await;
        assert!(
            matches!(
                actor.state.whatsapp,
                WhatsAppStatus::Connected { online: false, .. }
            ),
            "{:?}",
            actor.state.whatsapp
        );
        assert!(actor.whatsapp.session.is_none());
        assert!(
            actor.retries.contains_key(&ChannelKind::WhatsApp),
            "a later try is booked"
        );
        assert!(actor.state.waiting_for_reconnect.is_empty());

        // The same failure with nothing to wait out: no try is left booked.
        actor.whatsapp_event(whatsapp_failed(None)).await;
        assert!(!actor.retries.contains_key(&ChannelKind::WhatsApp));
        assert!(
            actor
                .state
                .waiting_for_reconnect
                .contains(&ChannelKind::WhatsApp)
        );
        let mut waiting = false;
        while let Ok(event) = told.try_recv() {
            waiting |= matches!(
                event,
                sovra_core::Event::Connections(ConnectionEvent::WaitingForReconnect {
                    channel: ChannelKind::WhatsApp,
                    waiting: true,
                })
            );
        }
        assert!(waiting, "the screen is told Sovra stopped trying");
    }

    #[test]
    fn a_pause_the_service_named_is_never_cut_short_by_the_usual_wait() {
        let usual = super::super::retry_wait(0);
        assert_eq!(usual.max(Duration::from_mins(30)), Duration::from_mins(30));
        assert_eq!(usual.max(Duration::ZERO), usual);
    }
}
