# Projects

A project brings together chats, files, meetings, saved work and tasks for a
kitchen refit, a course or a client. Chats in a project can use what you add to it,
and your personal Knowledge map links back to the project.

## Start one

1. Open **Projects**.
2. Type a name and press **Create project**. A name is all it needs.
3. Type in the message box at the bottom, or choose a suggestion. Type `/`
   for the same skills and keyboard controls as regular Chat. The project
   name stays at the top throughout the conversation.

## Arrange your workspace

Open **Chats** in the project tools to search titles, pin or rename a
conversation and reopen it. The regular Chat list excludes project conversations.
**New chat** starts a separate conversation in this project. **Chat** in the
left sidebar returns to your regular conversation. Each keeps its own draft.

On a wide window, project tools appear beside the conversation. Use **Wider**,
**Narrower**, **Expand**, **Split view** or **Hide tools** to adjust the space.
On smaller windows, press **Tools** to open a full view and **Back to chat**
to continue where you were. The arrow at the top returns to all projects.

A [workflow](workflows.md), a [screen](screens.md) or the code of a reply opens beside
the project's chat, in the place of the project tools. **Tools** puts it away and brings
the tools back. In a smaller window it covers the project's page, and **Back to chat**
leads back to the conversation. To have a workflow built in a project chat, send
`/workflows` and your own words. The chat stays in the project. The workflow is listed
on the Workflows page, and in the project only if you add it from **Artifacts**. What it
says when it runs stands in that chat, but not in a project you share with other people:
there it uses a chat of its own, which they do not have.

- **Overview** brings recent conversations, sources and saved work together.
- **Agents** lets you choose a helper or a group for this conversation.
  Use **Add a helper** to create one for your team. On a small screen open
  **Tools** first. You can also type `/agents` in the project.
