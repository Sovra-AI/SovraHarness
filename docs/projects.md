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

## Find your way around a project

A project is one page with everything in it, always in the same order:

| Part | What it holds |
| --- | --- |
| **Boards** | The project's tasks. Every project has one board, and you can add more |
| **Chats** | The conversations in this project |
| **Files and notes** | What its chats can read |
| **Meetings** | Notes from meetings |
| **Artifacts** | Saved replies, linked work, enabled files, notes, meetings and recordings in one searchable list |

Each part shows a few things, one line each: the newest, and of the boards those with
tasks left. Press a board to see its tasks, **See all** for the rest of a part, and the
arrow beside the title to come back to where you were. An empty part says what it is for. Something you began
and did not save stands in its part as **Not saved yet**; press it to go on.

- **Add** puts something in the project: files, a folder, a note, a task, a board,
  a meeting, a recording, a chat or a coding project.
- **Share** sends a copy to a [group](groups.md).
- The **•••** button has **Rename**, **Instructions**, **Helpers** and
  **Delete project**. Where the page stands beside a chat it also makes that side
  wider or narrower, or fills the page with it. If you are in a group you can
  add things to, **Share a live copy…** is here too. It also sends what you change
  later; [see what goes and what stays](groups.md#share-a-project-live-or-snapshot).

On a wide window the page stands beside the conversation. The button at the end of
the top bar puts it away and brings it back. In a smaller window it covers the
conversation and **Back to chat** returns to it. Where the bar is short of room,
**Share** and **New chat** move into **•••** and **Add**. The arrow at the start of the bar returns to all projects.

**New chat** starts a separate conversation in this project. Under **Chats → See all**
you can search titles, pin and rename. The regular Chat list leaves out project
conversations, and **Chat** in the left sidebar returns to your regular one. Each
keeps its own draft.

A [workflow](workflows.md), a [screen](screens.md) or the code of a reply opens beside
the project's chat, in the place of the project's page. The button at the end of the top
bar puts it away and brings the page back. In a smaller window it covers the
conversation, and **Back to chat** leads back to it. To have a workflow built in a project chat, send
`/workflows` and your own words. The chat stays in the project. The workflow is listed
on the Workflows page, and in the project only if you add it from **Artifacts**. What it
says when it runs stands in that chat, but not in a project you share with other people:
there it uses a chat of its own, which they do not have.

- **••• → Helpers** lets you choose a helper or a group for this conversation.
  Use **Add a helper** to create one for your team. You can also type `/agents`
  in the project.
- Search under **Artifacts** to stay in this project. Save a reply here by
  choosing **Save** under it in the project chat.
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
a new one, and the chat opens there. **Cancel** leads back to it and moves nothing.
From inside a project, use **Add → A chat you already had**.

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

Choose **Files and notes → See all** or press the source count above the message box. Each
switch controls what the next lookup can use. Select an enabled note to read
it inside the project. Try `Open note Budget` or `Open file Plan.pdf` in chat.
For scanned folders, choose a file from the list. The reader shows extracted
text in parts, so the layout may differ from the original. If the scan is
still running, wait for it to finish and open the folder again.

**Waiting to be read** means Sovra has not started on it. **Reading…** means the item is queued or being checked. **Scanned** means
the scan finished. **Scanned · partial** means some items were skipped or
couldn't be read. Files and notes in the project's own folder share one
scan, and what is said about one of them does not mark the others. If Sovra cannot
tell which one it was, they all say so. After a failure, press **Try again** beside it.
Under **Files and notes → See all**, the circular arrow reads a thing again. Refreshing a copy reads the copy in the
project. Add the original file again to bring in changes made elsewhere.

Press a board under **Boards** or type “Bring up my board” to work with its
tasks beside the chat. Use **••• → Instructions** for anything every
chat in the project should know. They are shown at the top of the project's page.
Changes you did not save wait there as **Not saved yet**, for each project on its own.

## Ask about the project

Start a chat from **New chat** or type `@` at the start of a regular chat
and choose a project. Use the arrow keys and Enter or click its name. With
an empty message box you can also use **Chat options → Mention a project**.
For example, try `@test add todo to follow up with Malik` or
`@project Kitchen refit: Show board`. This opens a chat inside Kitchen refit and sends the question
there. The original chat stays separate. When you set that chat to **Just me**, the new
one is **Just me** too, until you choose the project's group there. If the question holds words
that an AI wrote from what one group shared, it is not sent to a project of another group: it
stays in the message box, and Sovra says why. Words that you have changed are your own. If names
overlap, open the project you want from **Projects**.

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
| Organize work | `Create board: Design`, `Add a task to call Malik tomorrow at 9am`, `Add a task to Design: Review layout`, `Edit task 1`, `Move task 1 to In progress`, `Move task 1 to board Design`, `Mark task 1 done` |
| Change a board | `Open board Design`, `Rename board Design to Layout`, `Delete board Design` |
| Adjust a reminder | `Set reminder for task 1 tomorrow at 9am`, `Clear reminder for task 1` |
| Put away or bring back a task | `Archive task 1` or `Delete task 1` (the same: nothing is lost), `List archived tasks`, `Restore task 1` |
| Manage documents | `Add files`, `Add folder`, `Show sources`, `Turn off source Plan.pdf`, `Refresh source Plan.pdf` |
| Find work | `Show chats`, `Open chat Estimates`, `Show artifacts`, `Show recordings`, `Open artifact Quote`, `Link coding project` |
| Update the project | `Rename project`, `Project instructions`, `Add chat` |
| Review a change | `Share project with Family`, `Remove note Budget`, `Delete project` |

These messages work without a chat AI. With one, you can also say it in your own words,
such as “make a board for the party with three tasks: a band, invitations and balloons” or
“remind me about the band on Friday at 10”. The AI can create a board, add a task, move
one and set a reminder. It changes boards only when your message asks for it. It can't
reword, archive or delete a task or a board; you do that by pressing or typing.
`Delete board Design` asks first while the board still has tasks.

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
   to create tasks. Repeating this skips actions already added. Use
   `Edit meeting Weekly` to review the notes on the Meetings page.

## Record a meeting

In a desktop project, press **Add → A recording** or send `/record` and choose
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
**Artifacts** list filtered to **Recordings**. The recording belongs to the
project where you started it, even if you switch projects before stopping.
Recordings play audio inline on the computer using streaming WAV playback,
and **Expand** opens the full-screen viewer (**Escape** or **Close** returns).
Choose **Show in chat** to place the recording as a type-aware card inside the
conversation, where both desktop and paired phones can play it. Later, type
**Show recordings** in the project or choose **Add → A recording → View recordings**.
Earlier recordings in Sovra's original format appear there too.

Choose **Add → A recording → Open folder** to manage the files. They stay in
`recordings/project-<id>` in the [data folder](configuration.md), outside
search indexes, AI audio uploads or context, and group copies. Recordings are
separate from written notes. They are not transcribed or removed when you put a
project away. Delete unwanted files in the folder.

## Projects on a paired phone

In the iPhone, iPad or Android app open **More → Projects** and choose a project. It is
the same page as on the computer, with the same names: boards, a few chats, files and
notes, meetings and artifacts, and **See all** for the rest.

- **Ask about this project** starts a chat in it. In a project's chat the bar at the top
  leads back to the page and to its artifacts, meetings and boards.
- **Add** starts a chat, meeting notes, a task or a note. A task or a note is put in the
  message box for you to finish. Files are added on the computer.
- **More choices** (the three dots) has **Open on your computer**, where you rename, share
  or delete the project and edit its instructions.
- On a wide screen, such as a tablet or an opened folding phone, the page stays beside
  what you open.

Under **Artifacts** you can read saved work, project notes, meetings and indexed file
text. A saved workflow is written out as its steps. A folder lists indexed names.
Recordings, saved artifacts, project documents, and chat attachments appear
inline in chat messages styled by file type. Tap a recording or file to fetch
encrypted chunks over your paired connection and play or view it directly **on
your phone** (the computer's speakers, media players, and browser never open).
Tap **Expand** for the full-screen viewer, and close it to return to the chat.
To reuse a saved document, choose the destination project and confirm. Removing
a link keeps the original.

## Take meeting notes

1. Open **Projects**, choose a project and press **Add → A meeting**.
   In chat, `/meetings Kitchen refit` takes you there. On a paired phone
   open **More → Meetings** and choose the project, or press **Add** on its page.
2. Give the meeting a title. Write or paste your notes. Press **Add action**
   for a new action line. Try these three lines together.

   ```text
   We chose the smaller tiles.
   Action: Call Malik tomorrow at 9am
   Alex will check the delivery date
   ```

3. Review the two proposed tasks. On desktop, **Save meeting** keeps just
   the notes by default. To make tasks, switch on adding them, pick the board when
   the project has more than one, and choose **Save and add tasks**. On a phone check
   the switch before saving.
   The phone keeps one meeting you did not save. Its project and **More → Meetings**
   say **Not saved yet**, and lead back to it. On desktop it is also the first line
   under **Meetings → See all**, with the other meetings below it.
   Action detection works locally without a chat model.
4. Reopen the meeting to edit the notes and see the linked tasks and their
   current status. In a project chat, try `Show meetings` or ask for a
   summary by meeting title.

Each action goes on its own line. Sovra recognises `Action:`, `Todo:`,
`Task:`, `Follow up:`, unchecked boxes like `- [ ] Call Malik` and short
commitments like “Alex will call”. Use **Add action** if it misses one.
Editing or deleting a line leaves existing tasks alone. A changed action
can create another task, so edit the task on the board to change its wording.
Previously added lines stay linked, even after the task moves or is archived.

If a save fails, keep the editor open while you retry. If another device
saved the meeting first, compare with that version before continuing.
On desktop, **Save a copy** keeps your draft separately without adding tasks.
A project holds up to 200 meetings. Titles take up to 120 characters and
each meeting holds 32,000 bytes of notes. If the board is full, switch off
adding tasks to keep the notes.

## Track tasks and link code

A board holds tasks in three columns: **To do**, **In progress** and **Done**. Every
project starts with one, called **Main board**.

Press **Add → A task**, or open a board and press **Add task**. The **+** beside a column
adds one right there. Give it a title and optional details. With more than one board you
choose which one it goes on. Task numbers such as `#1` are never used twice in a project.

To keep some tasks apart from the others, press **New board** on the project's page or
beside the boards' names. Give it a name and a colour. A project holds up to 20 boards.
The project's page lists them with what is left on each, such as "3 tasks left", and
their names stand above the tasks of the one you opened. **•••** beside **Add task**
changes the board's **Name and colour**, or deletes the board after a second press. Its
tasks go with it and can't be brought back, so move the ones you need first: a task's own
**•••** has **Move to another board**, which keeps its number, details, column and
reminder. A project always keeps one board.

For a reminder, enter `tomorrow at 9am`, `Friday at 10`, `14:30` or `2030-05-14 09:00`. Sovra
refuses a day it does not know, such as `next week at 9am`, and never picks another one.
A reminder comes once. For something that comes back, set a new one or use a [schedule](schedules.md).
A time alone means its next occurrence on the computer's clock. You can
also type `@test add a task to call Malik tomorrow at 9am` or
`Add a task to Design: Review layout` in chat.
Check **Show board** or **Show boards** for the date and time. Edit the task to change
or clear the reminder. When it comes due, check the [bell](notifications.md) on your
computer or connected phone. Keep Sovra running on the computer for timely
reminders. If it was closed, outstanding reminders appear when it reopens.
Tick a task when it is done. Untick it to put it back in the column it came from. To move a task, drag it by its title or press its **•••**
and choose **To do**, **In progress** or **Done**. Press the title to edit it.
**•••** also archives a task, and **Archived** on the board restores one. In a project
chat, try `Create board: Design`, `Add a task: Compare quotes`, `Show board`,
`Edit task 1`, `Move task 1 to Done` and `Move task 1 to board Design`. These short
commands, file lists and project overviews work without a chat AI.

Choose **Add → A coding project** to link a folder from [Code](code-tab.md).
The link opens the coding workspace. To answer questions from its files,
add the folder separately. Unlinking keeps the folder and coding sessions.

## What a project can and cannot see

| | In a project's chat | In any other chat |
| --- | --- | --- |
| The project's files, notes and folders | Yes, when switched on | No |
| Folders connected in **Knowledge** | Only if you add them to the project | Yes |
| Meeting notes and linked tasks | Yes, except during a document-only lookup | No |
| What was said in the project | Yes | No |
| What Sovra learned in ordinary chats, and details you typed in **Knowledge** | Yes | Yes |

- A folder you had already connected in **Knowledge** stays available to your
  other chats when you add it to a project. Connecting a project's folder in
  **Knowledge** later makes it available to them too.
- You see everything on the **Knowledge** page, including what was said in
  projects. The rule is about what a chat may use.
- Code and questions from a group count as other chats.
- A chat in a project that is shared live with a group uses that group's notes. In a
  project shared with nobody it uses no group until you choose one above the message
  box. The project is then for that group, and its chats cannot use another one. See
  [Use a group in a chat](groups.md#use-a-group-in-a-chat).
- Until Sovra has read your projects after it starts, chats cannot look anything
  up. If the projects cannot be read, look-ups are refused rather than allowed.
- Commands you approve in the terminal, plugins and connected services are not
  limited by a project. They keep their own permissions.

The limit is on this computer, between your own chats. A chat still sends what it
looks up to the AI you chose, as any chat does.

## Take things out, or delete a project

- Press an enabled file, folder or note under **Files and notes** to open it in the
  built-in read-only reader inside the project. To add text to a note, use
  `Append to note …` in project chat.
- Under **Files and notes → See all**, press the cross beside a thing and then
  **Remove?** to take it out. Your own files and folders are never touched. A folder that only this project used is also
  disconnected from search.
- Under **Chats → See all**, the cross beside a chat takes it out of the project
  and keeps it. Your other chats can then use what was said in it, except answers
  written in a project that is for a group.
- **•••**, then **Delete project**, asks once more, then puts the project and its chats away. Open
  **Recently deleted** on the Projects page and press **Restore** to bring
  everything back. Until then, what it held stays out of your other chats.

## Share it with a group

This sends one copy, as it is now. To keep a group up to date with what you change
later, use [a live copy](groups.md#share-a-project-live-or-snapshot) instead.

A project is for one group at most once it is shared live or came from a group, because
what that group writes becomes part of it and would go out with your next change. You
can still send any group a one-time copy, since you read exactly what goes each time.

1. Open the project and press **Share**. Choose a [group](groups.md) from the
   list. You can pick any group where you can add things, regardless of which
   group is open on the Groups page. If you have none, press **Open Groups**
   to start or join one.
2. Check who will get the copy. Choose **Everyone** or just one person.
   Everyone includes people who get permission to read the group later.
3. Tick any **Saved work**, **Tasks as text** or chats you want to include.
   All three start off, even when you update a copy. Chats and saved work that can
   hold what these people may not have seen, such as another group's words, stand apart
   below the reason: "These were written with what Family shares. Work has not seen
   that." **Saved work** does not take those along. Tick each one you want to send anyway.
   Choosing other people unticks them again.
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
| Saved work and active tasks if ticked | Meeting notes, reminder settings, archived tasks and boards |
| Chats you tick, without pictures | Other chats and what Sovra remembers |

Meeting titles and actions can appear in the tasks you share. Check the
preview for meeting details quoted in chats or saved work too.

The copy can be up to 512 KB. A recipient finds it under **Groups → Shared**, with
who sent it, and can press **Add to my projects**. Their
project has a note containing the shared text. Their own changes stay private.
If they delete the project they can use **Recently deleted → Restore**.

To send changes, press **Shared** and choose the same group. Check who has it,
select what to include again and press **See what they get → Share this version**.
The audience stays the same. A recipient can press **Get it** to bring their
copy up to date. Any edits they made to the earlier note are kept as
**My changed copy**. If the note was switched off, the new version and
the edited copy both stay off. If the project has no room for both copies,
free a space and press **Get it** again. Your edits stay where they are
until the update succeeds. Choose another group to share a separate copy. If the
project is for one group and you send a copy to another, the page reminds you that
people in the first one may have written parts of it.

**Stop sharing** asks for confirmation. It withdraws that group's document.
It cannot recall a copy someone has already kept. Helpers on computers that
have access to the shared document may use it in ordinary chats too, including
on your computer.

## With a keyboard or a screen reader

Everything on these pages works with Tab, Enter and Escape. Escape goes one step
back, as the arrow beside the title does, and keeps what you typed. A screen reader says
each control's name, whether **Add** and **•••** are open, and
where the keyboard landed after a page changes: "Projects", or "The project" and
its name. **Delete** says "Delete project?" before the second press.

A message that appears on its own, such as "Write something in the note
first.", is read out without moving the cursor.

## Where it is kept

Projects are saved with your chats in Sovra's own database. Copied files and
notes are in `projects` inside the [data folder](configuration.md), readable only
by your user account on macOS and Linux. A removed copy is moved to a hidden
`.removed` folder there. You can have up to 500 projects, each with 200 things.
