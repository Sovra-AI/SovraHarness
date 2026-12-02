# Messaging from chat

How WhatsApp, Telegram, and sending a message from the desktop chat work, including
who is answered and what stays private.

## Connect a messaging account

For WhatsApp, open **Connections → Connect WhatsApp**. On your phone, open
WhatsApp's **Linked devices → Link a device** and scan the QR code. If scanning
is unavailable, enter your WhatsApp number including the country code and choose
**Get a code**. The number field stays available when the QR expires or refreshes.
On the phone's WhatsApp linking screen, choose **Link with phone number instead**
and enter the code displayed on the computer. Wait for the desktop to show the
linked account as online.
This uses a WhatsApp Web client adapter, not the WhatsApp Business API.

Use the code on the WhatsApp connection screen. The code under **Settings →
Use Sovra from your phone** is a separate invitation for Sovra phone control.
Choosing **New code** retires the previous WhatsApp attempt: late QR rotations
and expiry events from that attempt cannot replace or close the current one.
Phone-number validation and linking failures appear inside the pairing form.
When WhatsApp rejects or retires a linking code, Sovra removes it from the display.
An automatic replacement uses the same client and phone number; a manual-refresh
request asks you to choose **Get a code**. This follows the SDK's
[pairing-code refresh contract](https://docs.rs/whatsapp-rust/0.7.0/whatsapp_rust/bot/struct.BotBuilder.html#method.on_pair_code_refresh).
QR rotation and phone-number codes have separate lifetimes: when the SDK reports
that the QR expired but the connection remains open, Sovra removes the QR and
keeps the phone code available. See the upstream
[phone-code lifetime fix](https://github.com/oxidezap/whatsapp-rust/pull/1163).

For Telegram, create a bot through `@BotFather` using `/newbot`, paste its token
into the Telegram card, and choose **Connect Telegram**. Send the displayed
six-digit code to that bot from your own Telegram account to become its owner.
Keep the token and ownership code private. The bot is not a login to your normal
Telegram user account.

Review the automatic-reply settings before leaving a channel connected. Sovra
must be running to answer. Use the connection's disconnect control to unlink it.

## Reading WhatsApp messages

While Sovra is running and the linked WhatsApp Web session is online, Sovra
receives the text of new messages. A helper can read only a short local list of
those recent messages. That list is not the phone's full history.

A chat backfill keeps the people and the chats. It does not store the old
message text. Groups are never answered automatically. Status updates, broadcast
lists, and newsletters are not stored.

## Send from desktop chat

Ask Sovra to prepare a message with the recipient and exact text. Review the
native card and choose **Send**, **Cancel**, or **Save**. A prepared draft is not
a sent message. Check the resulting receipt; service acceptance does not prove
that the recipient received or read it. Timed messages use [Schedules](schedules.md)
and are authorized when the schedule is created.

## Tool and recipient rules

The desktop orchestrator offers `CommunicationsAgent` when a messaging adapter is
available. Its tools reach the existing connections actor through a core port
bound to the desktop conversation. Normal chat and attachment turns both carry
the port; other specialists cannot acquire it by supplying a session id. The
Google helper receives the actual connected Google tools through the same
capability-provider registry, preserving that integration's draft-only email API.

`messaging_status`, `list_recent_chats`, and `read_recent_messages` inspect current
connection state and the bounded local recent-message snapshot. This is not a
complete phone-history API. `find_people` looks up people by partial names, surnames,
reordered name words, or phone numbers and returns a stable `person:<id>` recipient
for a unique match. An empty
question returns a count and does not list everyone. The same phone number or the
same email joins one person. A shared first name never does. After `WhatsApp` is
linked and online, the people list keeps every one-to-one contact and chat the
phone names: saved address-book rows, chats that were never saved, the name
shown on that chat, and chats that are pinned, archived, muted, or marked read.
A hidden-id contact stays searchable and addressable even before WhatsApp shares
its phone number. Phone mappings from separate history chunks and contact actions
join the same person, including after restart; no phone number is invented.
Saved WhatsApp contact names take precedence over profile names, including
contacts saved only in WhatsApp rather than in the phone's address book. Groups the linked
account is in stay on the group list, with a stable group id and subject, as
soon as the live session can list them. A new link asks the phone for the full
chat backfill (365 days, including chats it can fetch later) while Linked
Devices still says "Sovra connection". On app startup, the saved contact and chat
collection versions are reset before the client starts so it can rebuild the
lists without racing a live sync. The session credentials are kept. While online,
an owned background task refreshes those collections and groups, retrying after
three seconds and backing off to five minutes. Collection pagination stays with
the client library. Going offline, unlinking, or stopping the runtime cancels the
task. Queued contact events are saved in batches so a large import does not require
a full state write per row. Knowledge → Names does not need to be open. This
directory shares the persisted contact book with chat lookup, shows the WhatsApp
connection state, and exposes refresh errors even when saved names are present.
Its WhatsApp connection button opens the existing connection settings.
Only contact and chat metadata from downloaded history is retained for the people
list; this does not expose full message history to chat tools. A saved link does
not request the pairing-time history backfill again. An empty or failed
refresh does not invent people or groups and does not erase anyone already
saved. Deleting a chat drops that chat only. Removing a contact on the phone
drops that number. Status updates, broadcast lists, and newsletters are not
stored. A group is a chat, not a person: group participants are not turned into
saved people.

`prepare_message` accepts `me`, an exact recent chat id, an explicit international
`WhatsApp` number, a unique saved-person search, `person:<id>` from `find_people`
or a card the person chose, a unique stored `WhatsApp` group subject, or that group's exact id
(`…@g.us`). More than one matching person or group is refused so the helper asks.
A phone number that is not a `WhatsApp` handle is not used as a `WhatsApp`
recipient. Telegram still needs a chat that has already written to the bot, or a
chat added on that person. Sovra does not download a Telegram address book.
`list_recent_chats` also returns stored `WhatsApp` groups, and `find_people`
returns up to eight `whatsapp_groups` whose subject contains every word asked
for (an empty question returns none), so "message the school group" finds the
exact group id. A group review shows its subject and "WhatsApp group" rather than
the raw id. Looking up people is a safe read. Preparing a message stays ordered and does not send. Groups are never
answered automatically.

A confirmed timed WhatsApp or Telegram text is a schedule job with
`send_channel`, `send_recipient`, and `send_text`. Consent is the create step
(who, which app, exact wording, when). `send_recipient` is the international
number starting with `+`, `me`, an exact chat id, a `WhatsApp` group id, or
`person:<id>` from `find_people`. A first name is refused at create so the job cannot fail only
when it is due. When that job fires, the runtime transmits on the same
`send_text` path native Send uses. There is no fire-time review and no model
approval tool. Live `prepare_message` is unchanged. A failed fire keeps the
reason on the run so Schedules can show why it didn't finish.

`prepare_message` validates a single text message of up to 4,096 characters and
creates a native review in the originating chat. It does not send. Repeated
identical requests in the same turn reuse a review that is still waiting or
sending. A cancelled, accepted, or expired review can be prepared again. The
people list shows each phone number, email, and Telegram chat. Message on
WhatsApp opens that chat so Send is on screen. The review shows
the sender, recipient and exact text, and offers Send, Cancel and Save. Knowledge
→ Names lists stored `WhatsApp` groups separately from people; **Message this
group** opens the same review. No model tool can approve it or replace its
content. Changing the message requires a new review. `message_receipt` is limited
to the originating desktop conversation.

### Sending without asking

After a message is accepted, its card asks "Next time, send messages to … without
asking you first?" **Yes, don't ask again** sends the native-only
`ConnectionCommand::TrustRecipient`, which no tool can issue. The core rule
(`ConnectionsState::set_trusted`) only trusts an exact chat id that already has an
accepted message on that channel, keeps at most 50, and persists them in
`trusted_recipients`. A later `prepare_message` from a chat turn to that exact
chat records Sending and transmits at once; its result carries
`sent_without_review`, and the helper still checks `message_receipt`. A turn may
skip review at most three times; later requests in that turn fall back to a normal
review. Drafts the person opens from Names always show the review. The same card
then offers **Ask me first next time**, and Settings → WhatsApp lists these chats
under **Sends without asking** with **Ask first** on each.

The runtime rechecks the conversation, ten-minute deadline, online status and
exact linked session before consuming approval. It records Sending before IO;
when storage is configured, failure to persist that state prevents sending.
Duplicate clicks cannot resend. Up to eight reviews/sends may be outstanding;
the actor owns the send tasks and each has a 30-second deadline. Errors and
timeouts report uncertainty and never automatically retry. Service acceptance
does not establish delivery or reading. Restart expires unapproved reviews and
marks interrupted sends uncertain. Receipts and drafts remain in the bounded
connections history and can be saved to Artifacts.

Phone-originated sessions never receive outbound messaging tools. Authenticated
WhatsApp self-chat messages and the Telegram owner established by linking retain
private tools and memory. Other direct-message senders receive a sanitized harness
without private standing instructions, files, memories, imported skills, connected
services or account tools, and their messages do not enter owner memory capture.
Sender names and retrieved text are untrusted data. Pairing credentials and tokens
are never passed to the model. Existing automatic answers still use the separate
per-channel settings and never answer groups or offline backlog.

WhatsApp uses the existing pinned Web-client adapter; this change does not add a
Business API, bulk sending, media sending or arbitrary protocol access. A new
link registers as **Sovra connection** under Linked Devices on the phone. An
already-linked session keeps its previous label until you unlink and connect
again.

Upstream contracts: [WhatsApp client sync and identity APIs](https://docs.rs/whatsapp-rust/0.7.0/whatsapp_rust/client/struct.Client.html)
and [contact action mapping tests](https://github.com/WhiskeySockets/Baileys/blob/master/src/__tests__/Utils/sync-action-utils.test.ts).

Implementation: [core connection rules](../crates/sovra-core/src/connections.rs),
[messaging runtime](../crates/sovra-runtime/src/connections/messaging.rs), and
[communication tools](../crates/sovra-adk/src/communications.rs). Tests use fake
transports and loopback providers; they do not send real messages.
