//! `WhatsApp` adapter: implements `sovra_core::connections::MessagingChannel` with the
//! open-source `whatsapp-rust` client (`WhatsApp` Web multi-device protocol: Noise
//! handshake, Signal end-to-end encryption, QR and phone-number linking), so a personal
//! `WhatsApp` account links to this app with no sidecar, server or business account.
//!
//! This is the only crate that names `whatsapp-rust` and `qrcode`. Credentials and
//! Signal state live in one SQLite file under the app data directory. Policy (which
//! messages to answer) stays in `sovra-core`; this crate only reports what happens and
//! sends what it is told to.
//!
//! `process_sync_task` is one large generated future. Awaiting it from this
//! crate's contact refresh nests that layout past rustc's default query depth.
#![recursion_limit = "256"]

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
mod map;

use sovra_core::Timestamp;
use sovra_core::connections::{
    AddressBookSnapshot, ChannelError, ChannelEvent, ChannelSession, ChannelSink,
    ChannelStartOptions, ChatKind, IncomingMessage, LinkedDevice, MessagingChannel,
};
use whatsapp_rust::Jid;
use whatsapp_rust::SendOptions;
use whatsapp_rust::bot::{Bot, BotHandle, EventDelivery};
use whatsapp_rust::client::Client;
use whatsapp_rust::pair_code::PairCodeOptions;
use whatsapp_rust::proto_helpers::{MessageBuilderExt as _, MessageExt as _};
use whatsapp_rust::store::{AppSyncStore, SqliteStore};
use whatsapp_rust::sync_task::MajorSyncTask;
use whatsapp_rust::types::events::Event;
use whatsapp_rust::types::events::LazyHistorySync;
use whatsapp_rust::types::presence::ReceiptType;
use whatsapp_rust::wacore::appstate::hash::HashState;
use whatsapp_rust::wacore::appstate::patch_decode::WAPatchName;
use whatsapp_rust::wacore::store::DevicePropsOverride;
use whatsapp_rust::wacore::store::device::default_history_sync_config;
use whatsapp_rust::waproto::whatsapp as wa;
use whatsapp_rust::waproto::whatsapp::device_props::PlatformType;

/// File that holds the link's credentials and encryption state.
const DB_FILE: &str = "session.sqlite";
/// SQLite side files that must go when the database goes.
const DB_SIDE_FILES: [&str; 3] = [
    "session.sqlite-wal",
    "session.sqlite-shm",
    "session.sqlite-journal",
];
/// How this link appears under Linked Devices on the phone.
///
/// `WhatsApp` shows the `DeviceProps` `os` field when `platform_type` is
/// `DESKTOP`. The library default is `UNKNOWN` / `"rust"`, which the phone
/// labels "Unknown device". Pair-code hello still sends a real OS name on the
/// wire because the server rejects branding there; the Linked Devices label is
/// this string.
const COMPANION_NAME: &str = "Sovra connection";
/// Days of chat history a full companion backfill asks the phone to share.
const FULL_SYNC_DAYS: u32 = 365;

/// A personal `WhatsApp` account linked through this app.
#[derive(Clone)]
pub struct WhatsAppChannel {
    dir: PathBuf,
    live: Arc<Mutex<Option<Arc<Client>>>>,
    /// Contacts and groups already seen on this link. The online pull returns
    /// this book, including rows that arrive while the group query is running.
    book: Arc<Mutex<map::LearnedBook>>,
}

impl std::fmt::Debug for WhatsAppChannel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WhatsAppChannel")
            .field("dir", &self.dir)
            .finish_non_exhaustive()
    }
}

impl WhatsAppChannel {
    /// `dir` is a private, app-owned directory (for example `<data>/whatsapp`).
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self {
            dir: dir.into(),
            live: Arc::new(Mutex::new(None)),
            book: Arc::new(Mutex::new(map::LearnedBook::default())),
        }
    }

    fn db_path(&self) -> PathBuf {
        self.dir.join(DB_FILE)
    }

    fn remember_client(&self, client: Arc<Client>) {
        *self
            .live
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(client);
    }

    fn forget_client(&self) {
        *self
            .live
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = None;
    }

    fn live_client(&self) -> Option<Arc<Client>> {
        self.live
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }
}

