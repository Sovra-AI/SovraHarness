# Groups of people and computers

A **Sovra group** links people and their computers. Use it to share a shopping
list with family, keep a team up to date or ask a question about something
someone saved. Choose who gets each note. You can also share documents,
helpers, skills and schedules, or borrow another computer's AI.

Type `/groups` or `group` in Chat and press Enter to see your Sovra groups
and all nine pages right in Chat. **Open Groups** opens the Groups tab, and
**Open** beside any of the nine pages takes you straight to that page (you can
also run `/groups people` or another page shortcut directly). Opening a page
never sends a note or invitation.

If you mean a [WhatsApp group](communications.md), name WhatsApp in your
request. Sovra keeps messaging chats separate from Groups. A
[team](teams-and-artifacts.md) is a set of AI helpers inside one chat.

## Start or join

1. Open **Groups**. A computer can be in several groups at once, such as a
   family and a team at work. Each keeps its own people, notes, files,
   projects, invites, history and choices. A note shared in one group is not
   copied into another.
2. When you are not in a group yet, **Groups** shows three equal-height
   onboarding cards: **Sync My Computers** (a 1-click **Personal** group preset
   that skips asking your name and opens the **My Computer** invite modal right
   after creation), **Start a Group**, and **Join with Link or Code**. Your name
   and computer name are pre-filled with editable defaults (`Me`, `This computer`),
   with hints like `Linux Desktop or MacBook` so linked machines stay easy to
   tell apart. Alternatively paste a `sovra://join/` link or enter a 6-digit
   same-room code. A pasted link previews which group it is for, who sent it
   and how long it still works before you press **Join Group**.
