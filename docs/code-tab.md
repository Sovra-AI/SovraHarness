# Code tab

The **Code** tab is a coding workspace for a real project folder on your computer.
You say what you want; Sovra's helper reads the project, changes files, runs your
build and tests, and shows every step. It follows the rules and file formats of
[OpenCode](https://opencode.ai), so a project already set up for OpenCode or Claude
Code works as it is. Opening a project, permission modes, approval cards, undo,
settings files and running without a window are described in
[Working in the Code workspace](#working-in-the-code-workspace); the rest of this
guide covers what the helper can draw on and how to steer it.
Open **Sessions**, choose a provider and open the main session to see its
subagents. **Live panes** follows several sessions side by side. **Git** shows
[branches, folders and history](coding-agents.md#how-projects-and-git-fit-together).
Choose [Terminal](#project-terminal) to type commands yourself.

Developer words (diff, commit, subagent) are used on the Code tab only.

## Link Code to a project

Open [Projects](projects.md), choose the project you want and press
**Add → Coding project**. Find your folder and press **Link**, then **Done**.
You can link several coding projects. For a folder you have not opened in
Code yet, press **Choose folder…**. Pick an existing folder on this computer,
even an empty one. Sovra opens it in Code and adds the link.

Under **Coding projects**, press a folder's name to return to its most recently
opened active session. Copies of the same project share a link. If you archived
every session, choose the folder again to start a new one. **Unlink** removes
only the shortcut. It leaves your files and Code sessions in place.

Project chats can see the names of linked coding projects. To let them read
the files, use **Add → Folder** separately. Unlinking leaves that choice alone.
Code keeps its own permissions. Linking a project sends no request to a coding
helper and gives a group no access to the folder.

## Four steps

1. **Start.** On the Code page press **Choose a folder…** (an empty folder is fine). You are
   in the workspace; the chat model does the work. **More** holds the model and the
   language for new code, and the button in the message box says how much the helper
   asks, if you want to change them. When you include folder lookup or research
   in a new project request, [Chat handles those steps first](#getting-there).
   For a direct request in chat (build or change something, or
   `/goal` with something to do), Code opens on **Where should this be saved?**
   with a new folder already suggested under `Sovra Projects`, named after your
   words and never one that exists. Press **Start here** to make it and start, type
   another place, press **Choose another folder…**, or press **Keep working on …**
   if you meant the project that was open. Nothing is made, and nothing is sent to
   the helper, until you choose; the project that was open is never used unless
   you pick it. For
   a board, open **Plugins**, choose it under **Which board do you have?** and press
   **Start developing** (see [Starting from a board](#starting-from-a-board)): the project
   opens with the board set, its address is shown next to the project's name (click it
   to change, as you would type it after `ssh`), and **Deploy** appears. Sovra uses your
   SSH keys and never asks the board for a password.
2. **Work.** Say what you want in the box at the bottom. The helper reads your files, makes
   the changes, runs the checks and shows every change; **Undo changes** puts them back.
   A change to several files at once (OpenCode's `patch` tool) comes as one card listing
   each file's diff: approve it and every file changes, or none does.
   **Files** (⌘B) shows the project's folders; click a file to read it in a tab, or type
   in **Find a file…** (⌘P) to jump to one by name or fuzzy letters across its path. Files the helper changed are listed
   at the top under **Changed by the helper**; open one to see the change, and **File** for
   the whole file. The conversation has the page to itself until you open a file. On a
   wide window the file then sits beside it; on a narrow one **Chat** brings the
   conversation back.
3. **Draw and code.** Ask for a wiring drawing or a schematic and for the code that goes
   with it. The helper saves the drawing as an SVG file; click it in **Files** to see the
   picture (**Source** shows the text behind it); a Markdown file reads as a page the same way. A Raspberry Pi or Pico project also has
   **Board pins** at the top of Files: a map of the pins with a word on what each one does.
4. **Run or Deploy.** **Run** (or **Build & run**, **Make**, **Open**, depending on what
   the folder holds) starts the project. An app or website opens
   [beside the conversation](#see-your-project-running); for anything else the helper
   starts it and tells you how to see it. Press **Deploy** at the top right. Where the project runs shows next to its
   name; click it to change the board or address.

While the helper works, the status under the conversation says what it is doing in
plain words ("Thinking…", "Preparing the next step…" while a file change or command is
being spelled out, "Now: Run the tests: cargo test", "Writing the reply…"), shows
the latest line of thought or of the running command's output, how long the turn has
taken and what it has done so far; each step also appears as its own row as it starts.
If the model ends a step without a word, or it stops while items of its plan are still
open, Sovra tells it to carry on, up to three times, and says so in the conversation;
only then does the conversation say the helper stopped and how to continue.

The message box is one box, like the chat's: your words on top and one quiet row under
them. On that row, the first button says how much the helper asks before it acts
(**Ask first**, **Edits allowed**, **Plan only** or **Auto**); click it for the list,
which says in a few words what each one does, or press Shift+Tab to switch
(while a terminal has the keyboard, Shift+Tab goes to the program in it instead). Next to it
a chip says which model is working and how hard it thinks; click it to change either
under **More**, where **How much it thinks** offers No thinking, Think a little (the
default: fast, and good for most coding), Think, Think hard and Think deeply. The choice
is saved with the project. **Undo** appears on the same row after a request changed
files, and the round button at the end sends, or stops the helper while it works. A
goal is one line above the box. Drag the top edge of the box to make it taller or
shorter, or focus the edge and use the arrow keys; double-click the edge to let the box
follow its text again. Sovra remembers the size.

**Auto answers approval requests without asking you.** This covers Sovra's own
helper and steps that other helpers send to Sovra. External helpers such as
[Antigravity](#google-antigravity) can also run steps under their own permissions,
outside these checks. Auto allows edits, commands (including risky commands and
ones Sovra cannot read), work in other folders,
network use, changes through connected services and tool servers, and steps your ask
rules would stop. Only these are refused, at once and without asking:

- a step one of your own Never-allow (deny) rules covers;
- deleting or overwriting your home folder, the disk root or a whole system folder
  (`rm -rf ~`, `rm -rf /`, `rm -rf /etc`, `Remove-Item C:\`,
  `Remove-Item $env:USERPROFILE`), also when a helper requests permission to delete
  or move it with its own file tool;
- reading or sending the places that hold passwords and keys: `.ssh`, `.gnupg`,
  `.aws`, `.env` files, `*.pem` and `*.key` files and key chains anywhere, and
  `.docker`, `.kube`, `.npmrc`, `credentials` and `secrets` outside the project (in
  your project these are ordinary files). Shared examples such as `.env.example` stay
  readable. Downloading a certificate or connecting with a key (`curl -o ca.pem`,
  `curl --cacert`, `scp -i ~/.ssh/key`) is not sending it, so it runs;
- erasing a disk (`mkfs`, `wipefs`, `diskutil eraseDisk`, `format D:`, `dd` onto a disk).

The helper is told why (for example "Not allowed: this would erase a disk."), and the
step shows that reason in the conversation. If you pick Auto while an approval card
is open, Sovra answers it for you and the step runs (or is refused for one of the
reasons above). Auto runs commands without a sandbox. The
other modes ask before anything outside the project, as before.

The session's name stands over the conversation. Press the pencil beside it to change
the name, then **Enter**; Esc keeps the old one. In a very short window the name is only
under **More**. [Name a session](coding-agents.md#name-a-session) has the other places.

Everything else sits behind **More** at the top right. On a wide window it stands beside
the conversation; on a narrow one, above it. At the top are the session's name (click it, or
the pencil, to rename it), its folder and the cross that closes **More**; sending a request
closes it too. Then, in this order:

- **How it works**: one row each for **Who does the coding**, **Model** (the first choice,
  **Same as chat (…)**, names the chat's model), **How much it thinks** and **How much it
  asks** (the same four choices as the button under the message box, each with what it
  means). A change made while the helper works shows one quiet line under its row ("… from
  its next step"); only while it works does a line say so, with **Stop and switch**.
- **Saving your work**: one line says **All saved** or how many files changed since the
  last save (click it to see which). **Save a checkpoint…** saves every change (a git
  commit of the whole project) with a few words about it. Unlike
  [the saves Sovra makes for sessions' own copies](coding-agents.md#what-the-password-check-does-not-see),
  it does not look for passwords in the files. **Try an idea on a new branch…**
  switches this folder to a new Git branch. Everyone working directly in the
  folder sees that branch. For a separate folder, give the session its own copy.
- **Advanced**, closed until you press it: **Helper style** (OpenCode's agents such as
  Build or Plan), **Language for new code**, **Instructions** (the AGENTS.md and CLAUDE.md
  files the helper follows), **Show thinking** (the helper's reasoning in the
  conversation), **Copy draft**, and the branch with **Change branch…** (create a branch
  or switch to one), **New worktree…** (the branch in its own folder under
  `.sovra/worktrees`, or `worktree.directory` in `opencode.json`, with a session there,
  leaving this session's files alone) and **Check again**. **Remove its own copy…**
  appears only for a session in its own worktree created by Sovra. It asks you to
  confirm removal of the copy and archiving of the session. Saved work stays in
  the project’s history. Sovra refuses to remove a copy with unsaved changes.
  To bring the work into the project or update the copy, see
  [When work can't go in yet](coding-agents.md#when-work-cant-go-in-yet).
- **Archive this session** puts the conversation and its work away. Find it again
  under **Sessions → Saved**.

In a narrow window, look under the name in **More** for **Terminal** and **Review
changes**. The list on the left holds your projects; the sessions are on the
[Sessions page](coding-agents.md#the-sessions-page). Type a session's name in **Find a
session or project** to see which project it is in, then press that project to go
straight to it. The list opens by itself beside the conversation when there is room and
you have more than one project. Sovra can keep up to 512 sessions, including archived
ones. It tells you when you reach the limit and cannot start another.

### Change the size of a pane

Drag the edge between two panes: the projects, the files, the conversation beside an open
file or **More**, your running project's page, and the terminal. With the keyboard, go to the edge with Tab and use the
arrow keys. A double click, or Home, puts back the usual size. The conversation always
keeps enough room to read and type, and a pane you made wide gets narrower for as long as
the window is small. Sovra remembers the sizes. A window too narrow for two panes shows
one at a time and has no edges to drag.

For sessions started through Sovra, a paired phone can start in a project, follow
the helper, allow or decline a step, answer its questions, stop it, undo its
changes and read the files. External terminal approvals stay on the computer. What the
phone reads of this page is in [Code on a phone](remote-control.md#code-on-a-phone).

While Code works on a visual task, a compatible paired phone shows the latest
preview in the conversation. Sovra makes the preview itself from the visible files
the helper saved (HTML, CSS, SVG and pictures). The helper is never asked to take a
picture, so a preview never runs a command, changes a project file or adds a question
for you. Each session keeps one preview, **Preview of the result** in Artifacts, and
every change updates that same one. Saving the same result again adds a version to
the saved copy, not another entry. You can keep typing, read an earlier step, or
reconnect and see the last saved preview. A backend-only edit does not create a
preview.

After a successful request that creates a static website, tap **Open website** in
the phone conversation. A single HTML file opens directly. A project with an
`index.html` and companion text assets can keep its scripts and styles together.
The result is served on the phone while it is open. The paired computer supplies
the files. A wider Code pane shows the result beside the conversation, and
**More results** opens earlier saved work.

### Starting from a board

On **Plugins**, each board plugin (Raspberry Pi, BeagleBone, Small boards) asks
**Which board do you have?** with one button per board. Choosing a board installs or turns
on the plugin if needed and opens that board's panel, so there is no separate Install
step; the plugin's own "set up" chat shortcuts are left out because the panel does that.
You can also name the exact model printed on the board; that choice is optional and
gives the helper that board's own pins. Every board's panel shows
the first steps from its official guide (ESP32:
[MicroPython on the ESP32](https://docs.micropython.org/en/latest/esp32/tutorial/intro.html);
Arduino: [Getting started](https://docs.arduino.cc/learn/starting-guide/getting-started-arduino/)).
For a board reached over the network, the panel follows:
[Raspberry Pi getting started](https://www.raspberrypi.com/documentation/computers/getting-started.html)
(Imager with a username, password and SSH turned on; `pi@raspberrypi.local`) or
[BeagleBone Black](https://docs.beagleboard.org/boards/beaglebone/black/)
(`debian@beaglebone.local`, or `debian@192.168.7.2` over the USB cable; password
`temppwd`). Opening the panel checks the usual address straight away (**Check again**
repeats it after an edit) with `ssh -o BatchMode=yes -o StrictHostKeyChecking=yes` and
no password, the same way Deploy connects. A board this computer has never met is not
recorded yet: the panel shows its identity code and **Yes, this is my board**. Nothing,
including the password, is sent until you confirm. If that identity has changed since
this computer last saw the board, the check stops; remove the old entry with
`ssh-keygen -R <address>` and try again. When the board refuses the key, the panel asks
for its password once (**Sign in to my
board**; the field appears only after the board answered, or after a sign-in failed) and
adds this computer's public key to `~/.ssh/authorized_keys` on the board the way
`ssh-copy-id` does: a private `~/.ssh`, mode 600, no duplicate line. Sovra uses the
existing `~/.ssh/id_ed25519`, `id_ecdsa` or `id_rsa` key and runs
`ssh-keygen -t ed25519` only when there is none. The password travels in the command
as a secret, is never stored, logged or sent back in an event, and the field is cleared
on use. **Start developing** is enabled once the key works; it opens the workspace with
a new project for that board at that address. USB boards (Pico, ESP32, Arduino) skip
the key step. The rules are in `sovra-core/src/code/board_access.rs`; the SSH work is in
`sovra-runtime/src/code/board_key.rs`.

## Give the helper skills

A skill is a set of instructions for one kind of task, kept as a Markdown file. The
helper is told each available skill's name and description, and reads the full text
only when a task matches.

1. Make a folder for the skill with a `SKILL.md` inside, in one of these places:
   - in the project: `.opencode/skills/<name>/`, `.claude/skills/<name>/` or
     `.agents/skills/<name>/`;
   - for every project: the same folders under your home folder, or
     `~/.config/opencode/skills/<name>/`.

   A Markdown file directly inside a `skills` folder (`skills/release.md`) is a skill
   too.
2. Start `SKILL.md` with a short header:

   ```markdown
   ---
   name: Release
   description: Bump the version, tag it and write the release notes.
   ---
   Steps the helper should follow…
   ```

3. Send your request. Skills are found again before every request, so a new or
   edited skill applies straight away.

To use a skill directly, write `@` and its folder name in your request
(`@release ship 1.2`). A skill without a `description`, or with
`disable-model-invocation: true`, is only used in a request that names it: the helper
can neither open it nor read its files otherwise. The same goes for a skill from the
**Skills** page with **Use it on its own when a request fits** off. Only words you typed
name such a skill: your message, your goal, or what you add after a command. An `@` in
another session's message, in a command file, in Sovra's review of a goal or in a line
that starts with `>` does not, and neither does one in words from Chat that a button, a
task or the AI wrote. A skill you switched off on the **Skills** page is not
used in Code. When two folders
hold a skill with the same name, the project's `.opencode` copy wins. Files over
256 KB are ignored, and a rule that denies `skill` for a name hides that skill.

## Change how the built-in helper works

The helper runs as OpenCode's `build` agent, or `plan` while the session is in
**Plan** mode. A file named after one of them in `.opencode/agents/` (for example
`.opencode/agents/build.md`) changes that agent for the project: its text joins the
project instructions, and permission rules in its header apply after the project's
own. Files under `~/.config/opencode/agents/` apply to every project. OpenCode's older
format (`tools:` and `permission:` maps, `prompt:`) is read too, and the order in
which you write rules is kept, because the last matching rule wins.

Agent files are read again before every request. A file Sovra can't read is skipped
and noted in the log.

## Let the helper look things up

The helper can also search what Sovra remembers about you and your work (the same
memory the chat uses) with its `search_knowledge` tool. It searches the way chat
does, by meaning as well as by words, and finds nothing while remembering is
switched off. It only reads; nothing is written to memory from the Code tab.
Notes from a [group](groups.md#use-a-group-in-a-chat) are found only when every
project linked to this coding project is shared live with the same one group, and
then only that group's. Otherwise no group is used or asked. A session uses the notes
of one group at most, also after a restart. If its projects are for another group later,
the helper gets no group's notes and tells you that a new session can use them. Agents
in one project hear of each other only when they were given the same group's notes, or
none.
Whoever does the coding has this search (see
[Choose who does the coding](#choose-who-does-the-coding)), except a program in
[its own screen](#use-its-own-screen): Sovra gives it no search and no notes.


The helper can fetch a web page you name, such as a library's documentation or an
issue, and read it as Markdown, plain text or the page source. Pages on your own
computer or local network are never fetched, and every redirect is checked against
your rules before it is followed. A page over 5 MB isn't read, and a fetch stops
after 30 seconds unless the helper asks for longer (two minutes at most).

To stop or limit fetching, add a `webfetch` rule to the project's `opencode.json`;
**Always allow** on a card saves that site. The helper can also search the public web
(`web_search`) and open a result with `webfetch` or `read_web_page`. Each search and
each page is checked against your rules. The **Web search** switch turns both searches
and page reads off for Sovra's own helper. Claude, Codex and the other programs have
web tools of their own: see [Web search off in other programs](#web-search-off-in-other-programs).

## Choose who does the coding

Sovra's own helper does the coding unless you choose another. Under **More**, **Who
does the coding** lists it beside **Claude** (Anthropic), **Codex** (OpenAI),
**Grok** (xAI), **OpenCode** and [**Antigravity** (Google)](#google-antigravity).

The quickest way is to type it: `/coding-helper Claude` in chat or in Code's own
message box chooses Claude for the open session (`/coding-helper` on its own shows
the choice, and `/coding-helper Sovra` goes back). After switching projects, open
a session in the selected project before using the shortcut in chat. The shortcut
leaves sessions in other projects alone.

If that helper is not on this computer yet, what happens depends on the helper:

- **Grok and OpenCode install themselves**, so Sovra does it. Typing
  `/coding-helper OpenCode` starts the maker's own installer straight away; choosing
  it under **More** shows **Install OpenCode** to press (hover it to see the exact
  command). **More** says **Installing…** while it works, the helper is ready as soon
  as it finishes, and if it fails the line says why and the button becomes
  **Try again**. No chat model is involved, so this works whichever model you use,
  or none. On Windows these two are set up in chat.
- **Claude and Codex need Node.js.** When Node.js is on this computer there is
  nothing to install: Sovra fetches the pinned helper on your first request. Without
  Node.js, Sovra adds their plugin and starts their set-up in chat by itself; each
  install step shows its approval card, and it needs a capable chat model.

- **Antigravity** uses Google’s own command-line program. **Set up** opens
  [Google’s instructions](https://antigravity.google/docs/getting-started/?tab=cli).

### Use its own screen

Claude, Codex, Grok, OpenCode and Antigravity each have their own screen, the one
you get by typing `claude` or `codex` in a terminal. A session can run that screen
inside Sovra. **New session** has **Use its own screen** for these five, switched
on to begin with. Switch it off and the helper answers in Sovra's conversation
instead, like Sovra's own helper.

- **Its model (optional)** takes the model's name as that program writes it, for
  example `haiku` or `sonnet` for Claude. Leave it empty for the program's usual
  model. OpenCode has no such box: choose its model inside OpenCode with `/models`.
- Sovra adds nothing to what you write: no notes about you, your groups or the other
  sessions, and none of its own tools.
- The program is found the same way Sovra finds it for conversations, and signs in
  with its own account. Its own questions, such as whether to trust the folder,
  appear in its screen for you to answer there.
- Every key goes to the program while its screen has the keyboard, including Esc,
  Tab, Shift+Tab and Shift+Enter, so its own shortcuts and commands work.
- Above the screen Sovra says **Working…**, **Waiting for you**, **Asked for you**
  (it rang for you), **Finished** or **Ended with a problem**, and what it is
  working on: the title the program gives its window, or your first request. A
  screen that only repaints itself, or shows what you type, does not count as
  working.
- The session counts in **needs you** like any other while its program waits, so
  **Go to the next that needs you** and the numbers on the project reach it.
- In **Sessions → Live panes** its pane shows the same screen. The pane's message
  box types your message into the program and presses Enter; **Stop** sends it Esc.
  A project's command file or a Sovra skill written there as `/name` is not looked up:
  the words go in as they stand, because the program has `/` commands of its own.
  [One message to several sessions](coding-agents.md#one-message-to-several-sessions)
  types it into each.
- **End** closes the program. After that, or after Sovra restarts, the page says
  the program is not running and **Resume** starts it again on the newest
  conversation it had in that session's folder. If it has none there, it starts
  fresh. A model typed when the session began is not remembered for **Resume**.
- The program uses its own permissions. It can run commands or change files
  without asking Sovra, even outside the project copy. Check its settings
  before you start. Switch off **Use its own screen** to see **How much it
  asks first** in Sovra.
- You can start the request with a bulleted list. In the model box, enter
  only a model name. Keep secrets out of both boxes because other programs
  on your computer may see the launch arguments.
- A message that starts with `!` is not typed into the program, from your phone or from
  this computer, because Claude and some others can run it as a command without asking.
  Type it in the program's own screen. While the program starts, each line of a message is
  sent on its own, so then no line may start with `!`.
- **Update from project** types its request into the program once that has drawn nothing
  for two seconds and has not rung for you.
  **Run** and **Deploy** ask you to write in its screen instead, because there is no
  Sovra conversation to start them in.
- Other sessions cannot write to it, also not after **End**: only you do. An agent
  that tries is told to tell you instead.
- Once the program rings for you, and the page says **Asked for you**, Sovra types
  nothing into it until you have typed in its screen: not from the message box, not
  from **Message several sessions…** and not from your phone. Enter could accept what
  it asks. Some programs also ring when they finish.
- The bell is the only sign Sovra goes by. A program that asks without ringing looks
  finished, and a message or **Update from project** can then accept what it asks. Look
  at its screen before you use either.
- On a phone the session is listed with its name and counts in what needs you. Its
  screen is on the computer.

To set up a helper that has a Sovra plugin, follow these steps.

1. Open **Plugins → Made by Sovra** and install the one you want.
2. Press **Set up**. Sovra installs the helper's own program, asking first.
3. Press **Sign in** and sign in with its maker. You use your own plan or key; Sovra
   never sees or stores it.
4. In a Code project, open **More** and choose it under **Who does the coding**.

A helper that is on this computer but has nobody signed in can be signed in without
the plugin and without a chat model: **New session** lists every helper under **Who
does the work** with an **Install**, **Set up** or **Sign in** button, see
[Signing in to a helper](coding-agents.md#signing-in-to-a-helper). When a request
fails because nobody is signed in, Sovra says "Claude isn't signed in on this
computer yet. Press Sign in to Claude." and that button stands above the
conversation.

A helper that is not on this computer yet is marked *not set up yet* in the list, and
choosing it offers **Install** or **Set up** as described above.
Sovra also looks in the folders these helpers install themselves into, so one set up
a moment ago is found without restarting Sovra.

What stays the same whoever codes:

- Every step, change and plan shows in the conversation, and your files sit beside it.
- **Ask first**, **Edits allowed**, **Plan only** and **Auto** decide what may happen
  without asking when Sovra receives a permission request. The helper’s own rules
  can allow some actions without a prompt. Sovra’s rules
  answer for you, so the same approval cards appear and the same saved "Always allow
  this" rules apply. In **Auto**, Sovra answers each of its questions at once with no
  card, and refuses only what Auto refuses for its own helper.
- **Stop** stops it. **Undo** puts the files back as the request found them, from the
  snapshot Sovra takes around every request.
- It can search what Sovra remembers, shown as a **Search memory** step.
- The language you chose for new code and your board are told to it.
- With every request it is told who else is working on the project
  ([what agents know about each other](coding-agents.md#what-agents-know-about-each-other)).

What differs:

- The helper brings its own model. Its choices (model, how hard it thinks) appear
  under **More** after your first request, in its own words, in place of Sovra's
  **Model** and **How much it thinks**. One changed while it works takes hold before
  its next request ([change how it works while it works](#change-how-it-works-while-it-works)).
- It reads its own instruction files (`CLAUDE.md`, `AGENTS.md`) and uses its own tools
  and the connections set up in its own program.
- Pictures and files attached in the box go only to Sovra's own helper. A message for
  another helper with something attached is refused before it is sent, and so are a
  typed `/command`, **Run** and **Deploy**. What you attached stays above the box.
- **Goals** (`/goal`) and summarising the conversation need Sovra's own helper, which
  keeps the conversation itself. **Revert to here** on an older request also needs it;
  **Undo** of the latest request works for every helper.
- Sovra's own helper is refused a change to a file another agent is changing right
  now in the same folder, and is told during a long request when another agent
  starts on the project. Another helper writes its files itself: it is only warned
  about such a file, and learns of a new agent with its next request
  ([two agents and one file](coding-agents.md#two-agents-and-one-file)).
- Changing to another helper part-way keeps the conversation on screen and tells that
  helper what was said so far. Sovra's own helper keeps its own conversation and
  carries on from it when you choose it again, without what the other helper did in
  between; say what changed if it matters.

### Web search off in other programs

The **Web search** switch in Settings always covers Sovra's own helper. The other
programs search the web with tools of their own, so look here at what the switch does:

| Program | In its own screen | In Sovra's conversation |
| --- | --- | --- |
| Claude, Codex, Grok | Starts without its web search | Can still search the web |
| OpenCode, Antigravity | Can still search the web | Can still search the web |

With the switch off, **New session** says which of these holds for the program you
chose. Good to know:

- Sovra tells the program when it starts or when you press **Resume**. One that is
  already running keeps what it had: press **End**, then **Resume**.
- Commands the program runs, and plugins and services you added to it, can still
  reach the internet. The program also needs its maker's service to work.
- For OpenCode, set `webfetch` and `websearch` to `deny` in its own settings. Sovra
  doesn't do it for you, because a project's settings can undo it. Antigravity has
  no setting that Sovra knows to turn off its search.

### How it works

Sovra starts the helper's own program on this computer and talks to it over the
[Agent Client Protocol](https://agentclientprotocol.com): JSON messages over the
program's standard input and output. One client in Sovra serves every helper; a helper
is a name, the plugin that sets it up, and the command that starts it
(`crates/sovra-core/src/code/engine.rs`). Those commands are part of Sovra, not of the
plugin, so a changed plugin can never make Sovra start a different program.

The program is kept running between requests. If it ends (it crashed, the computer
ran short of memory, or it was closed from outside Sovra), the request it was working
on ends with a message that says so. Your next message starts the program again and
reopens the conversation it saved, when that helper can reopen one; otherwise the
helper is told what was said so far. A request is never left waiting on a program
that is gone.

| Helper | Program Sovra starts |
| --- | --- |
| Claude | `claude-agent-acp`, or `npx -y @agentclientprotocol/claude-agent-acp@0.115.1` |
| Codex | `codex-acp`, or `npx -y @agentclientprotocol/codex-acp@2.13.0` |
| Grok | `grok agent stdio` |
| OpenCode | `opencode acp` |

The protocol messages and the mapping from a helper's updates to Code's steps, changes,
plans and approval cards are pure and tested in `crates/sovra-core/src/code/acp.rs`.
The runtime owns the program and its pipes (`crates/sovra-runtime/src/code/engine.rs`)
and the memory search it hands to the helper: a tool server on this computer's
loopback address only, behind a secret made fresh each time Sovra starts
(`crates/sovra-runtime/src/code/knowledge.rs`).

On a paired phone the same choices appear. Each setting under **More** is named with
its current choice (`Who does the coding: Grok`, `Model: Grok 4.7`), which is how the
phone apps list a project's settings, so the helper picker and the helper's own choices
show there without a change to the apps. Steps, plans, approval cards, **Stop** and
**Undo** are the same events as for Sovra's own helper.

To try a real helper from a checkout, with it installed and signed in:

```sh
SOVRA_LIVE_ENGINE=grok cargo test -p sovra-runtime --lib live_engine -- --ignored
```

### Google Antigravity

1. Select **Antigravity** under **New session → Who does the work**. For an open
   conversation choose **More → Who does the coding**. The shortcut is
   `/coding-helper antigravity`.
2. If it is missing, choose **Set up** and follow Google’s CLI instructions.
   Install a version that supports [the Antigravity connection](https://antigravity.google/docs/cli/acp/).
   The command `agy acp --help` should list `--process-per-session`. Reopen
   **New session** to check again.
3. Choose **Sign in** on the computer if prompted. Once it says **Ready**,
   check the project and describe what you want done. Each session uses the
   folder or separate Git worktree you chose.

Antigravity uses your Google account, quota, tools and
[permission settings](https://antigravity.google/docs/ide/extensions/acp/).
Sovra requests Plan mode for planning and Default mode for other work.
Wait for Antigravity to finish or press **Stop** before switching into or out of
**Plan only**. This keeps the displayed mode in sync with the current request.
Sovra can only ask about steps that Antigravity sends for permission.
[Google’s own defaults](https://antigravity.google/docs/permissions/?tab=cli)
can allow project edits and sandboxed commands without prompting. Review
those settings before you start. Sovra will stop if it cannot select the
required mode or guarantee review after an uncertain interruption.

## Change how it works while it works

You don't have to wait for a step to end to change how the helper works:

- **How much it asks** (the first button under the box) applies at once, except for
  switching [Antigravity](#google-antigravity) into or out of Plan only. The next
  step is judged by the new mode, and a step already waiting on its card runs straight
  away when the new mode allows it (picking **Edits allowed** while an edit waits lets
  that edit through). A step the new mode still asks about keeps waiting for you;
  nothing is refused for you. Picking **Auto** answers every waiting card, so each
  step runs unless your Never-allow rules or Auto's short refusal list stop it
  ([Auto](#four-steps)). The mode is saved with the session, kept after a restart,
  and another helper with modes of its own is told at once. **More** names it as
  *How much it asks: …*, and so does the session's card on **Sessions**.
- **Model** and **How much it thinks** (or another helper's own choices, such as
  *Model* and *Reasoning Effort*) can be changed while it works. A model is not
  swapped under a step that is running, so the new choice is saved at once and takes
  hold when the current step ends, before its next request. Until then the line under
  it says *Grok 4 Fast from its next step*.
- **Who does the coding** can only change between steps. While it works, **More**
  says *Grok is working. You can switch when it finishes this step.* with a
  **Stop and switch** button: it stops the step as **Stop** does, then puts you on
  the choice.

Every control under **More** that cannot be used at the moment says why, in words a
screen reader reads too.

## Keep typing while it works

You don't have to wait for the helper. Type in the box while it works:

- **Enter** (or **Send**) gives the message to the helper at its next step, as OpenCode's
  *steer* does. It shows in the conversation where the helper read it.
- **⌘Enter** (Ctrl+Enter on Windows and Linux) waits until the helper finishes, then
  goes out as your next request, as OpenCode's *queue* does.

Type **@** and part of a file name to mention a file: pick it from the list, and the
helper gets that file's text with your request, as OpenCode attaches it. `@src/app.rs#L10-20`
sends only those lines, and `@src` lists a folder. Files your rules hide are never sent.

Typing **@** and the name of one of the project's helper agents (say `@docs`) hands that
request to it instead.

Paste a picture into the box, or press **+** to choose pictures and text files. They wait
above the box (each with a **×** to take it off) and go with your next request: pictures
to a model that can see them, text files as OpenCode attaches them. This works with
Sovra's own helper. Claude, Codex, Grok, OpenCode and Antigravity cannot be sent pictures or files
from Sovra yet: a message with something attached is not sent to them and Sovra says
why. Your words stay in the box and what you attached stays above it, so you can take
it off and send again. A message that was already waiting for the helper when you
attached something is sent as it was, and the attachment stays above the box for your
next message. **Carry on** sends the interrupted request again as it was: what is
attached now stays above the box for your next message too.

A Sovra shortcut that does something, such as `/new-session fix the login`,
`/coding-sessions` or `/carry-on`, runs directly in this box. In Chat, a shortcut
on its own shows help with an action such as **Open Sessions**. In Code, a project command file of the same
name and Code's own commands (`/help` lists them) come first, and any other `/word`
goes to the helper as before.

Start a line with **!** to run a command yourself, such as `!cargo test`: it runs in the
project folder without the helper, the output shows in the conversation, and the helper
reads it with your next request. A rule that forbids the command still applies.

**Up** in an empty box brings back what you sent before, newest first; **Down** goes the
other way. With text of your own in the box, the arrows move the cursor as usual.

Waiting messages are listed above the box. **Send now** moves a waiting message up to the
helper's next step; **×** removes it. **Stop** keeps them, marked *Held*: nothing you typed slips into a
later request unless you press **Send now**. A message sent while the helper summarises
the conversation (`/compact`) waits for the summary. Command files (`/name`) wait until the helper is idle.

## Answer the helper's questions

When a choice is yours to make, the helper can stop and ask. The question appears
in the conversation with its options: pick one to answer, press **Type your own
answer** to write something else, or choose **Skip** to let the helper decide. When
the helper asks several questions at once, or a question allows more than one answer,
pick your options and press **Send answers**. Stop also dismisses a waiting question.

When a step needs approval, choose **Allow** or **Don't allow**.
Open **More choices → Tell it what to do instead** to skip the step and
give the helper a different instruction.

## Edit files yourself

A file opened from **Files** can be changed in place. Once it differs from the copy
on disk, a dot appears on its tab and **Save** (⌘S, or Ctrl+S) appears beside it.
Unsaved text stays when you switch tabs. If the helper changed the same file after you
opened it, Sovra refuses the save and says so, rather than overwriting its work; copy
your text, close and reopen the file, and paste it back.

In a headless run (`--code-headless`) no one is there to answer, so questions are
skipped with a note telling the helper to use its judgement. With `--auto`, each
question takes its first option, which the helper is asked to make its recommended
one.

## Hand work to a helper agent

For a large search or a self-contained piece of work, the helper can start a second
helper with a fresh conversation:

- **explore** searches and reads quickly and never changes files;
- **general** can do multi-step work, following your permission mode.

Its steps appear in the conversation labelled with that helper's name. **Explore**
never changes files. **General** follows your permission mode, so its edits ask or not
as that mode says, and **Undo** covers them. A project can add more helpers the main
helper may call, with `mode: subagent` or `mode: all` in an agent file (see
[Agents, going back, copies and review](#agents-going-back-copies-and-review)). Only
its final report goes back to the main helper. A helper agent can't start another one,
and it doesn't use connected services. The main helper waits for the report before it
carries on.

## Go back to an earlier request

Each request you sent has a **Go back** arrow beside it once the helper is idle. It puts
the files, the conversation and what the helper remembers back as they were before that
request, as OpenCode's revert does. Messages typed while the helper worked and `!` commands
are part of the request around them and have no arrow of their own.

## What a project uses

While a Code project is open, the status bar shows what it has used so far: tokens, the
cost when the model's price is listed in Models, and how full the model's context is
(`12.3k tokens · $0.04 · 18% of context`). `/usage` gives the full breakdown: tokens sent
and written, cache reads and writes, thinking, cost and context.

## Built-in commands

Type `/` in the Code box to see every command. A command file of your own with the
same name (see [OpenCode commands](https://opencode.ai/docs/commands/)) takes its place.

| Command | What it does |
| --- | --- |
| `/init` | The helper reads the project and writes or improves `AGENTS.md`; text after it says what to focus on |
| `/review` | The helper reviews your uncommitted changes, or a commit, a branch or a PR number you add |
| `/undo` | Puts back the files the last request changed (same as **Undo changes**) |
| `/compact` (`/summarize`) | Summarises the conversation now to make room |
| `/new` (`/clear`) | Starts a new project |
| `/sessions` (`/resume`, `/continue`) | Opens the **Sessions** view |
| `/rename` | Renames the session; with no name it opens the name field |
| `/models` | Opens **More** on the model |
| `/agents` | Opens **More → Advanced → Helper style** to choose the helper’s role |
| `/copy` | Copies the conversation as Markdown |
| `/export` | Saves the conversation as a Markdown file in the project and opens it; an existing file is never replaced |
| `/usage` | Shows the tokens, cost and context the session used |
| `/help` | Lists the commands |
| `/goal` | Keeps working toward a goal (below) |

## Keep working toward a goal

Type `/goal Make the opening times easy to read on a phone, and check the tests`
in the Code composer. Sovra saves the objective for this session, starts work,
and independently reviews the evidence after each turn. If something remains,
it takes the next step automatically. The goal stays visible above the composer;
click its status for the full objective, reason and continuation count.

Typed in chat, `/goal` with something to do is new work: Code asks where to save
it first (step 1 above) and starts the goal in the folder you choose. The
controls below (`/goal pause` and the rest) typed in chat go to the project that
is open, because they are about its goal.

- `/goal` shows the current goal and usage.
- `/goal pause` prevents further automatic turns. The current turn can finish;
  **Stop** also stops that turn and pauses the goal.
- `/goal resume` or `/goal continue` resumes a paused goal with a fresh continuation
  allowance. If it is already active, the same goal keeps working without restarting
  its turn or resetting its progress. With no saved goal, Sovra asks you to set an
  objective; a completed goal stays complete. These commands never replace the
  objective with the word “continue”.
- `/goal clear` removes the saved goal without deleting files or conversation.
- `/goal <objective>` for a helper whose goal is active or paused asks, under the
  box you typed in (the conversation's box or the session's pane on **Sessions**):
  - **Add to its current goal** adds your words to the goal as one more point
    (“Also: …”). A helper at work reads them at its next step and the whole goal is
    reviewed when its turn ends; one that is not working goes on with them now.
  - **Start it as a separate goal** starts a new helper on the same project, with
    the same helper, model, thinking, language, asking mode, own-copy choice and
    overall goal, working on your words at once. The first helper keeps its goal.
    If the new helper cannot start working (no model connection, say), it keeps
    the goal paused with the reason, and **Resume** starts it.
  - **Cancel** keeps your words in the box.

  Where Sovra cannot ask (a message from the phone, or a headless run), the words
  are added to the current goal, and the conversation says “Added to its current
  goal”. When a helper at work already has 20 messages waiting, nothing is added:
  remove one, then send the words again. A goal together with what is added must stay within 4,000 characters;
  otherwise start it as a separate goal.
- `/goal <objective>` after a goal is met replaces it and starts at once. If a turn
  is running, it starts when that turn finishes. Pause, clear, adding and
  replacement cancel any pending review.

Objectives allow up to 4,000 characters, optionally wrapped in matching quotes.
Each session owns its goal; another session, worktree or helper does not inherit it.
Goals need Sovra's own helper: `/goal` for an agent run by Claude, Codex, Grok, OpenCode or
Antigravity, typed or from the phone, is refused with that reason and nothing is saved.
Normal permissions and approval cards still apply. The Skills page's **Keep working
toward a coding goal** opens Code with an editable example.

Goals pause when help is needed, after a failure or restart, after three consecutive
stalls, or at 50 continuation rounds. A reviewer has no tools and must check evidence
for the whole objective. Invalid verdicts get one retry; an overfull review can
summarise once. A review has a two-minute deadline. Waiting is allowed only for
actual owned background commands, with a 30-minute limit without a completion;
a development server is not evidence that a goal should keep waiting. Helper
agents are awaited by the worker and cannot spawn their own helpers.

Headless runs also accept `--prompt '/goal <objective>'` and print `goal` JSON
records. They wait through intermediate turns, return success only for a completed
goal (or a successful control command), and retain the existing one-hour deadline.
Use paths in the objective for the helper to read files; `--file` cannot be combined
with `/goal`. Use `--continue` to control the folder's latest saved session.

Goals run inside Sovra (`sovra-core/src/code/goal.rs`,
`sovra-runtime/src/code/goal.rs`). They use Sovra's own helper, not a separate
OpenCode process.

## Long sessions

A model can only read so much at once. When a session's last request came close to
that limit (within 15 % of it, and at least 16,000 tokens), or the model turns a
request down as too long, Sovra asks it to summarise the conversation so far: what
you're after, your requirements and decisions, what is done and what is next, and the
files that matter. The helper then carries on from that summary, and the
conversation shows **Older messages were summarised to save space.** Your files and
the transcript on screen aren't changed. If the summary doesn't come back in that
form, nothing is replaced and the helper keeps the full conversation.

Sovra’s built-in helper waits for large edits even when the model sends the
file in pieces before there is anything to show. A step can go up to 15 minutes
without a model event. Running tools, approval waits and retry pauses do not
count toward that limit. [Connection recovery](models.md#if-your-internet-drops-during-a-reply)
applies before a call returns output. A call that already produced output is
never replayed automatically.

When a model call fails for a reason worth retrying (the provider is busy, a call
times out, or the network dropped), the helper tries again on its own. The first wait
is about 2 seconds (**Attempt 2 – retrying in 2s**); later waits double, up to 10
seconds, for at most 10 retries. A provider that says how long to wait is honoured, up
to 15 minutes. A timed-out call is tried at most three more times. If this computer
cannot reach the provider or the OpenRouter connection closes before the response
headers arrive, waits are capped at 30 seconds and retrying stops
an hour after the first such failure. A bad key, a bad request or a used-up quota is
not retried.

Sovra stops waiting on a model only when the service has really gone quiet. A service
on the internet that sends nothing at all for 2 minutes, not even the small
keep-alive signals OpenRouter sends while it waits, is given up (Ollama and other
servers on this computer get 10 minutes, room to load a large model). Such a call is
not retried, because asking again would only make you wait as long a second time; the
conversation says **The AI service sent nothing for 2 minutes, so Sovra stopped
waiting. Send the request again; if it keeps happening, pick another model under
More.** A model that keeps sending while it writes out a long file or command is
never cut off by that limit, however long each piece takes; the status keeps saying
the next step is being prepared. Only a single step still unfinished after
15 minutes is given up, with **The model has been writing for 15 minutes without
finishing a step, so Sovra stopped waiting.** and the same advice. These limits apply
to the Code helper only. Chat, reading documents and other requests keep a
10-minute limit, because a model that thinks before it answers can be silent that
long while it is still working.

## Long results

When a command or search prints more than 2,000 lines or 50 KiB, the helper sees the
start and a note saying where the full text was saved, so it can read or search the
rest. Saved output is private to your user account, kept in Sovra's data folder
under `code/tool-output`, and removed after seven days.

## Working in the Code workspace

**Code** is a native coding workspace, Sovra's own take on OpenCode and the Claude
Code desktop app, with no extra program to install.

### Getting there

You can ask Chat to prepare a project first. Try “Find the Sovra testing
folder, then search the web for the latest React setup and start a new React
project called System Monitoring.”

1. Chat looks for a matching folder on this computer. It can match
   `SovraTesting` to “Sovra testing”. If it finds several, choose one.
   If it misses yours, use **Choose folder…** to browse for the parent folder.
2. When you ask for research, Chat searches for the public topic once the
   location is settled. If search is off or nothing relevant comes back,
   Chat pauses. You can **Try again** or **Cancel** to edit your words.
3. In **Review your project**, check the suggested subfolder, helper and
   editable request. The request includes recent chat context and any research
   with its sources. Answers that used a group's notes are left out, and the
   request says so. Remove anything you don’t want to share before pressing
   **Start**. Confirm making the new folder when asked. If you have another
   draft in Code, finish it first and use **Review in Code** from Chat.

For a direct request to build or change a website, app or program, **Code**
opens with your words and asks where to save the new project.
a folder of its own is already suggested, so press **Start here**, type another place,
or choose a folder, and the helper starts. A project that was already open is only
used if you press **Keep working on …**. `/goal` with something to do works the same
way from chat. Type `/code` on its own for an empty start.

Everyday words work too: "I want to start a new coding project", "let's code",
"program my Arduino" or "take me to the coding page". Sovra reads the last few messages,
so "start a new project on it" right after talking about your Raspberry Pi is a project
for that Pi. If you have discussed more than one Pi, Sovra uses the most recently
discussed one in the recent conversation. The Start page says which board, and the
project opens set up for it, at the paired Pi's own address when the chat is about one.
If the chat named a Pi without showing its paired card, Sovra does not guess by sending
the project to a different paired Pi; choose the intended board under **More**.
Talk that only mentions code
("how do I start a project?") stays in chat. If the chat helper understands you want to
make software in words Sovra did not catch, its reply has an **Open in Code** button
that takes the same path. A Pi chat card's **Build a project** does the same, carrying
whatever you have typed.

**What a group shared stays in the chat.** The folder you choose can be for other people,
so Code is not given an answer that used a group's notes, nor a button in it. What you
typed goes along. **Open in Code** under such an answer starts with your own question, and
with the board that the button's card names. The Start page says when something was left
out: tell the helper yourself what it needs from there. When the message box holds such
words that you did not type, a Code shortcut does not send them and says why.

**Only what you type can run something in Code.** In words that a button, a task or the AI
wrote, `!command`, `/command` and `@skill` are passed on as plain words. Type them yourself
to use them.

The rules are in `sovra-core/src/code/entry.rs` and `sovra-core/src/workspace/for_code.rs`. Click the model name at the bottom left to
change the model you are working with. The chat-based builder (see
[Build or change something](skills-and-file-knowledge.md#build-or-change-something))
remains available.

Each folder you open is a project. Press **Projects** and choose a folder, then
**Sessions** to see just its sessions. Work continues in the other projects. **All
projects** shows sessions from every folder. Project counts include saved terminal
sessions and count a team once. Sessions you put away are under **Sessions → Saved**.
Open **Git** to see the selected project’s branches, worktrees and
sessions together. If you opened a folder inside a larger repository, check
the [top-level folder](https://git-scm.com/docs/git-rev-parse#Documentation/git-rev-parse.txt---show-toplevel)
shown on the Git page and in the review. A pull or merge can change files
anywhere in that checkout. Choose **Review merge** to see what a feature will change,
or **Review pull** to check the remote and destination before **Pull updates**. See
[Review and merge a branch](coding-agents.md#how-projects-and-git-fit-together).

To add one, press **Projects → New project → Choose a folder…** and browse for a
folder or Git repository. You can also type a full path and press **Open folder**.
When the folder is missing, check the path and press **Create the folder** or
**Cancel**. The project you choose becomes the default for **New session**. The workspace opens with file previews, the coding helper
and command output. Board setup remains available through
**Plugins → Made by Sovra**.

### How much the helper asks

Choose the coding model under **More**, and how much the helper asks with the first
button in the message box (**Ask first**, **Edits allowed**, **Plan only** or
**Auto**). Type what you want in the message box and press Enter. The helper reads
the project, edits files, runs your build and tests, and streams every step: each
change appears as a `+N −M` diff.

- **Ask first** (manual): every edit and command waits for **Allow** or **Don't allow**
  on its card. **More choices → Allow all edits** switches the session to **Edits allowed**.
- **Plan only**: the helper explores and proposes, and changes nothing.
- **Auto**: runs every step without asking you. Only your own Never-allow rules and
  steps that could wipe your computer or expose passwords are refused
  ([the list](#four-steps)).

**Undo** puts back every file the last request changed, and **Stop** ends a request at
once. Each session keeps its own model, mode and unsent draft, and follows
`AGENTS.md` / `CLAUDE.md` from the project.

### Approval cards and rules

The card explains the proposed step and where it will happen.
**Allow** approves one step. **Don't allow** declines it. In the conversation,
**More choices** includes **Always allow** for similar steps in this project,
**Tell it what to do instead**, and **Allow all edits** for a file change in
**Ask first**. That last choice applies to later file edits in this session.
Commands still ask. A saved approval never overrides a block.

Open **Show details** to check the exact request. Long requests and file
changes open with their details visible. The details scroll above the buttons.
With the keyboard, press Tab to reach the
box, then use the arrow keys, Page Up and Page Down. Past 64 KiB the request
begins by saying how many characters are missing. Beside the buttons Sovra says when a change
has more lines, or a longer line, than it shows. Characters that cannot be seen, or that
reorder text, are written out as codes such as `\u{202E}`, and Sovra says so.

Some open models write a step out as text instead of making it. When the finished reply
ends with one complete call to a tool Sovra offered, Sovra's own helper takes it as that
step, under the same rules and the same card. One that was cut off, quoted in an answer,
or could be read in two ways stays text and does nothing
(`crates/sovra-core/src/code/text_calls.rs`). So does one you wrote yourself or that the
helper read in a file and only repeats.

Put standing instructions in `~/.config/opencode/AGENTS.md` (or
`~/.claude/CLAUDE.md`) and per-project `AGENTS.md` files. Reusable requests go in
`.opencode/commands/<name>.md` and show up as `/name`, with `$ARGUMENTS`, `$1`…`$N`
and `` !`command` `` blocks.

### What is kept, and project settings

Conversations, todos and undo checkpoints survive restarting Sovra in private local
storage; invalid saved history is kept and reported. A conversation is saved while the
helper works, about every 15 seconds (less often for a very long one on a slow disk),
and when a turn ends or is stopped. A crash can lose the last words of the reply and
what a step printed since the last save, but not the request, the steps that can change
something, or the messages that waited.
Changing models keeps the conversation.

When Sovra quits, crashes or is ended in the middle of a turn, the session is shown as
interrupted the next time Sovra opens, and its steps say what is known: a step that had
begun may or may not have finished, and one that still waited for your OK did not run.
Messages that waited are kept and are not sent by themselves. Nothing starts by itself.
A note under the conversation lists those steps with **Carry on** and **Leave it**, and,
on Linux, programs the earlier run left going, each named, with **Stop it and carry on**
and **Stop it**. The next
request, whether it comes from Carry on or from a message you write, is told what was
going on and to check each such step before repeating it. When a step may already have
happened, every change in it asks first, even one saved with **Always allow** (Claude
or OpenCode whose own settings allow steps unasked is not sent the request). In
**Auto** nothing asks, so this request runs as any other Auto request does: the helper
is still told to check its last steps first. `/carry-on`
carries on every interrupted session that stopped between steps
([details](coding-agents.md#carry-on-after-sovra-stopped)).

Closing the window while the helper works leaves its turn, goal, background commands
and terminal running; quitting Sovra ends them. See
[Close the window and agents carry on](coding-agents.md#close-the-window-and-agents-carry-on).

Code reads instruction files listed in `opencode.json(c)`, resolves `{env:NAME}` and
`{file:~/path}` values, and refreshes project permissions and formatter settings
before each turn; configuration errors stop new work and appear in Code. A session
model takes precedence over the project's configured model, which takes precedence
over the chat default, and `snapshots: false` turns off project captures and edit
backups. The **Web search** switch controls web searches and page reads of Sovra's own
helper ([other programs](#web-search-off-in-other-programs)).
Background command results continue the current task automatically; **Stop** holds
them for the next request.

### Run without a window

For scripts and CI:

```text
sovra --code-headless --folder <dir> --prompt <text>
      [--mode manual|accept-edits|plan|auto] [--auto]
      [--continue | -c | --session <id> | -s <id>] [--fork]
      [-m <provider/model[#variant]>] [--agent <name>] [--title <text>]
      [--file <path>]...
```

This runs one request without a window and prints one JSON object per line in the
shape `opencode run --format json` uses: `text`, `reasoning`, `tool_use`,
`step_start`, `step_finish`, `todos`, `committed` and `error`, each with a
`timestamp` and `sessionID` (plus a first `session` line). Sovra also prints `goal`,
`preparing`, `retry`, `notice` and `session_idle`. Nobody can answer an
approval card, so cards are declined unless `--auto` allows whatever no rule refuses.
With `--mode auto` no card appears at all: every step runs except what
[Auto](#four-steps) refuses.
`--continue` (or `-c`) picks up the folder's latest session; `--session` (or `-s`)
names one, and `--fork` runs in a copy of that session. `-m` and `--agent` choose the
model and agent for this request; `--title` names the session. `--file` may be repeated
and attaches a text file (up to 10 MiB each) to the request. Exit code 0 when the
request finishes, 1 when it fails, 2 for a usage error. While another Sovra has your
coding work open, the run fails and says how to see or stop that Sovra.

## Agents, going back, copies and review

In **More → Advanced → Helper style**, choose **Build** (the default),
**Plan**, or an agent the project defines in `.opencode/agents/<name>.md` or the
`agents` setting of `opencode.json`. A project agent can choose its own model, how many
steps it may take, its own rules and its own instructions; the setup chip names the
agent you picked. `/agents` opens the picker.

Each of your requests has two small buttons once the helper is idle: **Go back** puts
the files and the conversation back as they were before it, and the copy button starts
a new session from just before it, with the request ready to change (your files are not
touched). After **Go back**, **Redo** (or `/redo`) brings back what it took away, until
you send a new request. `/fork` copies the whole conversation.

`/export json` saves the conversation as a file in the project; `/import <file>` opens
such a file as a new session, here or on another computer. `/export` alone saves a page
you can read.

Services you connected under **Connections** work in Code too: the helper can use
their tools and read the documents they offer, and their prompts appear in the `/`
menu as `/<service>:<prompt>`. If the project's `opencode.json` lists services
(`mcp.servers`), More shows them with **Add to Connections**; nothing starts until you
add one, and a program asks you first.

Already running a coding helper in another terminal on Linux or macOS?
Open its folder in **Projects** and choose **Sessions**. Search across open
and saved sessions, then open a session to read recent messages, inspect
its helpers and reply where supported. Use **Sessions → Connections** for
OpenCode or Google Antigravity setup. On Linux you can also connect future
approval requests. See [Agents in other terminals](coding-agents.md#agents-in-other-terminals).

### Project terminal

Choose **Code → Terminal** beside **Git**, type `/code-terminal` or use **Type
commands in your project yourself** in Skills. This opens a local shell on
your computer. You can use it without starting a coding session.

- **In a session** the terminal opens at the bottom, under the conversation and the
  files, in that session's folder (its own worktree, when it has one). The conversation
  and the message box stay in view. Drag the terminal's top edge for more or fewer lines.
  A long message scrolls inside its box, so the button that sends it is always there.
  **Terminal** or the cross hides it and the shell keeps running; it is there again when
  you come back to the session. **Give the terminal the whole page** opens the same shell
  over the whole page, and **Back to the session** returns. In a window too short for
  both, the page scrolls.
- **From Sessions or Git** the terminal has the whole page and starts in the selected
  project. If you have **All projects** selected, choose a project first. A missing folder
  needs your attention.
- Check the shell, computer system and **Started in** line. This is where
  the terminal began. If you change folders with `cd`, use `pwd` on a Mac or
  Linux to check where you are now. Use the folder selector to open the
  project folder or a session's copy. Each keeps its own terminals.
- The **+** opens another terminal in the same starting folder. Use the
  numbered tabs to switch. Each project or session can have four terminals
  and Sovra keeps up to sixteen open across the app. Switching pages leaves
  them running. On the whole page, **End terminal** asks before stopping a running shell and
  its foreground command. Text you were still typing is discarded. If
  the shell exits on its own, read the output and exit status, **Close** the tab
  or **Start again**. Quitting Sovra ends its terminals.

These commands run with your computer account's permissions. Check the
folder before running a command. Paste with ⌘V or Ctrl+Shift+V. In the full
tab, if a paste could run several lines immediately, check the warning before
continuing. Programs that support bracketed paste receive one paste. Sovra takes
control characters other than line breaks and tabs out of what you paste, so
hidden ones cannot press keys. Function keys and arrow keys work in editors and
pagers.

While the terminal has the keyboard, Esc, Tab, Shift+Tab and Shift+Enter go to
the program running in it, as do the arrow keys, Home and End with Shift. A
coding program run here, such as `claude` or `codex`, can be stopped with Esc
and switched between its modes with Shift+Tab. Sovra's own uses of those keys
(closing a panel, changing how much the helper asks, moving to the next
button) apply when the keyboard is anywhere else. Hide a docked terminal with
**Terminal** or its cross.

Drag to select text and use **Copy**, Ctrl+Shift+C or ⌘C. Ctrl+C still
interrupts a command. New output clears the selection. Use Shift+Page Up to
look back. The terminal resizes with the window and text size. At a simple
prompt, long lines of completed output on screen wrap to fit. The shell
redraws your current command. Full-screen programs handle their own layout.

To keep a shell beside several sessions at once, use **Terminal** in
[Live panes](coding-agents.md#the-sessions-page).

Programs show in their own colours. The sixteen named colours (red, green and so on)
come from Sovra's theme so they stay readable in light and dark; a program that asks
for an exact colour gets it. The terminal keeps the last 2,000 lines. Use the
mouse wheel or Shift+Page Up and Shift+Page Down to look back. Choose **Back to
newest** or type to return to the end.

The design follows [terminal profiles](https://code.visualstudio.com/docs/terminal/profiles)
and [working directory guidance](https://code.visualstudio.com/docs/terminal/basics#_working-directory).
It leaves [the line being edited](https://xtermjs.org/docs/api/terminal/interfaces/iterminaloptions/#reflowcursorline)
to the shell.
Reliable live folder detection would require [shell integration](https://code.visualstudio.com/docs/terminal/shell-integration#_current-working-directory-detection).

### See your project running

Press **Run** in an app or website project and its page opens beside the
conversation, so you see each change as the helper makes it. Type
`/see-it-running`, or use **See your app or website while it runs** in Skills, to
open the same pane without starting anything.

| Your project has | What Run does |
| --- | --- |
| A `package.json` with a `dev`, `start` or `serve` script | Runs that script in a terminal of this session, with npm, pnpm, Yarn or Bun, whichever the project's lock file names. When its parts are missing it installs them first, and leaves that out once they are there |
| An `index.html` and no such script | Shows that page. Sovra opens the project's files itself, only on this computer |
| Something else, such as Rust, Python, Go or a Makefile | Asks the helper to start it |
| A board | Asks the helper, as before. **Deploy** puts it on the board |

**Pressing Run is your go-ahead for the command.** The helper's approval cards are not
asked, because no helper is involved. Point at **Run** to read the exact command first;
the pane and the terminal show it too. If the project has changed since, nothing starts
until you have seen the new command. It runs with your own access to this computer, like
a command you type yourself, so run only projects you trust.

The page also comes up when a helper starts the project, whichever helper you use, or when
you start it in a session's terminal. Sovra finds the address in what the terminal or the
helper says, checks that the server answers, and shows only pages on this computer.

It comes up by itself only where it fits beside the conversation and nothing you opened,
such as a file, **More** or **Files**, would have to make room. The keyboard stays where you
are typing. Otherwise **See it running** appears under the conversation and at the top
right, and one press opens it. That is also so:

- after you closed or hid the page, until you press **See it running** or **Run**;
- for work a paired phone asked for;
- when a helper or a terminal names more than a server's first page, such as
  `localhost:9000/admin?all=1`. Opening an address can do something, so the button names
  all of it and you decide.

In the pane:

- **Reload** loads the page again and says when it is done. **Open in browser** opens the
  same page in your own browser.
- **Phone** and **Tablet** show the page as wide as it is on one. Press again for the full
  width.
- Drag the edge between the conversation and the page to give either more room. They have
  about half each to start with, and Sovra remembers the size you choose. The terminal
  stays at the bottom, under both.
- **Full size** gives the page all the room, and **Show the chat** (or Esc) brings the
  conversation back. In a narrow window the page takes the conversation's place from the
  start.
- **Stop** ends what Sovra started. A page a helper started has no Stop here; ask the
  helper. **Close** only closes the pane; the project keeps running.

If the project does not start, the pane says why in plain words and shows the last lines it
printed. **Ask the helper to fix it** puts those lines in the message box; read them and
press **Send**. **Show the terminal** opens everything it printed.

Each session has a project and a page of its own. Stopping, archiving the session, removing
its copy and quitting Sovra all end what Sovra started there, with every program it
started in turn.

A link to a website elsewhere does not open by itself. Sovra asks under the bar at the top,
and **Open in my browser** opens it. The page cannot use your camera, microphone or
clipboard, download files, or reach Sovra, and it forgets sign-ins when it closes. On a
Mac or Linux, a video or map from another site inside your page stays empty here. For
those, and to move through the page with the keyboard on Linux, use **Open in browser**.
A page with a certificate your computer does not know opens only in your own browser.

### Review changes

**Review** in the bar lists every file that differs from the last commit, each with its
changes. Type a branch or commit name and press **Compare** to compare with that
instead. **Mark reviewed** folds a file away.