#[async_trait]
impl MessagingChannel for WhatsAppChannel {
    async fn start(
        &self,
        options: ChannelStartOptions,
        events: ChannelSink,
    ) -> Result<Arc<dyn ChannelSession>, ChannelError> {
        std::fs::create_dir_all(&self.dir).map_err(|error| {
            ChannelError::Failed(format!(
                "Could not create the WhatsApp folder {}: {error}",
                self.dir.display()
            ))
        })?;
        let db_path = self.db_path();
        let db_url = db_path.to_string_lossy().into_owned();
        let store = SqliteStore::new(&db_url).await.map_err(|error| {
            ChannelError::Failed(format!("Could not open the WhatsApp store: {error}"))
        })?;

        // Reset only before the client exists. Resetting a connected client's
        // collection races its own reserved sync and can corrupt the MAC baseline.
        fresh_contact_and_chat_baseline(&store).await?;
        let sink = events.clone();
        let delivery = Arc::new(Mutex::new(true));
        let session_delivery = Arc::clone(&delivery);
        let book = Arc::clone(&self.book);
        let pair_options = options.phone_number.map(|phone_number| PairCodeOptions {
            phone_number,
            ..PairCodeOptions::default()
        });
        let refresh_options = pair_options.clone();
        // Concurrent delivery does not drop a large address book. Contact rows
        // are independent, and an empty later name does not clear a saved one.
        let mut builder = Bot::builder()
            .with_backend(store)
            .with_device_props(companion_device_props())
            .with_event_delivery(EventDelivery::Concurrent)
            .on_event(move |event, client| {
                let sink = sink.clone();
                let book = Arc::clone(&book);
                let delivery = Arc::clone(&delivery);
                let refresh_options = refresh_options.clone();
                async move {
                    // Publish in the same order as the learned book changes, even
                    // though the library delivers independent events concurrently.
                    {
                        let enabled = delivery
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner);
                        if !*enabled {
                            return;
                        }
                        for mapped in map_event(event.as_ref(), client.as_ref(), &book) {
                            sink(mapped);
                        }
                    }
                    // The SDK retires a refused/expired flow before this event.
                    // Renew on its existing socket and identity; rebuilding the bot
                    // would discard the very pairing session being refreshed.
                    if matches!(event.as_ref(), Event::PairingCodeRefresh(refresh) if !refresh.force_manual)
                        && let Some(options) = refresh_options
                        && !client.is_logged_in()
                        && !client.shutdown_signal().is_fired()
                    {
                        // Both success and failure are emitted by the SDK and
                        // pass through the delivery fence above. Never log the code.
                        let _ = client.pair_with_code(options).await;
                    }
                }
            });
        if let Some(options) = pair_options {
            builder = builder.with_pair_code(options);
        }
        let bot = builder
            .build()
            .await
            .map_err(|error| ChannelError::Failed(format!("Could not start WhatsApp: {error}")))?;
        let client = bot.client();
        self.remember_client(client.clone());
        let handle = bot.spawn();
        tracing::info!(path = %db_path.display(), "whatsapp link started");
        events(ChannelEvent::Connecting);
        Ok(Arc::new(Session {
            client,
            handle: Mutex::new(Some(handle)),
            delivery: session_delivery,
        }))
    }

    fn has_saved_link(&self) -> bool {
        self.db_path().is_file()
    }

    async fn pull_contacts(&self) -> Result<AddressBookSnapshot, ChannelError> {
        // Contacts arrive as app-state and history metadata events. Groups are
        // queried from the live session so they are known without waiting for a
        // group message. An empty snapshot must not invent people or groups.
        let Some(client) = self.live_client() else {
            return Ok(AddressBookSnapshot::default());
        };
        if !client.is_connected() {
            return Err(ChannelError::Unavailable(
                "WhatsApp is offline. Contacts will refresh when it reconnects.".into(),
            ));
        }
        // The runtime owns and cancels this background work. The library reserves
        // collections and paginates them; zero-version collections request snapshots.
        replay_contact_and_chat_collections(&client).await;
        let backend = client.persistence_manager().backend();
        if let Ok(mappings) = backend.get_all_lid_mappings().await {
            let pairs: Vec<_> = mappings
                .iter()
                .map(|pair| (pair.lid.as_str(), pair.phone_number.as_str()))
                .collect();
            // These pairs also restore names that arrived in earlier history chunks.
            self.book
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .seed_phone_mappings(&pairs);
        }
        let groups = match client.groups().get_participating().await {
            Ok(found) => Ok(found
                .into_iter()
                .filter_map(|(jid, meta)| map::map_group(&jid.to_non_ad_string(), &meta.subject))
                .collect()),
            Err(error) => {
                tracing::warn!(%error, "whatsapp group list failed; keeping contacts already learned");
                Err(())
            }
        };
        // Read after the await so rows that arrived while groups were loading
        // are part of this snapshot. A group-list failure still returns them.
        let contacts = self
            .book
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .snapshot_contacts();
        Ok(map::snapshot_keeping_contacts(contacts, groups))
    }

    fn forget(&self) -> Result<(), ChannelError> {
        self.forget_client();
        self.book
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clear();
        remove_if_present(&self.db_path())?;
        for name in DB_SIDE_FILES {
            remove_if_present(&self.dir.join(name))?;
        }
        Ok(())
    }
}

fn remove_if_present(path: &Path) -> Result<(), ChannelError> {
    match std::fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(ChannelError::Failed(format!(
            "Could not remove {}: {error}",
            path.display()
        ))),
    }
}

/// One open link. Dropping it without `stop` leaves the client running until the
/// executor shuts down, so the runtime always stops sessions it replaces.
struct Session {
    client: Arc<Client>,
    handle: Mutex<Option<BotHandle>>,
    /// The SDK's QR rotation can outlive its bot handle. Stop every callback
    /// before shutdown so old sessions cannot alter the shared contact book.
    delivery: Arc<Mutex<bool>>,
}

impl std::fmt::Debug for Session {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Session")
            .field("connected", &self.client.is_connected())
            .finish_non_exhaustive()
    }
}

impl Session {
    fn stop_delivery(&self) {
        *self
            .delivery
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = false;
    }

    fn take_handle(&self) -> Option<BotHandle> {
        self.handle
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take()
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.stop_delivery();
    }
}

/// Phone numbers use the library's phone-number JID. A LID or a group keeps the
/// address it already had. Those are different servers and must not be rebuilt
/// into each other.
fn text_destination(chat_jid: &str) -> Result<Jid, ChannelError> {
    if let Some(digits) = sovra_core::people::phone_digits(chat_jid) {
        return Ok(Jid::pn(digits));
    }
    chat_jid
        .parse()
        .map_err(|error| ChannelError::Failed(format!("Bad WhatsApp address: {error}")))
}

/// The library's message id is the only sign the stanza was handed over.
fn require_message_id(message_id: String) -> Result<String, ChannelError> {
    if message_id.trim().is_empty() {
        Err(ChannelError::Failed(
            "WhatsApp did not return a message id.".into(),
        ))
    } else {
        Ok(message_id)
    }
}

#[async_trait]
impl ChannelSession for Session {
    async fn send_text(&self, chat_jid: &str, text: &str) -> Result<String, ChannelError> {
        let to = text_destination(chat_jid)?;
        let sent = self.client.send_text(to, text).await.map_err(|error| {
            ChannelError::Failed(format!("WhatsApp did not accept the message: {error}"))
        })?;
        let message_id = require_message_id(sent.message_id)?;
        tracing::info!(message_id = %message_id, "whatsapp text handed to the link");
        Ok(message_id)
    }

    fn new_message_id(&self) -> Option<String> {
        Some(self.client.generate_message_id())
    }

