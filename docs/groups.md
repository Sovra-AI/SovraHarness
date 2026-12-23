# Groups of people and computers

A **Sovra group** links people and their computers. Use it to share a shopping
list with family, keep a team up to date or ask a question about something
someone saved. Choose who gets each note. You can also share documents,
helpers, skills and schedules, or borrow another computer's AI.

Type `/groups` or `group` in Chat and press Enter to see your Sovra groups
and all eight pages right in Chat. **Open Groups** opens the Groups tab, and
**Open** beside any of the eight pages takes you straight to that page (you can
also run `/groups people` or another page shortcut directly). Opening a page
never sends a note or invitation.

If you mean a [WhatsApp group](communications.md), name WhatsApp in your
request. Sovra keeps messaging chats separate from Groups. A
[team](teams-and-artifacts.md) is a set of AI helpers inside one chat.

## Start or join

1. Open **Groups**. A computer can be in several groups at once, such as a
   family and a team at work. Each keeps its own people, notes, invites,
   history and choices. A note shared in one group is not copied into another.
2. Choose **Start a new group**, then enter the group name, your name, and the
   name of this computer. Alternatively choose **Join a group** and paste an
   invitation link or enter the same-room code. A pasted link says which group
   it is for, who sent it and how long it still works before you press
   **Join the group**.