- **Artifacts** brings together saved replies, linked work, enabled files,
  folders, notes, meetings and recordings. Search here to stay in this project.
  Save a reply here by choosing **Save** under it in the project chat.
  To reuse work from another chat, open it in the main
  [Artifacts library](teams-and-artifacts.md#organize-project-work) and
  choose **Add to project** or **Manage projects**.
- In **Artifacts**, choose **Build a view**,
  then describe a [screen](screens.md), for example a checklist for moving
  house. Building a screen requires a model that can use tools. Each screen
  keeps its own permission checks.
- In **Knowledge**, open the [map](knowledge.md) to follow links between
  projects, chats, sources, meetings and tasks. A project chat still looks
  up documents only in that project's enabled sources.

You can also type `/projects Kitchen refit` in a chat. It opens the page with the
name filled in; you press **Create project**.

To put a chat you already had in a project, open it, then press **Put in a
project** under its name in the chat list. Choose a project, or type the name of
a new one. From inside a project, use **Add → A chat you already had**.

## Add things

Type `Add this folder` followed by its full path in the project chat. For
example, try `Add this folder "/home/ann/Kitchen quotes"`. Check both the
location and the project name before pressing **Add** on your computer.
**Cancel** leaves the request in the box for editing. You can also use
`Add file` with a path or `/index-folder` within the project.

Press **Add**, or drag files and folders onto the project's page or onto the
conversation in one of its chats. A file dropped on the message box goes with that
message only, as in any chat.

| What you add | What happens |
| --- | --- |
| Files | Copied into the project. Your own file is not changed, and later changes to it are not picked up. Up to 512 MB each. |
| A folder | Read where it is. Sovra keeps up with changes in it. |
| A note | Saved as a text file in the project, named after its first line. |
| A coding project | Links to its workspace in Code. The files stay there. |
| A chat | Moved into the project with everything said in it. |

Choose **Context** or press the source count above the message box. Each
switch controls what the next lookup can use. Select an enabled note to read
it inside the project. Try `Open note Budget` or `Open file Plan.pdf` in chat.
For scanned folders, choose a file from the list. The reader shows extracted
text in parts, so the layout may differ from the original. If the scan is
still running, wait for it to finish and press **Try again**.

**Reading…** means the item is queued or being checked. **Scanned** means
the scan finished. **Scanned · partial** means some items were skipped or
couldn't be read. Files and notes in the project's own folder share one
scan and show its status together. Press the circular arrow to refresh,
or **Try again** after a failure. Refreshing a copy reads the copy in the
project. Add the original file again to bring in changes made elsewhere.

Press **Board** or type “Bring up my board” to work with the project's
tasks beside the chat. Use **More → Instructions** for anything every chat
in the project should know.

## Ask about the project

Start a chat from **New chat** or type `@` at the start of a regular chat
and choose a project. Use the arrow keys and Enter or click its name. With
an empty message box you can also use **Chat options → Mention a project**.
For example, try `@test add todo to follow up with Malik` or
`@project Kitchen refit: Show board`. This opens a chat inside Kitchen refit and sends the question
there. The original chat stays separate. If names overlap, open the project
you want from **Projects**.

- **What files are in this project?** lists switched-on sources and up to
  200 indexed names. Check the reading status if files are missing.
- **Show artifacts** or **Show saved work** opens the project library.
  Ask about an item by name to read it with an AI that can use tools.
- **What’s in this project?** shows the board, files, saved work and coding links.
  Ordinary project questions give the AI a short inventory. Long lists and
  documents are read in parts, so check any limits reported in the answer.
- **Ask files: When does the policy expire?** or
  `/search-files When does the policy expire?` in a project chat asks for an
  answer from the enabled documents. This lookup leaves out earlier messages,
  memories, web search, connected services and saved work. Include the full
  question, even if you discussed it earlier. A new file attached directly to
  a message goes through the separate attachment reader. Use **Add** first
  when you want a document to stay in the project.
- **Every Monday at nine, count the files in my Invoices folder** is something to do
  again and again, not a question about your documents. Sovra answers it with all its
  tools, so it can build a [workflow](workflows.md) for it.

When a chat starts with a project lookup or document question, its title
comes from your question. You can rename it in the chat list.

Look for **Document references** below a reply. Match numbers such as
`[1]` to file names and lines of extracted text. Line numbers can differ
from the page layout. A note under the list means the AI omitted the numbers
and Sovra matched the answer to passages it received. Check the wording in
the source, especially for tables and scans. A reference identifies evidence
and cannot guarantee the answer is correct. The saved reply keeps the list
on desktop and paired iOS and Android phones.

## Run the project from chat

Press **Help** in a project chat or send `Project help`. In regular Chat,
type `@`, choose the project, then write the request. For example,
`@Test add new note` opens a draft. Type your note after the colon and
press Enter to save. For a single step, try `@Test add note Budget: Allow 500`.
Without a title, the first few words become the name.

| To do this | Try these messages in the project |
| --- | --- |
| Check progress | `Show project status`, `Show board`, `Show boards`, `Show board Design`, `List reminders` |
| Read or update a note | `Show notes`, `Show note Budget`, `Append to note Budget: Include delivery` |
| Organize work | `Create board: Design`, `Add todo to call Malik tomorrow at 9am`, `Add todo to Design: Review layout`, `Edit card 1`, `Move card 1 to In progress`, `Move card #1 to board Design`, `Mark card 1 done` |
| Adjust a reminder | `Set reminder for card 1 tomorrow at 9am`, `Clear reminder for card 1` |
| Put away or recover a card | `Archive card 1`, `List archived cards`, `Restore card 1` |
| Manage documents | `Add files`, `Add folder`, `Show sources`, `Turn off source Plan.pdf`, `Refresh source Plan.pdf` |
| Find work | `Show chats`, `Open chat Estimates`, `Show artifacts`, `Show recordings`, `Open artifact Quote`, `Link coding project` |
| Update the project | `Rename project`, `Project instructions`, `Add chat` |
| Review a change | `Share project with Family`, `Remove note Budget`, `Delete project` |

Use the exact name shown in the project. If names match more than one item,
choose it on the page. Sharing opens a review. To remove a source or delete
the project, confirm on the page. Repeating the request cannot confirm it.
With tools enabled, project agents can also use `list_viewable_items` (which
exposes recording metadata only, never raw audio bytes) and `show_in_chat` to
present authorized recordings, saved artifacts, project documents, and chat
attachments inline as rich cards on both desktop and paired phones.

### From a note to a task

1. Send `Create meeting: Weekly`.
2. Send `Link note Budget to meeting Weekly`. This copies the saved text once.
   Editing or switching off the original later leaves that copy in the meeting.
3. Send `Add note to meeting Weekly: Action: Call Malik`.
4. Check `Show meeting Weekly`, then send `Add actions from meeting Weekly`
   to create cards. Repeating this skips actions already added. Use
   `Edit meeting Weekly` to review the notes on the Meetings page.

## Record a meeting

In a desktop project, press **Record** or send `/record` and choose
**Review recording options**. Choose one source
and get permission from everyone taking part. Close private windows and
silence alerts. Press **Start recording** on the computer and wait for the
timer. The bar at the top stays visible as you change pages. **Stop and save**
keeps the file. **Discard** asks for a second click for each recording.
Closing the window also stops the recorder and saves the captured media,
even when Sovra keeps other work running in the background. If no media
has arrived yet, there is nothing to save.

- **Microphone** records nearby sounds to a WAV file through your default microphone.
- **Computer audio** saves playback, including alerts, as WAV. On Windows it uses
  the default output. Linux needs FFmpeg and a PulseAudio or PipeWire Pulse
  monitor. On macOS route playback through BlackHole and set
  `SOVRA_SYSTEM_AUDIO_DEVICE` to the device name, such as `BlackHole 2ch`.
- **Screen** saves desktop video without sound as MKV. It needs FFmpeg and
  captures the Windows desktop, the first macOS screen or the local Linux
  X11 desktop. Wayland screen capture is unavailable.

Install FFmpeg on the computer's executable search path for sources that
need it. Allow the relevant system permissions and try again if prompted.
Sovra does not switch to another source if your selection is unavailable.
Recording stops at two hours or about 1 GB, whichever comes first.

After **Stop and save**, choose **View in Artifacts** to open the project's
**Artifacts** tab filtered to **Recordings**. The recording belongs to the
project where you started it, even if you switch projects before stopping.
Recordings play audio inline on the computer using streaming WAV playback,
and **Expand** opens the full-screen viewer (**Escape** or **Close** returns).
Choose **Show in chat** to place the recording as a type-aware card inside the
conversation, where both desktop and paired phones can play it. Later, type
**Show recordings** in the project or choose **Record → View recordings**.
Earlier recordings in Sovra's original format appear there too.

Choose **Record → Open folder** to manage the files. They stay in
`recordings/project-<id>` in the [data folder](configuration.md), outside
search indexes, AI audio uploads or context, and group copies. Recordings are
separate from written notes. They are not transcribed or removed when you put a
project away. Delete unwanted files in the folder.

## Projects on a paired phone

In a compatible iOS or Android app, choose a project to open its conversations
or start a new one. Check the project name above the chat before sending.
Open Artifacts to search by project or type. You can read saved work,
project notes, meetings and indexed file text. A saved workflow is written out as its
steps. A folder lists indexed names.
Recordings, saved artifacts, project documents, and chat attachments appear
inline in chat messages styled by file type. Tap a recording or file to fetch
encrypted chunks over your paired connection and play or view it directly **on
your phone** (the computer's speakers, media players, and browser never open).
Tap **Expand** for the full-screen viewer, and close it to return to the chat.
To reuse a saved document, choose the destination project and confirm. Removing
a link keeps the original.

## Take meeting notes

1. Open **Projects**, choose a project and press **Meetings → New meeting**.
   In chat, `/meetings Kitchen refit` takes you there. On paired iOS and Android
   phones open **More → Meetings** and choose the project on your computer.
2. Give the meeting a title. Write or paste your notes. Press **Add action**
   for a new action line. Try these three lines together.

   ```text
   We chose the smaller tiles.
   Action: Call Malik tomorrow at 9am
   Alex will check the delivery date
   ```

3. Review the two proposed cards. On desktop, **Save meeting** keeps just
   the notes by default. To make tasks, switch on adding cards, pick the board
   when the project has more than one, and choose **Save & add cards**. On a
   phone check the switch (and pick the board when there is more than one)
   before saving. Action detection works locally without a chat model.
4. Reopen the meeting to edit the notes and see the linked cards and their
   current status. In a project chat, try `Show meetings` or ask for a
   summary by meeting title.

Each action goes on its own line. Sovra recognises `Action:`, `Todo:`,
`Task:`, `Follow up:`, unchecked boxes like `- [ ] Call Malik` and short
commitments like “Alex will call”. Use **Add action** if it misses one.
Editing or deleting a line leaves existing cards alone. A changed action
can create another card, so edit the card on the board to change its wording.
Previously added lines stay linked, even after the card moves or is archived.

If a save fails, keep the editor open while you retry. If another device
saved the meeting first, compare with that version before continuing.
On desktop, **Save a copy** keeps your draft separately without adding cards.
A project holds up to 200 meetings. Titles take up to 120 characters and
each meeting holds 32,000 bytes of notes. If the board is full, switch off
adding cards to keep the notes.

## Track tasks and link code

Open **Board** (shown as **Boards** once a project has more than one) and use
**New board** to create up to 20 named, colour-coded boards inside the same
project. Choose a board tab to switch between them, **Rename** to change a
board's name or colour, or **Delete** (with a second click to confirm) to remove
any extra board; a project always keeps at least one board. The header shows
completion progress across the active board.

Choose **Add card** or press **+** on any column (**To do**, **In progress**,
**Done**) to add a card right into that lane. Card numbers stay unique across
every board in the project, so `#1`, `#2`, and chat commands work everywhere.
Use **Move board** on a card to send it to another board while keeping its
number, details, column and reminder.

For a reminder, enter `tomorrow at 9am`, `14:30` or `2030-05-14 09:00`.
A time alone means its next occurrence on the computer's clock. You can
also type `@test add todo to call Malik tomorrow at 9am` or
`Add todo to Design: Review layout` in chat.
Check **Show board** or **Show boards** for the date and time. Edit the card to
change or clear the reminder. When it comes due, check the
[bell](notifications.md) on your computer or connected phone. Keep Sovra running
on the computer for timely reminders. If it was closed, outstanding reminders
appear when it reopens. Move a card by dragging it or choosing **To do**,
**In progress** or **Done**. You can also edit cards, archive them and restore
them. In a project chat, try `Create board: Design`, `Add a card: Compare quotes`,
`Show boards`, `Move card 1 to Done`, and `Move card #1 to board Design`.
These short commands, file lists and project overviews work without a chat AI.
For renaming or deleting a board, use the board header.

Choose **Add → Coding project** to link a folder from [Code](code-tab.md).
The link opens the coding workspace. To answer questions from its files,
add the folder separately. Unlinking keeps the folder and coding sessions.

## What a project can and cannot see

| | In a project's chat | In any other chat |
| --- | --- | --- |
| The project's files, notes and folders | Yes, when switched on | No |
| Folders connected in **Knowledge** | Only if you add them to the project | Yes |
| Meeting notes and linked cards | Yes, except during a document-only lookup | No |
| What was said in the project | Yes | No |
| What Sovra learned in ordinary chats, and details you typed in **Knowledge** | Yes | Yes |

- A folder you had already connected in **Knowledge** stays available to your
  other chats when you add it to a project. Connecting a project's folder in
  **Knowledge** later makes it available to them too.
- You see everything on the **Knowledge** page, including what was said in
  projects. The rule is about what a chat may use.
- Code and questions from a group count as other chats.
- Until Sovra has read your projects after it starts, chats cannot look anything
  up. If the projects cannot be read, look-ups are refused rather than allowed.
- Commands you approve in the terminal, plugins and connected services are not
  limited by a project. They keep their own permissions.

The limit is on this computer, between your own chats. A chat still sends what it
looks up to the AI you chose, as any chat does.

## Take things out, or delete a project

- Press an enabled file, folder or note under **Context** to open it in the
  built-in read-only reader inside the project. To add text to a note, use
  `Append to note …` in project chat.
- The cross beside a thing asks once more, then takes it out. Your own files and
  folders are never touched. A folder that only this project used is also
  disconnected from search.
- The cross beside a chat takes it out of the project and keeps it. Your other
  chats can then use what was said in it.
- **More**, then **Delete**, asks once more, then puts the project and its chats away. Open
  **Recently deleted** on the Projects page and press **Restore** to bring
  everything back. Until then, what it held stays out of your other chats.

## Share it with a group

1. Open the project and press **Share**. Choose a [group](groups.md) from the
   list. You can pick any group where you can add things, regardless of which
   group is open on the Groups page. If you have none, press **Open Groups**
   to start or join one.
2. Check who will get the copy. Choose **Everyone** or just one person.
   Everyone includes people who get permission to read the group later.
3. Tick any **Saved work**, **Board as text** or chats you want to include.
   All three start off, even when you update a copy.
4. Press **See what they get**. Check the audience and read the actual text,
   using **Next** and **Previous** for long copies. Check for private details
   inside notes and chats too. Use **Change what's in it**, **Change group**
   or **Cancel** if needed. Changing the group clears your selections.
5. Press **Share this copy**. Wait for the confirmation. If the group or
   version changes, choose the group again and review the copy.

| Included in the text | Stays on your computer |
| --- | --- |
| Project name, instructions and your active notes | Switched-off sources and the note received from a group |
| Names of active files and folders | Their contents and any links to coding projects |
| Saved work and active board cards if ticked | Meeting notes, reminder settings, archived cards and board controls |
| Chats you tick, without pictures | Other chats and what Sovra remembers |

Meeting titles and actions can appear in selected board cards. Check the
preview for meeting details quoted in chats or saved work too.

The copy can be up to 512 KB. A recipient sees the group and sender in
**Projects → Shared with you** and can press **Add to my projects**. Their
project has a note containing the shared text. Their own changes stay private.
If they delete the project they can use **Recently deleted → Restore**.

To send changes, press **Shared** and choose the same group. Check who has it,
select what to include again and press **See what they get → Share this version**.
The audience stays the same. A recipient can press **Get it** to bring their
copy up to date. Any edits they made to the earlier note are kept as
**My changed copy**. If the note was switched off, the new version and
the edited copy both stay off. If the project has no room for both copies,
free a space and press **Get it** again. Your edits stay where they are
until the update succeeds. Choose another group to share a separate copy.

**Stop sharing** asks for confirmation. It withdraws that group's document.
It cannot recall a copy someone has already kept. Helpers on computers that
have access to the shared document may use it in ordinary chats too, including
on your computer.

## With a keyboard or a screen reader

Everything on these pages works with Tab, Enter and Escape. A screen reader says
each control's name, whether **Add**, **Share** and **More** are open, and
where the keyboard landed after a page changes: "Projects", or "The project" and
its name. **Delete** says "Delete project?" before the second press.

A message that appears on its own, such as "Write something in the note
first.", is read out without moving the cursor.

## Where it is kept

Projects are saved with your chats in Sovra's own database. Copied files and
notes are in `projects` inside the [data folder](configuration.md), readable only
by your user account on macOS and Linux. A removed copy is moved to a hidden
`.removed` folder there. You can have up to 500 projects, each with 200 things.