    /// The library returns as soon as the stanza is written to the socket. The
    /// server's answer arrives later as `Event::ServerAck`, which `map_event`
    /// reports under this same id, so the caller can tell taken from lost.
    async fn send_text_as(
        &self,
        chat_jid: &str,
        text: &str,
        message_id: &str,
    ) -> Result<String, ChannelError> {
        let to = text_destination(chat_jid)?;
        let options = SendOptions::default().with_message_id(message_id);
        let sent = self
            .client
            .send_message_with_options(to, wa::Message::text(text), options)
            .await
            .map_err(|error| {
                ChannelError::Failed(format!("WhatsApp did not accept the message: {error}"))
            })?;
        let message_id = require_message_id(sent.message_id)?;
        tracing::info!(message_id = %message_id, "whatsapp text handed to the link");
        Ok(message_id)
    }

    async fn logout(&self) {
        self.stop_delivery();
        self.client.logout().await;
        if let Some(handle) = self.take_handle() {
            handle.shutdown().await;
        }
    }

    async fn stop(&self) {
        self.stop_delivery();
        if let Some(handle) = self.take_handle() {
            handle.shutdown().await;
        } else {
            self.client.disconnect().await;
        }
    }

    fn own_chat_jid(&self) -> Option<String> {
        self.client.pn().map(|jid| jid.to_non_ad_string())
    }
}

/// Turns the client's events into channel events. Many client events are irrelevant
/// here (receipts, presence, calls); they map to nothing.
fn map_event(event: &Event, client: &Client, book: &Mutex<map::LearnedBook>) -> Vec<ChannelEvent> {
    match event {
        Event::PairingQrCode(qr) => vec![ChannelEvent::QrCode {
            payload: qr.code.clone(),
            matrix: qr_matrix(&qr.code),
            expires_in_secs: secs(qr.timeout),
        }],
        Event::PairingCode(code) => vec![ChannelEvent::PairingCode {
            code: code.code.clone(),
            expires_in_secs: secs(code.timeout),
        }],
        Event::PairingCodeRefresh(refresh) => vec![ChannelEvent::PairingCodeFailed {
            message: if refresh.force_manual {
                "WhatsApp needs a new linking code. Choose Get a code to continue."
            } else {
                "WhatsApp needs a new linking code. Getting a replacement…"
            }.into(),
        }],
        Event::PairingCodeError(error) => vec![ChannelEvent::PairingCodeFailed {
            message: match &error.rejection {
                Some(rejection) => format!(
                    "WhatsApp did not accept the phone-number code ({rejection:?}). Scan the QR code instead, or try again in a few minutes."
                ),
                None => "WhatsApp did not answer the phone-number request. Scan the QR code instead.".into(),
            },
        }],
        Event::PairingQrCodesExhausted(expired) if !expired.disconnected => {
            // A phone code has its own lifetime on this socket. Remove the
            // expired QR without telling the runtime to stop the active link.
            vec![ChannelEvent::QrCode {
                payload: String::new(),
                matrix: Vec::new(),
                expires_in_secs: 0,
            }]
        }
        Event::PairingQrCodesExhausted(_) => vec![ChannelEvent::Failed {
            message: "The QR code expired before it was scanned. Click Connect WhatsApp to get a new one.".into(),
        }],
        Event::QrScannedWithoutMultidevice(_) => vec![ChannelEvent::Failed {
            message: "Your phone's WhatsApp needs the multi-device feature. Update WhatsApp on the phone and try again.".into(),
        }],
        Event::PairSuccess(pair) => vec![ChannelEvent::Scanned {
            device_label: if pair.platform.is_empty() {
                "your phone".to_owned()
            } else {
                pair.platform.clone()
            },
        }],
        Event::PairError(error) => vec![ChannelEvent::Failed {
            message: format!("The phone did not finish linking: {}", error.error),
        }],
        Event::Connected(_) => vec![ChannelEvent::Connected {
            device: linked_device(client),
        }],
        Event::Disconnected(gone) => vec![ChannelEvent::Offline {
            reason: gone.reason.to_string(),
        }],
        Event::LoggedOut(out) => vec![ChannelEvent::LoggedOut {
            reason: out
                .logout_message
                .as_ref()
                .and_then(|message| message.header.clone())
                .unwrap_or_else(|| format!("{:?}", out.reason)),
        }],
        Event::StreamReplaced(_) => vec![ChannelEvent::Failed {
            message: "WhatsApp was linked from another computer, so this link closed. Click Connect WhatsApp to link again.".into(),
        }],
        Event::ClientOutdated(_) => vec![ChannelEvent::Failed {
            message: "WhatsApp no longer accepts this version of the link. Update Sovra and try again.".into(),
        }],
        Event::TemporaryBan(ban) => vec![ChannelEvent::Failed {
            message: format!(
                "WhatsApp paused this account for {} minutes ({:?}).",
                ban.expire.num_minutes(),
                ban.code
            ),
        }],
        Event::ConnectFailure(failure) => vec![ChannelEvent::Failed {
            message: match &failure.message {
                Some(text) if !text.is_empty() => format!("WhatsApp refused the connection: {text}"),
                _ => format!("WhatsApp refused the connection ({:?}).", failure.reason),
            },
        }],
        Event::Messages(batch) => {
            let own = own_users(client);
            batch
                .messages
                .iter()
                .filter_map(|inbound| {
                    let text = inbound.message.get_base_message().text_content()?;
                    let info = &inbound.info;
                    let chat = info.source.chat.to_non_ad_string();
                    let kind = if info.source.is_group {
                        ChatKind::Group
                    } else if own
                        .iter()
                        .any(|user| *user == info.source.chat.user.as_str())
                    {
                        ChatKind::SelfChat
                    } else {
                        ChatKind::Direct
                    };
                    Some(ChannelEvent::Message(IncomingMessage {
                        id: info.id.clone(),
                        chat_jid: chat,
                        sender_jid: info.source.sender.to_non_ad_string(),
                        sender_name: info.push_name.clone(),
                        text: text.to_owned(),
                        from_me: info.source.is_from_me,
                        chat: kind,
                        backlog: info.is_offline,
                    }))
                })
                .collect()
        }
        Event::ContactUpdate(update) => contacts_from_update(update, book),
        Event::HistorySync(history) => events_from_history(history, book),
        Event::PushNameUpdate(update) => {
            let id = update.jid.to_non_ad_string();
            publish(book, map::SyncBatch {
                push_names: &[(&id, &update.new_push_name)],
                ..map::SyncBatch::empty()
            })
        },
        Event::PinUpdate(update) => named_chat(book, &update.jid),
        Event::MuteUpdate(update) => named_chat(book, &update.jid),
        Event::ArchiveUpdate(update) => named_chat(book, &update.jid),
        Event::MarkChatAsReadUpdate(update) => named_chat(book, &update.jid),
        Event::DeleteChatUpdate(update) => deleted_chat(book, &update.jid),
        Event::ServerAck(ack) => server_ack(ack.class.as_deref(), &ack.id, ack.error.as_deref()),
        Event::Receipt(receipt) => delivered(
            &receipt.r#type,
            receipt.source.is_from_me,
            receipt.message_ids.clone(),
        ),
        // Clearing a chat keeps the person. Muting someone's status is not a
        // chat to store. The wildcard also covers presence and calls.
        _ => Vec::new(),
    }
}

