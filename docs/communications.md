# Messaging from chat

How WhatsApp, Telegram, and sending a message from the desktop chat work, including
who is answered and what stays private.

## Connect a messaging account

WhatsApp and Telegram are the only messaging channels.

For WhatsApp, open **Connections** and choose **Connect WhatsApp**. On your phone, open
WhatsApp → Settings (or ⋮) → **Linked devices** → **Link a device** and scan the QR code.
If you cannot scan, use **Can't scan? Link with your phone number**, enter the number,
and choose **Get a code**. On the phone, choose “Link with phone number instead” and type
the code shown here. Wait until the card says **Connected**. A dropped link says
**Reconnecting…**; choose **Reconnect** when it asks you to try again.
This uses a WhatsApp Web client adapter, not the WhatsApp Business API.
**Unlink WhatsApp** removes the link.

For Telegram, open the Telegram card on **Connections**. Create a bot through `@BotFather`
using `/newbot`, paste its token, and choose **Connect Telegram**. Open that bot, press
Start, and send the eight-digit code shown on the card. The code works for about ten
minutes and a few tries; if it changes here, send the new one. Keep the token and the
code private. The bot is not a login to your normal Telegram user account.
**Disconnect Telegram** removes it.

WhatsApp starts by answering only your own chat (“Message yourself”). Telegram starts
by answering only you, not other people who find the bot. Each card can turn automatic
replies off, or allow other direct chats. Sovra must be running to answer. Groups are
never answered. Messages that waited while the link was down are kept and not answered.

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
a sent message. Check the resulting receipt. Acceptance by the service does not
prove that the recipient received or read it. If their device later has the
message, the card says **Delivered to their device**. That still does not mean
they read it. Timed messages use [Schedules](schedules.md)
and are authorized when the schedule is created.

On a paired phone, open the same conversation to see **Send** and **Cancel**.
After ten minutes or a restart, choose **Review again** on the computer or
open **Expired drafts** on the phone first. This creates a fresh review for the
same address and text, even for a trusted chat. Check the current sender and
recipient before pressing **Send**. If the service is offline, reconnect it in
Settings on the computer and try **Review again**. Check the desktop receipt
before retrying a send if the phone lost its connection.

## Tool and recipient rules

The desktop orchestrator offers `CommunicationsAgent` when a messaging adapter is
available. Its tools reach the existing connections actor through a core port
bound to the desktop conversation. Normal chat and attachment turns both carry
the port; other specialists cannot acquire it by supplying a session id. The
Google helper receives the actual connected Google tools through the same
capability-provider registry, preserving that integration's draft-only email API.

`messaging_status`, `list_recent_chats`, and `read_recent_messages` inspect current
connection state and the bounded local recent-message snapshot. This is not a
complete phone-history API. `find_people` looks through every saved person. A
name or any part of a name matches (so "dad" finds Dad, and "Hall" finds Aiden
Hall). Several words that match nobody fall back to the longest word, so "my
dad" still finds Dad. A family word that finds nobody tries its everyday
relatives, so "father" finds a card saved as Dad. Each match includes `person:<id>`. An empty question
returns how many people are saved and does not list everyone. The same phone
number or the
same email joins one person. A shared first name never does. After `WhatsApp` is
linked and online, the people list keeps every one-to-one contact and chat the
phone names: saved address-book rows, chats that were never saved, the name
shown on that chat, and chats that are pinned, archived, muted, or marked read.
A hidden-id chat is kept when that same sync includes its phone number. A phone
number is never invented when WhatsApp does not provide one. Groups the linked
account is in stay on the group list, with a stable group id and subject, as
soon as the live session can list them. A new link asks the phone for the full
chat backfill (365 days, including chats it can fetch later) while Linked
Devices still says "Sovra connection". A computer that was already linked asks
again for its contact and chat lists the next time it connects. Saved versions
of those lists are set back to the start so the lists are sent again, and the
link itself is kept. Older message history is only offered when you unlink and
connect again. Message bodies are
not downloaded. There is no separate address-book download. An empty or failed
refresh does not invent people or groups and does not erase anyone already
saved. Deleting a chat drops that chat only. Removing a contact on the phone
drops that number. Status updates, broadcast lists, and newsletters are not
stored. A group is a chat, not a person: group participants are not turned into
saved people.

`prepare_message` accepts `me`, an exact recent chat id, an explicit international
`WhatsApp` number, one saved person's full name, `person:<id>` from a card the
person chose, a unique stored `WhatsApp` group subject, or that group's exact id
(`…@g.us`). More than one matching person or group is refused so the helper asks.
A phone number that is not a `WhatsApp` handle is not used as a `WhatsApp`
recipient. Telegram still needs a chat that has already written to the bot, or a
chat added on that person. Sovra does not download a Telegram address book.
`list_recent_chats` also returns stored `WhatsApp` groups, and `find_people`
returns every `whatsapp_groups` entry whose subject contains every word asked
for (an empty question returns none), so "message the school group" finds the
exact group id. The reply says how many people were searched. A group review shows its subject and "WhatsApp group" rather than
the raw id. Looking up people is a safe read. Preparing a message stays ordered and does not send. Groups are never
answered automatically.

A confirmed timed WhatsApp or Telegram text is a schedule job with
`send_channel`, `send_recipient`, and `send_text`. Consent is the create step
(who, which app, exact wording, when). From chat, `send_recipient` is `me`,
`person:<id>` from `find_people`, or a name that matches exactly one saved person.
That name is stored as the person's id. A phone number, chat id, or group id is
refused, because nothing reviews the message again when it is due. If several
people match, the job is refused and their names are shown. A name that matches
nobody is refused at create, after the whole saved list has been searched, so
the job cannot fail only when it is due. Several exact messages use `send_texts`
(from 2 to 100) instead of `send_text`. They take turns, one each time the job
runs, then repeat. `send_texts_once` sends each once and then stops. Use `me` or
`person:<id>` for those jobs: resolving a name keeps only the first message.
A WhatsApp search job uses `search_query` and no `send_text`. One saved person
gets one new finding each run. One stored group, named uniquely or by its exact
id, gets one short summary. Telegram is not used for that search.
`every 10 minutes for 1 hour` is one
job that is due when it is saved, then every 10 minutes, and it does not send
at 60 minutes or later. When that job fires, the runtime transmits on the same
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
→ People lists stored `WhatsApp` groups separately from people; **Message this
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
review. Drafts the person opens from People always show the review. The same card
then offers **Ask me first next time**. The WhatsApp card on **Connections** lists
these chats, including Telegram, under **Sends without asking**, with **Ask first**
on each.

The runtime rechecks the conversation, ten-minute deadline, online status and
exact linked session before consuming approval. It records Sending before IO;
when storage is configured, failure to persist that state prevents sending.
Duplicate clicks cannot resend. Up to eight reviews/sends may be outstanding;
the actor owns the send tasks and each has a 30-second deadline. Errors and
timeouts report uncertainty and never automatically retry. Service acceptance
does not establish delivery or reading. Restart expires unapproved reviews and
marks interrupted sends uncertain. Receipts and drafts remain in the bounded
connections history and can be saved to Artifacts.

Incoming WhatsApp and Telegram sessions never receive outbound messaging tools. Authenticated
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

Implementation: [core connection rules](../crates/sovra-core/src/connections.rs),
[messaging runtime](../crates/sovra-runtime/src/connections/messaging.rs), and
[communication tools](../crates/sovra-adk/src/communications.rs). Tests use fake
transports and loopback providers; they do not send real messages.