3. Someone has to let the new computer in: the inviting computer, or, while it
   is off, any other admin's computer that is on (see
   [Letting people in while you're away](#letting-people-in-while-youre-away)).
   If none of them answers, the joining computer shows **⏳ Still trying to
   reach them** and **Tried once so far. Sovra tries again every few seconds.**
   Later tries say **Tried N times so far.** The waits between tries are 3
   seconds, then 5, then 10, then 20 seconds,
   and 20 seconds again, until the link runs out. It joins by itself when one
   of them answers. **Stop trying** ends it.
   Same-room pairing asks both people to compare the four pictures and the
   numbers, then press **Yes, they match** on both screens.
4. Your group's name, your role and the number of people and computers appear
   at the top. A new group opens on **Invite someone**. Once other people join,
   **Shared notes** is the usual starting point. **Groups help** explains the choices and shows **Getting started** while there are still steps to take.

Choose **Show steps** next to the task name for instructions. **More…** reveals
**Shared helpers**, **Borrow an AI**, **Smaller circles** and **History**.

If discovery cannot start, choose **Create invite link** instead of a code.
If both computers are on the same Wi-Fi but the code cannot find the
other computer, ask the admin for a private invitation link. Select
**Invite link** in the same form and paste it. This uses the connection
information in the link, so multicast discovery is unnecessary. The computers
still need a working direct connection or a permitted relay. A blocked
hotspot may prevent direct traffic as well as discovery.

An admin can create an invitation link under **Invite someone**, after typing
the person's name and choosing what they can do (**Member** unless changed; see
[Who can do what](#who-can-do-what)). It is copied
for sharing privately and also shown as a QR code. The person can be anywhere
with an internet connection. Links are single-use and expire after seven days.
**Invites waiting to be used** lists every link nobody has used yet, with
**Copy link again** and **Cancel invite**; cancelling stops the link at once.
Unused invites are kept across restarts of the inviting computer. Same-room
codes allow one attempt within two minutes and are not kept.
**Add another of my own computers** associates another computer with your identity.
An invite needs the person's name, and joining needs a name for the computer;
a missing name is asked for before anything is sent, and a join that fails
does not use up the link.

A link starts with `sovra://join/`. Letter case and spaces around it are
ignored. A link made by a newer Sovra asks you to update this computer, instead
of calling the link damaged. A link longer than 2,048 characters is shortened
until it fits, in this order: direct addresses beyond the first four, then the
other admin computers one at a time, then the remaining direct addresses down
to one (or none, when a relay is known and the inviter can be found that way).
If the names alone still do not fit, no link is made: shorten the group's name
or your name and try again.

A link is a key to your group for whoever holds it, until it is used,
cancelled or seven days old. Send it privately, and cancel it if it went to
the wrong person. Everyone who joins appears under **People**.

### Letting people in while you're away

Each admin computer hands the invites it makes to the group's other admin
computers, over the group's encrypted connection, and a link names up to three
of them (the ones heard from most recently). When the inviting computer does
not answer, the joining computer asks those instead.

- Only admins hold another admin's invite. An admin can make an invite anyway,
  so holding one gives nothing new; a member's computer never holds an invite's
  secret. If either side stops being an admin, the held invites are dropped.
- An admin computer uses a held invite only while the computer that made it is
  away: not heard from in the last minute, or it just failed to answer. While
  the inviter is online it lets the person in itself.
- The joining computer proves it holds the invite to whichever computer it
  asks; the proof is bound to that computer, so it cannot be replayed to
  another one.
- After letting someone in, the computer tells every admin the invite was
  spent. An admin computer that was off hears it as soon as it next speaks to
  that computer. **Cancel invite** on the inviting computer stops the link on
  every admin computer that has heard from it since.
- **Invites waiting to be used** lists only this computer's own invites.

If two admin computers both cannot reach the inviter, each can admit the same
link until it hears that the other has already spent it. There is no fixed
wait for that notice. Cancel a link that went to the wrong person.

## Share a project

Open a [project](projects.md#share-it-with-a-group), press **Share** and
choose the group. This leaves the group on the Groups page unchanged. You
can send to everyone who can read that group or just one person. A viewer
can receive a copy and needs permission from an admin to send one.

Review the project's name, instructions, active notes and file names. Tick
the board, saved work and any chats to include them as text. Meeting notes,
reminder settings, files and coding links stay on your computer. Review any
meeting titles and actions in the cards you include. Press **See what they get**, review the
audience and text and press **Share this copy**. Recipients can keep the
text as a note using **Projects → Shared with you → Add to my projects**.
Use **Shared** in the original project to update or withdraw each group's
copy separately.

## Who can do what

| Role | Can do |
| --- | --- |
| **Admin** | Everything a member can, and invite and remove people and change what they can do. |
| **Member** | Read what the group shares and add their own notes. |
| **Viewer** | Read what the group shares, but not add, agree with or correct anything. |
| **Contributor** | Add notes for the group, but not read what the group or its circles share, except things shared just with them. |

An admin chooses the role when inviting, and changes it under the person's name
on **People**. A role is part of the signed membership history, so every
computer applies the same rules:

- The knowledge fold refuses additions (notes, documents, helpers, "I agree"
  and corrections) from a Viewer.
- A Contributor's computer is never given the keys or the history of the whole
  group or of a circle. To add something it makes a key of its own, gives it to
  the readers' computers and its own person's computers, and seals with it.
  Readers never use a key that anyone who can't read handed out, so nothing
  the readers share is readable on a contributor's computer. Two-person shares
  with a contributor are readable by them.
- Changing someone to Viewer or Contributor does not remove what their
  computer already received. Making someone a Contributor retires the keys they
  held, so later shares use a fresh one.

## Across the internet

Group computers do not need to be on the same network. Under the group's name
the page shows how this computer is connected:

| Words on the screen | Meaning |
| --- | --- |
| **Works anywhere with internet** | Other computers can find this one from any network. |
| **Getting connected…** | Sovra started less than about twenty seconds ago and is still reaching its relay. |
| **No internet right now** | The relay cannot be reached. Sovra keeps trying. Shares are saved and sent later. |
| **Same network only** | Sovra was started with `SOVRA_GROUP_REACH=local`. |

**Connection details → Relay settings…** shows which relay this computer uses
and has **Use my own relay**: paste the address of a relay you run
(`packaging/relay`), such as `https://relay.example.com`, and press **Use this
relay**. The card reads **Using Sovra's standard relays (run by n0). Nothing
to set up.** or **Using your own relay:** followed by the saved address. The
address must be `https://`, at most 256 characters, and must not contain a
name, a password, a query or a fragment. `relay.example.com` alone is read as
`https://relay.example.com/`. The saved form always ends with `/`. The choice
is per computer, kept in `groups/network.json`, applied without a restart and
used from every later start. **Use the standard relays again** goes back.
Computers in one group can use different relays, because every link and
address names the relay its computer uses. A computer started with
`SOVRA_GROUP_REACH=local` uses no relay. The status card says **Same network
only**, and **Relay settings…** hides the address form and says **This
computer was started in same-network mode, so it doesn't use a relay at all.**

The status shows how many other computers are online. Press **Check now** to
look for updates, or open **Connection details** to see when this computer
last caught up. Under **People** a computer
heard from in the last minute shows **Online now · direct connection** or
**Online now · connected through a relay (still private, a little slower)**.
One not heard from in that minute shows when it was last seen, then **it will
catch up when it's back online**. A computer that is away catches up when it
is next online; nothing needs to be sent again.

Computers first reach each other through a relay and move to a direct
connection when their routers allow it. Some networks never allow it, and
those stay on the relay. Either way the traffic is encrypted between the two
computers; a relay passes it along and cannot read it. Each computer keeps one
connection open to every other online computer and reuses it.

A relayed connection is slow. A relay passes only tens of kilobytes a second
and can rate-limit. Through n0's public relay with no direct path, a note
arrived in under a second and a 435 KB document (the letter used by the
two-network check) in about twelve seconds, about 46 KB a second. In one run of
five the relayed connection dropped and the document arrived after 44 seconds,
on the next catch-up. A direct connection has no such limit. The same check,
run between two network namespaces on one machine, each leaving through a
different home router, took the same time and stayed relayed because both
routers share one public address. These times are one measurement, not a
promise.

## Several groups

With several groups, press **Switch group** under the current group's name.
The list shows each group's name, size and any new items, such as **Family ·
4 people · 2 new**. Pick a name to open it. **Start or join** shows the setup
choices without leaving any group. You can pick a group there to go back.

While Sovra is running, each group keeps its own note draft and audience,
question and invitation details when you switch. Check the group name and
recipient before sharing. Other groups keep receiving updates in the background.
Sovra opens on the last group you viewed.

Leaving a group leaves only that one. A link to a group this computer is
already in is refused here, before it is used: **This computer is already in
that group.** Each further group is stored as `group-<32 hex digits>.json`.
If that new file cannot be created, Sovra says **This computer can only be in
one group. Leave it first.** Asking the group, lending or borrowing an AI and
training with the group act on the group on screen (or the first one while
another is being started); helpers read the shared notes and documents of
every group.

## Share work

- In a chat, press **Share with <group>** under a reply, or beside something
  you wrote. With several groups the button is **Share with a group** and
  opens the list. The message goes to everyone in that group and the button
  becomes **✓ Shared with <group>**; if it could not be shared, the reason is
  shown there. A message of at most 2,000 characters becomes a shared note.
  A longer one becomes a shared document titled with its first line, cut to
  59 characters plus an ellipsis when that line is longer than 60.

- In **Shared notes**, type a note or choose **Meeting** or **Shopping list**
  to fill the empty box. Edit the words, choose **Everyone**, a person or a
  smaller circle, then press **Share**. Wait for confirmation. If sharing
  fails, your draft stays available. **Write another note** clears a confirmed draft.
- **✏️ Correct** under a note opens its words in place. **Save correction**
  shares the right words as a correction (`GroupCommand::Correct`): everyone sees
  the new note and helpers stop using the old one, which stays in history. On a
  note marked **People disagree — both are shown**, one correction replaces
  every version in the disagreement. The words stay in the box until the
  corrected note is seen saved. Anyone who can add may correct; a correction
  does not change the date a note is about (`valid_at` stays unset).
- In **Knowledge** or **Artifacts**, use the sharing action on the selected item.
  Review the audience. Others can use **Keep a copy** for shared artifacts.
- On **Shared helpers**, read the words first, then press **Use this helper**,
  **Use this skill** or **Add to my schedules**. That makes a copy on this
  computer. A shared helper never brings tools. A shared skill leaves any tools
  it asks for behind, so this computer grants them. A shared schedule does not
  run, and does not send messages, until it is copied.
- **Smaller circles** lets admins choose a subset of members. The code calls these
  departments. Only members of that circle receive its new encrypted records.

Sharing a newer version tells the group **Shared changes with the original
audience. Their computers receive this version when they connect.** Offline
computers receive changes on reconnect. **Stop sharing with everyone** on a
note, and **Stop sharing** on a shared helper, take effect at once. Deleting a
note asks first (**Delete for everyone…**, then **Yes, delete it from every
computer**). **Stop sharing** on a shared artifact asks for a second click,
which reads **Click again to stop sharing**. The list changes when the saved
result comes back. Copies already kept separately are not recalled.
Private chat history and files are not automatically copied to Shared notes.

## Ask the group or borrow an AI

Open **Ask the group**. Type a question or choose **Meeting time** or
**Contact** to fill the empty box. Edit the question before you press
**Ask my group** to send it to participating computers. **Answer questions
from my group** lets this computer answer from its memory; **Ask the group while
I chat** permits asking during chat. Both switches start off. Questions answered
by this computer are visible in the group history/requests views.

**Borrow an AI** is where this computer's own choices live, under **Your
choices for this computer**. **Help the group train**, **Lend this computer's
AI** and **Borrow an AI when this computer has none** each start off.
**Lend this computer's AI** lets other computers use this one's chat model;
the cost stays on this computer's AI account, and it does not open this
computer's files or memories. **Borrow an AI when this computer has none**
hands a chat to a computer that is lending, and only when this computer has
neither a selected model nor a Gemini key. The helping computer receives the
conversation text and answers without its private tools. Embedding and
indexing jobs are not handed off. Both computers must be online. A job is at
most 256 KiB of text and 64 turns; one computer may send another at most 6
jobs a minute. The helper stops a job after 120 seconds and keeps the latest
30 jobs for its owner to review. Stopping the chat asks the helper to stop at
once. If the helper disappears before it has said anything, the job is tried
on up to three further computers. Once words have arrived, a later failure is
reported and is not started again.

## People, leaving, and history

**People** lists members, roles, computers, and presence. A group of more than
eight people gets a **Find a person** box, and the list shows twenty people at
a time (**Show N more**). **Shared notes** gets a **Search the notes** box above
eight notes and shows twenty at a time the same way.
Admins choose each
person's role under their name (see [Who can do what](#who-can-do-what)) or
remove people/computers after confirmation. The last admin cannot
leave other people without an admin: appoint another first. If you are alone,
leaving ends the group. Leaving removes all computers belonging to your person.

Removed computers stop receiving new group data after applying the updated
membership. This cannot erase copies they retained elsewhere. **History** shows
signed records of sharing and federated memory access. Records contain content
hashes rather than the shared words. Checked peer copies and witness signatures
help expose conflicting histories; they do not prove that shared claims are true.
See [Audit internals](swarm.md).

## Words

| Word on the screen | What the code calls it | Meaning |
| --- | --- | --- |
| Group | `GroupId` | One set of people and their computers. |
| Person | `PersonId` | A human. Several computers can belong to one person. |
| Computer | `DeviceId` | One install of Sovra. Its network identity and its signing key are the same public key. |
| Admin, Member, Viewer, Contributor | `Role` | What the roster currently allows. See [Who can do what](#who-can-do-what). |
| Shared detail | `SharedDetail` | One paragraph someone chose to share, plus its history. |
| Team | `sovra_core::teams` | AI helpers in a chat. Unrelated to this roster. |
| WhatsApp group | `SyncedGroup` | A messaging chat. `ConnectionEvent::GroupsChanged` updates that address book. An empty snapshot does not wipe saved people. It does not create or update a Groups roster. |

## Where a group's data lives

The composition root in `crates/sovra-app/src/main.rs` decides this once at
startup.

| Piece | Where | What happens if it fails |
| --- | --- | --- |
| Device secret | Credential entry `group-device-key`, 32 raw bytes stored as hex | Groups are not started. Release builds use the OS keychain. A debug build launched with `SOVRA_DEV=1` (`cargo xtask dev`) uses `dev-credentials/` in app data, owner-only on Unix. |
| Group record | `<app data>/groups/group.json` for the first group, `group-<32 hex digits>.json` beside it for each further one | A missing file is an empty record. A file that cannot be read is logged and left unchanged: that group does not start, and nothing is written over it. Opening Groups or pressing **Check now** reads it again. The file of a group that was left is deleted. |
| Outstanding invites | `invites` in that group's own file: `<app data>/groups/group.json` for the first group, and `group-<32 hex digits>.json` for each further one. Each invite keeps its 128-bit secret until used, cancelled or expired | The file is owner-only on Unix. Anyone who can read it can use an unused invite. Leaving the group removes them. Same-room codes stay in memory only. |
| Own relay | `<app data>/groups/network.json` | Missing or unreadable means the standard relays. Re-checked when read. |
| Reach | `SOVRA_GROUP_REACH` | `local` is direct connections only. `relay` never connects directly. Any other value, including unset, is Internet reach. Read at launch. See [configuration](configuration.md). |

App data paths are in [configuration](configuration.md). On Linux the usual
root is `$XDG_DATA_HOME/sovraharness` or `~/.local/share/sovraharness`.

A new shared note, artifact or helper is saved before it is published to peers
or exposed to helper recall. If saving fails, the attempted share, new key grants
and audit entry are rolled back and an error asks you to retry.

`group.json` is rewritten as a whole. The mesh store writes
`group.json.<process id>.<save number>.tmp` with mode `0600` on Unix, syncs it,
then renames it over the record and syncs the folder, so a crash mid-write
does not leave a half record. Each save uses its own temporary name, so two
saves do not write the same unfinished file. Copying
`groups/` without the credential entry does not move the computer's identity:
the secret never sits in that JSON file.

The record (`GroupRecord`) holds this computer's person id, person name and
computer name, the group id, the full membership log, the full knowledge log,
the last address learned for each peer, when this group was last on screen
(`shown_at`), unused invites, whether this computer answers and asks the
group's memories (`federated`), whether it lends or borrows chat
(`work`), the remembered **Help the group train** switch (`help_train`), this
computer's audit history and the copies and witness marks it keeps, and the
lane keys it holds, each sealed to its own device key. `training_help` is
still in the file from the first training release and nothing reads it: a run
shared with the group is never saved. A computer's address is only accepted
from that computer itself.

If the credential store cannot keep the device key, the Groups page says so
(`GroupEvent::Unavailable(GroupProblem::NoKeychain)`): Sovra keeps the key in
the computer's own password store, which isn't available, and **Try again**
starts Groups once it is unlocked or turned on. If the network endpoint cannot
bind, it says to check the internet (`NoNetwork`). Each **Try again** (a
**Load**) reads the credential store and binds again, so no restart is needed.
Other commands meanwhile are answered with the same problem. A session started
without Groups says "Groups aren't available in this session." Nothing saved is
touched in either case.

## Protocol and authorization

The UI sends `Command::Group` and folds `Event::Group` updates. Runtime tasks own
storage, synchronization, cancellation, and peer requests. Core folds signed
membership and knowledge operation histories; the mesh adapter supplies crypto,
network transport, and storage. Peer identities are device public keys.

The membership fold resolves roles, removals, concurrent changes, and conflicting
histories. Group, two-person, and department spaces have separate lane keys.
Membership changes rotate keys for subsequent records. Key rotation does not
retract plaintext or keys already held by a former member. A member can hand
out a sealed copy of a key that does not open. Each computer keeps up to eight
sealed copies of one key for itself (one from each computer that granted it)
and tries them until one opens, so a bad copy does not hide an honest one.

Shared evidence is attributed to its author and treated as untrusted data by
helpers. Sharing does not grant terminal permission, arbitrary tools, or control
of another computer. Domain rules and exact wire limits are in the source map
below; the public UI exposes only the controls described in this guide.

## Train together

A group's computers can train a built-in Starter, Small or Medium model
together. Those are the sizes whose work packet and model update each fit in
one group message (at most one million parameters). Large trains on this
computer only; a finished Large model can still be given to the group with
**Share with my group** on **Your models**. **Teach a real AI model** stays on
this computer and is not sent to the group. The full steps are in the
[Training guide](training.md#train-with-your-group); this section covers the
group's side.

- **Starting a shared run.** On **Training**, the person who owns the run
  leaves **Train with my group** on and presses **Start training**. That choice
  is made for each run and is never saved: after a restart, nothing is shared
  until a run is started with the group again.
- **Helping.** On **Groups → Borrow an AI**, under **Your choices for this
  computer**, **Help the group train** lets this computer help a run a group
  member started with the group. It is off until you turn it on and it is
  remembered across restarts. With it on, this computer helps by itself only
  while it is idle: not training its own model, not holding a run it started
  with the group (including a paused one), not already helping, not writing a
  model trial, not teaching a real model, and not in the middle of a chat
  answer. Help starts only after another computer in this session has said it
  is running a shared run. **Stop helping** on the Training page stops until Sovra restarts or the
  switch is turned off and on again.
- **Receiving the model.** Every current member's computer receives a finished
  model from a run that was started with the group, and a model someone shared
  with **Share with my group**, whether or not **Help the group train** is on.
  **Teach a real AI model** is not delivered this way. Computers that were
  away fetch a shared model when they are next online. A received file is
  checked against its fingerprint before it is kept, and it is never run as a
  program.
- **What it does not unlock.** Joining a group, **Answer questions from my
  group** and lending this computer's AI do not start training, send training
  text or make this computer help. The helper switch does not expose a run
  that was started without the group.
- **Membership is checked both ways.** Each training request is checked
  against the current member list before it is sent and before it is answered.
  A removed computer is refused and stops helping without being told to.

The owner sends helpers short pieces of the chosen text with the current
model, over the group's encrypted connection. Helpers can read those pieces.
Training messages are not sealed with the group's space keys, and they are not
written to the group's signed history. See
[Training: privacy and consent](training.md#privacy-and-consent).

Computers on Sovra 0.5.0 cannot receive models and can help only a Starter run
on its recommended settings. Use the same Sovra version across the group.

## Network

`sovra-mesh` is the only crate that names iroh. `Mesh::bind` builds an
endpoint with ALPN `sovra/group/1`.

| Reach | How it is selected | Behaviour |
| --- | --- | --- |
| Internet | Default. Unset, or any `SOVRA_GROUP_REACH` other than `local` and `relay`. | iroh preset `N0`: discovery and n0's public relays, or only the relay chosen under **Relay settings…** (`Mesh::bind_with_relay`, switched live through `GroupTransport::use_relay`). Encrypted traffic may pass through a relay. |
| Local only | `SOVRA_GROUP_REACH=local` before each participating app starts. | iroh preset `Minimal`: direct connections, no relays, no address lookup. |
| Relay only | `SOVRA_GROUP_REACH=relay`. | Internet reach with the IP transports removed, so every packet crosses a relay. For checking a group on a network that blocks direct connections. |

A link embeds the endpoint's current relay URL. It carries this computer's IP
addresses only when no relay is known (local reach, or no internet), so a link
sent over the internet is short and does not list home-network addresses; a
computer nearby still reaches a direct path after connecting through the relay.
Making or re-copying a link waits up to three seconds for the relay first, so a
link made straight after launch is not same-network only; the joining computer
also looks the inviter up by key. Requests to one computer share one pooled
QUIC connection, which is what lets a relayed connection move to a direct
path. Each request has its own stream and is answered on its own task, so a
small question does not wait behind a large document, and a request the
runtime stops waiting for does not disturb the others. A connection that
closes is dialled again by the next request. A connection carries requests
both ways, so two computers share one whoever opened it; when a computer
restarts without a goodbye, its first message arrives on a new connection and
the other side answers on that one instead of dialling the address it had,
which can hang for about thirty seconds. Computers on `sovra/group/1` still
use one connection each way. Catching up runs with every computer at once, in rounds of
at most 1 MiB of shared items, and allows five minutes per exchange. Each round
starts with a short question (`PeerRequest::SyncCheck`: a count and a hash of
the membership history and of each lane's items); when both computers hold the
same, nothing else is sent. Only when they differ does the asker send the list
of everything it holds (`PeerRequest::Sync`). A computer on a Sovra from before
the short question cannot read it and answers "malformed"; it is then sent the
full list, as before, and asked the short question again an hour later. Frames are
deflated when both computers offer `sovra/group/2`; a computer that only knows
`sovra/group/1` is still served plain JSON. An item already on its way to a
computer is not sent to it a second time by a catch-up that starts meanwhile.
While that push is still going, the short catch-up question answers that the
two computers differ, and the full exchange that follows leaves the item out.
Hole punching and relay fallback are iroh's, on the
Internet preset.

Anyone who knows a computer's device key can connect to it (the key is in
every invitation and announced on the local network), so `sovra-mesh` limits
what a connection can make this computer hold before it knows who is asking
(`Limits` in `crates/sovra-mesh/src/lib.rs`):

| Limit | Value |
| --- | --- |
| Incoming connections at once | 256; further ones are refused when they arrive. |
| Requests at once on one connection | 16 two-way streams; further requests wait, they are not refused. |
| Time for a request to arrive | 60 seconds plus 60 seconds for each MiB already received. A stream that stalls or trickles is reset. |
| Requests still arriving or being unpacked, all connections together | 128 MiB (16 messages of the 8 MiB maximum); beyond it a stream is reset and the sender may try again. |
| A computer no group here knows (`PeerHandler::knows`) | Its requests are read one at a time and only up to 64 KiB, on the wire and unpacked. That is enough to ask to join, which is all such a computer may do. |

One-way streams are left at iroh's default because iroh-gossip, on the same
endpoint, uses them. Deflating a message of 256 KiB or more, and unpacking a message that large
(or a deflated frame of 64 KiB or more), runs on the runtime's blocking threads
(`GroupTransport::offload_with`), not on an async worker, so other group
traffic does not wait behind it. Smaller messages are still deflated when both
computers offer `sovra/group/2`; they are packed on the task that sends them.

There is no Sovra server in the path, and there is no promise that packets
stay on the local network unless every participant was launched with `local`.

## Limits of this foundation

Shipped today: several groups per computer, signed membership, one-time seven-day
links with QR codes that survive a restart and can be cancelled, joining that
keeps trying until the inviting computer answers, connection status per
computer, same-room codes with the picture check, peer sync and
push in rounds, encrypted spaces with key rotation, two-person spaces, shared
details, memories, artifacts, helpers, skills and schedules, agreement,
withdraw, erase, helper recall of usable details and artifacts with
attribution, asking each other's memories, presence, and chat work handoff.

Current boundaries between protocol support and screen controls:

| Capability | State |
| --- | --- |
| Correcting a note's date | **Correct** replaces the words and sets `replaces`; it does not set `valid_at`. See the [roadmap](roadmap.md). |
| Joining when every admin computer is off | The joining computer keeps trying until one answers or the link runs out. |
| Handed-off answers | Streamed chat text only. Stopping the chat asks the helper to stop at once; the next progress check waits up to one second. If the helper disappears before it has said anything, the job is tried on up to three further computers. Once words have arrived, a later failure is reported and is not started again. No embedding or indexing jobs (another computer's vectors are not comparable), and no tools on the helping computer. A job is at most 256 KiB and 64 turns, at most 6 a minute to one computer, and the helper stops it after 120 seconds. |
| Same-room codes | Need both computers on one network (mDNS). No SPAKE2: one guess per code plus the picture check. |
| A second admin's extra signature to remove an admin | Not required. One admin's signature is enough. The last admin cannot be removed while other people remain, or demoted. |
| Production relays | Internet reach uses n0's public relays unless a computer chose its own under **Relay settings…**. Sovra operates no relays. `local` turns relays off. |

Removed computers stop receiving new operations once they are off the roster.
They keep whatever they already stored outside `group.json`. After they apply
the removal, their own group file is cleared.

## Implementation map

| Concern | Home |
| --- | --- |
| Ids, membership bodies, fold, knowledge fold, links, invites, SAS, screen state | `crates/sovra-core/src/group.rs` and the modules beside it |
| Commands the screen sends and the events it applies | `crates/sovra-core/src/group/session.rs` |
| QUIC messages and the `GroupStore` / `GroupTransport` ports | `crates/sovra-core/src/group/wire.rs` |
| iroh endpoint, Ed25519, `groups/group.json` | `crates/sovra-mesh/src/lib.rs`, `crates/sovra-mesh/src/store.rs` |
| Create, invite, join, admit, sync, broadcast, recall wrapper | `crates/sovra-runtime/src/groups.rs` |
| One worker per group, which group is on screen, routing requests by group | `Host` and `Router` in that file |
| Share from a chat message | `crates/sovra-ui/src/chat_share.rs`, `share_from_chat` in `crates/sovra-core/src/group/session.rs` |
| Device key and reach | `crates/sovra-app/src/main.rs` (`device_key`, `GROUP_DEVICE_KEY`, `group_services`) |
| Groups tab (layout) | `crates/sovra-ui/src/groups_view.rs` |
| Groups tab wording, pages and Getting started | `crates/sovra-core/src/group/guide.rs` |
| Spaces, lane keys, shared artifacts, templates, federated recall, work jobs | `crates/sovra-core/src/group/{space,lane_keys,shared_artifact,template,federated,work}.rs` |
| Sealing, nearby (mDNS) discovery | `crates/sovra-mesh/src/cipher.rs`, `crates/sovra-mesh/src/lib.rs` |
| Handing a turn to the group, answering without tools | `crates/sovra-adk/src/group_work.rs` |
| Two real runtimes over iroh (pairing by link and code, sharing, asking) | `crates/sovra-app/tests/two_computers.rs` |
| The same over n0's relays with no direct path | `two_computers_far_apart…` in that file, `#[ignore]`: needs the internet |
| One run split across two programs, for two machines or two networks | `far_network_inviter` and `far_network_joiner` in that file, `#[ignore]`: they meet through `SOVRA_FAR_DIR` |
| Helper instructions when group evidence is attached | `crates/sovra-adk/src/recall.rs` |
| Evidence caps | `crates/sovra-core/src/memory/recall.rs` (`GroupEvidence`, six items) |

Tests that lock the rules live next to the core modules (`group/tests.rs`),
in `crates/sovra-runtime/tests/groups.rs` (two runtimes, through `Client`),
in `crates/sovra-ui/tests/groups.rs` (the screen), and in
`crates/sovra-adk/src/recall.rs` (`group_guidance_arrives_with_shared_details`).


## Optional group verification

Run `cargo test -p sovra-core benchmark_group_history -- --ignored` to exercise
2,000 sequential shares (1,000 notes and 1,000 checklists of 1,120 bytes),
then rebuild that history three times. The fixture uses deterministic test
signatures and the production fold, including its signature/hash caches. It
asserts that all notes and artifacts survive without rejected or pending items.
This measures local CPU work, not disk persistence, Ed25519 or network delivery.

### Complete local network transfer

`cargo test -p sovra-mesh
notes_and_artifacts_cross_the_real_network_in_complete_signed_rounds` exercises
two real local iroh endpoints, real device signatures and bounded sync replies.
It transfers 20 Unicode notes and 20 checklists (lists) containing 9,600,000
bytes of source text, including quotes and line breaks that expand in JSON. It fetches
successive batches until every item arrives, verifies every signature and
compares the complete ordered content after each round. The operation chain is
valid; later requests advertise the hashes already received.

These fixtures exercise local CPU and network behavior, not public-relay
performance or a production service guarantee. Record the revision, workload,
machine, and build profile when measuring them.