/// The server answers every outgoing stanza. Only a message's answer says
/// whether a send was taken; a refusal carries the server's code.
fn server_ack(class: Option<&str>, id: &str, error: Option<&str>) -> Vec<ChannelEvent> {
    if !matches!(class, Some("message") | None) || id.is_empty() {
        return Vec::new();
    }
    let message_id = id.to_owned();
    vec![match error {
        None => ChannelEvent::SendConfirmed { message_id },
        Some(code) => {
            tracing::warn!(message_id = %message_id, code, "whatsapp refused a message");
            ChannelEvent::SendRejected {
                message_id,
                code: code.to_owned(),
            }
        }
    }]
}

/// A receipt from the other person's device. Receipts from this account's own
/// devices, and the kinds that do not mean "arrived", are not delivery.
fn delivered(kind: &ReceiptType, from_me: bool, message_ids: Vec<String>) -> Vec<ChannelEvent> {
    if from_me
        || message_ids.is_empty()
        || !matches!(
            kind,
            ReceiptType::Delivered | ReceiptType::Read | ReceiptType::Played
        )
    {
        return Vec::new();
    }
    vec![ChannelEvent::Delivered { message_ids }]
}

fn publish(book: &Mutex<map::LearnedBook>, batch: map::SyncBatch<'_>) -> Vec<ChannelEvent> {
    book.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .apply(batch)
}

fn named_chat(book: &Mutex<map::LearnedBook>, jid: &Jid) -> Vec<ChannelEvent> {
    let id = jid.to_non_ad_string();
    publish(
        book,
        map::SyncBatch {
            named_chat_ids: &[&id],
            ..map::SyncBatch::empty()
        },
    )
}

fn deleted_chat(book: &Mutex<map::LearnedBook>, jid: &Jid) -> Vec<ChannelEvent> {
    let id = jid.to_non_ad_string();
    publish(
        book,
        map::SyncBatch {
            deleted_chat_ids: &[&id],
            ..map::SyncBatch::empty()
        },
    )
}

/// A phone-number contact from app-state. The library only emits a set, so this
/// row is not a removal. "Not saved on the phone" still keeps the chat.
fn contacts_from_update(
    update: &whatsapp_rust::types::events::ContactUpdate,
    book: &Mutex<map::LearnedBook>,
) -> Vec<ChannelEvent> {
    let jid = update.jid.to_non_ad_string();
    let action = update.action.as_ref();
    let row = contact_row(&jid, action);
    publish(
        book,
        map::SyncBatch {
            contacts: &[row],
            ..map::SyncBatch::empty()
        },
    )
}

fn contact_row<'a>(
    jid: &'a str,
    action: &'a wa::sync_action_value::ContactAction,
) -> map::ContactRow<'a> {
    map::ContactRow {
        jid: action
            .lid_jid
            .as_deref()
            .filter(|lid| is_person_jid(jid) && sovra_core::people::whatsapp_lid(lid).is_some())
            .unwrap_or(jid),
        pn_jid: if sovra_core::people::phone_digits(jid).is_some() {
            Some(jid)
        } else {
            action.pn_jid.as_deref()
        },
        full_name: action.full_name.as_deref(),
        first_name: action.first_name.as_deref(),
        // This is a saved WhatsApp contact even when it is not saved in the
        // phone's OS address book (save_on_primary_addressbook = false).
        save_on_primary_addressbook: Some(true),
        removed: false,
    }
}

/// Conversation metadata from one history chunk. Every sync type is mapped the
/// same way. Message bodies are not stored.
fn events_from_history(
    history: &LazyHistorySync,
    book: &Mutex<map::LearnedBook>,
) -> Vec<ChannelEvent> {
    let collected = collect_history(history);
    let chats: Vec<map::HistoryChat<'_>> = collected
        .chats
        .iter()
        .map(|chat| map::HistoryChat {
            id: &chat.id,
            name: chat.name.as_deref(),
            display_name: chat.display_name.as_deref(),
            pn_jid: chat.pn_jid.as_deref(),
        })
        .collect();
    let push_names: Vec<(&str, &str)> = collected
        .push_names
        .iter()
        .map(|(id, name)| (id.as_str(), name.as_str()))
        .collect();
    let phone_by_hidden_id: Vec<(&str, &str)> = collected
        .phone_map
        .iter()
        .map(|(hidden, phone)| (hidden.as_str(), phone.as_str()))
        .collect();
    let contacts: Vec<map::ContactRow<'_>> = collected
        .inline
        .iter()
        .map(|row| map::ContactRow {
            jid: &row.jid,
            pn_jid: row.pn_jid.as_deref(),
            full_name: row.full_name.as_deref(),
            first_name: row.first_name.as_deref(),
            save_on_primary_addressbook: Some(true),
            removed: false,
        })
        .collect();
    publish(
        book,
        map::SyncBatch {
            contacts: &contacts,
            chats: &chats,
            push_names: &push_names,
            phone_by_hidden_id: &phone_by_hidden_id,
            ..map::SyncBatch::empty()
        },
    )
}