3. Someone has to let the new computer in: the inviting computer, or, while it
   is off, any other admin's computer that is on (see
   [Letting people in while you're away](#letting-people-in-while-youre-away)).
   If none of them answers, the joining computer shows **⏳ Still trying to
   reach them** and retries automatically until the link expires. **Stop
   trying** cancels the attempt. Same-room 6-digit pairing uses a CPace PAKE
   key exchange bound to both peer keys and asks both screens to compare the
   four pictures and digits, then press **Yes, they match** (shown as a top
   banner even if you close the Invite modal).
4. Inside a group, the desktop workspace uses a **two-pane master-detail
   layout**: a persistent left **Group Rail** on wide windows (with unread
   count pills, consistent online counts including this computer such as
   `2 of 2 online`, and a non-destructive **+ Start or Join** modal that never
   drops the active group) beside three clean tabs: **Shared**, **People**, and
   **AI & Settings**. Smaller windows collapse the rail into a compact top pill
   switcher. The header shows the group name (with inline **Rename** for
   admins), your role, reachability, **Sync**, and **+ Invite**.

**+ Invite** opens a modal with three single-row modes: **Link & QR** (1-click
generate and auto-copy), **6-Digit Code** (CPace-protected same-room pairing
with inline emoji verification and **Copy code**), and **My Computer** (with
step-by-step instructions to link your second computer). Generated links and
codes stay scoped to their matching tab and clearly state who or what they are
for. Invites are single-use (deduplicated by `InviteId` during causal fold even
when two backup admins are online simultaneously) and expire after seven days.
Unused invites are kept in SQLite across restarts; **People → Pending invites**
lists them with **Copy link** and **Cancel**.

If nearby discovery cannot start, choose **Link & QR** instead of a code.
If both computers are on the same Wi-Fi but the code cannot find the
other computer, ask the admin for a private invitation link. Select
**Join with Link or Code** and paste it. This uses the connection
information in the link, so multicast discovery is unnecessary. The computers
still need a working direct connection or a permitted relay. A blocked
hotspot may prevent direct traffic as well as discovery.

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

If two admin computers both cannot reach the inviter, each admits a distinct
join only for its own redemption: `MembershipBody::AddPerson` and `AddDevice`
carry the single-use `InviteId`, and the membership fold rejects a second
redemption of the same `InviteId` unless it is an idempotent retry for the same
`(person, device)`.

## Exclusive Group Inbox & unified share sheet

All incoming group items — notes, encrypted binary files, documents/checklists,
live and snapshot projects, helpers, skills, and schedules — stay **exclusively
inside that group's `Shared` tab** until you explicitly save or join them
locally. `Artifacts` and `Projects` show only a subtle hint pointing to
**Groups → Shared** instead of auto-injecting unaccepted items.

- **Idempotent local imports:** Saving an artifact marks it **Saved ✓** (keeping
  source provenance), joining a project marks it **Joined ✓**, and adding a
  helper, skill, or schedule marks it **Added ✓**.
- **Unified `GroupShareSheet`:** Every desktop surface (`Chat`, `Projects`,
  `Artifacts`, `Memory`, `Team`, `Skills`, `Schedules`, and attached `Files`)
  offers **Share…**, opening one consistent sheet: pick any **Group**
  (read-only Viewer groups are disabled), pick any **Audience** (`Everyone`,
  any **Circle**, or any 1-on-1 person with live search and no truncation),
  adjust options (Note vs. Document for chat, Live Sync vs. Snapshot for
  projects), and track completion via `ShareRequestId`.
- **Sovra does not guess the group.** With more than one group, none is chosen
  when the sheet opens: it says **Choose a group first**, **Share** is off, and
  the audience and options appear once you choose. A group is chosen for you only
  when there is just one, when the project is already for it, or when a reply or
  something saved comes from a chat that uses it. Which group you looked at last,
  or shared with last, does not count. Choosing another group starts again with **Everyone in this
  group**: nobody you chose in the group before stays chosen.
- **Sharing says whose words something can hold.** An answer, something saved or a
  schedule that the AI wrote with what Family shares can hold Family's words. If you
  choose people who may not have seen that, the sheet says so above the button: "This
  was written with what Family shares. Work has not seen that." The button then reads
  **Share with Work anyway**. It stays your decision, and nothing goes before you
  press it. The same holds inside one group, when only some people there have seen
  what something was written with. A button that shares in one press opens the sheet
  first then. Sovra cannot say it for answers and saved work from before it kept this,
  or for a copy you saved from **Groups → Shared**. A phone shares a message's text as
  a note without saying it. When you send a copy of a project to other people in the
  same group, Sovra does not say that its description or tasks came from only some of
  that group; you see the whole text before you send it.
- **One press only with one group.** **Share with my group** on a helper or a
  skill, **Share with <group>** on something saved, and the quick share on a saved
  detail are there when you are in one group. With more, **Share…** asks which
  one. **Train with my group** and **Share with my group** on the **Training** page
  work the same way: with more than one group you choose it by name, and a run stays
  with its group. Changes to something a group already has go back to that group, and the
  button names it. In the sheet, changes go out as a new version only to the same
  people as before. Anyone else you choose gets a copy of their own.
- **A button is for the group on its page.** Invitations, roles, circles,
  **Correct**, **Stop sharing**, **Erase**, the AI and training switches and
  **Leave** name that group when you press them (`GroupCommand::In`), also when
  another group is on its way to the screen. With more than one group, Sovra does
  nothing with a command that names none and says so.
- **Sidebar badges:** **Groups** displays total unread items across all
  memberships, and **Models** hides its **Setup** badge whenever any joined
  group can answer chat turns.

## Share a project (live or snapshot)

Open a [project](projects.md#share-it-with-a-group) and press **Share** for a
one-time copy that you review first. To keep sharing what you change later, open
**•••** and press **Share a live copy…**. Choose the group and who in it gets the
project. A project that is for a group already opens on that one. Each person has a
different ID in each group, so if Sovra cannot tell who you are in the chosen group,
it sends nothing and says so.

**What will be sent** then lists exactly what goes out, and **See everything that
will be sent** shows every title:

| Sent | Only if you tick it | Never sent |
| --- | --- | --- |
| Name and instructions | Meetings, with their notes | Notes, files, chats, saved work and code |
| Tasks on the first board | Archived tasks | Reminders and your other boards |

Both ticks start off. They are remembered for that group and those people, and
later changes keep to them: a meeting you write next month stays here unless
**Meetings with their notes** is ticked. To change a tick, open **Share a live
copy…** again and choose the same people. Only what you ticked since is sent.
Unticking stops later changes; what the group has already stays there.

**What stays here.** A live copy goes on sending by itself, so chats and saved work are
never part of it, now or with a later change, whatever group's words they hold. To give
the group one of them, share it by itself or send a one-time copy, where you tick it.

**Where changes go.** Sovra writes down each place a project is shared with: the
group, the people in it, and the project's name there. A change goes to those
places and nowhere else, even if another group holds a project with the same name.

**A project is for one group at most.** What a group writes becomes part of the
project: its chats read it, and it would go out again with your next change. So a
project you shared live with Family, or added from Family, cannot be shared live with
Work, also after you stop sharing it. The share window says so as soon as you choose
Work, and **Send a one-time copy** takes you to the page where you read the exact
text before Work gets it. Before you share a project live for the first time, the
window tells you that it will be for that group only.

Sovra writes down the group when you share a project live or add one from a group. For
a project you added with an earlier version it looks the group up. If it cannot find
it, the project cannot be shared live, and you can still send a one-time copy.

**Several people in one group.** You can share a project with Anna and, separately,
with Bob. What you write goes to both. What Anna writes is for you, and does not go on
to Bob until you change that text yourself. Then it counts as yours, and all of that
text goes. What a helper writes in the project also counts as yours, so it goes to Bob
too. While both have the project, a helper is not given what Anna wrote. What it wrote
before you shared the project with Bob can hold her words, and goes to him. The name, the
instructions, and the title and details of each task count one by one: when you move a
task Anna reworded, Bob's copy moves too and keeps the words he already had. A task Bob
never had, and that Anna wrote, is not sent to him. The share window says how many things
stay out for that reason. If you then bring Bob's copy up to date here, the words Anna
wrote stay as they are, and you find Bob's words for the same thing in **Groups → Shared**.

**Archived and removed tasks.** When you archive a task the group already has, the
group is told to put it away, in the words it already had. Otherwise everybody
else would keep an old task. An archived task the group never had is not
mentioned. A task you move to another board is taken out of the group's copy.

**When it does not work.** The project page says **Saved here, not shared yet** with
the group's name and the reason. Your change is kept. Sovra tries again when your
groups change and when it starts, or press **Try again**. The line goes away when
the group has accepted the change. Others receive it when their Sovra is open.

**Stop sharing** is on the project page, beside the group's name. Later changes
then stay here, and the group keeps what it has. Leaving the group does the same.

On the recipient's side, open **Groups → Shared** and press **Join Live Project**
(for live projects) or **Add to my projects** (for snapshots). Changes other people
make show there, and your own copy keeps its words until you press **Update my
copy** or join again. What you change in your copy is sent to the group you joined
it from, if your role lets you add things.

**Copies joined before this was written down.** Their ID was made from the group
and the project's name there, so Sovra works out the right group from it and
remembers it. If nothing fits exactly, or two places do, nothing is sent and the
project page says so when you change something. Projects you shared live yourself
have no such ID. Share them again once to go on sending changes.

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

The left **Group Rail** (or compact top pill switcher on narrow windows) lists
every membership with online counts and unread pills. Click a group to view it;
click **+ Start or Join** to open the onboarding modal without clearing or
leaving the active group.

While Sovra is running, each group keeps its own note draft and audience,
question and invitation details when you switch. A multi-group runtime registry
(`BTreeMap<GroupId, Arc<Groups>>`) keeps every group syncing, answering
borrowed-AI requests, running training/model deliveries, and receiving gossip
head notifications (`GroupGossip::{Heads, Presence}`) regardless of which group
is currently on screen. Audit histories are scoped per `(GroupId, DeviceId)` so
multi-group computers never fork their own audit chain.

Leaving a group leaves only that one. A link to a group this computer is
already in is refused before it is used: **This computer is already in that
group.**

## Share files

On **Groups → Shared**, press **Attach File** in the composer (or choose
**More options…** to send via `GroupShareSheet` to another group or circle).
Files are encrypted in 256 KiB chunks verified by BLAKE3 `ContentHash` and
transferred on demand over `sovra/group/3` streams with progress reporting.
Press **Save to Computer…** on a file card to decrypt it and save it in your
Downloads folder (100% is emitted only after the file is written to disk). The
card then says where the file is and what it is called. Saving never replaces a
file you already have: when Downloads holds a `Quote.pdf`, the one from the group
becomes `Quote (2).pdf`, and both stay as they are. Erasing a shared file or
detached record tombstones the DAG header and purges its ciphertext blob from
disk (`AuditEvent::Purged`).

## Share work

- In a chat, press **Share with <group>** under a reply, or beside something
  you wrote. With several groups the button is **Share with a group** and
  opens the list. The message goes to everyone in that group and the button
  becomes **✓ Shared with <group>**; if it could not be shared, the reason is
  shown there. An answer written with what not everyone in that group has seen opens the
  share sheet instead, which says so. A message of at most 2,000 characters becomes a shared note.
  A longer one becomes a shared document titled with its first line, cut to
  59 characters plus an ellipsis when that line is longer than 60.

- In **Groups → Shared**, write a note in the composer (or attach a file),
  choose an audience (`Everyone`, a **Circle**, or one person) using the
  searchable audience dropdown, then press **Share**. Wait for confirmation. If
  sharing fails, your draft stays available. Once confirmed, the composer
  clears automatically without erasing newer words typed in flight.
- **Correct** under a note opens its words in place. **Save** shares the right
  words as a correction (`GroupCommand::Correct`): the people who have the note
  see the new one and helpers stop using the old one, which stays in history. If
  the note is no longer there, nothing is sent and Sovra says so. The inline box
  stays open until the corrected note is seen saved. Anyone who can add may
  correct; a correction does not change the date a note is about (`valid_at`
  stays unset).
- In **Knowledge** or **Artifacts**, use **Share…** to open `GroupShareSheet`.
  If you are in one group only, there is a quick share for it, too. Recipients
  save shared artifacts from **Groups → Shared** with **Save to My Artifacts**
  (marked **Saved ✓** once saved).
- On **Groups → Shared**, helpers, skills, and schedules appear directly in
  the unified feed (filterable by **Helpers & Skills**). Press **Add to Team**,
  **Add to Skills**, or **Add to Schedules** to import locally (**Added ✓**
  idempotently). Shared helpers and skills never bring tools; shared schedules
  do not run or send messages until added.
- **People → Circles** lets admins create or edit smaller circles using member
  checkboxes (departments in code). Only ticked members receive new encrypted
  records in that circle, and newly added members receive historical lane keys.

Sharing a newer version tells the group **Shared changes with the original
audience. Their computers receive this version when they connect.** If the version
before is no longer in the group, nothing is sent: choose who gets it with
**Share…**. Offline computers receive changes on reconnect. **Stop sharing with everyone** on a
note, and **Stop sharing** on a shared helper, take effect at once. Deleting a
note asks first (**Delete for everyone…**, then **Yes, delete it from every
computer**). **Stop sharing** on a shared artifact asks for a second click,
which reads **Click again to stop sharing**. The list changes when the saved
result comes back. Copies already kept separately are not recalled.
Private chat history and files are not automatically copied to **Groups → Shared**.

## Use a group in a chat

A chat uses one group at most, and a question goes to that group at most. An
ordinary chat is **Just me**: no group's notes reach the AI, and no group is asked.

- **See and change it.** While this computer is in a group, the choice stands
  above the message box: **Just me**, or **Uses Family**. Press it to choose
  **Just me** or one group. `/chat-group Family` and `/chat-group just me` do the
  same, and **Skills** has it as **Use what one of your groups shares in a chat**.
  The choice belongs to that one chat and is kept after a restart. Leaving the
  group makes its chats **Just me** again.
- **Chats in a project.** A project shared live with a group uses that group by
  itself. In a project shared with nobody, its chats are **Just me** until you choose
  a group. When you type `@` and the project's name in a chat you set to **Just me**, the
  new chat in the project is **Just me** too.
- **A project is for one group at most.** What the AI writes into a project is read by
  every chat in it. So before a chat in a project reads a group's notes, Sovra saves
  that the project is for that group. If that cannot be saved, or another chat was
  first with another group, the message is answered without any group's notes. From
  then on the choice above the message box offers only that group and **Just me**, and
  says **This project is for Family**. This stays after you stop sharing the project.
  To use another group, start a chat outside the project.
- **Just me in such a project** reads none of the group's notes and asks nobody in it.
  It still reads what is in the project itself: its files, tasks, meetings, saved work
  and instructions, and they can hold what the group wrote. Its answers count as that
  group's for this reason.
- **Moving a chat.** A chat you set to Work that you then add to a project for Family
  uses neither group and reads nothing from that project. The button above the message
  box then says **Choose Family or Just me**. A chat you take out of a project keeps its messages. The
  answers it got there stay on your screen, and are left out of what the AI is sent
  unless the chat is for that same group.
- **Only what everyone there can see.** What the AI writes on a board that is shared
  live goes out by itself. A chat in that project therefore reads only the notes that
  everyone it is shared with can see: those for the whole group, and, when it is shared
  with one circle or one person only, the notes of that circle or person too. A note
  for Legal does not reach a board that is shared with all of Work. The same goes for
  what others wrote in the project itself: shared with Anna and, separately, with Bob,
  the AI there is not given what Anna wrote, and says that something is left out. That
  goes for the answer it gets after it changes a task, too. You see
  all of it in the project, and when you type `Show project status`.
- **"Family has something about this."** When a **Just me** chat asks something and
  a group's notes or documents already on this computer are clearly about it, Sovra
  says so above the message box. It looks only on this computer: nobody is asked,
  and neither the notes nor the group's name goes to the AI. **Use it** sets the
  chat to that group, and **Ask again** sends your question once more with the
  group's notes. Nothing is asked again until you press it. When several groups
  have something, each has its own button. **Not now** keeps the chat **Just me**
  and stops the offers in it.
- **After a change.** Answers written with one group's notes are left out of what
  the AI is sent once the chat is for another group or **Just me**. You still see
  them in the chat. Other chats do not look them up either. In a project that nobody
  else sees now, its chats read all that you see there, also their answers from when it
  was shared. Share it again, and they leave out answers that can hold what not everyone
  there has seen.
- **What the AI saves stays with the group too.** A document, a screen, a scheduled
  task or a workflow that the AI makes or changes in a chat that uses Family remembers
  that it was for Family. So does a reply you save yourself, and what a workflow or a
  scheduled task made there writes later. You see and open all of it as before. The AI
  of any other chat leaves it out, tells you that something was left out, and says what
  you can do. Mostly that is a chat for that group. When this computer has left the
  group, no chat can use it, and you can copy what you need into a message. What is
  remembered here stays on this computer and is not sent to the group or to your phone.
- **Buttons and choices in an answer.** The AI writes what stands on them, and it can
  hold the group's words. A message you send by pressing one counts as part of the answer
  it stands in: it is left out wherever that answer is left out, and Sovra does not
  remember it as something you said. The same goes for a place you press, for a form the
  AI asked you to fill in, also where you typed part of it, and for a message that Sovra
  puts together from a plan, a screen or a workflow. When you press a button from an
  answer for Family after you set the chat to Work, nothing of Work is read for it. A
  button in a **Just me** chat without any group's answers is a message from you, as before.
- **Code.** A coding session uses the one group that every project linked to its
  folder is shared with. It uses one group's notes at most, also when the folder's
  projects change later: start a new session to use the other group's. Agents that were
  given the notes of different groups do not write to each other. A program that runs in
  [its own screen](code-tab.md#use-its-own-screen) gets no group's notes from Sovra. When
  you go on in Code from a chat, its answers and buttons that can hold a group's words
  stay in the chat, also when the project is for that same group. What you typed goes
  along, and Code says that something was left out.
- **Everywhere else.** Messages from a paired phone, scheduled tasks, and your own
  linked WhatsApp and Telegram chats show no choice, so they use the one group their
  project is shared with, or none. Other people who write to you on a messaging service
  get nothing. A workflow's own steps do not look up group notes.
- **Scheduled tasks** that the AI wrote in a chat for Family can hold Family's words. They
  read no group's notes when they run by themselves, and what they ask is not remembered
  as something you said. The chat of such a run is for Family: when you go on there for
  another group, the AI is not sent the task's words. **Run in chat** opens a new chat for
  Family, and never uses a chat for Work. What you typed in another chat and did not
  send stays there. When that chat was still empty, **New chat** opens it again with your
  words.
- **Copies from the group's page belong to you.** A schedule you take with **Add to
  Schedules** under **Groups → Shared** is your own copy. Like a helper, a skill or a file
  you keep from there, Sovra does not remember which group it came from. What it asks counts
  as your own words: it can run in any chat of yours, and its question can go to the group
  that chat uses. Read such a schedule before you run it in a chat for another group.

Sovra started to keep this with answers, documents, screens, tasks, workflows and coding
sessions when this was added. It cannot tell which older ones were written with a
group's notes.

Before this, every chat could use the notes of every group this computer is in, and
**Use group memories in my chats** sent questions to each group that had it on. Your
chats start as **Just me** after the update, whatever the switches were. Choose the
group in the chats that should use one.

## Ask the group or borrow an AI

Open **Groups → AI & Settings**. Type a question and press **Ask group** to
query participating computers. **Answer questions from my group** lets this
computer answer with the saved details you tick for that group. **Ask this group from
my chats** lets a chat that [uses this group](#use-a-group-in-a-chat) send its question
to the group's computers that answer questions. All other chats ask nobody here. Without
the switch, such a chat uses what is already shared with this computer. Both switches
start off.

A question goes to every computer of the group, so Sovra sends only what everyone in the
group may read. What you type yourself is sent as you wrote it. A button, a task or a
workflow can hold what only some people there have seen, such as a note from Gran to you
alone. So can words that the AI chooses to look something up with, once you have such a
note. Those are sent to nobody in the group, neither to ask for notes nor to borrow an AI.
What is already shared with your computer is still used. When it is your message that was
not sent, Sovra says so above the message box: **The other computers in Family were not
asked.** When it is a search by the AI, the AI is told.

**Ask group** is your own press and works in any case. Questions asked to this
computer are listed right below in **Recent questions asked to this computer** and
persisted across restarts (up to the 30 most recent asks).

### Choose what your group may ask about

Next to **Answer questions from my group**, press **Choose details**. The page
**What may Family ask about?** lists your saved details, each in the words the
other person would read. Tick the ones Sovra may use. Nothing is ticked at the
start. Type in the search box to find a detail, and press **Show more** to go
further back. A line at the top counts what can be answered with, such as
**Family can ask about 4 details you ticked.** You can also open the page from
**Skills** (**Choose what your group may ask about**), or by typing
`/groups answers` in a chat. Typing only `/group-answers` explains it and offers
a button to the list.

- **Only ticked details are used.** A question is compared with the details
  ticked for the group that asked, and with nothing else. If none of them fits,
  the other person gets no answer. They see the same thing whether or not you
  have an unticked detail about it.
- **Each group has its own ticks.** A detail ticked for Family is never
  answered to Work. One group can have up to 200 ticked details.
- **A correction is not ticked for you.** When you correct a ticked detail,
  Sovra stops answering with it. The new words are on the list with a note that
  you changed them, and are used once you tick them. A detail you stop or remove
  is no longer used either.
- **Some details are never said, even when ticked.** Anything that looks like a
  password or a key, and anything said in a [project](projects.md). The list
  says so under the detail.
- **Nothing is answered while remembering is off.** The list is empty then, too.
  Turn on **Remember things from my chats** in Settings to use it.
- **Your ticks stay on this computer.** They are saved in the group's record
  here, which is encrypted when local encryption is on, and are never sent to
  another computer. A paired phone can turn answering on and off. Ticks are
  changed on the computer: a phone that controls the window and presses one is told
  so, and nothing changes.

If you turn answering on with nothing ticked, the page says **Sovra has nothing
to answer with yet** and **Choose details** takes you to the list.

Earlier versions answered from everything Sovra remembers. If you had answering
on, the switch stays on, but nothing is answered until you tick something.
Groups says this once, with a button to the list.

A group you start or join begins with answering, asking, lending, borrowing and
training help off, and with nothing ticked. Leaving a group forgets its ticks.

For maintainers: ticks are `FederatedSettings::details`, a set of fact ids in the
group record. `SetFederated` and a phone's switches cannot change them; only
`SetAnswerDetail` can. `AnswerMemory` (`crates/sovra-runtime/src/groups/answering.rs`)
reads the ticked ids and has no search, so an unticked detail is never ranked.
The secret filter (`redact_secrets`, on by default) still applies. A record with
an older `allowed_topics` list keeps it as a further limit; no screen sets it.

Each result is attributed with its group name and the space it came from (for
example `Work · Legal` or `Work · Direct`).

Under **Shared AI & Training**, **Borrow an AI when I don't have one**,
**Lend my AI to group members**, and **Help train group models when idle**
each start off. **Lend my AI to group members** lets other computers use this
one's chat model; the cost stays on this computer's AI account, and it does not
open this computer's files or memories. **Borrow an AI when I don't have one**
hands a text-only chat turn to a lending computer (tools disabled, personal
memories, `about_you`, indexed files, and other groups' notes excluded) when
this computer has neither a selected model nor a Gemini key. A chat that uses a
group is only handed to that group's computers, also when you write to it from your
phone. A message that can hold what not everyone in the group may see is handed to
nobody, and the chat says so. Borrowing is a choice of its own, so a **Just me** chat is handed to the one
group where you turned this on, and the choice above the message box says so; when you
turned it on for several, Sovra asks you to choose the group first. Chats in a project,
other people's messages and tasks that run by themselves are handed to nobody, because
it is not certain which group may read them. Lending computers
enforce a concurrency cap (`MAX_CONCURRENT_BORROWED_JOBS = 2`). Embedding and
indexing jobs are not handed off. Both computers must be online. A job is at
most 256 KiB of text and 64 turns; one computer may send another at most 6
jobs a minute. The helper stops a job after 120 seconds and keeps the latest
30 jobs for its owner to review. Stopping the chat asks the helper to stop at
once. If the helper disappears before it has said anything, the job is tried
on up to three further computers. Once words have arrived, a later failure is
reported and is not started again.

## People, leaving, and history

**People** lists members, roles (via a compact dropdown for admins), computers,
and presence. A group of more than six people gets a **Find a person** box
with a live match count. **Shared** always offers filter chips (**All**,
**Notes**, **Files & Docs**, **Projects**, **Helpers & Skills**) and search,
showing twenty items at a time (**Show more**).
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
| Group store | `<app data>/groups/groups.db` (SQLite WAL mode, `0600` on Unix) and detached ciphertext blobs in `<app data>/groups/blobs/<2-hex>/<hash>.bin` | Existing `group.json` and `group-<32 hex digits>.json` files migrate automatically on startup inside a transaction and are kept as `.migrated.bak`. A corrupt file is logged and left untouched. Leaving a group deletes its rows. With local encryption on, each record is one sealed blob and the plain tables for that group are removed. If SQLite cannot be opened, Sovra keeps the JSON files and encrypts those instead. |
| Outstanding invites | `pending_invites` table in `<app data>/groups/groups.db`, or inside the sealed record while local encryption is on. Each invite keeps its 128-bit secret until used, cancelled or expired | `groups.db` is owner-only (`0600`) on Unix. While local encryption is off, anyone who can read the file can use an unused invite. Leaving the group removes its rows. Same-room codes stay in memory only. |
| Own relay | `<app data>/groups/network.json` | Missing or unreadable means the standard relays. Re-checked when read. |
| Reach | `SOVRA_GROUP_REACH` | `local` is direct connections only. `relay` never connects directly. Any other value, including unset, is Internet reach. Read at launch. See [configuration](configuration.md). |

App data paths are in [configuration](configuration.md). On Linux the usual
root is `$XDG_DATA_HOME/sovraharness` or `~/.local/share/sovraharness`.

A new shared note, artifact or helper is saved before it is published to peers
or exposed to helper recall. If saving fails, the attempted share, new key grants
and audit entry are rolled back and an error asks you to retry.

`groups.db` uses SQLite WAL mode with `PRAGMA synchronous = NORMAL` and `0600`
permissions on Unix. While local encryption is off, updating `shown_at` or
`seen_op_count` when switching groups is a single-row SQL `UPDATE` rather than
rewriting the entire history. While it is on, saving a group rewrites that
group's sealed record and does not leave the plain rows behind. Turning
encryption on rewrites `groups.db` so the deleted names are not left in free
space or the write-ahead log.
Operation logs (`membership_ops`, `knowledge_ops`) are indexed by
`(group_id, lane_id)` so refolding processes only dirty lanes, and detached
payload ciphertexts live under `groups/blobs/` so `Erase` / `Redact` deletes
the ciphertext file from disk while keeping the signed tombstone header.
Copying `groups/` without the credential entry does not move the computer's
identity: the secret never sits in SQLite or blob files.

The record (`GroupRecord`) holds this computer's person id, person name and
computer name, the group id, the full membership log, the full knowledge log,
the last address learned for each peer, when this group was last on screen
(`shown_at`), unused invites, whether this computer answers and asks the
group's memories and which saved details it may answer with (`federated`),
whether it lends or borrows chat (`work`), the remembered **Help the group train** switch (`help_train`), this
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
computer only; a finished Large model can still be given to the group from
**Your models**. **Teach a real AI model** stays on
this computer and is not sent to the group. The full steps are in the
[Training guide](training.md#train-with-your-group); this section covers the
group's side.

- **Starting a shared run.** On **Training**, the person who owns the run
  leaves **Train with my group** on and presses **Start training**. In more than
  one group the switch starts off, and they choose the group by name. That choice
  is made for each run, and the run stays with that group: after a restart nothing
  is sent until **Resume** is pressed, and then only to that group. When the
  computer has left the group, the run goes on there alone and says so.
- **Only that group.** The pieces of text, the help and the finished model stay in
  the group of the run. Other groups you are in are not told that there is a run, or
  which models you have.
- **Helping.** On **Groups → AI & Settings**, under **Shared AI & Training**,
  **Help train group models when idle** lets this computer help a run a group
  member started with the group. It is off until you turn it on and it is
  remembered across restarts. Each group has its own switch: on in one group never
  means help in another. With it on, this computer helps by itself only
  while it is idle: not training its own model, not holding a run it started
  with the group (including a paused one), not already helping, not writing a
  model trial, not teaching a real model, and not in the middle of a chat
  answer. Help starts only after another computer in this session has said it
  is running a shared run. **Stop helping** on the Training page stops until Sovra restarts or the
  switch is turned off and on again.
- **Receiving the model.** Every current member's computer receives a finished
  model from a run that was started with the group, and a model someone shared
  with the group from **Your models**, whether or not **Help the group train** is on.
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

`sovra-mesh` is the only crate that names iroh. `Mesh::bind` negotiates
`sovra/group/3` (detached blobs, chunked encrypted file streams, and CPace
PAKE pairing), falling back to `sovra/group/2` (deflate) and `sovra/group/1`
(plain JSON) for older computers. Multi-relay standbys keep endpoints reachable
if a single home relay fails.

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
| Same-room codes | Need both computers on one network (mDNS). Protected by CPace PAKE bound to both peer keys, one guess per code, plus the four-picture SAS check. |
| A second admin's extra signature to remove an admin | Not required. One admin's signature is enough. The last admin cannot be removed while other people remain, or demoted. |
| Production relays | Internet reach uses n0's public relays unless a computer chose its own under **Relay settings…**. Sovra operates no relays. `local` turns relays off. |

Removed computers stop receiving new operations once they are off the roster.
They keep whatever they already stored outside `groups.db`. After they apply
the removal, their own group file is cleared.

## Implementation map

| Concern | Home |
| --- | --- |
| Ids, membership bodies, fold, knowledge fold, links, invites, SAS, screen state | `crates/sovra-core/src/group.rs` and the modules beside it |
| Commands the screen sends and the events it applies | `crates/sovra-core/src/group/session.rs` |
| QUIC messages and the `GroupStore` / `GroupTransport` ports | `crates/sovra-core/src/group/wire.rs` |
| iroh endpoint, Ed25519, SQLite WAL + blob store | `crates/sovra-mesh/src/lib.rs`, `crates/sovra-mesh/src/sqlite_store.rs`, `crates/sovra-mesh/src/store.rs` |
| Create, invite, join, admit, sync, broadcast, recall wrapper, multi-group registry | `crates/sovra-runtime/src/groups.rs`, `crates/sovra-runtime/src/groups/{answering,audit_fleet,blobs,files,remote,training}.rs` |
| Live collaborative project sync bridge | `crates/sovra-runtime/src/projects_sync.rs`, `crates/sovra-core/src/group/files_and_projects.rs` |
| Remote control Groups API (native iOS & Android) | `crates/sovra-core/src/remote_control/groups.rs`, `crates/sovra-runtime/src/groups/remote.rs` |
| Groups workspace (two-pane rail + Shared / People / AI & Settings) | `crates/sovra-ui/src/groups_view/` (`mod.rs`, `rail.rs`, `onboarding.rs`, `invite_modal.rs`, `feed.rs`, `people.rs`, `ai_settings.rs`, `answer_details.rs`) |
| Unified `GroupShareSheet` | `crates/sovra-ui/src/group_share_sheet.rs` |
| Groups tab wording, pages and Getting started | `crates/sovra-core/src/group/guide.rs` |
| Which group a chat uses, the offer, and the choice in the window | `crates/sovra-core/src/chat_group.rs`, `crates/sovra-core/src/workspace/chat_group.rs`, `crates/sovra-runtime/src/chat_group.rs`, `crates/sovra-ui/src/chat_group.rs` |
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
in `crates/sovra-runtime/tests/groups/chats.rs` (two groups and one chat),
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
