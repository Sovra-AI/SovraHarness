# Coding sessions and agents

A **session** is a coding conversation. An **agent** is a helper working on it.
Open **Code → Sessions** to see the conversations in your project. A session
can have several agents. Open it to see what each one is doing.

You can use Claude, Codex, Grok, OpenCode, Antigravity or Sovra's own helper.
For the rest of the workspace, see [Code tab](code-tab.md).

Already running a helper in a terminal? [Find it in your project](#agents-in-other-terminals).

## Using it

1. **New session** (⌘⇧N, or Ctrl+Shift+N). Say what it should do, pick who does the
   work, and press **Start**. The box you write in is one rounded pill with a **New
   session** mark at its start and a round arrow at its end; the arrow is **Start**
   too, and lights up once nothing is missing. Check the project before you start. Choosing a different
   project fills in its last session’s helper and permission setting. **Another folder…**
   starts with **Sovra** and **Ask first**. You can change both here.
   Claude, Codex, Grok, OpenCode and Antigravity start in
   [their own screen](code-tab.md#use-its-own-screen) unless you switch that off.
   **Start and add another** keeps the page
   open for the next one. `/new-session fix the login page` does the same from chat or
   from Code's own message box.
   With no project yet, the same page asks for its folder. **Another folder…** opens
   the computer's folder chooser at the first press; the folder box stays on the
   page, so a path can be typed instead.
   **Who does the work** lists Sovra and every other helper with how it stands
   (*Ready*, *Needs sign-in* or *Not on this computer*) and one button for a helper
   that is not ready: **Install**, **Set up** or **Sign in**. See
   [Signing in to a helper](#signing-in-to-a-helper).
   When **Start** is not available, one line under it says what is missing, once you
   have typed something or pressed Enter: the request, the project folder, or the
   chosen helper's sign-in or install. Enter in the box says the same line and starts
   nothing.
   **Overall goal (optional)**, above **Start**, is for several agents on one job:
   see [One goal for several agents](#one-goal-for-several-agents).
2. **Its own copy.** When another agent is already busy in that folder, the switch
   **Give it its own copy of the project** turns itself on. The agent then works in a
   separate folder on its own branch (a Git worktree), so two agents never write
   over each other. A folder that has no saved history yet can have copies too. The
   first time, Sovra asks on the same page: "To give each session its own copy, Sovra
   needs to save a starting point of this folder (12 files). Save it?" The answers are
   **Save a starting point**, **Start without its own copy** and **Cancel**. Nothing
   is saved before you choose the first, and you are asked once per folder. Files that
   look private, or that hold something that looks like a password, are left out. See
   [A starting point for a new project](#a-starting-point-for-a-new-project).
   With the switch off in a folder where another agent is working, or when that
   folder cannot be copied, Sovra asks before anything starts: "Another session is
   working here. Start anyway, or wait?" **Wait** starts nothing and keeps your
   words in the box.
   Each question takes the keyboard when it opens: Tab reaches its answers, Enter
   presses the one in focus, and Esc starts nothing. Enter alone does not answer,
   so a second press of Enter after **Start** saves nothing.
3. **Sessions** (⌘⇧A or Ctrl+Shift+A) shows the current project's sessions.
   In Code, type `/coding-sessions`. In Chat, send `/coding-sessions` and
   choose **Open Sessions**. Choose the provider and open the main session
   to see its subagents. Use **Needs you** to go straight to requests. [Helpers started elsewhere](#agents-in-other-terminals)
   appear alongside sessions you started in Sovra.
4. **Notifications.** For agents started in Sovra, the bell, the computer and a
   connected phone say when one needs your OK, has a question, finished or got stuck.
   Select a notification to switch to its project and open the session.
   Opening a session marks its news as read.
5. **Bring into project.** Offered each time an agent in its own copy finishes, on
   its pane and under its conversation (or `/bring-in 2` for session 2). On the
   computer, check the destination folder and the examples of files the agent
   worked on. Choose **Cancel** to leave everything alone, or **Bring into project**
   to include all the work from this copy. If it changed nothing, Sovra says there is nothing new to
   bring in and stops offering it. Uncommitted work is committed first, without what
   tools leave behind and make again (`__pycache__`, `node_modules`, test caches).
   When something stands in the way, the project is left exactly as it was and the
   card says what to do next: see
   [When work can't go in yet](#when-work-cant-go-in-yet). Own copies need Git 2.38
   or newer. A pane warns early when two agents changed the same file.

The two shortcuts work anywhere in Code, including straight after Code opens and
after a panel such as **Terminal** is closed. The older shortcuts still work.
`/coding-agents`, `/all-agents` and `/my-agents` open **Sessions** in Code, and
`/new-agent` opens **New session**. In Chat, these shortcuts on their own show
the same help and actions as the newer names.

### Where each agent works

In **Code**, open **Projects** to change folders. If two projects are called
`shop`, the list shows what tells them apart, such as `north/shop` and
`south/shop`. Hover over a project for the full path. **All projects** shows
sessions from every folder together.

Read the line under a session's name in the list or on its pane. **Project**
means it uses the project's folder directly. **Own copy** means it works
separately. **Worktree** means you opened a linked Git folder directly.
It stays yours, so you can work in it without giving Sovra control of
its removal. If the folder has Git history, the line also shows the current
branch, such as `feature/maps`. **Detached at** followed by a short code
means the folder is on a specific saved version. A folder without Git just
says **Project folder**.

Open the session and choose **More** for its full folder path, the name of
its branch, and its shared goal if it has one. An own copy's path is marked
**Worktree**. The unsaved count covers the whole checkout, including edits
made by anyone else using it. See **Saving your work** for the files.
After switching branches outside Sovra, choose **Advanced → Check again**
to refresh. **Advanced** also shows the branch it tracks and how
many saved changes it is ahead or behind, when available. This reads
local Git information without contacting a server. Agents in the same
folder share a branch, while other copies keep theirs. See [Git's status guide](https://git-scm.com/docs/git-status)
and [worktree guide](https://git-scm.com/docs/git-worktree). Sovra uses
[Git's folder information](https://git-scm.com/docs/git-rev-parse) to
identify linked folders, including when you open a subfolder.

### When work can't go in yet

**Bring into project** never leaves the project half changed. It works out first,
without touching the project, whether the work fits; when it does not, nothing in
the project changes and the session's card (its pane and the note under its
conversation) says why in plain words, with one button for the way forward.

- **Two agents changed the same lines.** The card names the files and, when Sovra
  can tell, the agent whose work, already in the project, changed them: the one that
  made those changes, not an agent that only updated its copy from the project ("“Fix the
  footer” and “Fix the header”'s work, already in the project, changed the same
  lines in page.html"). **Ask session 2 to fit its work to the project** sends that
  agent a fixed request written by Sovra: take the project's latest work into its
  own copy, keep both sides' changes, check the project still works, save the
  result in its copy, never touch the project folder, and say in one sentence when
  it is done. The conversation shows it as "Sovra asked this session to fit its work
  to the project." When the agent has finished, **Bring into project** is offered
  again. The button is not there while the agent works; the same request is refused
  then too.
- **The project folder has changes that are not saved yet** in files this work
  changes too (an edit you made yourself, or a new file with the same name). The
  card names those files. **Save these changes…** first shows every file it would
  save, by name, and saves only after **Save these changes** is pressed: exactly
  those files, as one step of the project's own history called "Saved by Sovra
  before bringing a session's work into the project". The files themselves do not
  change, nothing else is saved, and anything you had staged yourself stays staged.
  Your own checks before a save (hooks) and signing are not applied to this step.
  If Git has no name or email set, Sovra uses "Sovra" and `sovra@localhost` for
  this one step. It is refused while an agent works in the project folder itself,
  since its half-written files could be saved too, and when the unsaved files are
  no longer the ones you were shown. Unsaved files the work does not touch never
  stop it and are left alone, with one exception: when the project has moved on
  since the agent's copy was made, files you have staged yourself are named too,
  because the work cannot be joined to the project's latest work while they are.
  A file whose changes add something that looks like a password or key is named
  first in that question, because once it is saved it is hard to take out. If one
  gets a password after you were shown the list, nothing is saved.
- **The work holds something that looks like a password or key.** Sovra looks at
  everything the work would add to the project's saved history: the files as they are
  now, and the steps the session saved on the way, since a password it took out again
  is still in the earlier step. The card names the files and nothing in the project
  changes. Ask the session to take it out, also from the steps it has saved, then
  bring the work in again. If it is not a real password, **Bring in anyway…** names
  the files and brings the work in after your yes at the computer. A password that the project's
  history already holds in that file is not asked about again.
  [Some things are not checked](#what-the-password-check-does-not-see).
- **The project folder has files kept only on this computer** (ones the project is
  set to leave out of its saved history, such as a settings file with your own keys)
  where the agent's work adds files with the same names. Bringing it in would
  replace them for good, so nothing changes and the card names them. Move or rename
  them in the project folder, or ask the agent to leave them out, then bring its
  work in again. **Save these changes…** is never offered for them, so private files
  never go into the project's history.
- **It stopped part way.** A check of your own, or a file changed at that very
  moment, can still stop it in the middle. Sovra undoes it at once and says so:
  the project is exactly as it was. If Sovra was closed in the middle of bringing
  work in, the next **Bring into project** for that agent finds the half-finished
  step, undoes it and says so. Only a step Sovra itself began, and still exactly as
  Sovra left it, is undone. Anything else, even your own joining of this agent's
  work with fixes you staged on top, is never undone: Sovra asks you to finish or
  cancel it first. When something stopped it before anything was joined, Sovra says
  that nothing in the project was changed. When Sovra cannot read the project or the
  agent's copy just then, it says so in plain words and keeps Git's own message for
  the log.
- **The session’s copy is still fitting things together** (it was stopped half way
  through): Sovra names the files and asks you to let the agent finish first.

**Update this copy from the project.** Once other work has been brought into a
project, the agents still in their own copies have the older version. Their cards
say "The project has new work in it since this session's copy was made." and offer
**Update this copy from the project** (or `/update-copy 2`). It sends the same kind
of fixed request: take the project's latest work into the copy, keep both sides'
changes, and say when it is done, so agent B sees agent A's work once it is in.
Sovra checks this when Sovra starts, after each agent's turn, and for the other
copies each time work is brought in. It is not offered, and is refused, while the
agent works. Nothing in the project folder changes.

### A starting point for a new project

A session's own copy is made from the project's saved history. A folder you made
today has none, so Sovra offers to save one: the folder as it is now becomes the
starting point every copy is made from.

- **You are asked first, with the number of files.** **Cancel** saves nothing and
  puts your request back in the box. **Start without its own copy** saves nothing
  and starts the session in the folder itself.
- **What is saved.** Every file in the folder except what the folder's own
  `.gitignore` leaves out, what tools make again (`node_modules`, `__pycache__`,
  `.pyc` files, test and lint caches, `.DS_Store`) and files that look private.
  An empty folder can be saved too. It stays on this computer: Sovra sends it
  nowhere.
- **Files that look private are left out.** These names usually hold a password
  or a key: `.env` and `.env.*` (but not `.env.example`, `.env.sample` or
  `.env.template`), `*.pem`, `*.p12`, `*.pfx`, `id_rsa*`, `id_ed25519*`, `.npmrc`,
  `.netrc`, `.pypirc`, and the folders `.aws` and `.ssh`. The question says how
  many were left out. The files stay in your folder untouched, but an agent's own
  copy does not have them, and they are left out of everything saved in that
  project afterwards (Sovra writes the names to `.git/info/exclude`). A file you
  had already added to the history yourself stays in it.
- **Files that hold something that looks like a password or key are left out too.**
  Sovra also looks inside the other files, on this computer. The question names
  each file in which it saw one, with a box to tick. A file you do not tick is left
  out of sessions' copies and of everything saved in the project later, like the
  ones above, also when you had added it to the history yourself. Sovra writes its
  path to `.git/info/exclude`; remove that line to have the file saved again. Tick a
  file when what Sovra saw is not a real password, for example an example key in a
  guide. If another such file appears before the save is done, nothing is saved and
  you are asked once more, with your ticks kept. See
  [What the password check does not see](#what-the-password-check-does-not-see).
- **How.** Sovra starts a Git history in the folder when it has none (`git init`) and
  saves one state called "Starting point saved by Sovra". Your own settings for
  signing what you save, and checks you run before a save (hooks), are not applied
  to this one save. If Git on this computer has been told no name or email, Sovra
  sets "Sovra" and `sovra@localhost` for that one project, once the save has
  worked, so later **Bring into project** works.
- **If saving fails**, for example because another program is writing in the
  folder, Sovra puts the folder back as it was: a history it had just started is
  removed again, and in a history of your own only what you had added yourself
  stays added. It says so and offers to start the session without its own copy.
- **Undoing it.** The starting point is the hidden `.git` folder inside your
  folder. Deleting that folder removes the saved history without touching your
  files. Bring in or remove sessions' own copies first: they are made from that
  history and cannot be brought into the project once it is gone.
- **When Sovra refuses.** It does not save a starting point, and says what to do
  instead, when the folder is part of another project that has nothing saved yet
  (start a session in that project first), when it holds other projects that keep
  their own history (choose the folder of one project), when it would hold more
  than 20,000 files or more than 1 GB (choose the folder of one project, or move
  large files out), or when the folder is a place where many things are kept
  rather than one project: your home folder or a folder above it, a general
  folder directly inside it (Desktop, Documents, Downloads, Pictures, Music,
  Videos, Movies, Public, Library, Applications, by their English names), or a
  hidden settings folder directly inside it such as `.ssh` or `.config`. A
  project folder inside Documents or on the Desktop is fine. The page then asks whether to
  start the session without its own copy; when another agent is working in the
  folder it asks "Another session is working here. Start anyway, or wait?" with the
  reason under it. A folder inside a project that
  already has saved history needs no starting point: the copy is made of that project.
- **From a phone** nobody can be asked, so a start with its own copy in such a
  folder is refused with the reason. Start it once at the computer.

### What the password check does not see

The check before a starting point, before **Save these changes** and before **Bring
into project** is a help, not a guarantee. It runs on this computer and sends nothing.
It does not see:

- a password in a file that is not plain text, such as a picture, a PDF, a Word or
  Excel file, a zip or a database;
- anything after the first 1 MB of a file;
- a password that does not look like one. It knows private key blocks, the usual forms
  of keys from well-known services, and long random-looking values after a name such as
  `password`, `api_key` or `DB_PASSWORD`. A short password or one made of plain words can
  be missed;
- what you save yourself with **Save a checkpoint…** or in a terminal, and what an agent
  saves itself, until you bring the work of its own copy in.

Keep real passwords in a file that the project leaves out, such as `.env`. A password
that did get into the saved history should be changed where it is used: taking the file
out later leaves it in the earlier steps.

## Signing in to a helper

For **Google Antigravity**, open **Code → New session → Who does the work**
and choose **Antigravity**. For an existing session, use **More → Who does the
coding** or type `/coding-helper antigravity`. The [setup guide](code-tab.md#google-antigravity)
explains how to install it and what its own permissions allow.

Sovra, Claude, Codex, Grok, OpenCode and Antigravity each stand in one of three states: ready,
needs sign-in, or not on this computer. Sovra learns that a helper needs sign-in
from the helper itself: when the list of helpers is checked it starts each helper's
program that is already on this computer and asks it to open an empty conversation
in an empty temporary folder, which a helper nobody is signed in to refuses; and
whenever a real request is refused for that reason. No request is sent to any AI
service for this check. Claude and Codex, when they start through `npx`, are not
started just to look, because that could download them; for those Sovra learns it at
the first request.

The list is on **New session**, under **Who does the work**, and Sovra checks it each
time that page opens. Each helper that is not ready has one button:

| The helper is | Button | What it does |
| ------------- | ------ | ------------ |
| Not on this computer, and its maker has an installer (Grok, OpenCode; not on Windows) | **Install** | Runs the maker's own installer. You need neither an open session nor an AI model. |
| Antigravity is missing | **Set up** | Opens [Google’s installation guide](https://antigravity.google/docs/getting-started/?tab=cli). Choose the CLI, then reopen **New session**. |
| Claude or Codex without Node.js, or Grok or OpenCode on Windows | **Set up** | Adds the helper's plugin and walks you through it in chat. This needs a capable chat model. |
| Needs sign-in | **Sign in** | Opens the helper's own sign-in, described below. |

A helper that is not ready can still be chosen; **Start** then stays unavailable
and the line under it names the button to press. Pressing a helper's button also
chooses that helper.

The same **Sign in** button stands above a session whose helper
is signed out, for example after a request failed with "Claude isn't signed in on
this computer yet. Press Sign in to Claude." On the Sessions page the message is
shown in the session's pane. Open the session to reach the button.

**Sign in** needs no open session and no AI model. Sovra asks the helper for its own
sign-in when it offers one (the maker's page opens in your browser). While it
waits, **Stop signing in** ends the waiting at once, and **Sign in** can be pressed
again. One press waits at most five minutes in all; when the helper does not
answer a sign-in it offered, Sovra goes on to the tool's own login command.
Otherwise Sovra runs the tool's own login command in a terminal shown on the same
page, in your home folder, and you answer the tool's questions there. **Close**
stops it, and Sovra then asks the helper whether you are signed in. The terminal
goes away when the sign-in ends. Sovra waits for the login program’s result, even
if the terminal stops showing output first. When the login command ends without signing
anybody in, the helper's row says so ("Signing in to Grok didn't work: its sign-in
ended before it was finished. Press Sign in to try again.") instead of only
showing the button again. A sign-in is started from the computer itself, never
from a connected phone:

| Helper | Command Sovra runs |
| ------ | ------------------ |
| Claude | `claude auth login` |
| Codex | `codex login` |
| Grok | `grok login` |
| OpenCode | `opencode auth login` |
| Google Antigravity | `agy login` |

What you type goes to that program only. Sovra never sees or stores a password or
key. When the command is not on this computer (Claude or Codex started through
`npx` without their own program installed), Sovra cannot open the sign-in itself
and says so; the button becomes **Set up**, and the helper's plugin walks you
through it in chat, as before.
`/coding-helper sign in Claude`, from chat, the Skills page or Code's own message
box, opens **New session** and presses that helper's **Sign in**. For a helper that
is not on this computer it says which button to press first.

After **Install** has worked, Sovra asks the new helper whether anybody is signed
in before its row is shown, so a helper that is new here reads *Needs sign-in*
rather than *Ready*.

A helper that turned a real request away for sign-in keeps reading *Needs sign-in*
until a sign-in has worked or a request has gone through: the routine check cannot
clear that, and **Sign in** then goes straight to the helper's sign-in or its
login command without asking the helper first whether you are signed in. A routine
check that answers while a sign-in is under way changes nothing on screen.

Not yet checked against the real tools: whether each one refuses an empty
conversation when nobody is signed in, and which sign-in each offers by itself. A
helper that accepts the empty conversation while signed out reads *Ready* until its
first request fails, and then shows **Sign in**.

## Projects

A project is a folder your agents work in. Open **Projects** to switch
folders or choose **All projects** for every folder. The list holds only
projects; their sessions are on the [Sessions page](#the-sessions-page).

- **Choose a project.** Folder counts include saved terminal conversations.
  A session and its helpers count once. Work you put away stays out of the
  count. Select a folder, then **Sessions** to see what is in it. Open
  **Sessions → Saved** for both saved conversations and archived work. Agents
  in other projects keep working.
- **Something waiting elsewhere.** A project where an agent needs you, could not
  finish or finished shows a bell mark and a few words beside its name, such as
  *1 needs you*. The bell in the top bar and the computer's own notification say what
  it is; clicking one switches to that project and opens that session. Opening a session
  by number or with **Go to the one that needs you** can take you to a
  different project too. Next and previous pane stay in the current view.
- **Several sessions in one project.** **New session** starts in the project in front;
  its project picker can still choose another, which then comes to the front.
- **New project** opens the Start page. Press **Choose a folder…** to browse this
  computer and select a folder or Git repository. An empty folder works too. Cancelling
  the picker leaves your work alone. If you type a new path, check the full destination
  before pressing **Create the folder**. Starting a session with a missing folder also
  asks before creating it. Cancel to keep your request and correct the path.
- **All projects** shows the sessions of every project on the Sessions page. Select a
  folder to return to just its sessions. Same-named projects show their paths. Choosing a project
  never switches a Git branch, moves files or stops another project's work.
- **Remembered.** Code opens on the project you chose last, also after Sovra
  restarts. It only reopens sessions from that project.
- **When there is nothing yet.** With no project, the list says so and offers
  **Open a project**. If you see *No sessions in this project yet*, choose
  **New session** and say what you want done.
- **A long list.** With more than six projects the list shows the one in front, every
  one where something waits, and others up to six, then **Show all projects**. The
  **Find a session or project** box searches by name or folder. A project that holds a
  matching session shows too; pressing it opens the Sessions page on that search.
- **Tidy the list.** An unselected project with no recent or live sessions
  has an **×** that takes it off. Nothing in its folder changes. Its saved
  and archived sessions stay. Opening a session there again brings it back.
- **Which project is in front** shows beside **Sessions** on the Sessions page. Pressing
  it opens the list of projects, also in a narrow window where the list is folded away.

### How projects and Git fit together

Choose **Git** in Code or type `/project-git` in Chat. If **All projects** is
selected, pick a project. The view follows your selection in **Projects**.

- **Branches** starts with the current folder. Each worktree is a separate
  folder. Expand one to see the branch, last commit, open Sovra sessions
  and live external sessions using it. Older external conversations are
  under **Sessions → Saved** because a folder can change branches.
  Open a session to continue the conversation. **Changed files** shows up to
  100 paths, with changes already staged for a commit marked separately.
  A changed submodule appears as one folder, even when your usual Git
  settings hide it. A folder Sovra has not checked has an unknown status.
- **Other local branches** lists branches without a worktree. Search by
  branch, folder, session or commit. A row can also copy the branch name or
  folder path. Outgoing commits are local. Incoming ones are on the tracked
  branch as of the last fetch.
- **History** draws the recent commits on the current branch. Lines trace
  how the work came together. Open a commit to see the author, date and
  previous commits. **Copy ID** copies the full commit identifier. When
  branches point to it, **See branches** finds them in the branch list.
  Browsing history leaves your files and current branch alone.
- **Refresh** reads the local repository again. It leaves files and branches
  alone and does not contact a remote. Tracking information reflects the
  last fetch. Change details are available for folders open in Sovra.
- **Review pull** shows which remote branch feeds the current branch.
  If the last local record of that branch is missing, you can still review
  the pull. For a branch tracking another local branch, use **Review merge**
  to bring in its work. Only **Pull updates** contacts the remote. Sovra uses a
  [fast-forward only](https://git-scm.com/docs/git-pull) update. If both sides
  have new work, the remote tracking information may change, but your branch
  stays where it is. Review the two histories in Git before continuing.

To bring a finished feature into the project, commit the work you want to
include in the feature folder. Open the project folder that should receive it.

1. Choose **Review merge** on a worktree or another branch. Check **From**
   and **Into current branch**. Review the commit count and files. On desktop,
   the review also shows up to five recent incoming commit titles when available.
   The [preview](https://git-scm.com/docs/git-merge-tree) leaves the working
   files untouched.
2. Optionally enter instructions, such as “Run the tests and check sign-in”.
   Follow them yourself or choose **Ask helper** when an idle helper is on
   that branch. Review its reply and open the review again. Confirm the steps
   are done. Sovra relies on your confirmation and never runs the text as Git.
3. Choose **Merge now**. Follow the checks and result on screen. Sovra can
   [move the branch forward or create a merge commit](https://git-scm.com/docs/git-merge).
   It keeps the source branch and worktree and never pushes.

If Git stops, read the reason. Commit or set aside local changes in the
destination, finish any existing Git operation, or resolve conflicting edits
on the feature branch. Choose **Check again** for a fresh review. A changed
commit needs a new approval. On a paired phone, open **Git** for the project
in **Sessions**. The computer does the checks and updates.

When two helpers work on one feature, give both the same **Overall goal**.
To keep their edits separate, give each an **Own copy**. Check the branch
on the session and open **More** for its full folder. Two folders can belong
to the same repository and still have different branches and unsaved changes.
Opening an existing worktree independently never gives Sovra permission to
remove it.

The folder picker follows [GitHub Desktop’s local repository flow](https://docs.github.com/en/desktop/adding-and-cloning-repositories/adding-a-repository-from-your-local-computer-to-github-desktop).
The choice between one project and all projects follows [VS Code’s repository view](https://code.visualstudio.com/docs/sourcecontrol/repos-remotes).
Sovra reads [Git status](https://git-scm.com/docs/git-status) for the current
branch, detached commit and changes. It compares the private and shared Git
directories reported by [git rev-parse](https://git-scm.com/docs/git-rev-parse)
to identify [linked worktrees](https://git-scm.com/docs/git-worktree).

The rules (which projects are listed, which one is in front, what a mark says) are in
`sovra-core/src/code/projects.rs`. The choice is saved in `code/projects.json` in
Sovra's data folder.

## The Cockpit

**Code → Cockpit**, or `/cockpit` in chat or in a session's message box, opens the
Cockpit for the project in front. It is also on **Skills** as **See which coding
session needs you**. The tab shows how many of the project's sessions wait for you.

- **The title row** names the project and its branch, then counts what waits: sessions
  that need an answer, that are stuck, whose checks fail, and that are ready. Pressing a
  count shows the first such session. With nothing waiting it says **All clear**.
  Each count is a filled pill with its own shape before the words: a dot, a triangle
  or a tick. **All sessions** (the E key) shows what every session is working on and
  **New session** (the N key) starts one in this project; a narrow window keeps their
  two signs.
- **The presence bar** lists every session of the project in number order. A session's
  first line is the name of its work: the folder of its own copy, else the name the
  session has, and "project folder" only for a session that was never named. Under it
  are its number and which tool runs it, then one line that says what kind of line it
  is: "Asks to run npm test" or "Asks: which colour?" for a request, "Stuck: …" with
  the reason, "Finished: 3 files changed" for finished work, what it is doing with
  nothing before it while it works, and "Ready for a task" when it has nothing to
  say. A session that does nothing and needs nothing is called **Idle** here (the
  Sessions page says "Earlier"). The session that has
  waited longest for you is in front when the page opens; pressing another shows that
  one. Each session has a round mark with the letters of its program: **Cl** for Claude,
  **Cx** for Codex, **Gk** for Grok, **Oc** for OpenCode, **Ag** for Antigravity and **S**
  for Sovra's own helper. The ring round the letters says how the session stands: whole
  and amber when it needs you, dashed and red when it is stuck, whole and green when it
  is ready, one violet arc while it works and grey dots when it is idle. A session that
  needs you, is stuck or is ready also has a small solid badge: a dot, an exclamation
  mark or a tick. In a narrow window a session is that mark alone. The session in front
  is a tab in the colour of the page, with a violet line along its top. On a wide page
  the sessions share the bar evenly from its start, and a seat is never wider than a
  seat: one or two sessions are one or two seats, with the rest of the bar empty.
  Where they do not all fit the row scrolls sideways
  and the bar ends with **All 9** (with the number of sessions), which shows every
  session in a list.
- A session run outside Sovra that needs you is named in a line under the title, with
  **Manage sessions**, which opens the Sessions page.
- **The session in front** stands under the presence bar: who it is, how long it has
  waited, where it works, its goal and the last thing said, and "Needs you 1 of 3" with
  previous and next. **More** shows the whole goal and opens the full conversation or the
  Sessions page.
- **Its card** shows what it needs. A step that waits shows the exact request with
  **Allow once**, **Always allow**, **Tell it what to do instead** and **Deny**. A
  short request is one chip after the card's first words, and the verb is said once:
  "Wants to run" and then `touch notes.txt`, "Wants to read" and then the file. A
  request in another program's own wording, or one of several lines, is shown whole,
  and a step that changes files says "Wants to change" over the change itself. A
  question with a few answers is answered with one press; a stuck session offers **Give
  a hint** and **Leave it for now**; an interrupted one **Carry on** and **Leave it**; a
  finished one says what it said and whether its changes are saved, with **Save
  changes** and, for a session that worked in its own copy, **Bring into project**. In
  the moment after the screen moved the answers are dim and a press is not taken, and
  the page says so. When **Save changes** cannot be pressed, or a save failed, the card
  says why and what to do. **Tell it what to do instead**, **Type your own answer** and
  **Give a hint** make the message box under the card ready for your words and put
  the keyboard there.
- **The message box** is one rounded box at the foot of the page. A chip inside it
  says who the words are for ("To #1 checkout-validation": the session's number and
  the name of its work), the empty box says "Reply to #1 Claude", and the round arrow
  at its end sends. Long words make the box taller; on a narrow page the words go
  under the chip. Enter or the arrow sends what you typed to the session in front at
  once; a message is never held. A command such as `/goal`
  works as it does in the conversation. A message never moves the screen unless it
  dealt with what the session waited for: a hint to a stuck session shows the next
  one that waits, with the keyboard still in the box, and a message to a session
  that works or has a request open changes nothing on screen. After **Tell it what
  to do instead** or **Type your own answer** the box says so, and what you send
  from it is an answer, so it is held 5 seconds like every answer; **Cancel** puts
  your words back in the box, still as that answer, so you can fix them and press
  Enter again. While so the chip is amber and says what the words are ("Instead of
  this step, for #1"); the round **x** beside it (**Write a message**), or Esc, makes
  it an ordinary message again. Each session keeps its own draft: move to another
  session and **Draft kept for #1 checkout-validation**, at the far end of the row
  over the box, brings you back to it; words you typed to start a session show there
  as **Draft kept for a new session**. The same row says how many messages the
  session has not read yet ("1 message waiting: Claude reads it when its current
  step ends"). The arrow is quiet until the box holds something, and when what you
  typed could not be sent the reason is said under the box. The paperclip in the box
  opens the full conversation, where files are attached.
- **A held answer** is one line under the card: "Allow once for #1 Claude · sends in
  4 s. Now showing #2 Codex." **Cancel** (or Esc) takes it back and returns to that
  session; **Send now** sends it without waiting. Once sent, the line says so and
  **Back to #1** shows that session again; the line stays until you put it away or
  move to another session. **Cancel** and **Back to #1** show their key, Z. A
  request that arrives while another session is in front is a line of the same kind
  with its state's colour down its side. If the request was answered somewhere else in the
  meantime, nothing is sent and the line says why. In a narrow window the line
  stands between the card and the files, and the page scrolls by itself so that
  **Cancel** is on screen the moment an answer is held.
- **A request that arrives** while a session is in front never takes the screen. It
  shows as one line ("#3 Grok finished. Nothing here moves. It is 2 of 3 in line.") with
  **Show it**.
- **The rail** beside the card lists the files the session edited, with the file the
  waiting request is about first and filled in amber, with why in words. The heading
  counts them, or says **none** over "Nothing changed yet." These are the files the
  session changed with its own edits; **Changes** is what its folder holds. A command
  the session ran can change a file too, and so can someone else at work in the folder,
  and Sovra cannot tell which it was. So when the session edited no file itself and
  the folder has changes, **Files edited** is left out and **Changes** says what is
  there: the rail never says "Nothing changed yet" over "Not saved yet: 1 file
  changed". Under **Changes** it says
  whether the session's changes are saved, and where the ones that are not saved are
  ("Not saved yet: 4 files changed in checkout-validation."). For a session that
  works in its own copy it also says that the project itself has not changed yet, in
  the words the Sessions page uses. A session that changed nothing, in a folder where
  everything is saved, has no **Changes** part. Sovra does not read test results yet,
  so the rail says nothing of checks. In a window with no room beside the card it is
  one line under the card ("Files edited 6 · Not saved yet: 6 files changed", or the
  part about the changes alone where **Files edited** is left out) that opens in
  place when pressed; opened there, the list stops at six files and says how many
  more there are.
- **The conversation** under the card is one chat of every session of the project, in
  time order. The session in front is read in full: what it wrote stands under its
  program's letters and its name, model and place; what you told it is a bubble at the
  far side under "You to #1 checkout-validation"; each run of steps is one row on a
  rail ("Took 11 steps · last: Ran npm test") that opens to one line per step, and one
  finished step reads the same way ("Took 1 step · last: Ran a command (exit 0)"); what
  Sovra notes has a tick before it. Every other session is one line (its letters, its
  name and what was said or done) and pressing the line shows that session. That line
  is the first thing the session said: a reply that is only a block of code is told
  by what is in the block, never by the line that opens it. A time
  stands beside a row only where one was recorded: rows of conversations saved
  before Sovra kept times come first, under **Earlier, time not recorded**, and get
  no time. **Everyone** and **Only #1**, at the right of the heading, switch between
  that chat and the session in front alone; Everyone is what a project starts with.
  At the start of the row over the message box, **Next: #2 Codex**
  with what it asks and how long it has waited shows that session when pressed. When
  the session in front waits and no other does, the line says "After this, nothing
  else needs you." In front of a session that does not wait, with nobody waiting,
  there is no such line. What a command printed is never shown,
  and the request on the card is not repeated. The conversation scrolls by itself, in
  the room left under the card, while the rest of the page stays where it is. Scrolled
  up, even a little, you are left where you read; back at the end you see new lines.
  Each session keeps its own place. A long reply
  kept only in part ends with a button, **Open the full conversation to read all of
  it**. When the saved conversation cannot be read, the page says so and why, with
  **Try again** and **Open full conversation**; the card above still answers the
  session.
- **With nothing in front** the page says **Nothing needs you**, how many sessions work
  and how many are idle, and lists what every session is working on, one row each:
  its program's letters in the ring of its state, the name of its work over who does
  it, then what it is for over what it is doing (a narrow page leaves out what it is
  for). Pressing one shows it. The moment a
  session asks, it comes in front. **All sessions** shows the same list
  while something waits, with **Back to what needs you**. At the foot of the page is
  the same rounded box as a session's, with the chip **New session**; a list longer
  than the page scrolls over it, and the box stays where it is. Say what
  you want done and press Enter or the arrow, and a session starts in this project
  with the choices **New session** would make by itself for a fresh request, while
  the Cockpit stays: the helper that did the project's last session does the work
  (Sovra's own when that one is not on this computer), it is named after your
  sentence, it joins no goal, and it works in its own copy when another session is
  at work in the folder. Whatever you left in the **New session** form (a request,
  a name, a goal) stays there untouched. When the form has something to ask first,
  or the session could not start, the **New session** form opens with your words in
  it; if that form already holds a request of yours, the Cockpit keeps your words
  in its line and says the reason under it instead. A request that arrives while
  you type there does not take the screen; it is one line with **Show it**. When
  the Cockpit itself put the keyboard in that line (you answered the last waiting
  session from the message box) and you have typed nothing, the next request
  still comes in front. A project
  with no session yet says **No sessions yet** over the same box, with **New
  session** for the form with every choice.
- **From the keyboard.** While the card itself has the keyboard (it does after each
  answer, and Esc in the message box returns to it): **A** allows once, **Shift+A** always
  allows, **D** denies, **I** is what to do instead, **1** to **9** pick an answer to
  a question, **S** saves a finished session's changes, **B** brings its copy into the
  project, **J** and **K** show the next and the previous session that waits, **R**
  goes to the message box, **E** shows all sessions, **N** opens **New session**, and
  **Z** or Esc cancels a held answer.
  A letter typed in any box is only a letter, and Enter never answers a request
  unless a button has the keyboard. A key pressed in the moment after the screen
  moved is not taken. The card shows a thin edge while it has the keyboard after a
  key was pressed; the list of the screen with nothing in front shows none round
  itself, and the row or button the keyboard moves to shows it. A window that is
  wide and tall enough names, in a line under the page, the keys
  that work on what is in front: no **A** or **D** where nothing waits to be
  allowed, and no line at all for a question with several parts, whose card has a
  text box and takes no letters.
- **In any window.** On a wide monitor the card, the conversation and the message box
  are one column no wider than a page is read at, with the rail beside them. In a
  narrow window the rail is one line, the answers stand under each other, and each
  session in the row is its round mark. In an ordinary laptop window everything is
  on the page at once and only the conversation scrolls; so that it has room, the
  line that names the keys is left out (each key is on its button) and the line
  under the goal ("You last said …") is read under **More**, since the same words
  are the newest rows of the conversation right under the card. In a low window
  the page is one scroll,
  with the message box straight under the card and the conversation after it.

An answer that is still held when Sovra quits is not sent: the request waits, and is
asked again when you come back. When a paired phone opens a session, the computer
leaves the Cockpit for that conversation, unless an answer is held or you are typing
there; then the Cockpit stays.

The Cockpit has no terminal. Code still opens on the conversation, and the Sessions
page is unchanged.

<a id="the-agents-page"></a>

## The Sessions page

**Code → Sessions** groups the selected project's sessions by the tool
or connection running them. A Claude model used through OpenRouter appears
under **OpenRouter**. The **Claude Code** tool has its own group.
Archived Sovra sessions without a recorded connection appear under **Sovra**.

1. Choose a provider. Each row tells you how many sessions and subagents
   it has and which need attention. With just one provider you already see
   its sessions. **View all sessions** brings the providers together.
2. Open a main session. For an external tool the main conversation and its
   subagents appear together. A further indent means a helper delegated
   part of its task. Choose a subagent to see its activity and any requests.
   **Open main session** returns to the conversation that assigned the work.
   Helpers with no verified parent stay separate by provider and project.
3. For tasks delegated inside Sovra, open the subagent list below the
   conversation to see each task and its report. Send messages and answer
   requests in the main conversation. Older saved tasks without delegation
   information remain visible as ordinary tool calls.

Choose **All projects** to see work across folders. From the provider
list, search by task, helper, folder or branch across providers. Within a
provider those filters apply to that provider. **Needs you** takes you to
requests and reported waits, including those from subagents. **Live** finds
open external sessions and active Sovra tasks. **Saved** finds previous work.
**All** clears the status filter. **Show more** reveals more results.
**Back to sessions** keeps your place. **Providers** or the **Sessions** tab
returns to the provider list and clears the filters.

A running program can be idle. Activity and titles can be missing or out of
date. Check the project and action before deciding.

**Refresh** looks for sessions of other tools again. It says **Looking…** while it
searches and then what it found, such as *Up to date. Nothing new; 4 sessions from other
apps.*, so you can tell it worked when nothing changed.

<a id="name-a-session"></a>

**Name a session.** A session takes its name from your first request until you give it one
of your own:

- When you start it: type a **Name** on the **New session** page. It is optional.
- Over its conversation, under **More** or with `/rename <name>`.
- In the list of sessions: the pencil at the end of its row.

Sessions of other tools (Claude Code, Codex and the others) can be named in the list and
beside the open session's title. That name is only for you: Sovra keeps it on this
computer and changes nothing in the other tool. Save an empty name to go back to the
tool's own. A session can be named once its first message is sent.

The navigation follows [VS Code’s session filters](https://code.visualstudio.com/docs/agents/run/sessions/organize-sessions)
and [W3C’s disclosure guidance](https://www.w3.org/WAI/ARIA/apg/patterns/disclosure/examples/disclosure-navigation/).
The [commit graph](https://code.visualstudio.com/docs/sourcecontrol/history)
keeps commit details one click away.

Choose **Live panes** for side-by-side controls for helpers started in Sovra.
**Overview** returns to the list. The following controls apply to those panes.

- **Starting with one session.** With one session and no open terminals, its pane
  sits in the middle of the page. **Ready for a task** means you can type in
  the box or choose **Explain project** or **Review changes** to fill it with
  an example. The examples only appear when the box is empty. Edit the message
  and press the round arrow (**Send**) when you want the agent to start. A single
  pane is as wide as a conversation is read at, and its replies are no wider than
  prose is comfortable to read.
- **Details** shows the working folder, the project folder if it differs,
  permissions and the model. As the agent works, look here for its first request,
  the current step in its plan and up to three files it changed. Select the
  session's title to see the whole conversation. On wider screens a single session's
  details open automatically unless it needs your answer. You can hide or show
  them without leaving the page or losing your draft.

- **Each session started in Sovra has a number.** It gets the lowest free number when it starts and
  keeps it, also after Sovra restarts, until you archive it. Panes stand in number
  order. The first nine sessions by number always have a pane, and no pane changes
  its place in that order because an agent starts working or needs you; a row only
  grows taller to show what its agent waits for. A session numbered ten or above
  joins, at its place in the order, while something is happening to it. The list at the
  left shows the same number on each row and stays grouped under **Needs you**,
  **Couldn't finish**, **Finished**, **Working** and **Earlier**.
- **Sessions that share a goal stand together.** Once any session has an
  [overall goal](#one-goal-for-several-agents), the page and the list at the left
  put each goal's sessions under a heading, **Goal:** and the goal's first line. The
  goals come in the order of their first session's number, then **Other sessions** for
  the ones without a goal. On the page a goal's panes never share a row with
  another goal's, and stay in number order under their heading. In the list,
  **Needs you** with its count stays first, above every goal, and holds every
  session that waits for you whichever goal it is on. Under each goal come that
  goal's other sessions, and every row keeps its mark and its words. **Other
  sessions** keeps **Couldn't finish**, **Finished**, **Working** and **Earlier**
  with their counts, counted among the sessions without a goal. With no goals, both
  look as described above. The keys that
  go to the next and the previous session follow the numbers, which is the order on
  screen unless sessions of different goals were started in turn.
- **How many show.** As many panes stand side by side as fit, each at least 25rem
  wide and never more than four across: four on a wide monitor, two in a
  1280-pixel window. More sessions make more rows and the page scrolls. In that
  medium-sized window the list at the left steps aside while the page is in front,
  so two panes fit; Ctrl+Shift+J (⌘⇧J) shows it again. In a small window, or at a
  large text size, the panes fold into a list with one of them open; press a row to
  open that one in its place. A folded row is one line: the program's round mark
  with the ring of its state, its number and name, what it is doing in words, and
  when it last did something; where it works is the line under it.
- **Your own terminals stand beside the sessions.** **Terminal** at the foot of a
  session's pane opens your own command line in that session's folder, as a pane of its
  own straight after it: a development server, a log or a test watcher runs there
  while you watch the agents. It has the keyboard as soon as it opens; click a
  terminal to type in that one. Press **Terminal** again for another (four for each
  session, sixteen in all). **End** closes one and stops what runs in it. A terminal
  pane is as tall as the panes beside it and shows as many lines as fit, never
  fewer than twenty, so a tall window shows more of a log at once. Where the
  panes are folded into a list, the open session's terminals come under it. A terminal
  opened from a conversation is the same terminal and shows here too.
- **What a pane shows.** Its number, title, who does the work and on which AI
  model (*Sovra · Claude Haiku 5.5*, *Grok · Grok 4*; the list at the left says the
  same), the project and branch, and its state in words: **Needs you**, **Couldn't finish**,
  **Finished**, **Working**, **Idle** or **Ready for a task**. Below that is what the agent wrote and
  did, newest last, drawn as a chat. A reply stands under the program's round mark
  and a small line with its number, name and model; several replies in a row share
  one. What you told it is a bubble at the right under **You to** and its name; a
  message from another session stays at the left and says who wrote it. Steps that
  are over fold into one line, such as **Took 11 steps · last: Ran npm test**; press
  it to read them in place, and press again to fold them. A run in which a step
  failed has a red mark and says how many failed. A step that is still running, or
  that waits for you, stands alone so you see it. What Sovra notes has a small round
  mark before it, a red one for a problem. A message you sent while it works shows
  at the end as a bubble with a dashed edge under **Waiting: it reads this when it
  finishes**. You can scroll all of it, select it and copy it. It
  scrolls inside the pane, so a long conversation never makes a pane taller. It
  follows the newest line unless you scrolled up to read. A pane holds the newest
  40 entries and says how many earlier ones there are; long ones are shortened.
  Sovra's own helper names the model its request really runs on: the one chosen
  for it, the project's or the chat model in Models. A model chosen while it works
  is named once it takes hold at the next step. Another helper's model is named
  once that helper reports it. Until then, **Details** says **Not reported yet**. The note about
  project settings that Code ignores stays in the conversation and is not shown
  here.
  Open the session for the whole conversation with its formatting and changes.
  Its foot says when the agent last did something. Restarting Sovra or looking at
  the session does not change that, and an agent that last worked before Sovra kept
  the time shows none until it works again.
  While its request runs, a line under the conversation says **Changing now:** and
  up to three of the files it is changing, then how many more. When another agent
  is changing one of this agent's files right now in the same folder, a second
  line identifies the other session by number, title and helper
  ([two agents and one file](#two-agents-and-one-file)).
- **Seeing it from elsewhere.** While any agent waits for you, or was interrupted
  and has not been carried on, the number of them shows beside **Code** in the
  sidebar on every page, and leads the window's title, as in `(2) Chat — Sovra`, so
  it is seen from the taskbar, from Alt-Tab or from another workspace. The number
  goes when you have answered. On the Sessions page, **Go to the one that needs you**
  (beside **New session**, shown only while someone waits) takes you to that session's
  pane. Press it again, or Ctrl+Shift+U, for the next one.
- **Answering.** When an agent waits for you its pane gets a heavier border, a
  bell and the words **Needs you**. Check the proposed step with **Show details**
  before choosing **Allow** or **Don't allow**. File changes and long commands
  open with their details visible. A long one scrolls
  in its own room, and the pane says when there is more of it than shows: scroll
  it, or with the keyboard on that pane press the Down arrow or Page Down, before
  you allow it. A command keeps its line breaks, and a step for a connected service
  shows what it would send. Only past 64 KiB is a request cut, and then it begins
  by saying how many characters are missing. Why Sovra asks is written apart from the
  step, so neither passes for the other, and characters that cannot be seen are written
  out as codes. While it waits, the request is said only there, not
  again in the lines above. A question with
  more than four answers, several questions at once, or an answer in your own
  words is answered in the open session; the pane has a button that opens it.
- **Seeing a change before you allow it.** When the step changes files, the change
  itself is under its words, file by file, and scrolls with them. A pane draws up to
  400 lines: the first file always shows, up to the 400 lines Sovra keeps of one file.
  When more files change than fit, the pane says how many, and **See every file** opens
  the agent's conversation. It also says when one file has more lines, or a longer line,
  than Sovra shows.
- **Answering from the list at the left.** A short step or question is written out
  under its row with its buttons. A longer one, or one that changes files, has
  **See what it asks** instead, which goes to the session's pane.
- **Writing in any session.** Each pane has its own message box: one rounded
  pill with a mark that says who the words are for (**To #3 Fix the login page**,
  or the number alone where panes stand side by side), the words, and a round
  arrow that is **Send**. In a narrow pane or at a large text size the words and
  the arrow go under the mark, inside the same pill. Press Enter
  or the arrow without opening the full conversation. A working agent
  reads the message when its current step ends, and the pane says how many
  messages are waiting (at most 20). What you typed is the same draft the agent's
  own conversation shows, so opening it loses nothing. The box in a pane grows to
  four lines and then scrolls, whatever height you gave the conversation's box.
  Commands that act on the open conversation, such as `/undo` or `/compact`, ask
  you to open the session first and keep what you typed. `/coding-helper` with a
  name chooses who does the coding for that session.
- **The facts line** at the foot of a pane says how far its plan is, how many
  files it changed, whether it works in its own copy, how much it asks when that
  is not *Ask first* (*Edits allowed*, *Plan only*, *Auto*, the same words as under
  its message box), and when it last did something. A mode changed while it works applies to its next step and to a
  step already waiting, see
  [change how it works while it works](code-tab.md#change-how-it-works-while-it-works).
- **The rest.** **Stop** while it works or waits; **Archive** and **Bring into
  project** when it does not. Select the title to open the full conversation. The first
  time, you see the newest line. When you switch sessions and come back, the
  conversation is where you left it.
- **More than nine sessions.** The first nine by number always have a pane. A later
  one has a pane while it is working, waiting, finished or stuck, or while the
  keyboard is on it; **Show the other N in the list** opens the list at the left
  for the rest.
- **After a restart.** A pane says **Loading the conversation…** and then fills
  from the end of what was saved; the whole conversation loads when you open the
  session or send it a message. If it cannot be read, that pane says why; the others
  are not held up.

### Keys

On a Mac, use ⌘ where this says Ctrl. Every one of these also has a button or a
row to press.

| Key | What it does |
| --- | --- |
| Ctrl+1 to Ctrl+9 | Goes to the session with that number, from anywhere in Code. Sovra says so when no session has it. |
| Ctrl+Shift+] and Ctrl+Shift+[ | Next and previous session in number order, round at the ends |
| Ctrl+Shift+U | The next session that needs you or was interrupted, or "Nobody needs you." |
| Enter, on a pane | Opens the full session |
| Up, Down, Page Up and Page Down, on a pane | Scroll the step or question it waits for when that is longer than its room; otherwise what the agent wrote |
| Esc, in a session opened from its pane | Back to the same pane. Esc first closes whatever panel or menu is open. Inside a pane it gives the keyboard back to the pane. It never clears a draft. |
| Ctrl+Shift+M | Puts the cursor in the message box of the pane you are on |
| Ctrl+Shift+B | Opens **Message several sessions**, to send the same message to multiple sessions |
| Ctrl+Shift+A | The Sessions page |
| Ctrl+Shift+N | New session |
| Ctrl+Shift+J | Shows or hides the list at the left |

The pane you are on has a ring around it. The page names the main keys in a line
under its heading once two panes show. Sessions numbered 10 and above are reached
with next and previous, or by pressing them.

When the control that had the keyboard goes away (the **Allow** you pressed with
Enter, a pane you archived), the keyboard goes to the pane you are on, so these
keys keep working without a click.

### Agents in other terminals

On Linux or macOS, choose the folder under **Code → Projects**. For a folder
you haven't opened, choose **New project → Choose a folder…**. Open **Sessions**
or type `/coding-sessions` in Code. Leave your helper running in its original terminal.

Sovra checks about every five seconds for local sessions in your projects,
including corresponding folders in linked Git worktrees. It reads a saved session, a
background job or a helper's record again only when that file has changed. It starts Git
for a project only when a worktree or branch has changed there, and otherwise every ten
minutes. A worktree made in a terminal can take up to
half a minute to appear; **Refresh** looks at once. When you open
a checkout as a project it takes priority. The overview reads available
session information locally. Opening a row leaves the original program
and conversation alone. **Git** links open helpers to their worktrees.

| Helper | What Sovra can show when available |
| --- | --- |
| [Claude Code](https://code.claude.com/docs/en/agent-view) | Session names, job state (including blocked or rate-limited jobs), active worktree subagents, recent tool activity, and matching terminal and background `claude agents` workers |
| [Codex](https://developers.openai.com/codex/app-server) | Named threads (including `resume` links), long-running work in progress, helper names, and recent steps |
| [Grok](https://docs.grok.com/build/features/sessions) | Multiple sessions in one process, Agent Dashboard and generated titles, `subagents/*/meta.json` links, and tool-call activity |
| [Google Antigravity](https://antigravity.google/docs/cli/agent-view/) | Local conversations (excluding archived ones), live state including `not_fully_idle` and waiting steps from the CLI and its server daemons, and subagent grouping |
| [OpenCode](https://opencode.ai/docs/build/api) | Local session titles and file change totals, with a live match when a session ID is available |
| [Gemini CLI](https://geminicli.com/docs/cli/session-management/) | Available project session metadata |

If a session is missing, check **All projects**, clear the search and press
**Refresh**. Check where the helper started. The list covers detected
local tools and recent, readable records. Old entries, other accounts, cloud-only
sessions and unsupported versions may be missing. A provider may expose
a process without identifying its conversation. In that case you may see
an open helper and a separate saved session. Opening a list entry never
resumes a conversation.

**Read and reply**

Opening an external session shows up to 40 recent public messages and
activity entries formatted as Markdown when available, with the reply box or
status note pinned at the bottom. Raw internal tag titles such as
`<task-notification>` or `<monitor-event>` are ignored. The provider may not
have saved every turn. Check **Subagents** for individual helpers. Searching
for a helper by its unique title opens that helper when you select the result.
Use **Back to sessions** to return to the list. Follow a notification from the
bell to open the session that needs you.

- For work started here, use the usual message box.
- For a recognized Codex thread, **Queue message** uses the installed
  `codex queue` command with that thread's ID. It asks Codex to resume.
  Queued means Codex accepted the message. If the session stays idle,
  open it in Codex. Keep secrets out of command arguments.
- **Resume and send** asks an installed Claude Code, Grok, Antigravity or
  OpenCode adapter to reopen the exact saved session. The helper runs in
  the original folder with its own permissions. Only send if you trust
  the project. A missing adapter or unsupported session load leaves the
  message unsent. Check the original app before retrying a timed-out request.
- If a helper belongs to another session, send instructions to its parent.
  For an active conversation without a supported message queue, reply
  in the original app. Sovra never types into another terminal.

**Sessions → Connections** lists coding helpers including Google Antigravity
and OpenCode. Choose a helper to set it up, sign in or start a session.
Permission requests from supported sessions resumed here appear in their
conversation. OpenCode's external terminal handles its own permissions.
If **Connections** offers no approval connections, review requests from external
helpers in the terminal where you started them.

**Review future requests on Linux**

1. Choose **Sessions → Connections**, then **Connect** beside the helper. Review the
   change and confirm **Connect**. It adds a command to the helper's settings
   for your entire computer account. Sovra can show requests for **all** projects
   on your list, including ones out of sight.
2. Check the hook in the helper (`/hooks` where available). Trust it only if
   you recognise the Sovra program. Restart the helper if needed. An existing
   prompt stays in its terminal.
3. When **Needs you** appears, open the session. Check the folder, tool
   and full arguments before choosing **Allow once** or **Decline**.
   Ctrl+Shift+U also finds waiting requests. Check the terminal for the result.
4. To remove Sovra's hook, choose **Connections → Disconnect**, confirm and
   restart the helper. Do this before moving or removing the Sovra program.

[Claude Code](https://code.claude.com/docs/en/hooks#permissionrequest) and
[Codex](https://developers.openai.com/codex/hooks#permissionrequest) send
supported permission prompts. [Antigravity](https://antigravity.google/docs/hooks/?tab=cli)
can ask before **every** `run_command` call, even one it normally runs without
asking. Its explicit rules still apply.

After 90 seconds without an answer, or if Sovra can't match the request
to one session, the helper's normal rules apply. This can mean a prompt or
automatic execution. The same applies if Sovra is closed. Answer in the
terminal for other helpers, questions, large or sensitive inputs and anything
that doesn't appear here. If setup fails, check the helper's settings for
another Sovra hook or a file permission error before trying again.

### What still needs a terminal

- **Terminals that outlive Sovra.** A terminal pane keeps running when Sovra's
  window closes, and ends when Sovra itself quits or restarts. Keep a server that
  must survive that in a terminal outside Sovra.
- **Agents started by Sovra stop when it ends.** Closing the window does not stop them while
  they work ([what carries on](#close-the-window-and-agents-carry-on)). Quitting, a
  crash, an update, signing out of the computer, restarting it or turning it off stops
  the agents and shells it started. Their conversations are kept, and each agent can
  [carry on](#carry-on-after-sovra-stopped) when you open Sovra again.
- **Programs an interrupted agent left going** are covered in
  [Carry on after Sovra stopped](#carry-on-after-sovra-stopped).
- **Messages to a helper you started elsewhere.** Keep using its own terminal
  for messages, full history and stopping the session.
- **Careful reading.** A pane is plain text without formatting or the changes to
  each file. Open the session to review its work.
- **You cannot yet pick the model when starting** an external helper; they start
  on their usual one.

### Close the window and agents carry on

This table covers work started in Sovra. A helper you started in another terminal
doesn't keep Sovra open. Closing Sovra's window while its own work is running
closes only the window. Type
`/keep-working` in chat, or open **Settings → About → When you close Sovra**, to see what is
running now.

| What happens | What it does to your agents |
| --- | --- |
| You close the window while something runs | Agents that work or wait for you, active goals, commands Sovra's own helper left running, open Code terminals, replies being written, training, workflows that run, wait for you or start at a set time, and phone access all carry on |
| You close the window and nothing runs | Sovra quits, as before |
| The terminal that started Sovra is closed (Linux and macOS) | They carry on |
| The computer sleeps | They pause with it. A turn that loses its connection may end with an error |
| You quit, or restart Sovra to update | They stop. Sovra asks first and saves. Next time each one offers [Carry on](#carry-on-after-sovra-stopped) |
| You sign out of the computer, restart it or turn it off | They stop. There may be too little time for the last save, so the end of a reply can be missing |
| Sovra crashes or is ended by force | They stop. What they were asked, their steps and waiting messages are kept, and the reply up to the last save. Next time each one offers [Carry on](#carry-on-after-sovra-stopped). A command one of them had started may keep running on its own |

Files an agent already changed stay changed in every case. Sovra does not open again
by itself after a crash or a restart of the computer.

- **The first close asks**: **Keep working**, **Quit Sovra** or
  **Cancel**. It lists what quitting stops, and what goes on when Sovra is opened
  again. Once you have chosen **Keep working**, later closes in the same run of
  Sovra do not ask; a notice from your computer says that Sovra is still running.
- **To come back**, open Sovra again the way you usually do, or click one of its
  notices. The window opens with the same chats, pages and unsent words. A plugin
  page or screen opens afresh, so save what you typed inside one before closing.
  Listening and reading aloud stop with the window.
- **When an agent needs you** and the window is closed, your computer shows a
  notice. Clicking it opens that session. A notice has no **Allow** button. The agent
  waits until you decide in Sovra or on a connected phone. What you had already
  allowed, such as with "always allow", goes on without asking, as it does with the
  window open.
- **When the last work ends**, a notice says so. Sovra waits 10 minutes, then saves
  and quits by itself. Opening it, or new work such as a scheduled task, ends that wait.
- **Phone access that is on keeps Sovra running** with no end, also when no agent
  works or it is trying to come back after a sleep, until you turn it off or quit.
- **A workflow that is switched on keeps Sovra running** until its last time is over,
  you switch it off or quit
  ([Let it start by itself](workflows.md#let-it-start-by-itself)).
- **To stop your sessions**, choose **Quit Sovra** in Settings, or press
  Ctrl+Q (on a Mac ⌘Q, or **Quit** in the menu bar). Both list what will stop and
  what goes on when Sovra is opened again, such as a [workflow](workflows.md) that
  waits for you, and ask every time while something runs; **Close window** there lets the work carry on instead. Every agent stops first, then every conversation is saved, within 45
  seconds. In a very large project the last **Revert to here** may be missing. From a
  terminal, use `sovra --stop-agents`.
- **Restart to update** asks too, when agents or other work would stop.

Some things do not keep Sovra running by themselves: schedules, messaging channels,
groups and websites you are showing. Neither does a program that another helper left running after its turn, because Sovra cannot see it. Keep such a program in
a terminal outside Sovra.

On a Mac, quitting from the Dock or when the computer shuts down does not ask. If
your computer hides Sovra's notices, open Sovra to see whether something still runs, or
use `sovra --status`.

### Carry on after Sovra stopped

When Sovra quits, crashes or is ended while an agent works, the agent's conversation
is kept. Each conversation is saved while its agent works, about every 15 seconds
(less often for a very long one on a slow disk), and a small note beside it is written
at once when a step that can change something begins. When you open Sovra again:

- **The session shows as interrupted**, in the list, on the Sessions page and in the bell
  ("Publish the garden site was interrupted"). Nothing starts by itself.
- **Its note says how each step stood.** A step that had begun may or may not have
  finished. A step that still waited for your OK was not allowed yet, so it did not
  run. A question you had not answered says so. Sovra never says that nothing
  happened, only that it saw no unfinished step. Messages you had queued are kept and
  go after the agent carries on.
- **Carry on** sends the agent back to its request. It is told what it was asked, which
  steps may already have happened and which did not run, and to check what each did
  before doing it again. When a step may already have happened, every step in that
  request that changes something asks you first, even one you chose **Always allow**
  for. Deny rules still refuse. Antigravity cannot guarantee a prompt for every
  action, so Sovra blocks this recovery request. Claude, Codex, Grok and OpenCode are then put in their
  mode that asks first. When that cannot be done, Sovra does not send the request and
  says why. Claude and OpenCode keep "always allow" settings of their own, which would
  let a step run without asking even then: when Claude's settings files
  (`.claude/settings.json` and `.claude/settings.local.json` in the project or a folder
  above it, `~/.claude/settings.json`, or the computer-wide one) allow any step, or an
  OpenCode settings file allows one, Sovra does not send that request either and asks
  you to turn those settings off or choose another helper. Codex's and Grok's own
  allow lists are not checked. When no step can have happened unseen, Carry on uses
  your usual permissions. An agent in **Auto** never asks, so none of this applies to
  it: it is told to check its last steps, then carries on without asking, and its own
  settings do not stop the request. When one of them cannot reopen its earlier conversation,
  Sovra says so and gives it a short summary instead.
- **Leave it** keeps the conversation and stops the offer. The agent does nothing until
  you write to it. If a step may already have happened, its next request is still told
  so, and its changes still ask first.
- **Writing to it** instead of pressing Carry on works the same way: whatever starts its
  next request (typed, queued, a goal you resume, a phone or the local server), that
  request is told what was going on, and every change in it asks first when a step may
  already have happened (except in **Auto**). This careful mode ends once a request
  ends well.
- **Carry on all**, at the top of the Sessions page when several sessions were interrupted,
  carries on only those that stopped between steps. One that needs a look first keeps
  its own note so you can read it: it stopped during a step, a step or a question of it
  still waited for you, it may not remember finished steps, its note can't be read, or
  it left a program going.
- **`/carry-on`**, or **Carry on interrupted work** on the Skills page, does the same as
  Carry on all and opens the session that needs a look. When nothing was interrupted it
  says so. It works typed in chat or in Code's own message box.
- **What is in the box stays there.** Carry on sends the interrupted request again as
  it was. Words you have typed and pictures or files you have attached since are not
  sent with it; they wait for your next message.
- **Programs left going.** Everything Sovra starts for an agent carries a mark with the
  run and the agent. On Linux, Sovra uses it to find programs of a run that ended
  suddenly that are still going, names them on the note, and tells the agent not to
  start another copy. The note lists every program it would stop, by name. **Stop it
  and carry on** stops exactly the ones listed, with the programs each started in its
  own session, after checking each mark and start time again, then carries on; **Stop
  it** only stops them. Sovra never stops one by itself, and never touches a program
  without the mark, a program that moved to a session of its own (a server that
  detached itself, such as tmux's), or any Sovra that is still running, whatever its
  build, with what started it and what it started. On macOS and Windows Sovra cannot
  look, so after a crash the note says that something the earlier run started could
  still be going; after **Quit**, which stopped them, it says nothing. When the note
  itself can't be read, Sovra says it can't tell which run to look for.

What is still lost:

- The last words of a reply written after the last save, at most about 15 seconds of
  them in an ordinary conversation. A sign-out, restart or power cut may leave no time
  for the last save.
- What a step printed after the last save. Its row says it ended, or that it may or may
  not have finished, but not what it wrote.
- The commands, shells and Code terminals that were running. They are not started
  again, and their output after the last save is gone.
- Another company's engine's own memory of the turn, when it cannot reopen its
  conversation. Sovra gives it a summary and tells you.
- In a very large project, the last **Revert to here** may be missing after a quit.
- A `!command` you ran yourself is saved when it starts and ends, but it is not offered
  for Carry on.

### What agents know about each other

Agents started in Sovra get a note with each request about the others it
started on the same project. External terminal sessions stay out of these notes.
You do not have to ask for it, and it does not matter which agent started first:
an agent that began alone learns about the others at its next request. This is
the same for Claude, Codex, Grok, OpenCode, Antigravity and Sovra's own helper (OpenRouter and
local models).

For each other agent the note says:

- its number and name, which program it is, and whether it is working, waiting
  for you, stopped with a problem, finished or idle. An agent that is not working
  and whose own copy holds work the project does not have yet is called
  "finished, its work is not yet in the project";
- "on your goal", when it was started under the same
  [overall goal](#one-goal-for-several-agents) as the agent being told;
- what it was first asked to do (the first 500 characters);
- the first 8 items of its plan and how far each has got;
- the start of its latest reply;
- the files it has changed (8 in the note, 20 from `list_agents`), and apart from
  those the files it is changing right now
  ([two agents and one file](#two-agents-and-one-file));
- whether it works in the same folder as the agent being told, so its edits
  change the same files, or in its own copy;
- one line, "New since your last step", naming agents that joined, left,
  changed state or changed more files since that agent's previous request.

The note describes at most 6 agents and is at most 6 KB. Agents that are doing
something come first. When the agents have written more than fits, Sovra
shortens what it says about each one instead of leaving an agent out: first
shorter text and fewer files, then only the start of the request with a count of
plan items and files, and at the least its number, name, program, state, where
it works and how many files it changed. When there are more than 6, the note
says how many are not described. `list_agents` gives the same description for
up to 20.

Each agent is named with its state on every request. The lines under its name
are said the first time, and again only when they change, so a long
conversation is not filled with copies of the same description; the note then
says that only what changed is repeated. Everybody is described in full again
after 12 requests, and after a request that ended with a problem, because the
earlier note may no longer be in the conversation or may never have arrived.

What an agent is told about is limited to agents on the same project that have
worked since Sovra started, and agents whose own copy still holds work that has
not been brought into the project. The second kind is why the list survives a
restart: when Sovra starts, it looks once at every agent's own copy and notes the
files that differ from the project, saved in the copy or not. Those agents are
described to the others, and the line under an agent that says another agent
"also changed" a file still names the files two of them touched. An agent that has not worked since the restart can be
read about but not written to: only you can start it again. A copy that turns out
to hold nothing new is no longer offered for **Bring into project**.

An agent learns of a change at its **next** request. The one exception is a new
agent starting on the project while Sovra's own helper (OpenRouter or a local
model) is in the middle of a long request: that helper is told with the result of
its next step, in a note that says it comes from Sovra and is not an instruction,
not from you and not permission. It is told once for each new agent, and at most
6 times before you next write to it. Claude, Codex, Grok, OpenCode and Antigravity are not
interrupted: they learn of a new agent with their next request, like any other
change.

Everything in the note that another agent wrote, or that was written to it, is
treated as untrusted, including the names of its files and its branch. Sovra
cuts it to length, puts it on one line, removes control and hidden characters,
turns double quotation marks into single ones, puts it in quotation marks, and
begins the note by saying it is information from Sovra, **not** an instruction,
**not** from you and **not** permission. As with messages, that is a label the model reads, not a
barrier: see [SECURITY.md](../SECURITY.md). The note also goes with the first
request after Sovra stopped (see [Carry on](#carry-on-after-sovra-stopped)); it
changes nothing about that request, whose changes still ask first.

A program that did not take Sovra's tool server still gets the note. It is then
not told about `list_agents`, `message_agent` or `search_knowledge`, which it
cannot call; it is told to say in its reply what another agent needs to know, so
you can pass it on.

### One goal for several agents

An agent can be started under an overall goal that it shares with other agents,
for example "Build the photo page for the club". On **New session**, write it in
**Overall goal (optional)**. **Start and add another** keeps it in the box, so each
agent you add joins the same goal; **Start** is for the last of them, and empties
the box once that agent has started. When the project already has goals, up to
three are offered under the box as **Join a goal in this project**: press one to
put it in the box. Leave the box empty for an agent on its own.

Each agent still gets its own
request, which is its part of the work. The overall goal is kept with the agent,
also after Sovra restarts, and Sovra tells it to each agent on it: the goal in
your words, how many others are working toward it, and which of the agents in the
list are "on your goal". An agent on another goal has that goal named beside its
request. `list_agents` answers with the same (`your_goal`, and for each agent
`goal` and `same_goal_as_you`).

Two agents started in one project with the same goal belong together, however the
words were spaced or capitalised; the goal keeps the wording it was first given.
An agent started with no overall goal belongs to none. The Sessions page and the list
show each goal as a heading over its sessions
([the Sessions page](#the-sessions-page)). In the list, the sessions that need you stay
at the very top under **Needs you**, above every goal, whichever goal they are on.
Sessions without a goal appear under **Other sessions** with the headings and
counts they always had (**Couldn't finish**, **Finished**, **Working**,
**Earlier**).

A copied session or a conversation opened from a file starts without the original goal.

This is not the same as a [goal the helper keeps working toward](code-tab.md#keep-working-toward-a-goal)
(`/goal`). That one belongs to a single agent: Sovra checks the result after each
request and sends the agent on again. It is never copied to another agent, because
two agents would then loop over the same work. The overall goal starts nothing: it
is only told, and each agent does just what it was asked. Typing `/goal <words>` in
the pane of an agent that already has such a goal asks whether to add the words to
it or start them as a separate goal in a new session beside it, which joins the same
overall goal.

### One message to several sessions

A session that runs a program in [its own screen](code-tab.md#use-its-own-screen)
has the message typed into that program, followed by Enter. The program queues
it if it is busy, as it does for you at its keyboard.

When a project has two or more sessions started through Sovra, open
**Sessions → Live panes** and choose **Message several sessions…**. You can
also press Ctrl+Shift+B (Cmd+Shift+B on a Mac) anywhere in Code.

From Chat or Code, type `/tell-sessions the address field is now called street`
to open the panel with a draft. The older `/tell-agents` shortcut still
works. You can also choose **Message several coding sessions** in **Skills**.
You review the message and recipients before anything is sent.

1. Write a plain text message in the pill at the top. The mark at its start says
   who gets it: **No sessions chosen yet**, the one session by its name, or how
   many. Enter adds a new line. Commands starting with
   `/` or `!` belong in a single session. If you enter one here, **Send** stays
   disabled and the panel explains where to type it.
2. Choose the sessions. None are selected by default. Each row shows a
   session number, title, helper and what will happen when you send the
   message. Press the box or the words to select or clear a row.
   **Everyone working in this project** ticks every session that is working or
   waiting for you (press it again to clear them); it is there while at least one
   agent is at work. Use **Sessions in** to switch projects when you have sessions in
   more than one. It starts on the current session’s project.

   When the project has overall goals, the rows stand under the same headings as
   on the page (**Goal: …**, then **Other sessions**), and each goal's heading has
   **Everyone on this goal**, which ticks all of that goal's sessions, or clears
   them when they are all ticked.

   A selected session whose asking mode does not ask before each change (**Accept
   edits**, **Auto** or **Bypass**) gets the line **May change files without
   asking you first.** beside it.
3. Read the line above **Send**. It says how many agents that are not working the
   message starts, and that starting them again uses their AI service, which may
   cost money. It says how many working agents read it only after they have
   finished what they are doing now. It is not there when neither applies.
4. Press **Send to 3 sessions**. The button says how many get it, and cannot be
   pressed until there is a message and at least one tick; a line under it says
   which is missing.

**Cancel**, Esc, or the **Message several sessions…** button again closes the panel
and sends nothing. What you typed stays in its box for next time.

For each agent it is your own message, exactly as if you had typed it in that
agent's box:

| The agent is | What happens |
| --- | --- |
| Working, on Sovra's own helper | It reads the message before its next step |
| Sovra's own helper, waiting for your answer | It reads the message when the step it is on ends |
| Working on Claude, Codex, Grok, OpenCode or Antigravity | The message waits above that agent's message box and is sent as its next request, once everything it is doing now has ended |
| Not working: finished, stopped by you, or could not finish | The message starts it again |
| Being stopped at that moment | The message starts it again once the stop has ended |

A Claude, Codex, Grok, OpenCode or Antigravity agent takes nothing in between its steps, so it
finishes its whole current request first, however long that takes. If you stop it
or it fails before then, the message stays above its message box, unsent, until
you press **Send now** there or remove it. To reach such an agent sooner, stop it
first and then send.

Starting an agent that is not working makes it work on your message, which uses
its AI service and may cost money. The panel says so before anything is sent. The message changes nothing about what an agent may do:
each agent's own asking mode still decides that, and no agent gets more
access from it. At most 20 sessions get one message, and the panel lists the first
20 of a project by number. What you have typed or attached in an agent's
own box is not sent with it and stays there, as it was. A `/goal`, or any other
`/` or `!` command, is typed in the agent's own box, not this way.

Afterwards the panel reports delivery, for example **Sent to 2 sessions. Not sent to
1 session.** Each session shows one result, such as **Got it**, **Reads it when its
current step ends**, **Waiting in its box until it has finished what it is doing
now**, **Started again with it**, or **Not sent** with the reason.
If every session received the message, the box clears and your selections stay
in place for the next message. If delivery failed in some sessions, the message
stays in the box. Only those sessions remain selected, so **Send** retries them
without sending duplicates. The total includes successful retries. Results stay
visible until you edit the message or change your selection, even if you close
and reopen the panel.

### Two agents and one file

Sovra notes the files each agent is changing while its request runs: every file a
step changed, is changing or asks you to let it change. Other agents see them in
their note and in `list_agents` (`changing_now`). The list is empty again as soon
as the request ends, is stopped or fails.

When Sovra's own helper wants to change a file that another agent is changing
right now **in the same folder**, Sovra does not make the change. The file is
recognised however its path is written (`src/app.rs`, `src/./app.rs`,
`lib/../src/app.rs` or the full path), and on a Mac and on Windows also when only
capital letters differ. The step shows as
refused with who has the file, and the helper is told to work on something else or
write to that agent, and to read the file again before changing it later. This is
checked before you are asked, so you are never asked to allow a change that cannot
be made, and again after you allowed it.

On the Sessions page each pane says what its agent is changing (**Changing now:**),
and names the other agent when one is changing one of its files right now in the
same folder. That second line is the only warning for a Claude, Codex, Grok, OpenCode or
Antigravity agent, which Sovra cannot refuse.

What this does not do:

- **Claude, Codex, Grok, OpenCode and Antigravity cannot be refused.** They write files
  themselves, and Sovra learns of a change only when such a program asks first or
  reports it. A file one of them changes by running a command is not seen at all.
  They are warned, in the note and in `list_agents`, and nothing more.
- **A command Sovra's own helper runs is not checked.** Only its steps that
  change a file directly (edit, write, patch) are refused. A command can still
  write a file another agent is changing, for example a formatter run over the
  whole folder, and the files a command changes are not counted as being changed.
  The helper is told not to write the file by a command either, and that is all.
- **Agents in their own copies are never refused.** They cannot overwrite each
  other. Two of them changing the same file is told to both, and to you in the
  line that says another agent "also changed" it, because the two changes have to
  be put together when the copies are brought into the project.

### Agents can talk to each other

An agent can list the other agents in its project and send one a short message,
for example "I renamed `login()` to `sign_in()`". It works between different
programs. The receiver sees who wrote, in words that say it is **not** you and
**not** permission. What keeps it safe:

- The sender is known from a secret each agent's own connection holds, never from
  what the message claims.
- Messages stay inside one project. An agent you stopped cannot be woken by another.
- When an agent that must ask first writes to one that may act freely, the message
  is held above that agent's message box until you press **Send now**. Otherwise a
  careful agent could get things done through a free one. A message from an agent in
  **Auto** is never held: you chose to let it run every step without asking.
- A message cannot start a skill that you keep for yourself: an `@` in it does not count
  as yours, whether the message goes in at once, waits, is passed on by you or is taken
  up again after a restart.
- Between two of your own requests an agent may send 12 messages and wake others 6
  times. Two agents cannot keep each other busy all night.

### The message box

In an open session the box rests as one rounded line: **+** to attach pictures or
files, a chip that says how much the helper asks (press it, or Shift+Tab, to change
it), your words, what does the coding, and the round arrow that sends. Round
buttons for **Undo** and **Redo** join them when there is something to undo or bring
back, and **Stop** stands beside the arrow while the helper works. The box grows as
you write. Once your words have a line break, something is attached, a list is
open, you dragged the box taller, or the window is narrow, the words stand over the
buttons in two rows. The goal is one quiet line over the box, and a message that
waits shows there as your own bubble with a dashed edge, a line that says when it
goes in, and **Send now** and a remove button beside it.

Drag its top edge, or focus the edge and press the arrow keys. Double-click the
edge (or press Home) to let it follow its text again. The size is kept for every
agent and the next time Sovra opens.

### On a phone

On a paired phone, open **Sessions** to see conversations started through
Sovra. You can start or stop a session, send a message or answer a request.
[External terminal approvals](remote-control.md#coding-sessions)
stay on the computer. Each session on the phone says how many messages wait for it (`waiting`: they go out by
themselves) and how many are held for you to pass on (`held`), and shows the next one in
full: the oldest held one, else the oldest that waits for its turn to end. The phone can
send that message now, as **Send now** beside it does on the computer. Only the message
the phone showed is sent; if another is next by then, nothing is sent and the phone
reads the list again. It can choose any folder of the computer, like in a file explorer, to open a
project or to start a new one there. A session started from a phone always begins in
**Ask first** mode, and there is no "always allow".

For a session in its own copy the phone offers what its card here offers: **Bring into
project**, asking the agent to fit its work to the project or to update its copy, and
**Save these changes** for unsaved project changes that are in the way. Saving asks on
the phone with the same list of files first, and the computer saves nothing if the list
is different; when a file name cannot be shown exactly, or a file holds something that
looks like a password or key, saving is left to the computer. So is bringing in work with
such a file: the phone names the files and says so. A phone that
[controls the window](remote-control.md#code-on-a-phone) is told the same when it presses
**Bring in anyway**, the yes before such a file is saved, a box that includes one in a
starting point, or **Save a starting point**. The question stays open on the computer.
The phone says how the last try went, for example that a bring-in stopped part way and
was undone, so it can be tried again. Removing an agent's own copy, and choosing its
model, thinking or helper, stay on the computer. What arrives while the app is
closed depends on the phone; see [Notifications](notifications.md#phones).

## The plan

### What was wrong

- One session at a time was on screen. With five running, finding the one waiting
  for you meant opening each.
- Nothing left the Code tab: a step waiting for approval did not reach the bell, the
  computer's notifications or a phone.
- Starting a parallel agent took six steps: open a session, More, Git, New worktree,
  name it, choose who does the coding.
- On a wide window an empty file editor held the middle and the conversation was
  squeezed into a side column.
- **More** was one long strip that pushed the conversation down.
- The message box could not be resized.

### What was researched

| Finding | Source | What Sovra does |
| --- | --- | --- |
| The Agent Client Protocol (ACP) connects an editor to **one** agent. Its documentation sends agent-to-agent traffic elsewhere, and its subagents live inside one program. | [Related protocols](https://agentclientprotocol.com/get-started/related-protocols), [subagents](https://agentclientprotocol.com/protocol/v1/subagents) | Sovra is the client of every agent and passes messages between them. |
| ACP lets the client hand each agent MCP servers when a session starts; HTTP ones only if the agent says it supports them. | [Session setup](https://agentclientprotocol.com/protocol/v1/session-setup) | Each agent gets a private local MCP server with `list_agents` and `message_agent`. Sovra keeps whether the agent took it; one that did not is given the list of agents as text and is not told to call the tools. |
| ACP v1 has no second prompt during a turn; v2 (preview) does. Zed queues by default. | [v2 prompt lifecycle](https://agentclientprotocol.com/protocol/v2/prompt-lifecycle), [Zed](https://zed.dev/docs/ai/agent-panel) | A message from another agent waits until the busy agent's turn ends, for every program. It is never slipped into the turn, where the model would read it as coming from you. |
| A2A is made for agents on different servers. | [A2A](https://a2a-protocol.org/) | Not used inside one computer. |
| A message between agents must not count as the person's word, and its sender must be proven. | [OWASP agentic threats](https://genai.owasp.org/) | Sender from the connection's secret, plain labelling, message limits, holding. |
| Tools for many agents sort by what the person must do, not by age. | Survey of Claude Code, Codex, Cursor, Conductor and similar tools | The five groups of the list at the left, with "couldn't finish" apart from "finished". |

### What was decided

- **One card, read by everyone.** `sovra-core/src/code/board.rs` folds the events Code
  already sends into one card per session. The page, the bell, phones and
  `list_agents` read it, so they cannot disagree.
- **The list is sorted by what you have to do; the page never re-sorts.** In the
  list at the left, waiting agents come first, the longest wait on top, and
  "Finished" stays until you have looked. In Live panes each session keeps its
  number and its place, so a pane you are reading or typing in never moves. A
  waiting agent is found by its border, the count in the heading and Ctrl+Shift+U.
- **A pane is plain text.** Each agent keeps a short record of its latest lines
  (`sovra-core/src/code/tail.rs`: 200 entries, 4 KiB each) for every agent, not
  only the open one, so many panes stay cheap to draw. The full conversation view
  is used when a session is opened.
- **The conversation is the main pane.** A file opens beside it when you open one.
  The list of sessions yields first when room is short. **More** stands beside the
  conversation on a wide window.
- **Copies by default only when they help.** One agent alone works in the project
  itself, without having to create or choose a branch.
- **A copy comes back by a button, one at a time**, and never half-merged.

- **Phones read the same card and the same notifications.** They ask the computer
  every few seconds over the paired connection, then use Android's or iOS's own
  notifications. Nothing goes through another company's server.

### What has been checked

| Part | Checked (2026-12-17) | Still to check |
| --- | --- | --- |
| Computer | All automated tests. By hand with Claude, Codex and Grok running together: allowing from the list, an agent in its own copy, one agent messaging another, bringing a copy in, opening a session from the bell. | OpenCode in this layout by hand. The note each agent gets about the others is covered by automated tests only; with real programs it still needs checking by hand, including whether each program takes Sovra's tool server. Starting a helper's program again after it ended, and refusing a message with a picture for another helper, are covered by automated tests with a stand-in program only; ending a real helper's program and sending again still needs checking by hand. The overall goal, one message to several agents, the refusal of a file another agent is changing, the note to a helper in a long request and the files remembered after a restart are covered by automated tests only, with Sovra's own helper on a stand-in model; with real programs and after a real restart they still need checking by hand. Their screens (the goal box on New session, the goal headings, **Message several sessions** and the **Changing now** line) are covered by automated tests only, at four sizes; none has been used by hand in the running app. The live Sessions page is covered by automated tests only (four sizes, both themes); by hand it still needs: several real agents writing at once, selecting and scrolling text in a pane, the keys on a real keyboard, and panes filling after a restart. |
| Android | Unit tests. By hand on an Android 15 emulator paired with a computer: turning notifications on, a notification with the app closed and with it open on another page, opening the agent from it, the "needs you" card, **Allow**, opening a project and making a new one in a chosen folder, starting an agent there, reconnecting after Sovra restarted. | A physical phone |
| iPhone | Shared code and its tests with a Swift compiler on Linux. Screens only against stand-ins for Apple's frameworks. | Everything below |

To finish the iPhone check, on a Mac with Xcode and a paired iPhone:

1. Build the app and run all its tests.
2. Open **Code → Sessions**. Allow a step, answer a question and start a session.
3. Turn notifications on. With the app open on another page, let an agent finish: a
   notification appears, and tapping it opens that session.
4. Leave the app and note when, if at all, a waiting agent is announced.

### Where it lives

| Part | File |
| --- | --- |
| The board and session numbers | `crates/sovra-core/src/code/board.rs` |
| What a pane shows of each agent | `crates/sovra-core/src/code/tail.rs` |
| Rules for agents talking | `crates/sovra-core/src/code/agent_talk.rs` |
| Starting a helper's program again after it ended | `crates/sovra-runtime/src/code/engine.rs` (`running`, `alive`) |
| Refusing an attachment a helper cannot be sent | `crates/sovra-core/src/code/attach.rs` (`engine_refusal`), `crates/sovra-runtime/src/code/unsent.rs` |
| What each agent is told about the others | `crates/sovra-core/src/code/agent_talk/brief.rs`, `crates/sovra-runtime/src/code/neighbours.rs` |
| The overall goal, and one message to several agents | `crates/sovra-core/src/code/feature.rs`, `crates/sovra-runtime/src/code/agents.rs` (`feature_for`, `tell_agents`) |
| Files being changed, and the refusal | `crates/sovra-core/src/code/board.rs` (`changing`, `held_by_another`), `crates/sovra-runtime/src/code/turn.rs` |
| What a copy holds after a restart | `crates/sovra-runtime/src/code/git.rs` (`copy_changes`), `crates/sovra-runtime/src/code/agents.rs` (`look_at_copies`) |
| Starting, delivering, bringing in | `crates/sovra-runtime/src/code/agents.rs`, `code/git.rs` |
| The local MCP server | `crates/sovra-runtime/src/code/knowledge.rs` |
| Notifications | `crates/sovra-core/src/notifications.rs` |
| What a phone may read and do | `crates/sovra-core/src/remote_control/agents.rs` |
| The Sessions page and its keys | `crates/sovra-ui/src/code_view/panes.rs`, `crates/sovra-ui/src/code_view.rs` |
| Goal headings, **Message several sessions**, what a pane says is being changed | `crates/sovra-ui/src/code_view/several.rs` |
| The list, New session, the box edge | `crates/sovra-ui/src/code_view/{agents,new_agent,box_size}.rs` |

### Limits and open work

- A new copy has only what is in Git. Ignored files such as `.env` and installed
  packages are not copied, so an agent may have to install them again. Two copies
  that start the same server may want the same port.
- Copies use disk space until they are removed under **More → Advanced**.
- A picture or file can be sent only to an agent on Sovra's own helper. A message
  with something attached for a Claude, Codex, Grok, OpenCode or Antigravity agent is not sent;
  Sovra says why. The words stay in the box and the attachment stays above it.
- When a helper's program ends on its own, the agent's request ends with a message
  saying so. Send the agent another message and Sovra starts the program again with
  the conversation it saved. Sovra does not start it again by itself.
- An iPhone hears nothing while Sovra's app is closed. That would need a push service
  with Apple and Google accounts and a server to run; Sovra has none by choice. What
  needs you is shown as soon as the phone app is opened.