struct OwnedChat {
    id: String,
    name: Option<String>,
    display_name: Option<String>,
    pn_jid: Option<String>,
}

struct OwnedInline {
    jid: String,
    pn_jid: Option<String>,
    full_name: Option<String>,
    first_name: Option<String>,
}

#[derive(Default)]
struct CollectedHistory {
    chats: Vec<OwnedChat>,
    push_names: Vec<(String, String)>,
    phone_map: Vec<(String, String)>,
    inline: Vec<OwnedInline>,
}

fn collect_history(history: &LazyHistorySync) -> CollectedHistory {
    let mut stream = history.stream();
    let mut conversation = wa::Conversation::default();
    let mut chats = Vec::new();
    loop {
        match stream.next_conversation_into(&mut conversation) {
            Ok(true) => chats.push(owned_chat(&conversation)),
            Ok(false) => break,
            Err(error) => {
                tracing::warn!(%error, "whatsapp history chunk could not be streamed");
                return collect_decoded(history.get());
            }
        }
    }
    match stream.remainder() {
        Ok(rest) => {
            let mut collected = fields_from_history(&rest);
            collected.chats = chats;
            collected
        }
        Err(error) => {
            tracing::warn!(%error, "whatsapp history chunk remainder could not be read");
            let mut decoded = collect_decoded(history.get());
            if decoded.chats.is_empty() {
                decoded.chats = chats;
            }
            decoded
        }
    }
}

fn collect_decoded(history: Option<&wa::HistorySync>) -> CollectedHistory {
    history.map_or(CollectedHistory::default(), fields_from_history)
}

fn fields_from_history(history: &wa::HistorySync) -> CollectedHistory {
    CollectedHistory {
        chats: history.conversations.iter().map(owned_chat).collect(),
        push_names: history
            .pushnames
            .iter()
            .filter_map(|push| {
                let id = push.id.as_deref().filter(|id| !id.is_empty())?;
                let name = push.pushname.as_deref().filter(|name| !name.is_empty())?;
                Some((id.to_owned(), name.to_owned()))
            })
            .collect(),
        phone_map: history
            .phone_number_to_lid_mappings
            .iter()
            .filter_map(|pair| {
                Some((
                    pair.lid_jid
                        .as_deref()
                        .filter(|id| !id.is_empty())?
                        .to_owned(),
                    pair.pn_jid
                        .as_deref()
                        .filter(|id| !id.is_empty())?
                        .to_owned(),
                ))
            })
            .collect(),
        inline: history
            .inline_contacts
            .iter()
            .filter_map(|contact| {
                let jid = contact
                    .lid_jid
                    .as_deref()
                    .filter(|id| !id.is_empty())
                    .or_else(|| contact.pn_jid.as_deref().filter(|id| !id.is_empty()))?;
                Some(OwnedInline {
                    jid: jid.to_owned(),
                    pn_jid: contact.pn_jid.clone(),
                    full_name: contact.full_name.clone(),
                    first_name: contact.first_name.clone(),
                })
            })
            .collect(),
    }
}

fn is_person_jid(jid: &str) -> bool {
    sovra_core::people::phone_digits(jid).is_some()
        || sovra_core::people::whatsapp_lid(jid).is_some()
}

fn owned_chat(conversation: &wa::Conversation) -> OwnedChat {
    OwnedChat {
        id: conversation
            .lid_jid
            .as_ref()
            .filter(|lid| {
                is_person_jid(&conversation.id) && sovra_core::people::whatsapp_lid(lid).is_some()
            })
            .unwrap_or(&conversation.id)
            .clone(),
        name: conversation.name.clone(),
        display_name: conversation.display_name.clone(),
        pn_jid: if sovra_core::people::phone_digits(&conversation.id).is_some() {
            Some(conversation.id.clone())
        } else {
            conversation.pn_jid.clone()
        },
    }
}

/// App-state collections that name contacts and chats. Asking again with a
/// snapshot does not delete the session file. Full history is a pairing-time
/// choice and is not replayed here.
fn contact_and_chat_collections() -> [WAPatchName; 3] {
    [
        WAPatchName::CriticalUnblockLow,
        WAPatchName::RegularLow,
        WAPatchName::RegularHigh,
    ]
}

/// `whatsapp-rust` 0.7.0 drops a snapshot when the saved version is already at
/// least the snapshot's (`persisted > 0 && snapshot <= persisted`), even if
/// the request asked for one. Version 0 and an empty ltHash are the library's
/// fresh baseline, so the same snapshot is applied and its rows are dispatched.
/// Old mutation MACs are cleared with that baseline; leftover ones would
/// disagree with the next patch. The session file is not deleted.
async fn fresh_contact_and_chat_baseline(backend: &dyn AppSyncStore) -> Result<(), ChannelError> {
    for name in contact_and_chat_collections() {
        let collection = name.as_str();
        backend
            .set_version(collection, HashState::default())
            .await
            .map_err(|error| {
                ChannelError::Failed(format!(
                    "Could not prepare WhatsApp contacts for sync: {error}"
                ))
            })?;
        backend
            .clear_mutation_macs(collection)
            .await
            .map_err(|error| {
                ChannelError::Failed(format!(
                    "Could not prepare WhatsApp contact changes: {error}"
                ))
            })?;
    }
    Ok(())
}

async fn replay_contact_and_chat_collections(client: &Arc<Client>) {
    for name in contact_and_chat_collections() {
        client
            .process_sync_task(MajorSyncTask::AppStateSync {
                name,
                full_sync: false,
            })
            .await;
    }
}

/// The user parts of this account's phone-number and LID addresses. Chats with either
/// are the "Message yourself" chat.
fn own_users(client: &Client) -> Vec<String> {
    client
        .pn()
        .into_iter()
        .chain(client.lid())
        .map(|jid| jid.user.to_string())
        .collect()
}

/// Identity sent during pairing so Linked Devices names this computer, and so
/// the phone is asked for the full companion backfill rather than recent chats
/// only. The visible name stays a desktop label.
fn companion_device_props() -> DevicePropsOverride {
    DevicePropsOverride::new()
        .with_os(COMPANION_NAME)
        .with_platform_type(PlatformType::DESKTOP)
        .with_require_full_sync(true)
        .with_history_sync_config(wa::device_props::HistorySyncConfig {
            full_sync_days_limit: Some(FULL_SYNC_DAYS),
            on_demand_ready: Some(true),
            complete_on_demand_ready: Some(true),
            ..default_history_sync_config()
        })
}

fn linked_device(client: &Client) -> LinkedDevice {
    let pn = client.pn();
    LinkedDevice {
        phone_display: pn.as_ref().map_or_else(
            || "your WhatsApp".to_owned(),
            |jid| format!("+{}", jid.user),
        ),
        device_jid: pn.map_or_else(String::new, |jid| jid.to_string()),
        companion_name: COMPANION_NAME.to_owned(),
        linked_at: Timestamp(0),
    }
}

fn secs(duration: std::time::Duration) -> u16 {
    u16::try_from(duration.as_secs()).unwrap_or(u16::MAX)
}

/// The QR module grid for a pairing payload. An encoding failure (the payload is far
/// below the QR size limit) yields an empty grid, which the UI shows as "no code yet".
pub fn qr_matrix(payload: &str) -> Vec<Vec<bool>> {
    let Ok(code) = qrcode::QrCode::new(payload.as_bytes()) else {
        tracing::warn!("pairing payload could not be encoded as a QR code");
        return Vec::new();
    };
    let width = code.width();
    code.to_colors()
        .chunks(width)
        .map(|row| {
            row.iter()
                .map(|module| *module == qrcode::Color::Dark)
                .collect()
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_message_answer_confirms_a_send_and_a_refusal_keeps_its_code() {
        assert_eq!(
            server_ack(Some("message"), "3EB0AA", None),
            vec![ChannelEvent::SendConfirmed {
                message_id: "3EB0AA".into()
            }]
        );
        assert_eq!(
            server_ack(Some("message"), "3EB0AA", Some("463")),
            vec![ChannelEvent::SendRejected {
                message_id: "3EB0AA".into(),
                code: "463".into()
            }]
        );
        // Answers to receipts and notifications carry ids of other stanzas.
        assert_eq!(server_ack(Some("receipt"), "3EB0AA", None), Vec::new());
        assert_eq!(server_ack(Some("message"), "", None), Vec::new());
    }

    #[test]
    fn only_the_other_persons_device_receipt_counts_as_delivered() {
        let ids = || vec!["3EB0AA".to_owned()];
        assert_eq!(
            delivered(&ReceiptType::Delivered, false, ids()),
            vec![ChannelEvent::Delivered { message_ids: ids() }]
        );
        assert_eq!(delivered(&ReceiptType::Read, false, ids()).len(), 1);
        assert_eq!(delivered(&ReceiptType::Delivered, true, ids()), Vec::new());
        // "Sent" is the server saying the other device could not take it.
        assert_eq!(delivered(&ReceiptType::Sent, false, ids()), Vec::new());
        assert_eq!(delivered(&ReceiptType::Retry, false, ids()), Vec::new());
        assert_eq!(
            delivered(&ReceiptType::Delivered, false, Vec::new()),
            Vec::new()
        );
    }

    #[test]
    fn a_phone_address_is_the_library_phone_jid_and_an_empty_id_is_not_success() {
        let phone = text_destination("447700900111@s.whatsapp.net").expect("phone");
        assert!(phone.is_pn());
        assert!(!phone.is_lid());
        assert_eq!(phone.to_string(), "447700900111@s.whatsapp.net");
        let lid = text_destination("15550000001@lid").expect("hidden id");
        assert!(lid.is_lid());
        assert!(!lid.is_pn());
        let group = text_destination("120363111@g.us").expect("group");
        assert!(!group.is_pn());
        assert!(!group.is_lid());
        assert_eq!(group.to_string(), "120363111@g.us");
        assert_eq!(require_message_id("3EB0ABC".into()).expect("id"), "3EB0ABC");
        assert!(require_message_id(String::new()).is_err());
    }

    #[tokio::test]
    async fn sdk_pairing_refresh_invalidates_the_code_and_distinguishes_manual_retry() {
        let dir = std::env::temp_dir().join(format!("sovra-wa-refresh-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let url = dir.join("session.sqlite").to_string_lossy().into_owned();
        let bot = Bot::builder()
            .with_backend(SqliteStore::new(&url).await.unwrap())
            .with_version((2, 3000, 123_456_789))
            .build()
            .await
            .unwrap();
        let client = bot.client();
        let book = Mutex::new(map::LearnedBook::default());
        for (manual, expected) in [
            (
                false,
                "WhatsApp needs a new linking code. Getting a replacement…",
            ),
            (
                true,
                "WhatsApp needs a new linking code. Choose Get a code to continue.",
            ),
        ] {
            let event = Event::PairingCodeRefresh(
                whatsapp_rust::types::events::PairingCodeRefresh::builder()
                    .force_manual(manual)
                    .build(),
            );
            let mapped = map_event(&event, &client, &book);
            assert!(
                matches!(mapped.as_slice(), [ChannelEvent::PairingCodeFailed { message }] if message == expected)
            );
        }
        for disconnected in [false, true] {
            let event = Event::PairingQrCodesExhausted(
                whatsapp_rust::types::events::PairingQrCodesExhausted::builder()
                    .disconnected(disconnected)
                    .build(),
            );
            let mapped = map_event(&event, &client, &book);
            if disconnected {
                assert!(matches!(mapped.as_slice(), [ChannelEvent::Failed { .. }]));
            } else {
                assert!(
                    matches!(mapped.as_slice(), [ChannelEvent::QrCode { payload, matrix, expires_in_secs: 0 }] if payload.is_empty() && matrix.is_empty()),
                    "QR expiry must retire only the QR while the phone-code connection stays alive"
                );
            }
        }
        drop(client);
        drop(bot);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn app_state_keeps_the_index_phone_and_action_hidden_id_for_whatsapp_only_contacts() {
        let book = Mutex::new(map::LearnedBook::default());
        let action = wa::sync_action_value::ContactAction {
            full_name: Some("Sam Rivera".into()),
            lid_jid: Some("123456789012345@lid".into()),
            save_on_primary_addressbook: Some(false),
            ..Default::default()
        };
        let row = contact_row("447700900111@s.whatsapp.net", &action);
        publish(
            &book,
            map::SyncBatch {
                contacts: &[row],
                ..map::SyncBatch::empty()
            },
        );
        let contacts = book.lock().unwrap().snapshot_contacts();
        assert_eq!(contacts.len(), 1);
        assert_eq!(contacts[0].lid.as_deref(), Some("123456789012345@lid"));
        assert_eq!(contacts[0].phone, "447700900111");
        assert!(contacts[0].is_saved);
        let group_row = contact_row("120363111@g.us", &action);
        assert!(map::map_contact_row(group_row, &std::collections::HashMap::new()).is_none());
    }

    #[test]
    fn the_phone_lists_this_link_as_sovra_connection_and_is_asked_for_full_history() {
        let props = companion_device_props();
        assert_eq!(props.os.as_deref(), Some(COMPANION_NAME));
        assert_eq!(props.platform_type, Some(PlatformType::DESKTOP));
        assert_eq!(props.require_full_sync, Some(true));
        let config = props
            .history_sync_config
            .as_ref()
            .expect("full sync asks for a history config");
        assert_eq!(config.full_sync_days_limit, Some(FULL_SYNC_DAYS));
        assert_eq!(config.on_demand_ready, Some(true));
        assert_eq!(config.complete_on_demand_ready, Some(true));
        let src = link_source();
        assert!(
            src.contains("with_device_props(companion_device_props())"),
            "Linked Devices naming must be sent on the live Bot builder"
        );
        assert!(
            src.contains("EventDelivery::Concurrent"),
            "a large address book must not be dropped by a bounded mailbox"
        );
        assert!(
            !src.contains("skip_history_sync"),
            "ack-and-discard of history drops contacts and groups"
        );
        assert!(
            !src.contains("EventDelivery::Ordered"),
            "the ordered mailbox drops events once it is full"
        );
    }

    /// Production adapter only. Assertions live below `#[cfg(test)]` and must
    /// not count as the live builder.
    fn link_source() -> &'static str {
        include_str!("lib.rs")
            .split("#[cfg(test)]")
            .next()
            .expect("production source")
    }

    #[test]
    fn a_history_chunk_keeps_the_hidden_id_the_push_name_and_the_inline_contact() {
        let history = wa::HistorySync {
            sync_type: wa::history_sync::HistorySyncType::INITIAL_BOOTSTRAP,
            conversations: vec![
                wa::Conversation {
                    id: "123456789012345@lid".into(),
                    name: Some("Ada Lovelace".into()),
                    ..Default::default()
                },
                wa::Conversation {
                    id: "447700900333@s.whatsapp.net".into(),
                    lid_jid: Some("333333333333333@lid".into()),
                    name: Some("Jo Rivera".into()),
                    ..Default::default()
                },
            ],
            pushnames: vec![wa::Pushname {
                id: Some("447700900666@s.whatsapp.net".into()),
                pushname: Some("Pat Lee".into()),
            }],
            phone_number_to_lid_mappings: vec![wa::PhoneNumberToLIDMapping {
                pn_jid: Some("447700900222@s.whatsapp.net".into()),
                lid_jid: Some("123456789012345@lid".into()),
            }],
            inline_contacts: vec![wa::InlineContact {
                pn_jid: Some("447700900111@s.whatsapp.net".into()),
                full_name: Some("Sam Rivera".into()),
                ..Default::default()
            }],
            ..Default::default()
        };
        let raw = whatsapp_rust::waproto::codec::history_sync_to_vec(&history);
        let compressed = zlib_compress(&raw);
        // Initial, full, recent, and on-demand chunks all use the same mapping.
        for sync_type in [0, 2, 3, 6] {
            let lazy = LazyHistorySync::new(
                whatsapp_rust::bytes::Bytes::from(compressed.clone()),
                raw.len(),
                sync_type,
                None,
                None,
            );
            let book = Mutex::new(map::LearnedBook::default());
            let events = events_from_history(&lazy, &book);
            let contacts = events.iter().find_map(|event| match event {
                ChannelEvent::Contacts(contacts) => Some(contacts),
                _ => None,
            });
            let Some(contacts) = contacts else {
                panic!("sync type {sync_type} must store the people in the chunk");
            };
            assert!(
                contacts.iter().any(
                    |contact| contact.phone == "447700900222" && contact.name == "Ada Lovelace"
                ),
                "hidden id whose phone is only in the chunk map, sync type {sync_type}"
            );
            assert!(
                contacts
                    .iter()
                    .any(|contact| contact.phone == "447700900666" && contact.name == "Pat Lee")
            );
            assert!(
                contacts
                    .iter()
                    .any(|contact| contact.phone == "447700900111" && contact.name == "Sam Rivera")
            );
            assert!(
                contacts
                    .iter()
                    .any(|contact| contact.phone == "447700900333"
                        && contact.lid.as_deref() == Some("333333333333333@lid")
                        && contact.name == "Jo Rivera")
            );
            assert!(
                !contacts
                    .iter()
                    .any(|contact| contact.phone == "123456789012345")
            );
        }
    }

    #[test]
    fn collections_are_reset_before_start_and_refresh_uses_reserved_incremental_sync() {
        let names: Vec<_> = contact_and_chat_collections()
            .into_iter()
            .map(|name| name.as_str())
            .collect();
        assert_eq!(
            names,
            ["critical_unblock_low", "regular_low", "regular_high"]
        );
        let src = link_source();
        assert!(
            src.find("fresh_contact_and_chat_baseline(&store)").unwrap()
                < src.find("Bot::builder()").unwrap()
        );
        let replay = &src[src
            .find("async fn replay_contact_and_chat_collections")
            .unwrap()..];
        assert!(!replay.contains("fresh_contact_and_chat_baseline"));
        assert!(replay.contains("full_sync: false"));
    }

    #[test]
    fn a_version_matched_contact_collection_is_made_fresh_before_replay() {
        use whatsapp_rust::store::AppSyncStore;
        use whatsapp_rust::wacore::appstate::processor::AppStateMutationMAC;
        let dir = std::env::temp_dir().join(format!(
            "sovra-wa-baseline-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("clock")
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).expect("baseline dir");
        let url = dir.join(DB_FILE).to_string_lossy().into_owned();
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("runtime")
            .block_on(async {
                let store = SqliteStore::new(&url).await.expect("session store");
                let matched = HashState {
                    version: 9,
                    hash: [7; 128],
                    index_value_map: std::collections::HashMap::new(),
                    mac_mismatch_fatal: true,
                };
                let mac = AppStateMutationMAC {
                    index_mac: vec![1, 2, 3, 4],
                    value_mac: vec![9, 9, 9],
                };
                for name in contact_and_chat_collections() {
                    store
                        .set_version(name.as_str(), matched.clone())
                        .await
                        .expect("seed version");
                    store
                        .put_mutation_macs(
                            name.as_str(),
                            matched.version,
                            std::slice::from_ref(&mac),
                        )
                        .await
                        .expect("seed mac");
                }
                let untouched = WAPatchName::CriticalBlock.as_str();
                store
                    .set_version(untouched, matched.clone())
                    .await
                    .expect("seed other collection");
                store
                    .put_mutation_macs(untouched, matched.version, std::slice::from_ref(&mac))
                    .await
                    .expect("seed other mac");

                fresh_contact_and_chat_baseline(&store)
                    .await
                    .expect("baseline");

                for name in contact_and_chat_collections() {
                    let state = store.get_version(name.as_str()).await.expect("version");
                    assert_eq!(
                        state.version,
                        0,
                        "{} must not stay at the matched version",
                        name.as_str()
                    );
                    assert_eq!(state.hash, [0; 128], "{}", name.as_str());
                    assert!(state.index_value_map.is_empty(), "{}", name.as_str());
                    assert!(!state.mac_mismatch_fatal, "{}", name.as_str());
                    let kept = store
                        .get_mutation_mac(name.as_str(), &mac.index_mac)
                        .await
                        .expect("mac read");
                    assert_eq!(kept, None, "{}", name.as_str());
                }
                let other = store.get_version(untouched).await.expect("other version");
                assert_eq!(other.version, 9);
                assert_eq!(other.hash, [7; 128]);
                assert!(other.mac_mismatch_fatal);
                let other_mac = store
                    .get_mutation_mac(untouched, &mac.index_mac)
                    .await
                    .expect("other mac");
                assert_eq!(other_mac.as_deref(), Some(mac.value_mac.as_slice()));
            });
        std::fs::remove_dir_all(&dir).expect("remove baseline dir");
    }

    #[test]
    fn forgetting_drops_learned_people_and_a_missing_link_pulls_nothing() {
        let dir = std::env::temp_dir().join(format!("sovra-wa-book-{}", std::process::id()));
        let channel = WhatsAppChannel::new(&dir);
        channel
            .book
            .lock()
            .expect("book")
            .publish(map::map_sync(map::SyncBatch {
                contacts: &[map::ContactRow {
                    jid: "447700900111@s.whatsapp.net",
                    pn_jid: None,
                    full_name: Some("Sam Rivera"),
                    first_name: None,
                    save_on_primary_addressbook: Some(true),
                    removed: false,
                }],
                ..map::SyncBatch::empty()
            }));
        assert_eq!(
            channel.book.lock().expect("book").snapshot_contacts().len(),
            1
        );
        channel.forget().unwrap();
        assert_eq!(
            channel.book.lock().expect("book").snapshot_contacts().len(),
            0
        );
        let pulled = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("runtime")
            .block_on(channel.pull_contacts())
            .expect("pull");
        assert!(pulled.is_empty());
    }

    fn zlib_compress(raw: &[u8]) -> Vec<u8> {
        use std::io::Write;
        let mut encoder =
            flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
        encoder.write_all(raw).expect("zlib write");
        encoder.finish().expect("zlib finish")
    }

    #[test]
    fn qr_grids_are_square_and_carry_finder_patterns() {
        let payload = format!(
            "2@{},{},{},{},7",
            "A".repeat(32),
            "B".repeat(44),
            "C".repeat(44),
            "D".repeat(44)
        );
        let grid = qr_matrix(&payload);
        assert!(
            grid.len() > 20,
            "a pairing payload needs a sizeable QR version"
        );
        assert!(grid.iter().all(|row| row.len() == grid.len()));
        // Every QR code starts with a 7×7 finder pattern whose corner is dark.
        assert!(grid[0][0] && grid[0][6] && grid[6][0]);
    }

    #[test]
    fn forgetting_removes_the_store_and_its_side_files() {
        let dir = std::env::temp_dir().join(format!("sovra-wa-{}", std::process::id()));
        let channel = WhatsAppChannel::new(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(channel.db_path(), b"x").unwrap();
        std::fs::write(dir.join(DB_SIDE_FILES[0]), b"x").unwrap();
        assert!(channel.has_saved_link());
        channel.forget().unwrap();
        assert!(!channel.has_saved_link());
        assert!(!dir.join(DB_SIDE_FILES[0]).exists());
        channel.forget().unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
