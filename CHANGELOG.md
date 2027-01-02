# Changelog

All notable changes to SovraHarness are documented here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and versions follow
[Semantic Versioning](https://semver.org/). Sovra is distributed from source
for now. Each tested push to `main` records its version in Cargo, this README
and the changelog with `cargo xtask release` (see the [source version guide](docs/releasing.md)).

Add entries as part of the change that introduces them, preferably as a new file
in [changelog.d](changelog.d/README.md) (so changes never conflict here), or
under **Unreleased**. `cargo xtask release` moves both under the new version heading
in the same commit that bumps the package and README source versions.

## [Unreleased]

## [0.89.1] — 2027-01-02

- **The log now records each request from a paired phone.** It notes the kind, the time taken and any error code, never the contents, to help find connection problems.

## [0.89.0] — 2027-01-02

- **Easier navigation in long conversations.** Long chats now show an
  scrollbar you can drag along the edge and a floating navigation bar with
  **Jump to top**, **Previous message**, a message position counter (when the
  window is tall enough), and **Next message**. **Jump to latest** appears
  beside the pill when you scroll up so the pill buttons never shift under the
  pointer. In narrow chats the button shows a down arrow. Clicking the controls
  leaves the message underneath alone. In very short panes they hide so you
  can still press buttons in the conversation. Earlier messages now load ahead of time as you scroll near the top,
  **Jump to top** loads the whole conversation right away, and keyboard
  shortcuts (**Alt+Up**, **Alt+Down**, **Alt+Home** / **Alt+Page Up**,
  **Alt+End** / **Alt+Page Down**, and **Shift+Page Up** / **Shift+Page Down**)
  work even while typing in the message box (with **Page Up**, **Page Down**,
  **Home**, and **End** also active outside the message box).

## [0.88.0] — 2027-01-02

- **An answer in a shared project is no longer lost.** When the AI added a task in a project
  that is shared live, the answer could end with "This chat's project changed. Open the
  project and ask again." That came from Sovra writing down that the task was shared, or from
  somebody else's change arriving at that moment. Sovra now reads the project again and goes on.

- **A chat uses one group at most.** An ordinary chat is now **Just me**: nothing your
  groups share reaches the AI, and no question is sent to a group. Before, every chat
  could use the notes of every group this computer is in. Choose a group for a chat
  above the message box, or with `/chat-group`. The choice is kept with the chat, and
  a chat in a project shared with a group uses that group by itself. Coding
  sessions, scheduled tasks, linked messaging chats and messages from a phone use
  their project's one group or none. Existing chats start as **Just me**.
  See [Use a group in a chat](docs/groups.md#use-a-group-in-a-chat).
- **A project belongs to one group.** Once a chat in a project uses a group's notes, the
  project is for that group and its other chats cannot use another one, because all of
  them read what the AI writes there. The choice above the message box says so. In a
  project that is shared live, a chat reads only the notes that everyone it is shared
  with can see.
- **What the AI makes from a group's notes stays with that group.** Documents, screens,
  scheduled tasks and workflows that it writes in a chat for Family are left out of what
  the AI reads in any other chat, which then tells you that something was left out and
  what you can do. You still see and open all of them yourself.
- **Run in chat keeps a task with its group.** A task the AI wrote in a chat for Family
  runs in a new chat for Family, never in the chat for Work that happens to be open. Other
  tasks run in a new chat when the open one is for a group. The Schedules page says so
  before you press.
- **A button belongs to the answer it stands in.** When you press a button, a choice or a
  place that the AI wrote from a group's notes, or send a form it asked you to fill in,
  the message stays with that group like the answer. It is not remembered as something
  you said.
- **A question goes to a group only when everyone there may read it.** A task or a button
  with what one person told you alone is sent to no other computer of the group, neither to
  ask for notes nor to borrow an AI. The same goes for what the AI looks up by itself when it
  can have read such a note. When your message was not sent, Sovra says so above the message
  box. What you type is sent as before.
- **Run in chat leaves your unsent words alone.** A task that needs a chat of its own always
  gets a new one. What you typed in an empty chat stays there, and **New chat** brings it back.
- **A task that runs by itself is no longer remembered as something you said.** What you
  type in the chat of its run still is.
- **A project shared with several people one by one** does not give the AI what only one
  of them wrote, because the AI's answers there reach the others. When you stop sharing a
  project, its chats keep using their own earlier answers.
- **What a group shared stays in the chat when you go on in Code.** "Start a project on it",
  **Open in Code** and **Continue in Code** pass on what you typed, and no answer or button
  that used a group's notes, because the folder you choose can be for other people. Code says
  when something was left out.
- **Only what you type can run something in Code.** `!command`, `/command` and `@skill` in
  words that a button, a task or the AI wrote are passed on as plain words.
- **A coding session uses one group's notes at most**, also after a restart. When its
  project is for another group later, the helper tells you that a new session can use
  that group's notes.
- **Sovra says when a group has something.** When a **Just me** chat asks about
  something a group already shared with this computer, Sovra offers it above the
  message box. It asks nobody to find out. **Use it** sets the chat to that group, and
  **Ask again** sends the question with its notes.
- **Ask this group from my chats.** The switch **Use group memories in my chats** has a
  new name that says what it does: it only lets chats that use that group send their
  question to its computers.
- **Answers written with a group's notes stay with that group.** They are not looked up
  from other chats, and are left out when their chat is set to another group or to
  **Just me**.
- **A borrowed AI belongs to the chat's group.** A chat that uses a group is only handed
  to that group's computers, also when you write to it from your phone. When several
  groups can lend an AI, Sovra asks which one. Scheduled tasks and messages from other
  people are no longer handed to a group's computers.
- **What a group may ask about is ticked on the computer only.** A phone that controls
  the window is told so when it presses a tick.

- **Your group can only ask about details you tick.** With **Answer questions
  from my group** on, Sovra used to answer from everything it remembers. It now
  answers only with saved details you tick for that group. Open **Groups → AI &
  Settings → Choose details** to search them, tick them and see the words the
  other person would read. If you had answering on, nothing is answered until you
  tick something, and Groups tells you so once.
- **Each group has its own ticks, and a correction is not ticked for you.** A
  detail ticked for Family is never answered to Work. When you correct a ticked
  detail, tick its new words to allow them.
- **A new group starts with everything off.** Starting or joining a group after
  leaving another no longer keeps the earlier group's choices for answering,
  asking, lending or borrowing an AI, and training help.

- **Saving a file from a group never replaces a file you already have.** When
  your Downloads folder already holds a `Quote.pdf`, the one from the group is
  saved as `Quote (2).pdf` and both stay as they are, also when two files of the
  same name are saved at the same time. The file's card now says where it was
  saved and what it is called.

- **A button on a group's page is for that group.** Invitations, roles, circles, **Correct**,
  **Stop sharing**, **Erase**, the AI and training switches and **Leave** now name the group
  of the page you pressed them on. Before, a press just after choosing another group could
  count for that one. With more than one group, Sovra does nothing that names no group.
- **A new version never reaches more people than the one before.** If the version it belongs
  to has just gone from the group, nothing is sent and Sovra says so, instead of sending it to
  the whole group. A note for one person is refused, too, when that person is not in the group.

- **A live project goes only to the group you shared it with.** If two of your groups
  held the same project, a change could go to the wrong one. Sovra now writes down the
  exact group and people, and sends changes there and nowhere else. Live copies you
  joined earlier are matched to their own group. Projects you shared live yourself need
  to be shared once more to go on sending changes.
- **A project is for one group at most.** A project you added from Family could be
  shared live with Work, and Family's words went along with your next change. Sovra now
  refuses a second group before anything is sent, says so as soon as you choose it, and
  offers a one-time copy that you read first. This also holds after you stop sharing.
- **What one person wrote is not passed on to another.** If you share a project with
  Anna and, separately, with Bob, what Anna writes stays between the two of you until
  you change that text yourself. What a helper writes in the project counts as yours and
  goes on to Bob. While both have the project, a helper is not given what Anna wrote. Name,
  instructions, titles and details are sent one by one, so renaming a project or moving a
  task sends nothing else along.
- **See what a live copy sends before it goes.** The share sheet lists the name,
  instructions and tasks that will be sent. Meetings with their notes and archived tasks
  are sent only if you tick them, and later changes keep to that choice.
- **A change that could not be shared says so.** The project page shows "Saved here, not
  shared yet" with **Try again**, and **Stop sharing** ends it.
- **"Just one person" is never everyone.** When another group was on screen, sharing with
  one person could go to the whole group. If Sovra can't tell who you are in the chosen
  group, it now sends nothing. A new version of something saved that you share with one
  person also goes to that person only, and not to everyone who had the version before.
- **Sovra no longer guesses which group you mean.** With two groups, the share sheet
  opened with the one you looked at last already chosen, so one press could send the
  family's trip to Work. It now asks you to choose first, for projects, replies, saved
  details, files, helpers, skills and schedules. A group is chosen for you only when
  there is just one, or when the project or the chat already belongs to it. On helpers
  and skills, **Share with my group** is there only when you are in one group; with more,
  press **Share…**. An invitation that a phone asks for without naming a group is
  refused when this computer is in more than one.

- **Passwords are kept out of a project's saved history.** Before Sovra saves a
  starting point of a folder it now also looks inside the files. One that holds
  something that looks like a password or key is named in the question and left out,
  like `.env` files are, unless you tick it. **Save these changes** and **Bring into
  project** make the same check, also of the steps a session saved on the way, and
  ask you before such a file goes in. The guide says
  [what the check does not see](docs/coding-agents.md#what-the-password-check-does-not-see).
- **Only you at the computer can let such a file in.** A phone that controls the window
  could press **Bring in anyway**, include the file in a starting point or save one. It
  is now told to finish on the computer, where the question stays open.

- **The AI is not told what one person wrote when it changes a task.** In a project shared
  with Anna and, separately, with Bob, the AI is not given what only Anna wrote. The lists
  kept to that, but moving a task, setting a reminder or putting it on another board answered
  with all of the task and the project's real name. Every answer about a change now leaves
  out the same words as the lists.

- **Turning web search off also stops scheduled searches.** A task in Schedules
  that looks something up now waits while **Web search** is off: it searches for
  nothing and sends nothing. It says "Waiting: web search is off", with a button
  to turn it on. Waiting is not counted as a failure, and a task does not run many
  times to catch up when you turn web search on again. The switch's own text in
  Settings now names everything it covers.
- **With web search off, Chrome is no second way to search.** A task that runs by
  itself no longer gets the Chrome helper, and a command that reads a web page asks
  each time, also one you always allowed. A task that is a search or a page to open
  says that web search is off and where to turn it on. In a chat, Sovra opens Chrome
  only when you ask for the browser, give a web address to open, or send
  `/browse-the-web`. With web search on nothing changes.

- **A skill you keep for yourself is only used when you pick it.** With **Use it on
  its own when a request fits** off, the AI can no longer look the skill up, open it
  by its name or read its files. You still start it from the `/` menu, by its
  shortcut or with **Try in chat**. This covers the skills you already have with the
  switch off, skills added from someone in your group, and Code, where you name the
  skill with `@`. Turn the switch on for a skill that Sovra may use by itself.
- **The AI cannot start such a skill through a task.** It can no longer put the skill in
  a scheduled task, or run or resume a task that begins with it, unless you typed the
  skill's name in one of your last three messages of that chat. So it can ask "What
  time?" first. It asks you to do the rest on the **Schedules** page. Your own tasks
  keep running.
- **Words the AI wrote start no skill when you press them.** The AI chooses the names of
  places on a map and in the list under it, and the words on buttons and choices. One
  written like a shortcut could start a skill. It is now sent without the `/`, also when
  you press a place on your phone. **Ask about this place** sends "Tell me about" and the
  name.
- **Sovra says why a task has no AI.** On a computer that borrows an AI from a group, a
  scheduled task and a message from somebody else are not handed to that group. Sovra now
  says so, and that you can connect an AI in **Models**.
- **In Code only you can name such a skill.** An `@` in a message from another session,
  in a command file or in Sovra's review of a goal no longer starts it. Only words you
  typed do, also for messages that wait and after a restart.
- **A skill you switch off is off in Code too.** Code still offered it to the helper.
- **Words a screen puts in the message box are not yours until you change them.** A
  screen that the AI made can write in the box for you to send. Its words now start no
  skill and do not count as typed, so they cannot put a skill you keep for yourself in a
  task. The same goes for the example of a skill that Sovra did not make, also from your
  phone. What you were writing stays in the box when a
  screen adds to it. If the screen was made with a group's notes, a message with its words
  stays with that group too.

- **Training never goes to a guessed group.** With more than one group, **Train with my
  group** starts off, and you choose the group by name before training can start. The
  switch and the button name it, and only its computers get pieces of your text and the
  finished model. **Your models** has **Share with a group…** then, with a button for each
  group. With one group nothing changes.
  [Training guide](docs/training.md#when-you-are-in-more-than-one-group)
- **A run stays with its group.** It keeps the group it was started with, also after a
  restart: it waits, paused, and **Resume** goes on with that group and no other. If this
  computer has left the group, nothing is sent and the page says why. An unfinished run
  from an earlier version did not note its group, so it goes on on this computer only.
- **Your other groups hear nothing of it.** Turning **Help the group train** off for a
  group stops the help there, also when it is on for another one. A group is no longer told
  which other models are on your computer, and a model carries the name you have in the
  group it goes to.
- **What you marked OK to train on keeps to its group.** With a group, Sovra leaves out
  saved work and project folders that can hold another group's words, and a model that
  learned from them goes to no other group.

## [0.87.0] — 2027-01-02

- **A modern, colourful Connections gallery on desktop and paired phones.**
  **Connections** now opens as a responsive bento gallery (`page_width`, 1–3 columns)
  with one floating glass toolbar holding search, a live status chip, and **Check
  links** (collapsing into scroll flow on short windows and at 200% text). Every
  connection, category group, Storage service, and **Sovra on your phone** card uses
  contrast-tested colour badges (`make_tone` / `tiles`) and tinted status pills with
  subtle hover lift, ordered **Needs you** → **Your connections** → **Add a
  connection** (with neutral **Coming soon** cards) → **Sovra on your phone**. Every
  detail view shares one flat reading-column layout with a fixed **Back to
  Connections** header, coloured badge, status pill, and preserved home scroll
  position; Storage service choices and folder rows are real keyboard-focusable
  controls.
- **Native Connections on paired phones, even when Sovra's window is closed.** Paired
  phones can view status, search, run **Check links**, reconnect dropped links, check
  online storage places, toggle WhatsApp/Telegram reply switches, toggle
  already-granted Google and Microsoft 365 services, pause or resume a connected
  NotebookLM account, pause or resume approved MCP servers, and switch known MCP tools
  on or off via a secret-free protocol. Signing in, QR pairing, keys, approving local
  commands, installing MySQL, NotebookLM deletes/sharing, and unlinking stay on the
  computer. See [Phone-control protocol](docs/remote-control.md#connections).
- **NotebookLM connection (Personal & Enterprise).** Connect Google's Personal Gemini
  Notebook API (`notebook.googleapis.com/v1`, Public Preview) or Enterprise NotebookLM
  (`discoveryengine.googleapis.com/v1alpha`, Global / `us` / `eu` `.rep.` hosts) under
  **Connections → Your accounts → NotebookLM**, with isolated credentials separate from
  consumer Google, a plain two-step setup, optional read-only mode, pause/resume toggle,
  guided recovery for Workspace and uninitialized accounts, and **Allow** cards before
  deleting or sharing notebooks, sources, or audio overviews. See
  [NotebookLM](docs/connected-services.md#notebooklm).

## [0.86.0] — 2027-01-02

- **New session** explains when a coding program uses its own permissions and hides the Sovra approval setting in that mode. A first request starting with a dash stays part of the message.

- **A session can be a coding program's own screen.** Claude Code, Codex, Grok,
  OpenCode and Antigravity can run in a session as they do in your own terminal,
  in a terminal Sovra holds, each in its own copy of the project. Sovra says
  whether each one is working, waiting for you or finished, and what it is
  working on. A message sent to such a session is typed into the program, Stop
  sends it Esc, and a program that has ended is carried on from where it left
  off. **New session** offers **Use its own screen** and the program's model;
  see [Use its own screen](docs/code-tab.md#use-its-own-screen).

- **A program in the terminal gets Esc, Tab, Shift+Tab and Shift+Enter.** While
  the terminal has the keyboard these keys go to what is running in it, so a
  coding program such as Claude Code or Codex can be stopped, completed and
  switched between its modes there. Before, Esc hid the terminal, Shift+Tab
  changed how much Sovra's helper asks, and Tab moved to the next button. Shift
  with an arrow key, Home or End now reaches the program too. To hide a docked
  terminal use its **Hide** button; Esc still closes panels everywhere else.

## [0.85.0] — 2027-01-02

- **Highlighted deep research plan review, team customization, and live site telemetry.** Interactive deep research now drafts and highlights the plan immediately using your saved defaults, pauses with an auto-start countdown (10 seconds by default) before searching, and freezes the timer the moment you pause or customize. Choose report length, team size (`Auto`, `1`, `2`, `3`, `4`, or `6`), built-in research angles or active **Team** helpers, an optional focus note, and **Remember as my defaults** (also editable under Settings → Deep research defaults). Live runs now show a 4-step phase stepper, progress bar, sites found, pages read, domains, searches, facts noted, sites currently being viewed, an optional Plan/Board toggle, and a compact live bar above the message box.

- **Deep research** uses the helpers you pick when you press **Start now**, even without updating the plan. Saving your choices keeps **Always pause** if you chose it.

## [0.84.0] — 2027-01-01

- **Security:** The part of the database that cleans web page text is updated (`ammonia` 4.2.9). The version before could stop on purpose-made styles in a page ([RUSTSEC-2026-0756](https://rustsec.org/advisories/RUSTSEC-2026-0756)).

- **About you is easier to keep right.** Tell Sovra something in a box that is always there, and correct or remove a detail where you read it. Words you have not saved yet stay while you look elsewhere, removing asks once, and the way back leads to the same place in the list.
- **Fix:** correcting or removing a detail no longer closes a note you were writing and calls it saved. A search without a match no longer says that nothing is saved, and the list follows changes made from a phone.
- **Check for repeats says first what it will do**, and **No, keep both** leaves two details as they are.
- **Fix: "Shared with…" is only said once the group has it.** When the group refuses, the page says why and keeps your words.
- **Removing says what really happens.** Sovra stops using the detail, its earlier wordings and what they were learned from. The words stay on this computer, and **Include corrected and removed details** shows them.
- **Fix:** **Read as a list** puts the list in the place of the picture of your details. It stood under the picture, out of sight in a small window.

- **Folders has one line for each folder, and everything about it inside.** Its files, how reading goes and its settings open beside the list, or in its place in a narrow window. What was left out has one name everywhere: **What could not be read**.
- **Open and remove the answers you saved**, and read **Earlier versions** of a file where you read the file.
- **Fix:** the search helpers open right under the button that asks for them, and what goes wrong is also said in a narrow window with a folder open.
- **Fix:** a folder that Sovra no longer keeps up to date says so on its line and its page, with one press to change that.
- **Fix: why a file could not be read is said in plain words**, with what you can do about it, also for files that an earlier version read.
- **Fix:** the counts above your folders add up again. A folder that could not be read in full was counted twice.
- **Fix:** after you stopped using a small or empty folder, **What is in your files** said that nothing was sorted yet.
- **Fix:** pressing **Add folders** twice opened two windows for choosing one, and the first did nothing.

- **The Map shows how things connect as short sentences**, with the whole picture one press away. Its tools float over the picture, every collection can be switched on or off in plain words, and arrow keys, plus and minus move it.
- **The whole map stays as you left it when something changes elsewhere**, and offers **Show what is new**. **Stop** holds, and a step that failed can be tried again.
- **Suggestions from your files are one sentence with its wording**, answered with **Yes, save it** or **No** under **Waiting for you**.
- **Fix: a suggestion whose file has changed says so and leaves only No.** Before, it asked you to press Yes again, which could never work. With several links, each names the file it was read from.
- **Fix:** typing quickly in Links no longer ends in an error about file requests, and words looked for while the whole map is being drawn are found right after it.
- **Fix:** a WhatsApp group whose name your phone has not told yet is called **Group without a name**, and no longer by a row of digits.

- **A paired phone can see and change Knowledge, also while Sovra's window on the computer is closed.** It reads your saved details, folders, people and how things connect, and searches them in the same order as the computer. It can save, correct and remove a detail, switch remembering on or off, answer what waits for a yes, and have a folder read again or stop that. Needs a phone app that knows these messages; see [Knowledge in the phone guide](docs/remote-control.md#knowledge).
- **Some things stay on the computer.** A phone cannot add or remove a folder, choose a search helper or an AI service, mark anything for training, join people, or message somebody from Knowledge. [What a paired phone can read and change](SECURITY.md) is written down in full.

- **Knowledge is one calm page.** One search box on top, then a few lines each of About you, Folders, People and the Map, with **See all** for the rest. Each opens on a page of its own with one way back. What waits for your yes or no stands at the top, and **•••** has the whole map, what has happened and how remembering works.
- **Search of Knowledge answers while you type and puts the best match first**, whichever part it comes from. It finds the people you can message too. What was found stays until you empty the box, also when something changes elsewhere or you come back from a result.
- **Notes under what was found are written for you.** They say which folder could not be read in full, and no longer give a file path and instructions for a helper.

- **People opens somebody with the message box ready.** What you wrote to one person stays with them, marked **Not sent yet**. Joining two cards asks first and can be undone, and **Different people** is remembered.
- **Fix:** words written for one person were shown with the next one you opened. Somebody who cannot be messaged now has the reason in place of a box that led nowhere.
- **What has happened speaks plainly.** It says how often in words instead of ratios, tells you what helps when nothing was found, and another question no longer takes an offered helper away.
- **How remembering works is a short read**, with the made-up example clearly marked.
- **Fix: asking WhatsApp for your people always ends with an answer.** When the connection drops meanwhile, the page says so and offers **Try again**.

## [0.83.4] — 2027-01-01

- **A large file that keeps changing no longer keeps the processor busy.** Sovra read a big
  log in a connected folder again from its first line each time a program added to it, as
  often as every 30 seconds, and worked out its meaning again. Now such a file rests after a
  reading: one minute for each MiB it holds, at most two hours. **Refresh** still reads it at
  once.
- **A file that changes while Sovra reads it stays in search.** Its saved text was thrown
  away and had to be made again. Now the last reading stays until a new one succeeds, and
  the scan report says that the file was changing.
- **A log that never stops growing can be searched.** A large text file was refused when a
  program added a line while Sovra read it, so a busy log was read by luck or never. It is
  now read up to where it ended when the reading began, and the rest at the next look.
- **A log that ends in half a letter keeps its words.** Programs that write in blocks leave one
  at the end, and Sovra took the whole log for text in an old encoding: “Größe” became
  “GrÃ¶ÃŸe”. Now it leaves out the half letter until the rest is written.

- **Sovra uses less of your processor while it looks for your other coding agents.** It
  looks every 5 seconds for Claude, Codex, Grok and the others at work in your projects.
  With many projects or a long history that used to keep the processor busy all day. Now
  Sovra reads only what changed since it last looked, and starts Git only where a worktree
  or a branch changed. New and changed sessions show up as soon as before.

- **Sovra gives memory back on Linux.** After hours of use it held on to memory it no longer
  needed. It now returns freed memory to the computer after a second, and that includes the
  memory of the search index and other libraries. In a long test it held 194 instead of 431 MB,
  for 6% more processor time. macOS and Windows are unchanged. See [Performance](docs/performance.md#memory-on-linux).

- **Less work on your computer while your phone is connected.** The phone asks for the list of
  chats and the open chat every few seconds, and each time Sovra read all of them from the
  first message on. Now it reads a chat again only after something was written in it. What the
  phone shows is the same.

- **Searching your folders by meaning is faster.** Sovra looked up the file of every passage
  before it knew which ones fit. Now it does that only for the best ones: 61 instead of 241
  milliseconds in a folder with 36,000 passages, with the same results. Searching a small part
  of it takes 1 instead of 119 milliseconds. Every answer that uses your files gains from it.

- **The first look through a folder is easier on the processor when you start Sovra with
  `cargo xtask dev`.** The helper that finds things by meaning was built without
  optimisations there. Reading 2,000 files for the first time took 159 seconds of processor
  time and now takes 69.

- **Saved Claude Code and Gemini sessions from every worktree show up.** Code → Sessions left out
  those that ran in a worktree in a folder of its own beside the project. They are now listed
  with the project, as the sessions of the other helpers are.

## [0.83.3] — 2027-01-01

- **A project you join from a group stays.** **Join Live Project** showed the
  project, but it could not be saved: it was gone after closing Sovra, and
  changes to your other projects waited unsaved until then. Joining now saves
  the project at once and holds nothing else up.
- **The guided tour uses the same words as Projects.** Its Projects step says
  boards and tasks, no longer "task board" and "board cards".

## [0.83.2] — 2027-01-01

- **Chats with many pictures are saved and opened faster.** The small previews are now saved in
  a form that takes well under half the room. Chats you already have are read as before. If you
  go back to an older Sovra, new chats still open there, without the previews.

- **A fix for messages between programs on Linux.** The package Sovra uses for them (`zbus`) is
  now 5.19.3, which closes RUSTSEC-2026-0752: a program that offers services over D-Bus could
  stop answering until it was restarted.

- **Long chats stay quick while Sovra answers.** In a chat with thousands of messages, each
  new word of a reply, opening the chat and sending the first message took longer the more had
  been said. A reply now appears as easily in a chat of 2,000 messages as in a new one
  ([measurements](docs/performance.md#long-chats)).

- **Long pages stay quick.** **Skills**, the list of projects, a project's board and
  **Schedules** answer several times faster when there is a lot on them, also while Sovra
  writes an answer beside them. They look and work as before.

## [0.83.1] — 2026-12-31

- **Refreshed documentation and README screenshots.** Updated `README.md`, `docs/README.md`, `AGENTS.md`, and user and technical guides to match SovraHarness 0.83.0, replaced all five README screenshots with fresh captures of the current interface, and removed stale implementation plans, historical OpenCode audit files and benchmarks, the one-off Supabase verification log, and unused download badge SVGs.

## [0.83.0] — 2026-12-31

- **A project is one calm page.** Boards, chats, files and notes, meetings and artifacts
  stand in one list beside the chat, a few of each and one line each, with **See all** for
  the rest. One
  **Add** button, **Share** and a **•••** menu take the place of two rows of buttons, and
  the boxes around everything are gone. See [Projects](docs/projects.md).
- **Plainer names inside a project.** Context is now **Files and notes** and Agents is
  **Helpers**. Typed commands still work.
- **Boards hold tasks, and that is all there is to it.** The project's page lists every
  board by name with what is left on it, and **New board** below them. An open board looks
  the same with one board as with twenty. A new task says which board it goes on. A task
  has a tick and one **•••** menu instead of a row of buttons.
- **Run your boards from the chat.** `Open board Design`, `Rename the Design board to
  Layout` and `Delete board Design` work, and so does `Create a board called Design`. Deleting a
  board that still has tasks asks first. In your own words, the AI can now also create a
  board, move a task to another board and set a reminder. Answers say "task" everywhere
  and name the board.
- **Project help you can read.** **Help** in a project begins with things to say in your
  own words, then lists what to type, one line for each kind of task. Above the message
  box stands "Uses 2 files and notes" instead of "2 switched on".
- **A reminder on the right day.** `Add todo to call Malik on Friday at 10am` is for Friday.
  It was set for the next 10 o'clock, whatever the day. A day Sovra can't tell, such as
  "next week" or "yesterday", is refused with an example.
- **"Delete task 3" puts the task away** and says how to bring it back. Sovra did not know
  it, and the AI sent people in circles. A command without its end, such as `Create board:`,
  says what is still missing.
- **See all** under Artifacts shows all of them again after `Show recordings`, and going
  back from **Share** leads to the board you shared from. The AI is told what is left and
  what is done, so it no longer counts finished tasks as open.
- **Tasks from what stands in a file.** "Add a task to order the tea before the date in the
  file" gives the AI the file and the board. It only got the file, and said that it could
  not add tasks.
- **The AI no longer says it changed a board when it did not.** "Remind me about the band"
  gave it no way to set the reminder, and it could answer that it had. Naming a task, or
  saying yes to what it offered, is now enough, and it is told when it can't change
  anything.
- **Unfinished work and messages are easier to find again.** A task or meeting you did not
  save has its own line on the project's page, and so have instructions, kept for each
  project on its own. The list of meetings opens while one of them is not saved. Messages
  show even while the list is put away, a search no longer follows you into another
  project, and going back returns to where you were, one step at a time.
- **Words stay where they belong.** After `/note` and choosing a project, what you type is
  the note, and no longer sticks to the command and goes to the AI. A chat keeps its name
  when the box for a new one is empty, and Escape there ends only the renaming.
- **A phone can press what is in a menu.** **Add**, **•••** and a card's menu count as on
  screen for remote control and Development mode.
- **A chat you put in a project opens there.** **Cancel** and **Escape** lead back to the
  chat instead of to the project you used last.
- **One unreadable file no longer marks the others.** A file or note says **Scanned ·
  partial** when something in it could not be read, or when Sovra cannot tell which one it
  was. Before, removing any file or note marked all the others for good.
- **Things open where you look.** Beside a chat, a helper's details open under the helper
  you pressed. A meeting you opened from a project's artifacts leads back to them, and
  Escape from a menu gives the keyboard back to its button.
- A project says in one line what is in it, such as "2 chats · 1 task", in the list and on
  the knowledge map, and leaves out what there is none of.
- **What you write outlives its board.** If a board is deleted while you write a task on
  it, for example from a phone, your words stay and can be saved on another board. A
  board name that is taken stays in its box, so you can change it.
- **More than one new board.** A project took one new board from its page and refused
  every other one, whatever its name. It takes up to 20 now, and the menu says so when it
  is full.
- **`Add todo to Design: Review layout` says what it did.** The task was added, but the
  answer said that the project had changed and to ask again, which added it twice.
- **A task's number is never given to another task.** After a board was deleted, a new task
  could get the number of a deleted one, so an old "Move task 3 to Done" or a meeting could
  mean the wrong task. A meeting's line can become a task again after its board is gone.
- **What you removed is no longer a problem to look at.** Files and notes you took out of a
  project no longer count as unread in **Show files** and on the Knowledge page. On the
  knowledge map a project's own folder is called "Files in Kitchen refit" instead of a
  long ID.
- A message about a name that could not be used goes away when you try another one,
  cancel or go on to something else. After one menu and then another, Enter opens the one you closed last.
- Tasks are called tasks everywhere in a project, no longer cards in one place and to-dos
  in the next. Typed commands with "card" and "todo" still work. A time at the end of
  `Add a task to Design: Call Malik tomorrow at 9am` sets the reminder; it was taken for
  part of the name.

## [0.82.0] — 2026-12-31

- **Artifacts is a gallery you can recognise things in.** The first page peeks
  out of a soft frame: lines of a letter, rows of a table, ticks on a list, the steps of a
  workflow. Web pages, pictures and diagrams show a sign, and open in your browser. Its name and when it was edited stand below. Press anywhere
  on it to open it.
- **Make something new, right from Artifacts.** One press for a document, checklist, table,
  web page, picture, diagram or program opens Chat with the start of a sentence for you
  to finish. A message you had not sent is never written over.
- **Search and buttons float over your work.** They stay in reach on one see-through glass bar while
  the page scrolls under it. Where that would hide too much, in a low window or with
  large text, the bar scrolls away with the page. The order, favorites, folders and types
  open in a panel behind **Sort and filter**; **Done**, Escape or a press outside closes it.
- **An open item is easier to read.** The writing has the page to itself, with one short
  row of buttons over it. Its folder, projects, sharing and favorites sit beside
  it, or below it in a small window. **Delete** is behind **…**, and still asks twice.

## [0.81.1] — 2026-12-31

- **Saving stays fast with local encryption on, however much Sovra remembers.** Every save, and
  every step of a workflow, wrote the whole encrypted memory file again. Now only what changed is
  added, still encrypted, to a second file beside it. With 2,000 remembered details a save took half
  a second and with 10,000 nearly three seconds. Now it takes a few thousandths of a second with any
  number. The whole file is written again only now and then, and when Sovra locks or closes.
- **Unlocking an encrypted Sovra takes about two thirds of the time**, and with much saved it needs
  far less memory: with 10,000 remembered details 6 seconds and not 10.
- **Back up the whole `memory/` folder when local encryption is on.** `memory.sve1` and the
  `memory.changes-….sve1` beside it belong together. A Sovra from before this version cannot open
  them. This version opens the file you have and needs nothing from you.

- **Shared group notes take less memory.** Sovra kept a second copy of your group and
  its shared notes that nothing used. It is gone.
- **The Laya sorter gives its memory back.** Laya takes about 1.3 GB. Sovra now loads it
  only while Laya sorts your messages, and lets it go when you switch sorting off or
  choose the quick rules.
- **Long chats are saved with less work.** While a reply goes through many steps, Sovra
  saves the chat at most every 5 seconds instead of at every step. Your message, the end
  of a reply and **Stop** are still saved at once, and nothing that waits is lost when you
  close or lock Sovra.
- **A busy terminal or coding agent no longer slows the rest of Sovra.** What it writes
  while you are looking at something else redraws nothing, and a phone or testing tool that asks about the window
  no longer makes Sovra draw it once more than the answer needs.
- **A phone never sees a private view that has just opened.** Your own terminal, a private
  session or an approval in Code is now kept from a paired phone from the moment it opens
  on the computer. Before, one answer could still show it.

- **Locking or signing out during a reply no longer loses your message.** The reply went on with
  no chat to go on in, and what came after was saved over the chat, without your question. Now the
  reply ends as with **Stop**, and your message and what was written so far are saved first.
- **Your chats are there after you sign out and in again.** The list stayed empty until Sovra was
  started again. Nothing was lost.

## [0.81.0] — 2026-12-31

- **Find a setting by name.** Type “phone”, “password” or a language name in
  Settings to see matching controls. Clear the search to browse the whole page
  again without losing your draft instructions.

## [0.80.0] — 2026-12-31

- **A calmer look.** Outlines are gone: panels, cards and buttons stand out by their tone.
  Corners are rounder, buttons are pills, and both themes have a slight violet tint. Red,
  green and amber words are easier to read in the light theme.
- **Glass for what floats.** The message box, menus and pop-ups have a light edge and a
  soft shadow and let a trace of what is behind them through. A long conversation fades out
  at its edges.
- **Menus are easier to scan.** The AI models, the skills under `/` and the options beside
  the message box start at the left, each name under the other. They were centred.
- **The arrow keys work in a list that a button opened.** After **Mention a project**, chosen
  with the keyboard, they did nothing until you typed a letter. The first press moves already.
- **The status line names the AI again.** It showed two dots.
- **You can see which choice is selected.** The chosen button is now clearly violet, also
  in the light theme. When you share something with a group, a tick marks who gets it.
- **Code shows what needs you.** The coloured edge of a session that waits for you, of an
  interrupted one and of the terminal you are typing in was painted over. It is back.
- **The Sovra bird has smooth edges.** It was drawn very large and shrunk in one step, which
  left them jagged, most of all on the small one in the sidebar.

- **The AI model button shows only the model's name.** It also showed the words meant for
  screen readers, "Change the chat model". Those are still read out.

- **An empty chat starts with an idea.** The Sovra bird says one thing it can do for
  you, such as putting a few quotes side by side. **Try it** fills the message box for
  you to finish, and **Something else** gives you another idea. Each new chat starts with
  a different one. If a session or a workflow is waiting for your answer, the bird says
  that first. Languages other than English and Arabic keep their greeting and starters.
  In those two, **Understand something** is one of the ideas now, and three starters stay.
  Without a name, Sovra says "Good afternoon" where it asked "What's on your mind, there?"
- **Training has its own picture in the sidebar.** It shared the book with Skills.

## [0.79.0] — 2026-12-31

- **Tighter private storage permissions on Unix.** Sovra now enforces owner-only `0700` permissions on the `memory/` and `groups/` directories (including JSON fallback group records) before opening local stores.
- **Safer federated group recall and persisted ask history.** Federated answers now block memories containing detected secrets or credentials by default, support optional topic scoping (`allowed_topics`), and persist the 30 most recent questions asked to your computer across restarts. Cross-group recall also labels department and direct spaces clearly alongside the group name.
- **Clearer Knowledge navigation and plain-English wording.** Added a one-click **Knowledge map** button in the top Knowledge header bar, removed the redundant **See relationships** button when already inside **Relationships & categories**, updated the in-app **Guide** text to reflect built-in offline meaning search in **About you** and **Files**, made review timestamps and estimate labels easier to read, and clarified **What Sovra checked** citation cards with source counts.
- **Faster folder search, vector indexing, local embedding, and related-memory recall.** Pooled warm SQLite connections, drove keyword searches straight from FTS5, replaced full-corpus vector sorting with bounded top-K ranking, eliminated quadratic rescans when building folder vectors, sped up offline `WordPiece` embedding and core fusion/PPR/secret scanning, and indexed related-entity memory lookups through the `mentions` graph. On 10,000 synthetic files, keyword search fell from ~205 ms to 0.29 ms median, vector indexing fell from 53.6 s to 1.08 s, and related-entity recall at 2,000 facts fell from 48.6 ms to 0.96 ms.

## [0.78.2] — 2026-12-31

- **Open on your phone shows the session on your computer too.** When you open
  a coding session from a paired phone, the Sovra window now brings its
  conversation in front, instead of staying on Git, the sessions list or
  New session. A terminal, a session of another app, a question that needs your
  answer and a request that still waits for its project stay where they are.

## [0.78.1] — 2026-12-31

- **What you set up is there after unlocking.** With local encryption and a passphrase, Sovra opened
  as if your AI models, paired phones, linked chats, notifications and terminal rules were gone.
  They come back when you unlock it, and nothing is saved over them in the meantime. Before, the
  next change to linked chats, notifications or terminal rules replaced what you had.
- **Sovra closes at once while it is locked.** It took ten seconds. Projects also appear sooner
  after unlocking.

- **Local encryption can be turned on again.** In 0.76.0 it failed for everyone with "Could not
  encrypt your local memory database", also while the first account was made, and nothing could be
  saved afterwards until Sovra was opened again. When it cannot be turned on for another reason,
  Sovra now goes on with your data as it was.
- **A failed attempt no longer throws away a key that is still needed.** When turning encryption on
  failed and a file could not be made readable again, its key was deleted and the file was lost.
  Encryption now stays on then, with the passphrase you chose, and the next unlocking finishes it.
  What is saved while encryption is being turned off stays readable too.
- **Workflows run with local encryption on.** In 0.76.0 every run was refused in a Sovra that was
  opened with encryption on. A step is only done once it is written down in the encrypted file.
- **Workflows wait while Sovra is locked.** None starts, goes on or takes an answer. After you
  unlock Sovra each run goes on where it was, and a workflow whose time passed runs once.

- **A sign-in page that shows an error can be got past.** When a connected service has
  forgotten Sovra, its sign-in page only says that something is wrong. Pressing **Sign in**
  again, or **Open it again** on a workflow's plan, now introduces Sovra to the service
  afresh and opens a page that works. Removing the app and adding it again is not needed.

- **In a small window you can go on changing a workflow by writing.** There the workflow
  covers the chat, and **Back to chat** put it away for good: "add another block after
  hello" no longer said which workflow it was about, and Sovra could not change it. Now
  **About "Say hello"** stays over the message box, and **Open** in it leads back.

- A workflow's **Ask the AI** card shows what the AI looks at on a line of its own. After a
  longer question the card said "Looks at" and nothing more.
- In a small window, the line about your last answer goes once the run is over: the cards show
  the answer, and the picture gets the room.

- Taking a step out of a long workflow is quicker. With 100 questions in it, taking one out needed
  27 times as much work before. What Sovra asks you to agree to is the same.

- **Local encryption now covers two more files.** What the file steps of your workflows did, with
  the names of files and folders, and what each connected service offers. Both are encrypted when
  you turn encryption on and readable again when you turn it off.
- **If Sovra stops while encryption is being turned off, unlocking puts it right.** Before, files
  that were readable by then stayed readable although encryption was on. Unlocking now encrypts
  them. Turn encryption off again if you still want that.

- **A workflow that missed its time says when that was because Sovra was locked**, or because
  nobody was signed in. Before, it always said that Sovra was most likely closed or the computer
  asleep.

- **Workflows wait while nobody is signed in.** Signing out now stops them as a lock does. None
  starts, goes on or takes an answer. After you sign in each run goes on where it was, and a
  workflow whose time passed runs once.
- **No workflow is shown while Sovra is locked or nobody is signed in.** Not in the window, not in
  a chat, not on a phone and not in a notification. Whoever asks for one is told why, and what
  to do.
- **Connected apps are there again after a locked start.** A Sovra that started locked took the
  list of connected services for an empty one, also after you unlocked it, and could save that
  empty list. It now reads the list when you unlock.

## [0.78.0] — 2026-12-31

- **Follow deep research and open the sources.** Expand a step in chat on your
  computer or paired phone to see what it found and which pages it read.
  Slow reports can run for hours. If one step stalls, the report keeps the
  completed findings and shows what could not be finished.
- **Get a longer report with citations.** Very detailed research asks for
  full chapters and a comparison. Sovra checks links against the web results,
  asks for more detail when needed and marks partial reports clearly.
  Models that cannot call web tools directly can still request a search.

## [0.77.0] — 2026-12-30

- **Create multiple kanban boards inside a project.** Organize work into separate named, colour-coded boards (up to 20 per project) with completion progress bars, quick-add `+` buttons on each column, card movement across boards, target-board selection in **Meetings**, and chat commands like `Create board: Design`, `Show boards`, `Add todo to Design: Review layout`, and `Move card #1 to board Design`. Paired phones can also read and manage boards via the `project_boards` and `project_board_mutate` remote-control queries, and choose a target board in `save_meeting`.

## [0.76.2] — 2026-12-30

- **Older messages load as you move up.** Opening a saved conversation shows a recent page of messages, and scrolling toward the start loads earlier pages until the first message. Messages outside the loaded pages are not all built at once.

## [0.76.1] — 2026-12-30

- **Updated `jsonschema` to `0.67.0`.**

## [0.76.0] — 2026-12-30

- **A step that did not work no longer looks done.** Above a reply, the line said
  **Worked through 2 steps** with a green check, also when one of them had failed.
  It now says **Worked through 1 step · 1 didn’t work**, with a warning sign, and
  that step has its own mark in the list. The green check means that every step
  worked.

- **The window opens a little sooner.** The built-in search helper reads its word list
  when something is first searched, not before the window appears.

- **A reply that was cut off no longer says “Working…” for ever.** When Sovra was
  closed in the middle of a reply, the chat now says so when you open it again,
  and shows which steps were done and which were not finished. The AI does not see
  those steps again, so the chat asks you to say what is left to do. Nothing is
  asked again by itself. **Stop** and a failed reply close their list of steps as well.
- The chat is saved after each step of a reply, not only at its end.

- **Each run of a workflow says its name first.** When a workflow is run again in the same chat, its name stands over the first thing the new run says, so two runs do not read as one.
- **Two workflows of one name have the same number everywhere.** The menu under `/` and Skills call the second one "Say Hello (2)", as the list does.

- **"Make a workflow …" stays in the chat.** A request for a workflow that has the word "page", "site" or "app" in it, such as "make a workflow that looks in my notes for pages about tea", opened Code and asked for a project folder. It builds the workflow now. A workflow file for GitHub is still work for Code.

- **An AI that repeats itself is told what to do instead.** After the same call three times,
  Sovra refused the next one and the reason did not reach the AI. Now it reads that it has
  the answer already, and to use it or try something else.

- **An AI on your own computer now remembers details, and is asked once.** Small AIs
  often put the right details in the wrong shape. Sovra then asked the same question
  three times, kept the computer busy for it after every message, and remembered nothing.
  It now holds the AI to the right shape where Ollama allows that, and reads an answer
  that an AI wrapped as a block of code.
- **Without a connected folder, an AI is no longer handed the tools to search one.** That
  was about a quarter of what it read with each message, and a small AI could answer an
  everyday question with "I couldn't find any indexed passage".
- **Long chats with an AI on your own computer keep all their tools for longer.** Sovra
  treated a model as full when it was a third full. It now goes by the size the model
  itself reports.
- **Saved details no longer include your own question.** When you asked something in the
  same words before, that message and earlier replies that only asked for more
  information were sent along as evidence, and a small AI could repeat an old wrong answer.
- **One detail quoted wrongly no longer loses the others.** Sovra leaves out only the
  detail whose words are not in your message. If none of them are, it still tells you.
- **A message with nothing to remember no longer shows an error.** A small AI could
  answer with details from the messages before it. Sovra asked three times and then
  showed a fault under **About you**.
- **A chosen AI follows what its service says about it.** New abilities or a larger
  memory counted only after Sovra was opened again.
- **A small AI no longer takes your questions for facts.** "Can I eat peanuts?" could be
  saved as "user can eat peanuts".

- **Follow-up messages are answered sooner.** What changes with every message (the
  time, your project, saved details and passages from your files) now goes to the
  AI in one note beside your message, or beside the chat for a small AI. Before, it
  stood in front of everything, so the AI read its instructions, its tools and the
  whole chat again each time. An AI on your own computer now starts on a follow-up almost at once,
  and online AIs can charge their lower price for the part they have already read.
- **Long chats keep their place.** Older messages leave what the AI is shown a few
  at a time instead of with every message, so it does not read the rest again.

- **What Sovra notices in your files takes much less room.** Each relationship it read by itself was saved
  with two full copies of the passage. It now points to the passage that is saved with the file, and still
  shows the exact wording it was read from, also after the file changed.
- **Removing a folder removes the relationships Sovra read from it.** Before, they stayed in the index with
  the copied text, out of sight. Copies left by folders you removed earlier are deleted while Sovra runs.
  Relationships you accepted keep their quotation.
- **Word forms are no longer listed as findings.** They said only that a search also finds other forms of a
  word, which it still does. They were most of the list and are removed in the background.

- **The list behind the bell follows the Tab key.** In a small window or with
  large text the list scrolls to the button the keyboard is on.

- **A screen reader is told what the conversation says.** Sovra keeps the picture of a
  conversation that did not change, and a program that reads the screen out was then not
  told what is in it. With one connected, the conversation is drawn every time.

- **The chat says in plain words that the AI failed.** The AI stopped before it was
  finished, or didn’t answer; your message is kept; try again, or choose another
  model. The technical message comes after that. All of it stands in a paragraph of
  its own. It used to be glued to the last half-written word.
- While Sovra asks again and again for a first answer, the chat says **No answer
  yet. Trying again…**. It said **Sovra is thinking…** for up to a minute and a half.

- **Claude through OpenRouter costs less when it uses tools.** Each step of such a
  message sends the whole conversation again. Sovra now asks OpenRouter to keep what
  it was already sent, so the later steps pay a tenth of the price for that part.
  Coding sessions, with many steps to a message, gain the most.

- **Sovra closes in about a second instead of six.** The network of Groups was
  never told that Sovra was closing, so every close waited five seconds for it.

- **Apps you connect stay signed in.** Some apps, Notion among them, let Sovra in for
  about an hour at a time. Sovra now renews that by itself, in chat and in workflows, and
  asks you to sign in again only when the app has ended the sign-in. An app you connected
  with an older Sovra asks one last time, when its access ends. See
  [A sign-in that lasts](docs/connected-services.md#a-sign-in-that-lasts).

- **Deleted files leave the search even when some folders can't be read.** One folder without access was
  enough to keep every deleted file of the whole listed folder in the search forever. Now only what is
  inside such a folder is kept as it was last read.
- **Unplugging a disk doesn't throw away what was read from it.** On Linux, files of a disk inside a listed
  folder stay in the search while it is not connected, and the scan report says so.

- **Enter pressed twice saves no checkpoint and changes no branch.** In Code,
  **Save a checkpoint…**, **Try an idea on a new branch…**, **Change branch…** and
  **New worktree…** keep what you wrote when you put them away. Opening one again
  with Enter and pressing it a second time sent those old words at once. Now type
  on or press Tab to go into the box first. An empty box and a click still take
  you straight in.
- The button that puts such a form away keeps the keyboard. It went into the box
  that was no longer there.

- **Enter held a little long no longer starts a coding session you have not
  checked.** `/new-agent` with a request, sent from the chat, puts the request
  into the box of **New session**, and the same Enter started it there at once.
  So did a second Enter on the button that opens **New session** with a request
  still in its box, on **Cancel** or **Wait** in a question about the folder, and
  on **Another folder…**. Now type on or press Tab to go into the box, or press
  **Start**.

- **Enter pressed twice no longer sends a message you are still writing.** Many
  buttons put you into the message box: cancelling the list of models, **Back to
  my message** on Models, a project's chat, **Ask** on a helper, **Try in chat**
  on Skills, closing a skill's help. With words waiting there, a second Enter
  sent them. Now it does nothing until you type on or press Tab. An empty box, a
  click and Escape still take you straight in.
- **A list over the message box is worked from the box.** With the list under
  `/` or `@` open, Enter on a button beside the box took a line of the list and
  did not press the button.

- **Enter pressed twice on Back to chat no longer sends what you were writing.**
  Closing a workflow, a screen or the code panel with the keyboard put you
  straight into the message box, so a second Enter sent a half-written message.
  With words or files waiting there, type on or press Tab to go on writing. An
  empty box, or a click on **Back to chat**, still takes you straight in.

- **Something shared in a group is sent to each computer once.** When a computer
  caught up with the group at the very moment something new was shared, it could be
  sent the same note or document twice, side by side, which slowed both down on a
  slow connection. Nothing was ever kept twice.

- **Sovra rests when you do.** The reminder to try `/help` under an empty message
  box typed itself without end, and each letter drew the whole window again, so an
  idle Sovra kept the processor busy. It now types three times and stands still,
  and begins again when you open a new chat or come back to an empty one.

- **A folder that is ready no longer keeps your computer busy.** Sovra counted every passage of every
  connected folder again every two seconds to see whether search by meaning was complete. It now keeps the
  count and rests until files change. With 240,000 passages one such round took 2.6 seconds and now takes
  3 milliseconds.
- **Search by meaning keeps preparing while a folder is being read.** It used to wait until the whole scan
  had finished.

- **Your file index no longer reads the system's own folders.** On Linux, connecting the whole computer
  made Sovra read `/proc` and `/sys`: live views of running programs that hold no documents and can show
  passwords. They are left out now, and so are network drives, connected services, temporary storage and
  read-only images inside a connected folder. The scan report names each one; add a network drive or an
  image as its own folder to include it.
- **What was stored from the system's folders is deleted for good.** Sovra removes it in small steps while
  it runs, together with the search entries and findings made from it. If an online helper searched that
  folder, change the passwords and keys your programs use.
- **A file that states a false size is refused after one extra byte.** Before, such a file could use up to
  256 MB of memory for each reader at every scan.

- **The Tab key goes on after a button that is gone.** When a button went away
  as you pressed it, such as **Dismiss** behind the bell, the keyboard was lost
  and Tab did nothing until you clicked. Tab now goes on from the place where
  the button was, and a second Enter there sets nothing off. Pressing Enter
  twice on **Dismiss** dismisses one item, not the next one as well.

- **Tab in a conversation always shows where the keyboard is.** It went to **Copy**,
  **Save**, **Show steps** and other buttons of a long reply without scrolling to
  them, and **Jump to latest** could lie over the one you were on. The conversation
  now moves just far enough to show it. With the mouse nothing changes.

- **The Tab key no longer goes under a screen, a workflow or the code panel that
  covers the chat.** In a small window, or at full size, Tab went on through the
  hidden chat and sidebar, some fifteen presses with nothing to see. It now goes
  round what is on screen, and a screen reader reads only that.

- **The mouse wheel reaches both ends of a chat.** In a chat that was just opened the wheel
  could stop at the first message in sight, with older ones above it.

- **Long chats with an AI on your own computer keep its instructions.** Ollama often
  makes room for much less text than a model can hold, and dropped the start of a
  long request without saying so. Sovra now asks how much room there is and leaves
  out older messages instead. When Sovra starts Ollama itself, it asks for enough
  room for its tools.
- **The first answer from an AI on your own computer comes sooner.** Sovra loads it
  while you write instead of after you press send.

- **Long coding conversations stay quick.** Every request, answer and step was laid
  out and painted again whenever anything moved, also the ones far out of sight. Now
  only those near what you are looking at are: redrawing a conversation with 300
  answers takes about 4 ms instead of 109. A paired phone still reads all of it.
- **Coming back to a coding session puts you where you were at once.** Sovra remembers
  how tall each part of the conversation was, so the page no longer moves while its
  text is laid out again.
- **Coding conversations of more than 600 entries no longer format every answer again
  for each new line.**

- A very long answer from a connected service now reaches the AI in parts, with a way
  to look for a word in all of it or to read on. Before, all of it was sent again with every later step, which was slow
  and costly, and a smaller AI could not answer at all.

- **Words after `/new-chat` from your phone are not lost any more.** When the open
  chat was still empty, `/new-chat plan the party` threw away the words after it, and
  your phone took them for sent. They now stay in the message box on your computer,
  and your phone says that nothing was sent.

- **Sovra searches your folders once for each message.** It used to search them
  again after every step a helper took. Before each step it still checks that every
  passage may be read, so a folder you take away is gone at once.

- **A helper named after its job is signed once** over its messages, and not with the same
  word twice.

- **Your phone always says what became of a message.** A message that waits
  because Sovra is still answering says so, and that there is nothing you have to
  do. One that waits because no AI is set up says so, and that it is sent by
  itself once you have set one up on your computer. One that was not sent says
  that it is in the message box on your computer, and only then does the phone put
  your words back for you to send again. When a message was simply sent, nothing is
  said. Your phone needs a Sovra app that knows about this. An older one sends your
  messages as before and does not say that one is waiting. The card that asks you to
  set up an AI now says that a waiting message is sent by itself, instead of asking
  you to send it again.
- **You see that a coding helper is being added.** Send `/coding-helper Claude` from
  your phone, and the line about adding its plugin now stays beside the message box
  on your computer. It was gone before anybody could read it.

- **A button pressed on your phone no longer blocks your next message.** **Try in
  chat** and the other buttons that put an example or a shortcut in the message
  box used to leave it there as a draft, and Sovra then asked you to clear it on
  the computer. Now your next message from the phone takes its place, in Chat and
  in Code. Anything typed on the computer is still kept, from the first letter.
  See [Sending a message from your phone](docs/remote-control.md#sending-a-message-from-your-phone).

- **A message from your phone that could not be carried out no longer blocks the
  next one.** After an unknown shortcut, or one such as `/goal pause` that waits in
  Code, Sovra asked you to clear the message box on the computer before it took
  anything else. Now your next message takes its place, unless somebody typed in the
  box in between. Your phone is also told when nothing was sent, so it no longer looks
  as if `/code-review` or the words after `/knowledge` had gone out. A web task sent
  with `/browse-the-web` leaves the message box once it is on its way.

- **New chat in a project keeps the message you were writing.** Pressed while the
  project's empty chat was already open, it brought you back to that chat with an
  empty message box.

- **Sovra uses far less of the processor while you are not using it.** It no longer
  opens the graphics card each time it starts, only when you open **Training** or
  start teaching a model. Training looks for work every two seconds instead of four
  times a second while nothing is trained.
- **Looking for coding tools in your terminals costs much less.** Sovra still looks
  every few seconds, but reads a saved session again only when its file changed, and
  asks Git for a project's worktrees at most twice a minute unless you do something.
- **The database writes its sign of life every ten seconds instead of every three.**

- **A change to a workflow that Sovra refused is not shown as done** in the steps above a
  reply. It says **Didn't work**, even when the AI claims otherwise.

- **No stray `<tool_call>` at the end of an answer.** A model that opened a call and
  stopped left the tag on screen. Sovra leaves it out. An answer about such a tag keeps it.
- **What Sovra says before and after a step are two paragraphs.** They ran together, like
  "build the workflow again.The workflow is now updated."

- **Notes about what could not be read are short now, and saved once.** An archive with thousands of
  pictures listed every one of them, and the list was saved up to five times. The note now says how many
  parts were not read and names the first three. Your file index takes much less room for archives, and
  looking at an unchanged one again writes far less to the disk. Longer notes from earlier versions are
  shortened while Sovra runs.

- **The keyboard follows the screen or code beside your chat.** Opening a
  screen from its card, or pressing **Show code**, now puts the keyboard in that
  pane, so Tab reaches its buttons. **Close** and **Back to chat** put it back in
  the message box. In a small window, where the pane covers the chat, it takes
  the keyboard as soon as it appears. Nothing else about the two panes changes:
  they now share one place beside the chat instead of each keeping its own
  rules. See [Screens](docs/screens.md#use-and-change-it).

- **Tab shows the page you are on in the menu.** The menu on the left is longer
  than its room in a small window or at a large text size. Tabbing down it used
  to move the keyboard onto entries below the edge without showing them. The
  list now scrolls just enough to show the entry that holds the keyboard, in the
  full menu, the icon rail and the drawer.

- **Coding sessions no longer keep the processor busy while a helper works.** Every
  turning "busy" sign redrew the page by itself, up to 120 times a second for one
  inside a button. All of them now turn together, about twelve times a second, and in
  a long conversation new words appear with the same step. Nothing is drawn for them
  once they are gone.
- **Work on one page no longer redraws the others.** A coding helper writing, a folder
  being read or a model being trained redrew the whole window several times a second,
  whichever page was open.
- **The start page rests.** The typed **/help** hint redrew the window ten times a
  second. It now does so only when its next letter is due, and stands still while
  another program is in front.
- **Scrolling a long chat is lighter.** Answers that did not change are no longer
  searched again on every step.

- **Looking at an unchanged folder again takes a fraction of the time.** Sovra compares each file with what
  it saved before opening it, and writes nothing about files that are as they were. Before, it opened every
  file and wrote a line about each one at every check, also when nothing had changed.
- **A file over the reading limits isn't tried again at every check.** An archive that unpacks to more than
  the folder's document budget was unpacked up to that limit each time. If nothing changed, Sovra now tries it
  again after a day, or at once when you choose a larger budget.
- **Very large folders are checked less often.** A folder that takes long to look through rests longer
  between checks, so it no longer keeps the computer busy all day. Small folders are checked as before.

- **A button no longer throws away the message you were writing.** **Try the
  example** and the other buttons that fill the message box replaced whatever you
  had typed and not sent, and buttons that only open a page emptied the box. Now a
  shortcut such as **Try in chat** goes in front of your words, and **Ask** on a
  helper's card does the same. An example waits while a line over the box asks
  whether to **Keep my message** or **Replace it**, in Chat and in Code. Enter
  pressed twice on either answer sends nothing. Where a
  small window has no room for that line and for a question from a workflow, the
  workflow's question waits until you have answered the line. In a small window a
  workflow, a screen or code that covers the chat steps aside when a button puts
  words into the message box. See
  [Skills](docs/skills-and-file-knowledge.md).

- **What a step can do.** Say something, ask you, ask the AI, show a notification, save a note,
  read a file, look in a folder, copy or move a file, make a folder, choose a path, wait, and
  stop. See [What a step can do](docs/workflows.md#what-a-step-can-do).
- **Files are safe with it.** A step works only inside the folder you chose and follows no link
  out of it. It never replaces a file without your yes, and a yes is for the file as it was
  when you were asked: if it has changed since, Sovra leaves it alone and asks you what to do.
  Moving a file to another disk never loses what you wrote meanwhile. When Sovra is ended in
  the middle of a copy, the part it had written is cleared away.
- **A step that went wrong says why**, with the file and the folder, before you choose **Try
  again**, and says whether trying again may do it twice.

- **A workflow talks in the chat where you pressed Run.** If you did not press Run in a chat,
  it talks where it was built or last run from, and otherwise in a chat of its own. Your
  answers stand there under its questions. It writes in no chat that other people read. See
  [Where it talks](docs/workflows.md#where-it-talks).
- **What a workflow writes is not taken for your words or for Sovra's.** When you write in
  that chat, the AI gets the workflow's lines as text that a workflow wrote. In a project's
  chat that you share with a group, such a line begins with "A workflow:".

- **Sovra builds what you asked for, and only then.** It makes a workflow when you ask for
  one in your own message, or press **Build it** on a plan. One message makes one workflow.
  When you ask in your own words, what you pasted under an empty line, as a quote or as a
  piece of code does not count as asking. Sovra asks when it has to know something first, and
  does not guess a folder. See [Say what you want](docs/workflows.md#say-what-you-want).
- **What was built is said from the steps themselves**, not from what the AI claims about
  them, together with what is still for you to fill in. If a reply brought nothing, a line
  under it says so.
- **An AI can never run a workflow, switch one on, or accept a change for you.** While it
  builds, it has only the tools for workflows: it cannot run a command, open your files or
  search the web.
- **Change it by writing.** With a workflow open beside the chat, **About** and its name
  stand over the message box, and "start at ten instead of nine" changes that one. New and
  changed cards are marked. Before Sovra's helper changes something you made, Sovra saves
  your version, and **Undo** takes a change back.
- **A task you describe before an AI is chosen waits in the chat** and is sent by itself as
  soon as one is ready.

- **Workflows can use your other apps.** Ask for "check my Notion for tasks due this
  week every Monday" and Sovra offers to connect Notion, asks what workflows may do
  there (look things up, change things), and uses it as a step. A look-up runs by
  itself. A change, or anything one app would be told about another, waits for your
  yes with exactly what would go out. Under **Connections**, each app shows which
  workflows use it and what they may do there, and Sovra tells you before you pause or
  remove one that a workflow needs. The list of your apps there now moves along when
  you go through it with the Tab key. See [Use your apps](docs/workflows.md#use-your-apps).
- **A workflow can ask the AI about a text.** Of its two steps, one answers a question in
  words, the other with yes or no, so that the workflow can go two ways from it. The AI
  reads what an app or a file gave and can only answer. What was read never tells it what to
  do: that comes from the workflow or from you, and Sovra runs no workflow built another way.
  The answer can still be wrong. Sovra works out the dates for it, so "which tasks are due
  this week?" also finds the one on Saturday when that is in the next month.
- **Find the app you want to connect by its name.** Under **Connections**, typing "Notion"
  finds the card where it is connected, now called **Apps and MCP servers**.
- **Lost the sign-in page? Press Sign in again.** Before, the second page was refused by
  apps that only accept the exact address they were given. The card now also says that
  the page is waiting in your browser.
- **Removing an app and connecting it again starts afresh**, also when the app no longer
  knows Sovra from before.

- **Artifacts has a Workflow kind.** A saved workflow is listed under **Workflows** on the
  Artifacts page and reads as its steps. **Open workflow** takes you to it, to change or run
  it there.

- **A workflow cannot use the folders that hold your passwords.** Folders of passwords and
  keys, browser profiles, folders whose programs start by themselves, the computer's settings
  and Sovra's own data are refused, when you pick one and again each time a step runs. So is
  your home folder as a whole: pick a folder inside it, such as Documents.
- **A copy a workflow makes is no wider open than its original**, and a copy in another folder
  cannot be run as a program.
- **A workflow's words cannot pass for Sovra's.** They stand in quotes, and hidden characters
  and line breaks are shown as marks. A notification says which workflow it is from, and one
  workflow keeps at most five of them.
- **A password does not belong in a workflow.** Sovra refuses text that looks like one and says
  which field holds it. It cannot find every password, so never write one in.
- **The history of runs does not grow without end.** Sovra keeps the last 1,000 runs of each
  workflow. Deleting a workflow deletes its history. The files and notes it made stay, and so
  does what it wrote in your chats.

- **Build a workflow in a project's chat.** Ask for it there. The chat stays in the project,
  and the workflow opens beside it in the place of the project tools. **Tools** brings those
  back. What you write on the Workflows page goes to an ordinary chat, so a workflow does not
  end up in a project you had open last. See
  [Say what you want](docs/workflows.md#say-what-you-want).
- **An example from Skills is in the message box after a project, too.** With a project's
  chat open last, **Try in chat** led to an empty message box.
- **A phone reads a saved workflow as its steps.** In the library on your phone a saved
  workflow is written out in plain words.

- **Switching a workflow off holds, also on a full disk and after a restart.** Its runs are
  stopped. When Sovra cannot save that, the run does nothing more all the same, and Sovra
  tells you that it is still trying to save it. See
  [Let it start by itself](docs/workflows.md#let-it-start-by-itself).

- **A workflow can start by itself.** Say "every weekday at eight", or set the time at the top
  of the picture. Only a workflow with a set time has a switch. Sovra asks about what is new
  when you switch it on. Times that were missed while Sovra was closed or the computer was
  asleep are made up for by one run. See
  [Let it start by itself](docs/workflows.md#let-it-start-by-itself).
- **Sovra stays open for a workflow with a set time.** Close the window, and a workflow that is
  switched on still starts. The question on closing says how many do. A schedule alone still
  does not keep Sovra open.

- **Run a workflow by its name.** Once you have run a workflow or switched it on, it stands on
  Skills under **Your workflows**, and it runs when you send its name in chat, like
  `/morning-summary`, here or from a paired phone. The menu under `/` finds it by its name in
  any alphabet and marks it as a workflow. A skill keeps its name whatever a workflow is
  called. Sovra's helper, schedules and messages from WhatsApp or Telegram cannot start one
  this way. See [Run it by its name](docs/workflows.md#run-it-by-its-name).
- **The chat where you send the name says what came of it.** One line says that the workflow
  started, that it needs you, how it ended, or why it was not started. **Show the run** under
  it opens that run, also after you close Sovra and open it again.
- **Holding Enter on a line of the menu under `/` only takes it.** The same press
  could go on to send the message it had just put into the box. Let go and press Enter again
  to send it.

- **You decide what a workflow that starts by itself does.** Your own change goes live by
  itself when there is nothing new in it. When it lets the workflow do something new, Sovra
  lists what, and the workflow goes on as before until you press **Make it live**. A change by
  Sovra's helper waits for **Keep** or **Undo** when the workflow sends or changes anything
  outside Sovra. See
  [When you change one that is switched on](docs/workflows.md#when-you-change-one-that-is-switched-on).
- **Your yes counts for what you were shown.** If the workflow changes while you are reading,
  nothing is accepted and Sovra asks you to look again.

- **Workflows stay quick when you have many, and when they are long.** What was measured, and
  how, is under [Performance](docs/performance.md#workflow-screens).

- **A workflow is one picture.** Each step is a card, read from top to bottom, and the cards
  split where it can go two ways, such as **Yes** and **No**. Press a card and it opens where
  it is, with only what it needs. Press a **+** between two cards to add a step there. Drag a
  card to move it. See [Change it](docs/workflows.md#change-it).
- **Everything else is behind ⋯**: undo, a test run, past runs, earlier versions, what the
  workflow is allowed to do, a copy, and delete. Delete asks twice.
- **Build one with your own hands**, step by step, from the Workflows page. The list there
  says how each workflow stands and has one button for each: **Run**, **Answer**, or a switch
  when it starts by itself.
- **Nothing is lost.** Every change is saved as you make it, and earlier versions can be
  brought back.
- **The pane you just opened beside the chat is the one you see.** A screen, a workflow and
  the code panel share one place beside the chat. Opening one now brings it in front of the
  others, which come back when it is closed.

- **A reply that goes round in circles is stopped** when an AI writes the same passage for the
  third time.

- **Repeating requests build straight into a workflow.** Plain-chat requests that repeat and
  work by themselves (for example, a daily reminder) are built directly without an extra plan
  card when no app needs connecting. If a workflow cannot do what you asked, Sovra holds the
  attempt's text and answers it as an ordinary chat message instead.
- **Yes to Sovra's offer counts as asking**, and asking for a new workflow directly replaces a
  waiting plan instead of stopping behind it.
- **Approved workflow calls are tracked by position.** Moving, duplicating, or removing a gate
  in front of a step that changes something or leaves this computer is still treated as a new
  permission, even when the step keeps the same id.

- **Building a workflow works with an AI on your own computer.** A smaller AI writes the steps
  in a short form that reads like plain words, and Sovra checks every one. Small slips, such as
  a bracket in the wrong place, are read as what they mean where only one reading is possible.
  With such an AI, say what you want and do not ask for it: "Start at ten", not "Can it start
  at ten?" See [By writing](docs/workflows.md#by-writing) and
  [the easy form](docs/workflow-internals.md#the-easy-form).
- **A step the helper forgets is not lost.** When it leaves out one of your steps, Sovra changes
  nothing at first and asks it once whether you want that. It has to ask you before it adds a
  step your workflow has already.
- **A change is made, and not only said to be made.** When a reply says that something was
  changed and nothing was, Sovra asks the AI once more.

- **Filling in a card is plain.** Choose a folder or a file in your computer's own window,
  type a date as you would say it ("tomorrow 9am"), and put in what an earlier step found as
  a small label in your text. If something cannot be used, the reason stands under the field
  and your words stay in it. Closing a card with words that cannot be saved asks first.
- **What you type is kept when Sovra's helper changes the workflow at the same time.** Your
  words stay in the box, with what they would replace under it.
- **A workflow can be built, run and answered with the keyboard alone.** The arrow keys go
  from card to card, and what the keyboard is on is always in sight. See
  [In the picture](docs/workflows.md#in-the-picture).

- **A phone can be told about your workflows and act on them.** A paired phone can ask the
  computer for your workflows, their runs and their open questions, and can do a test run, run
  and stop one, switch it on or off, answer a question and approve a plan. Before a run, the
  computer sends what is new, and waits for your yes. What does not fit on a phone needs that yes
  on the computer. It works while Sovra's window is closed,
  except building by chat. Each press is done once, and what you did says that it was done
  from your phone. The phone apps do not show this yet. See
  [Workflows by message](docs/remote-control.md#workflows-by-message).

- **Workflows: tasks Sovra does the same way every time.** Press **Workflows** in the menu
  on the left, write what you want as you would say it to a friend, and press **Build it**.
  For example: "Every Monday at nine, count the files in my Invoices folder and tell me."
  Sovra builds it at once, says in the chat what it built, and shows it beside the chat as
  one picture you can change. Press **Run**, or switch it on to start by itself at its time.
  It can work with your files, your connected apps and your AI, and it asks you when it needs
  an answer. Before it does something new outside Sovra, you see what, and none of it
  happens without your yes. Only you can run it or switch it on. What a file, a page or a
  letter says never tells the AI in a step what to do. See [Workflows](docs/workflows.md).
- **Ask for one in any ordinary chat, too**, in your own words or with `/workflows`,
  `/workflow` or `/automate` and what you want. Skills has it as **Automate a task**, the
  guided tour has a stop for it, and a paired phone lists Workflows under **More**.

- **Sometimes you see a plan first.** When a workflow needs an app that is not connected
  yet, when another plan still waits, or when Sovra offers a workflow you did not ask for,
  it shows a plan on a card and builds nothing until you press **Build it**. You can change
  or take out what it assumed. Typed words, a pasted email and the AI itself cannot approve
  a plan. See [When you see a plan first](docs/workflows.md#when-you-see-a-plan-first).
- **You watch a workflow being built.** The steps appear beside the chat one after another.
  **Stop** keeps what was made, and **Carry on** goes on with it.

- **One button: Run.** It runs exactly what you see, and is **Stop** while it runs. You do not
  have to test a workflow first. The first time, Sovra asks once, in short sentences, about
  what is new: the files it reads or changes, the apps it uses, and what it gives to your AI.
  After that Run asks again only about what is new. Other words that leave Sovra are, and so is
  a step that is done in more cases than before. See
  [Press Run](docs/workflows.md#press-run).
- **You see each step as it goes.** The card at work is marked, and a finished card shows what
  it gave as a sentence or a table, never as raw data.
- **A question can go two ways, or be answered in words.** Say yes and the workflow goes one
  way, no and it goes another. Or write your answer. The question stands in the chat and
  behind the bell. Before something that cannot be undone, it says exactly what a yes lets
  Sovra do. When your answer is given to an app, it says which one. A yes can be pressed once
  all of the question was on the screen. No can always be pressed. See
  [Answer a question](docs/workflows.md#answer-a-question).
- **A test run changes nothing.** It shows what each step would do. It does read the files, ask
  your AI and look things up in the apps where you allow that, so it first asks you about what
  of that is new. See [Test run](docs/workflows.md#test-run).
- **Past runs lists every run**, with who started it, how long it took and how it ended. Press
  one to see it on the picture. Times when it did not run are listed with the reason.
- **Stop everything** on the Workflows page stops every run at once, and nothing starts until
  you press **Let workflows run again**.
- **When Sovra cannot tell whether a step was done, it asks you to look first.** This can
  happen when Sovra or the computer stops in the middle of a step. Sovra does not repeat a
  step that may already have happened without asking you.
- **Closing Sovra says what stops and what goes on later.** The question lists what quitting
  stops, and apart from it what goes on when Sovra is opened again, such as a workflow that
  waits for you. The button is **Quit Sovra**. `sovra --stop-agents` says the same.

- **What a workflow can reach is written down.** [Security](SECURITY.md#workflows) says what a
  workflow can read, change, send and keep, what only a person can do, what Sovra asks before a
  run, and what is not protected. The [security assessment](docs/security-assessment.md#workflows)
  names the code and the tests behind each point.

- **Updated Linux desktop-bus dependencies for security.** Upgraded `zbus` and
  `zvariant` in `Cargo.lock` to patched releases fixing RUSTSEC-2026-0740 and
  RUSTSEC-2026-0741.

## [0.75.5] — 2026-12-29

- **Updated `qrcode` to `0.15.0`.**

## [0.75.4] — 2026-12-29

- **Updated `sysinfo` to `0.39.6`.**

## [0.75.3] — 2026-12-29

- **Updated `tokio` to `1.55.0`.**

## [0.75.2] — 2026-12-29

- **Updated Rust patch dependencies.** Bumped `zeroize` to `1.9.2`, `tar` to `0.4.47`, `tracing` to `0.1.45`, `tracing-appender` to `0.2.6`, `tracing-subscriber` to `0.3.24`, and `field-offset` from yanked `0.3.6` to `0.3.8`.

## [0.75.1] — 2026-12-29

- **Updated GitHub Actions dependencies.** Bumped `taiki-e/install-action` from `v2.91.1` to `v2.91.5` and `azure/login` from `v3.1.0` to `v3.1.1` (both pinned by commit SHA).

## [0.75.0] — 2026-12-29

- **Better folder meaning search and a simpler Knowledge page.** Built-in
  folder meaning search now returns the best match per document so one long file
  cannot crowd out others, and Knowledge search avoids double-weighting English
  word matches. The **Knowledge** page now leads with **Search your knowledge**
  and **Files**, tucking **What has happened**, **Relationships & categories**,
  **About you**, **People**, and **Guide** under **More in Knowledge** (closed
  by default; **Overview** folds everything back up).

## [0.74.0] — 2026-12-29

- **Code tab OpenCode parity: `skill://` reads, fuzzy file finder, and `/sessions`.**
  The Code helper's `read_file` tool now reads `skill://<id>` and
  `skill://<id>/<path>` under the `skill` permission rule (blocking path
  traversal), **Find a file…** (`⌘P`) now ranks fuzzy path matches (exact,
  prefix, substring, boundary, and shorter path first), and `/sessions`
  (`/resume`, `/continue`) opens the **Sessions** view.

## [0.73.0] — 2026-12-29

- **See your app or website while you build it.** Press **Run** in a web project on the Code page and it starts in a terminal and opens beside the conversation. Reload it, view it as wide as a phone or a tablet, give it the full window, open it in your browser or stop it. **Run** names the exact command first, because pressing it is your go-ahead. If it does not start, Sovra shows why and can put the details in a message for the helper. When a helper starts the project, its page comes up beside the conversation too, unless it would cover something you opened or you closed it before; then **See it running** opens it. The page stays on your computer, and links elsewhere open only when you say so. Also on the Skills page and as `/see-it-running`.

- **Name your coding sessions.** Give a session a name when you start it, change it over the conversation or with the pencil in the list, for Claude Code, Codex and other tools' sessions too. The name stays after a restart.
- **Terminal opens at the bottom of a session.** It no longer covers the conversation: files, messages and the message box stay in view above it. Drag its edge for more lines, or give it the whole page and come back.
- **Drag the panes to the size you want.** Projects, files, the conversation and the terminal have edges you can drag, or move with the arrow keys. Sovra remembers the sizes and keeps room for the conversation in a small window.
- **Projects lists only projects.** Sessions are on the Sessions page, which is now one press away at every window size. Searching for a session's name still finds the project it is in.
- **Refresh says what it did.** Looking for sessions again shows that Sovra is looking, then how many it found and whether any are new.
- **The Code page's buttons stay together.** At every window width, Run, Files, Review and More share a row instead of breaking wherever the room runs out, and a long project name is cut to fit. A long message scrolls inside its box, so the button that sends it stays above the terminal. Dragging the box's edge in a very short window no longer closes Sovra.

- **Find a session by provider.** See which sessions need you, open the main conversation and follow its subagents. Search across providers to go straight to a task. Live detection reads Claude Code background `claude agents` workers, session status and job state (including active worktree subagents and blocked/rate-limited jobs), Grok Dashboard titles, `subagents/*/meta.json` links and tool-call history, Google Antigravity `agentview` / server daemons, `not_fully_idle` / `has_waiting_steps` states and archived annotations, and Codex `resume` links and long-running `inProgress` turns. Raw internal XML envelopes are filtered out, session messages render as Markdown, and the reply or status bar stays pinned at the bottom.
- **See how branches fit together.** In Code → Git, open a worktree to see its sessions, changes and remote status. Follow recent commits in History and review the source and destination before a pull or merge. Check incoming commit titles and see when changes can extend beyond your project folder.
- **Open Terminal beside Git.** Start your computer’s shell in the project or a session’s own copy. See the shell and starting folder, switch tabs and confirm before stopping a running terminal. Long lines above a simple prompt wrap to fit the window. Sovra discards unfinished input when you end a shell. If the shell exits on its own, you can still read its output and exit status.
- **Smoother folder creation, worktree cleanup, and Development MCP typing.** Typing a missing folder path and clicking **Open folder** on the empty Code screen now asks before creating it. Finished worktree sessions reconcile against Git on every refresh so **Bring into project** clears after a merge even following a no-op turn. Development MCP gives UI actions 12 seconds (within a 15-second request limit) so longer `sovra_type` inputs don't expire mid-animation.

## [0.72.1] — 2026-12-29

- **Fixed extended-thinking errors on OpenRouter, Amazon Bedrock, and Anthropic tool calls.** Replayed assistant tool-call turns now preserve `reasoning_details` instead of turning thinking traces into plain message text, and follow-ups omit extended thinking when an assistant tool-call turn has no signed thinking block.

## [0.72.0] — 2026-12-29

- **Local models and Anthropic work cleanly out of the box.** Automatic folder passages and secondary/connected tools now trim cleanly to fit 32K, 8K, and 4K local models, and small-context models skip oversized optional prompt sections. Tiny models under 2,048 tokens (such as text-continuation models added from **Training**) are kept out of chat pickers under **Other specialist tools**, Ollama discovery reads `/api/tags` capabilities and Modelfile `num_ctx` limits, OpenAI-compatible discovery reads LM Studio and llama.cpp context/output limits, direct Anthropic models keep tool calling enabled, and input-budget, out-of-memory, missing-model, and upstream context errors appear in plain language without raw error prefixes.
- **Dynamic PC-aware Ollama model browser.** **Models → On my computer → Download a model** (also linked from **Download a local model** on Models home) now fetches the live catalog from `ollama.com/library` with local caching, detects this computer's RAM and graphics memory (sysfs VRAM / `nvidia-smi` / Apple Silicon unified memory), filters by default to chat models that fit this PC, marks already-installed sizes, lets you download any size in one click or enter a custom tag manually, and shows PC fit labels on installed Ollama models.

## [0.71.0] — 2026-12-29

- **Interactive place maps on desktop and phones.** Replies that include
  locations now render an interactive OpenStreetMap map with drag-to-pan,
  scroll-wheel/pinch/double-click zoom anchored to the pointer, `+` / `−` and
  **Fit** controls (appearing whenever zoomed or panned), numbered pins that
  stay inside the frame, dark-mode styling, **Open in Maps** links, visible
  `© OpenStreetMap contributors` attribution, and a 7-day local tile cache.
  Places without valid coordinates remain listed without drawing an empty map
  box. Paired Android and iOS apps now receive those places over the phone wire
  and show native interactive maps (OpenStreetMap with drag pan and pinch zoom
  on Android; inline MapKit pan and zoom on iOS).

## [0.70.0] — 2026-12-28

- **Inline media cards and full-screen viewer in chat.** Recordings, saved
  artifacts, project documents, and chat attachments now appear inline in chat
  messages styled by file type (audio, video, image, PDF, document, code, table,
  webpage, diagram, screen, or file), with an **Expand** full-screen viewer
  (**Escape** or **Close** returns) and **Show in chat** in desktop Artifacts
  and Projects.
- **Play and view on the device you are using.** On desktop, WAV audio plays
  inline via streaming playback (`AudioPlaybackDevice`). On a paired phone,
  playing a recording or opening a file fetches bounded 512 KiB chunks over the
  authenticated, end-to-end encrypted Iroh QUIC connection (`DataQuery::Media`)
  and plays or displays it locally on the phone without triggering the
  computer's speakers, media players, or browser. `DataQuery::LibraryItem`
  still refuses `"recording"` as a text-reader query, and recordings remain
  excluded from search indexes, AI audio uploads/context, and group sharing.
- **Agent tools for presenting authorized items.** Agents can use
  `list_viewable_items` (exposing recording metadata only, never raw audio
  bytes) and `show_in_chat` to present authorized recordings, artifacts,
  project documents, and chat attachments as inline cards on both desktop and
  paired phones.
- **Hardened media serving and previews.** `DataQuery::Media` enforces
  active-project membership before and after read, `SavedRecording::parse_name`,
  `O_NOFOLLOW`, regular non-executable files with `nlink == 1`, container
  magic-byte validation (`RIFF..WAVE..data` or EBML), optional `version_ms`,
  `offset <= len`, bounded 512 KiB chunks, and soft-delete exclusion.
  `render_image` rejects arbitrary local filesystem paths, HTML/SVG/Mermaid
  remain source-only previews on desktop, and `ArtifactKind::Screen` stays
  confined to the sealed plugin browser.
- **Chrome browsing screenshots in chat.** When Sovra drives Chrome, the
  extension captures bounded JPEG screenshots of each step (skipped when a
  visible payment field or filled password field is on screen) and posts them
  inline as maximizable `ChatMediaKind::Image` cards on desktop and paired
  phones via `DataQuery::Media`. Screenshot bytes are stored locally as managed
  chat attachments, stripped before tool results reach the model, and never
  persisted as base64 in chat history.

## [0.69.1] — 2026-12-28

- **Keep the next Models setup action reachable in a narrow window.**
  Recommendation cards use compact padding on narrow panes so their actions
  remain visible beside the model details.

- **Prepare and check a source version in one queue slot.** After previewing
  the version, run `scripts/pr-ci prepare-version LEVEL` from your linked
  worktree. The release skill installer now keeps the same client links as
  the other PR skills.

## [0.69.0] — 2026-12-28

- **Groups stay encrypted in the new group database.** Turning on local encryption seals each group record in `groups.db` and removes the plain copy. Turning it off writes the records back. If the database cannot be opened, Sovra keeps using the group files and encrypts those.

- **Redesigned Groups workspace with two-pane rail, Personal Group preset, and Exclusive Group Inbox.** Groups now opens with three equal-height onboarding cards (**Sync My Computers** for a 1-click **Personal** group that opens **My Computer** pairing right after creation, **Start a Group**, and **Join with Link or Code**). Inside a group, a responsive two-pane master-detail view shows a left Group Rail on wide windows (collapsing to a pill switcher on narrower panes) with unread badges, consistent online counts including this computer, a non-destructive **+ Start or Join** modal, a 3-mode **+ Invite** modal (**Link & QR**, **6-Digit Code**, **My Computer**) with tab-scoped invites, inline modal error banners, `Escape` / backdrop dismiss, and three tabs (**Shared**, **People**, and **AI & Settings**). All received items stay inside **Groups → Shared** with idempotent local save/join buttons and two-step erase confirmations for both notes and files instead of auto-injecting into **Artifacts** or **Projects**. See [docs/groups.md](docs/groups.md).
- **Unified `GroupShareSheet` across all desktop surfaces.** Chat, Artifacts, Projects, Memory, Team, Skills, Schedules, and attached files now open one shared sheet supporting multi-group picking (disabling read-only Viewer groups), live-filtered searchable Circles and all 1-on-1 members without truncation, plain-English **Live Sync** vs. **Static Snapshot** explanations, Note vs. Document chat sharing, `Escape` / backdrop dismiss, and `ShareRequestId`-tracked confirmation.
- **SQLite WAL + blob storage, streaming chunked encrypted files, and live collaborative projects.** Migrated group storage from monolithic `group.json` rewrites to a single shared `groups/groups.db` (WAL, tuned PRAGMAs, off-lock serialized saves) + unified content-addressed detached `.bin` blobs (`groups/blobs/`) with automatic `.migrated.bak` migration and PID/counter atomic temp files. Added `sovra/group/3` streamed chunked encrypted binary file sharing (256 KiB BLAKE3-verified chunks, pipelined downloads, batched dir fsync, ranged phone chunk reads without whole-file buffering) and causal LWW live collaborative Project sync (`ProjectSyncBody`) with proper redaction tombstones and `from_former_member` ordering guards.
- **Multi-group registry, privacy isolation, connection stability, and protocol hardening.** Replaced the single on-screen group singleton with a `BTreeMap<GroupId, Arc<Groups>>` registry, fixed `GroupLlm` so borrowed AI turns never leak personal memories, `about_you`, files, or tools (with turn deadline, empty-poll cap, hardened `<tool_call>` stripping, and per-peer cooldown), enforced causal `membership_heads` authority, purged erased ciphertext blobs (`AuditEvent::Purged`), routed `Mesh::connection()` through `adopt()` with 10s QUIC keep-alives, added offline-peer exponential backoff and stale-address pruning to stop dial storms and `authentication failed` spam, prioritized RFC1918 LAN IPv4 addresses in invite links, deduplicated single-use `InviteId`s across concurrent backup admins, upgraded same-room 6-digit pairing to CPace PAKE, fixed `Contributor` offline sync, granted historical lane keys on circle/role promotions, cached admitted devices for `Router::knows`, fanned out federated `ask_group()` queries concurrently, and scoped audit origins per `(GroupId, DeviceId)`.
- **Window-independent mobile Groups API.** Added `groups_overview`, `group_detail`, `group_mutate`, and `group_file_chunk` remote-control queries with checked-in JSON fixtures so native iOS and Android Groups screens work even when the desktop window is closed. See [docs/remote-control.md](docs/remote-control.md).

## [0.68.0] — 2026-12-28

- **Opt-in AES-256 local data encryption (`SVE1`) and locking.** Turn on local encryption during first-time account setup or anytime under **Settings → Account & security** (or with `/encryption`, `/security`, or `/local-encryption`). Covered stores — including the memory database (run in memory while unlocked and saved atomically to `memory/memory.sve1`), chat attachments, coding sessions and rewind snapshots, schedules, notifications, connections, plugin data, groups, terminal settings, and paired-phone lists — are encrypted with AES-256-GCM, BLAKE3 domain-separated subkeys, an Argon2id passphrase KEK in owner-only `vault.json`, and a one-time 160-bit Crockford Base32 recovery key. Choose between asking for your passphrase every launch (default) or OS-keychain auto-unlock (disabled in `SOVRA_DEV=1` debug launches), set optional idle **Auto-lock** (15 min / 30 min / 1 hour), and lock anytime with **Lock Sovra**, the sidebar lock button, or `/lock`. Locking wipes the key from memory, clears visible workspace state, and pauses paired-phone remote control until unlocked. See [Login and local encryption](docs/login-and-server-alpha.md#opt-in-local-data-encryption).
- **Hardened login, account management, and Google sign-in.** Added **Settings → Account & security** for renaming local profiles, adding or changing passwords, and explicit **Sign out** (replacing accidental one-click sidebar logout), plus live password-strength feedback and password confirmation during account creation. Local password auth and vault unlock enforce exponential backoff after 3 failed attempts (`1s → 2s → 4s → 8s → 15s`); native Google sign-in refuses to silently merge into an existing local password account with the same email and hardens its loopback OAuth callback headers and parameter checks; **Connections → Google** now shows **Signed in (identity only)** until Workspace services are connected; the Login screen surfaces saved organization sign-ins after restart; startup withholds workspace data and paired-phone access while locked or signed out; federated users appear in Company Records pickers; failed sign-ins preserve active Alpha stats server sessions; and Unix `logs/` permissions are tightened to `0700`.
- **Redesigned 16-step, 4-chapter Guided Tour and simplified Account & security UI.** The guided tour now walks newcomers through 16 steps across 4 chapters (*Getting started*, *Everyday work*, *Connect & build*, and *Privacy & yours*), covering local encryption & locking (Stop 15), phone access, Made by Sovra Chrome & Voice plugins, `/build-ui` custom screens, company records, and project meetings & task boards, with clickable progress-bar segments to jump straight to any step. Create Account now leads with your name plus plain-English toggles for **Add an email and password (optional)** and **Encrypt Sovra's local data on this computer**, and **Settings → Account & security** shows a clean **Encryption on** / **Off** status summary, a collapsible **What's protected & what isn't** panel, and streamlined **Turn on encryption**, **Lock Sovra**, **Change passphrase**, **Auto-lock**, **New recovery key**, and **Turn off encryption** controls. See [Getting started](docs/getting-started.md#the-guided-tour).
- **Local Google and GitHub sign-in packaging in linked worktrees.** Builds from linked Git worktrees automatically read the primary checkout's `google-client.env` and `github-client.env` (without copying ignored files into the worktree) so **Continue with Google** stays available in local dev builds, `cargo xtask dev` passes `SOVRA_DEV_GOOGLE_CLIENT_FILE` as a debug fallback, and saving a Google desktop client in **Connections** immediately refreshes the sign-in screen in the same session. See [Google](docs/google.md) and [Configuration](docs/configuration.md).

- **Project notes open when the folder path is a shortcut.** Reading a saved project note now compares the project folder with its real path. A note stored under a shortcut, including macOS `/var`, opens instead of saying the file could not be read safely.

- **Known D-Bus limit kept on record.** `zbus` 5.19.0 can stop reading a connection when a message header contains a field it does not know. The patched release is 6.9.0, and the portal crate Sovra pins still requires the 5.x line, which is already the version on main. A local program that can talk on that bus can freeze the connection. It does not unlock local encryption.

## [0.67.0] — 2026-12-27

- **Continue a project from a paired phone.** Open project chats, look up documents and meeting notes, and link saved work with confirmation. Recording details are visible on the phone while playback stays on your computer.

- **One library for project work.** Find recordings, documents, notes, meetings and saved work together in Artifacts. Filter by project, play local recordings and link a saved document to another project without copying it.

- **Work inside a project.** Use the full chat box and slash suggestions, choose helpers, and open the board, meetings, files or saved views beside your conversation. Each project has its own chat history.
- **Read project notes and scanned text in Sovra.** Review a pasted folder path before adding it. Long messages fit inside chat, and desktop meeting notes create cards only when you choose to.
- **Find projects in Knowledge.** Follow connections between projects, their sources, chats, meetings and tasks, or search for a phrase and open its project.

## [0.66.0] — 2026-12-25

- **Choose a model in a small window.** The first suggested model’s button stays fully visible at the minimum window size.

- **Review attachments before sending from a phone.** A text-only message
  leaves files waiting in Chat or Code untouched. A message addressed to a
  different conversation leaves the page on your computer open.

- **Keep unsent drafts on your computer.** A message from your phone leaves a different draft in Chat or Code intact and tells you how to continue.

- **Faster, more reliable phone connections.** Added single-round-trip `send_chat` and `send_code` phone actions (up to 32 KiB, still revision-checked and routed through the normal Chat and Code submit paths), larger 256 KiB QUIC receive windows, resilient per-relay binding and accepting so one failed relay no longer drops phone access, proactive interface-change and two-stage relay recovery (including wake-from-sleep follow-up probes and `stale_session` replies during internal restarts), 15 s startup bind allowance with fresh-port fallback after a failed preserved bind, 32 connection slots, a 10 s pre-Hello idle timeout, and immediate cleanup of duplicate connections from the same paired phone.

## [0.65.0] — 2026-12-24

- **My AIs is now part of Models.** **Models** opens on **Your chat AI**: the
  AI that answers you, with **Go to chat** and **Change model** (or the next
  setup step if none is ready). Under it you choose how long it thinks and,
  if you like, a different AI for simple, medium and complex questions,
  including Laya. The page ends with **Browse all models**, where **Open the
  full list** shows every model; **Back to Models** returns. The sidebar has
  one entry fewer, and nothing My AIs did was removed. See
  [Your chat AI](docs/models.md#your-chat-ai).
- **The shortcuts you know still work.** `/agents`, `/my-ais`, `/thinking` and
  `/think` open Models at **Your chat AI**, and so does the new `/chat-ai`. The
  `/` menu lists it as **Your chat AI**. On **Skills** the card is still
  **Use a cheap AI for easy questions and a strong one for hard ones**.
- **On a paired phone, tap More, then Models.** The phone's **More** list
  follows the computer's sidebar, so it no longer lists **My AIs**. Everything
  it had is on **Models**, with the same names for the pickers, the switch and
  Laya. The two buttons on the chat AI are now named **Go to chat** and
  **Change the selected AI**. See
  [Your chat AI on a phone](docs/remote-control.md#your-chat-ai-on-a-phone).
- **Opening Models always starts at the top.** A page you left scrolled down
  shows your chat AI again when you come back to it.
- **A clearer message when web search is off.** Making a project that needs a
  web search now says to turn it on in Settings, where that switch is.

## [0.64.0] — 2026-12-24

- **Install all six PR and source release skills from one checkout.** Watchers
  show the time remaining for each PR. Version checks can run together without
  waiting for a running test app to release its build cache.

- **Make Codex and Gemini session tests portable.** Tests resolve the temporary
  home directory before creating fixtures so a system symlink cannot hide
  the sessions from the readers.

## [0.63.0] — 2026-12-24

- **Phone controls explain when to finish on your computer.** If you tap Sign
  out or try to copy the Development mode command on your phone, Sovra tells
  you where to finish and leaves your session and clipboard alone. Switching
  pages also keeps an unfinished plugin from showing on the wrong page.

- **Every sidebar page is readable and navigable from paired phones.** Inspect
  snapshots now report `active_tab`, `active_tab_title`, `nav_tabs` (with live
  context badges), and `active_workspace_plugin`, and expose labelled
  `ScrollView` containers on `Sidebar navigation` and every sidebar page so
  phones can drive all options under **More**. Local-only OS pickers and
  desktop-only actions show a clear notice or alert instead of opening an
  invisible dialog on the computer.

## [0.62.0] — 2026-12-23

- **Find Chrome from chat setup.** Choosing **Open Plugins** now shows
  the Chrome card and its current status even when Chrome is the only
  search result. The plugin count includes that card.

- **More reliable setup cards in Chat and on phones.** Sovra checks the
  source of the database and Raspberry Pi plugins before showing them as
  ready or turning them on. Voice setup opens the download and enable controls.
  Pressing Enter again leaves setup running without restarting it.

- **Check setup from a paired phone.** The Voice card now reflects the
  computer’s built-in Voice setting. Tapping setup again shows progress
  without starting another installation.

- **Open a desktop page from a paired phone.** Choosing **Open Groups**
  goes straight to Groups on the computer. Sovra checks that a requested
  connection belongs to an enabled skill before showing or starting setup.

- **Bare `/<skill>` shows plain-language help, capability highlights, and clean skill staging in Chat.**
  Typing `/groups`, `/browse-the-web`, `/google-workspace`, or any other `/<skill>`
  with no arguments and pressing Enter opens that skill's plain-language explanation
  and concise capability highlights in Chat without dumping hardcoded example text
  into your draft. Choosing **Use skill** stages only the clean skill pill in the
  composer with a greyed-out example hint that disappears as soon as you type, while
  `/groups` lists all eight group pages with **Open**. Phrasings like “I just asked
  if it can see a group I creat” also stay on local Sovra Groups help instead of
  looking through WhatsApp, while messages that name WhatsApp, Telegram, or another
  chat app still go to that app.
- **In-chat connector prompts and live AG-UI setup progress.** Skills that require a
  connector or official plugin (Chrome helper, Google, Microsoft 365, GitHub, local
  database plugin, Raspberry Pi plugin, messaging, storage, or Voice) now show an
  AG-UI setup card directly in Chat and on paired phones with live step-by-step
  progress, error recovery, and a link to Connections or Plugins.
  Paired phones can check setup with `connector_status` and start setup for
  supported built-in connectors and official plugins with `install_connector`.

- **Get help with project and coding shortcuts in Chat.** Choose **Use skill**
  to write a note, task or meeting in your own words. In a project chat,
  `/project-help` still shows the commands immediately. Recording always
  needs confirmation on the computer. Older coding shortcuts show the
  same session actions as the new names.

## [0.61.0] — 2026-12-23

- **Archived work stays separate in Projects.** Putting a session away keeps
  it out of the project count and leaves the same project button on your phone.

- **Connections shows where to review requests.** When a terminal helper
  cannot send requests to Sovra, the page directs you to its terminal.

- **The project list includes saved coding sessions.** A session and its helpers count
  once, and the side list points you to **Sessions** when all your work is saved.

- **See your coding sessions together.** Open Code → Sessions to find current
  and saved tasks by project, helper, status or branch. Review supported
  requests right in the list. Google Antigravity and OpenCode sessions can
  appear alongside Claude Code, Codex, Grok, Gemini CLI and Sovra sessions.

- **Open a coding session to see its team.** Follow the conversation, switch
  between helpers and open a request from the bell. Queue a Codex message
  or continue a supported saved session. Find Google Antigravity and OpenCode
  in Sessions → Connections.

- **Open the helper you searched for.** Choosing a session that matches a
  helper's name opens its conversation, even while it is working. OpenCode
  sessions with a hyphen in their ID stay linked to their running terminal.

- **Find each coding conversation under Code → Sessions.** Choose **New session**
  to start one. Inside a session, **Agents** shows the helpers working on it.
  Use `/coding-sessions`, `/new-session` or `/tell-sessions` from chat. Older
  shortcuts still work.

- **See helpers you started in another terminal.** On Linux and macOS, open
  your project in Code and choose **Sessions** to find them by folder and branch.
  On Linux you can also connect Claude Code, Codex and Antigravity to review
  supported requests one at a time.

- **Coding sessions build on macOS.** When the desktop cannot connect to a
  helper for permissions, Sovra directs you to that helper’s terminal.

## [0.60.0] — 2026-12-23

- **Closing the window stops and saves meeting recordings.** Recording
  ends even if other work continues. Discard asks for confirmation afresh
  on each recording.

- **Run a project from chat.** Start on the project page or type `@` and choose a project. Save notes, link them to meetings, turn actions into tasks, set reminders and review sharing. Try `/project-help` for examples.
- **Record a meeting on this computer.** Choose microphone, computer audio or screen, check everyone agrees, then press Start. Stop and save or discard from any page. [Recording requirements](docs/projects.md#record-a-meeting) depend on your computer.

## [0.59.0] — 2026-12-23

- **Updated HTML sanitization.** The desktop now uses ammonia 4.2.7 to address RUSTSEC-2026-0716.

- **Faster local pull request checks.** Developers can reuse compiled dependencies
  across trusted checkouts and see how long each check took.
  Desktop PRs tested by the owner skip duplicate tests at merge time.
  The shared Mac command limits concurrent tests to reduce timeouts.
  The merge check compares Git trees before requesting a build slot.
  PR notes identify linked desktop work so independent mobile changes skip the desktop queue.

- **PR watcher.** The active coding agent processes one PR at a time and resumes watching after verifying the merge on main. The create-pr skill records linked mobile work and confirms publication. Installation covers Antigravity, OpenCode, Codex, Claude Code and Grok.

- **Join a group on a restricted network.** When nearby discovery cannot reach
  the other computer, Sovra explains how to join by private invite link.
  Direct connections remain available without multicast. Relay-only mode
  no longer advertises the computer on the local network.

## [0.58.1] — 2026-12-23

- **Find a model in Chat.** Search all connected chat models by name or provider,
  scroll the results and switch models without losing your draft. Search and
  Cancel stay within reach even on a small screen. Returning to Chat from a paired
  phone keeps the model list open.

## [0.58.0] — 2026-12-22

- **Tell development windows apart by session name.** Click **Development
  mode** to see the tool, session name, Sovra process ID, goal and what to
  test. These details appear only in development builds.

## [0.57.1] — 2026-12-22

- **Stay on the page you choose.** A paired phone left on Chat or Code can no
  longer immediately pull you back when you open Settings or another page on
  your computer. If you meant to switch back from your phone, tap again.

## [0.57.0] — 2026-12-22

- Keep drawings visible in Code on small windows with large text.

- **Recognize each computer on your phone.** Save or change its name in Settings.
  Updated Android and iPhone apps pick up the name on reconnect, without another scan.

## [0.56.0] — 2026-12-22

- **See what a project can use.** Ask about linked files and check document
  references on desktop or a paired phone. Track cards in chat or on a board,
  open linked coding workspaces and review exactly what a chosen group receives.
  Updating a shared note keeps your edits and respects its on or off switch.

- Project lookups keep the question as their chat title. Document references
  also recognise hyphenated amounts when matching a reply to a passage.
  Searching Skills for “one thing together” still finds Projects.

- Desktop automation can follow a reminder from the notification bell to the project board.

- Take meeting notes in a project or on a paired phone. Preview actions before
  saving them as to-dos, set reminders and see progress when you reopen the meeting.
  Type `@` in chat to choose a project and add a to-do in one message.

## [0.55.0] — 2026-12-22

- **Switch coding helpers safely from your phone.** A choice goes to the selected
  agent by name and ID, even if the computer changes screens. Finish or stop
  Antigravity before switching into or out of Plan only.

- **Every agent says which AI model it runs on.** On the Code page, each agent in
  the list and each card on **Agents** names its model beside who does the work, for
  example *Sovra · Claude Haiku 5.5* or *Grok · Grok 4*, and a screen reader says it
  too. Sovra's own helper names the model its request really runs on, also after a
  restart. A model changed while it works is named once it takes hold at the next
  step. Another helper's model is named once that helper reports it. Nothing is
  shown when the model is not known yet.
- **A card's latest words are the agent's own.** The note about project settings
  that Code ignores no longer appears as the last thing an agent said on its card.
  The conversation still shows it.

- **See what each coding agent is working on.** Open **Details** on the Agents
  page to check its folder, permissions, model, first request, current step and
  changed files. A single new agent keeps the message box close by and offers
  two examples you can edit before sending.

- **Choose Projects in Code** to switch between folders, see all projects together
  or start a new one with the computer’s folder picker. Sovra checks before making
  a missing folder. Your other helpers keep working while you switch.
  **New agent** also distinguishes same-named folders such as north/shop and south/shop.
- Agents show clearer names, the model they use and a short explanation when
  they need your permission. You can still inspect the full step before deciding.
- Paired phones can tell apart projects with the same name and show which folder
  each helper is changing.

- **Choose Google Antigravity in Code.** Select it for a project or type
  `/coding-helper antigravity`. Sovra links to Google's setup guide if the
  helper is missing. Antigravity uses its own sign-in and permission rules.

- **Auto now runs every step without asking you.** In Auto, no coding helper
  (Sovra's own, Claude, Codex, Grok or OpenCode) shows an approval card any more,
  including after Sovra stopped in the middle of a step. Only your own Never-allow
  rules and a short list of steps that could wipe your computer or expose passwords
  are refused: deleting your home folder, the disk root or a system folder, reading
  or sending where passwords and keys are kept, and erasing a disk. The helper is
  told why, and the step reads "Not allowed: …" in the conversation. Picking Auto
  while a card is open answers it, so the waiting step runs. This changes
  what runs without your confirmation; see [Auto](docs/code-tab.md#four-steps) and
  [SECURITY.md](SECURITY.md#auto-mode-for-coding-agents).

- **Change the model, thinking and mode while an agent works.** Under **More**,
  **Model** and **How much it thinks** (and another helper's own choices, such as
  Grok's *Reasoning Effort*) are no longer greyed out while it works: a new choice is
  saved at once and takes hold when the current step ends, and the line under it
  says so (*Grok 4 Fast from its next step*). See
  [Change how it works while it works](docs/code-tab.md#change-how-it-works-while-it-works).
- **A mode picked while it works really applies.** The next step is judged by it, a
  step already waiting runs at once when the new mode allows it, another helper with
  modes of its own is told straight away, and **More** and the agent's card on
  **Agents** name the mode too.
- **Who does the coding says why it waits.** While the agent works, **More** says
  *Grok is working. You can switch when it finishes this step.* with a
  **Stop and switch** button, and every control there that cannot be used says why to
  a screen reader.

- **See where each coding agent works.** The list and panes show its branch, whether it
  uses its own copy, and unsaved changes in that folder. Open **More** for the full
  path and shared goal. **Bring into project** on the computer asks you to check the
  destination before adding the copy's changes. See [coding agents](docs/coding-agents.md).

- **Explore a project’s Git branches and worktrees.** Open **Git** in Code
  to see which folder and agents go with each branch. Search, filter and expand
  a branch for its latest commit and tracking information, or jump straight to
  a related agent. Refresh reads the local repository without switching branches.

- **Review and merge a finished feature in Code → Git.** See which branch
  will change, check the files and add optional instructions for yourself
  or a helper. Follow the progress on the computer or a paired phone.
  Pull remote updates separately when your branch can safely move forward.

- **Give a helper that already has a goal another one.** Typing
  `/goal <words>` for a helper that is working toward a goal now asks, right
  under the box (in its conversation or its pane on **Agents**): **Add to its
  current goal**, or **Start it as a separate goal** with a new helper beside
  it, set up the same way (the same model, thinking and language too). Either starts straight away; **Cancel** keeps your
  words. A goal that is met is replaced at once, and a message from the phone
  adds to the current goal and says so. See
  [Keep working toward a goal](docs/code-tab.md#keep-working-toward-a-goal).
- **A goal typed in a helper's pane empties its box once Sovra takes it**, as
  it does in the conversation, and `/goal` sent from the phone to a helper run
  by another company's tool is refused with the reason instead of being saved.

- **More reliable sign-in for coding helpers.** If a helper closes its terminal
  before reporting a failure, Sovra waits for the result before showing it as ready.

- **Coding helpers no longer stop halfway through writing a file.** A model that
  streamed a long file change (a Gemini model on OpenRouter, or a local Ollama model)
  was cut off with "The model stopped answering for 120 seconds" while it was still
  sending. Sovra now gives up only when the AI service sends nothing at all for
  2 minutes (10 minutes for a model on this computer), says so in plain words, and
  does not make you wait that long again by retrying; a step still unfinished after
  15 minutes is the only other limit. Chat and document reading keep their
  10-minute limit, so models that think for a long time still answer there. See
  [Code tab](docs/code-tab.md#long-sessions).

- **Code's More panel is simpler.** It now reads top to bottom as **How it works** (who
  does the coding, model, how much it thinks and a real **How much it asks** picker),
  **Saving your work** (**All saved** or how many files changed, **Save a checkpoint…**
  and **Try an idea on a new branch…**), **Advanced** (closed until you
  open it: helper style, language, instructions, show thinking, copy draft and branches)
  and, apart at the bottom, **Archive this agent** with what it does. The large empty
  gaps under Model and How much it thinks are gone, the model's first choice names the
  chat's model (**Same as chat (…)**), and Terminal and Review are only repeated there in
  a narrow window. See [the Code tab](docs/code-tab.md).

- **New agent** uses the selected project’s helper and permission setting. Choosing
  another folder starts with Sovra and Ask first, so Auto cannot follow you there
  from a different project. Checking available helpers keeps your choices intact.
- After switching projects, `/coding-helper` in chat asks you to open an agent
  in the selected project if the last conversation belongs to a different project.

- **Bring an agent's work in from a phone.** A paired phone sees which agents in their
  own copy have work to bring in, why the last try did not go in (a clash or unsaved
  project changes, with the files), and whether the copy is behind the project. It can
  press **Bring into project**, ask the agent to fit its work to the project or update
  its copy, and save the project's unsaved changes after confirming the same list the
  computer shows; the computer refuses any other list. Each agent's card on the phone
  says how the last try went, such as a bring-in that was undone and can be tried
  again ([Remote control](docs/remote-control.md#coding-agents)).
- **Phones see each agent's model and how much it thinks.** A message cut inside a
  code block no longer turns the rest of a phone's screen into code.

- **Prepare a project in Chat before starting it.** Ask Sovra to find a
  folder and research a public topic first. Check the suggested folder,
  sources and conversation context in Code, then choose when to start.

- **Code shows one project at a time.** The list at the left starts with your
  projects. Pick one and the list and the Agents page show only its agents; the
  other projects' agents keep working out of sight. A project where an agent needs
  you shows a small bell mark, and the bell's notification switches to that project
  and agent. New agents start in the project in front, a folder you open joins the
  list, and Code opens on the same project after a restart. See
  [Projects](docs/coding-agents.md#projects).

- **Previews never make an agent do extra work.** Sovra now builds an agent's
  preview itself from the files it saved. Agents are no longer asked to take
  pictures, so a preview never runs a command, touches a project file or adds a
  question in **Ask first**. Each agent keeps one **Preview of the result** in
  Artifacts, and saving the same result again adds a version instead of another
  entry, so Artifacts no longer fills up.
- **Clearer agent notifications.** Each bell item says which agent and which
  project, then what happened ("Cakes section in ux-bakery-site: needs your OK").
  A finished item shows one line instead of the whole reply, and the bell's
  number always goes up when something new arrives, even from an agent that
  already had an item.

## [0.54.0] — 2026-12-21

- **Groups use iroh-gossip 0.103.0.** Groups still send the same messages.

- **Install the phone app from Connections or Skills.** Chat checks for the official release, shows the link to scan on your phone, and guides you to pairing. Installation on a real phone is marked untested.

- **Connected helpers use rmcp 3.13.0.** Programs and built-in helpers that talk to Sovra still connect, list what they can do, and answer the same way.

- **Small library updates.** Compression, dates, the async runtime, and the WebAssembly checker move to their latest compatible fixes. Sovra works the same way.

- **Code colours stay the same with two-face 0.5.3.** Saved work still colours code the same way after the two-face 0.5.3 update.

- **Tests that write WebAssembly by hand use wat 1.264.0.** Only that test helper changed. Sovra works the same way.

## [0.53.2] — 2026-12-21

## [0.53.1] — 2026-12-21

- **Short windows keep the newest Code message in view.** Opening More shares the space above the message box with the conversation.

- **The Code conversation stays on its newest line.** It follows a reply while it is written,
  steps as they arrive and less room above it, and opens each project at its end. Scrolling
  up leaves you where you are reading; going back to the end follows again.
- **Output boxes show their newest lines.** A command's output and the training talk
  transcript now stay on the last lines instead of the first.
- **The Code terminal shows its prompt.** In a short window the last rows, where you type,
  were cut off below the panel. The panel now stays on them.
- **Scrolling inside a box no longer moves the chat.** Turning the wheel in a thinking box, an
  expanded terminal card or a command's output moves that box, so the conversation around it
  keeps following.
- **A long reply no longer disappears from the phone.** A reply with code blocks vanished from
  a paired phone once its beginning scrolled off the top of the computer's window, which is
  where the computer is while it follows the newest line. The phone now keeps the whole reply.

## [0.53.0] — 2026-12-21

- **Read the full Deep Research report in chat**, including on a paired phone. Earlier drafts stay with their turn. A chat with previous attachments can start a new web report.
- **Review WhatsApp and Telegram drafts on the computer or a paired phone.** Choose **Review again** after a review expires, then check the details before pressing **Send**.

## [0.52.0] — 2026-12-21

- **A file dropped straight after typing is taken.** Dragging a file in from another
  program right after pressing a key was ignored until the mouse moved. It now works
  in a project, in a chat and on the message box.

- **Every AI can answer from your files, including small ones on your own computer.**
  An AI that cannot use tools was given nothing from your connected folders or from a
  project's files and notes, so it answered as if they were not there. It now gets the
  passages that match your question, the same way other AIs do.

- Code tests now use their own Git ignore settings so personal rules for Python files cannot hide test fixtures.

- Desktop tests check the command-line response from a busy copy without leaving a recovery window open on macOS.

- **Projects can be used with the keyboard alone.** After creating or opening a project,
  closing a panel or removing something, Tab and Escape keep working: focus moves to
  the page when the control that was pressed is gone.
- **Add and Share say whether they are open.** A screen reader now hears whether the
  panel under each button is showing, as it already did for More.
- **Screen readers hear page titles and help text.** Every page now announces its title
  and its one-line description, and Projects announces its hints and explanations.
- **Screen readers hear where the keyboard landed.** After opening a project or closing a
  panel, a screen reader says "The project" and its name, or "Projects" on the list.
- **Screen readers hear messages in Projects.** A warning or confirmation is read out when it
  appears, without moving the cursor. Other pages are on the roadmap.
- **Typing carries on from the end.** Rename, Instructions and a suggested project name put the
  cursor after the words already there, not in front of them.

- **Projects keep the chats, files and notes for one thing together.** Open
  **Projects**, type a name and start a chat. Add files, folders, notes or a chat you
  already had, or drag them onto the page. Every chat in the project can use them, and a
  switch above the message box turns each one on or off. What is said in a project is
  not used in your other chats. Deleting a project puts its chats away with it, and
  **Recently deleted** brings everything back. Type `/projects` in a chat to open the page.
  See [Projects](docs/projects.md).
- **Share a project with your group.** Press **Share** in a project, tick the saved work
  and chats they may read, look at the exact text, then send it. Anything switched off stays with you. Others press **Add to my
  projects**, and **Get it** when you share a newer version. Files stay on your computer;
  only their names are sent.
- **Adding a folder while another is being read no longer fails.** Sovra could report
  "database is locked" and leave the folder unread. It now waits for its turn.
- **Search skills by the words on their cards.** Typing part of a skill's title on the
  **Skills** page now finds it.

- **Desktop builds pass the unused-field check on macOS.** The Code page uses named stop modes so the Linux process controls also compile cleanly on other systems.

## [0.51.1] — 2026-12-21

- **Hold Ctrl and roll the mouse wheel** up to make Sovra larger or down
  to make it smaller. Sovra remembers the size. To zoom just the memory
  graph, use Alt and the wheel or its + and − buttons.

## [0.51.0] — 2026-12-21

- **Explore skills in Chat.** Type `group` to see your Sovra groups and what
  you can do with them, or choose **Help & examples** on any skill. Pick an
  example to edit before sending. Paired phones can show the same guide.
- **Find everyday tasks faster in Groups.** Open instructions when you need
  them and try a note or question from an example. Each group keeps its own
  unfinished note, recipient, question and invitation while you switch.

## [0.50.2] — 2026-12-21

- **Chat retries when the connection drops.** If the AI service disconnects before
  replying, Sovra retries that step with the results it already has. You’ll see
  **Reconnecting…** if the interruption comes after work has appeared. You can still press **Stop**. A slow phone link also gets more
  time to receive the desktop’s reply.

## [0.50.1] — 2026-12-21

- **Find pages in short windows.** When the tour or larger text leaves little
  room, scroll the sidebar to reach pages, conversations and your profile.
  Team cards and the question field in My AIs now fit narrower columns.

## [0.50.0] — 2026-12-21

- **Work that can't go into the project yet says why, and what to do.** When two
  agents in their own copies changed the same lines, the agent's card names the files
  and the other agent, and **Ask agent 2 to fit its work to the project** sends it a
  request written by Sovra; once it is done, **Bring into project** is offered again.
  Unsaved changes in the project folder that are in the way are named, and **Save
  these changes…** saves exactly those files after asking. A bring-in that stops part
  way is undone at once, and one Sovra was closed during is undone next time, and the
  card says so. Files the project keeps only on this computer are never replaced by an
  agent's work, files you staged are named when they are in the way, only the agent
  that made a clashing change is named, and Git's own messages stay in the log. See
  [When work can't go in yet](docs/coding-agents.md#when-work-cant-go-in-yet).
- **Update an agent's copy from the project.** Once other work is in the project, the
  agents still in their own copies offer **Update this copy from the project**, so one
  agent sees what another finished. Both are skills: `/bring-in 2` and `/update-copy 2`.
- **A phone can send a waiting message now.** Each agent on a phone says how many
  messages wait for it and how many are held, shows the next one in full, and can send
  exactly that message at once ([Remote control](docs/remote-control.md#coding-agents)).
- **Plainer words.** The Code list's search box is **Find an agent or project**;
  **Remove its own copy…** replaces **Remove worktree…** and says what it keeps; and
  the message when Sovra holds as many agents as it can says that nothing was lost.

- Code: a command an agent runs in a folder that does not exist now says so, and tells the agent to leave the folder empty to run in its own working folder, instead of failing with "Could not start zsh: No such file or directory".

- Code: the agent panes on the Agents page now show what an agent writes the way its conversation does, with headings, lists, bold, tables and code, instead of the raw `###`, `**` and `|` symbols. Steps and commands stay exactly as written.

## [0.49.0] — 2026-12-21

- **Several coding agents can share one overall goal.** New agent has an optional
  **Overall goal** box that stays filled while you press **Start and add another**.
  An agent started under a goal is told it, with who else is working toward it,
  and keeps it after Sovra restarts. The Agents page and the list put each goal's
  agents under the goal as a heading; the agents that need you stay at the top of
  the list. See
  [One goal for several agents](docs/coding-agents.md#one-goal-for-several-agents).
- **One message can go to several agents at once.** **Message several agents…** on
  the Agents page, Ctrl+Shift+B (Cmd+Shift+B on a Mac), or `/tell-agents` and its
  Skills card opens a list of the project's agents with a tick box each, under
  their goals. Nobody is ticked for you: **Everyone on this goal** and **Everyone
  working in this project** tick a group in one press, and **Send to 3 agents**
  says how many get it. Every row says what happens to that agent: it reads the
  message now, reads it when its step ends, gets it as its next request once it
  has finished what it is doing (Claude, Codex, Grok and OpenCode), or is started
  again. A ticked agent that does not ask before changing files says so beside it.
  A line above **Send** says how many agents that are not working would start,
  that this uses their AI service and may cost money, and how many read it only
  later. Only plain words are sent: a `/` or `!` command is refused with the
  reason. What is typed in each agent's own box stays there. Afterwards the panel
  says who got it. Each agent's own asking mode still decides what it may do.
- **An agent's pane says which files it is changing right now**, and names the
  other agent when one is changing the same file in the same folder.
- **Sovra's own helper no longer overwrites a file another agent is changing.**
  In a shared folder the change is refused and the helper is told who has the
  file. A command the helper runs is not checked. Claude, Codex, Grok and OpenCode can only be warned, because they write
  their files themselves.
- **Agents remember each other after a restart.** Work in an agent's own copy that
  is not in the project yet is looked up when Sovra starts, so the other agents are
  still told about it and the "also changed" warning stays.
- **Sovra's own helper is told during a long request when another agent starts**
  on its project. Other helpers learn of it with their next request.
- **Phones get each agent's overall goal and how many files it is changing now**
  in the agents answer (`feature`, `changing_now`). Older apps ignore both.

## [0.48.0] — 2026-12-21

- **A terminal pane uses the height of its pane.** On the Agents page a terminal is
  now as tall as the panes beside it and shows as many lines as fit, never fewer
  than twenty. Programs are told the new size, so a log, `less` or an editor fills
  it. Shift+Page Up and Down move by what the pane shows.

## [0.47.0] — 2026-12-20

- **The window's title says how many agents wait for you.** While a coding agent
  needs an answer, or was interrupted and not yet carried on, the title leads with
  the number, as in `(2) Chat — Sovra`. It shows in the taskbar, in Alt-Tab and on a
  tiling window manager's tab, so you can work in another window and still see it.
- **A button goes to the agent that needs you.** While someone waits, the Agents
  page shows **Go to the one that needs you** beside **New agent**. It does what
  Ctrl+Shift+U does, so the keyboard shortcut is no longer the only way. Both now
  also stop at an agent that was interrupted and not yet carried on.

## [0.46.0] — 2026-12-20

- **A brand-new project can give each agent its own copy.** In a folder with no
  saved history, Sovra asks once, with the number of files, before it saves a
  starting point; after that every agent can work in its own copy. It refuses in
  plain words, and says what to do, for a folder inside another project, a folder
  that holds other projects, a home, Desktop, Documents or settings folder, or more
  than 20,000 files or 1 GB. Files that look private (`.env`, keys) are left out
  and counted in the question, your own signing and hooks cannot stop the save, and
  a save that fails is undone. See
  [A starting point for a new project](docs/coding-agents.md#a-starting-point-for-a-new-project).
- **Sign in to Claude, Codex, Grok or OpenCode without a chat model.** Sovra uses the
  helper's own sign-in, or runs the tool's own login command in Code's terminal, and
  never sees your password. Each helper is known as ready, needing sign-in or not on
  this computer on New agent, with one Install, Set up or Sign in button each. The
  same Sign in button stands above an agent whose request failed for sign-in, which
  no longer sends you to Plugins. `/coding-helper sign in Claude` opens it too.
  A sign-in that waits can be stopped with **Stop signing in**, waits five minutes
  at most, says so when the tool's login ended without signing you in, and is not
  undone by the routine check of the helpers. A helper you just installed reads
  *Needs sign-in*, not *Ready*, until somebody is signed in.
  See [Signing in to a helper](docs/coding-agents.md#signing-in-to-a-helper).
- **Phones can tell a closed window from revoked access.** The refusal for a request
  that needs Sovra's window now carries `detail.window_closed`; project rows gain
  `can_copy`, and helpers that are not ready are listed in `helpers_to_set_up` instead
  of `helpers`. See [Remote control](docs/remote-control.md).
- **Plainer words when a copy cannot be made.** The messages no longer quote Git, and
  the limit on saved agents says to archive one first.
- **New agent says why Start is not available.** One line under Start names what is
  missing once you have typed or pressed Enter. A second agent in a busy folder that
  cannot be copied is asked about ("Another agent is working here. Start anyway, or
  wait?") instead of remarked on, and "Another folder…" opens the folder chooser at
  the first press. A question about a start comes to you on New agent when you
  have gone to another page of Code, and a second question waits for the first
  instead of replacing it.

## [0.45.1] — 2026-12-20

- **Each agent's conversation keeps its own reading place.** Opening another agent
  showed its conversation scrolled to wherever the previous one had been, and
  coming back lost the place you had read to. Now a conversation opens at its
  newest line the first time, and each one is where you left it when you return.
- **A long conversation opens at its newest line.** A saved conversation could open
  part-way down, and a step waiting for your answer could arrive below the window,
  because its text was laid out a moment after it arrived. A reader at the end now
  stays at the end; scrolling up, however little, leaves you where you are.

## [0.45.0] — 2026-12-20

- **Every agent is told who else is working on the project, with every request.**
  Each agent now gets a short note about the others: their number and name, which
  program they are, what each was first asked to do, its plan, its latest
  conclusion, the files it changed and whether it works in the same folder or its
  own copy, with a line saying what is new since that agent's last step. Before,
  an agent that started alone was told nothing, and the others only learned that a
  `list_agents` tool existed. `list_agents` now answers with the same fuller
  description. Each agent is named with its state every time; the lines under
  its name are repeated only when they change, and when there is much to say
  each description is shortened so that up to 6 agents are always named. See [Many coding agents](docs/coding-agents.md#what-agents-know-about-each-other).
- **Sovra's own helper is told too.** Agents on OpenRouter and local models get the
  same note; before, they were told nothing about the other agents.
- **A program without Sovra's tools is no longer told to call them.** Sovra now goes
  by whether Claude, Codex, Grok or OpenCode took its tool server, not whether it
  was offered. One that did not take it still gets the list of agents as text.
- **Other agents' words are marked as information.** What another agent wrote is
  cut to length, put on one line, cleaned of control and hidden characters, put
  in quotation marks (file and branch names too), and labelled as not an
  instruction, not from you and not permission.
- **An agent no longer hangs after its helper's program ends.** When the program
  behind a Claude, Codex, Grok or OpenCode agent crashed or was closed, the next
  message to that agent showed it working for ever, or answered that it was still
  stopping. Now the next message starts the program again and reopens its saved
  conversation, and a request to a program that is gone fails at once with a reason.
- **A picture or file for another helper is refused, not dropped.** A message with
  something attached for a Claude, Codex, Grok or OpenCode agent used to be sent
  without it, and nothing said so. Sovra cannot pass attachments to those helpers
  yet, so it now says so before sending (also for a typed `/command`, **Run** and
  **Deploy**) and keeps what you attached and the message as that agent's saved
  draft. The Code page's box keeps the words and the attachment after such a
  refusal, so you can take the attachment off and send again.

- **Carry on after Sovra stopped.** An agent that was working when Sovra quit, crashed
  or was ended shows a note when you open Sovra again: what it was asked, which steps
  may or may not have finished and which did not run. **Carry on** sends it back to
  work, checking its last steps first and, when a step may already have happened,
  asking before every change; **Leave it**
  keeps the conversation and stops the offer. **Carry on all** on the Agents page
  carries on the agents that stopped between steps, and `/carry-on` (or **Carry on
  interrupted work** on the Skills page) does the same from chat. On Linux, a program
  the earlier run left going is named, with **Stop it and carry on** and **Stop it**. See
  [Carry on after Sovra stopped](docs/coding-agents.md#carry-on-after-sovra-stopped).
- **The mark beside Code also counts interrupted agents.** After Sovra stopped
  unexpectedly, you see from any page that an agent is waiting for Carry on or Leave it.

- **Shortcuts that do something work in Code's own message box.** `/new-agent fix
  the login`, `/coding-agents`, `/keep-working`, `/carry-on` and every other Sovra
  shortcut that performs an action used to be sent to the agent as text when typed
  in Code. They now do the same thing as from chat or the Skills page, with the same
  checks. A project's own command files, Code's commands and the helper's own
  `/commands` work as before, and what you were writing in chat is left alone.
- **Carry on does not send what is attached now.** A picture or file put in the box
  after an agent was interrupted went along with **Carry on** when the helper was
  Sovra's own. Carry on now sends the interrupted request as it was, and the
  attachment stays above the box for your next message.

- **Coding agents are saved while they work.** If Sovra or the computer stops in the
  middle of a request, the request, the steps that can change something, the messages
  you had queued and the reply up to the last save are there when you open Sovra again.
  Each step says what is known: one that had begun may or may not have finished, and one
  still waiting for your OK did not run. Nothing starts by itself.
- **Nothing repeats unasked after Sovra stops in the middle of a request.** The agent's
  next request, however it is sent, is told what it was doing and which steps may
  already have happened. When a step may already have happened, every change in it asks
  first, even ones saved with **Always allow**. Claude, Codex, Grok and OpenCode are put
  in their asking mode, or the request is not sent; Claude and OpenCode are not sent it
  either while their own settings allow a step without asking. Sovra says when one of
  them could not reopen its conversation.
- **Programs left going are named (Linux).** Sovra marks what it starts for an agent,
  finds what a run that ended suddenly left going, and tells the agent. It never stops
  them by itself.

- **`sovra --stop-agents` no longer says Sovra is still running when it has just stopped.**
  On a busy computer, Sovra could end before it had answered the request to stop.

## [0.44.0] — 2026-12-20

- **Development mode can drag.** The built-in test server has a `sovra_drag` tool
  that presses, moves and releases inside one control, so text selection and
  draggable edges can be tested in the running app. It is not available from a
  phone or inside a plugin page.

- **Copy text out of the terminal.** Press and drag over text in Code's terminal
  to select it, then press the **Copy** button that appears beside it, or
  Ctrl+Shift+C (⌘C on a Mac). Plain Ctrl+C still stops the program.

## [0.43.0] — 2026-12-20

- **Your own terminals stand beside the agents.** On the Agents page, **Terminal**
  at the foot of an agent's pane opens your own command line in that agent's
  folder as a pane of its own, so a server, a log or a test run is in view while
  the agents work. Several can be open at once and each takes its own typing.

## [0.42.0] — 2026-12-20

- **Open Code's Terminal from Skills or with `/code-terminal`.** The new card
  **Type commands in your project yourself** opens the terminal of the agent you
  have open; with no project open it says to open one first.
- **The terminal's keyboard is complete.** Function keys (F1 to F12) and Insert
  reach the program, arrow keys work in editors and pagers such as vim and less,
  and Ctrl+Shift+V pastes on Linux and Windows.
- **Pasting is safer.** A program that supports it receives pasted text as one
  paste, so a pasted block of lines is not run line by line.

## [0.41.0] — 2026-12-20

- **Close Sovra and your agents carry on.** Closing the window while something is running
  asks once, then keeps agents, terminals, training and phone access going. Open Sovra
  again to find the same window, with your unsent words. With nothing running, closing
  still quits. A crash, an update, or signing out of the computer, restarting it or
  turning it off still stops agents. See [Close the window and agents carry on](docs/coding-agents.md#close-the-window-and-agents-carry-on).
- **Your computer tells you when an agent needs you, even with the window closed.** Click
  the notice to open that agent. Nothing can be allowed from a notice.
- **See what is running and stop it in one place.** **Settings → When you close Sovra**
  (or `/keep-working`) lists it and has **Stop everything and quit**.
- **Quitting and updating ask before they stop work.** Both list what will stop, every
  time, and Sovra saves before it ends.
- **A Sovra that does not answer no longer leaves you with nothing.** Starting Sovra again
  then offers **Try again** or **Stop it and open Sovra**.

- **Opening Sovra twice shows the window you already have.** A second launch on the
  same saved work brings the running window forward instead of starting a second copy
  that could not open your chats or coding work.
- **Ask or stop Sovra from a terminal.** `sovra --status` prints one line about what is
  running, and `sovra --stop-agents` lists what will stop, asks, saves and quits.
- **Sovra saves before it ends when the computer asks it to stop.** On Linux and macOS,
  ending Sovra with Ctrl-C or from a service manager now saves first, and closing the
  terminal that started it no longer ends it.
- **`cargo xtask dev` says when the earlier build is still running.** It shows that window;
  `cargo xtask dev --replace` stops it in order and starts the new build.
- **Quitting no longer waits a minute for a computer that has gone.** Sovra used to finish
  asking a group member for training work before it closed, even when that computer was off.

- **A phone on the same network finds the computer again after phone access restarts.**
  Sovra sometimes came back without the IPv6 port the phone had saved, when the computer
  had not let go of it yet. It now waits for it.

## [0.40.0] — 2026-12-20

- **More than one terminal for an agent.** The **+** in Code's Terminal opens another
  shell in the same folder, up to four for each agent, with numbered buttons to
  switch between them. Each keeps running while another shows.
- **The terminal fits its box.** It is as wide as the space it has, and is told when
  the window or text size changes, so long lines no longer run off the side.
- **A closed terminal stays closed.** Ending a terminal could, rarely, leave it on
  the page as "ended".

## [0.39.1] — 2026-12-20

- **A coding step an open model writes as text now runs.** Some models, such as
  Qwen 3 Coder on Ollama, sometimes write out a step instead of making it. Nothing
  ran, and the agent said it had finished. Sovra's own coding helper now reads that
  as the step it is, with the same permission rules and the same question to you
  first. A step that was cut off part-way, or that is only quoted in an answer, stays
  text.
- **Sovra keeps all of what an agent asks to do.** A long command from Claude, Codex,
  Grok or OpenCode was cut after 240 characters, even in the question that asks you
  to allow it. The question now carries every line, on the Agents page, in the open
  conversation and on your phone, and for a connected service what would be sent. If
  something is longer than 64 KiB it begins by saying how much is missing. In the open
  conversation a long one can be read to its end with the keyboard, and Sovra says
  when there is more below.
- **Nothing hides in what you are asked to allow.** Invisible characters, and ones that
  make text read in another order, are written out so you can see them. Sovra says when a
  change has longer lines than it shows, and a phone says when a step changes files it
  does not show.
- **See a file change before you allow it.** On the Agents page a step such as "Write
  test_shop.py" now shows the change itself above **Allow**. The list at the left
  answers only what it can show in full; for the rest, **See what it asks** takes you
  to it.
- **An agent that waits says so once.** Its pane no longer repeats the same command
  above the question.
- **Agents no longer say "just now" after a restart.** The Agents page shows when an
  agent really last did something, kept across restarts, and says nothing when Sovra
  does not know.
- **The note about unused project settings appears once.** It was added to the
  conversation again with every message, on the computer and on phones.
- **Phones are told each agent's number,** so a phone can show the same numbers as the
  Agents page.
- **Bring into project leaves throwaway files behind.** Two agents that had each run
  Python could not both be brought in: their `__pycache__` files always conflicted, and
  the first one's ended up in the project. Such leftovers now stay in the agent's copy,
  and no longer stop you removing it.

## [0.39.0] — 2026-12-20

- **Code's Terminal shows colours and lets you look back.** Programs appear in
  their own colours, readable in both themes. The terminal keeps the last 2,000
  lines: use the mouse wheel or Shift+Page Up and Shift+Page Down to read earlier
  output, and **Back to newest** or any key to return.

## [0.38.0] — 2026-12-20

- **Switch computers on your phone.** Give each computer a name when pairing, then switch between Work and Personal in phone Settings without scanning again. On a Mac, a phone can reconnect over a private IPv6 connection when switching back. Sovra also tries the same phone connection ports after a restart, so a phone can reconnect without internet access.

## [0.37.1] — 2026-12-20

- **Find the GitHub bug form from Sovra.** The report button tells you to check
  your browser, and **Copy report link** lets you open the form yourself.

## [0.37.0] — 2026-12-20

- **Watch every coding agent work, side by side.** Code's **Agents** page now shows
  a live pane for each agent instead of a status card: what it is writing and doing
  as it happens, the whole step or question it waits for with **Allow** and
  **Don't allow**, and its own message box, so you can answer or redirect any agent
  without opening it. Four panes fit across a wide monitor and two in a 1280-pixel
  window; a small window folds them into a list with one open. After a restart the
  panes fill from the saved conversations. See
  [Many coding agents at once](docs/coding-agents.md#the-agents-page).
- **Each agent keeps its own number.** Panes stay in number order, and the first
  nine never change places when an agent starts working or needs you; a later
  agent joins while something is happening to it. Ctrl+1 to 9 (⌘ on a Mac) goes to that agent,
  Ctrl+Shift+] and [ to the next and previous, Ctrl+Shift+U to the next one that
  needs you, Enter opens it and Esc comes back. Up, Down, Page Up and Page Down
  scroll a long waiting step in the pane that has the keyboard. The list at the left shows the
  numbers too, and names who is doing the work.
- **Changed:** on the list and the Agents page the button to refuse a step now reads
  **Don't allow** instead of Decline. Dev servers and logs still need a terminal
  outside Sovra, and agents still stop when Sovra closes;
  [the guide lists what the page does not replace](docs/coding-agents.md#what-still-needs-a-terminal).
- **Fixed:** a message you sent from Code no longer comes back in the message box
  after Sovra restarts. A hint such as "Open this agent to use that command" no
  longer shows a **Retry** button, and a pane shows a repeated Sovra notice once.

- **Every page that runs someone else's code says it is sealed in.** A plugin's
  workspace and a screen made from a description now show **Sealed box** in their
  toolbar, with the same shield as the Plugins page. Point at it to read what the
  page cannot reach; press it for the plain-words guide. A screen's **Allow** card
  starts with the same words. See
  [What a workspace can reach](docs/plugin-workspaces.md#what-a-workspace-can-reach).
- **A plugin's toolbar keeps to one row in a narrow window too.** As well as in a
  short window, a narrow pane now shows **Back**, **Reopen** and the shield on one
  row, and leaves out the page's name where only a few letters of it would fit.

## [0.36.0] — 2026-12-20

- **Report a Sovra crash in one click.** Open a prefilled GitHub draft from the crash notice, or choose automatic reporting through your connected GitHub account.

## [0.35.3] — 2026-12-19

- **The bell stays in view with large text.** In a narrow window the "Phone control
  on" and "Development mode" buttons shorten, so they no longer push the bell out.

## [0.35.2] — 2026-12-19

- **Plugin pages keep their room with large text.** In a small window with large
  text, the bar above a plugin page stays on one row instead of wrapping over it.

## [0.35.1] — 2026-12-19

- **Code keeps room for the conversation at large text sizes.** The edge you drag
  to resize the message box now sits on the box's top border instead of taking a
  row of its own.
- **Plugin workspaces stay inside the window at large text sizes.** When the
  toolbar wraps, the "Opening…" line and copy notices shrink instead of pushing
  the page below the window.

- **Every My AIs control works from a paired phone.** Each picker on My AIs now says
  what it is set to, and while one is open its choices are named, so the Sovra phone
  apps list them to tap. Headings, explanations, the question tester and the controls
  below the window's edge reach the phone too. See
  [My AIs on a phone](docs/remote-control.md#my-ais-on-a-phone).

## [0.35.0] — 2026-12-19

- **Paste or drag attachments into chat.** Paste a copied picture or file, or
  drag files onto the message box. Review the attachments above your draft
  before sending.

## [0.34.2] — 2026-12-19

- When a new agent can't get its own copy of the project, the reason is said once, in plain words, with what to do next. Before, it appeared twice and included Git's progress lines.

## [0.34.1] — 2026-12-19

- **Bring into project** no longer undoes a merge of your own. If the project has a merge you haven't finished, Sovra says so and changes nothing.
- A copy whose files are still in conflict is no longer brought in with the conflict marks in it. Sovra names the files and asks you to let the agent settle them first.
- Only one git action runs in a project at a time, so two copies brought in together can't trip over each other.
- A message from one agent to a busy Sovra helper now waits for the end of its turn. Before, the helper read it as if you had sent it.
- After you open **Agents** or an agent from the keyboard, the Code shortcuts keep working. Before, Ctrl+Shift+N did nothing until you clicked somewhere in Code.
- When an agent can't start, only its own request comes back in the **New agent** box. Before, a failed earlier start could hand back the words of one that was running, so it was easy to send it twice.
- **Bring into project** stops being offered once Sovra has said there is nothing new to bring in.
- On a computer with an old Git, own copies say "Update Git to version 2.38 or newer" in place of Git's usage text.
- Paired phones and the bell are told about agents only when a card changed, not on every line an agent prints. Code stays quicker while agents are busy.
- When **Bring into project** is refused, the reason is shown beside the button, on the card and under the conversation. Before, it was only under **More**, so the button seemed to do nothing.
- Code shortcuts such as **New agent** keep working after **Terminal**, **Files**, **Review** or **More** is closed. Before, closing the terminal took the keyboard with it.
- Code shortcuts work as soon as Code opens from the sidebar or a notification. Before, you had to click inside Code first.

## [0.34.0] — 2026-12-18

- **The local check fits on a nearly full disk.** `cargo xtask ci` now builds
  without the incremental cache and without debug info for Sovra's own crates,
  aiming for under 10 GB of disk. Every lint and check still runs, and the run
  ends by saying how much disk it used. `cargo xtask ci --full` is the complete
  gate as before. See [Development](docs/development.md#lean-gate-and---full).

- **The local check runs faster and needs far less disk.** `sovra-core`,
  `sovra-runtime`, `sovra-ui` and `sovra-app` now build one integration-test
  program each instead of one per test file (46 programs of 80–220 MB, each
  linking the whole app). `cargo xtask ci` and CI no longer link the example
  programs either; Clippy still checks they compile. A new
  `cargo xtask check-tests` gate fails when a test file is left out of its
  crate's `tests/integration.rs`. See [Development](docs/development.md#one-test-binary-per-crate).

- **A paired phone can allow a command the chat is waiting on.** The phone shows
  the same Allow once, Always allow and Don't allow choices as the computer, and
  the command continues instead of waiting until the approval time runs out.

## [0.33.0] — 2026-12-18

- **Plugin pages fill their own space and stay inside it.** On large or high-resolution monitors a plugin's page could be drawn too small, in the wrong place and on top of the menu. It now fits the space below its toolbar on every display scale, follows the app's text size, and opens without a white flash. Nothing in Sovra hides behind it any more, including the notification list.
- **Leaving a plugin page only asks when something is unsaved.** **Back to Plugins** and **Reopen** work at once when the page has saved everything. **Save a copy** now sits in the same toolbar.
- **Plugin pages open reliably on Linux.** Opening one could fail with a message about the computer's webview even when everything needed was installed.
- **Drop-down lists and tick boxes in plugin pages match Sovra's colours and text size** instead of the desktop's.
- **The menu drawer closes when you press beside it** in a small window.

- **Describe a screen and Sovra builds it.** Type `/build-ui` and say what you want to see, such as
  a board of your open court cases. It opens beside the chat with live information from your
  connected services. Keep it or throw it away, change it by pointing at a part or asking in chat,
  and undo. The code stays out of the way unless you ask for it. See [Screens](docs/screens.md).
- **Screens look designed and fit what you want.** Sovra looks at good designs on the web, asks a few
  questions you answer by pressing, and offers next steps as buttons. Choose from four looks. Screens
  can use charts, calendars, icons and fonts from the web; Sovra downloads and checks them, so the
  screen itself still has no internet.
- **Make a screen full size** and work with it by clicking. Lists of your own things get Add,
  Change, Remove, tick and search buttons that work every time. A button that cannot do what it
  says is caught while the screen is made, and a press that fails says so instead of doing nothing.
- **Asking for a change to an open screen changes it**, without the questions again.
- **`/build-ui` works on the Code page too**, and a paired phone gets a screen's questions as text.
- **Words in curly brackets in a skill no longer stop a chat reply.**
- **A screen asks before it changes anything.** It has no internet access, shows nothing from a
  service until you allow it, and names what will be sent before each change.
- **Raw answers from connected services are folded away in chat.** Press **See the information it
  sent** to read one.

## [0.32.0] — 2026-12-17

- **The Chrome plugin works after one click.** Sovra opened Chrome on a blank
  page and waited until it timed out, because Chrome forgets the helper when it
  closes and the helper only connected after a button in a hidden panel was
  pressed. Sovra now adds the helper at every launch, connects by itself, and
  says **Ready** only when Chrome has connected. It opens the window again when
  you closed it, and reconnects after Sovra restarts.
- **Sovra reads the page it opens.** Opening a site, choosing a link or searching
  returns the words, links and boxes of the page that follows. Plain names such
  as `en.wikipedia.org` open, a search or link named in the request is used
  without further prompting, and "now click the first one" goes on with the open
  page. A connection that drops for a moment no longer ends the task.
- **Linux can add Google Chrome too.** When Chrome is missing, Install Chrome
  adds Google's package after the desktop asks for your password. The plugin no
  longer needs Python.
- **The website example on Skills works as written.** It now names a real site.

## [0.31.0] — 2026-12-17

- From a paired phone you can choose a folder on your computer, like in a file explorer, to open a project you already have or to start a new one there. Needs the updated phone app.
- When a coding agent stops because its account ran out of credit, Sovra says so and what to do, instead of "Internal error". Other failures show the reason the agent gave.
- The guides describe local testing only; GitHub is no longer mentioned as a way to test.

## [0.30.0] — 2026-12-17

- Team chats use their conversation topic in history. Older team chats saved under “My team” show a title from their first message.

- Team chats give OpenRouter time to retry a dropped connection, limit simultaneous requests, and keep completed replies when a helper fails to answer.
- Paired phones show team, research, and other live chat progress cards, with names and roles on team replies.

## [0.29.1] — 2026-12-17

- **Disconnect a phone in one tap.** Choose Disconnect on either device to remove the pairing. Disconnecting the last phone also turns off phone control.

## [0.29.0] — 2026-12-17

- **Set up a database on this computer in one click.** Open Connections → Storage
  to start SQLite or MySQL and turn on its chat tools automatically. Ask Sovra
  to find, save, edit, archive or restore records from the Skills page or chat.

## [0.28.2] — 2026-12-17

- **See the current source version at a glance.** The README badge is updated to match the 0.28.2 source version.

## [0.28.1] — 2026-12-17

- **Read how the plugin sandbox works.** The [WebAssembly sandbox guide](docs/wasm-plugin-sandbox.md)
  explains what plugin tools can access, how interactive pages call them, and what happens when a tool reaches a limit.

## [0.28.0] — 2026-12-17

- **Build and launch Sovra locally.** Fixed the source build after the voice
  controls changed. `just dev` reports build and launch failures separately and
  accepts `--second` for a second window. `just build` and the Mac, Linux and
  Windows build recipes print the path to the executable.

## [0.27.0] — 2026-12-17

- **Maintainers can record and push a source version with one command.**
  `cargo xtask ship` runs the local checks, updates the version and pushes it to
  `main`. The paused Mac packaging workflow is configured for a self-hosted runner.

## [0.26.0] — 2026-12-17

- **Run many coding agents at once from one page.** Code now opens on **Agents**: every Claude, Codex, Grok, OpenCode and Sovra agent in one list, grouped by what needs you, what finished and what is still working. Allow a step or answer a question right in the list. `/coding-agents` opens it, and the count beside Code says how many are waiting.
- **New agent** asks one question, "What should it do?", and starts; `/new-agent` does the same. When another agent is already busy in that project, the new one gets its own copy (a Git worktree and branch), so they never overwrite each other. **Bring into project**, on the agent's card and under its conversation, merges a finished copy back. You are told when two agents changed the same files.
- Agents on the same project can see each other and send short messages, whichever program they run on. Messages are labelled as coming from another agent, never count as your approval, and are limited so agents cannot keep each other busy without you.
- Sovra notifies you when an agent needs your OK, has a question, finishes or gets stuck. Clicking the notification opens that agent.
- A paired phone can read the same list of agents and answer, message, stop or start them.
- The message box in Code can be resized: drag its top edge, or focus the edge and use the arrow keys. Double-click it to go back to automatic.
- **More** opens beside the conversation instead of pushing it down, and is split into plain sections.
- The conversation is the main part of the page until you open a file; Files, Terminal and Review come when you ask for them.

## [0.25.0] — 2026-12-17

- **Read pasted text aloud with Say.** Add it from GitHub, a local folder or its
  catalog, then use `/say` in chat. The first reading sets up Voice if needed.
  Use `/say-settings` to choose the voice and playback speed. Development MCP
  can reach the reading controls when the panel opens above the chat composer.

## [0.24.2] — 2026-12-17

- **Plugin pages fill their own space and stay inside it.** On large or high-resolution monitors a plugin's page could be drawn too small, in the wrong place and on top of the menu. It now fits the space below its toolbar on every display scale, follows the app's text size, and opens without a white flash. Nothing in Sovra hides behind it any more, including the notification list.
- **Leaving a plugin page only asks when something is unsaved.** **Back to Plugins** and **Reopen** work at once when the page has saved everything. **Save a copy** now sits in the same toolbar.
- **Plugin pages open reliably on Linux.** Opening one could fail with a message about the computer's webview even when everything needed was installed.
- **Drop-down lists and tick boxes in plugin pages match Sovra's colours and text size** instead of the desktop's.
- **The menu drawer closes when you press beside it** in a small window.

## [0.24.1] — 2026-12-17

- **Sign in with Google from the welcome screen.** Choose **Continue with Google** as an alternative to the local account form. Reopen the Google page or copy its link if needed. Sovra brings your workspace forward when sign-in succeeds. Connections shows your Google account and lets you choose which services to allow.

## [0.24.0] — 2026-12-17

- **Build Sovra with one command on Mac, Windows or Linux.** Installers are not
  published right now, so the README and [Getting started](docs/getting-started.md#build-from-source)
  give one command per computer. It installs what is missing, downloads the
  source, builds Sovra and says where the app is. Run it again to update. The
  README states the version the source builds.

## [0.23.1] — 2026-12-17

- **The Plugins safety note fits small windows and large text.** In a narrow
  window, or at large text sizes, the note says "Plugin code runs in a sealed box."
  with **How it works** underneath, so neither the sentence nor the button is cut
  off. Wider windows keep the full sentence beside **How the sealed box works**.

## [0.23.0] — 2026-12-16

- **Models keeps the next step in view in a small window.** In a narrow window the
  header's **Take a tour**, **API keys** and **Browse all models** buttons are a
  size smaller, so they no longer push **Use this model** or **Go to chat** below
  the visible page.

- **Take pictures and dictate in phone chat.** The phone’s plus menu offers the camera, photo library and desktop chat options. The microphone adds words you can edit before sending. Photos that need a picture model open the picker, where selecting a compatible model by name returns to the chat. Pictures use the current chat model when it supports image input. The model picker shows which source is selected. Sent photos and documents stay on their message and open on the paired phone.

## [0.22.0] — 2026-12-16

- **One click installs the Chrome plugin.** On Plugins, or with
  `/install-chrome-plugin`, Sovra installs Google Chrome if it is missing,
  loads helper 0.2.0, and writes the connection. The Chrome window stays open
  with that helper. There is nothing else to choose or turn on.

## [0.21.0] — 2026-12-16

- **Sovra can find patterns in what you have already done.** Open Knowledge
  and choose Look at what happened, or open Skills and choose Find patterns in
  what you have done, or type `/find-patterns`. Sovra shows steps that often
  happen together, steps that follow, groups, a step that fails more than the
  rest, a step that keeps happening or has changed or looks out of date, and
  the usual flow. This stays on this computer for the current run. It does not
  teach a model or send the history away. A plugin can ask about its own
  allowed activity, including one whose tools run in the sealed box, and
  receives only the measures and status, not someone else's records.
- **A helper from those patterns waits for you.** Add this helper, or
  `/confirm-helper`, is the only way to add it. `/try-first` names the helper
  that has succeeded more often. `/what-to-teach` says whether material already
  saved on this computer is ready to teach, needs more care, or is out of date.
  None of these start teaching or send anything off this computer.

## [0.20.1] — 2026-12-15

- **Find API keys in Models.** Choose a provider under **API keys**, or follow the key button on a model to paste the key for that connection.

## [0.20.0] — 2026-12-15

- **More room for chat controls.** Short chat windows leave more room for message actions and Raspberry Pi pin controls at large text sizes.

- **See visual progress on your phone.** Paired iPhone and Android apps can show a screenshot, drawing or static page in the Code conversation while the helper works.

- **Open a result on your paired phone.** Code keeps supported files from a completed request with its conversation so you can open a static website or save a document from a compatible phone app. Follow-up edits keep linked styles and scripts with the page.

- **Two development windows.** Run two development windows side by side with separate app data, phone pairings and local control sessions using `cargo xtask dev --second`.

## [0.19.0] — 2026-12-15

- **Microsoft Foundry is on the way.** Connections now shows a greyed-out
  **Microsoft Foundry (Azure)** card marked **Coming soon**, for the AI models
  an organization runs on Microsoft Azure. It cannot be opened yet; the plan is
  in the [roadmap](docs/roadmap.md).

- **Build Sovra from source.** The README shows the current source version and
  links to the steps for building it. Binary releases are paused.
- **Source versions stay in sync.** `cargo xtask release` updates the README,
  package manifests and changelog together.

- **Status controls stay visible at large text sizes.** The notification bell and model label remain inside the window on small displays.
- **Pause and stop stay available while listening to a skill or code reply.** The playback controls now open when the words do not belong to a chat message.

## [0.18.7] — 2026-12-14

- **Chat helpers use the current agent library.** Tools, cards and replies stay as they are.

## [0.18.6] — 2026-12-14

- **The helper runtime uses a newer agent library.** Cards, alerts, confirmations, tables and progress still show in the app, and a turn that finishes its work in silence still says what happened and what you can do next.

- **The download version is easy to see.** The front page shows the published
  release in large type above the download buttons.

## [0.18.5] — 2026-12-14

- **Binary files are inspected with a newer parser.** Reading program files for
  the file tools stays the same.

- **The front page matches what Sovra does now.** Plugins you add stay apart
  from plugins made by Sovra, a paired phone can switch the chat model, a
  multi-page web task opens in Chrome for you to watch, and one click on the
  bell installs a newer version.

## [0.18.4] — 2026-12-14

- **Skill files are read with a newer YAML parser.** The limits on size and
  complexity stay the same.

## [0.18.3] — 2026-12-14

- **Nearby-device discovery and text search use newer patches.** The small
  libraries behind those jobs pick up their latest fixes.

## [0.18.2] — 2026-12-14

- **The build checks use newer GitHub Actions.** Installing the check tools and
  Python for packaging stays on the versions Dependabot selected.

## [0.18.1] — 2026-12-14

- **Changes are checked on your computer.** Tests for a Sovra change run locally
  through Development mode. Each merge moves the version by at least a small fix,
  a new feature moves it further, and a breaking change moves the first number.

- **Coding agents share one way to publish Sovra.** Codex, Claude Code, and
  Grok can run the release skill, and the installers leave out extra build files.

## [0.18.0] — 2026-12-14

- **Add a plugin from chat.** Type `/plugins` followed by a GitHub address to add
  that plugin, exactly as the Plugins page does: it is added switched off, ready
  for you to review. Other words after `/plugins` search the Plugins page.

- **Change the model from a paired phone.** The phone shows the chat model in
  use and the other chat models the computer can switch to, each by name, and
  the Code project's model including "Use the chat model". Tap a name to switch.
  If the computer has no other model, the phone says so.

- **Sovra's plugins and yours, apart.** Your plugins now shows only what you
  added; Sovra's own stay under Made by Sovra, with **Manage** for turning one
  off, updating or removing it.
- **Know how adding a plugin went.** While a plugin is added the page says what
  is happening; a pop-up says when it's added or why it couldn't be, and the new
  plugin is one click from on.
- **`/install-plugin` from chat.** Paste a GitHub address (web or SSH) or a
  folder's path after `/install-plugin` and Sovra adds it to Your plugins.

## [0.17.0] — 2026-12-14

### Security

- A model connection on plain HTTP is accepted only for this computer (`localhost`, a name ending in `.localhost`, or a loopback address). Any other server has to use HTTPS, so prompts and keys are not sent in the clear. Online storage uses the same rule, including a server on a home or office network.
- An official installer is uploaded only after its signature check passes. A missing signing secret, or a check that fails, does not upload that platform, and the platforms that passed are still uploaded. Linux has no code-signing secret, so its official installer is not uploaded. The release becomes public when the signed macOS and Windows files are all present.
- A sign-in page named by a connected service is refused when that name points at this computer or a private network, unless it is the same machine already chosen. Sovra connects to the addresses it checked, not to a later lookup.
- Private files and development credential files stay owner-only. On Windows they receive an owner-only access list with inheritance turned off.
- A keychain secret stored in several parts is ignored when those parts come from different saves, even if the length still matches.
- A plugin that uses up its time while starting is stopped, and a plugin that is still going when its time is up is reported as too slow instead of a late success.

### Fixed

- New chat puts the cursor in the message box immediately, from the full sidebar, the narrow rail, and any other page, so typing can start without another click.

### Documentation

- Getting started, the skills guide, and the development guide say that
  **New Chat**, the narrow-rail plus button, **Start your first chat**, and
  `/new` open Chat with the cursor in an empty message box, and that an
  untouched empty chat is reused. Agents must keep guides matched to the code
  and remove sentences that describe the old behavior
  (`.agents/skills/keep-docs-current/SKILL.md`).

- **Look through a website in a Chrome window you can see.** A task that
  opens a site, follows links, or reads more than one page uses Google Chrome
  while you watch. A short lookup still uses the built-in search. Press
  **Set up Chrome** on Skills, or type `/browse-the-web`, and Sovra installs
  what it can and opens the one page that still needs you. Sovra will not
  type a password or a card number. Press **Stop** in Chrome to end it.

- **Adding a plugin from GitHub always answers you.** Pasting the address GitHub's
  **Code** button gives you, such as `git@github.com:owner/repository.git`, now
  works like the web address. Pressing Enter adds it, the same as **Add from
  GitHub**. Any problem shows right under the box instead of at the top of the
  page. A plugin you add jumps to the top, ready to turn on.
- **Adding a plugin is quicker when you already have several.** Sovra no
  longer re-reads every installed plugin to add one that has no dependencies.

- **Sovra updates itself, with one click.** Sovra looks for a new version quietly
  every few hours. As soon as a newer version is known, the bell says so, including
  while it is still downloading. One click installs it: the package is checked,
  chats and settings are saved, and Sovra restarts into that version. Ignoring it
  is fine: the next time Sovra opens, an already downloaded newer version is
  applied. Settings has a **Sovra version** section with **Check for updates**, and
  `/update` does the same. A copy built from source does the same. On Linux that
  click installs the published AppImage beside your data, so chats and settings
  stay put.
  [Notifications and updates](docs/notifications.md)

- **A notification bell.** A small bell at the top right counts what is new and
  opens a short list: a new version as soon as it is released, and a scheduled task
  that did not finish (with a quiet note when one finishes). Repeats update one
  item instead of piling up, dismissed items stay gone, and closing the list marks
  them read. Only important news also shows as the computer's own notification, and
  only while Sovra is in the background. `/notifications` opens the list. Paired
  phones read the same list and count with a new `notifications` data request.

- **Add your own private plugins from GitHub.** Once GitHub is connected on
  Connections, paste the address of your private plugin repository and it is
  added like any other. Public repositories are still read without your GitHub
  connection. See [Plugins](docs/plugins.md#your-own-private-repositories).
- **Try a plugin from a folder on this computer.** Plugins has a new
  **Choose folder…** option for a plugin you are making. It is read exactly as it
  would be from GitHub, and **Check for update** reads the folder again after you
  change it.
- **Paste GitHub's SSH address too.** `git@github.com:owner/repository.git`, from
  GitHub's **Code** button, now adds a plugin like the web address does.
- **A calmer Plugins page.** Two tabs, **Made by Sovra** and **Your plugins**,
  replace the row of six filters. The ways to add a plugin wait behind one
  **Add a plugin** button and close once your plugin is added.

- **Voice starts reading long replies sooner.** Play and stop a message in place, record directly from the microphone, and see which language Sovra detected above your draft.

- **Read aloud starts sooner and stays on the message.** Playing a message
  speaks the first sentence right away, then the rest, without a preparing
  panel. Pause, resume, and stop sit beside that message.

## [0.16.2] — 2026-12-14

- **Simpler MCP setup.** Paste a server address, command or configuration to start, with other connection methods still available.
- **See MCP servers in chat.** Use Skills or `/list-mcp [name]` to list saved servers, connection status and enabled tools without an AI connection.
- **Private settings stay private.** Validation errors no longer repeat invalid setting values.
- **Keep setup available to correct.** Invalid pasted server addresses stay in the form, mixed configurations are checked before adding anything, and import errors do not repeat credentials from an invalid address.
- **Open MCP setup directly from chat.** `/connect-service` opens the add form even when servers are already saved; a supplied web address is filled in for review.
- **Name MCP access controls for screen readers.** Server and tool switches identify what they control, and setup errors expose their visible explanation.
- **Reach Skills in a small window.** Choosing a page closes the navigation drawer so it does not cover the new page and its controls.
- **Keep controls visible at larger text sizes.** The Linux status bar gives connection and model text room to shorten so the notification controls stay inside a small window.
- **Keep plugin connections ready to use.** Plugin setup buttons open their prefilled web form directly.

## [0.16.1] — 2026-12-14

- **No more "click Open in Code" after Sovra has already opened it.** When chat
  takes you to Code for a new project, the reply now says Code is open and you
  only need to choose where to save it.

## [0.16.0] — 2026-12-14

- **Sovra understands when you want to code, not just the exact words.** When a
  message asks for a project, website, app or program in any phrasing (typos
  included), the chat takes you straight to Code's Start page to choose where to
  save it, instead of trying to write the whole project into the conversation.

## [0.15.0] — 2026-12-14

- Open Advanced sign-in from the welcome screen or from Skills to connect an existing account.

- Refuse to open the workspace after advanced sign-in if its local session could
  not be saved; preserve provider credentials for an explicit saved-sign-in retry.

- Simplify stale sign-in result handling and verification forwarding to satisfy
  the strict runtime lint gate without changing cancellation or MFA behavior.

- Stage authentication as a nested macOS app bundle and locate its executable
  inside Contents/MacOS. Keep build metadata outside the signed bundle.

- Update the authentication companion to request provider-approved renewal of
  Microsoft Entra saved sign-ins, including government and China clouds.

- Name missing project keys and project IDs correctly in advanced sign-in, and
  point Supabase users to the current Connect dialog for public connection details.

- Represent advanced sign-in progress with one form stage so working and MFA
  controls cannot enter conflicting states; keep the README status concise.
  Pin the authentication companion fix that preserves a newer saved sign-in
  when an older attempt is cancelled.

- Add project password-reset email requests and confirmed removal of a saved
  sign-in before login. Bind removal confirmation to the reviewed connection,
  and keep recovery separate from authentication.
- Remove the duplicate advanced Connect control found during native compilation.

- Add native Supabase project and Firebase/Identity Platform sign-in forms with
  provider-specific field hints, private password submission, masked TOTP input
  and password clearing after submission or a provider change. Verification must
  finish before a project session is accepted.

- Stage the authentication plugin into development bundles and installers from
  a pinned public source commit with a checked SHA-256 digest and frozen-runtime
  smoke test; installed users do not need Python or a plugin-store account.

- Advanced sign-in remembers public connection setup without trusting it as a
  session, verifies saved sign-ins through the plugin and coordinates credential
  removal on sign-out. Late setup results preserve the current form draft.

- **Advanced sign-in can launch on macOS.** Keep authentication build metadata
  outside the application bundle so it does not prevent code signing.
- **Advanced sign-in starts with ordinary project accounts.** The initial Supabase
  choice asks for the project URL and publishable key. Existing saved connections
  still restore their chosen service.
- **Switching sign-in services keeps your place.** Each service remembers its own
  connection fields while the form is open. Passwords and verification codes clear when you switch.
- **Continue with Google from Advanced sign-in.** Use the configured desktop client
  in your browser, or choose your own registration when needed.
- **Sign-in feedback works with assistive technology.** Progress, recovery instructions
  and errors are exposed as a named status on the form.
- **Get the right help after an incorrect Supabase password or code.** The sign-in
  form recognizes the project's response and tells you which step to retry.
- **Sign-out finishes removing the saved account before another sign-in begins.**
  Returning to the form immediately no longer interrupts that cleanup.
  The form explains when the saved account is gone and a fresh sign-in is needed.
- Windows installer verification uses the default installation path on a fresh runner.
- Installer builds stage the current desktop and companion outside the Cargo cache.

- **Code: a terminal.** **Terminal** in the Code bar (under More in a narrow window)
  opens your own shell in the project folder, as OpenCode's terminal pane: type as in
  any terminal, ⌘V pastes, and full-screen programs work. Hiding it keeps it running;
  **End terminal** stops the shell and everything started in it, as does archiving
  the project or closing Sovra. It is typed into from the computer itself, not a
  paired phone.

- **Code: services' resources and prompts.** When a connected service offers
  documents or records to read, the coding helper can list and read them, as
  OpenCode's MCP resource tools do; each read is checked by the same rules as the
  service's tools. A service's own prompts appear in the `/` menu as
  `/<service>:<prompt>`: type the prompt's details after it and the service's filled
  prompt goes to the helper. Services a project lists in `opencode.json`
  (`mcp.servers`) show under More, in name order, with **Add to Connections**; nothing starts until
  you add it, and a program still asks you before it first runs.

- **Find a connection by typing what you want.** Connections has a search box.
  Type an everyday word like *email*, *photos*, *phone* or *Outlook* and only the
  cards that do that job stay. The name you gave your own bucket or tool server
  finds it too. Typing `/connections email` in chat opens the page already
  searching, and those words leave the message box. When nothing matches, Sovra
  says how to add any other app as an MCP server.
- **Sovra can now do your everyday GitHub work, not just read it.** Ask what
  needs you (your GitHub notifications), search code, look at branches, history,
  releases and whether the automatic checks passed. Sovra can also add labels,
  assign people, make a branch, open a pull request, review one, close or reopen
  issues, change a file and merge. Before it merges, changes a file, closes or
  reopens something, removes a label, marks all current notifications read, or
  approves or blocks a pull request, an **Allow** card explains the action. For
  a file change, the complete proposed text is reviewable in the card before
  **Allow**, and a screen reader reads that whole proposal. Text hidden in an issue or file cannot make Sovra change your code.
  Sovra still never deletes anything on GitHub. See [GitHub in Sovra](docs/github.md).

- **Google sign-in in downloads.** Release builds now stop if the Google setup needed for sign-in and the five connected services is missing.

- **Start Supabase on this computer in one action.** Its plugin card or `/start-supabase` prepares the local Docker service, keeps its project in Sovra’s data folder, and connects automatically. Downloads are version-pinned and checksum-verified; failures offer a retry and preserve existing data.
- **The local Supabase installer builds on every supported platform.** Reuse the runtime’s checksum encoder to verify its download.

- **Sovra updates itself, with one click.** Installed copies look for a new version
  quietly every few hours, download it in the background and check it, then say once
  that it is ready. A small **Update** button appears beside the bell; one click
  restarts Sovra into the new version, with chats and settings saved first. Ignoring
  it is fine: the next time Sovra opens, it starts on the new version. Settings has a
  **Sovra version** section with **Check for updates**, and `/update` does the same.
  A copy built from source says it cannot update itself instead of trying.
  [Notifications and updates](docs/notifications.md)

- **A notification bell.** A small bell at the top right counts what is new and
  opens a short list: a new version that is ready, and a scheduled task that did not
  finish (with a quiet note when one finishes). Repeats update one item instead of
  piling up, dismissed items stay gone, and closing the list marks them read. Only
  important news also shows as the computer's own notification, and only while
  Sovra is in the background. `/notifications` opens the list. Paired phones read
  the same list and count with a new `notifications` data request.

- **Plugins says how it keeps you safe.** The top of the Plugins page now says in one
  line that plugin code runs in a sealed box: it cannot see your files, accounts or
  other plugins, and nothing runs until you choose **Allow and turn on**. **How the
  sealed box works** opens the [plugin guide](docs/plugins.md#plugins-with-code). The
  **Add a plugin** section no longer says nothing in a plugin runs on your computer,
  which stopped being true when plugins gained tools and their own screens.

- **See what a coding session has accomplished.** The Session Goals plugin for
  Claude Code, Codex, and Grok/Agent lists the main goals, supporting evidence,
  current status, and remaining work without resuming tasks or scanning other chats.

## [0.14.0] — 2026-12-13

- **Plugins say what they do in everyday words.** Each plugin made by Sovra opens with the job it does for you, on its card and in the guides.

### Added

- Prepare optional Alpha server sign-in and explicit stats sharing for future enterprise plugins, with protected access keys, owned cancellable requests, a native counter preview and a documented workspace bridge. No server or automatic activity collection is bundled.

### Changed

- Require 15 characters for newly created password accounts while preserving existing password sign-in.

### Fixed

- Keep optional server setup below everyday Settings controls so appearance, language and connection controls remain easy to reach.

- Preserve the chosen local identity when storage recovers, clear passwords from the login form after sign-in/sign-out, and explain name-only setup before asking for optional credentials.

- Harden sign-in: redact passwords and OAuth proofs, require explicitly verified Google email, cap authentication responses while downloading, discard browser answers after choosing local sign-in, and report failed account/session saves, including when local storage is unavailable. Failed signup does not leave an unsaved account in the local list.

### Documentation

- Correct the guides so commands, labels, limits, and wired features match this
  checkout, and label point-in-time audits as historical rather than a current
  guarantee.

## [0.13.0] — 2026-12-12

### Added

- Document Sovra’s security controls, trust boundaries, limitations and improvement priorities in a source-backed assessment.

- Install a workspace and its exact-version provider dependencies together, review combined permissions once, and prevent shared dependencies from being removed or silently upgraded.
- Offer the separate Sovra trading plugin in Plugins, with automatic daily currency data and Yahoo historical imports. The offline chart example now includes a chart-first layout, price marks and a practice account.

### Fixed

- Give an open sandbox its friendly workspace title and a compact Save a copy action; explain the shared desktop and phone sandbox journey in the README.

- Verify that unrelated damaged packages cannot block installation or approval of a workspace's required plugins, and keep its introductory guidance concise.

- Repair a damaged cached plugin only from freshly verified identical package bytes, without changing its approval or saved data.

- Stage dependency upgrades before update review, commit them together without further downloads, protect other dependents, and keep unrelated damaged plugins from blocking activation.

- Keep popup search controls usable through Development MCP while clipping navigation clicks to their visible pane. Update the template regression for its workspace description.


### Added

- Installed plugin workspaces register a directly usable skill on Skills and a stable
  slash shortcut, keeping chat drafts intact. The plugin template includes a working
  interactive market example rather than requiring separate setup.
- Paired native iOS and Android apps can open verified plugin assets locally and use
  the computer's approved tools and saved data. Phone workspace actions require fresh
  observations, reject replay and stale saves, and stop when access or plugin approval changes.
- The offline market example now offers candlesticks, volume, a moving average,
  timeframe controls, keyboard and touch inspection, a watchlist and saved notes.
  Its fictional sample prices are clearly labelled.

### Fixed

- Allow an explicitly requested GitHub CI run to execute the complete xtask gate,
  retaining the separate Linux tests for multicast unavailable on hosted macOS.

- Development and phone UI input stays inside a control's observed parent panes,
  so enlarged navigation cannot click a different control beneath a clipped button.


- Give the revised sample chart and project board new patch versions so earlier
  installations can receive the WebKit fixes without replacing immutable package versions.

- Newly installed workspaces put approval before the plugin catalogue; cancelling keeps
  them off. Development inspection keeps the native window drawing and remains usable
  while a workspace opens. Example controls retain usable heights in WebKit, and
  browser storage stays behind the shared workspace save mechanism on every host.

- Keep the plugin starter’s interactive example synchronized with the tested bundled workspace.

- Development workspace controls receive the root window’s GPUI bounds for visible-target checks.

- Workspace session allocation uses the current atomic API on the pinned Rust toolchain.

- Opening another workspace asks before discarding the current workspace's unsaved draft.

- A recent unpaired Pi mentioned in chat no longer gets confused with a different paired Pi.

- **Code: Sovra installs a missing helper itself.** Typing `/coding-helper OpenCode`
  (or `Grok`) when it is not on this computer now runs the maker's own installer
  straight away; choosing it under **More** shows **Install OpenCode** to press. **More**
  says **Installing…**, and the helper is ready when it finishes; a failure says why
  and offers **Try again**. Before, set-up ran through the
  chat model, and a small local model could not follow it. Claude and Codex, which
  start through Node.js, are still set up in chat.

- **Helper installation keeps working even when an installer is very chatty.** Sovra
  limits how much installer output it keeps in memory while still showing the final
  useful error if installation fails.

- **Starting a coding project from chat understands everyday words and the
  conversation.** "I want to start a new coding project", "let's code", "program my
  Arduino" and "take me to the coding page" now open Code. So does "start a new project
  on it" just after the chat talked about your Raspberry Pi; before, that stayed in
  chat. Code still asks where to save first, and the new project is set up for that
  board: the most recently discussed Pi in the recent conversation, or your only
  paired one when the conversation hasn't identified a different Pi, with its real
  address. If a Pi was named but not paired in the chat, Sovra doesn't guess another
  paired device.
  Talk that only mentions code ("I used a Mac to build them both", "how do I start a
  project?") stays in chat. When the chat helper understands you want to make software
  in words Sovra didn't catch, its reply gets an **Open in Code** button. `/code` words
  and the Pi card's **Build a project** button take the same path; the button used to
  write code in chat instead. These paths use the same recent-board rules and never
  guess a different paired Pi when the chat names an unpaired one.

- **Your phone can reconnect after the computer changes network.** Switching a VPN on or
  off, or moving to another Wi-Fi, could leave Sovra unreachable from a phone away from
  home until Sovra was restarted, and the phone looked as if it had to be forgotten and
  paired again. Sovra now notices that it has lost its way to phones and restarts phone
  access by itself. Your phone stays paired.

### Changed

- **The Plugins page reads like the Skills catalogue.** A welcome band holds the
  title, one sentence about plugins, and a search that stays on the page even
  when only a few plugins are installed. Filters narrow the page to plugins
  Sovra makes, samples, plugins you have, ways to add one, or a catalog you
  loaded, and each filter shows how many are in that group. Each plugin is an
  equal-width card with a plain status (On, Off, or not added) and one main
  button. What a plugin does, and any choice you still have to make, stay on
  its card.

### Documentation

- Refresh training choices, recovery and privacy guidance; align setup, data,
  network, phone and contributor guides, and distinguish historical audits
  from current behavior.

## [0.12.1] — 2026-12-12

- **Your phone reconnects after the computer wakes.** A paired phone reaches Sovra
  again on its own, on the address it already saved, without forgetting it or
  pairing again. That address can name both the local port and the port the
  router mapped; Sovra keeps listening on the local port. Stopping phone control
  still stays stopped.

## [0.12.0] — 2026-12-11

- **Find files by meaning without setting up a service.** Connected folders use Sovra's built-in local search helper in chat and Knowledge. Existing service choices remain, preparation progress stays visible, and duplicate copies no longer crowd out other results.
- **A simpler Knowledge page.** Start with search or Add folders, read short source excerpts, and open connections, maps and analysis when you need them.
- Local meaning search uses the document wording so added filename and section labels do not hide a short CV match; word search keeps that source context.
- Folder-index upgrades safely repeat the new search-choice migration while preserving existing source citations.

- **Read every conversation message aloud.** Code prompts and replies now show a
  small play icon beside the message; long replies show one at each end so it
  stays easy to find. Choosing it opens Voice setup on first use
  or reads that message locally when Voice is ready. Code replies get the play
  icon when they finish writing; older replies keep their icon while the next
  reply is being written. Playback controls stay compact.

- **Map tests no longer print place coordinates.** They still check both positions
  and that the returned places have different locations.

- **A reply can show a map of places, a picture, and a simple chart.** Ask where
  something is, such as which shopping malls are nearby, and the places appear
  together, each with its name, the area, and a short note (opening hours when
  they are known). A place without a position is still listed. Choosing a place
  sends only its name. A picture keeps its name even when it cannot be shown.
  A comparison of numbers can be bars or a line. Ordinary answers stay as text.

- **A skill in History looks like the pill in chat.** When a conversation’s name
  or latest line starts with a skill shortcut, History shows that skill’s icon
  and plain name in the same pill used on a message, and the rest of the words
  stay beside it. The saved words are unchanged, so search, rename and copy
  still use them.

- **Security:** update `p521` to 0.14.1 (and `ecdsa` to 0.17.1) to address
  RustSec advisory RUSTSEC-2026-0662.

- **A phone opens the chat you are typing into.** When a paired phone lists this
  computer's chats, it is now told which one the window is showing, so the phone can
  open that conversation instead of guessing. While phone control is on, the window
  reports it each time you switch chats, start a new one or reopen an old one.

- **Code: choose the agent the helper works as.** More has an **Agent** picker beside
  the model: Build, Plan, or an agent the project defines in `.opencode/agents/*.md` or
  the `agents` setting of `opencode.json`, such as a careful reviewer. A project's own
  agent starts from OpenCode's default rules, follows its own `model`, `steps` (tools
  switch off and it sums up when they run out) and prompt, and the setup chip names it.
  `/agents` and the **Choose how the coding helper works** skill (`/code-agent`) open
  the picker. Typing `@docs` hands a request to the project's `docs` subagent; the
  helper is told about the project's own subagents, which now get the project's
  instructions and skills and may use their own model. Command files' `agent`, `model`
  and `subagent` fields apply to the request they send.

- **Code: more of opencode.json is honoured.** `agents` (and the older `agent`),
  `commands` (and `command`), `compaction` (`auto`, `buffer` as a share or tokens,
  `keep.tokens` of recent conversation kept word for word), `tool_output`
  (`max_lines`, `max_bytes`), `skills` folders and the older `permission` and `tools`
  maps (in the order written) now take effect instead of being refused or ignored. A
  `#variant` on a model (`anthropic/claude#high`) sets how much it thinks.

- **Code: Redo, fork and conversation files.** After **Go back**, **Redo** (or `/redo`)
  brings back what it took away until you send a new request. The copy button beside a
  request starts a new session from just before it, with that request ready to change;
  `/fork` copies the whole conversation. Your files are not touched. `/export json`
  saves the conversation as a file and `/import <file>` opens it as a new session, here
  or on another computer (skill **Save or open a coding conversation**, `/code-save`).

- **Code: attach pictures and files.** Paste a picture into the Code box, or press **+**
  to choose pictures and text files; they wait above the box (each can be taken off)
  and go with your next request. A model that can't see pictures is told so instead.

- **Code: review every change.** **Review** in the Code bar lists every file that
  differs from the last commit (or a branch or commit you type), each with its changes;
  **Mark reviewed** folds a file away so what is left stays in view, as OpenCode's
  review view does.

- **Code: more headless options.** `sovra --code-headless` takes `-s <session>`,
  `--fork`, `-m <provider/model>`, `--agent <name>` and `--title <text>`, as
  `opencode run` does.

- **Finished git checkouts can be cleared on purpose.** Ask to clean up
  branches or checkouts, and the finished ones go: a merged pull request, or
  commits already on the main line, with nothing left unsaved. The checkout you
  are in, the main checkout, and anything still in progress stay.

- **Deep research asks how long the report should be, then keeps what it found.**
  Start research without saying how long it should be, and Sovra asks once: a
  short overview, a detailed report (recommended), or a very detailed report.
  A request that already says, and a task that runs on its own, skip the
  question. The saved report keeps each finding and its sources. The chat shows
  what was found on the board and a readable part of the report, and the full
  report stays saved so you can open it.

- **The My Personal AI column is gone from Knowledge.** That side panel
  (search, the six cards, and Preview my AI) did not set anything up: Deployment
  and Preview only changed a local label, and the other cards opened pages the
  sidebar already opens. Knowledge is now just the knowledge page.

## [0.11.0] — 2026-12-09

- **The status bar shows which version you have.** Its bottom left quietly reads the
  installed version (for example "Sovra 0.10.0"), and the model moved to the bottom
  right, where it can still be clicked to change it. The word "Ready" is gone: the bar
  only mentions the connection when it is connecting or disconnected.

- **Code: go back to any earlier request.** Each request in the conversation has a
  **Go back** arrow (once the helper is idle) that puts the files, the conversation and
  the helper's memory back as they were before it, as OpenCode reverts a message.

- **Code: usage and cost.** Each turn's tokens (sent, written, cached, thinking) are
  added up per project, priced from the model catalogue when it lists prices, and shown
  in the status bar with how full the context is; `/usage` gives the breakdown, as
  OpenCode's session usage does. A turn without a price makes the total unknown rather
  than wrong.

- **Code: run a command yourself with !.** `!cargo test` in the Code box runs it in the
  project folder without the helper, as OpenCode's shell mode does; the output shows in
  the conversation and the helper reads it with your next request. Stop ends it, and a
  rule that forbids the command still applies.

- **Code: mention files with @.** Typing `@` and part of a name lists matching project
  files; the request then carries each mentioned file (or only `#L10-20` of it, or a
  folder's listing) as OpenCode attaches them, within the session's read rules and a
  256 KiB budget.

- **Code: Up and Down bring back what you sent.** In an empty Code box, Up shows the
  session's earlier requests, newest first, and Down goes back; with your own text in
  the box the arrows move the cursor as before.

- **Code: the helper can look at pictures and PDFs.** `read_file` on a PNG, JPEG, GIF or
  WebP hands the picture to the model, as OpenCode attaches it; a PDF comes as its text
  plus up to four page pictures. A model whose catalogue says it can't see pictures is
  told what the file is instead, so the request never fails.

- **Code: OpenCode's search options.** `search_files` takes `literal` (exact text) and
  `case_sensitive` (default on), and its `path` may name one file; `find_files` takes a
  folder `path` and skips hidden files unless `hidden` is set, as OpenCode's `grep` and
  `glob` do. Finding in another folder asks for read access to it.

- **Code: OpenCode's `patch` tool.** The helper can add, delete, update and move several
  files in one `*** Begin Patch` step, parsed and matched exactly as OpenCode does
  (forgiving spaces and typographic quotes). One approval card shows every file's diff;
  the whole patch applies or nothing does, a file edited meanwhile is never overwritten,
  and **Undo changes** puts every file back. The Files pane lists each changed file.


- **Code: built-in commands.** Type `/` in Code for `/init`, `/review`, `/undo`, `/compact`, `/new`, `/rename`, `/models`, `/agents`, `/copy`, `/export` and `/help`. Project commands with the same name still take priority. The scrollable menu lists up to 24 choices and scrolls with the box.

- **Code: answer the helper your way, and edit files yourself.** Approval cards can save an
  always-allow choice for this project or pass your correction back to the helper. Questions
  accept typed answers and multi-select. Files open in Code can be edited and saved; unsaved
  edits survive tab changes, and a save refuses to overwrite a newer change from the helper.

- **Code: send a follow-up while the helper is working.** The Send button stays available
  beside Stop when you have typed a message, including in a compact window. Send steers the
  helper's next step; ⌘Enter keeps the request queued until it finishes.

- **Faster pull request checks:** save compiled Rust dependencies to each pull
  request's isolated cache so follow-up pushes can reuse them without changing
  the cache available to the default branch.

- **Plugin build fix:** keep the shipped code plugin reproducible across macOS
  and Linux after dependency updates by normalizing Cargo’s host-dependent crate
  metadata. The byte-for-byte source check remains required.

- **Dependency audit:** re-check the existing SurrealDB advisory exceptions after
  its patch update. The vulnerable RSA dependency is confined to its WebAssembly
  backend and is absent from all three desktop release dependency trees. Correct
  the exception's explanation; the advisory rules and exceptions are unchanged.

- **Dependency maintenance:** apply the grouped Rust patch updates for error handling,
  file discovery, SHA-256, property lists, bidirectional text, local storage and
  WebAssembly execution.

- **Dependency maintenance:** validate plugin schemas with jsonschema 0.63.2;
  schema checks remain offline.

- **Dependency maintenance:** update the bounded XZ and LZMA archive reader to
  lzma-rust2 0.26.0.

- **Dependency maintenance:** update the Unix terminal adapter to nix 0.32.0.

- **Build maintenance:** update the pinned tool installer action to 2.90.12 and
  Azure sign-in action to 3.1.0, keeping the existing release signing settings.

- **Local service checks stay responsive:** checking or starting Docker no longer
  holds up other connections. Pausing or removing a service cancels its check;
  timed-out probes stop their child process, and host startup has a bounded wait.
  Platform checks use the configured home folder and the installed Docker path.

- **A database on this computer is not called ready while Docker is stopped.**
  The Supabase card no longer says Connected from a saved connection. Sovra
  checks that Docker is running and that the database on this computer answers.
  If Docker is already installed and you have added that database, Sovra starts
  Docker and then connects, with no extra step. It looks for Docker in the usual
  install places, not only on the command path, and keeps checking the database
  for a short while after Docker starts. If Docker is not installed, or
  this computer needs you to open it, there is one button: **Install Docker** or
  **Start Docker**. Installing still asks first. The same check is used for any
  official plugin that names the program its service runs inside, and Sovra does
  not start that program for a service you have not added.

- **Code can be seen and used from your phone.** Until now a paired phone was shown
  nothing when Sovra was on Code. Every part of the Code page now says what it is: the
  Start page and the request waiting on it, your projects, each request and reply, each
  step the helper takes with its change or output, a step that waits for your yes,
  the helper's questions and their answers, its plan, what it is doing right now, the
  files, and the file or change open in the viewer. The phone apps turn that into a Code
  screen of their own, and screen readers on the computer read the same words.
  - When Code asks where a new project should be saved, the folder it suggests is said
    out loud beside the box, so a phone can show it and start there in one press.
  - Replies, changes and command output reach a phone whole instead of being cut at
    1,024 characters (up to 12,000 each, within one allowance per look); a text that
    had to be cut ends with `…`. This applies to chat replies too.
  - A helper that is still writing no longer makes the phone's **Stop**, **Allow** or
    message box fail with "the window changed": text being written, a running clock
    and the scrolling they cause are not a change to what can be pressed. A control
    that appears, goes away, is renamed or changes state still is.
  - **Choose a folder…** pressed from a phone no longer opens the computer's folder
    window, which nobody at the phone could see or close; the page says to type the
    folder's path instead.
  - The current choice of how much the helper may do, the open project, the open file
    and the open panels are now said, not only shown. Each of the project's pickers
    (model, how much the helper thinks, language) says what it is set to.
  - What a phone reads is written down in `docs/remote-control.md` ("Code on a phone")
    and kept as real observations in `crates/sovra-ui/tests/fixtures/phone/`, which the
    phone apps test against.

- **Choose who does the coding: Sovra, Claude, Codex, Grok or OpenCode.** Under **More**
  in a Code project, **Who does the coding** lists Sovra's own helper beside Claude
  (Anthropic), Codex (OpenAI), Grok (xAI) and OpenCode. Add the one you want from **Plugins → Made by Sovra**,
  where **Set up** installs it and **Sign in** signs you in with its maker; Sovra never
  sees your password or key. Everything on the Code page works the same whoever codes:
  each step and change is shown, **Ask first**, **Edits allowed**, **Plan only** and
  **Auto** decide what may happen without asking, the same approval cards appear,
  **Stop** stops it and **Undo** puts the files back. The helper's own model choices
  take the place of Sovra's model picker. A helper that is not set up yet says so with
  one button. Goals and summarising the conversation stay with Sovra's own helper.
  Changing to another helper part-way tells it what was said so far. Sovra talks to these
  helpers over the open Agent Client Protocol, so one piece of Sovra serves them all.
- **Type `/coding-helper Claude` and it just works.** The new skill chooses who does
  the coding in the open project from chat, from the Skills page or from Code's own
  message box (`/coding-helper` on its own shows the choice). If the helper you name
  is not on this computer yet, Sovra adds its plugin and starts its set-up in chat
  with nothing more to press; each install step still asks first. The **Set up**
  button under More does the same. A helper installed a moment ago is found without
  restarting Sovra.
- **"Ask first" means ask first, whichever helper codes.** Found by trying the real
  helpers in the app: Grok, Codex and OpenCode can each be set to act without asking,
  and then never gave Sovra the chance to ask you. Sovra now puts each one in its own
  ask-before-acting mode for the conversation it opens (your own settings in those
  programs are left alone), so Sovra's permission setting decides for all of them.
- **A shell key with no credit no longer stops Claude, Codex or Grok.** If your shell
  settings hold a pay-as-you-go key and its maker says it has no credit, Sovra says so
  in one line and sends the same request again with your plan sign-in instead.
- **Every coding helper can look things up in what Sovra remembers.** Sovra's own
  helper searched memory by exact words only; it now searches the way chat does, by
  meaning as well as by words, and honours the remembering switch and corrections.
  Claude, Codex, Grok and OpenCode get the same search, shown as the same **Search memory** step
  and never needing approval, through a tool server on this computer only that is
  protected by a secret made fresh each time Sovra starts.
## [0.10.0] — 2026-12-09

- **Linux setup before first launch:** the download guide lists Ubuntu 24.04's
  required system libraries, X11 session and AppImage launch steps, with recovery
  guidance for missing-library or FUSE errors.

- **Voice and plugin packaging:** preserve the microphone permission description
  in macOS installers. Windows installers request both the workspace browser
  and Visual C++ runtime together, with both checked in the generated package. Both
  Voice shortcuts and interactive workspaces remain discoverable in Skills.

- **Workspace confirmations fit at large text sizes.** Closing or reopening a
  plugin workspace keeps both choices visible in a small window at 200% text.
  The page and its unfinished work stay available through **Keep working**.
  The shared browser visibility rule keeps confirmations and overlays in front
  without discarding that work, and passes strict lint checks.

- **Orderly Voice startup:** Voice starts publishing after the runtime is ready.
  An unconfigured Voice adapter stays quiet until queried, preserving the normal
  startup handshake and command replies. Both startup paths have regression coverage.

- **Voice checks on every desktop:** the Skills journey uses each platform's
  Select All shortcut when switching examples, so Linux and Windows verify
  both speaking and listening actions instead of appending the second search.

- **Reliable WhatsApp checks:** simulated links wait until the adapter installs
  its event callback before sending messages. A gated startup regression covers
  the race exposed by the full macOS suite; production messaging is unchanged.

- **Dependency fix:** replace the withdrawn Serde 1.0.229 workspace packages
  with 1.0.230 so the dependency audit passes without allowing yanked releases.

- **Reliable contact-sync checks:** test connections signal when their callbacks
  are installed before simulated messages arrive. A deliberately delayed start
  covers the race exposed by full-suite validation.

- **Reliable connection-limit checks:** independently verify that excess
  connections are refused and closing an accepted connection frees its slot.
  Delayed packets from a refused dial no longer interfere with the capacity
  check. The connection cap, request assertions and 20-second bounds remain.

- **Speak instead of typing, or listen to a message.** The official Voice plugin
  downloads Whisper base and Kokoro only when you choose **Download Voice**.
  Compact microphone and play icons have hover labels and accessible names.
  Chat options open from one compact menu; Voice controls open above the microphone.
  Setup distinguishes downloading, checking, and installation. A compact waveform
  responds to microphone input, and quiet recordings are amplified before recognition.
  Starting and finishing a recording act directly from the icon, including in small windows.
  macOS permission is checked before recording, with a system prompt on first use
  and a settings shortcut after a denial. macOS development launches use their
  own app bundle and permission identity. Windows checks microphone consent
  and links to its microphone privacy settings.
  The microphone adds words to the original chat draft for review; it never
  sends them automatically. Messages have **Read aloud**, with pause, resume,
  stop and reading speed. Discover both tasks in Skills (`/dictate`,
  `/read-aloud`), and turn Voice off or remove its downloads in Plugins.
  Speech runs locally; model downloads are resumable and checksum-verified.

- **Windows setup installs the runtime Sovra needs.** It now asks to install
  Microsoft's Visual C++ runtime when it is missing, before starting Sovra.
  Previously, a computer without that runtime could fail to open the app even
  though installation passed on a developer's computer. Both local and release
  packaging declare the prerequisite; release validation checks the generated
  package. Portable and standalone downloads still need the runtime installed
  separately. Installing a missing runtime needs internet access and may ask
  for administrator approval or a restart.

- **The rest of a company's record: outside parties, separate work, packs and
  plans.** The **Decisions** button on Artifacts is now **Records**. It
  opens Decisions, and a row at the top of the page leads to four new kinds of
  record, each with a card on Skills. They work for any company; Sovra ships no
  rules for a market, licence or industry.
  - **Outside parties** (`/outside-parties`): one page per vendor, partner, tool or
    service with the same headings every time (what it is, why we use it, who owns
    it, what was checked, what is watched, what has gone wrong) and the day it
    expires.
  - **Pieces of work** (`/pieces-of-work`): what the company knows about one
    customer, deal, project or team stays inside it. Only the accounts ticked on it
    can open it; everyone else sees that it exists and whom to ask. Before a piece
    of work is saved, Sovra reads every other open one and says whether the company
    already holds the other side, a promise names one of the parties, or the same
    person is in two places. A save with a clash waits until the person has read it,
    and the record keeps what the check said. Nothing in a piece of work is fed to
    chat, remembered or sent through Groups.
  - **Packs** (`/packs`): one saved pack for a customer, a board, an insurer or an
    auditor. It records the computer it was made on, the model that wrote the chat
    reply behind each decision, the documents cited, who accepted the answer, and
    quoted saved answers. Each time it is opened it says whether the history it
    relied on is still kept. The company chooses the headings.
  - **Plans** (`/plans`): a recovery plan, or a plan for stopping a product, tied to
    decisions and outside parties. A second person accepts it. When something it is
    tied to changes, the plan reads **Needs another look** and cannot be accepted
    until a new version is saved.
  - **Record settings** (`/record-language`): the language that counts as the
    record, a second language that sits beside it under every heading, this
    computer's name, and the pack headings.

  Every record keeps its earlier versions, is ended with a reason instead of being
  deleted, and refuses a save from a stale page. **Record a decision** under a chat
  reply now also keeps the model that wrote the reply. The local database moves to
  schema version 15, which adds one table and changes no saved work. This completes
  [issue #11](https://github.com/Sovra-AI/SovraHarness/issues/11). See
  [Company records](docs/company-records.md).
- Group-runtime checks retain a group list received before a roster update,
  so release validation does not depend on which event arrives first. The
  fixture still waits for fresh state after another command and keeps its
  existing time limits and assertions.

- Update Serde to 1.0.230 after the registry withdrew 1.0.229, keeping dependency
  validation on a supported patch release.

- Security regression checks no longer dump account details, password hashes,
  chat prompts or company records in the flagged test failure messages. The
  development queue test uses the bounded, authenticated client, and audit-history
  fixtures name their content revision explicitly. Deterministic test credentials
  remain available for validation.

- Release preparation also recognizes removal-only batches. Removing a
  capability needs a minor version before 1.0 and an explicit compatibility
  decision afterward, even when the commit has no breaking-change marker.

- Release candidates can build installers for all three platforms through a
  manual Release workflow run without publishing a tag, release or update feed.
  Each executable is smoke-tested before packaging without opening user data.

- **Release preparation checks what people can actually download.** A daily
  GitHub check prepares one release pull request when fixes are due or a feature
  batch has waited seven days. It checks the published installers and update
  feeds, passing CI for the current main commit, and any release already in
  progress. It never merges or publishes. Offline status distinguishes recorded
  versions from verified publication; published files are never replaced.
  `cargo xtask release` prepares the version, lockfile and changelog together;
  `cargo xtask check-release` checks their consistency. Offline release status
  remains available in `cargo xtask ci`, and the release download page uses this
  changelog for its notes. Watcher setup and hold controls are in the
  [release guide](docs/releasing.md).
- **Interactive plugin workspaces.** Plugins can include a reviewed, local
  HTML/CSS/JavaScript interface with checked assets, versioned messages, private
  saved state, direct calls to their own approved tools, and immediate workspace
  revocation. Plugins includes offline sample price-chart and project-board
  workspaces; Skills and `/workspaces` lead to the same controls. Saved data stays
  after removal, and **Save a copy** keeps it in saved work. Keyboard focus follows
  moved tasks and watchlist changes, while background saves respect focus elsewhere.
  The native backend
  supports macOS, Windows and Linux X11; Windows installers provision WebView2.
  Linux requires the WebKitGTK system runtime; bundled Linux dependencies and
  Wayland remain open work.

- **A coding project started from chat asks where to save it first.** Ask chat
  to build something, or type `/goal` with something to do, and Code opens on
  **Where should this be saved?** with a new folder of its own already suggested
  (under `Sovra Projects`, named after your words, never one that already
  exists). Press **Start here**, type another place, or choose a folder; nothing
  is made until you do. **Keep working on …** is still there for when you did
  mean the project that was open.
- **Fixed: a `/goal` typed in chat started in whichever project was open.** It
  now waits for its own folder like any other new work. `/goal pause`, `resume`,
  `continue` and `clear` still go to the open project, because they are about it.
- **Fixed: a request from chat could land in an old project.** The Start page
  now gives way only to the project you choose there. A project that opens
  without being chosen stays behind it, and going back to the open project with
  **New** leaves your words in its box unsent.

- **For contributors:** coding agents follow one worktree-first workflow in
  `AGENTS.md`, with shared engineering rules across Codex, Claude Code, Cursor,
  Gemini CLI, Copilot and other compatible tools. The development guide explains
  how each tool loads the rules and how to verify the task's worktree before edits.
  The shared product principles require ease of use for people with no technical
  knowledge, deliberate review of the complete UI/UX, constructive pushback when
  a better approach exists, and Skills-page discovery plus working `/<skill>`
  shortcuts for meaningful user-facing capabilities.

- **Phone control shows the window from slow mobile links too.** A reply is given 20
  more seconds per MiB to reach the phone instead of a flat 5 seconds, on top of the
  smaller window description below. A phone that could say hello but never received
  the snapshot of a busy window over a slow relay, and so showed no chats, no messages
  and no schedules, now receives it.

- **Phones can read your chats, messages, schedules and skills directly.** A new
  `data` request on the phone protocol answers from this computer's records instead
  of the window, so a phone shows every chat, a whole conversation (page by page) and
  all schedules whatever the window is doing: before, the phone could only read what
  was drawn, so older messages were missing, the chat list disappeared when the
  window was narrow, and a page had to be open on the computer to be read. The phone
  apps need an update to use it; the snapshot stays for driving controls.

- **A new front page for the project.** The README is now a short page anyone can
  follow: what Sovra is in one sentence, real pictures of the app, a download button
  for each system, and four plain sections (it's yours, share what you know, add
  plugins, train your own AI). The detail it used to carry moved into the guides: how
  the Code workspace works (how much the helper asks, approval cards, settings files,
  running without a window) is in the [Code tab guide](docs/code-tab.md#working-in-the-code-workspace),
  and installing a release is in [Getting started](docs/getting-started.md#install-sovra).
- **Auto in Code stops asking about every step.** With **Auto** chosen, the helper
  still asked before every read, list, search and command that touched a folder
  outside the project, so a project that needed to look at two other folders asked
  every single time. Auto now looks at your other folders without asking (the read,
  list and search tools, and commands that only read). It still asks before risky
  commands (deleting, admin rights, force pushes), before anything that holds
  passwords, keys or settings (`.ssh`, `.env`, hidden folders in your home folder, app
  data), before your whole home folder or anything broader, before a path it cannot
  place, and before a command that changes something outside the project. Your own
  ask and deny rules still win, and the other modes ask as before.
- **A cleaner message box in Code.** The five stacked rows (goal buttons, the model,
  four mode buttons, the box, a status line) are one box like the chat's: your words on
  top and one row under them with how much the helper asks, the model, **Undo** and a
  round Send or Stop button. The mode is one button that opens a short list saying what
  each mode does (Shift+Tab still switches). A goal is one line with **Pause** and
  **Clear**. The conversation gets the room back.
- **A clearer More panel in Code.** Each choice now sits under its name (**Model**,
  **How much it thinks**, **Language for new code**), the permission mode is no longer
  listed a second time there, git has its own section, and a cross closes the panel.
  Sending a request closes it too. In a short window at a large text size, More and the
  message box no longer push the box under the window's edge.
- **Saved details are found by meaning, with nothing to set up.** Sovra now
  carries its own small search helper, so asking for "a snack" can bring up a
  saved peanut allergy even though no word matches. It runs on this computer:
  nothing is sent anywhere, nothing is downloaded and it costs nothing. It is on
  from the start for anyone who had never chosen a search helper. If you chose a
  service, or turned search by meaning off, your choice is kept. Under
  **Knowledge → About you → Find related memories in chat**, **Choose a search
  helper** lists **Built into Sovra** first. It knows English best; details in
  other languages are still found by matching words. The app is about 32 MB
  larger.
- **Fix:** switching **Remember across conversations** back on could leave
  "Search by meaning is unavailable" showing until you chose a search helper
  again. Sovra now simply looks again a moment later.
- **For contributors:** the helper's model is fetched by
  `cargo xtask fetch-embedder` (pinned and SHA-256 checked, never committed).
  `dev`, `run` and `ci` fetch it once per checkout and carry on without it when
  offline; `dist` and the Release workflow refuse to build without it. New crate
  `sovra-embed`.

- **Fixed: a phone on mobile data connected but showed no chats or pages.** Away
  from home the phone reaches your computer through a shared public relay, which
  slows down a connection that sends too much. Every couple of seconds the computer
  was sending the phone a description of its whole window, about 180 KB each time,
  so the relay throttled it and the answers arrived too late. That description is now
  about a fifth of the size, and when nothing on screen has changed the computer
  says so in a few bytes instead of sending it again. Phones that have not been
  updated get the smaller description too.

- **Docs:** the plugin guide's table of official plugins lists all five. Raspberry
  Pi, BeagleBone and Small boards were missing. A leftover merge marker above
  **Add from GitHub** is gone.

- **Test:** an Internet check (run explicitly) shows a phone with no direct
  networking staying on the same connection through a public relay after 20
  seconds of silence, held by the computer's keep-alives alone.

- **Your computer stays reachable from your phone.** Once a phone is paired, phone
  access comes back on by itself every time Sovra starts, with a fresh activation
  and no pairing code, until you press **Stop phone control**; Stop holds across
  restarts too. A start that fails (no network yet, a locked keychain) and a
  listener that stops mid-run are retried, first after 5 seconds and then at
  growing intervals up to a minute, and the status card says so. A connected phone
  now keeps its place for 90 seconds between requests instead of 5, with a
  keep-alive every 10 seconds from both ends holding the path through mobile and
  home routers, so a pause to glance at another app no longer costs a fresh relay
  handshake. The computer publishes its direct addresses, including the port its
  router mapped, beside its relay, and every Hello reply now tells the phone where
  the computer is (`address`), so a phone that saves it follows the computer to a
  new network with no lookup service; the reference client does. The remote-control
  guide now points at the native iOS and Android apps.

- **Test fix:** two checks no longer depend on how fast the computer is. The
  saved-link check waits for the link to start before it speaks through it, and
  the unclaimed training packet check waits to be told the packet was made and
  taken back instead of pausing for a fixed time. Both failed on busy machines.

- **Coding requests in chat move to Code by themselves.** Typing something like
  "Build a website for our garden club" in chat opens Code's Start page with
  your words, instead of getting a chat reply. Choose or type the project's folder
  and the helper starts on the request straight away; **Keep working on** sends
  it to the project that is already open. Code reopening your last project on
  its own no longer covers that page or receives the request. Explanations
  ("What does this code mean?") stay in chat, as does an explicit `/coding`.
  **Continue in Code** under chat code works the same way.
- **`/code` starts empty.** `/code` on its own opens Code's Start page to choose
  the folder a new project lives in; `/code` followed by a request carries it there.
- **The model at the bottom left opens where it is chosen.** It moved to the left
  of the status bar. Click it to change the model: the Models page, or the
  project's own model under **More** when a Code project has one. While Code's
  Start page waits for a folder it names the chat model, and clicking it never
  sends the waiting request to the project that happens to be open.
- **Removed: the File explorer on the main window.** The button beside **New chat**
  and the **Browse folders and read files** skill are gone. Browsing and reading a
  project's files happens in Code's Files pane.
- **Paste works from the menu bar too.** Sovra now has an **Edit** menu with Undo,
  Redo, Cut, Copy, Paste and Select All. They act on the text box you are typing
  in, and dictation and clipboard apps that paste through the standard Paste
  command now reach Sovra's text boxes.

- **Loading icons turn.** Every "working on it" circle (running steps, checks,
  connecting, installing, the Code helper's live status) now spins instead of
  sitting still. All of them turn together, and they stay still when the Mac is
  set to reduce motion. Buttons such as **Connecting…** stay pressable while
  their icon turns.

- **Test fix:** the terminal's new-session test reads the shell's process group
  instead of `ps -o sid`, which macOS does not have, so it passes on a Mac too.

- **Timed messages to a saved person by name, still only to people you saved.**
  A helper can schedule a message to "Dad" when exactly one saved person matches,
  and it is stored as that person. A typed number, chat id or group id is still
  refused for a timed message, because nobody reviews it before it leaves. Retries,
  server-confirmed sends, `every 10 minutes` and `every 10 minutes for 1 hour`
  now work beside time zones, the one-hour limit on late messages and the
  two-hour limit on chat runs. A scheduled search for one saved person runs beside
  the scheduler, so a slow search does not delay other tasks.

- **Timed messages are tried again instead of being dropped.** A WhatsApp or
  Telegram text that came due while the link was down, including the first
  seconds after the app starts, was marked failed and never sent. It now waits
  and goes out with the same words when the link is back: waits grow from 5
  seconds to 5 minutes for up to 2 hours, survive closing the app, and stop when
  the task is paused or deleted. A message caught mid-send by a restart is not
  sent twice.

- **"Succeeded" means WhatsApp took the message.** A run used to succeed once the
  words were written to the connection, which a dead connection accepts and
  loses. Sovra now waits for WhatsApp's own answer for that message, fails the run
  with the code when WhatsApp refuses it, and repeats an unanswered message under
  the same id so it cannot arrive twice. The message card shows **Delivered to
  their device** when the other person's phone reports it.

- **A set number of messages is one task.** "Send Dad these 10 messages, one every
  10 minutes" saves one task holding all ten. Each goes out once, in order, then
  the task stops; a late message keeps its place. `every 10 minutes`, `every
  minute` and `every half hour` are now real repeats. They used to be read as a
  daily clock time.

- **Schedules cannot run twice or be overwritten.** Only one running copy of Sovra
  runs the schedules; a second window shows them and changes nothing. Saves are
  flushed to disk, the previous save is kept as a backup, and an unreadable file
  is set aside and never overwritten. Each fire, retry, confirmation and refusal
  is written to the log.

- **Hourly messages with varied wording.** The schedule helper can save a set of
  messages that take turns, one per run, keeping the next text across restarts.
  Each text is validated before saving; skipped overlaps and failed saves keep
  the next text unchanged. “Hourly” and “every one hour” now mean every 60 minutes
  instead of silently becoming daily tasks.
  Timed messages now offer **Send now**, which dispatches the saved message through
  the scheduler instead of asking a chat model to draft it again.

- **Contacts are found the way you say them.** A contact saved as exactly the
  name you ask for wins over longer names, so "Dad" no longer stalls beside "Dad
  Barney New 2025", in chat and when scheduling. "My dad", "father" or "mum" find
  a card saved under the family word, emoji and punctuation in names are ignored,
  and two cards with the very same name still ask which. Every match now carries
  its phone numbers and email addresses. The scheduling and Google email helpers
  can look people up themselves instead of asking you for a number Sovra already
  has.

- **Timed feature texts stay on topic and never repeat.** A feature looked up on
  the web no longer carries feed leftovers such as `]]>` into the message, must
  mention what was asked for (an "iPhone Duo" job never sends a page about Google
  Duo or the first iPhone), and the same fact cut off differently is not sent twice.

- **A timed WhatsApp to one saved person can look up a new fact each time.**
  Saying "text my dad every 10 minutes for 1 hour" about the iPhone Duo is still
  one job to that person. Each time it is due, Sovra looks up one feature and
  sends only that. The six texts are different. It does not save one paragraph
  and repeat it. If a lookup finds nothing, or only a feature this job already
  sent, it sends nothing and does not make a feature up.

- **WhatsApp contact search looks through everyone who is saved.** Saying "dad"
  finds a saved person named Dad, including from "my dad", and a last name finds
  that person too. A timed text to one matching person is saved to that person.
  If several people match, their names are shown so you can choose. If nobody
  matches, Sovra says how many contacts it looked through. "Every 10 minutes for
  1 hour" is one WhatsApp job: it sends at the start and every 10 minutes through
  50 minutes, then stops. It does not send again at 60 minutes or on the next day.

- **Stop and approvals answer straight away in the Code tab.** Slow folder snapshots
  no longer hold them up, and one slow or unreachable connected service no longer
  stalls every other tool. A tool call that failed because the service forgot the
  session is tried once more by itself.
- **Raspberry Pi set-up asks "Is this your board?" first.** No password is sent to a
  board Sovra has not seen before until you confirm its fingerprint.
- **Saved details load far faster with a large memory.** Looking up related details
  took over a minute at a few thousand saved details; it now takes about a
  millisecond. Remembering no longer checks for work four times a second, and a
  job that only waited its turn is no longer counted as failed.
- **You are told when chat history cannot be loaded or saved,** in a row above the
  chat list, and when saved terminal rules could not be read (Settings, Terminal).
- **WhatsApp and Telegram links recover by themselves** after a passing failure and
  offer Reconnect when they need you. A long Telegram message waits out a "slow
  down" answer and sends the rest.
- **A helper that replaces a file in online storage keeps a backup copy first,**
  beside the file. If the copy cannot be made, nothing is replaced.
- **A saved AI connection that can no longer be used is shown with its problem**
  and can be deleted, instead of disappearing.
- **Groups.** Sealed notes still open when two members hand out the same key at
  once. Two computers that already hold the same things compare a short summary
  instead of their full lists; older versions still work. "Cancel download" stops
  only the model you chose. A stuck teaching run has "Start over".
- **Chat.** The sidebar no longer rebuilds while a reply streams. "Run in chat"
  pressed while the chat is busy is recorded when it really starts. A failed team
  turn no longer shows as in progress forever. A save or share that gets no answer
  stops waiting after 30 seconds. A removed helper can be put back until you close
  Sovra.
- **Quitting waits for Sovra to finish saving.**
- **When the AI chosen for a difficulty level is not ready,** Sovra now uses your
  chat model instead of showing the set-up card.
- **Phone control:** the reference phone starts a fresh session after an answer
  whose outcome is unknown, so input is never sent on a connection being closed.

- **A reply that mentions a saved memory no longer crashes or scrambles while it is
  being written.**
- **Deleting asks first.** Removing a conversation, a scheduled task or a helper now
  takes a second click, and "Restore original" on a helper asks too.
- **What you typed is kept.** Typed "Personal instructions" are no longer wiped by an
  unrelated settings change. "Add server", saving an online storage place, asking a
  group and "+ New chat" keep your words until the action really succeeds. Stop gives
  back the messages that were waiting to send.
- **Groups page: smaller fixes.** Double-clicking "Start the group" no longer makes
  two groups. A "Leave this group?" question no longer carries over to a different
  group. A circle keeps the name you typed, in any language. The short join code
  counts down by itself.
- **Microsoft stays connected after your laptop sleeps.** One "not signed in" answer
  used to mark the whole connection as needing sign-in. Sovra now renews the sign-in
  and tries once more first. On Windows, a long Microsoft sign-in is saved in several
  parts so it fits.
- **"Run in chat" is hidden for message and research tasks,** where it could not do
  what it said. A helper can add at most 100 tasks, with a name of up to 120
  characters. A task that runs by itself can read your task list but not change it.
- **Sovra does less when nothing is happening.** The welcome hint no longer redraws
  the window many times a second. The memory map is no longer laid out again on
  every pointer move, and its labels appear the first time it is shown. The Models
  page, the Skills menu, saved work and several lists do less repeated work.
- **Local AI answers start sooner.** Calls to a local model reuse one connection
  instead of checking the server from scratch each time.
- **GitHub issues with more than 100 comments show the right comments,** large file
  downloads are no longer cut off at 30 seconds, and old log files are cleared.
- **Released apps can carry their sign-in ids.** The release build reads the GitHub
  and Google client ids from the repository's settings when they are set there.
- **Build checks are stricter.** A cancelled check run now counts as failed, a
  release that failed can be tried again by a later push, the business-source
  licence is allowed only for the database crates that use it, and a direct
  dependency on GPUI is refused.

- **A saved group that cannot be read is kept, not deleted.** If a group's file could
  not be opened at start, Sovra removed it or saved an empty group over it. The file
  is now left alone, Sovra tells you there is a problem, and opening Groups or
  pressing "Check now" reads it again. The same care now applies to helpers, sign-in
  accounts and online storage places: when they cannot be read, nothing is saved over
  them and Sovra tries again.
- **Linking a Telegram bot is safer.** The link code is now eight random digits, stops
  working after ten minutes or five wrong tries, and a fresh one is shown. A code
  from before a restart is never reused.
- **A helper can only schedule a message to you or to someone saved in People.**
  Asked in chat to schedule a WhatsApp or Telegram message to a typed number, it now
  offers to send it now, with the usual review, or to schedule it once the person is
  saved. Tasks you create yourself on the Schedules page are unchanged. A helper can
  add at most 100 tasks.
- **Deep research searches the web again.** Its helpers were not being given the web
  search and page-reading tools. A plan is now limited to six goals, four at a time,
  and a run where every goal failed says so instead of "document is ready".
- **The Code helper is no longer cut off while it is working.** Two minutes of
  silence used to end the turn even while a command was running, an approval was
  waiting or a retry was pending.
- **Connected services: safer sign-in and steadier tools.** A service's sign-in
  address must be a secure one, and a public service can no longer point Sovra at an
  address inside your network. A service that needs sign-in shows a **Sign in**
  button instead of opening the browser at start. Tool calls get two minutes instead
  of 20 seconds, an expired sign-in is noticed and repaired, and a very large reply
  is refused while it is being read.
- **Quitting always finishes.** Quitting while "Connect Google" was waiting for the
  browser left Sovra running in the background, which also stopped schedules from
  working the next time it was opened. Quitting while a teaching run was "Finishing"
  no longer leaves that run stuck.
- **Scheduled tasks: a run given up on is really stopped.** A run that never ended
  was marked failed after two hours but kept going. It is now stopped, deleting a
  task stops its open run, and "Run in chat" on a task that is already running says
  "That task is already running."
- **Saving to online storage no longer replaces a file by surprise.** In a folder
  with more than 200 files, a save could overwrite a file without being asked to.
- **Sovra opens faster with a lot of saved memory.** The memory database rebuilt
  every search index each time it opened. It now does so only when the layout
  changes. Removing a connected folder no longer rebuilds the search index for
  everything left, and scanning a folder writes to disk far less often.
- **Groups over the internet: steadier and harder to abuse.** Giving up on one slow
  request no longer cuts off the other computer mid-transfer. A computer that is not
  yet known to be a member is limited in how many requests it can open and how much
  it can send. Closed connections are forgotten.
- **WhatsApp and Telegram: smaller fixes.** WhatsApp no longer downloads its contact
  and chat lists again on every reconnect. A Telegram link that could not be reached
  at start is tried again, a stopped link no longer changes what is shown, and after
  Sovra has not been listening for a while, old messages are recorded but not
  answered.
- **The self-hosted relay's limits are real.** Two settings in `packaging/relay`
  did nothing. The file now uses the speed limit the relay does apply, and its
  README says plainly that the relay is open to anyone.
- **The Code tab uses less memory.** A long-running command's output is kept as a
  bounded tail instead of in full.

- **A scheduled task's answer is no longer lost when you are in another chat.** A
  task that ran while a different chat was on screen left an empty reply in its own
  chat, though the run was marked as finished. Its chat now shows what was asked and
  the full answer.
- **Scheduled tasks: smaller fixes.** "Run in chat" on a one-time message no longer
  cancels the message, and no longer starts a second run beside one already going.
  Switching a paused one-time task back on keeps its time, and one that already ran
  cannot be switched on again by mistake. "Every N hours" no longer drifts later with
  each run. A long run is no longer pushed out of a full history, so it cannot start
  twice.
- **The Code helper asks before more commands.** It now asks before a command reads
  a `.env` file or anything outside your project, before commands that look harmless
  but can write files or start programs (`sort -o`, `uniq in out`, `tree -o`,
  `git grep -O`, `git reflog expire`), and before commands hidden inside another
  (`sh -c`, `xargs`, `find -exec`, `python -c`, `${ … }`). "Always allow" no longer
  covers sending a command's output into a file. A rule that blocks a command also
  blocks other spellings of it (`/usr/bin/git push`, `git -C . push`). On Windows,
  commands are read the way PowerShell reads them. Auto mode also stops for more Git
  commands that lose work, such as `git push --force-with-lease` and deleting
  branches.
- **A connected program asks for approval once more after this update.** How Sovra
  remembers an approved program changed so that later changes to it are noticed more
  reliably. A connected service can no longer flood Sovra with thousands of tools.
- **Password and key files are never read from a connected folder.** Files such as
  `.ssh`, `.env`, `.aws`, `id_rsa`, `*.pem`, `*.key` and `*.kdbx` are skipped even when
  hidden files are switched on.
- **Groups are harder to break.** A member's computer can no longer make others lose
  the key to notes the group already shared by sending a bad copy of it. A group can
  no longer be left with nobody able to manage it: the last admin who still has a
  computer cannot leave, step down or remove that computer while others remain.
  Circles can be named in any language. An invite link with long names and many
  addresses is shortened so it always works, and a link from a newer Sovra says to
  update instead of "damaged". In private shared training, a broken number in a
  contribution drops it whole, and a round only finishes when most computers confirm
  they saw the same list of who took part.
- **Messages reach the right helper and the right AI.** Ordinary words no longer
  misroute a message ("current" is not "rent", "trust" is not "Rust", "improve" is
  not "prove", "Stockholm" is not "stock"). "How are you today?" and "Remind me
  tomorrow" no longer force a web search. Housing questions go to the housing helper.
  Long messages in Chinese, Japanese, Thai, Lao, Khmer and Burmese are no longer
  treated as short simple questions, and a passing "quickly" no longer sends code to
  the simple AI.
- **Connections page shows the right status.** A new install no longer shows "Needs
  you" for an online AI or "Linked" for a local AI nobody set up, Anthropic
  connections show their status, and one switched-off server no longer hides a
  working one. The masked preview of a saved key never shows more than a quarter of
  it.
- **Chat and saved work: smaller fixes.** A helper that chose to say nothing no
  longer shows a `<pass/>` bubble. Saving a table keeps cells such as "Smith, John"
  whole. A reply that mentions "[memory:" in ordinary words is shown in full. Two
  messages typed before setup finished are both sent, in order. The "Sources" list
  shows the right title with numbered markers. Emails show apostrophes and dashes,
  not codes such as `&#8217;`. TypeScript files are no longer counted as videos.
- **Less repeated work.** Searching shared group notes, opening and syncing large
  groups, the Models page, schedule figures, team reply streaming and reading skill
  lists from GitHub all do less copying and recomputing.

- **A run missed while Sovra was closed still catches up after you travel.** If
  Sovra was closed when a task was due and you open it in another time zone, the
  missed run now still happens once (a message more than an hour late is marked as
  missed, as before), instead of being dropped. A catch-up counts for the day that
  was missed, so the day it happens on still gets its own run, and no day gets two.
- **A repeating task rings like a phone alarm after you travel.** When your computer's
  time zone changes, a daily, weekday or weekly task now runs at its next time on the
  new clock. Before, a task could skip a day: a daily 21:30 set up in Dubai after
  21:30, then opened in London at 17:40, waited until tomorrow instead of running at
  21:30 tonight. It still never runs twice for one day, so if it already ran today
  before the move, it waits for tomorrow. Flying east past the time no longer runs it
  straight away; it runs at the next one. Dated one-off tasks keep their date and
  time, "in 3 hours" keeps its moment, and a run missed while Sovra was closed (with
  no move) still catches up once.
- **"What happened over time?" counts on your own day.** When Sovra groups dated
  readings in a table by minute, hour or day, it now uses your clock and time zone
  instead of UTC. A day runs from your midnight to your next midnight, so a reading
  late in the evening counts on the right day, and a day when the clocks change is 23
  or 25 hours long and says so. An hour starts on the hour by your clock, even in a
  half-hour zone such as India, and the hour that happens twice when the clocks go
  back shows as two separate hours, each with its offset. A date written without a
  time (such as `2026-12-07`) now means that date where you are, not midnight in UTC,
  so it no longer lands on the day before or after; a time written without an offset
  is read on your clock too. The results name your time zone instead of "(UTC)".
- **Other times you see follow your clock too.** In Knowledge search results, when a
  file was indexed or a detail was recorded or learned is shown on your clock with
  its offset, not in UTC. Memory pages no longer say "dates shown in UTC" for dates
  that were already on your day; they name your zone. Decision records show when a
  version was drafted, accepted or ended by your clock, with the offset written so a
  copied record still names the exact moment.
- **Scheduled times are read the way you wrote them.** "Every day at 9.30 pm" (with a
  dot) used to be saved as 9:30 in the morning; it is now 9:30 in the evening. "Every
  night at 12", "12 midnight" and "tonight at 12" used to mean noon; they now mean
  midnight, and "tonight at 12" is the midnight coming up tonight. "At 12" alone and
  "12 noon" still mean noon.
- **Several days, or every day but one, are refused instead of guessed.** "Mondays and
  Fridays at 9" used to run on Mondays only, and "every day except Sunday" ran on
  Sundays only. Sovra now says in plain words that it can run a task on one day of the
  week, and suggests making one task for each day. Nothing is saved.
- **"Today at 9" is no longer refused by mistake.** In a time zone ahead of UTC, early
  in the morning, the Schedules form could say "That time has already passed" for a
  time later today and not save it. The form now uses this computer's own time zone,
  as Sovra's scheduler reports it.
- **Dates are shown on your own day.** The Knowledge pages (when a detail or source was
  saved, when a relationship was recorded or replaced, the day a saved answer was read)
  now show the day by your clock, not by UTC, so something saved late in the evening no
  longer shows tomorrow's or yesterday's date. A decision's **Review on** date now falls
  due at your own midnight. Outlook calendar events are shown on your own clock, so a
  9:00 meeting reads as 9:00 (with your time zone named), and an all-day event keeps
  its date.
- **Sovra's AI knows your local date, time and time zone.** Every chat, helper and team
  reply is now told the time on your clock and where you are, so "what day is it",
  "tomorrow" and "this week" mean your day, not one worked out in UTC. Web searches
  for "today", looking up what you said on a given date, and Google Tasks due "today"
  use your own day too.
- **Scheduled tasks follow your real time zone, by name.** Sovra now uses your
  computer's time zone (for example Dubai or London) with its own daylight-saving
  rules, and the Schedules page says which ("Times are in London time"). A task at
  9:00 runs at 9:00 by your clock on both sides of a clock change, even if Sovra was
  closed when the clocks changed, and "tomorrow at 9" or "next Friday at 4pm" set
  before a change still runs at that time. A time the clocks skip runs straight after
  the jump, and a time that happens twice runs once. If you travel or change your
  computer's zone, tasks keep their time on the new clock, like a phone alarm. "In 3
  hours" is still three hours. Half-hour zones such as India work too. Tasks saved by
  older versions carry over without losing or repeating a run. A one-off can also
  name a date, such as "on 25 Dec at 9", and the task list shows that date.
- **A scheduled task can ask your team of helpers.** Start the task with `/team`, like
  `/team plan this week's meals`, and it goes to your helpers the same way it does in
  chat. Before, `/team` in a task was refused. `/team` with nothing after it is refused
  with a plain hint.
- **A scheduled deep-research or coding task is marked finished when it ends.** These
  runs report their end differently from ordinary chat, and the scheduler was not
  listening. A `/deep-research` task finished its report but stayed "running" for two
  hours, and every later time was recorded as **Skipped**. The scheduler now hears
  both kinds of ending, with the reason when one fails.
- **A timed message is never sent long after its time.** If Sovra was closed at the
  set time, a timed WhatsApp or Telegram message (or search note) used to go out
  whenever Sovra next opened, even days later. It now goes out only within an hour of
  its time; later than that it is recorded as **Didn't finish** with the reason, and a
  repeating message waits for its next time. Ordinary tasks still catch up once.
- **Two open copies of Sovra no longer run a task twice.** Only one running Sovra owns
  the schedules. A second copy on the same data says so in plain words, runs no tasks
  and saves nothing, so a timed message cannot go out twice and one copy cannot replace
  the other's tasks. It takes over within a minute of the first one closing. A schedules
  file that could not be opened is never replaced by an empty one; Sovra retries instead.
- **A scheduled task can use a skill.** Start the task with the skill's name, like
  `/web-search today's headlines`, and it runs with that skill, the same as in chat.
  Before, every task was sent with its name in front, so the skill was never picked up.
  A skill that is unknown, switched off, or only opens a page is refused in plain words
  before anything is saved. The Schedules form and the chat helper both say how.
- **Clock changes are followed while Sovra stays open.** The time zone is now read at
  least once a minute instead of only at startup, so after daylight saving a 9:00 task
  still runs at 9:00 without a restart. A task in the skipped hour runs straight after
  the change; one in the repeated hour runs once. Saving also flushes the folder, so a
  power cut right after a save cannot bring back the old schedules file.
- **Saving a one-off task no longer sticks on "Saving…".** A task like "tomorrow at 9"
  was saved, but the Schedules form waited forever with a greyed-out button, because the
  page placed the time in UTC while Sovra placed it on this computer's clock. The form now
  closes once the task is saved, and checks dated wording in the saved tasks' time zone.
- **Schedules run when you meant.** "Every day at 9 pm" (with a space) ran at 9 a.m.;
  it now runs at 21:00, and "every evening at 7" means 19:00. "Noon", "midnight",
  "hourly" and "every two hours" are understood, and "tomorrow at 9", "today at 5 pm",
  "tonight" or "next Monday at 8" make a single run at that time. Wording a task
  cannot follow ("every 30 minutes", "every 2 days", "monthly", "weekly" with no day)
  used to become every day at 9:00 without a word; now it is refused in plain words and
  nothing is saved. A chat-prompt run that never reports an end is closed after two
  hours instead of making every later run "Skipped" until a restart (timed messages
  stay open, so nothing is ever sent twice). A run with no AI connected, or
  one you stopped, is recorded as **Didn't finish** with the reason, never as
  **Succeeded**. A slow scheduled web search no longer holds up other tasks. A damaged
  `schedules.json` is copied aside before anything is saved over it, and saves are
  flushed to disk. After a daylight-saving change or travel, tasks keep their
  wall-clock time at the next start. Runs more than a week ahead show their date.
- **A faster Schedules timeline.** The 30-day timeline draws in half the time on a full
  book (46.8 µs → 21.6 µs), measured by the new `schedules` benchmark.
- **Training: teach a real AI model.** A new **Teach a real AI model** section
  on Training lists three open chat models (SmolLM2 135M Instruct, SmolLM2
  360M Instruct and Qwen2.5 0.5B Instruct, all Apache 2.0), each with its
  download size, a time estimate for this computer, its licence in plain words
  and whether it fits this computer's memory. Nothing is preselected. One
  button downloads the model, checks every file against a pinned revision,
  size and SHA-256, and teaches a small helper on top of it from the text
  chosen above (the sample, pasted text, a file or what you marked OK to train
  on), on this computer's processor with the model itself left unchanged. The
  download shows progress and speed, can be paused, cancelled and continued
  after an interruption (only the rest of a file is fetched), and checks free
  disk space first. Teaching shows a chart and how surprised the model is by
  text it never learned from, before and now; it gives way to chat, saves every
  minute, and Pause, a crash or quitting keep everything up to the last save.
  **Finish now** keeps what it learned. Finished models appear under **Your
  taught AI models** with **Talk to it**, which streams replies and can show
  the original model's answer to the same message beside it. **Remove
  download** frees the disk space and keeps taught models. The engine is the new
  `sovra-tune` crate on candle, which Laya already compiles in, so the
  executable grows by only the new code; model weights are never in it.
  Registered on the Skills page as **Teach a real AI model your own words**.
- **Groups: choose what each person can do.** Under each person on **People**,
  an admin picks **Member**, **Viewer** (can read, can't add, agree or correct),
  **Contributor** (can add, can't read the group's notes) or **Admin**, with one
  plain sentence saying what the choice allows. The invite form has the same
  picker, so a link can invite a viewer or a contributor; the separate admin
  invite button is gone. A Contributor's computer is never given the group's or
  a circle's keys or history: it seals what it adds with a key of its own that
  only the readers hold, and readers never use a key a non-reader handed out.
  Things shared just with that person stay readable to them. Viewers and
  contributors see a line on **Shared notes** saying what they can do.
- **Groups: correct a shared note.** Every note has **✏️ Correct** for people
  who can add. It opens the words in place; **Save correction** replaces the
  note for everyone and keeps the old one in history. On a note people disagree
  about, one correction replaces every version in the disagreement. The words
  stay in the box until the corrected note is seen saved.
- **Groups: join while the inviting computer is off.** Admin computers now hand
  their invites to the group's other admin computers (only admin to admin, over
  the group's encrypted connection), and a link names up to three of them. When
  the inviting computer does not answer, the joining computer asks those
  instead, and any of them that is on lets the person in. One uses a held invite
  only while the computer that made it is away, then tells every admin it was
  spent; cancelling an invite stops it on every admin computer.
- **Groups: use your own relay.** **Relay settings…** under how this computer is
  connected shows which relay it uses and takes the address of one you run
  (`packaging/relay`). The address is checked (`https://` only, no name or
  password in it), kept in `groups/network.json`, applied straight away and used
  from every later start; **Use the standard relays again** goes back.
- **Groups: say why they can't start.** When the computer's password store
  (keychain) can't keep the group key, or the network can't start, the Groups
  page now says so in plain words with **Try again**, instead of staying on
  "Getting your group ready…". Try again reads the keychain afresh, so unlocking
  it is enough; no restart. A session started without Groups says so too.

- **Teach an AI only from what you marked.** Folders (on each card in
  **Knowledge → Files**), written saved work (documents, checklists, tables, code
  and notes) and the details under **Knowledge → About you** now have an
  **OK to train on** switch. Every switch starts off. On **Training**, the new
  **Use what I marked** choice shows how many places are marked and how much text
  that is, and **Start training** reads the marks again so a switch turned off a
  moment ago is never used. When more is marked than one run uses (4 MiB), each
  place gets an even share, text that appears twice is used once, and places take
  turns, so the same marks always give the same text. A folder's switch answers at
  once even while the folder is being read. **Make ready for a computer pool**
  writes up to 64 MiB of the marked text to `training/knowledge-set/` as numbered
  parts of at most 960 KiB, a `manifest.json` with each part's BLAKE3 hash (the
  name the Computer pool gives the same file) and where the text came from, and a
  plain-words `README.txt`. The folder is swapped in whole. A `dist-alloc` job
  uses it with `dataset create` and `--partition`, and each part fits one
  Kubernetes ConfigMap. The Skills page lists it as **Teach an AI only from what
  you marked**.

- **Your helpers keep who you are in mind in every chat.** The lasting details about
  you (your name, what you like, where you live, the people in your life) now go with
  every private chat, whatever you ask, instead of only when your words happened to
  match. Notes you typed under **About you** come first, then details from your chats,
  up to 20. Helpers use them quietly rather than reading them back, and the extractor
  now always catches details like your name, family, pets, diet and how you like
  replies. Correcting or stopping a detail changes the next reply.
- **Recall does less repeated work.** A turn that uses tools no longer searches your
  saved details again before every step, and the "About you" and recent-detail reads
  are shared across turns until a detail changes. On a 2,000-detail store those reads
  took about 17 ms and 12 ms each turn; when nothing changed they are now skipped.

- **A release waits for the tests.** A version is published only after the same
  checks that run on every push pass on that revision. Version 0.9.0 was published
  from a revision whose tests had failed. The checks also became steadier: a run left
  without a macOS runner is rerun by itself (up to twice), a test that hangs is stopped
  after five minutes and named, one run reports every failing test, the committed
  `plugin.wasm` is checked against its source, and the workflow files are linted
  (actionlint, zizmor). That check found that `plugin.wasm` came out differently on a
  computer with the Rust `rust-src` component installed; it now builds to the same
  bytes on macOS and Linux either way, and the committed file is rebuilt. Dependabot waits a week before proposing a new version and no
  longer proposes SurrealDB 4.

- **The guided tour steps aside once taken.** After someone finishes or skips the
  tour, the sidebar's **Take a guided tour** button, the setup bar's **Quick tour**
  button and the Models page's **Take a tour** button disappear.
  **Settings → Take a tour** still starts it again, and the tour's last step now
  points there.
- **Code conversations survive restarting Sovra.** Private atomic saves retain
  messages, tool results, todos and undo checkpoints. Invalid saved history is
  preserved and reported. Completed requests are saved before they are reported
  as finished; manual summaries can be stopped without losing earlier context.

- **Background Code results continue the current task automatically.** Completed
  command results are saved before delivery. **Stop** holds them for the next explicit
  request. Headless runs wait for commands and follow-up replies to settle, and
  report failure for failed background commands. Cancelling a foreground command
  stops its owned process; commands moved to the background stay owned by their
  session, keep running after the model finishes and settle on their own result.

- **Code keeps context when changing models and reloads project rules.** Switching
  models preserves earlier messages and tool results. Invalid configurations and
  unsupported security settings stop new work with a visible error; unsupported
  non-security settings are named in the conversation. Permissions and formatter
  settings refresh between turns, and imported connected-tool denies apply even
  after a saved approval.

- **Code applies project model, snapshot and worktree settings.** An explicit
  session model overrides the project default; unknown or ambiguous connections
  produce an error. `snapshots: false` prevents project captures and edit backups
  while retaining stale-write checks. Configured worktree directories are used,
  survive restart, and removal checks Git registration, protects the main
  repository and refuses dirty trees. Saved tool reports can be read past their
  inline preview through a permission-checked route limited to the current session.

- **Code configuration reaches the helper.** Environment and home-file placeholders
  resolve from startup configuration with JSON escaping, and configured instruction
  files are included in model turns. Independent instruction, skill and agent-file
  discovery runs concurrently.

- **Code permissions and approved edits are checked more carefully.** Search and
  todo calls honor their configured rules; an outside-folder prompt cannot hide
  a command deny. Corrected file names and edit hints respect read permissions.
  Approving an edit checks for newer file contents before writing and records an
  undo checkpoint only after success. Explicit line-ending changes and existing
  UTF-8 byte-order marks are preserved, and incomplete large searches are labelled.

- **Code web tools use the same permission checks.** Web searches check every query,
  and page-reading aliases check fetch rules. Search results no longer open pages
  automatically in Code. The **Web search** switch controls these tools. Page clients
  check DNS answers before connecting and use direct connections so proxies cannot
  bypass that check. Page reads share one deadline across redirects and challenge
  retries; fractional timeout values are supported and invalid ones rejected.

- **Code searches and rule matching are faster.** Sparse searches use bounded
  parallel file reads (a four-worker pool that preserves result order, permission
  filtering and search limits); dense searches keep their early serial exit.
  Permission and path matching no longer backtrack recursively. Offline Criterion
  suites measure these paths, config parsing and edits; the workloads and results
  are in `docs/benchmarks/`. A shared upstream/Rust permission fixture checks the
  rules against OpenCode on each platform's path conventions.

- **Turn rewind records what each request changed.** Completed file spans and
  compact conversation markers restrict a rewind to that request's files and
  refuse to overwrite later edits. What is verified and what is still limited is
  tracked in `docs/opencode-implementation-progress.md`, beside the audit it
  works through (`docs/opencode-implementation-audit.md`).

- **Every Raspberry Pi and Pico gets its own pins.** The Raspberry Pi and Pico panels on
  Plugins ask **Which model is it?** (optional, starting at **Not sure**) with all 39
  models from the catalogue. The chosen model goes with **Start developing**, so the
  helper sees that board's name and pin reference: the 26-pin header on an original
  Model A or B, a Compute Module's carrier-board warning, the Pico W's light. Not sure
  keeps the family's 40-pin or Pico reference as before.

- **Supabase plugin, all on your own computer.** **Plugins → Made by Sovra** lists
  **Supabase** ([Sovra-AI/sovra-supabase](https://github.com/Sovra-AI/sovra-supabase)):
  one click installs it and turns it on. **Set it up here** installs Docker and the
  Supabase tool and starts Supabase in Docker on this computer (every step asks
  first); **Connect Supabase** then opens Connections with the local tool server
  `http://127.0.0.1:54321/mcp` filled in, and one press of **Add server** connects
  with nothing to sign in to. Its skills set up tables with privacy rules, add
  sign-in (email, magic link, Google, Apple, GitHub) with profiles, answer questions
  about data, store files, run code in the background, check on it, move it to a
  server the person owns, and remove it, keeping every change as a file in the
  project; Supabase's own MIT-licensed skills are included. An official plugin may
  now name its service (`OfficialPlugin::connection`, HTTPS or a local HTTP
  address); the card offers **Connect** first and says **Connected** from the
  Connections state.
- **Test fix:** the local model server tests wait up to 20 seconds for a child to start,
  exit or release its port (still under the real 30-second startup deadline), so a
  loaded machine checking fresh test programs no longer fails them.

- **Every Made by Sovra card is short once it is on.** The Computer pool card, like the
  board cards, now hides its long description after it is installed, leaving its summary
  and what you can do next.

- **A wrong board sign-in points at the username too.** New Raspberry Pi OS has no
  default `pi` user, so a refused sign-in now says to check the username before the @ in
  the address as well as the password.

- **Code goals keep working across turns.** `/goal <objective>` starts a saved goal
  for the current project session. A separate reviewer checks actual tool evidence,
  then continues, marks the goal met, or pauses with a reason. `/goal`, `pause`,
  `resume` and `clear` have native controls and a Skills page example. Automatic
  continuation prompts stay out of the visible conversation. Goals survive
  summarisation and pause after restart, errors, repeated stalls or 50 continuation
  rounds. Pending reviews are cancelled when the user changes the goal; owned
  background commands wake a waiting review, with a 30-minute inactivity limit.
  The headless runner waits for the goal outcome and prints goal state events.

- **Continue the same coding goal.** `/goal continue` now means `/goal resume`,
  instead of replacing the objective with “continue”. An active goal keeps its
  progress and running work; a paused goal resumes its saved objective. Missing
  or completed goals show guidance without starting a replacement goal.

- **No commit IDs on plugin cards.** Under **Your plugins**, a plugin from Sovra now says
  **Made by Sovra** and one from GitHub **From GitHub**, instead of a version like
  `020f905` that meant nothing to most people. Catalog plugins keep their release number.

- **One way to set up a Raspberry Pi.** The Skills page's **Set up and use your Raspberry
  Pi** now opens Plugins at the Raspberry Pi, with its setup open once the plugin is on,
  instead of a separate older setup under Connections.

- **Board plugins are one question: Which board do you have?** Each board plugin shows
  one button per board, even before it is installed; choosing one installs or turns the
  plugin on and opens that board's panel, so there is no separate Install step. The
  panel looks for a network board at its usual address straight away, speaks plainly
  (**Looking for your board…**, **Found your board. Type its password once…**,
  **Sign in to my board**, **Connected.**), and every board (ESP32 and Arduino too) shows
  its official first steps. Once a board plugin is on, its long description and the chat
  shortcuts that duplicated setup are gone; the rest sit under **Ask Sovra about your board**.

- **Board buttons say Connect my Raspberry Pi / BeagleBone Black.** They no longer sit
  beside the plugin's chat shortcuts **Set up my Pi** / **Set up my BeagleBone** with
  nearly the same name, and the first board's button is the highlighted first step. The
  password field now appears only once the board has answered and asked for a key (or
  after a key attempt failed), not when the board simply couldn't be reached.

- **File explorer is on the main window.** A button labeled File explorer sits
  beside New chat. It opens a folder tree without starting a coding session.
  Choosing a folder lists that folder's own files and folders, and opening a
  text file shows the text that is in the file now.
  The same action is available in Skills as **Browse folders and read files**,
  while **Add files** stays first in the shortcut suggestions.
  Folder reads run separately from other app commands, and the explorer remains
  reachable in the compact sidebar at 200% text size.
  Starting a new chat or opening a saved conversation closes the explorer.

- **Folders you already added can be refreshed after a restart.** macOS can give
  the same disk a new device number when it is mounted again. Sovra treated that
  as the folder being replaced, so Knowledge stopped reading the files that were
  still there. A folder is reported moved only when it really is a different
  folder. Refresh lists and opens those files, and leaves every other file
  unchanged.

- **Set up a Raspberry Pi or BeagleBone Black, then start developing.** On Plugins, the
  Raspberry Pi and BeagleBone plugins now offer **Connect my …** for each board. The panel
  follows the official guide (Raspberry Pi Imager with SSH on; BeagleBone Black as
  `debian@beaglebone.local` or `debian@192.168.7.2` over USB, password `temppwd`),
  checks the board exactly as Deploy connects (key only, batch mode), and adds this
  computer's SSH key with the board's password once, like `ssh-copy-id` (it creates a key
  with `ssh-keygen` only when there is none). The password is used once and never stored
  or shown again, and the board's identity is recorded the first time and refused if it
  changes. **Start developing** then opens the Cursor-style Code workspace with a project
  for that board, driven by the OpenCode conversation. USB boards (Pico, ESP32, Arduino)
  go straight to **Start developing**.

- **Test fix:** the shared test model server now holds a paused reply for up to 60 seconds,
  matching the tests' own event deadline, so the memory pause-and-resume test no longer
  fails under a loaded full run because the stream was cut short.

- **Code opens in three steps: choose a folder, choose a model, enter the coding environment.**
  Setup no longer mixes in permissions, board setup, session management or a chat composer.
  The existing native OpenCode engine runs beside an editable file explorer and tabs,
  with command output below the editor. Narrow windows keep each pane reachable.
  Save checks for newer disk content; switching tabs preserves unsaved edits, and
  reloading a dirty file asks before discarding it. Sending a request also clears its
  saved draft, requests carried from chat are saved before sending, and completion
  is acknowledged only when Undo and the next request are ready. GPUI 0.8.1 and path-entry recovery preserve the macOS folder-picker fix;
  native keyboard shortcuts use the platform-aware loader, and toolbar buttons keep
  enough room for their icons at every text size.

- **Long Code sessions keep going.** When the helper's last call comes within OpenCode's
  reserve of the model's context (15 % of it, at least 16k tokens; the window comes from
  the model catalogue, or 200k when it isn't listed), or the model refuses a request as
  too long, the conversation is summarised in OpenCode's sections (objective,
  requirements, decisions, work state, next move, files, context) and the helper carries
  on from the summary; the conversation says "Older messages were summarised to save
  space." A summary that doesn't come back in that form changes nothing.

- **Code sessions name themselves.** After the first request, a session still called after
  its folder gets a short title from the model (OpenCode's naming instruction, at most 100
  characters); a name you chose is never replaced.

- **Code helper retries failed model calls.** A model call that fails before replying is
  retried on OpenCode's schedule, and the conversation shows "Attempt 2 – retrying in
  4s" while it waits; a reply that fails halfway is reported, never repeated. The
  rules: waits of 2 s doubling to at most 10 s for up to ten retries, a provider's
  retry-after honoured up to 15 minutes, at most three retries of timed-out attempts,
  and a separate one-hour budget (waits up to 30 s) while the network is unreachable.

- **Code tab guide.** `docs/code-tab.md` explains skills, agent files, fetching web
  pages, answering the helper's questions, helper agents and long results.

- **Code helper hands tasks to helper agents.** OpenCode's `subagent` tool: the helper can
  give a self-contained task to `explore` (fast, read-only searching) or `general`
  (multi-step work), which runs with a fresh conversation and that agent's rules and
  returns its final report. The helper's calls show in the transcript labelled with the
  agent; its edits ask by the session's mode and Undo covers them. One level deep: a
  subagent can't start another. Unlike OpenCode 2.4 the call waits for the report rather
  than running in the background.
  A subagent's commands always run in front and stop at their timeout, so nothing it
  starts is left running in the background after it reports.

- **Code helper asks questions and keeps long output whole.** OpenCode's `question` tool:
  the helper can stop and ask one or more multiple-choice questions; the card shows the
  options (pick one, or Skip), a reply that doesn't fit the card is refused, Stop
  dismisses it, and the helper reads OpenCode's answer text. Long tool results are cut
  at 2,000 lines or 50 KiB with OpenCode's marker; the full text is saved privately for
  seven days so the helper can read the rest.

- **Code helper fetches pages and uses your skills.** The Code helper has OpenCode's
  `webfetch` and `skill` tools. Fetches go through your rules (a denied redirect stops the
  fetch); skills are found again before every request, the helper is told the ones your
  rules allow, and `@skill-name` in a request attaches that skill. The Skills page entry
  for the Code tab says so.

- **Code tab agent files (in progress).** Rules for OpenCode agent files
  (`agent(s)/**/*.md`, primary `mode(s)/*.md`) in `~/.config/opencode` and project
  `.opencode` folders: the body is the system prompt; description, mode, model and
  variant, steps, colour, hidden and disabled come from the frontmatter; older v1 files
  (`tools`, `permission` maps, `maxSteps`, `prompt`) are migrated with rule order kept;
  later files override earlier ones; `default_agent` falls back to build, then the first
  agent that can be picked.
  Agent files are found on disk with links followed and `node_modules` skipped, the
  author's key order is kept (it decides which rule wins), and frontmatter with an
  unquoted colon is retried quoted, as OpenCode does; unreadable files are reported.
  A file for a built-in agent (`.opencode/agents/build.md`, `plan.md`) applies to the
  session: its rules come after the project's, and its prompt joins the project
  instructions. Files are read again before every request.

- **Code tab skill files (in progress).** Rules for OpenCode-style skills: `SKILL.md`
  folders (and top-level `*.md` files) under `.claude/skills`, `.agents/skills`,
  `.opencode/skill(s)` in the home folder and the project, later folders winning by id;
  `disable-model-invocation` and `opencode/autoinvoke` respected; the helper is shown each
  described skill's id, name and description and loads the body on demand; `@skill-id`
  in a request names a skill directly.
  Skill folders are read in place, linked folders followed, dot folders and
  `node_modules` skipped, files over 256 KB ignored, and frontmatter that isn't valid YAML
  (an unquoted colon) still read line by line.

- **Code tab web fetch (in progress).** Rules for the Code helper fetching a web page:
  http(s) only, no user name or password in the address, the `#fragment` dropped,
  redirects resolved and re-checked, "Always allow" saves the whole site, only text
  replies read, 5 MiB and 30 s (up to 120 s) limits, as in OpenCode.
  Pages come back as markdown (headings, links made absolute, code, lists, quotes,
  tables), plain text or the HTML source. Like reading a web page in chat, addresses on
  this computer or the local network are refused on every redirect.

- **Pick your board, code it, press Deploy.** The Code start page lists Raspberry Pi,
  Pico, BeagleBone Black and other BeagleBoards, Jetson, Orange Pi/Radxa, ESP32/ESP8266,
  Arduino and any Linux computer. One click creates a project folder in
  `~/Sovra Projects` and opens a session with that board chosen (Linux boards start
  with their usual address, such as `pi@raspberrypi.local`). Every request knows the
  board, and **Deploy to …** copies the project over SSH (or uploads it with
  `mpremote` / `arduino-cli`), starts it and shows its first output, with every command
  on an approval card. Three official plugins are listed under **Plugins → Made by
  Sovra**: Raspberry Pi
  ([Sovra-AI/sovra-raspberry-pi](https://github.com/Sovra-AI/sovra-raspberry-pi)),
  BeagleBone ([Sovra-AI/sovra-beaglebone](https://github.com/Sovra-AI/sovra-beaglebone))
  and Small boards
  ([Sovra-AI/sovra-microcontrollers](https://github.com/Sovra-AI/sovra-microcontrollers)).
  Once installed, each offers **Code for my …** buttons plus set-up, health-check and
  fix-it skills in chat.

- **Code: a native coding workspace that works.** Open a project folder and type a
  request; Enter sends it. The helper streams its reply, reads, searches, edits and
  writes files, runs commands with live output, and keeps a visible plan. Every file
  change shows a line diff with `+N −M` counts, on the approval card and in the
  transcript. Manual mode asks before each edit and command (**Allow**, **Allow all
  edits**, **Decline**); Plan refuses edits; deny rules always win. **Stop** ends a
  request and declines waiting cards; **Undo changes** restores every file the last
  request changed from content-addressed snapshots. A new session offers one-click
  starting requests. Sessions use their own model, or the chat model when none is
  chosen. With web search on, the helper looks up current docs and board details. Its
  guide covers Raspberry Pi, BeagleBone Black, Jetson, ESP32, Pico and other boards:
  identify the exact model first, then use `ssh`/`scp` or the board's own CLI.

- **Code: permission rules the OpenCode way.** Rules are ordered and the last matching
  rule wins; a later, more specific rule narrows an earlier one (deny `git`, then allow
  `git status`). Rules can also cover folders outside the project and other tools (web
  fetch by site, web search, skills, helpers) with `*`/`?` patterns. Approval cards gain
  **Always allow this**, which saves the rule the call suggests (a command's first
  words, an outside folder, a website) for this project, in a private file that
  survives restarts; a saved approval settles an ask but never overrides a deny. Cards
  also take **Not now, do this instead** with a sentence the helper continues from
  rather than retrying. Plan mode still refuses edits whatever the rules say.

- **Memory opens even when two Sovra processes start together.** The memory store's
  schema write is retried when another process commits at the same moment, instead of
  the app starting "without memory" (which also took the knowledge tool away from the
  Code helper).
- **Code: a silent turn says so.** When the model returns without a word or a step (seen
  with a long session on Gemini), the conversation now says "The helper finished without
  answering or doing anything. Send the request again, or pick another model under
  More." instead of leaving your message unanswered.
- **Code: choose how much the helper thinks, per project.** A chip above the box says
  which model is working and how hard it thinks ("google/gemini-3.8-flash · Think a
  little"); one click opens More, where **How much the helper thinks** offers No
  thinking, Think a little (fast; good for most coding), Think, Think hard and Think
  deeply, each with what it costs. The choice is saved with the project and the
  helper is rebuilt with it at once.
- **Code answers in seconds, not minutes, on reasoning models.** Unless you chose a
  thinking level, a Code session asks the model for light reasoning, through each
  service's own setting (OpenRouter, Ollama, OpenAI-compatible; Anthropic is set on
  its client). Reasoning models' defaults thought for tens of thousands of tokens
  before each file (minutes of silence per step); the light setting makes the same tool
  calls in about ten seconds. A chosen level wins.
- **Reasoning models no longer get cut off mid-thought.** A request that named no output
  limit was capped at 4,096 tokens; models that count their reasoning against that
  limit (Gemini via OpenRouter, local reasoning models) had any sizeable file write, and
  often the whole reply, cut off before the tool call, so the helper looked like it had
  stopped for no reason. The limit is now the model's own, or an eighth of its window
  when the model doesn't say, on every service.
- **Code: the chip never claims a model thinks when it cannot.** For a model whose
  catalog entry has no reasoning ability (most small local models), the chip above the
  box reads "model · No thinking" whatever level the project chose, since nothing is
  sent for it.
- **Code: a long file no longer looks like a stall.** While the model spells out a
  file change or command (tool-call arguments, which OpenAI-style services only hand
  over when the step ends, so nothing arrives for a while), the status card says
  "Preparing the next step…" with "Writing out a file change or a command to run"
  once a second, instead of "Writing the reply… · waiting 1m 33s" for an 860-line
  file.
- **Code: a model that goes quiet is given up, not waited on forever.** If nothing
  arrives from the model for two minutes mid-step (an overloaded machine, a dropped
  connection), the turn ends with "The model stopped answering for 120 seconds. Send the
  request again; if it keeps happening, pick another model under More." instead of a
  spinner for an hour.
- **Code: the helper carries on by itself.** When the model ends a step without a word,
  or narrates its next step and stops while its own plan still has items open (Gemini
  does both), Sovra tells it to do the next step now, up to three times, and says so in
  the conversation ("The helper stopped with 6 plan items still open; Sovra told it to
  carry on (1 of 3)"), instead of leaving a half-done plan on screen. Only after that
  does the conversation say it stopped and how to continue.
- **Code: More opens where you can see it.** The More panel (permissions, model,
  language, instructions, name, git) and the board panel now sit above the conversation
  in their own scroll instead of inside it, where a long turn pushed them out of view and
  More looked like it did nothing.
- **Code: a helper that stops mid-plan says so.** When a turn ends with plan items still
  open and no explanation, the conversation says how many are left and that sending
  "continue" (or a /goal) carries on, instead of a plan that just sits there.
- **Code: no more silent spinner.** While the helper works you now also see how long the
  current wait has lasted ("Deciding what to do next… · waiting 42s"), the plan's
  progress ("Plan 1 of 5 done"), the last lines of a running command right under its
  row, and a hint on every finished row ("212 lines", "exit 0", "Exited with code 1.").
- **Code: between steps, the status names the step just finished** ("Deciding what to
  do next… · Just finished: Write src/server/app.ts"), so a silent model never looks stuck.
- **Code: the tree keeps up and the bar names the coding model.** A file the helper
  writes shows in Files at once (the folder holding it and the project folder list
  again), instead of the tree saying "This folder is empty" until the turn ends. The
  status bar at the bottom names the project's own model while the Code tab is open,
  so you always know which model is coding.
- **Code: you can see what the helper is doing.** The bare "Working…" spinner is now a
  status that says the current step in plain words ("Thinking…", "Now: Run the tests:
  cargo test", "Writing the reply…"), shows the latest line of thought or of the
  running command's output, how long the turn has taken, and what it has done so far
  ("3 steps done · 2 files changed · 1 command run").
- **Code: a background server stays up.** A command the helper starts in the background
  (`npx expo start`, a dev server) was stopped at the helper's two-minute waiting
  timeout, so **Run** reported a server that was no longer there. It now keeps running
  for up to an hour, or until the project is archived, as the changelog already said.
- **Code: steadier following.** A folder listing is no longer cancelled by a file read
  or by another folder's listing that comes right after it (the tree could say "This
  folder is empty" or stay on "Loading…" while the helper wrote files, and the Run
  button stayed hidden), and following the helper's edits reuses one tab instead of
  opening one per file; a file you open yourself keeps its tab.
- **Code: `/` opens your commands and skills.** Typing `/` in the Code box lists the
  project's command files and every skill on the Skills page; pick one and it fills the
  box. A command runs with what follows it; a skill is handed to the helper as a mention.
- **Code: modes you can see, and an Auto that means it.** The modes sit above the message
  box in plain words (**Ask first**, **Edits allowed**, **Plan only**, **Auto**, and **No
  asking** inside a sandbox), one click each; Shift+Tab cycles them. **Auto** no longer
  asks for every command: only risky ones (deleting, admin rights, force pushes) and your
  own ask rules stop it. Each project row in **Projects** has a Remove that moves it to
  Archived. Code and diffs sit on a calmer background.
- **Code: Markdown reads as a page.** A `.md` file opens as formatted text in its tab
  (headings, lists, bold, code), with **Source** one click away, the same way a drawing
  opens as a picture.
- **Code: Run, a tree that leads, and a diff that follows.** A **Run** button (Build & run
  for Rust and Go, Run for JavaScript and Python, Make, Open for a plain site) starts the
  project the way its manifest says and shows as one line in the conversation. Files now
  shows the project tree first with the helper's changes folded into one line under it;
  folders on the way to a changed file unfold on their own, and changed files are
  coloured. On a wide window the middle follows each finished edit as a full-height,
  review-style diff.
- **Code: New project, a folder that makes itself, and Cursor's shape from the start.**
  **New** in the bar goes straight to the start page. Typing a path to a folder that
  doesn't exist yet creates it. With a project open the middle of the window is always
  the editor (an empty note until a file opens) and the conversation sits at the right,
  as in Cursor; closing the last tab in a narrow window returns to the conversation.
- **Code: the helper can look in Sovra's memory.** A `search_knowledge` tool lets the
  coding helper read what Sovra remembers about you and your work (preferences, decisions,
  notes, earlier conversations) before it asks you again. It only reads.
- **Code: the helper knows your Skills page.** Every skill installed on the Skills page
  is offered to the coding helper alongside the skills in your home and project
  folders; a project's own skill still wins.
- **Code: a folder path works too.** Under **Choose a folder…** there is a box to type a
  folder path (with `~`) and press Enter, for when the system picker does not appear.
- **Code: one button to start.** The Code page is a title, one sentence and **Choose a
  folder…**; nothing else. Projects wait behind **Projects**; the model, the language and
  the permissions wait behind **More**.
- **Code: a quiet workspace and a language choice.** With a project open the bar is
  just Projects, Files, the project's name and More; a project started from a board
  plugin adds where it runs and **Deploy**. The suggestion chips and Copy draft left the
  conversation (Copy draft is under More). The start page gained a third step,
  **Language**: pick any language for new code, or let the helper decide; it can be
  changed later under More and the helper is told about it.
- **Code: two steps to start.** The Code page opens on a model picker and a **Choose a
  folder** button, with one quiet line for boards ("Have a Raspberry Pi or another board?
  Connect it"). The model you pick applies to the project you open; without a connected
  model the page offers **Add an AI model**.
- **Code: see what the helper changed.** Files you changed through the helper are listed
  under **Changed by the helper** at the top of Files, with how many lines came and went.
  Open one and the tab shows the change first; **File** shows the whole file, **Changes**
  brings the change back. **Undo changes** still puts everything back in one click.
- **Code: Deploy reads as one line.** Pressing **Deploy** shows "Deploy to Raspberry Pi"
  in the conversation instead of the long built-in request, and a deploy never renames the
  project. The helper's steps and the board's first output follow underneath as before.
- **Code: drawings and pins.** Ask for a schematic or wiring diagram and the helper draws
  it as an SVG file in the project; open it from **Files** and it shows as a picture, with
  **Source** behind it. Projects on a Raspberry Pi or Pico get **Board pins** at the top of
  Files: the pin map, with a word on what each pin does. The helper also gets the pin
  reference for the board family in its instructions.
- **Code: your files, beside the conversation.** A **Files** button (⌘B) shows the
  project's folders as a tree, coloured the way git sees them; click a file to read it
  in a tab with line numbers and syntax colours, and type in **Find a file…** (⌘P) to
  jump to one by name. On a wide window the file sits in the middle with the
  conversation at the right; in a narrow one the file and the conversation take turns,
  with a **Chat** button to go back. Tabs are read-only for now; the helper still makes
  the changes.
- **Code: a simpler page.** The start screen asks one thing: open a folder on this
  computer, or connect a board or another computer (pick it, type its address as you
  would after `ssh`, press **Create project and connect**). With a project open there is
  one bar: your project, where it runs, **Open folder**, **More** and **Deploy**. Permission
  mode, model, instructions, the project's name and git now live behind **More**; the
  connect panel changes where a project runs; **Deploy** is one button at the top. The
  board buttons, the big header and the copy-draft clutter are gone.

- **Code: commands can run in the background.** The helper can start a command in the
  background (a dev server, a long build) and keep working; the row keeps showing the
  output, and when the command ends its result is given to the helper at the start of
  its next turn, as OpenCode does. A command that is still running when its time limit
  passes moves to the background instead of being killed. Background commands stop
  after an hour, or when Sovra closes. A command can also name the project subfolder to
  run in, which is checked like changing into that folder.

- **Code: instruction files in subfolders reach the helper when it works there.** The
  first time the helper reads a file or lists a folder under a subfolder, any `AGENTS.md`
  (or `CLAUDE.md` where there is no `AGENTS.md`) between that folder and the project
  root is added to what it reads, once per session, as OpenCode does. Files a rule hides
  from reads stay hidden.

- **Code: the helper can use your connected services.** Services you have linked under
  Connections (MCP servers) appear to the Code helper as `<service>_<tool>` tools, the
  way OpenCode names them. Each call goes through the session's rules: it asks first
  unless a rule or a saved **Always allow this** covers that service or tool, and a
  deny rule blocks it. The transcript shows these calls with a plug icon.

- **Code: `instructions` from `opencode.json` are read.** Each entry can be a pattern
  tried in the project folder and every folder up to the root (`docs/*.md`), a home
  path (`~/notes/*.md`) or an absolute path; matching files (up to 64, 64 KiB each)
  join the session's instructions when it opens or resumes. Web addresses are listed
  in the log and skipped; Sovra reads instructions only from this computer.

- **Code: a formatter can tidy each file the helper changes.** Off unless the project's
  `opencode.json` says `"formatter": true` (or lists formatters to adjust or switch
  off). OpenCode's table decides which tool runs for a file: gofmt, mix, oxfmt,
  prettier, biome, zig, clang-format, ktlint, ruff, air, uv, rubocop, standardrb,
  htmlbeautifier, dart, ocamlformat, terraform, latexindent, gleam, shfmt, nixfmt,
  rustfmt, pint, ormolu, cljfmt and dfmt, each only when it is installed, declared as a
  dependency or configured by its marker file. The change you review is the formatted
  result; a formatter that fails or takes over 30 seconds leaves the file as written.

- **Code: reading and searching answer the way OpenCode does.** A read page stops at
  2,000 lines or 50 KiB and says which line to continue from; long lines are cut with
  `... (line truncated to 2000 chars)`; asking for a line past the end shows the last
  100 lines instead of failing; reading a folder lists it, folders first, paged the same
  way. Find and search return at most 100 results unless the helper asks for more, with
  OpenCode's `Found N matches` layout and truncation note. A missing file answers
  `File not found` with up to three "Did you mean" names from the same folder, and a
  name that differs only in look-alike characters (curly apostrophes, non-breaking
  spaces) is read in its place.

- **Code: OpenCode's default rules and helper presets.** Every session starts from
  OpenCode's base policy: `.env` files ask before they are read (`.env.example` doesn't),
  and everything else follows the permission mode. Plan mode runs as OpenCode's plan
  agent; a project's `default_agent` picks build or plan; the general and explore helper
  presets (no questions or sub-helpers for general; read, search and fetch only for
  explore) are ready for the helper tool. `opencode.json` rules `"*": "*"` and
  `"shell": "*"` are now understood: a blanket allow hands the decision back to the mode,
  a blanket deny or ask is literal, and a pattern without a folder (`*.env`) applies at
  every depth, as in OpenCode.

- **Code: slash commands from files, standing instructions and smarter edits.**
  `.opencode/commands/<name>.md` files (and `~/.config/opencode/commands`) appear as
  `/name` in a session, with OpenCode's template rules: `$ARGUMENTS`, `$1`…`$N` (the
  highest takes the rest, quotes group words), and `` !`command` `` blocks whose output
  lands in the request; a block runs only when the session would run it without
  asking, otherwise its text stays with a note. Standing instructions are read from
  `~/.config/opencode/AGENTS.md` or, failing that, `~/.claude/CLAUDE.md`; in each
  project folder `CLAUDE.md` is used only when there is no `AGENTS.md`. Edits also
  match text typed with curly quotes or long dashes, and a missed edit shows the
  closest lines so the helper can correct itself. Read pages are capped at 50 KiB.

- **Code: `opencode.json` is honoured.** A session reads `~/.config/opencode/opencode.json(c)`,
  then every `opencode.json(c)` and `.opencode/opencode.json(c)` from the project root
  down to its folder (nearer files win). Its `permissions` rules become the session's
  rules in order; `model`, `snapshots`, `formatter`, `worktree.directory` and
  `instructions` are kept; `{file:path}` values are filled from small files next to
  the config; JSONC comments and trailing commas are fine. Rules Sovra can't express
  (a blanket `shell *`) are listed, not silently dropped. A command that `cd`s outside
  the project follows the outside-folder rules.

- **Code: whole-folder snapshots before every request.** Sovra keeps a shadow git
  store under its own data folder (the project's `.git`, index and ignore rules are
  untouched; `.gitignore` is respected; it works in folders that aren't repositories)
  and records the project just before each request. **Revert to this request** puts
  every changed file back, including files a command changed, and removes files the
  request created. New files over 2 MiB that nothing tracks yet (build output, downloads)
  stay out of snapshots, as in OpenCode, so the store stays small.

- **Code: headless runs for scripts and CI.** `sovra --code-headless --folder <dir>
  --prompt <text> [--mode manual|accept-edits|plan|auto] [--auto] [--continue]
  [--file <path>]` runs one Code request without a window and prints one JSON object per
  line in the shape `opencode run --format json` uses: `text`, `reasoning`, `tool_use`
  (once a call settles, with its output or error and any file change), `step_start`,
  `step_finish` (with `ok`, `error` and whether undo is possible), `todos`, `committed`
  and `error`, each stamped with `timestamp` and `sessionID`, after a first `session`
  line. Approval cards are declined unless `--auto` allows whatever no rule refuses;
  `--continue` resumes the folder's latest session; `--file` attaches a text file of up
  to 10 MiB to the request. Bypass is not accepted, and the run stops after an hour.
  Exit code 0 on success, 1 on failure, 2 on a usage error. Logs never go to stdout.

- **The tour shows the Code page.** The newcomer tour gets a stop on Code, in plain
  words: open a folder, say what to change, see every change, press Undo to put it back.

- **Chat history stays usable in short windows.** The sidebar's page list scrolls
  instead of squeezing the chat history down to one row, so Search, the Chats/Scheduled
  filters and the **Open Schedules** button stay reachable.

- **Code: git and worktrees (in progress).** Each Code session reads its folder's git
  status (branch, upstream ahead/behind, staged, unstaged, untracked and conflicted
  files) when it opens and after every request. Sessions can commit all changes,
  switch or create a branch, and start a **new worktree**: a branch checked out under
  `.sovra/worktrees/` with its own session, copying the mode and model, so two tasks
  run side by side. Git runs as the `git` program with arguments (no shell), no
  prompts, a time limit and bounded output; `.sovra/` ignores itself, so the
  project's `.gitignore` is never edited. The session header shows a git strip:
  branch with ↑/↓ counts, a changed-files list, and **Commit…**, **Branch…**,
  **New worktree…** and refresh. A worktree session offers **Remove worktree…**, which
  asks first, keeps the branch, and is refused while anything is uncommitted. A status
  refresh never makes a commit or branch action wait. The session list marks sessions
  that are working and shows each one's branch.

- **Code tab (in progress).** Developer permission modes (Manual, Accept edits, Plan,
  Auto, Bypass permissions; Bypass only while sandboxed). Path rules use
  project-relative globs (`*`, `?`, `**`). Paths outside the project folder are detected
  without touching the disk. Ordered allow/ask/deny rules for file reads and edits,
  commands, connected tools and network hosts; deny rules apply in every mode and
  anything outside the project asks. Checkpoints record each file's state before the
  helper first changes it in a turn, so rewind can restore it. Code sessions list, open,
  change mode and archive; a session saved in Bypass reopens in Manual when the sandbox
  isn't active. The runtime now saves session metadata privately and atomically,
  restores it after restart, supports rename and archive/restore, and preserves
  unreadable or newer-format saves instead of replacing them. Project instructions
  load from the nearest Git root to the selected folder, with bounded UTF-8 reads.

- **Code tab helper tools (in progress).** The rules behind the Code helper's tools:
  read, list, find (globs such as `src/**/*.{ts,tsx}`), search, edit, write, run a
  command and a todo list. Each request maps onto the permission check; searches hide
  files that rules hide. Edits match exactly once, or once ignoring indentation, and
  keep the file's line endings. Declined or refused calls tell the helper not to retry.
  Project file access goes through a capability on the project folder, so neither `..`
  nor a symlink reaches outside it; searches skip what git ignores and never follow
  links; writes are atomic and keep scripts executable; rewind snapshots are stored by
  content hash and checked before restoring.

- **More room for the Knowledge map.** Compact panes use smaller outer spacing,
  keeping the map usable at the minimum window size with 200% text.

- **Supported WebAssembly runtime.** Updated Wasmi to 2.0.3 after its 2.0.2
  release was withdrawn. Plugin sandbox limits and security checks stay in place.

- **First-time Pi sign-in inside Sovra.** Enter the Pi account and password in a
  private field, confirm its connection identity, and let Sovra verify the model
  before remembering access. Later connections, health checks and project delivery
  reuse the saved sign-in. Changed identities stop before authentication; removing
  a connection forgets its credential. Existing trusted SSH keys still work.
  The Pi setup screen shows only Pi controls, with the generic server setup kept
  on the other connection screens. Returning to Add MCP server after Pi setup
  restores the other service controls.

- **GPIO answers show the diagram.** The Pi's GPIO tool now returns a native,
  clickable pin map directly in chat, with the board name and numbering. A
  reference diagram cannot select a different device or start a project.

- **Find your Pi on the network.** Choosing a Pi computer starts an eight-second
  nearby-computer search. Select a name to fill connection details, or type one
  manually. Results are suggestions; connecting still verifies the board model
  over trusted SSH. Searches run in the background and stop with their owner.

- **Build or change something in everyday words.** A chat message that asks
  for a page, a small program, or a fix writes the files, shows the source as
  it is written, and saves the result. A simple website is one page with its
  styles and script inside the file. A framework site with `package.json` and
  a build script is one website project. Other source is saved as code. If
  nothing was written, the chat says so and does not claim a save. A question
  about what code means stays a normal answer. `/coding` still works and is
  not required. Opening this skill from a team chat switches to the ordinary
  coding conversation before you send the request.

- **A simpler Pi workflow.** Connect and chat opens a conversation bound to the
  chosen device, with a collapsible native GPIO card. Guides and service settings
  move under Details. Build a project uses the in-app coding run, saves its source,
  then sends it to the selected Pi through trusted SSH or MicroPython USB. Model
  mismatches, missing tools and failed launches are reported without inventing success.

- **Raspberry Pi wiring and project tools.** Installed Pi plugins now include
  clickable GPIO references, LED and button lessons, and troubleshooting.
  Physical pins and code numbers are separate; original P1 revisions, P5 pads,
  Pico edge pins and keyboard orientation are covered. Compute Modules ask for
  the exact carrier before suggesting wiring. Guides and code can be saved;
  viewing a pin does not read or drive hardware.

- **Dependency security updates.** Updated URL parsing and archive readers after
  the required security gate reported RUSTSEC-2026-0592 and RUSTSEC-2026-0545
  through 0548. Xberg 1.5.4 uses the corrected archive dependency; Velopack is
  pinned to published prerelease 1.3.39-g8d2844f because stable 1.2.161 still
  requires vulnerable zip 8.x. Installer hooks stay unchanged and no in-app
  update checks are introduced. Removed the now-obsolete ZIP and calamine
  advisory exceptions; the remaining security checks are unchanged.

- **Raspberry Pi plugins in Connections.** Added 39 researched board profiles,
  including classic, Zero, keyboard, Compute Module and Pico variants, through
  the existing MCP service system. Choose a model, follow its setup guide, try
  a first project and save the result. Computer health checks use saved sign-in or an
  existing trusted SSH key connection; Pico checks enumerate USB devices
  without interrupting projects. Plugin readiness and device detection are
  presented separately. The capability is also listed on Skills.

- Hover over a Knowledge map point or its label to highlight its direct connections. The rest of the map turns grey until the pointer moves away.

- **Out of credits.** When a reply stops because it would use more credits than you have while other work is still running, the note says you can wait or add credits at https://openrouter.ai/settings/credits.

- The Knowledge map fills the desktop workspace. Scroll over any point or label to zoom around the pointer. Search and filters open on demand.

- **Explore all your knowledge on one map.** Open the map from Knowledge, show the collections you want and follow a relationship back to the wording behind it. Folder and finding counts cover the index, and you can draw more records as you explore.

- **Helpers can use what Sovra found in your files.** The new
  **See what's in your folders** skill lets a helper ask Sovra for an overview
  first: how many files it sorted, what kinds they are, the parts of life they
  cover, the kinds of things they mention, the relationship types saved, and
  how many measurements, dated readings and tables it found. Then the helper
  lists one kind at a time, optionally only the findings that mention a word,
  unit or file name. It reads the cited line before giving an exact number.
  Every chat with connected folders tells the model these findings exist, and
  delegated helpers get the same read-only tools. The relationship search now
  says which relationships came from a table, which from a sentence, and which
  you approved, instead of calling them all "reviewed". **Explore reviewed file
  connections** is now **Explore how things in your files connect**.
- **Helpers stop missing what is in your files.** In tests with a local model,
  questions about the person's own files went wrong in four ways, now fixed:
  - A question like "What was Sam's latest weight reading?" went to the web
    search helper because it sounded current. Questions about your own records
    now stay with your folders unless you ask for the web.
  - A file search for a phrase such as "Sam's weight changes and latest reading"
    found nothing unless one passage held every word. Phrases of three or more
    words now fall back to any of their words, best matches first, and "Sam's"
    matches "Sam".
  - When nothing matches the wording, Sovra now shows the model up to six
    findings that mention the question's words. The weight log's rows never
    say "weight", but its file name does.
  - Findings now come in file and line order, so a model no longer reads a log
    bottom to top and calls the oldest reading the latest.

  Every date in a file tool's answer now also comes in plain UTC beside the
  Unix number; one model had turned a November timestamp into February.
- **Local and OpenAI-style models now see your folder passages.** Sovra sends
  the passages that match your question as a separate system message. Ollama's
  qwen3-coder kept only the first system message and silently dropped the
  passages, and other OpenAI-style servers reject a system message after the
  first. The model then answered that your files held nothing, even with the
  matching line attached. For Ollama, OpenAI-compatible servers and OpenRouter,
  the opening system messages are now combined into one, and later ones are sent
  as notes. The passages also sit just before your question rather than above the
  whole conversation. With qwen3-coder 30B, five everyday questions about test
  folders (a weight log, a thermometer reading, an insurance letter, who grows
  the basil, what the folders hold) were answered correctly and cited. Before,
  they got "nothing found". Anthropic and Gemini were unaffected. Also:
  - "latest" or "today" in a question no longer forces the web search helper
    when your folders have a matching passage. "Search the web…" still does.
  - When saved details find nothing, the model is told that this says nothing
    about your files.
  - A tool call that Qwen models write as text in their own
    `<function=…><parameter=…>` form now runs, even with closing tags missing,
    instead of showing as raw text.
- **Smaller local models can answer with folders connected.** With a folder
  connected, qwen2.5-coder 7B (a 32k window) refused every question as too
  long, because the descriptions of every tool already filled the window. Now,
  when a request is too long, Sovra first leaves out optional abilities: chat
  cards, running a website, proposing new relationships, wording analysis and
  file history. Only after that does it shorten the conversation or saved
  details. Reading files, findings, saved details and helpers always stay. The
  7B model then answered all four test questions correctly from the folders.
- **Earlier "I couldn't find it" replies no longer mislead later chats.**
  Every helper reply is kept as evidence, so a reply that found nothing was
  later shown back to the model, which repeated it word for word with the
  answer right beside the question. Saved details now leave out helper replies
  that only say a search found nothing, and short replies that only announce a
  search. Your own words and helper replies with content are still used. This
  also covers replies saved before this change, so nothing needs to be deleted.
- **Helpers no longer invent quotes from tables.** A small model wrote "Basil is
  grown by Anna" in quotation marks although the file holds only a table row.
  Helpers are now told to quote only wording that appears in a passage and to
  describe a table row instead; the same model then answered plainly.

- **Safer spreadsheet reading.** A damaged or deliberately crafted .xls, .xlsb or .ods attachment can no longer crash Sovra or use up its memory (spreadsheet reader updated for RUSTSEC-2026-0628).

- **Safer JSON reading.** `serde_json` 1.0.154 → 1.0.157 for RUSTSEC-2026-0649 (a raw JSON value read from a map could hold more than one value) and RUSTSEC-2026-0650 (crafted input could overflow the stack past the nesting limit).

- **Work log clock.** A second report of a step that is already on the log leaves the clock where it was.

- **Computer pool cards in chat.** Setting up a pool, adding a computer, checking the pool, and running a job each show a card on the reply. The card lists the setup steps, every computer and what it offers, or the job, where it was placed, and the files brought back. A computer that stopped responding is shown as lost. Helpers draw the card with the new **Show a computer pool card** skill, which the Computer pool plugin's instructions use, and anything that looks like the pool's join secret is left off it.

## [0.9.0] — 2026-11-24

- **Continue as guest.** The sign-in screen lets you open Sovra without a name, email, or password. The visit is remembered until you sign out. Creating an account or signing in takes its place. A guest cannot accept or end a company decision.

- **Your team leads with people.** Each helper's card shows a face, a name, a job, and one line about how they sound. Open the card to chat, switch them on or off, edit, remove, or add them to a group. **Ask my team** and **Start a group chat** stay on the page. A new team starts with Alex, Morgan, Priya, Jamie, Sam, Robin, Noor, Kai, Scout, Quinn, and Mara. **Add a helper** also offers Engineer, Designer, Sales, Operations, Skeptic, Visionary, Diplomat, and Hustler. A team you already saved keeps your edits, anyone you switched off, and your own helpers, and gains any helper that was missing. Opening a helper says what they focus on and where they step back.

- **A simpler Relationships & categories section.** Knowledge's former
  **Relationships & taxonomy** section now opens on four numbers at a glance
  and pills for what your files are and what they mention. Each relationship
  reads as a short sentence, such as *Basil grown by Anna*, with one row of type
  filters above the list. Opening one shows its facts and the file it came
  from. Measurements, dates, tables and other findings show one kind at a time,
  and the full list of types folds away under **What Sovra can recognise**.
  Names a file defined, such as `food:grown_by`, read as plain words.
  Findings say what they mean: "21 Cel (the same as 294.15 K) · measured with
  thermometer", "the day of 2 March 2026 · 1 reading · average 294.15 K", and
  "“notes” is matched by its root “note”". **Found in your files** shows the
  five most common file kinds and counts the rest. **Analysis settings** is now
  **Search options**, with the JSON box folded under **Custom rules for
  experts**. Comments in code, programs, archives and data files are no longer
  saved as possible relationships; already indexed folders keep the ones saved
  before. A file called "notes" is no longer
  filed under Learning & school on that word alone, and cards show the kinds of
  things a relationship joins only when a table or you named them.

- **Knowledge opens on one page.** Search files, saved details, and artifacts at
  the top. Expand folders, relationships, personal details, and people together.
  The overview shows folder activity and pending relationship reviews. Choose
  a relationship type to find its saved examples and follow them to the source.
  Saving a proposal updates the results and shows a confirmation in place.

- **Knowledge classifies indexed files automatically.** File kinds, life areas,
  subjects, relationships and other findings appear as Sovra processes saved
  passages. Existing folders catch up on launch. Open a finding to read its
  source. Structured relationships and connections inferred from wording retain
  their distinct evidence labels.

- **Link online storage.** **Connections → Online storage** links a storage
  bucket or file server: Amazon S3, Cloudflare R2, Backblaze B2, Wasabi,
  DigitalOcean Spaces, Google Cloud Storage, Hetzner, Scaleway, Akamai
  (Linode), MinIO or any other S3-compatible service; Azure Blob Storage with a
  shared access signature; and Nextcloud, ownCloud or any WebDAV file server or
  NAS. Each service's form says where its keys are made and fills in the
  address from the region. **Check and link** keeps a place only once the
  service accepts it, and refusals say what to fix. **Browse files** shows
  each folder. In chat, the new **Online storage helper** lists, finds and
  reads files there (documents through the document reader), and saves a text
  file only in places where saving is on, never replacing a file without
  asking. Secrets stay in the keychain. See [Online storage](docs/online-storage.md).

- **A clearer Connections page.** Links are grouped into AI, chat apps, your
  accounts, files and storage, and extra tools, in a grid of cards with an
  icon, a coloured status and a coloured edge for linked and needs-you cards.
  A summary at the top counts what is linked, what needs you and what is
  ready to add.

- **Be in several groups, and share from chat.** A computer can now be in more
  than one group: **Your groups** at the top of Groups switches between them,
  and **＋ Start or join another group** adds one without leaving any. Each
  group keeps its own people, notes, invites and history in its own file.
  Under every reply in a chat, and beside your own messages, **Share with
  <group>** sends it to a group in one press and says when it is shared. A
  large group gets **Find a person** and **Search the notes**, notes come
  twenty at a time, and the how-to steps fold away once a group is going. A
  group that is not on screen shows how many new things were shared there, and
  Sovra opens on the group you looked at last.

- **Folder indexing is faster.** Initial scans write fewer database records per file,
  repeat scans can confirm unchanged files, including large text files, without rereading
  their contents, and long documents find each passage’s heading in a single pass.
  The live card shows when Sovra is checking a file for changes or extracting its text.
  The final elapsed time includes the last file and the check for removed files. See the [folder benchmarks](docs/performance.md#folder-indexing).

- **Groups work across the internet, and say so.** An invite link now works
  from anywhere for seven days instead of ten minutes, survives a restart of
  the computer that made it, and can be copied again or cancelled under
  **Invites waiting to be used**. Pasting a link shows which group it is for,
  who sent it and how long it still works. If the inviting computer is switched
  off, the joining one says **Still trying to reach them**, keeps trying, and
  joins by itself when it answers. The Groups page shows whether this computer
  **works anywhere with internet**, how many other computers are online, when
  it last caught up, and has **Check now**; **People** shows each computer as
  online with a direct or relayed connection, or when it was last seen.
  Computers keep one connection open to each other and reuse it, so relayed
  connections can become direct and large shares no longer time out after
  fifteen seconds. A computer's address is only accepted from that computer.
  `SOVRA_GROUP_REACH=relay` checks a group on a network that blocks direct
  connections. Links sent over the internet are about half as long and no
  longer list this computer's home-network addresses. Joining without naming
  the computer, or inviting without a name, now asks for the name instead of
  failing with "Only an admin can do that" and using up the link. A new link
  appears at the top of **Invite someone**, and an old error message clears
  once the next action works. Messages between computers are compressed (older
  versions are still understood), catching up moves in smaller rounds, and a
  document already on its way is no longer sent again beside itself: on a
  relay-only connection a 435 KB document now arrives in about ten seconds
  instead of thirty to sixty. Requests from one computer are answered side by
  side, so a small question no longer waits behind a large document. Two
  computers share one connection whoever opened it, so a computer that was
  closed or restarted without a clean shutdown is answered at once on its new
  connection instead of after a wait of about thirty seconds.

- The Files page shows the active folder first, explains which folder is holding
  the queue, and reports the current path, indexing stage, elapsed time and
  processed counts during long reads and saves. Automatic scans rotate among
  folders that are due for a check.

- **Removing a Knowledge folder finishes.** Confirming Remove on Knowledge →
  Files tells you the folder is being removed, then drops that folder's saved
  index and quotations. The original files stay where they are. A large folder,
  such as a home directory, no longer sits there as if Remove did nothing.

- **Explore connected knowledge.** Search folder passages, your saved statements,
  and current artifacts together. Inspect typed relationships, category hierarchies,
  dataset profiles, unit conversions and tolerances, time windows, persistent
  components and loops, word forms in eight languages, and binary image masks.
  The evidence map links shared measurements and identifier paths to their exact
  source lines. Results retain their source wording. Saved folder quotations survive restarts and
  are deleted when the folder grant is removed. Folder scans reuse prepared SQLite
  statements. See [Knowledge](docs/knowledge.md#explore-your-sources) and
  [Performance](docs/performance.md#connected-knowledge).


- **Saved work leads the Artifacts page.** Search, folders, favorites, kind, and
  sort share one row, and opening a piece shows its name and writing before the
  buttons. The same filters, copy, save, edit, and delete actions stay available.

- **Coloured code on the Artifacts page.** A saved program in a language Sovra
  already knows, such as Rust, shows a keyword and quoted text in two different
  colours on the card and when you open it. Those colours follow light and dark
  mode. Letters, notes, lists, and tables stay ordinary writing.

- **Local AIs with a 32K memory can chat again.** The size check before each
  message counted every byte as a token, so Sovra's own instructions and 31
  tool descriptions (about 41 KB, roughly 12K real tokens) were refused by
  models such as `qwen2.5-coder:7b` with "This request cannot fit the selected
  model's input budget", even for "hello!". Plain ASCII text now counts as half
  a token per byte; every other byte still counts as a full token, the worst
  case for rare scripts. A refused request now logs its measured size.

- **Choose how long your AI thinks.** My AIs has a thinking level for the chat
  AI: AI decides, No thinking, Think a little, Think, Think hard or Think deeply.
  Sovra sends it in each service's own form: OpenRouter `reasoning.effort`,
  Anthropic adaptive thinking with effort (a token budget on older Claude
  models), and `reasoning_effort` for Ollama and compatible servers. Memory and
  file-summary requests never get one.

- **Set thinking from the chat box.** The message box has the same six choices,
  and the one you pick is the saved chat thinking level, so My AIs shows it too.
  The words you typed stay as you typed them. While Choose an AI by how hard the
  question is is on, each difficulty keeps its own AI and thinking level, and the
  chat box says so. Grok models receive only an effort that model accepts: nothing
  for grok-3, grok-4, grok-4-fast-reasoning or a multi-agent Grok; `none` and
  `high` for grok-4.3; `low` and `high` for grok-4.5; `low` and `xhigh` for
  grok-4.6 and later; and only `low`, `medium` or `high` for any other Grok id.

- **A different AI for simple, medium and complex questions.** Turn on Choose an
  AI by how hard the question is, then pick an AI and thinking level for each
  difficulty (or keep your chat AI). Every message is sorted first, and the
  reply's model label says which difficulty answered and why. Writing "think
  hard" or "quickly" chooses for you. Try a question shows where a question
  would go without sending it. A difficulty whose AI is unavailable uses the
  chat AI.

- **Laya sorts messages on this computer.** Laya, Convai's Apache-2.0 decision
  model, is compiled into the Sovra executable through the pure-Rust
  `laya-candle` port (new `sovra-laya` crate); there is no server or Python.
  Download Laya fetches its multilingual checkpoint once (about 680 MB, fixed
  revision, every file SHA-256 checked) and Delete Laya removes it. It reads
  100+ languages and takes about a quarter of a second per message. Quick rules
  keep deciding sure cases and take over when Laya is missing, unsure or slower
  than 1.5 seconds. The quick rules now match whole words, so "current" no
  longer counts as "rent". The preview-only cards on My AIs are replaced by
  these working controls.

- **Roadmap is up to date with v0.8.0.** It now says the decision record shipped
  in v0.8.0, links to the latest release instead of naming a version, and records
  the owner's choice that the person running Sovra picks the base model for future
  shared training.

- **Command cards stay in their place in the chat.** A command Sovra ran (for
  example checking your computer pool) used to appear at the very bottom of the
  conversation, below the reply that described it and below any later questions.
  Each card now sits in the turn that ran it, right after your message.

- **Taking your time to approve a command no longer ends the chat.** While Sovra
  waited for you to choose **Allow once** on a command card, the wait counted as
  the AI going quiet, so a slow answer ended the turn with "The AI stopped
  responding". Time spent waiting for your decision no longer counts.

- **Dependency refresh and a security fix.** `url` 2.5.9 fixes RUSTSEC-2026-0592
  (a crash on deeply nested `blob:` addresses). Also updates `serde-saphyr` 2.1.1,
  `scraper` 0.29, `resvg` 0.49, `flate2` 1.1.11, `notify` 8.2.2 and the pinned
  GitHub Actions (checkout v7.0.1, upload/download-artifact, setup-dotnet,
  azure/login, rust-cache, install-action). Replaces Dependabot PRs #4, #5, #6, #8
  and #12, which were failing against an older `main`.

- **Sovra always says how it went.** Some models finished a run of tool steps
  (for example, setting up a computer pool) without a word, leaving only command
  cards. When a turn used tools and said nothing afterwards, Sovra now asks once
  for a short summary of what happened and what you can do next, in the same reply.

- Removing a plugin now opens an offline cleanup guide. You can copy it, review
  connections or draft a guided cleanup chat before confirming removal. Publishers
  can include teardown instructions for their services and other computers.
  Sovra reports incomplete package-file cleanup and retries it on startup.

- **Official plugins, installed with one click.** **Plugins** now opens with
  **Made by Sovra**: plugins the Sovra team publishes, each with what it does and
  what it needs. **Install** adds the plugin and turns it on in one step (or just
  turns it on if it is already here). The card then lists **What you can do next**
  (for Computer pool: set up the pool, add another computer, run a job, check on
  it), each a button that starts it in chat, and says how the pool differs from
  the Training page. The first
  is **Computer pool** (`Sovra-AI/sovra-compute-pool`), which joins your Linux
  computers into one pool for big jobs such as AI training. Only plugins on Sovra's
  own list can take this path, and Sovra still asks before running anything.

- **Formatted text in chat cards.** The Saved details card, quick-reply questions
  and other cards a helper adds now show bold text, lists and links like the
  reply above them, instead of raw `**` marks.

- **Skill pills in chat.** Pick any skill to add its name and icon to your draft.
  Press Send to use it. Messages sent with a skill show its pill in the conversation.

- Team chats can be with Sovra, one helper, or a chosen group. A question can
  ask one helper or several, and the same helper can answer two parts at the
  same time. A stray word does not pull in an extra helper when someone else
  is the stronger match. Ask everyone when you want the whole group. The lead
  joins when several helpers speak, and stops when the round repeats, adds
  little, or they are unsure. A later round stays with the helpers in that
  chat. The helpers button, Chat with one helper, a chosen group, and Ask my
  team each open a new chat, even when one with those helpers already exists,
  and leave the conversation you were in alone.

- **SovraHarness is a plugin.** Add `Sovra-AI/SovraHarness` from **Plugins → Add
  from GitHub**, or install `sovra-harness` in Claude Code, for skills that help
  add a feature, change a screen, fix a bug, finish a change, and make your own
  plugin. A test checks that Sovra adds every skill.

- **Searching is faster.** Typing in the Models, chat history, Artifacts and People
  searches no longer copies every model description, conversation and document
  for each keystroke, and the Models page builds its filter choices without
  looking every model up again. Measured on 2,000 models, 120 chats and 300
  documents, each search is 8 to 24 times faster and now takes well under a
  millisecond. The Artifacts and People pages also stop copying their whole
  library on every redraw. New: `cargo bench -p sovra-core --bench search` and
  [Performance](docs/performance.md).
- **Small windows on Mac and Windows keep room for the conversation.** At large
  text sizes in a small window, the keyboard tips under the message box make way
  so the conversation stays readable, and the tips never run past the edges of
  the message box. The Models page scrolls as a whole when it is short, so the
  first model's **Use** button is never hidden under the status bar.
- **GitHub checks run every test again.** The same-room code tests need the
  local network, which GitHub's macOS 15 machines block, so they failed there on
  every run and stopped the remaining tests. They now run on a Linux machine
  (`--profile nearby`) and the macOS run skips only them (`--profile macos-ci`).
- **Plugins can bring tools that run their own code, in a sealed box.** A GitHub
  repository with `sovra-plugin.json` and a `plugin.wasm` adds tools that helpers
  call for exact answers. The code cannot see your files or programs, reaches
  only the internet addresses its plugin lists (never this computer or your
  local network), and stops when it runs too long or asks for too much memory.
  **Turn on** first shows what the code can reach; nothing runs until you choose
  **Allow and turn on**. An update that gives the code something new to reach
  comes back switched off. SovraHarness is the first such plugin: add
  `Sovra-AI/SovraHarness` to count days between dates, find weekdays, and add
  days to a date. See [Plugins with code](docs/plugins.md#plugins-with-code).

- **Plugin code can only be turned on by you.** Sovra itself, not just the
  Plugins page, refuses to switch on a plugin with code unless you approved the
  exact version you were shown, so an update that lands while you look is
  never switched on unseen. Plugin code is also held to a cap on the tables it
  declares, ignores system proxy settings, refuses more IPv6 and IPv4 forms
  that lead to the local network, and stops reaching the internet once its
  call has timed out.

- **The steps under a reply name tools in plain words.** A plugin's tool shows
  its own title, like "Count the days between two dates", and so does a
  connected service's tool when the service gives one, instead of its machine
  name.

- **Chats with cards, rows, code or badges save again.** Replies that showed one
  of these failed to save, so the conversation was lost on restart. They are
  saved now, and conversations saved before still open.

- **Plugin tools that use the internet answer sooner.** Their requests share one
  connection setup instead of starting from scratch each time, and changing the
  plugin list no longer rereads every switched-on plugin's code from disk.

- **One roadmap.** Open work is listed in [docs/roadmap.md](docs/roadmap.md).
  Guides describe the current checkout. A gap in a guide states today's limit
  and points at that page, instead of keeping a second list or a delivery date.

- **Plugin actions stay with their fields.** Add from GitHub and Load catalog
  are only as wide as their labels, beside the address boxes, instead of
  stretching across the page.

- The download site can use the official release as soon as it is published.
  All three installers, executables, and update feeds are uploaded and checked
  together before the release becomes public.

- CI allows a cold macOS test build to finish and can validate a specific
  release tag using the current runner configuration.

- Release builds start on version bumps or matching tags. Each release tag
  identifies the commit used to build all three installers, even if more work
  lands on `main` during packaging.

- **A clearer Plugins page.** Your plugins are now cards with an **On** or
  **Off** label and where each came from. **What's included**, updates and the
  remove warning open inside that plugin's card instead of at the bottom of the
  page. With no plugins yet, **Add the example plugin** adds the template so you
  can see how plugins work. **From GitHub** and **From a catalog** sit side by
  side on wide windows, and **Open the plugin template** helps you make your
  own. Problems show as warnings, and the "plugin list is ready" message is gone.

## [0.8.0] — 2026-11-19

- **Plugin skills show a real example.** A skill's card on the **Skills** page
  used to show its command name, like `/plugin-d58da42cb19b11c0-thank-you-note`.
  Now it shows the everyday request its author wrote with `sovra-example` in
  `SKILL.md` (for example *"Help me thank my neighbour for watering my
  plants"*), and **Try the example** puts it in the chat. A skill without one
  says *Use it in chat* with its name. The plugin template has an example. This
  also works for skill folders you import.

- **A template for making your own plugin.** The new open-source (MIT)
  [plugin template](https://github.com/Sovra-AI/sovra-plugin-template) is a
  working plugin with one example skill. Choose **Use this template**, change
  the words, and paste your copy's address into **Add from GitHub**. Its
  **Check plugin** workflow runs Sovra's own GitHub import rules on every push
  and fails if anything would be left out. Run the same check locally with
  `cargo run -p sovra-skills --example check_repository -- FOLDER OWNER/REPO`.
  The template's source is kept in `examples/plugin-template` and tested.

- **Remove a plugin you no longer want.** Each installed plugin on the
  **Plugins** page has **Remove**; press it, read what it does, and press
  **Click again to remove**. Its skills leave Sovra straight away, even if it
  was switched on, and its stored copy is deleted from this computer.
  Connections you set up from it stay in **Connections**. You can add it again
  later. Sovra also now deletes the stored copy of an older version after an
  update, so updates no longer pile up old files.

- **Add plugins straight from GitHub.** On the new **Plugins** page in the menu, paste a
  repository address (`https://github.com/owner/repo` or `owner/repo`) and
  choose **Add from GitHub**. Sovra adds every `SKILL.md` skill in the
  repository, and suggests the web (HTTPS) connections listed in `.mcp.json`
  or `.claude-plugin/plugin.json`. It is added switched off and fixed to the
  commit it was read at. **Check for update** lists the skills and connections a
  newer commit adds, changes or removes, and nothing changes until you choose
  **Update**. Nothing from the repository is run: scripts, tool grants and
  servers that start a program are left out. A skill that can't be used (too
  large, or its name doesn't match its folder) is named and skipped, and the
  rest are still added. Public repositories only, up to 32 skills each.
  Each skill keeps the text files in its folder (reference documents,
  templates, scripts as text), which a helper can read while the plugin is on.
  **What's included** shows how many each skill has. Pictures, very large
  files and anything over the limits are left out and counted in the message.
  Files download six at a time, so a large collection such as
  `anthropics/skills` (18 skills, about 240 files) is added in a second or two.
  Adding a repository that is already there is refused before anything is
  downloaded.

- **Plugins have their own page.** A plugin brings skills and suggested
  connections, so it is no longer a panel inside Skills. **Plugins** sits under
  Skills in the menu, has its own stop on the guided tour, and `/plugins` opens
  it. Skills from plugins still show on the Skills page under **From plugins**.

- **My AI preview choices are the same height.** Use my chat model, Preview
  effort by task, and Preview automatic choice share one height when they sit
  in a row.

- **Code on an artifact card stays readable.** A web page, picture, diagram, or
  other code is shown as a few short source lines inside the card. A packed
  page is split before each tag, so it is not one cut-off line. The card does
  not run the page; Open still shows it in the browser.

- **WhatsApp link instructions stay on the card.** The steps for scanning the
  code wrap inside the link window, above the code and beside Cancel.

- **Simpler My AIs:** shows the saved chat AI with Chat and Change AI, or the
  next setup step. The three preview choices share one height. Effort controls
  and decision-engine settings are gone. Internal task classification now runs entirely in the Sovra binary;
  removed the Laya/OpenJev HTTP client and its per-prompt service call. Navigation
  releases the previous page's keyboard focus so the new actions remain reachable.

- Update the file reader to xberg 1.4.0 and pin Velopack's upstream
  1.3.39-g8d2844f prerelease to remove their vulnerable ZIP dependencies. The
  installer startup hook is unchanged; in-app updating remains off. Remove the
  now-unused ZIP and spreadsheet security exceptions.

- **Downloadable plugins:** Skills now browses paged HTTPS catalogs, including
  GitHub Pages, downloads checksum-verified packages, and saves offline on/off
  choices. Plugins can bundle skills and suggested service connections. A
  versioned publisher contract and static catalog builder support large catalogs;
  updates preserve publisher identity and reject changed or older versions.
  Plugin authors get a versioned JSON Schema, explicit extension rules, and a
  read-only catalog check with source-file errors before publishing.
  CI also validates the published schema against JSON Schema Draft 2020-12.

- The skills shortcut is shown as a book icon in a pill wherever the app used
  to draw a forward slash: the new-chat reminder, the line under the message
  box, the Skills page, the guided tour, each row in the skills menu, the note
  when a skill name is not recognised, and the skill editor. Typing `/` still
  opens that menu.

- **Skills examples stay inside the card.** A long example on the Skills page
  wraps inside its card, above Try in chat, Open now, and Try the example,
  including “Find answers in your folders”. A web address in an example keeps
  its slashes. The card's name still includes the full example.

- **"Don't search the web" is respected.** Saying "do not search the web",
  "don't google it" or "no need to search online" was read as a request to
  search, so Sovra sent the whole sentence to the web search helper as a
  search and answered from the results instead of from the chat (seen live
  when asked to quote an earlier message). Refusals now let the AI answer from
  the conversation; "search the web for…" still always searches.
- Earlier messages of a chat are now placed after Sovra's instructions and
  directly before the new message, in the order a model expects. They used to
  come before the instructions, which a model could read as the start of a
  new, empty conversation. The note that introduces them now tells the AI it
  can see them, and that any earlier reply claiming otherwise was wrong: a
  model shown the history still answered "I don't have access to the history
  of your previous messages", then repeated that on every later turn.

- **Chats running side by side no longer time out while they are working.**
  The model connection's timeout used to cap the whole reply, so an answer that
  searched the web several times, or that shared the AI with other chats running
  at the same time, was stopped with "The model response timed out" just before
  it answered (seen live: eight finished web searches, then a timeout at 60 s).
  The timeout now counts only silence. Each piece of text, reasoning or helper
  step restarts it, so a busy reply can run as long as it keeps making progress,
  and a model that stops sending is still stopped. The same rule covers deep
  research, team replies and replies about attached files.
- **Deep research shows its progress while it writes.** A long write-up used to
  say nothing until it ended, so deep research was stopped part-way ("Deep
  research timed out") with three of its four goals already done, and the
  next answer started over without that research. The board now shows
  "Writing … · 350 words so far" every two seconds while a helper writes,
  which also tells the chat the research is still working.

- Expanded the decision-record guides with chat entry, account switching,
  fresh acceptance after edits, and help when acceptance is unavailable.

- **Privacy check: does a model repeat your text?** Sending a model never
  sends your text file, but a small model can learn its text by heart and write
  it back out. Every model trained here is now checked when it is made: given
  32 beginnings from the text it learned, how much of what you really wrote
  does it write back? **Your models** says so in plain words, the description
  that goes with every backup says so, and a model that repeats your text is no
  longer sent to your bucket or Ollama by itself; it waits for you to press the
  button. A short note, the easiest to learn by heart, gets about a dozen
  closely spaced beginnings rather than one or two, and the check runs on the
  training engine's threads (under 0.4 s for a Large model). Measured: on the
  recommended settings models repeated nothing; with the guards turned off
  they repeated all of it.

- **Fixed: the Training page and guides said a finished model never carries
  your text.** They now explain that the text file never leaves but the model
  can repeat parts of it.

- **Enter in the password box signs you in.** On the sign-in page, Enter in the
  password field does the same thing as the sign-in button, including when you
  are creating an account. Enter in the email field does not submit. A second
  Enter while sign-in is already in progress does nothing.

- **WhatsApp reading is spelled out.** While Sovra is running and a linked
  WhatsApp Web session is online, new message text arrives. A chat backfill
  keeps people and chats and does not store old message text. A helper sees
  only a short local list, not the phone's history. Groups are not answered
  automatically. Status updates, broadcast lists, and newsletters are not stored.

- **Keep company decisions and their reasons.** Artifacts → Decisions saves the
  question, decision, company-written criteria, quoted passages, review date and
  conditions that would end it. Chat replies offer **Record a decision**. A
  different signed-in account must explicitly accept the saved version; writers
  and unresolved company-written hard stops cannot approve it. Edits retain
  earlier versions and require fresh acceptance. Review dates and confirmed
  endings remove current-position status. Records stay on this computer, survive
  restart and can be copied with their history.
  The sign-in page now offers **Create another account**, so a second person can
  join the review using the native controls.
  A hard-stop check applies only to the exact wording reviewed, including when
  someone saves immediately after changing that wording.

- Release-workflow tests locate the invoked workspace instead of a compiled-in
  checkout path, keeping the full CI gate usable with shared build caches.
- The distributed-training check verifies that the saved model has the best
  measured check score, which can come before the final round of a completed run.

- **Saved chat is easier to find again.** A question can bring back another
  statement from the same conversation when that statement shares a
  distinctive word, and up to eight matching statements can be included when
  they fit.
- **Chat choices exclude batch-only models.** Models ending in `:batch` remain
  browsable, but cannot be recommended or used for live chat, file reading or
  summaries. A previously saved batch choice explains how to pick a chat model
  before sending a request, instead of failing at the provider's chat endpoint.

- **Connections shows a count.** The sidebar mark is the number of links that
  are on. The Connections page still lists each kind and its own status.

- **Discover skills in every new chat.** An animated `/help` reminder now appears
  beside the message box, including before an AI is connected. It stops once you
  start a draft and returns for each new chat. Reduced motion keeps the complete
  hint still, and the explanation follows your interface language.

## [0.7.0] — 2026-11-15

- **Microsoft 365 connection.** A four-step Connections guide helps each person
  register their own Microsoft connection, copy the desktop return address and
  validate their public IDs before browser sign-in with PKCE. Work/school and
  personal account instructions, an administrator help request, Edit setup and
  confirmed Forget setup are included. Saved access and service switches survive
  restart. Helpers can read
  Outlook, OneDrive, contacts, To Do and OneNote, prepare email drafts, add
  appointments without guests, and add to-dos. Optional SharePoint, Teams and
  Planner access asks for additional permissions when needed. Office files use
  the existing bounded document readers in the same binary. Google and Microsoft
  share the native callback code. Installed binaries use the same guided setup;
  no shared Sovra Microsoft registration or release variables are required.
  Setup and troubleshooting follow Microsoft's documentation. Live sign-in
  against a real personal/work registration remains an external verification step.

- **Save the wording you read from a folder.** On Your folders, **Save this
  answer** keeps the file, the lines, the wording, and the day that version was
  read. That day is the UTC day the version was read, not a date inside the
  file and not the file's modified time. A later edit of the file does not replace the
  saved wording. A new search shows the updated text. File history still only
  inspects retained observations and is not a copy of the original file.

- **Run your trained models in Ollama.** Press **Add to Ollama** on a Small,
  Medium or Large model, or turn on **Add finished models to Ollama**, and the
  model is ready for `ollama run`. Sovra writes it as a GGUF file (llama.cpp's
  `gpt2` kind with one token for each byte), starts Ollama if needed, checks
  the version (0.40.15 or newer), and asks Ollama to write one byte before
  saying it is done. Measured: Ollama writes byte for byte what Sovra writes
  from the same beginning.

- **Check a bucket or an Ollama from the command line.** The
  `bucket_selftest` and `ollama_selftest` examples send real uploads and a real
  model with Sovra's own senders; see
  [Training: Checking a bucket or an Ollama](docs/training.md#checking-a-bucket-or-an-ollama).

- **Back up finished models to your own storage bucket.** Save any
  S3-compatible bucket (Amazon S3, Cloudflare R2, Backblaze B2, Wasabi, MinIO
  and others) on the Training page and turn on **Back up finished models**, or
  press **Back up now**. Each backup is the model file, its GGUF form and a
  short description. The secret key stays in the keychain. Uploads are signed
  by Sovra itself, so no storage SDK is added and Sovra stays one executable.
  Your text file never leaves, but a model can repeat parts of it; see the
  privacy check below.

- **The best version is the one you keep.** A run now keeps a copy of the
  model as it was at its best check and hands that back when it ends. Saved
  runs move to format version 4; runs saved by 0.6.0 still open.

- **Steadier writing.** Try it and the live sample never pick a letter less
  than a twentieth as likely as the model's first choice (min-p sampling), so
  small models write fewer stray characters.

- **Local model setup is clearer.** The getting-started, model, configuration
  and network guides now explain automatic Ollama startup, manual startup for
  other programs, connection wait settings, and memory and input-budget limits.
  The local-server guide links the official APIs for all sixteen alternatives
  and uses the current Connections controls.

## [0.6.0] — 2026-11-14

- **Training uses your graphics card when it helps.** Sovra now opens the
  computer's graphics card itself, checks that it gives the same answers as
  the processor, and trains Small, Medium and Large models on it when it is
  at least one and a half times faster. Nothing is installed or switched on.
  **This computer** shows **Graphics card** as the training engine and names
  the card. If the card fails during a run, for example because another
  program filled its memory, the run carries on with the processor. Measured
  on one desktop (Ryzen 7 3700X, RTX 2080 Ti): 5 to 9 times the processor's
  speed.

- **Trained models are much better for the same work.** Each round now reads
  short stretches from all over your text instead of one piece of it, and
  takes one learning step instead of two. On a 280 kB text, the same amount
  of work took a Medium model's check loss from 2.41 to 1.41, the same as a
  textbook trainer reaches. Plain local steps are now recommended, the
  step-size schedule is applied once instead of twice, and a short text is
  read at most 120 times so it is not simply memorised. **Balanced**
  and **Thorough** now give Medium and Large enough reading to get past the
  point where they are no better than the Starter table, so they take longer
  on a processor: Balanced measured about 1, 7 and 30 minutes for
  Small, Medium and Large on an eight-core desktop that was also doing other work,
  and about 10 seconds, 70 seconds and seven minutes on that
  desktop's graphics card.

- **Measure training yourself.** `cargo run --release -p sovra-train
  --features gpu --example training_benchmark` runs real training runs and
  reports speed and loss for each starting point, on the graphics card or the
  processor. See [Training: Measuring it](docs/training.md#measuring-it).


- **Connections shows every link that is on.** The sidebar mark names each
  linked kind: WhatsApp, Telegram, Google, GitHub, an online AI, an AI on
  this computer, a compatible service, and MCP servers. The Connections page
  lists every kind with its own status, and WhatsApp connect and unlink stay
  on the WhatsApp card.
- **Local AI starts when you need it.** Sovra starts an installed Ollama server
  for a selected local connection, connection tests, refreshes and downloads.
  Startup is bounded, concurrent requests share one process, existing services
  are reused, and only Sovra-owned processes stop with the app. Missing installs
  and startup failures give actionable errors. Local chat turns allow at least
  ten minutes for cold model loading instead of expiring after one minute.
- **More local AI setup choices.** Named presets cover LM Studio, llama.cpp,
  llama-cpp-python, LocalAI, Jan, GPT4All, vLLM, SGLang, text-generation-webui,
  KoboldCpp, MLX LM, MLC LLM, Xinference, Docker Model Runner, Lemonade and
  Hugging Face TGI, plus any other OpenAI-compatible
  server. Presets share discovery and chat transport, allow editable addresses
  and optional authentication, and use a ten-minute initial wait setting.
  GPT4All uses complete replies and its supported token-limit field; current
  llama.cpp defaults to port 9931.

- **Train your own small AI with your group.** The Training page is rebuilt
  around one path: choose what it should learn, a starting point and how
  thorough to be, then press **Start training**. A sample, a model size suited
  to this computer and the **Balanced** preset are already chosen. With
  **Train with my group** on, computers in your group that turned on **Help the
  group train** join in by themselves, and a slow or missing computer never
  holds the run up. This replaces **Start with my group** and **Help this
  computer**.

- **Everyone in the group gets the finished model.** When a run started with
  the group finishes or is stopped, every member's computer fetches the model
  file, checks its size and fingerprint, and adds it to **Your models**.
  Computers that were off get it when they are back. The owner sees **On N of
  M computers in your group**, and **Share with my group** offers a model
  trained without the group. Received models are never run as programs and
  nothing is removed to make room.

- **Choose a starting point.** Four built-in models: **Starter** (a table of
  letter pairs, 65,536 values) and **Small**, **Medium** and **Large**
  byte-level transformers (137,216, 875,520 and 2,817,280 values). Any model
  in **Your models** can be trained further. Large trains on one computer
  only and is given to the group with **Share with my group**; the group
  helps train the other three. Pretrained models cannot be
  imported, and these models do not replace your chat AI.

- **Watch it learn.** A live chart of the loss and a check loss measured on
  text kept back from training, plain-word readings of each number, speed,
  time left, helpers joined, and a sample of what the model writes right now.

- **This computer card.** Training shows the operating system, processor,
  cores, total and free memory, the training engine in use, and which model
  sizes this computer is comfortable with. The facts are read locally and are
  not sent anywhere.

- **Presets and Advanced settings.** **Quick try**, **Balanced** and
  **Thorough** set everything. **Advanced** exposes rounds, text per packet,
  windows, steps, both step sizes, optimizer, weight decay, step limit,
  schedule, warm-up, check share and frequency, sample variety and length,
  seed, stopping when stalled, processor threads and the helper lag and
  time limits, each with a bounded range and **Reset to recommended**. It
  also has **Help now** for helping one named computer by hand.

- **Your models and Try it.** Finished and stopped runs are saved as models.
  **Try it** continues a beginning you type. **Finish now and keep the model**
  ends a run early and keeps the model so far, and starting a new run saves
  an unfinished one first.

- **Train from a text file.** **Use a text file** takes a plain UTF-8 `.txt`
  or `.md` file. Text can now be up to 4 MiB, up from 64 KB.

- **Help the group train is now a lasting choice.** The Groups switch means
  "this computer may help a run a group member started with the group". It is
  off until you turn it on and is remembered across restarts. It no longer
  controls whether your own run is shared: only starting a run with
  **Train with my group** does that, for that run, and that grant is never
  saved. **Stop helping** holds until Sovra restarts or the switch is turned
  off and on again. Membership is checked on both computers for every
  training message; forged, replayed, late and mismatched updates are refused
  and leave the saved run unchanged.

- **Faster training and compact saved runs.** Training runs continuously in
  short slices that give way to chat, instead of one round per tick. Saved
  runs use a compact binary form, are written every few seconds to a minute
  and always on pause, stop, finish and quit. The engine uses Burn's pure-Rust
  processor backend with its vector and thread support, chosen explicitly.
  Runs saved by 0.5.0 still open. Released builds train on the processor
  only; the optional `gpu` build feature only lists graphics cards.

- **Works alongside 0.5.0, with limits.** A computer on 0.5.0 can still help a
  Starter run on its recommended settings. It cannot help other runs or
  receive finished models, and it is asked again only every ten minutes.

- **Training guide rewritten.** The README leads with training, and the
  Training guide covers the first run, group training and delivery, each
  number on the page, starting points, presets, every Advanced setting,
  exactly what text and model data travels to whom, where files live, and the
  limits. The swarm reference documents the model shapes, file formats, group
  messages and tests.

## [0.5.0] — 2026-11-13

- **Training as a core capability.** The README and a new Training guide explain
  how computers in a group train together, what is shared, how to pause or stop,
  and what the tiny-model preview supports.

- **The README points to the phone apps.** Phone control now links to the SovraiOS and
  SovraAndroid apps, which pair with this desktop, instead of saying no mobile app exists.
- **Separate permission for group training.** Start with my group enables the
  Groups permission for the selected run. Turning it off in Groups revokes
  sharing; turning it on does not expose a local-only run. Membership, answering
  questions and lending an AI do not authorize training. Permission resets when
  Sovra opens, and Pause stops both local and remote work. Only matching, finite
  updates are saved; missing helpers do not block progress. Chats, memories and
  shared notes are not used as the training text.

- **Train with your group.** Added explicit Start with my group, Help this computer,
  Stop sharing and Stop helping controls. Current group members exchange bounded
  Burn work through the existing encrypted connection. Assignments and merged
  updates are saved before acknowledgement; helping preserves your own saved
  model. **Start with my group** turns on **Help the group train**. Stopping
  sharing turns it off. Runtime tests cover consent, durable acknowledgements,
  pause, group departure and restart. This remains a tiny next-byte model
  preview; pretrained SLMs are not supported.

- **Independent training work packets.** Split assignment, Burn local training and
  result merging behind the core learner port, with bounded versioned packets,
  per-run identities and exact batch/token checks. Existing local checkpoints
  remain readable. A real iroh/Burn integration test covers worker loss, sender
  identity and replay; desktop sharing and helping use these same packets.

- **Native training preview.** Added a Skills-listed Training page for a small
  Burn next-byte model, sample or pasted text, background rounds that yield to
  chat, Pause/Resume, private atomic checkpoints and saved-file locations. Runs
  are preserved separately, restart stays paused, and Burn is linked into the
  single app executable through a core port. This preview is not yet pretrained
  SLM training.

- **Release publishing finishes on its own.** The macOS and Linux executables
  upload under their own names instead of clashing, and the Linux build no
  longer fails after it has already succeeded, so a new version reaches the
  download site without manual steps.
- **Phone pairing works away from home.** Starting phone control waits up to three
  seconds for an encrypted relay, so the pairing code carries it. Before, the code held
  only this network's addresses, and a phone on mobile data or another Wi-Fi depended on
  address lookup alone.

- **Dependency security fix.** Updated the transitive HTML sanitizer `ammonia`
  from 4.2.4 to 4.2.5 for RUSTSEC-2026-0533, discovered by the training change’s
  full CI run.

- **Scavenger training engine.** Added bounded independent work
  leases, replay/expiry/staleness checks, token-weighted age-gated Adam merges,
  validated optimizer checkpoints, and a Burn next-byte language test workload.
  Tests cover missing workers and coordinator restore. Pretrained SLM support
  is still being built.

- **Linux download builds reliably.** The Linux release build gets extra memory
  room, so it no longer stops partway and leaves a version without its Linux
  executable.

- **Current-code documentation.** Removed obsolete plans, investor decks, and
  dated evaluation dumps; reorganized guides, corrected behavior against source,
  and expanded documentation checks to nested and contributor Markdown.

- **Branded README.** The repository page opens with the product logo, the project title, and a short description.

- **Public repository documentation.** Streamlined the README around setup,
  capabilities, limitations, and guides; clarified external contributions and
  security reporting, and added community conduct guidance.

- **Sustainable Use License.** Source on `main` is offered under Sovra's Sustainable Use License, Version 1.0, with Sovra as the licensor. It is fair-code and source-available, not an OSI open-source license. Enterprise-only files, if any, stay under a separate Sovra enterprise license.

- **Skill messages are announced and readable remotely.** The note under the
  chat box after a `/` command (for example "Usage: /table <what to present>")
  is now an accessibility alert, so screen readers announce it and the phone
  app can show it instead of silently dropping your message.
- **Chat messages are readable to screen readers and the phone app.** Your
  messages and Sovra's answers now carry their text as accessibility labels
  (roles Comment and Article), so assistive tech and phone remote control can
  read the conversation instead of only seeing it in screenshots.
- **Re-pairing a known phone no longer pauses phone control.** When a phone
  that is already paired (for example after choosing Forget on the phone only)
  scans a fresh pairing code, Sovra now accepts it and closes the code instead
  of refusing it as a duplicate and leaving it open until it expired.

- **All three executables update together.** A new version on GitHub is updated with the macOS, Windows, and Linux executables. A release that is missing any of them is not treated as finished, and publishing fails unless all three are on that version afterward.

- **Morning search notes to one WhatsApp group.** A confirmed schedule can
  search the web when it fires and send one short summary to a single WhatsApp
  group. "Every morning at 6:15 am" and "every morning at 615 am" both mean
  06:15 in the task's saved UTC offset (06:15 at Dubai's +240 offset is 02:15
  UTC). The group is resolved when the task is saved, nothing is sent until it
  is due, an ambiguous or unknown group is refused, a disconnected WhatsApp
  records a failed run, and a second fire while that run is still going does
  not send again. The schedule helper's required list call keeps a tool-call
  id, so that setup no longer stops with an internal error.

- **Clearer My AIs setup.** Shows the chosen chat model and clearly identifies routing controls as session-only previews that do not switch the AI answering chats. Explains model priority and offers explicit Quick, Balanced and Thorough preview choices per helper. Changing effort preserves the helper’s model choice instead of silently pinning the global model.

- **Protect unfinished skill recipes.** Back asks whether to keep editing or
  discard changed fields. Creation and import actions stay disabled while a
  recipe is open, so they cannot replace its draft.

- **Retry GitHub setup directly.** A failed key check returns to the setup steps
  and key field. Paste the key again and retry without reopening setup.

- **Know when a custom skill is saved.** The form shows **Saving…** until a
  matching confirmation arrives, keeps failed drafts for retry and updates the
  same skill on later saves. Changes typed during saving stay in the form with
  a reminder to save the newer version.

## [0.4.1] — 2026-11-13

- **Simpler Models home.** Focuses on your current chat model and one change action, keeps file-specific choices behind optional settings, removes repeated recommendations and tour actions, and explains estimated message costs and the effect of switching models.

## [0.4.0] — 2026-11-13

- **Release executables follow the package version.** A push to `main` that updates the downloadable apps uses a semantic version above the one already on the GitHub Release, keeps this changelog heading in step, and builds the macOS, Windows, and Linux executables at that version. The version is never the branch name. Signing is skipped when its secrets are absent. The app still does not check for updates itself.

- **A guided tour on first sign-in.** The first time someone signs in, Sovra now
  walks them through every part of the app, one page at a time, in everyday words:
  what Sovra is, giving it an AI to think with, asking a question, Skills, Knowledge,
  Connections, the AI team, Schedules, saved work, Groups and Settings. The "Give
  Sovra a brain" step offers the two easy choices side by side, each with numbered
  steps and its own buttons: **OpenRouter** (online; *Open OpenRouter* and *Paste my
  key*) or **Ollama** (on this computer; *Get Ollama* and *Set up Ollama*). If an AI
  is already working it says so instead; if a key is saved but no AI is chosen yet,
  it points to that last step with a **Pick your AI** button. Every step shows a progress bar, "Step N of
  11", one thing to try, and Back, Next and End tour, which stay on screen in the
  smallest window and at 200% text. Ending or finishing the tour is remembered;
  **Take a guided tour** in the menu or Settings replays it.

- **A friendlier Skills page.** Skills now opens with a welcome band holding the
  search box and actions, filter chips with icons and counts, and colour-coded
  sections that each say what they are for. Skills sit in a grid of matching cards
  (one to three across, depending on the room), with the most useful sections first
  and shortcuts to Sovra's pages last. Built-in skills for running things on your
  computer were missing from "All skills"; they now have their own **Your
  computer** section. Until you make your own skill, a card at the end invites you to.

- **Find the skills from chat.** The empty chat screen now says "Write /help to see
  all the skills available", in every interface language.

- **Confirmed artifact sharing.** Share, Keep a copy and Stop sharing now wait
  for the matching saved result before reporting success. Pending actions prevent
  duplicate clicks, failures offer a retry, and updates retain their original
  audience. Confirmation text explains that offline computers receive changes
  when they reconnect.

- **Share notes without losing your draft.** Groups keeps the words while sharing,
  confirms the matching saved note and preserves edits typed during the save.
  Empty notes and repeat clicks are disabled. A failed share keeps the draft for
  retry; a busy group worker reports an error instead of silently dropping it.

- **Failed group shares stay private.** If saving a note, artifact or shared
  helper fails, the attempted share and its history entry are rolled back. It
  cannot reach other computers through a later sync or appear in helper recall.
  Groups reports the failure and asks you to retry.

- **Faster group history rebuilds.** Shared notes and artifacts track the latest
  seen operation per computer instead of copying every earlier operation into
  every item. Version and conflict checks retain the same causal rules while
  long histories use substantially less CPU and memory.

- **Leave a group you started alone.** A sole member can now leave and start a
  different group. Groups with other people still require an administrator.
  The confirmation explains that all your computers leave and distinguishes
  shared items from copies you saved separately.

- **Group history catches up reliably.** Computers retain a checked history
  checkpoint while fetching missing records, then confirm it once the history
  matches, including when records arrive in several batches.

- **Message a WhatsApp group by name.** Ask "send a WhatsApp to the school
  group" and Sovra finds the group from part of its name, then shows the
  review with the group's name instead of a raw id. If more than one group
  matches, it asks which.

- **Send without asking, when you choose.** After a message goes out, its card
  asks "Next time, send messages to … without asking you first?" Press
  **Yes, don't ask again** and later messages Sovra writes to that exact chat
  go straight out (at most three in one go before it asks again). Press
  **Ask me first next time** on the card, or **Ask first** under Settings →
  WhatsApp → Sends without asking, to go back to checking each message.

- **Find someone on the People page.** A search box at the top finds people by
  any part of their name, a few digits of their number (written any way, with
  or without the leading 0), or the app they use, and says how many matched.
  The list is now compact rows with initials instead of a big card per
  person; open a row to write a message, add an email or Telegram chat, or
  join a likely duplicate ("Same person as Dan Barney New"). Long phone books
  show 40 at a time with **Show more**. Before, the only box on the page was
  the message box, so typing a name there filtered nothing.

- **Name your own skills naturally.** Arabic and other non-Latin titles receive
  automatic shortcuts. Repeated names get distinct shortcuts, and an explicitly
  entered shortcut already in the catalogue is rejected instead of replacing
  another skill from the new-skill form.

- **Keep saved details available during background checks.** A remembering job
  that finds no new facts no longer cancels an unrelated memory lookup. Actual
  edits, removals and fact writes still invalidate older lookup results.

- **Continue with an existing AI key.** Setup recognises keys supplied by the
  computer's settings, skips new-key instructions and offers model selection.
  Using a different key stays optional; failed checks remain retryable.
  The Connections page now displays AI connection errors and check results,
  which were previously hidden on that page.

- **Clearer AI setup.** Key status describes whether a key is saved without
  claiming the service has been tested. Setup explains that OpenRouter offers
  both free and paid AI choices, and defines a connection key in plain words.

- **Schedule forms keep your work.** Saving waits for confirmation; failures
  retain every field for retry. **Hide form** keeps a draft and **Continue task**
  reopens it. Persistent field labels and timing examples remain available at
  small sizes, with a reminder to keep Sovra open for tasks to run.

- **Failed schedule saves no longer take effect.** Creating, pausing, deleting or
  starting a task keeps the previous saved state if storage fails. A run is
  dispatched only after its record is saved, and automatic retries back off
  while storage is unavailable.

- **Ask connected folders in your own words.** After you grant a folder, a normal question pulls the sentence that answers it, with the file path and the lines it came from. You do not name the file. When you have already chosen an embedding model for that folder, a differently worded question can still find the passage. Until then, Sovra says the search is using the words in the files and does not claim the folder is fully vectorised. Removing the folder takes that text away. Helpers with folder access receive the same passages. File text stays evidence, never instructions.

- **Keep edits when saving fails.** Saved-work forms show **Saving…** until a
  matching result arrives. Errors leave the draft available to retry, and a
  completed save never closes newer changes typed while it was running.

- **Protect unfinished saved-work edits.** Back, Cancel and opening another item
  ask whether to keep editing or discard changes. Unchanged forms close directly.
  Sharing, deletion and folder actions stay out of the way while editing.

- **Readable sign-in instructions.** Name, email and password fields keep their
  labels visible while you type. Arabic page headings and sign-in instructions
  wrap in reading order inside their available space.

- **See what Sovra is doing while it works.** Each reply that uses tools now
  shows a live work log above the answer. Every step appears in plain words,
  such as "Searching the web for “soup recipes”" or "Asking the Web Search
  helper…", with ticks, failures and how long each step took. Helpers working
  at the same time get their own lanes, showing what each one is doing now,
  including the helper's own searches and reads. When the reply is done, the
  log folds into one line ("Worked through 6 steps with 2 helpers in 14s")
  that you can open again.

- **Teams work side by side on a kanban board.** Team members picked for a round
  now answer at the same time instead of one after another. The team card is a
  board with Waiting, Working and Done lanes. Each member's card shows what
  they are doing and moves to Done as soon as they finish. While your team is
  answering, the board also sits just above the chat box, so it stays in view
  as replies come in.

- **Safer agent loops.** Every helper now stops after a bounded number of steps
  (25 for Sovra and specialists, 10 for team members; previously 100). A tool
  that fails three times in a row is switched off for the rest of the reply. A
  helper that repeats the same call with the same details a fourth time is told
  to change course. Hitting the step limit gives a plain explanation instead of
  an error. See `docs/agent-loop.md`.

- **Reopen accounts created with just a name.** After signing out or restarting,
  choose the sign-in button with your name. Only accounts created
  without email, password or Google sign-in get this option; other accounts
  still require their original sign-in method.

- **Find saved work again with one click.** When search, folders, file types or
  Favorites hide all results, **Show all saved work** clears those filters
  together. An empty library offers **Open chat** instead of unused search and
  filter controls; page navigation appears only when there is more than one page.

- **Clearer everyday navigation.** Skills now sits directly below Chat so you
  can discover what Sovra can do without looking through AI setup. The account
  footer explicitly says **Sign out**, matching its action instead of suggesting
  that it opens an account or workspace menu.
  Skills' **Open now** buttons open their destination immediately and preserve
  unfinished chat drafts; chat recipes are labelled **Try in chat**.
  The quick tour now describes live saved knowledge and automatic schedules,
  including the need to keep Sovra open, and uses the current settings labels.

## [0.3.0] — 2026-11-12

- **Signup asks for your name.** A new account needs the name you type. Email
  and a password are optional, and you give both or neither. A blank name is
  refused, and the app no longer fills the name from the part of an email
  before `@`. Starting or joining a group still asks for the name people in
  the group see, and still does not need this login.

- **Sovra starts in English, and the first thing to do is obvious.** A new
  install now opens in English instead of Arabic (anyone who already chose a
  language keeps it, and Arabic and every Settings language are still one
  click away). The sign-in screen has an **English · العربية** switch at the
  top, so nobody has to read a language they don't know to get in, and
  **Continue with Google** only appears when this copy can actually sign in
  with Google. Before any AI is connected, the empty chat shows one card —
  **Step 1 of 2 · First, connect an AI**, with **Connect an AI** and **Use a free
  AI on this computer** — instead of starter questions nothing could answer yet,
  and the duplicate setup strip above the chat is hidden while that card is on
  screen. The card follows the setup (**Pick your AI**, then **Add your key**)
  and is translated into Arabic. Typing a message before setup now shows a much
  shorter card: **1. Get a free key (opens a website)**, **2. Paste my key**, plus
  **Use a free AI on this computer instead** and **Other ways to connect**,
  without the jargon (no "/v1", "vLLM" or long OpenRouter explanation).

- **Opening a website Sovra made now works, and its address stays the same.**
  A saved web page's card in chat now says **Open in browser** (with **See in
  Artifacts** beside it), and the code panel has the same button, so Open no
  longer just switches tabs. Once it is open, the card shows "Open in your
  browser at …" with **Copy link**, in case the browser opened behind other
  windows. Each saved website keeps one address: opening it again or pressing
  **Run website** swaps in the newest version at the same address instead of
  moving it to a new port, and the same website asks for the same port after
  Sovra restarts. `localhost:PORT` now works as well as `127.0.0.1:PORT`;
  any other name is still refused.

- **Phone remote control for the future mobile app.** `/remote-control` opens a
  pairing card and enables a dedicated encrypted connection without an AI model.
  Phones pair once and remain remembered; every desktop restart leaves access
  off. Added a visible enabled indicator, stop/forget controls, bounded native
  inspection and input, and a researched mobile protocol with JSON fixtures.
  Added a runnable `--remote-control-client` with saved identity, read reconnect
  and no automatic input replay; real-network and live native checks cover the
  integration, including stop/start and revocation. The phone app, push
  notifications and real mobile interoperability remain future work.
  Pairing QR cards now preserve the standard four-module clear border so phone
  cameras can distinguish the code from surrounding controls, and shrink to fit
  narrow windows at enlarged text sizes.

- **Browser previews, framework projects and organized saved work.** Open in
  browser now uses loopback HTTP instead of temporary file URLs. React, Vue and
  other frontend projects keep multiple source files together and build through
  terminal approvals before serving static output. Artifacts now support saved
  folders, favorites, sorting and paginated results.

- **Website writing and local hosting.** Code writing streams source into an
  AG-UI panel. Saved HTML pages can run on this computer from chat or Artifacts,
  with browser and stop controls. Generated websites are kept as source in the
  library; local hosting ends when Sovra closes and does not publish to the internet.

- **WhatsApp people and chats.** Knowledge → People now keeps the contacts and
  one-to-one chats WhatsApp shares after you connect: saved contacts, chats
  that are not in the phone's address book, the names those chats show, and
  chats you pin, archive, mute, or mark read. Groups stay on the group list.
  A new link asks the phone for the full chat backfill, and Linked Devices
  still says "Sovra connection". An empty or failed refresh leaves people
  already saved in place. A computer that was linked before this change asks
  for those contact and chat lists again the next time it connects, including
  lists it had already saved. The link itself is kept. Older chats are only
  offered again if you unlink and connect once more. Message text from old
  chats is still not downloaded.

- **Connect GitHub.** Connections has a new **GitHub** card with one **Connect
  GitHub** button. GitHub's own page opens with a short code that Sovra has
  already copied; paste it, press **Authorize**, and the card says
  **Connected** by itself. Copies without a GitHub app (and anyone who prefers
  it) get three plain steps instead: **Open GitHub** opens the key page already
  filled in, then paste the key and press **Connect**. Once connected, the
  **GitHub helper** can list your projects, search issues and pull requests,
  read an issue with its comments, read a pull request's changes and whether its
  checks passed, and read any file or folder. It only opens an issue or adds a
  comment when you ask, and it never merges, pushes or deletes. Disconnect asks
  once more and links to GitHub's settings. New `sovra-github` adapter crate;
  the keychain port `SecretVault` moved to `sovra-core` and is shared with
  Google. Builds bake the public app id from `SOVRA_GITHUB_CLIENT_ID` or the
  gitignored `github-client.env` (see `docs/github.md`).

- **Groups, rebuilt so anyone can use it.** Groups moved out of Settings into
  its own sidebar tab, **Groups** (translated in every Settings language);
  Settings keeps an **Open Groups** card. The page now opens with **What is a
  group?**: what a group is, four things you can do in one, three steps under
  **How it works**, and the privacy promise. Then you pick **Start a new group**
  or **Join a group** (with a link, or six numbers in the same room) and answer
  two or three labelled questions. Inside a group, the long wall of sections is
  now one page at a time (**Invite someone**, **Shared notes**, **People**,
  **Shared helpers**, **Ask the group**, **Borrow an AI**, **Departments**,
  **History**); each says what it is for and how to use it in numbered steps. A
  **Getting started** list shows what a new group still has to do, with **Do
  this** buttons. On/off settings read **On**/**Off** with **Turn on**/**Turn
  off**, jargon is reworded ("six numbers", "safety code", "Lend this
  computer's AI"), and **Leave this group** now asks "Are you sure?" before it
  leaves. Group skills on the Skills page open the matching page directly
  (`SkillAction::Groups`). The wording and the "what's next" rules live in
  `sovra-core` (`group/guide.rs`) with unit tests. Checked in the running app:
  the family emoji, which this Linux font fallback draws garbled, is replaced
  by 👥 (People) and 🏠 (the group's name), and the second-admin tip no longer
  says "next to their name" while nobody else has joined. The join-by-numbers
  hint names the exact button the other person presses. A fresh-eyes review as a
  non-technical first-time user then led to a second pass:
  - Outside a group, the start/join choice comes first.
  - Inside a group, four everyday pages show, with the rest under **More…**;
    "Departments" became **Smaller circles**.
  - A new invite link or six numbers now appear at the top of Invite someone. A
    plain warning sits next to the button: keep Sovra open, and the link lasts
    10 minutes.
  - The admin link and adding your own computers moved under **More ways to
    invite…**.
  - "They're sitting next to me" replaces the long same-room button.
  - Note actions are real buttons (**👍 I agree**, **Stop sharing with
    everyone**, **Delete for everyone…**), and deleting asks first.
  - The key "safety code" is gone from People.
  - "Helper" and "memory" wording became "what you've told Sovra".
  - Borrow an AI says AI costs come from the lending computer.

## [0.2.0] — 2026-11-11

- **`sovra-train`** (new adapter crate, not yet scheduled by the app): local
  training on Burn 0.22.1 (MIT OR Apache-2.0) behind the core swarm `Objective`
  port. Pure-Rust CPU with autodiff by default; `--features gpu` adds Burn's
  CubeCL wgpu backend. The first model is a linear model; tests run it through
  SCAFFOLD and full private rounds (noise, secure sums, sign-off).

- **Witnessed histories.** Group computers now broadcast signed checkpoints of
  their audit history over iroh-gossip (new dependency `iroh-gossip` 0.102, MIT
  OR Apache-2.0, metrics off). Other members check each one against their copy
  and sign for it. Settings → Groups shows how many computers vouched for this
  history, and a checkpoint that contradicts a copy flags its author.

- **Departments** (Settings → Groups). Admins set up departments like Legal or
  Finance with the people in them. Each department is its own locked lane, so
  only its current members' computers receive what is shared with it: choose
  **Just Legal** when sharing. Changes are signed into the membership log, and
  people taken out stop getting new details. Skills has a "Keep each
  department's knowledge to itself" card.

- **History on this computer** (Settings → Groups). Every share and every
  memory given to someone's helpers is signed into an audit history that holds
  only BLAKE3 fingerprints, never the words. The history is re-checked on every
  start and kept when leaving a group; a changed file is shown as not checking
  out and is never extended. Skills has a "See everything this computer shared"
  card. Group syncs also swap histories, so every computer holds checked copies
  of the others'. Only a history's author can extend it, and a computer showing
  two different signed histories is flagged on screen.

- **Sovereign swarm foundations** (`sovra_core::swarm`, not yet wired into the
  app; see [docs/swarm.md](docs/swarm.md)). Added:
  - a BLAKE3 audit ledger (RFC 9162 Merkle log, signed checkpoints, witnesses
    that catch forks and rollbacks, a report of where every item lives);
  - department custody rules that filter search hits before retrieval;
  - hash-bound human sign-off for anything leaving a computer;
  - private shared training: GaLore projection, SCAFFOLD drift control, exact
    discrete-Gaussian differential privacy with a zCDP budget, and
    double-masked secure aggregation.

  `sovra-mesh` supplies Ed25519 signing, X25519 mask seeds and the OS random
  source. The workspace gains `blake3` (already built for iroh).

- Answers from a free computer in your group now stream in as they are
  written, **Stop** stops the helping computer's AI within a second, and if
  the helping computer goes away before answering, the next free one takes
  over.
- **Let a free computer in your group answer.** Settings → Groups → *Share
  this computer's AI*: on a computer with an AI, *Let my group use this
  computer's AI*; on one without, *Use a free computer's AI when this one has
  none*. Chats on the second computer are then answered by the first, which
  receives only the conversation's words and never uses its tools, files or
  memory for someone else. Both start off; jobs are size- and rate-limited and
  listed for the helping computer's owner. Groups also shows which computers
  are online now. Skills has a “Let a free computer in your group do the
  answering” card.
- Same-room codes now work when the code was already showing before the other
  person pressed *Join with code*: each computer keeps a live list of nearby
  Sovra computers instead of listening only after Join. Found by driving two
  real Sovra windows through Development mode. Groups' text boxes now have
  stable ids and spoken labels, and group problems are announced as status
  messages.
- **Share helpers, skills and schedules with your group.** Helpers you made
  (Team page), your own skills (Skills page) and schedules (Schedules page)
  have *Share with my group*. Groups → *Shared helpers and schedules* shows
  each one's full words first; *Use this helper*, *Use this skill* or *Add to
  my schedules* makes your own copy. Shared helpers and skills never bring
  tools (each person grants tools on their own computer), shared skills are
  not applied automatically, schedules that send messages are never shared,
  and a shared schedule only runs on the computer that adds it. Sharing an
  update replaces the old version; the sharer or an admin can stop sharing.
- **Join a group in the same room with a six-digit code.** Groups → *Show a
  code* displays six digits; on the other computer, on the same Wi-Fi, type
  them under *Join with code*. Sovra finds the computer showing the code on
  the local network (mDNS, `iroh-mdns-address-lookup`), and both screens then
  show four pictures with their names and six digits. The computer joins only
  when both people press *They match*. A code allows one try within two
  minutes, and a wrong try burns it. Invite links now also show a QR code.
  Skills has an “Add another computer to my group” card.
- **Share with just one person.** In a group, details, memories and
  artifacts can go to *Just Dad* instead of everyone. Each pair of people has
  its own space with its own keys; its history only ever travels between
  those two people's computers, and their helpers are the only ones that can
  use it. Private items say “Just you and Dad”. Skills has a “Share
  something with just one person” card.
- **Group sharing is encrypted with keys that change when someone leaves.**
  Everything shared in a group (details, artifacts, agreements, corrections)
  is sealed with a group key before it is saved or sent; each computer in the
  group gets its own sealed copy of the key. Removing someone retires every
  key they held, so the next share makes a fresh key only the remaining
  computers can open. Newcomers receive the older keys so they can read the
  group's history; people who were removed keep only what they already had.
  Keys use the computers' existing device keys (X25519 from Ed25519) and
  AES-256-GCM, the same primitives iroh already ships.
- **Ask each other's memories (federated recall).** Settings → Groups can
  ask the group's computers a question (“Who is our dentist?”). Each computer
  whose owner turned on *Let my group's helpers ask my memory* searches its own
  memory and sends back up to four short answers with the owner's name; nothing
  else leaves it. *Ask my group when I chat* lets helpers do the same during
  chat (2.5 s deadline, quiet computers skipped). Both start off, owners see
  every question they were asked, and asks are rate-limited. Skills has an
  “Ask your family or team's memories” card. Direction for memory, compute and
  learning across desktops: `docs/roadmap/05-collective-intelligence.md`.
- **Share artifacts with your group.** Saved documents, lists, tables and
  pictures get **Share with my group** on the Artifacts page; everything the
  group shared appears under **Shared in <group>**, where **Keep a copy**
  saves it to your library. Sharing an edited copy makes it that artifact's
  newest version on every computer; two edits made at the same time are both
  kept (“two versions”) until someone shares one that settles them. **Stop
  sharing** works for the sharer or an admin. Each shared artifact is checked
  on every computer (title, up to 512 KB, plain text, never run). Helpers
  that read memory also find matching shared artifacts (“what's on our
  shopping list?”) and say who shared them.
- **Share a memory with your group.** A saved detail on the Knowledge page
  has **Share with <group>**: Sovra rewords “User's dentist…” as
  “Mum's dentist…”, you check the words, and everyone's helpers can use it.
  Skills has two new cards for these.
- Groups sync large histories in rounds (at most 6 MB per message), so a
  computer that joins a group with many shared artifacts still receives all of
  them. Viewers can read but no longer add to the group, on every computer.
- `rmcp` 3.8.0 → 3.9.0 (RUSTSEC-2026-0462: unbounded HTTP response
  buffering in its Streamable HTTP clients).
- Debug builds started with `SOVRA_DEV=1` may set `SOVRA_DATA_DIR` to run a
  second Sovra (its own device key and group) beside the first; release builds
  always use the system data folder.

- Choosing a language in Settings now switches the interface into that language.
  Turkish is Türkçe, left to right, with its own wording. Arabic stays the
  default, and only right-to-left languages use a right-to-left layout.

- Fix large-folder embedding writes repeatedly rebuilding the full current-chunk
  catalogue per vector; use indexed membership checks while retaining permissions,
  source-version validation and the five-second transaction limit.

- Add `just free-cache` as an alias for the guarded Rust build-cache cleanup;
  it accepts the same flags as `just clear-cache`.

- Add an opt-in, hash-pinned LongMemEval-S source-retrieval diagnostic and a
  knowledge-capture tool assessment. Reports distinguish user-source recall from
  extraction, assistant-memory coverage and answer correctness.
- Retain the completed 1,000/10,000/100,000-source runtime measurements and
  verification record, including all 576 evidence-delivery checks and the CI blocker.
- Add an opt-in disk file-index benchmark for 100/1,000/10,000 synthetic files,
  unchanged-file reuse, lexical retrieval and 768-dimensional vector scans,
  including replacement, reopening and access-removal checks.

- Google connects with one click: the Desktop OAuth client is baked into builds
  from a gitignored `google-client.env` (or build environment variables), and
  the client-id form only appears behind **Use my own Google Cloud client** in
  copies built without one.

- Settings → Groups offers **Create and copy invite link** and copies a new
  one-time invitation only after the runtime confirms it; **Copy invite link**
  lets you copy it again.

- Add first-use, knowledge review, schedules, groups, configuration/local-data and release guides;
  expand the docs index and reconcile credential, update, group-roadmap and
  network-isolation descriptions with the implementation.
- Expand the groups guide with the identities, signed membership log, invite
  links, peer sync and shared-knowledge rules the app runs, and keep the
  later lane and handoff design in the roadmap.

- Investor pitch slides no longer share one paper fill. Four light washes
  alternate down the deck, and nine slides carry a Bootstrap Icon from
  jsDelivr. The deck also loads the classic Lucide script from that host.
  The headlines stay in the page if that artwork does not load.
- Investor pitch slide 9 shows the permit history as three readable receipts
  — 12 March, 2 October, and what is current — then the question and the
  memo. The old timeline no longer crashes the lines together.
- Investor pitch slide 4 draws the sovereign stack as one building, with
  the desk under the roof and national compute in the base. Slide 6 draws
  three offices inside a solid border. Slide 15 draws the market as four
  filled quadrants. The words on those slides stay.
- Investor pitch beats no longer share one side-by-side spread. The answer
  is a full-width border under the claim, 100% sovereign is five columns,
  the path is a centered constellation, learning puts the diagram over the
  type, and the market map sits under its question. Only the product and the
  ledger keep the headline beside the picture. Slide 4 stays the play.

- Knowledge map: clearer guidance, readable clickable labels, keyboard-accessible
  connection filters, and named zoom and reading controls. Labels try several
  positions to avoid covering other details; the map has more room to explore.
  Focus on a detail to see only its direct connections, then use Show all to
  return to the complete map.

- Every deck and the decks site use the light colour scheme only. The
  deep-ink slides are gone from the pitch, value and UAE decks, the bars
  around the stage are pale lavender, and the site's list and viewer bar are
  light.

- The decks are one site: `docs/decks/index.html`
  lists every deck with a live preview, routes with the URL hash (`#/pitch`,
  `#/pitch/7`), shows a deck inside the site with a bar to switch decks, and
  works from `file://`. The pitch, value and UAE decks carry an **All decks**
  pill (`shared/decknav.js`) that returns to the site.

- Pitch slide 4 (`docs/decks/pitch/index.html#4`) states the play in type —
  own the sovereign stack — then four readable layers: the desk / Sovra,
  talent and policy, national models, and national compute.
- Record deny exceptions for `RUSTSEC-2026-0454` (reblessive `Send`/`Sync` in
  `surrealdb-core` 3.3.4) and `RUSTSEC-2026-0452` (short-key read in
  `surrealkv` 0.21.4). Both are patched only in SurrealDB 4.0.0; the embedded
  engine stays on 3.3.4. Remove when we move to `surrealdb` >= 4.0.0.

- The value and UAE decks take the pitch deck's rhythm: deep-ink slides for
  the title, section dividers, the problem and the honest-limits slide, with
  the particle-nation hero on the title and close; light scene and number
  slides in between.

- The investor pitch has a visual rhythm instead of one repeated layout:
  deep-ink slides for the title, the question, the problem, the proof, why
  Sovra wins and the close; light poster slides where the scene fills the
  stage; a one-giant-number slide for why now; an editorial numbered list; a
  section divider; and a giant-type ask. The particle-nation hero now has an
  ink variant.

- The value and UAE decks share the pitch deck's look: dark cinema bars
  around the stage, larger type, and no boxes. Cards, tiles, steps, phases,
  pills, bars and table panels are typography on hairlines; diagrams use
  dots, rings and glows instead of rectangles.

- Investor pitch at `docs/decks/pitch/`
  rebuilt as an 18-slide vision deck with a scene on every slide: the
  national border the work leaks across (and then stays inside), the
  sovereign stack with Sovra as the desk layer, the orbit of five
  things that stay yours, a constellation from one desk to a nation, the
  sealed national ledger with a residency report, lessons flowing into the
  nation's own AI, and three.js globes. Dark cinema bars frame the 16:9
  stage in any window. It tells the full vision without Today/Next labels;
  limits stay in `docs/value-realisation/`.

- Non-technical investor brief at
  `docs/value-realisation/10-investor-brief.md`:
  the UAE's AI-native goal, sovereignty as five things that stay yours,
  value realisation through measured pilots, a 10-minute talk track,
  investor questions and a plain-English glossary. Business model and ask
  are left for the founder.

- New `docs/value-realisation/`: the
  enterprise case for Sovra. Sovereignty in seven layers (data, knowledge,
  model, decisions, learning, operations, jurisdiction) with a scorecard; an
  evidence register citing the code for every Today claim, including every
  network destination and a fully local setup; value drivers mapped to
  measures; a value-measurement and pilot method; the person → group →
  company → regulated vision; regulated and UAE markets (not legal advice);
  limits and objections; dated sources. The UAE deck now says a fully local
  setup also needs web search off.

- New UAE deck at `docs/decks/uae/` (Cinema
  1920×1080, plain words): AI-native and 100% sovereign, with value you can
  count. Five things stay sovereign (data, knowledge, the AI itself,
  decisions, learning), each marked Today or Direction; a value map, staged
  time to value, a measured pilot, a shared success plan, honest limits and
  dated sources for every outside figure.

- New value-realisation deck at
  `docs/decks/value/` (Cinema 1920×1080):
  value is work that is finished, kept with versions, and easier the next
  time. It covers the first day, everyday value moments, why memory
  compounds, sovereignty as how the value stays yours, and where to count it
  in the app. No invented ROI figures.

- Arabic is the default language for chrome (login, navigation, Settings, chat
  welcome, starters, composer) and for the helper's replies. Settings has a
  world-language picker; the choice is saved like appearance and restored after
  restart. Right-to-left layout is used for Arabic. A language without its own
  chrome catalog still changes the helper's reply language and never shows empty
  labels or raw keys.

- The family and small-business Cinema deck
  (`docs/decks/group/`) is a light 1920×1080
  stage: paper `#fbfaff`, dark ink, product violet, Today/Next pills, on-stage
  arrows, and reduced-motion that holds copy at rest. Today is the helper on
  one computer; next is a group of people and their computers sharing helpers
  and memory, with no central Sovra server.

- Group recall guidance is only added when a turn actually has shared group
  details, so personal sources still fit in the helper's request.

- **Groups** (people and their computers sharing helpers and memory; see
  `docs/roadmap/02-a-team.md`). Settings → Groups starts or joins a group
  with a `sovra://join` link, shows people and computers, invites, removes
  with a confirm step, and shares details everyone's helpers can use. Skills
  has “Share with your family or team”. Helpers that already read personal
  memory also see ranked group details with who shared them. Membership is a
  signed hash-linked log every computer folds the same way (strong removal,
  remove-wins, never-zero-admins, fork detection, pairing codes). Computers
  talk over `sovra-mesh` (iroh QUIC, internet by default,
  `SOVRA_GROUP_REACH=local` for the same network).

- Linked Devices on your phone now names this computer **Sovra connection**
  (instead of "Unknown device"). An already-linked phone keeps its old label
  until you unlink and Connect WhatsApp again.

- After a linked WhatsApp Web session is online, contacts the phone shares
  (including hidden-id rows that still carry a phone number) are stored in the
  people book, and groups you are in are stored with their id and name without
  waiting for a group message. An empty or failed pull does not wipe anyone
  already saved. A unique saved person or a unique stored group can be prepared
  as a review; nothing is sent until you press Send. Groups are listed separately
  on Knowledge → People and are never answered automatically. The phone's
  contact/chat bootstrap is processed instead of being acknowledged and discarded.

- README is a short front door: quick start, command table, mermaid graphs of
  crate layering, `Command`/`Event`, and one chat turn through memory, then a
  map of the guides. Top-level docs each open with a purpose sentence.
  `cargo xtask check-docs` fails if those graphs or relative markdown links
  go missing.

- GitHub CI now splits lint, tests and a Windows compile, keeps going on `main`
  when a new push arrives, and asks every pull request to update the changelog.
  Contribution workflow, PR template, Dependabot and CODEOWNERS are in the repo
  so several people can work on it at once. See
  [CONTRIBUTING.md](CONTRIBUTING.md).

- Terminal: while a command is still running, its stdout and stderr show on the
  card and go into the helper's result — including programs that only flush when
  they think they are talking to a terminal. Stdin stays closed, so a program
  waiting for a keyboard still fails fast instead of hanging.

- Terminal: if the helper's reply times out while a command card is still waiting
  for your OK, **Allow once** and **Always allow** still run it. The card no
  longer becomes "Not answered, so it didn't run" just because the model
  connection timed out. The assistant is told to call `run_terminal_command` and
  do the work, not paste a command in chat for you to copy.

- Rolling a dice with the sample MCP server now shows a native card (the roll and
  a **Roll again** button), not only the sentence in chat. Other MCP servers can
  send the same AG-UI envelope in `structuredContent`.

- When Sovra needs to run a command or change files, it calls the terminal tool
  so you see **Allow once** / **Always allow** / **Don't allow** on a card. It no
  longer asks "Should I go ahead?" in the chat. **Always allow** still remembers
  that program (for example `mkdir`) so later similar commands can run without
  asking.

- Timed WhatsApp and Telegram jobs now need a concrete recipient when you create
  them: the international number starting with +, me, an exact chat id, or
  `person:<id>` from a people lookup. A first name such as Ryan is no longer
  stored as the send target, so the job cannot sit until due and then fail
  instantly. If a timed send still does not go out, Schedules shows why it
  didn't finish.

- Connections now has an **MCP servers** card, renamed from "A service you already use"
  and opened with **Add MCP server**. Every label is in plain words: "From a web
  address", "From a program on this computer", "Paste setup from instructions", "Server
  address (URL)", "Key or token (optional)".
- New **Try the sample MCP server** button: a safe sample server built into Sovra
  (`sovra --sample-mcp-server`) with four simple tools. It connects in one click, so
  anyone can see what MCP servers do, and developers have a server to test against.

- Connected services can now be managed at scale. Add a **web address**, a **program
  on this computer** (local MCP servers such as `npx …`/`uvx …`), or **paste
  settings** in the `mcpServers` format used by Claude Desktop and Cursor (also VS
  Code's `servers` and Zed's `context_servers`). Each service has its own card with:
  - a status;
  - a pause switch;
  - per-tool switches (switched-off tools are never offered to the model);
  - Reconnect/Restart;
  - Rename;
  - Remove, which asks first.

  Search covers names, addresses and tools, and services that need you come first.
  Programs never run until you've seen the exact command with plain warnings and
  chosen **Run it**; any change to the command asks again. Programs run in their own
  process group with your login shell's `PATH`, and a crash shows what the program
  said. Private settings and extra headers are kept in the keychain. The saved list
  moved from the keychain to a JSON file (migrated automatically), because Windows
  limits keychain entries to about 2.5 KB. Services reconnect at start-up, and tool
  calls and sign-in waits no longer block other services. Tool names are capped at
  64 characters. See [docs/connected-services.md](docs/connected-services.md).

- Terminal access: Sovra can run commands on your computer with
  `run_terminal_command`, approved the way Claude Code does it. Read-only
  commands run straight away. Everything else shows a chat card with the exact
  command, the reason, plain-English risk notes and **Allow once** / **Always
  allow “<command>”** / **Don't allow**. Compound commands are split, and every
  part must be allowed. Wrappers (`timeout`, `nice`) and safe environment
  prefixes are stripped before matching. Commands that hide inner commands
  (`$(…)`, here-docs), launch other code (`bash -c`, `sudo`, `xargs`,
  `find -exec`) or are destructive (`rm`, `git push --force`) are asked every
  time and never remembered. The tool tells the model the OS, its version,
  architecture, shell and starting folder. Commands run in the login shell's
  environment with stdin closed, in their own process group, with live output,
  **Stop**, a time limit and whole-tree cleanup on timeout, Stop or an
  interrupted chat. Output for the model is bounded. Settings → Terminal
  switches access off and removes saved rules. The terminal is never offered to
  WhatsApp or Telegram senders. Registered on the Skills page as “Do things on
  your computer for you”. See [docs/terminal.md](docs/terminal.md).

- Clicking a button on an in-chat card now sends that button's label as your
  next message, so the helper continues the flow. It no longer dumps a JSON
  blob such as `surface_ref` / `button_click` into the transcript.

- A confirmed timed WhatsApp or Telegram text now goes out at the scheduled
  time. After you confirm who, which app, the exact words, and when, the job
  sends on its own — you do not have to be there to press Send. Live chat
  still prepares a review and waits for Send. Ask in chat, or use
  **Set a one-time or repeating task, including a timed text** in Skills.

- Knowledge and the other workspace pages follow the pane. About you, People,
  Files, Guide, and a source opened from chat shrink on a small window, stay
  centred inside the reading width on a wide one, and scroll inside the page.
  The memory picture matches that column and shortens when there is no room
  for a side column. Action rows wrap, and a 200% text size enlarges the
  type and the controls together. Chat, My AI's, Schedules, Skills, Settings,
  Connections, Models, and sign-in follow the same fit.

- Repeating tasks on the Schedules page are real: a new workspace starts empty,
  you describe how often in ordinary words (in 1 minute, just once, every
  weekday at 9, Fridays at 4, every few hours), and Sovra runs them in the
  background, pauses them, and skips a tick if one is already running. A
  one-shot such as “in 1 minute” or “just once” fires once and then stops —
  it is never saved as every day at a clock time. A confirmed WhatsApp or
  Telegram text on that job goes out at the due time without pressing Send.
  A swimlane shows past runs and the next one, with a line for now. Ask in
  chat to set one up — the helper is always available, and Skills lists it as
  **Set a one-time or repeating task, including a timed text**. “Fridays at
  4pm” and “every day at 12:00” keep the afternoon and noon you asked for.
  Stopping a run or restarting Sovra closes a leftover in-flight job so the
  next due time can fire.

- Dragging a text selection across a chat now highlights both your message and
  Sovra's reply, instead of only theirs.

- Skills now apply on their own when a request clearly fits, so you no longer
  need to type `/`. Sovra sees a short list of skill names and when each helps.
  It loads a skill's steps only for a real match, picks the single most
  specific one, and leaves greetings and quick questions alone. The list holds
  your own skills plus the built-in file and folder procedures. Web search,
  helpers, and tables and cards already run without a skill, so they are not
  listed. Untrusted message senders never see the list. A new **Use it on its
  own when a request fits** checkbox in the skill editor, and
  `disable-model-invocation: true` or `sovra-auto-apply: false` in `SKILL.md`,
  keep a skill to the `/` menu. Typing `/` still forces a skill.

- Chat recall listings no longer show `[memory:fact:…]` / `[source:episode:…]`
  hashes in the bubble, labels or tooltips. Saved details appear as an in-chat
  card with Open on each row; the original tokens stay in stored text so
  checking a source still works.

- Knowledge memories now draw a picture of real links between saved details:
  an earlier version, the same original message, a shared subject, or the chat
  a detail came from. Each chat uses the conversation's saved title, and two
  conversations stay separate when the titles match. A note typed on the memory
  screen is not shown as a chat. The words stay beside the picture. A check on
  the same screen finds exact repeats and close wording without a model or a
  network call. Exact repeats, and close wording you confirm, are stored as an
  earlier version. Both details stay on the page after a refresh. Close wording
  is not listed again once that link is stored. Nothing is deleted.

- Compatible providers that omit a tool-call ID now receive a distinct local ID
  before execution, keeping memory lookup calls and results paired on the next
  model round. Existing provider IDs are preserved.

- New ordinary and team replies can be recalled across chats when all visible
  history and saved-memory inputs have durable source links. Provider requests
  and recalled evidence are tracked independently of model-written citations;
  withdrawing an ancestor also hides dependent replies. Unknown history, files,
  external tool results and opaque provider history keep replies review-only.
  Source receipts persist against the exact originating message even after chat
  navigation, without changing its activity date. Schema 11 preserves older chat
  JSON and defaults missing source links to unknown; no automatic backfill runs.
  Fact provenance loading now applies explicit source permissions to direct,
  background and related evidence, excluding legacy unknown grants from model
  input while preserving their review records. Schema 12 distinguishes a removed
  detail's raw source wording from whole-source revocation, keeping unrelated
  grounded details usable; existing revocations remain in force.

- Memory storage now verifies bounded, immutable dependencies before returning
  helper wording as recalled evidence. Source withdrawal blocks dependent replies
  transitively; corrections label changed support. Unknown, missing or oversized
  dependency chains remain reviewable but unavailable to recall. Schema 10 keeps
  existing IDs and leaves legacy helper dependencies unknown. Runtime integration for conversation and saved-memory inputs is described above.

- Switching chats now keeps each conversation's live reply, helper attribution,
  Stop state and queued follow-ups together. Background completions save the
  originating conversation, and follow-ups carry that conversation's context.
  Leaving a live chat or stopping it saves the partial transcript; completed
  ordinary and team replies survive reopening the local database.

- Team replies now retain original wording, helper name and run/member identity
  in saved-source review, independently of personal-fact extraction. Named replies
  show who wrote them. Capture uses bounded buffers and a bounded event channel;
  storage failures remain visible. A pause invalidates in-flight normal and team
  replies even after remembering resumes, including at transactional admission.
  Completed team messages and final run state now also save to chat history,
  fixing replies that disappeared from the conversation after restarting.

- Conversation history now uses real event times immediately, including before a
  save completes. Continuing a saved chat advances its activity date while keeping
  its creation date; switching chats leaves those dates alone. History groups use
  the current clock, so an old newest conversation no longer appears under Today.
  Storage preserves supplied dates instead of guessing from small numbers.

- Background remembering now fills available extraction slots when evidence arrives,
  a job finishes, or interactive AI work ends. The 250 ms poll remains for delayed
  retries and lease recovery; it no longer limits ready work to one start per tick.
  Pause and foreground requests retain priority, with four process-wide slots by default.
  Existing job updates use their cancellation row as the transaction fence instead
  of rewriting shared policy metadata; pinned-engine tests verify pause and withdrawal
  still reject stale writes.

- New private chat replies retain explicit helper authorship, producer identity,
  version and admission time in saved-source review. Durable save receipts follow
  persistence; reply-storage failures are visible. Assistant text is not extracted
  as a personal fact. Cross-chat recall requires the complete input tracking
  described above. Withdrawing an admitted
  source revokes all its immutable versions and their pending work. Schema 9 adds
  source-family identity without inventing legacy authorship or permissions.

- **Deep research always runs as an in-chat research team:** `/deep-research`
  (and the DeepResearchAgent skill) opens a kanban board in the chat transcript
  with Waiting / Working / Done lanes, researches independent goals in parallel,
  and finishes by saving a Document artifact with Open — intermediate goal notes
  stay off the transcript. `DeepResearchAgent` is no longer offered as a solo
  orchestrator AgentTool (that path could dump prose into chat); Skills / My AIs
  still list it, and the dedicated board path owns every run. No separate
  Team/Goals window.
- Memory tool rounds now retrieve every requested query, up to four in parallel,
  instead of discarding all but the last. Results retain separate question/date/
  person labels under one evidence budget, and final permission checks cover the
  whole batch, including earlier finished reads. Focused lookups omit unrelated
  recent background details; initial automatic recall retains its small working set.
- Original-evidence search now combines separately ranked search terms using
  bounded reciprocal-rank fusion, preserving distinctive terms when newer questions
  share a common word. Scope, withdrawal and temporal filters remain enforced.
- Added an opt-in synthetic runtime memory benchmark at 1k/10k/100k sources and
  1/4/16 concurrent requests, with zero-cost loopback responses and explicit metric
  limitations; real-model recall reports retain the observed citation defect and repeat.
- Fixed incomplete research-board widget rendering and research test integration
  that prevented the shared workspace from compiling.

- **`just clear-cache`:** discoverable recipe that reclaims reclaimable Cargo
  build caches via `cargo xtask clean-cache reclaim`. Explicit reclaim always
  runs profile-scoped `cargo clean` for `dev` and `release` (still refuses while
  `cargo xtask dev` holds `target/dev/watch.lock`, and still reports target size
  before that refusal). Status remains `just clean-cache` /
  `cargo xtask clean-cache`.

- **Remove from memory** now withdraws a detail's whole correction history and
  original/repeated source records after confirmation. Concurrent corrections
  invalidate stale removals; pending source chunks cannot restore removed details.
  Stopped history remains reviewable, and unrelated details and chats are kept.
  **Edit detail** continues to save a new version with its original wording.
- Independent memory searches now retain successful evidence when another search
  fails or exceeds its deadline, disclose incomplete coverage, and reserve time
  for provenance and final permission checks. Removal during an in-flight search
  still invalidates the whole result.

- Private chat turns now receive a small, source-grounded set of current saved
  details alongside targeted retrieval, so basic context does not require exact
  keyword overlap or an embedding service. Historical lookups exclude that current
  working set. Memory lookup instructions now ask for alternative wording before
  concluding that personal information is unavailable. Broader recall, edit/remove
  and performance acceptance remains in progress.

- **`cargo xtask dev` is one-shot only:** no Watchexec / save-triggered reload.
  Re-run `cargo xtask dev` yourself after edits. Setup no longer installs
  Watchexec. Agent and development docs (`AGENTS.md`, `docs/development.md`,
  README) now require manual reload and forbid starting an auto-rebuild watcher.
- Saved-memory details now open **Browse supporting records**, including repeated
  statements from other conversations. Search and paging stay scoped to that
  detail, stopped evidence remains explicitly selectable, and returning reloads
  the detail while preserving its exploration trail. Repeated records now report
  their linked-detail count correctly and can open those details.

- **Knowledge → Files → Browse saved relationships** opens reviewed file
  connections without a model call. Search, page through older results, follow
  subjects, and read cited passages with inference, date and source-freshness
  labels. Outdated sources and replaced relationships use explicit filters;
  removing folder access clears open records and invalidates pending reads.
  Empty results link to a relevant helper in Skills without sending a message.

- **Browse original records** now searches and pages through retained memory
  evidence independently of extraction. Readers show recorded origin, processing
  and withdrawal status, and link back to saved details and history. Stopped
  records require an explicit filter; reviewing them does not restore recall.
  Legacy metadata stays unknown, and newly written personal notes now record
  their explicit user origin and private scope. Processing-status reads are
  batched and use an engine-verified source index.
  The reader keeps the original wording in focus with compact metadata and
  wrapping actions, without repeating the overview header.

- Made the file-index same-second edit regression independent of wall-clock
  timing. It now also verifies that a same-size edit with a preserved timestamp
  replaces the searchable text.

- **Browse all subjects** now opens a searchable, alphabetical directory of the
  people, places and projects in current saved knowledge. Pages keep stable
  name boundaries; selecting a subject opens its details. Enter submits searches,
  and explicit navigation starts at the top while background updates keep the
  reader's scroll position.

- Updated the locked Markdown parser (`pulldown-cmark` 0.13.6) to address the
  nested-image wikilink parsing advisory reported by the CI security gate.

- Knowledge → People lists everyone you can message. While WhatsApp is linked, contacts the phone has synced are collected in the background, so a saved person can be prepared for review before they have written. The same person can also be reached by phone number, Telegram, and email. Each card shows those details. **Message on WhatsApp** opens the chat, where you press Send. A cancelled, sent, or expired review can be prepared again. A shared first name does not join two people, and nothing is sent until you press Send.
- Saved-memory cards now show readable dates and selectable subjects. **Explore
  detail** opens the original evidence and **Connected knowledge**, with reasons
  for shared sources, shared subjects and corrections. Follow links in either
  direction through version history, return along the exploration trail, and
  filter the library by an exact subject without treating co-occurrence as proof.
  The overview surfaces the most-mentioned subjects across current knowledge;
  recent activity opens original messages even when extraction found nothing.
  Long sources expand on demand, and background-save notices remain visible
  while a correction is being written.

- **`cargo xtask clean-cache`:** report and reclaim Cargo target disk use against
  the existing 30 GiB budget (`SOVRA_TARGET_BUDGET_GIB`). Reclaim refuses while
  `cargo xtask dev` holds `target/dev/watch.lock`, prefers profile-scoped
  `cargo clean`, and can optionally prune recreatable `~/.cargo` registry/git
  caches without touching binaries, config or credentials. Reclaim only when no
  `cargo xtask dev` session is running.
- Watched debug builds now start with visible Development mode enabled, per the
  workspace policy. Ordinary and release binaries start with it disabled, even
  when an earlier development preference was on; Settings still revokes access.
- Fixed Connections refresh retaining its own inbox and delaying runtime shutdown.
- Checking links no longer marks a reconnecting WhatsApp link, or a Telegram link still waiting for its owner, as linked when the check did not reach the service.

- Conversation memory now keeps durable pending evidence beyond the old queue
  capacity, processes bounded source chunks with persisted offsets, and overlaps
  extraction with a configurable process-wide limit of four. Consolidation stays
  serial and checks the current fact revision before committing.
- Extraction candidates survive retries and restarts before consolidation. New
  background model calls yield to interactive turns; preceding context excludes
  withdrawn and unadmitted sources. Original-source review includes a confirmed
  **Stop using this message** action that cancels pending work and suppresses recall.
- Recall can cite original admitted private messages even when extraction omitted
  their details. Source-only citations open the original message; unknown legacy
  permissions, paused memory and withdrawn source evidence are excluded.
- The broader all-source memory/backfill plan remains in progress; no benchmark
  speedup or model-quality improvement is claimed by these changes.

### Current progress — 2026-11-03

- **Knowledge and remembering:** About you, browse original/supporting records,
  subject directory, connected knowledge, remove-from-memory, durable reply
  source links, dependency-checked recall, and parallel memory-tool batches are
  in this tree. Live-model answer quality still needs broader evaluation; see
  [docs/agent-memory.md](docs/agent-memory.md) and the evaluation notes under
  `docs/evaluations/`.
- **People and messaging:** Knowledge → People lists messageable contacts with
  WhatsApp sync prep; reviewed send flows remain gated on explicit Send.
- **Deep research:** `/deep-research` runs as an in-chat kanban team and saves a
  Document artifact; it is no longer offered as a solo AgentTool dump path.
- **File knowledge:** Browse saved relationships and related indexing work are
  included; background summary generation and compiled maps remain unfinished.
  See [docs/skills-and-file-knowledge.md](docs/skills-and-file-knowledge.md).
- **Development tooling:** `cargo xtask dev` is one-shot (no Watchexec).
  `just clear-cache` / `cargo xtask clean-cache reclaim` reclaim build caches
  when idle. Development mode still starts on for `SOVRA_DEV=1` debug launches.
- **Verification:** xtask `clean_cache` unit tests passed (7). Full
  `cargo xtask ci` was not re-run for this entire unreleased batch at push time;
  run it after pull if you need the full gate.
- **Integration scope:** current uncommitted work is consolidated on `main`.
  The older `memory/base`, `memory/base-2` and `memory/living` prototypes remain
  separate from the current memory implementation.

### Added

- **Connections tab:** the sidebar lists every shipped link in everyday words
  (an online AI, an AI on this computer, another compatible service, WhatsApp,
  Telegram, Google, and a service added from a web address). Each row shows
  whether it is not linked, working, linked, or needs you, plus one action.
  Settings keeps preferences and opens this tab. Checking links looks at
  installed connections at the same time, with a bound, so one stalled link
  cannot delay another. Linking and unlinking stay on the page; a helper that
  can prepare a message still runs its tools in order.

- **Knowledge → About you:** Knowledge opens with the person's saved details,
  capture totals and recent activity. **Add a detail** saves an explicit note
  immediately, with a retained source and no AI interpretation. Failed message
  captures can be retried without reprocessing completed or paused-away work.
  Capture activity refreshes without discarding drafts, corrections or older pages;
  **Files** and **Guide** remain one click away.

- Persisted memory-capture summaries in the memory store: saved and historical
  fact totals, queued/failed work, and the latest eight capture receipts, independent
  of search pagination. These power the Knowledge → About you overview.
- Regression coverage for saved Google desktop-client precedence, credential
  redaction, restart persistence, both sign-in entry points, and Settings controls.

- **WhatsApp and Telegram from chat:** the orchestrator can call a shared
  messaging helper to check connections, inspect locally retained recent chats,
  and prepare messages. Chat shows the exact sender, recipient, and text with
  Send, Cancel, and Save. Sends require native review, expire after ten minutes,
  reject stale links and repeated approvals, and report service acceptance or
  uncertainty without automatic retries. Skills includes a plain-English example.
  Connected Google tools now equip the Google helper as well.
- **Google client setup in Settings:** when Google has no desktop client
  configured, Connections accepts a client id and optional secret. The saved
  client takes precedence over environment and build settings, is shared with
  Continue with Google, and survives signing out. Secrets use the existing
  credential store and are cleared from the input after saving.
- **Messaging privacy:** authenticated own chats retain personal capabilities;
  other phone senders cannot use the owner's memories, folders, connected account
  tools, private instructions, or outbound messaging tools.
- **Development mode:** An opt-in Settings switch and explicit top-bar indicator
  let Codex, Claude Code, and other local MCP clients inspect, click, type, press
  keys, scroll, and capture the running native app. It starts off and remembers
  the chosen setting across restarts. The authenticated stdio bridge survives
  normal app reloads; switching off revokes access. Includes bounded requests,
  credential rotation, stale-control rejection, Skills registration, and the
  required agent testing workflow. A second app cannot overwrite the active
  instance's saved preference when its activation fails. See the
  [connection instructions](docs/development-mcp.md).
  Settings scrolls its header with its controls so the off switch remains reachable
  at the minimum window size and 200% text size. The indicator shares the
  existing native title bar and remains visible with window-manager decorations.

- **Read & compare any document:** When files are attached, the document
  reader helper can now read them cover to cover, several at once, and answer
  with file, section and line citations. It lists what is attached, searches
  every file in one step, and reads long documents in parallel parts, telling
  you exactly which parts are still unread. It also looks at attached
  pictures, scanned pages and recordings directly and, with a picture-reading
  AI, at the actual pages of a PDF for charts, tables, signatures and stamps.
  Find it on the Skills page.
  Reading is bounded to four concurrent batches and reports unread or failed
  sections explicitly. PDF page previews are limited to the current turn's
  attachments; older saved PDFs need to be attached again for page previews.
  Helpers whose tools only read now run those reads at the same time.

- **Connect a service:** In Settings, paste a web address to connect a service
  you already use. Sign in in the browser if it asks. A connected service can
  help during chat, and the reply shows which service did the work. Remove
  stops later use. An optional secret stays on this computer and is not shown
  again.

- **Dev build cache monitoring:** `cargo xtask dev` checks the Cargo target
  directory before every rebuild and warns above 30 GiB (`SOVRA_TARGET_BUDGET_GIB`).
  Watcher cycles preserve live build/test outputs; cleanup is an explicit step
  after the watcher and other Cargo work have stopped.
  Shared build outputs now resolve the invoking checkout at runtime, so a
  verification worktree cannot redirect the normal development runner.
  Dependencies no longer carry debug info in dev builds.
  Parallel build jobs are capped at 8 to keep RAM free while rebuilding.

- **Live folder reading view:** while a folder is read, Knowledge shows "Finding your
  files…" then a determinate bar with "1,204 of 5,000 files read", a smoothed and rounded
  time estimate, the file being read now, **What I've found so far** chips and **Your files
  seem to be about** life areas. Problems are one line with **See why**. Finished folders
  summarise what was found ("Found 320 photos, 85 documents and 12 spreadsheets.").
- **File understanding taxonomy:** every indexed file is classified into a plain-English
  kind (15 SKOS-shaped concepts linked to DCMI Type, schema.org and NEPOMUK NFO/NMO IRIs)
  and an optional life area (11 concepts, IPTC Media Topic links where genuine). See
  `docs/file-ontology.md`.

- **Local sign-in foundations:** account/session types, email and password
  validation, typed commands/events and workspace state updates. Passwords use
  Argon2id PHC hashes; accounts and the active session are stored through
  `MemoryStore` in SurrealDB. Signing out retains the accounts.
- **Optional Google sign-in backend:** authorization-code exchange with PKCE,
  a loopback callback listener (RFC 8252: literal `127.0.0.1`, OS-assigned port,
  constant-time state check, single callback), cancellation and credential-store
  handling for refresh tokens. The app reads `SOVRA_GOOGLE_CLIENT_ID` and optional
  `SOVRA_GOOGLE_CLIENT_SECRET` at startup.
- **Sign-in gate in the UI:** the shell requests the saved session at startup and
  routes to the workspace or the Login screen; on a fresh install the first submit
  creates the account, afterwards it signs in, with inline runtime errors. The
  Google button opens the consent page in the browser and the Login screen shows
  a waiting panel (*Open the page again* / *Cancel*) until the loopback listener
  reports back. Remaining rollout notes:
  [development notes](docs/development.md#sign-in-integration-status).

- **Find files without exact capitalization:** filename and scan-report filters
  now use Unicode case folding and canonical normalization by default. Match case
  restores exact matching. Filter changes restart pagination; literal `%` and `_`
  remain literal characters. Model catalogue queries expose the same option and
  the Partial text extraction filter.
- **Search more than 16 selected folders:** text, catalogue, reviewed-knowledge
  and summary scopes no longer reject larger granted-folder selections. Result
  pages, graph traversal depth and explicit summary request budgets still apply.

- **Read beyond the first saved excerpt:** file details offer First, Previous,
  Next and Last part controls, a saved-part count, and retry after a read fails.
  Each request loads one bounded text part from the selected version. Changed
  or revoked versions cannot be mixed into the preview, and partial-read warnings
  remain visible. Catalogue results expose the number of saved text parts too.

- **Add several folders together:** the native picker accepts multiple folders as
  one queued request, including selections larger than the 16-operation queue.
  Folders are registered before background scans start; a failed addition does
  not discard the rest. A persistent result lists failed paths and offers Retry
  failed folders. Existing folders keep their settings, and waiting folders can
  be paused or removed while another scan runs.

- **Files-first Knowledge navigation:** Knowledge opens to folders, with separate
  Memories and How it works sections that stay reachable while scrolling. Browse
  files and Scan report open focused views with Back to folders. Folder settings
  show three notice examples and link directly to the complete scan report.

- **Folder-specific large-document budgets:** indexing no longer inherits chat's
  20 MiB input or 4 MiB text limits. Folder settings offer Lower memory
  (64/16 MiB input/text), Standard (256/64 MiB, the default) and Large documents
  (1 GiB/256 MiB), with matching unpacked-byte budgets. Scans report the selected
  limit and recovery action, and changing it refreshes the folder. Budget-aware
  version keys prevent reuse across different limits. Input reads report progress
  and check cancellation in blocks. Indexed archives no longer have a 100-entry
  cutoff; cumulative bytes, nesting and codec protections remain bounded.

- **Visible partial reads:** Knowledge's file browser and scan report now have a
  **Partial text** filter. Decoder warnings, missing slides, unread archive media
  and other known omissions remain visible beside usable searchable text. Notes
  stay separate from source passages and survive restart and unchanged-file reuse;
  repairing a source clears the warning after refresh. Schema 10 preserves older
  reports/history, and `extract-v5` refreshes old representations.

- **Cancel during document reading:** Cancel, Pause and shutdown now reach the
  decoder's cooperative checkpoints, including documents inside archives.
  Interrupted replacements preserve previous searchable text instead of reporting
  a failed file. Each decoder registration is released when its read finishes.

- **Document indexing independent of attachment page limits:** local text
  extraction accepts PDFs and presentations beyond 500 pages/slides. Indexing
  no longer rasterizes scanned PDFs or prepares unused media payloads; files
  without a searchable text layer keep metadata and explain how to use OCR.
  Short text layers stay searchable. Attachment limits and document byte/expansion
  budgets remain separate; older index snapshots refresh with `extract-v4`.
- **Recoverable folder scans:** inaccessible subfolders or directory entries no
  longer stop readable sibling folders from updating. Each failure has its own
  path and recovery guidance. Partial walks remain visibly incomplete and keep
  older entries until a complete scan can confirm removals. Knowledge explains
  older results and offers **Retry scan**; failure counts exclude duplicate summaries.
- **Large legacy text without attachment limits:** folder indexing streams detected
  Windows code pages and multibyte encodings as well as Unicode. Full-source
  inference handles long ASCII headers and Japanese escape sequences; encoding
  guesses are labelled. Strict decoding, bounded buffers and transactional writes
  preserve full text without replacement characters or partial current versions.
  Streaming starts before single-byte text can exceed the decoded-text budget.
- **Office packages no longer fail at 100 internal parts:** format detection
  recognizes large Word, Excel and PowerPoint packages even with a misleading
  extension. Office/OpenDocument/EPUB package part counts follow the bounded input
  size; expanded-byte, text, page and nesting budgets still apply. Refreshed
  indexes re-extract older snapshots with the corrected decoder revision.
- **Full scan reports without the 50-example ceiling:** each folder has a paged,
  filterable report of every recorded skip, unreadable file and failure from its
  latest scan. Reports survive reopening, distinguish incomplete scans and older
  indexes that need a refresh, and announce entries added after a page snapshot.
  The compact folder summary still shows at most 50 examples. Latest reports
  replace older diagnostic rows; source history remains intact.
- **Complete large Unicode sources:** folder indexing now streams BOM-marked
  UTF-16/32 and conservatively inferred UTF-16 as well as UTF-8, including beyond
  the 20 MB source and 4 MB decoded-text attachment budgets. Decoding is strict,
  preserves split Unicode sequences and labels inferred encodings. Cancellation
  rolls back new chunks while retaining the previous saved version.
- **Browse indexed files in Knowledge:** list all observed files or one folder,
  filter filenames and reading status, move through pages, and inspect extraction
  explanations and literal saved-text excerpts. Browsing works during scans.
  Request-specific failures and stale-response checks keep old results from
  replacing a new filter or reopening files after folder access changes.
- **Per-folder inclusion settings:** folder details can include hidden files and
  generated folders. Choices persist and refresh the index; switching them off
  removes matching files from current search immediately while keeping saved
  history. Credential folders, symbolic links and Sovra's index data stay excluded.
- **Large indexed text and clearer scan notices:** UTF-8 text/source files are
  indexed completely in bounded buffers instead of failing at the attachment
  text/file limits. Validation, content hashing and atomic replacement preserve
  earlier snapshots on cancellation and prevent partial new versions. Scan
  details expand all recorded notices, including exclusion and symlink reasons.
- **Folder indexing without fixed collection caps:** removed the 16-folder,
  100,000-entry, 1 GB scan/database and 64-level traversal ceilings. The walk is
  iterative and cancellable; per-codec limits, OS resources and available disk
  still apply. No source files are changed.

- **Built-in web search, no setup**: the search helper asks free, open services directly from the app (Mwmbl's open web index and Wikipedia's MediaWiki API) with no key, account or server, and merges their results by reciprocal rank with tracking parameters removed. A new read-only `read_web_page` tool opens chosen results and returns their readable text (scripts, menus and page chrome dropped, 2 MB and 12,000-character limits). It refuses addresses on this computer or a private network before the request, on every redirect, and after connecting. Sources that answer "busy" rest for a minute. The helper is told today's date, answers in plain words and lists only sources it actually found. `SOVRA_SEARXNG_URL` now optionally adds a self-hosted SearXNG beside the built-in sources.
- **Capability-aware orchestrator**: specialists declare the capabilities they need (`sovra_core::Capability`), and `available_specialists` offers only those whose needs are met. Capability providers in `sovra-adk` supply the tools, procedure and routing rule; web search is the first. Research, stock market, housing market and scholar specialists now get real web search.
- **Tool calls written as text now run**: small local models (for example Qwen 2.5 Coder on Ollama) often print a tool call as JSON instead of making it, so nothing ran and the chat showed raw JSON. Every orchestrated agent's model is wrapped once: a reply that ends with one JSON call to a tool actually offered, after at most a short lead-in sentence, becomes a real call. Prose, inline braces, code blocks and calls to tools that were not offered stay text and keep streaming. An opt-in live test (`live_orchestrator`) drives the real orchestrator, a local Ollama model and live search end to end.
- **Search works with small models too**: an explicit request ("search the web for…", or a procedure naming a helper) now always reaches that helper, and a web-backed helper always searches before answering, even if its model would answer from memory (`sovra_core::required_delegate`; capability providers declare their required first call). Each search also opens the top two results and returns their opening text, so answers rest on current pages, not stale index snippets. When the orchestrator's final reply drops the helper's links, the links the helper returned are listed under it (`sovra_core::sources_footer`). With `qwen2.5-coder:7b`, 8 of 8 live runs searched, answered correctly and cited pages the search returned.
- **Questions about current facts search automatically**: "What is the latest…", news, weather, prices, scores and opening hours now always go to the search helper (`sovra_core::needs_current_facts`), so a small model cannot answer them from stale memory; messages with code are left to the orchestrator. A new opt-in runtime test drives the app's real chat path (Ollama connection, model activation, `RunPrompt`, streamed events) and proves a search ran in every turn.

- **Semantic recall measurements:** an opt-in diagnostic retains live rankings and
  latency for 116 synthetic facts and 24 queries with two embedding models. Results
  expose missed paraphrases, unsupported high-similarity matches and remote latency;
  the provisional cutoff and fallback deadline remain unchanged.
- **Verified license metadata:** the exact `finl_unicode 1.5.0` dependency is clarified
  against all three bundled license hashes. Its Unicode file matches SPDX Unicode
  3.0 despite the older manifest identifier; the permitted-license list is unchanged.

- **OpenRouter search helpers:** meaning-based memory and folder search can use
  explicitly advertised OpenRouter embedding models through the existing bounded
  transport. Choosing a helper still requires separate destination consent; chat
  models and unknown capabilities are not treated as embedding models.

- **Duration-aware recording admission:** PCM WAV and ordinary MP4/QuickTime timing
  headers now increase the input allowance for long recordings, including reopened
  attachments. Duration hints are removed before provider requests. Unsupported,
  fragmented or malformed timing keeps the existing fallback and explains that the
  recording length could not be checked. No external media process or dependency
  was added; container hints and reserve rates are not exact provider token counts.

- **Context-budget calibration:** a repeatable, opt-in diagnostic records native
  token usage for synthetic text and images through the selected OpenRouter model.
  Offline tests compare the admission estimate with the retained nine measurements.
  A local long-video fixture documents why compressed size and fixed media allowances
  do not bound duration-dependent usage; audio/video calibration remains incomplete.

- **Temporal memory evaluation:** the opt-in synthetic suite now has a focused
  date mode covering dated state changes, unrelated dates, undated preferences,
  tentative plans and historical answers. Extraction guidance explicitly carries
  a transition date onto its resulting state while keeping unrelated claims
  separate. Both baseline and revised live observations are retained; they do not
  establish that intermittent model date errors are eliminated.

- **Open saved reply sources:** completed ordinary and team replies expose bounded,
  deduplicated source buttons for memory references. They open the original saved
  evidence and current/previous/stopped status, with a way back to the conversation.
  Missing sources show an error without retaining the previously opened source;
  viewing retained history does not reactivate it for recall.

- **Related memory context:** a matched detail can bring up to two supported details
  about the same named person or project into the reply context, helping distinguish
  a colleague's preference from the user's. Extra reads have a 200 ms limit within
  the existing recall deadline and preserve direct matches on failure. Source,
  date, pause and withdrawal checks also apply to this context.

- **Structured remembering output:** models advertising schema support receive a
  constrained extraction format through OpenRouter and compatible transports.
  Unknown capabilities retain the strict local JSON parser; ordinary chat is
  unaffected. Source validation remains local, and schema bytes count toward the
  extraction input limit. Guidance now explicitly includes useful details about
  named people and projects, separates independently changeable attributes and
  preserves source-supported unchanged details during partial corrections. Live
  evaluation also checks separate people's preferences and project schedule changes.
  OpenRouter requests require compatible endpoints; nullable reference schemas
  were checked against the configured live model as well as pinned transports.

- **Bounded memory consolidation:** extraction can reuse a supplied current detail
  expressed in different words while retaining each message's evidence. Related
  keyword matches precede recent details, so relevant older facts can be considered.
  Transactional checks reject stale references, incompatible people/dates and
  conflicting reuse/correction batches. Recognized wordings remain suppressed after
  stopping use and reopening storage. Exact matching now distinguishes people and
  explicit dates; returning to an earlier value creates a new correction version.
  Live-model matching accuracy remains under evaluation.

- **Repeatable memory evaluation:** an opt-in debug test records synthetic live-model
  answers, extraction retries, version history and timings in an isolated database
  with 100 distractors. Normal tests remain offline. Live findings prompted clearer
  background-saving and correction guidance; validation failures now identify the
  failed rule without displaying model response text. Extraction and linking errors
  found during evaluation remain documented rather than counted as quality passes.

- **Telegram, the same way (`sovra-telegram` new, `sovra-core`, `sovra-runtime`, `sovra-ui`, `sovra-app`)**:
  - **Settings → Telegram** links a bot of your own over Telegram's official Bot API, built
    into the single binary (HTTPS long polling, no third-party client, no sidecar). Create
    the bot with `@BotFather`, paste its token, and Sovra shows a six-digit code; send that
    code to the bot in Telegram and you become its owner. From then on your messages to the
    bot are answered by Sovra's helpers, with the same model, memory and web search as the
    chat window, and long answers are split to Telegram's size limit.
  - Safe by default: only the owner is answered (a switch allows everyone); people who find
    the bot before it is linked are told how to link it; groups and queued-while-closed
    messages are never answered. **Disconnect Telegram** stops the bot and forgets the
    token. The link resumes on its own after a restart.
  - The token is an API key, so it lives with the model keys (OS keychain, or the
    `SOVRA_DEV` plaintext files in debug builds), never in the saved page state or logs.
  - Both links now share one runtime task and one `MessagingChannel` port; adapters that
    poll implement `ChannelSession::poll` and the runtime does the waiting. The Connections
    page lists recent messages from both services with their service name.
  - Tests: core policy for owner linking and strangers, adapter message splitting, a runtime
    end-to-end run with a scripted bot, the Settings flow headless, and an opt-in live check
    that Telegram refuses a made-up token in plain words.

- **WhatsApp really links now (`sovra-whatsapp` new, `sovra-core`, `sovra-runtime`, `sovra-ui`, `sovra-app`)**:
  - The earlier Connect WhatsApp screen was a mock: it drew a locally invented code that
    no phone could accept and needed a manual "I've scanned" click. It is replaced by a
    real WhatsApp Web multi-device client, the open-source MIT `whatsapp-rust` 0.7, compiled
    into the single binary (pure Rust, rustls; no Node sidecar, server or business account).
  - **Settings → WhatsApp → Connect WhatsApp** opens a window with the QR code WhatsApp's
    servers issue, painted black on white at a size a phone camera reads. Scan it from
    *WhatsApp → Linked devices → Link a device*; the link completes on its own, the window
    closes, and the Settings badge shows **Connected**. "Can't scan?" asks WhatsApp for a
    real 8-character code for your phone number. Codes rotate automatically; **New code**
    starts over. Errors (expired code, outdated client, link removed on the phone) are
    shown in plain words with a **Try again** button.
  - The link survives restarts: credentials and Signal keys live in one SQLite file under
    the app data directory (`whatsapp/session.sqlite`) and reconnect in the background.
    **Unlink WhatsApp** removes the link on the phone and deletes that file.
  - Messages you send yourself on WhatsApp ("Message yourself") are answered by Sovra's
    helpers through the same prompt path as the chat window, with the same model, memory
    and web search, and the answer is sent back to the phone. Two switches: *Only answer
    in my own chat* (on by default; off answers other people's direct messages too) and
    *Answer WhatsApp messages automatically*. Groups, broadcasts, channels, your own
    outgoing messages mirrored from the phone, and messages that queued while the app was
    closed are never answered. **Send to my WhatsApp** sends a test message to your own chat.
  - Verified against WhatsApp's servers: the opt-in test
    `cargo test -p sovra-whatsapp --test live -- --ignored` completes the handshake and
    receives genuine rotating pairing codes (61×61 modules, 60 s then 20 s).
  - Pure policy and the `MessagingChannel`/`ChannelSession` ports live in
    `sovra-core::connections` (unit-tested); `sovra-runtime` drives the link in one task and
    diverts `whatsapp:` sessions' events from the chat window back to the phone.
  - `rusqlite` moves to 0.39 so the whole binary links one SQLite (the WhatsApp store pins
    libsqlite3-sys 0.37); `xtask/src/deps.rs` gains `sovra-whatsapp` and confines
    `whatsapp-rust` and `qrcode` to it.

- **Restored conversation context:** new ordinary and attachment turns carry a
  bounded text excerpt from the visible saved chat, preserving user/reply roles
  after restart and model changes. Fresh per-turn sessions prevent duplicated
  provider history and replay of earlier tools, widgets or reasoning. Team prompts
  also bound earlier text and always include the complete current request, even
  when no history is supplied. Same-chat context remains available with cross-chat
  remembering off; omitted/shortened history is identified to the model.

- **Ordered chat persistence:** chat snapshots, soft deletions and reloads now run
  in command order on one owned background worker. A slow older save cannot
  overwrite a newer snapshot or resurrect a subsequently deleted thread. Graceful
  runtime shutdown drains accepted chat operations before reporting completion.

- **Saved memory controls:** Knowledge now lists current memories with search,
  bounded pages, retained history and original sources. Corrections atomically
  save a user-authored note and replacement while retaining the previous version.
  Stop using asks for confirmation and excludes that version from current and historical recall
  without deleting its history or original chat. Explicit review remains available
  while automatic remembering is paused; Knowledge also has the remembering toggle.

- **Shared context budget:** model requests now account for instructions, tool
  schemas/results, restored conversation, recalled evidence and media reservations
  together, with room reserved for the reply. Older optional context yields first;
  the current question and live tool exchanges are never silently cut. Requests
  that still cannot fit fail before contacting the chat model, while saved history
  remains intact. Admission uses conservative estimates; provider-tokenizer and
  media calibration remain unfinished.

- **Historical conversation queries:** ordinary and team helpers can request
  date/entity-scoped evidence, distinguishing when a claim applied from what was
  known by a date. Four query receipts per turn contain no remembered facts;
  evidence is refreshed at each model request and remains revocable. ISO dates
  and offset-bearing date-times are validated, and ambiguous dates require
  clarification. Explicit Stop using now records a withdrawal separate from
  temporal correction history, excluding that version even from past queries.
  Schema v5 conservatively migrates earlier stops without erasing records.

- **Optional semantic memory recall:** Knowledge can use an explicitly chosen
  embedding destination for saved details and future questions, independently of
  folder permissions. Incremental batches reuse existing provider transports;
  dimensions are pinned per selection and old indexes never mix with a new model.
  Pausing, disabling or changing destinations cancels outstanding work. Keyword
  recall remains available on semantic failure or timeout. Migration/reopen,
  consent, cancellation and responsive controls have deterministic tests;
  relevance calibration and broader quality evaluation remain unfinished.

- **Conversation recall (in progress):** ordinary, attachment and team model
  requests receive bounded keyword-matched evidence with original user quotes,
  conversation IDs, dates and citation identifiers. Retrieved evidence stays out
  of saved provider sessions; pausing revokes in-flight reads. Unsupported,
  assistant-authored, future and superseded evidence is excluded from current
  recall. Storage supports explicit valid-time and known-time filters.
  Models with tools can now request explicit dates and entities through bounded
  per-turn queries; models without tools disclose that limitation.

- **Automatic remembering (in progress):** an owned background worker extracts
  supported details from user messages with the selected AI, without tools or
  assistant history. Complete structured responses must cite exact source text;
  bounded jobs retain provenance and report failures. Turning remembering off
  cancels pending work and model requests, and storage rejects late writes. Model
  changes cancel old extraction for retry. Knowledge shows live status and explains
  which data reaches the selected AI service.

- **Recoverable memory ingestion (storage API, in progress):** user evidence and
  its pending job are recorded together under a stable conversation/message key.
  Expiring leases recover interrupted work with bounded retries; a whole validated
  extraction commits atomically with its job. Exact duplicates retain one fact and
  every job's evidence, and do not reactivate a stopped fact. Pausing cancels pending
  and leased work across restarts.

- **Conversation-memory storage foundation (in progress):** fact, source, entity and
  replacement writes commit atomically; stale corrections fail without partial
  records. Recall exposes source and replacement references, episode reads are
  bounded, and embedding identity persists across disk reopens. Schema migration
  rejects incompatible vectors and newer schemas.

- **Google in Settings → Connections**: a new **Connections** section in Settings with one **Connect Google** button.
  - **Sign-in:** Google's own page opens in the browser (single-use `127.0.0.1` listener, PKCE S256, fresh `state`, five-minute timeout, Cancel / Open again / Copy link). The person comes back to their name, email and a switch per service: Email, Calendar, Files, Contacts and To-dos.
  - **Partial consent:** permissions unticked on Google's consent screen show as off. Turning one on asks Google again; switching one off keeps the sign-in.
  - **Agent tools:** the agent gets tools only for switched-on services.
    - Gmail: search, read, and **draft only** (never sends).
    - Calendar: list, and add events with no guests.
    - Drive: search and read; Docs, Sheets and Slides as text.
    - Contacts: search.
    - Tasks: list and add.
  - **Safety:** outside text is clipped and marked untrusted, and model-supplied ids and email headers are sanitised.
  - **Storage:** refresh tokens stay in the OS keychain (dev file store under `SOVRA_DEV=1`). Disconnect revokes them at Google, and an expired sign-in becomes **Sign in again**.
  - **Implementation:** a new `sovra-google` adapter crate behind the core `GoogleConnector` port, with hand-rolled bounded reqwest/rustls clients (no second HTTP stack).
  - **Setup:** the Desktop OAuth client is baked in at build time via `SOVRA_GOOGLE_CLIENT_ID`/`_SECRET`; the same variables override it at run time. Scopes, the Google verification and CASA requirements, and setup are in `docs/google.md`.

- **Summary model transport (in progress)**: a single-request adapter supports Ollama, Anthropic, OpenRouter and compatible chat endpoints without tools. It revalidates model destinations when constructed, validates prepared source scope and size, uses conservative context admission, and accepts only completed JSON with valid input citations. Embeddings and summaries share bounded HTTP response handling. Scheduler, consent UI and recursive generation remain pending.

- **RAPTOR clustering engine (in progress)**: global/local UMAP reductions feed full-covariance Gaussian mixtures selected by BIC. Soft assignments retain overlap and source coverage; recursive grouping fits request budgets and identifies fallback partitions explicitly. Computation runs on one CPU worker with cancellation and finite work limits. Background generation and retrieval integration remain pending.

- **Summary storage foundation (in progress)**: immutable summaries retain exact source inputs, model provenance and claim citations. Source changes and derived corrections invalidate dependent summaries; revoked folder grants remain revoked after re-adding a folder. Request reservations persist across restarts, enforce a chosen budget, and reject results from paused or changed work. Background generation, RAPTOR clustering and compiled maps are not yet exposed.

- **Reviewed file knowledge**: `/map-files` proposes typed relationships between logical documents, sections, topics, people, organizations, projects, tasks and exact source versions. Knowledge shows the structured preview, full cited excerpts, extraction caveats, confidence estimates, dates and replacements before Save or Reject. Only native review can approve; saved claims remain model inferences. `/file-knowledge` supports bounded traversal and evidence reads with independent recorded/world dates and supersession history. Changed sources block approval and require explicit historical retrieval; revoked grants cannot be restored by re-adding a folder. Original files remain unchanged.

- **Opt-in semantic file search**: each indexed folder can use an explicitly chosen Ollama or OpenAI-compatible embedding model. Knowledge names the destination before enabling background passage indexing. Search combines keyword and cosine rankings with source-version citations; incomplete coverage and embedding failures are disclosed to both the UI and agent. Changing the configured server/model requires a new choice, and disabling/removing the folder cancels outstanding work and removes its vectors. No model downloads or embedding requests occur automatically for unconfigured folders.

- **File history and provenance**: `/file-history` (also `/file-provenance` and `/file-versions`) inspects an append-only observation log, including observed renames, metadata/content changes, scan status and extraction revisions. Historical passages retain their original observed paths and version citations, support bounded continuation, and become inaccessible when a folder grant is removed. Missing eligible paths are distinguished from proven deletions; legacy index state is labelled as imported, with unknown provenance and real-world validity left explicit.

- **File catalogue skill**: `/file-catalog` (also `/query-files` and `/list-files`) discovers indexed scopes, filters observed files by literal name/path, MIME type, size, filesystem modification time, extraction status and text keywords, and groups counts by folder, directory, extension or MIME type. Results include scan coverage, unknown-size counts and revision-bound pagination. Large, unsupported and blank files, and files whose text extraction fails, retain metadata without claiming readable content; existing indexes migrate transactionally and preserve citations. Queries over 32 keywords return a clear error instead of silently dropping terms.

- **Local folder indexing (in progress)**: `/index-folder` opens the native folder chooser; Knowledge shows measured progress, cancellation, refresh, removal and local text search. A persistent SQLite FTS index reuses content-defined chunks, keeps source-version citations, skips symlinks/hidden/generated inputs, and preserves unvisited records when a scan is cancelled. Sources remain read-only. `/search-files` lets the agent retrieve bounded source passages and cite extracted-text lines through the orchestrator. Bounded native watches coalesce changes with periodic reconciliation, visible fallback, and persisted pause/resume controls. Derived knowledge remains in progress.

- **AI team and Artifacts (`sovra-core`, `sovra-adk`, `sovra-runtime`, `sovra-store-surreal`, `sovra-ui`)**:
  - **Team, ported from SovraSRX team chats.**
    - Eight seeded helpers, with a moderating Conductor (Alex).
    - The first speakers are chosen by `@mention`, then name, then "everyone" words,
      then expertise.
    - Members may pass (`<pass/>`), which is never shown.
    - The Conductor's verdict tail (`CONTINUE` / `YIELD_TO_USER` / `ASK_USER`) is hidden.
    - A turn has at most 3 rounds and 8 replies.
  - **Streamed as AG-UI events.** Team turns use `RUN_*`, an `ACTIVITY_SNAPSHOT`
    live team card, `SUBAGENT_STARTED/FINISHED` and `TEXT_MESSAGE_*`, through the
    new `Event::AgUi`.
  - **Team page.** Switch helpers on or off, edit them, add ready-made helpers or make
    your own, and restore originals.
    - "Ask my team" and the composer's team button switch chat into team mode.
    - `/team` and `@handle` also send a message to the team.
  - **Artifacts.**
    - Nine kinds, one table row each, so adding a kind is one variant plus one row.
    - **Save** on every reply and code block. The main block becomes the artifact;
      otherwise the whole reply is saved as a document.
    - A `save_artifact` tool for agents, with an in-chat AG-UI card.
    - A library page with search, kind filters, preview, copy, **Save to my computer**
      (tables as CSV) and **Open in browser** for HTML, SVG and Mermaid.
    - Edits keep earlier versions; delete is a soft delete and asks for a second click.
  - **Persistence.** The roster and artifacts are saved in the embedded SurrealDB store.
  - See `docs/teams-and-artifacts.md`.

- **Skill workflows (in progress)**: one validated command catalogue backs native slash
  suggestions, explicit model procedures and the Skills page. Local user skills use
  bounded SKILL.md packages with private, atomic writes, retained resources, enable/disable,
  import and removal. File indexing and the broader knowledge pipeline remain tracked in
  `docs/skills-and-file-knowledge.md` and are not yet complete.

- **File-agent retrieval and citations**: small prompt budgets now prioritize matching
  passages, including short identifiers and numbers, with extracted-text line ranges.
  Text search and binary search have explicit continuation cursors; binary search also
  accepts hexadecimal byte patterns. Prompt excerpts and tools share one cached index
  built on a runtime-owned blocking task, and malformed tool offsets are rejected.
  Rebuilding a reader replaces its old attachment tool and honors disabled tools.

- **Extension-independent file reading**: fixes `.rs` and other readable source/config
  files being rejected by the document parser. Preserves UTF-8 text and supports
  UTF-16/32 plus detected legacy encodings, signature-aware renamed containers,
  bounded XZ/LZMA/BZip2/Zstandard reading, SVG rendering, SQLite tables, binary
  property lists and executable metadata. Unknown, empty, encrypted or damaged
  formats remain available as explicitly labelled inspection with retained bytes
  and bounded byte tools; inspection never implies complete semantic decoding.
  Text sections borrow source slices, repeated tool searches cache case folding,
  and binary search uses `memchr`. See `docs/files.md` for concrete limits.

- **Responsive, scalable layout (`sovra-core`, `sovra-runtime`, `sovra-ui`, `xtask`)**:
  every design-token size is now in rems, so the whole UI follows a remembered
  **Text size** (75–200%) in **Settings → Appearance**, **View → Zoom In/Out/Actual Size**
  and ⌘= / ⌘- / ⌘0 (`ModelCommand::SetInterfaceScale`). Panes adapt by Material 3 width
  classes measured in rems: the sidebar becomes a rail below 840 reference px, docked
  inspector/detail panes need 1200, and the models view measures its own pane rather
  than the window. Chat prose is capped at a centred ~80-character column on wide
  monitors, Markdown headings scale with the text, and the first window is fitted to
  the display's visible area. `cargo xtask check-styles` now rejects literal `px`/`rems`
  sizes in views and window-width checks outside the shell; rules live in `AGENTS.md`
  and `docs/styling.md` → *Responsive layout*.

- **Files in chat and task-specific models**: native multi-file picker, preparation/error
  cards, image thumbnails, remove controls, saved transcript attachments, and draft-preserving
  model setup for pictures, audio and video. Document models default to the existing chat
  selection; media choices persist separately and filter by known input/transport capabilities.
- **Local file reader (`sovra-files`)**: Xberg 1.3.10 for documents, pure Rust PDF reading,
  normalized raster images and scanned-PDF page inputs, bounded ZIP/TAR/GZIP traversal,
  private managed storage, and attached-file reading with actual multimodal parts plus a read-only
  section/search tool for long documents. See `docs/files.md` for supported families and limits.

- **Keyless web search (`sovra-core`, `sovra-adk`, `sovra-runtime`, `sovra-app`)**:
  Chat turns are answered by `OrchestratorAgent`, built from the Sovra SRX roster so independent specialists can run at the same time. Asking to "search the web for …" delegates to `WebSearchAgent`, even when the topic contains words such as "rust" or "code", and even when that chat already has files attached. `/web-search <question>` requests that same delegate: after the slash command resolves to the question alone, the active procedure tells the orchestrator to call `WebSearchAgent`. Only that delegate receives a read-only `SearXNG` search (`GET /search?format=json`) with no API key. Several queries in one call run together, and a failed query does not drop the others. The answer cites titles and URLs from that response only. Settings **Web search** removes `WebSearchAgent` and the tool. `SOVRA_SEARXNG_URL` overrides the default origin (`https://searx.be`).
- **Unified Single Left Sidebar & AI-Generated Conversation Titles (`sovra-core`, `sovra-adk`, `sovra-runtime`, `sovra-ui`)**:
  - Consolidated the navigation sidebar and conversation history rail into a single unified left sidebar (`sidebar.rs` + `chat_history_view.rs`), eliminating the double-sidebar layout.
  - Placed a prominent **`+ New Chat`** button at the top of the sidebar above primary navigation, followed by search, `Chats | Scheduled` filter pills, and date-grouped conversation history (`Pinned`, `Today`, `Yesterday`, `Previous 7 Days`, `Previous 30 Days`, `Older`) that remains accessible across all workspace tabs and collapses cleanly into a compact icon rail on narrow viewports.
  - Added automatic LLM-powered conversation title generation (`Command::GenerateChatTitle` / `Event::ChatTitleGenerated` and `AdkHarness::generate_title`): after the first exchange in a chat, the active model generates a concise 3–6 word title (sanitized via `sanitize_generated_title` with smart filler-stripping fallback in `derive_chat_title`), plus a 1-click **`AI Title`** button on each history row while preserving manual user renames.
- **State-Aware Guided AI Setup, Curated Model Recommendations & 5-Step Interactive System Tutorial (`sovra-core`, `sovra-runtime`, `sovra-ui`)**:
  - Deterministic `SetupStage` progression (`NeedsConnection` → `NeedsModelSelection` → `NeedsModelKey` → `Ready`) so Chat setup cards, the top Guided Setup Strip, and `Models` setup home **only** display what is still needed (when an API key is already saved, Step 1 connection options are hidden and the user is guided straight to Step 2: picking a model).
  - Model suggestions for free trials, everyday chat and step-by-step reasoning use live catalog prices and advertised capabilities, without claiming a quality ranking. Direct **Use Model** / **✓ Active** actions are available in the catalog.
  - One-click **Open openrouter.ai/keys in Browser ↗** helpers on both the Setup Home screen and the Settings OpenRouter key editor.
  - Interactive 5-step System Tutorial (`TourStep::WelcomeChat` → `AutomaticRouting` → `KnowledgeMemory` → `AutomatedSchedules` → `PersonalizeSettings`) with a top spotlight coach bar (`onboarding_bar.rs`), sidebar step badges, interactive try-it actions, and persistent `onboarding_completed` state.
- The Knowledge tab explains how Sovra remembers, in everyday words: a record of
  what happened, a separate current belief, who or what that belief is about, and
  the older belief kept as history when a newer one replaces it. A worked example
  shows that whole life in order, including that finding a memory uses both meaning
  and the words themselves. The page is a fixed picture, so it still appears when
  no memory store is open. The times Sovra keeps stay behind a labeled control.

### Changed

- WhatsApp and Telegram messages are prepared and reviewed in chat. Removed the
  test-message inputs and test-send buttons from Settings; pairing, connection
  status, and automatic-answer switches remain.

- **Search while changing the selected AI:** Change on the selected model has a
  search box. It matches the name, the everyday price, or the sentence about
  what the model is good for. A search with no match says so.
- **See the price and what a model is good for before you choose it:** On Models,
  the selected AI and each model you can switch to show an everyday price
  (free, or about how much one message costs) and a plain sentence about what
  it is good for. If the service did not list a price or an ability, the choice
  says so instead of guessing.
- **Change the selected AI on its card:** When a model is already selected, Models
  shows it with a Change button on that same card. Change lists the other models
  already loaded, and choosing one selects it. Browse all models stays in the header.
- **Parallel folder scanning:** one capability-safe walker feeds N reader threads (cores − 1,
  max 8) that read, hash and extract in parallel, with a 512 MiB in-flight byte cap; a single
  writer saves results in batched transactions with per-file savepoints. Unchanged versions
  are skipped by reader-side lookups, a decoder panic on one damaged file no longer ends the
  scan, and progress is sampled from atomics (every 32 files or 100 ms) instead of per entry.
- **Refreshes skip unchanged files:** a file whose path, identity, size and modification
  time match its saved reading (same extractor and document budget) is confirmed without
  reading it again; git-style racy-timestamp protection re-reads files edited in the same
  second as the previous scan.
- **Progress bar appears almost at once:** a listing-only count runs beside the reading
  walk, so the determinate "1,204 of 5,000 files read" bar no longer waits for reading to
  reach the end of the folder.
- **File groups and life areas understand more languages:** bills, forms and life areas
  recognise common French, German, Spanish, Italian, Dutch and Portuguese words, with or
  without accents; ambiguous words are deliberately excluded.
- Folder card statuses use everyday words ("Done — ready to search", "Stopped — press Refresh
  to carry on") and the **Connect folders** skill card describes the live view in plain terms.
- **Skills is a short list:** Skills opens with a title, one sentence, search, plain
  filters, and cards. Each card shows a plain title, one sentence, an example, and
  a button that fills chat. Try the example fills that example, including when the
  card also opens a shortcut. A skill you added can be edited, turned off, or removed.
  Leave the shortcut blank and the name comes from the title.
- **Clear knowledge capture results:** Memories shows whether the last check
  saved details, found nothing new, or failed, with saved details and original
  sources above optional search setup. Files puts reading progress first, moves
  optional meaning search into Folder settings, and reports search progress and
  empty results. Enter submits a file search. How it works labels its example
  separately from saved information and explains that meaning search is optional.
- **Faster memory lookups:** up to four independent keyword reads overlap, with
  stable result order, existing deadlines and cancellation. Capture reads recent
  context alongside keyword matches; model extraction and corrections stay ordered.
- Knowledge evaluation now includes synthetic native UI captures and a saved
  memory smoke-test record. These document observed behavior and limitations;
  they do not claim an automated memory-quality score.

- **Web search fixed**: it used to rely on a public SearXNG server (`searx.be`) that answers in HTML, not JSON, so every search returned no results. It now uses the built-in sources above. The orchestrator also asks the search helper whenever an answer depends on current facts, not only when the user typed an exact phrase. More plain phrases ("search online", "look it up online", "google it") count as an explicit request.
- **Orchestrator offers only working specialists**: it no longer offers itself, or specialists whose integrations do not exist yet (email, calendars, GitHub, to-dos, running code), so it cannot hand a question to a helper that would only guess. A missing ability is now reported plainly.

- **Plain-language Skills & Shortcuts explorer & mandatory agent registration rule (`sovra-core`, `sovra-ui`, `AGENTS.md`, `CLAUDE.md`, `.cursor/rules`)**:
  - Replaced the flat vertical dump on the **Skills** page (`skill_library.rs`) with a *"What Sovra Can Do for You"* header, 3-step *"How it works"* banner, category filter pills (`All skills`, `Quick actions`, `Files & folders`, `Web search`, `AI helpers`, `Tables & cards`, `Made by you`) with live counts, and categorized responsive glass cards (`Surface::Glass`) across `t.layout.page_width`.
  - Moved `Skill::friendly_card_copy` (`SkillCardCopy`) into `sovra-core::skills::builtin`: every skill and specialist card now leads with an icon, a warm grandma-friendly title (e.g., *"Polite letter & report writer"*, *"Household budget & table builder"*), `/shortcut` pill, plain-English kind badge (`Instant action`, `Guided helper`, `Made by you`), a relatable example box, a 1-click **`Try example`** button (which fills the complete example prompt in Chat), and a **`Try in chat`** / **`Open now`** primary CTA.
  - Simplified the **Create a skill** form with numbered plain-English prompts, automatic `/shortcut` slug generation from the title when left blank, and progressive disclosure (`Show optional tool settings`) for technical tool names.
  - Added mandatory instructions across `AGENTS.md`, `CLAUDE.md`, `crates/sovra-core/AGENTS.md`, `crates/sovra-ui/AGENTS.md`, `crates/sovra-adk/AGENTS.md`, and `.cursor/rules/skills-page-agents.mdc` so Claude, Codex, Grok, and Cursor always register new agents/capabilities on the Skills page, enforced by `every_specialist_and_builtin_skill_has_grandma_friendly_skills_page_copy`.
- **Grouped, plain-language sidebar & streamlined conversation history (`sovra-ui`)**:
  - Primary navigation is now chunked into everyday workspace destinations (`Chat`, `Team`, `Artifacts`, `Schedules`) and a labeled **Your AI & Setup** section (`Models`, `My AI's`, `Knowledge`, `Skills`, `Settings`) to reduce cognitive load.
  - Promoted **`+ New Chat`** to a primary brand-gradient CTA, added plain-English tooltips to every sidebar tab and collapsed rail button, surfaced live context badges (`Setup` on `Models` when unconfigured, saved item counts on `Artifacts` and `Schedules`), and anchored **`Take a guided tour`** in the sidebar footer above the account switcher.
  - Eliminated double-padded nested borders in conversation history rows, added pin badges and compact icon quick-actions (`Pin`, `AI Title`, `Rename`, `Delete`) with tooltips, and upgraded empty states with direct action buttons.
- **Setup is two steps and ends in the chat.** Models shows *1 · Connect* → *2 · Pick
  your AI*. **Use this model** goes straight to the conversation once the runtime
  confirms the choice, and saving a key from a setup step continues to the next step
  (to Chat when a model is already chosen). A message typed before setup finished is
  sent automatically as soon as a model is ready. Chat setup cards and the top setup
  bar carry one action each, in plain words. Per-file-type AI choices appear once
  setup is complete.
- **Picking a chat model is plain.** After the key is saved, step 2 reads *Pick a chat
  model* and every suggestion shows its price as an estimated cost per message ("Free",
  "About 1¢ a message") instead of per-million-token rates; the model list does the
  same, with exact rates kept in model details. The everyday suggestion is now the
  newest affordable paid model that supports Sovra's tools, rather than the cheapest
  model listed, and Settings points straight to *Next: pick a chat model* once a key is
  saved.
- **The model library shows chat models by default.** Every model is labelled by what
  it makes (chat, pictures, video, voices, speech to text, search helpers, other tools).
  A **Show** picker beside the search box lists the other types; it replaces the
  "What it creates" filter.
- `cargo deny` now allows the `Unicode-DFS-2016` licence, which `finl_unicode` (pulled in by `xberg` → `comrak`) carries. It is an OSI-approved Unicode data licence, and the check was already failing on this before the Google work.
- Refine the native UI throughout: neutral charcoal/paper palettes, restrained
  violet accents, consistent typography and spacing, flatter cards, quieter chat
  bubbles and a more comfortable composer. Unify page headers and simplify setup
  and settings copy. Improve navigation targets and selected-conversation actions.
- Use native keyboard-operable buttons for routing choices and conversation/profile
  actions. Keep Knowledge readable by hiding its secondary inspector at compact
  widths. Document the research and native styling decisions in `docs/styling.md`.

- Start Models with a guided connection → model choice → Chat flow. Offer an
  explicitly free, text-capable online model when available; wait for runtime
  confirmation before showing the Chat action. Keep the full virtualized catalog
  one click away with filters closed initially, and stop showing an unavailable
  local server error while browsing unrelated online models.
- `cargo xtask dev` stores model API keys in 0600 files under the app data dir
  (`SOVRA_DEV`) instead of the keychain, so hot reloads never prompt for the macOS
  password. Release builds still use the keychain.
- Restyle the standard chat after SovraSRX: bare assistant replies beside a Sovra
  avatar (ringed while writing), gradient user bubbles with a tail corner and initials
  avatar, responsive 720/768/880px reading column, 16px/1.7 reply text, a glass
  composer with violet focus glow, round send and red stop buttons, a glass "Jump to
  latest" pill and quiet copy actions.
- Show model reasoning: a shimmering "Sovra is thinking…" pill with an elapsed timer
  before output, then a collapsible reasoning panel that streams open, folds when the
  answer starts and reads "Thought for Ns" afterwards (saved with the conversation).
- Make streaming cheaper: history is synced once per turn instead of copying the whole
  transcript on every token; Markdown views receive only appended bytes (parsed off
  the UI thread); thinking chunks are coalesced like answer chunks; collapsed reasoning
  is never built; the per-token fade animation is off and the only continuous
  animation is the pre-answer shimmer.
- Streamed tokens are coalesced per frame (8ms) before they reach the UI, so each
  frame costs at most one state update and one Markdown parse. Measured on a
  20,000-chunk reply after 40 long messages: the core reducer went from 327ms to 0.7ms.
- Render the conversation as its own cached GPUI view: composer cursor blinks,
  typing, the sidebar and the elapsed timer reuse its last frame instead of laying out
  every visible message. Measured with a long conversation on screen: idle CPU after
  a reply fell from ~20% to ~7% of a core (the cost of the cursor blink alone).
  GPUI frame-time overlay, release builds, 40 earlier replies plus a 3,400-token
  streamed reply: frames after the reply drop from 72.8 ms to 3.6 ms, and the slowest
  10% / 1% of frames late in the stream from 71.1 / 74.7 ms to 40.9 / 48.7 ms.
- Long replies render as several virtualized rows, split only at safe Markdown block
  boundaries (never inside code fences), so a streaming update lays out what is on
  screen instead of the whole reply. GPUI frame-time overlay, same workload: the
  slowest 10% of frames late in a 3,400-token reply fell from 70.5 ms to 10.6 ms
  (inside the 16 ms budget for 60 fps), the slowest 1% from 75.0 ms to 24.2 ms.
- Very long paragraphs (walls of prose) are split softly between sentences after
  ~3 KB, never inside inline code or emphasis, and drawn without a gap. Final load
  matrix (frame-time overlay plus app CPU over the same window, old → new): slowest
  10% of frames short 12.1 → 5.4 ms, code 7.2 → 4.5 ms, reasoning + answer ~104 →
  14.4 ms, long 66.7 → 10.2 ms (all within the 16 ms budget); frames drawn in heavy
  streams up to 1.9× more for 7–23% less total CPU, i.e. CPU per frame 72 → 33 ms and
  55 → 34 ms on the virtual display (whose software copy is the ~30 ms floor).
- Reasoning is segmented like answers; while it streams, the pinned panel builds only
  its last segments. Replies containing link reference definitions stay one block.
  Load matrix (frame-time overlay, slowest 10% at end of stream, old → new): short
  12.2 → 5.7 ms, code-heavy 7.5 → 4.3 ms, long 65.6 → 10.2 ms, reasoning + answer
  ~102 → 33.7 ms; CPU after any reply ≤ 7% of a core (was up to 27%).
- Highlight code blocks with `gpui-kit`'s `syntect` feature (pure-Rust regexes,
  cached per unchanged block).
- New chats open on a `SovraSRX`-style welcome: a greeting, a plain-language subtitle and
  starter chips that fill the message box without sending.

- Clean up the title bar: it no longer shows the product name or a light/dark
  button. Appearance now lives in **Settings → Appearance**.
- Rework Settings for people new to AI: three plain-language sections (Appearance,
  AI connection, Advanced), step-by-step OpenRouter key instructions, a folded-away
  Advanced section for other services, and technical connection fields (service
  type, key header, wait time, organization/project IDs) hidden behind
  *Show technical options*. Connection, key and error messages use everyday wording.
- Simplify **My AI's** for people new to AI: three plain choices (Automatic,
  One AI for everything, Choose per task) with one-line explanations; effort per task
  (Quick / Balanced / Thorough) shows only when choosing per task, and the decision
  engine, routing tree and prompt tester sit behind *How automatic choice works*.
- Rewrite the **Models** library in everyday words: Online / On my computer / Other
  services tabs, "Made by", "Reads / Creates", "Not for chat" markers, "Memory size", "Can use
  tools", "Thinks step by step", plain prices and clearer Ollama download help.

### Fixed

- Development credential files accept dotted names such as
  `connection.google.client` and `connection.google`, fixing saved Google setup
  and account credentials under `SOVRA_DEV=1`. Each name stays a single file;
  empty components, traversal and directory separators remain rejected. Signing
  out removes account credentials while keeping the desktop client setup.
  Regression tests cover file permissions, name validation, restart persistence
  and both Google entry points. Release builds continue to use the OS keychain.
- Development-mode, memory-history and partial-summary runtime tests use longer
  bounded event waits to tolerate scheduling contention during the full suite.

- Conversation identities stay distinct across app restarts, including chats
  outside the loaded history page and retained deleted conversations. New chats
  can no longer overwrite an earlier transcript or inherit its pending actions.
  Each launch opens a fresh draft; previous conversations remain in the sidebar.

- Folder document readers retain their owning runtime handle when registering
  cancellation from parallel reader threads. This fixes the missing-runtime panic
  that prevented documents from being indexed. Refresh previously failed folders
  in Knowledge to retry them.

- **Knowledge access for helpers:** delegated specialists and team members now
  inherit the turn's granted file search, history, reviewed-knowledge and saved-memory
  readers. Delegates can also read current attachments; obsolete attachment IDs
  remain unavailable. Standing instructions reach each helper without copying the
  parent's selected procedure. Independent delegations are queued above four active
  calls per invocation, and cancellation drops active and queued work. Real-index,
  HTTP-provider and ADK regressions cover cited answers, grant removal, context
  scope and concurrent execution. Helpers with a mix of concurrent and ordered
  tools preserve requested call order; parallel tool execution requires the whole
  tool set to be safe for concurrency.

- `sovra-ui` login form compiles again (missing `Disableable`/`FluentBuilder` imports).
- Connecting a service speaks to it in the current way on the first try. Sovra
  uses the older handshake only when the service does not understand that.
- Accepted conversation-memory inputs drain to storage when Sovra closes instead
  of being dropped with the worker. Interrupted extraction remains recoverable.
- Failed or invalid file searches hide previous matches instead of showing a stale
  success. Empty memory guidance and the teaching-example notice have explicit
  accessible labels.
- Unicode filename-search fixtures remain distinct on case-insensitive filesystems,
  preserving normalization, pagination and exact-case coverage on macOS.
  Non-Unicode path escaping is checked without filesystem IO on macOS, where
  APFS rejects the invalid-byte fixture names; the raw-filename scan remains
  covered on Unix platforms that support those names.

- **Reliable memory restart checks:** the lifecycle fixture uses the model
  restored at startup instead of reselecting it and racing the first recall.
  Failure cleanup shuts down the runtime before joining its event reader, so
  an assertion failure no longer leaves the test hanging.
- Removed duplicate sign-in dispatch/store attachment and unused account-form
  scaffolding that prevented CI from passing. Local `.claude/worktrees/`
  checkouts are ignored by the parent repository.

- **Sign-in runtime integration:** sign-in commands reach the account worker,
  Google configuration and storage are passed through, and shutdown drains
  accepted commands and cancels browser waits. Sign-in events stay outside
  conversation-memory capture and messaging replies. The existing sign-in form
  waits for runtime confirmation instead of entering the workspace immediately;
  signing out also notifies the runtime.

- **Show newly captured memories:** the open Memories list refreshes when a
  background capture finishes. Captures arriving during a load trigger a follow-up
  refresh; hidden lists refresh when opened. Corrections, source review, typed
  searches and older pages stay in place with a notice that new details are saved.

- Folder summaries now show skipped or unread-content notices without opening
  Folder settings. A completed scan with notices says to review them and points
  directly to Scan report; clearing the notices removes the prompt.

- SQLite and binary property-list indexing now use the folder's Document reading
  budget. Indexing removes SQLite's attachment caps of 100 tables, 10,000 rows,
  256 columns and 4 MiB of output, and the property-list attachment event cap.
  SQLite keeps readable rows when a budget is reached and reports Partial text
  with recovery guidance. Unread binary cells and invalid text are also disclosed.
  Both readers observe cancellation; refresh replaces older capped representations.

- Binary files with text-like names no longer become searchable partial text
  through the document decoder's permissive text fallback. The inventory keeps
  their metadata and explains how to inspect or convert them. Refresh replaces
  affected old representations; chat attachments retain labelled byte inspection.

- **Release storage during shutdown:** keep the background executor alive for up
  to five seconds of adapter cleanup after owned workers finish, then emit
  `Stopped` after executor teardown. This lets the embedded database finish its
  asynchronous close instead of leaving its directory locked on an immediate
  runtime restart. A combined real-disk/runtime/HTTP regression covers remembering,
  recall, corrections, withdrawal, paused restart and restored chat context.
  The desktop quit hook now requests shutdown, and the composition root waits for
  a dedicated completion signal after the UI loop exits, so accepted saves are
  drained before normal process exit without competing for UI events.

- **A key OpenRouter rejects is no longer saved as "connected".** OpenRouter lists its
  models without a key, so a mistyped or deleted key used to look ready and then fail
  the first message with `model.unauthorized: User not found.` Saving a new OpenRouter
  key now checks it first and explains how to copy it again; a key refused later shows
  "OpenRouter didn't accept your key…" with the fix instead of the raw error code.
- **Chat no longer asks you to set up again after setup said "ready".** If the
  settings file records a saved key the credential store does not hold (a reset
  keychain, or a `SOVRA_DEV` build reading its separate dev store), the app now asks
  for the key instead of claiming setup is complete. The runtime also reports when
  the chosen model cannot run (`ModelEvent::ActiveModelStatus`), so Models and Chat
  agree and ask for another model. A locked keychain no longer stops other settings
  loading, and the chosen model is re-activated before a saved key is announced.
- **No more empty bar at the top of the window**: when the window manager
  already frames the window (i3, X11, KDE and most Linux desktops), Sovra no
  longer draws its own blank title strip underneath. On macOS, Windows and
  Linux desktops where Sovra draws the frame, the bar now uses the sidebar's
  chrome colour and shows the open page. The window title now reads
  "<page> — Sovra" in taskbars and Alt-Tab, where it was previously blank.

- Embedding model choices now use catalogue metadata before incomplete manual
  entries, matching execution and excluding models known to produce only chat text.

- Turning folder auto-refresh on or pausing it applies on the next indexer turn.
  Those edits no longer wait for a one-second tick that can be skipped while
  other work is running.
- Keep login controls within the minimum window and make schedule actions
  keyboard operable.
- Keep untouched chat drafts out of conversation history, avoiding misleading
  epoch-based ages before the first message.

- Send missing-key setup to the selected model's own service, including custom
  connections; avoid repeating setup prompts inside Models and Settings.
- Keep development credentials separate from release keys, enforce owner-only
  Unix permissions when saving, and ignore the development flag in release builds.
- Describe the tour's routing simulation, memory example and manual task runs
  accurately instead of promising background automation.
- Make `cargo xtask dist` fail early without the pinned packaging tool and verify
  that exactly one nonempty native installer was produced. Each build stages only
  the app in fresh directories, with an explicit OS/architecture and bundle identity.
- Use the `.entitlements` filename required by Velopack in both local and release
  packaging, and pin the release CLI to the SDK version. Clarify that update
  lifecycle hooks exist but automatic update checking is not yet implemented.
- Correct documentation lint and Settings view visibility errors that prevented
  the live development build and CI from compiling.
- Streaming a code-heavy reply could crash the app: a segment split was decided only
  after a line completed, behind text already rendered. Splits are now decided at a
  line's first byte, with a defensive one-block fallback, covered by an invariant test
  and a mid-line streaming test.
- Sending in a conversation restored at startup no longer blanks earlier replies or
  shows one reply's text in place of another: new message ids skip ids already in
  the conversation, and chat rendering state is keyed by position, so duplicate ids
  saved by older builds still render correctly.
- Code blocks use the dark highlight theme in dark mode (they used the light one),
  and reasoning text is muted.
- Memory recall's "newest first" order no longer flips when two facts are saved in
  the same millisecond: each store hands out strictly increasing fact timestamps.
- Ensure every clickable button (`design::button`, `design::primary_button`), checkbox (`Checkbox`), dropdown (`Select`), and custom interactive element across `sovra-ui` displays a pointer cursor (`CursorStyle::PointingHand`), enforced by `xtask check-styles`.
- Normal chat answers conversationally in Markdown; native UI tools are optional,
  and ordinary turns no longer invoke the specialist routing simulation.
- Preserve streamed text exactly and deduplicate ADK's final response snapshots.
- Render selectable Markdown with code copying in a centered reading column;
  virtualized messages follow streamed output, pause when scrolled up, and offer
  Jump to latest. Enter sends, Shift+Enter inserts a line, and Stop clears queued work.

- Keep OpenRouter key management visible after saving, with a persistent masked
  saved status and explicit replace, test and remove controls.

- Enable keyboard navigation immediately when a window opens, before an input has been clicked.
- Size the title bar to fit the appearance control without clipping and verify keyboard theme switching.
- Align model names with their metadata and preserve usable Models controls at the minimum window size.
- Settings now opens provider configuration, with a masked OpenRouter key editor,
  connection testing and OS keychain save/replace/removal.
- Left sidebar icons and labels share a left-aligned content edge.
- Chat starts empty; removed seeded messages, hero banner and mock build inspector.
- ADK-UI tool responses now deliver actual AG-UI component payloads to native GPUI
  cards, tables, alerts, progress and action buttons. Surface revisions update in
  place; button actions carry their surface identity back to the agent.
### Security

- Record the approved `RUSTSEC-2026-0387` exception for SurrealDB's WebAssembly-only
  cryptography dependency, which is absent from all three desktop release targets.

### Added

- **Settings → Appearance** remembers Light or Dark across restarts (saved with model
  preferences; older preference files load as Dark).
- Show streamed reasoning in a collapsible panel with an elapsed-time indicator,
  and refresh chat typography, avatars, user bubbles and composer styling.
- Feed Markdown incrementally and save transcript snapshots at turn boundaries
  to reduce work during long streamed replies.
- Assistant replies show a compact model and connection pill with the exact model ID
  on hover. Execution identity stays with each reply across model changes and saved history.

- **Chat History Rail & Schedules Integration (`sovra-core`, `sovra-store-surreal`, `sovra-runtime`, `sovra-ui`)**:
  - Multi-session conversation history rail (`RecentConversationsRail` from `SovraSRXProduction`) with collapsible strip, instant search, segmented `Chats | Scheduled` radio-group filter pills, `Pinned` partitioning, recency buckets (`Today`, `Yesterday`, `Previous 7 Days`, `Previous 30 Days`, `Older`), semantic topic icons, auto-titling from first prompt, inline rename, pin/unpin, and soft-deletion.
  - Persistent `chat_thread` storage in `sovra-store-surreal` and automatic startup history hydration via `sovra-runtime`.
  - Schedules placeholder empty state (`"No scheduled runs yet"` in the history rail and `"No schedules yet"` with schedule creation form in the Schedules Command Center).
- **Main Chat, Login & Personal AI Builder (`sovra-ui`, `sovra-core`)**:
  - 3-column post-login workspace (`Sidebar`, `ChatView` with `"Built around you."` hero banner and prompt timeline counter, and `My Personal AI` right inspector with 6 configuration cards and `"Preview my AI"` workflow) plus a native glass Login screen.
  - Native AG-UI (`adk-ui = "2.2.0"`) surface rendering (`BuildProgress` live checklist card, `ClarifyChips`, and `SurfaceCard`) and `SovraSRX` type-ahead prompt queue strip.
  - `SovraSRX` **Schedules Command Center** (`NavTab::Schedules`) with KPI cards (`Active Schedules`, `Runs Today`, `30d Success Rate`), Pause/Resume controls, and one-click `"Run in Chat"` execution.
- **Multi-Provider Model Library & Discovery (`sovra-providers`, `sovra-adk`, `sovra-ui`)**:
  - Live catalog discovery, caching, and OS keychain credential storage (`keyring`) for **OpenRouter** (all models & modalities), **Ollama** (local tags, metadata enrichment, and streaming model pulls), **OpenAI-compatible** servers (`LM Studio`, `vLLM`, `llama.cpp`, custom `/v1` endpoints), **Anthropic**, and **Google Gemini**.
  - Virtualized **Models** view with search, capability/modality/context/price filters, side-by-side model comparison, and connection management.
- **22 `SovraSRX` Specialist Agents & `CogniRouteSLM` Dynamic Tree Router (`sovra-core`, `sovra-adk`, `sovra-ui`)**:
  - Full 22-specialist `SovraSRX` roster (`OrchestratorAgent`, `WebSearchAgent`, `CodingAgent`, `DeepResearchAgent`, `StockMarketAgent`, `HousingMarketAgent`, `ScholarAgent`, `GitHubAgent`, etc.) with per-agent model and tier (`Tier 0 · Fast`, `Tier 1 · Standard`, `Tier 2 · Deep`) overrides.
  - Three selectable model routing modes in **My AI's & Routing Tree**: `Single Global Model`, `Per-Agent Models (22 Specialists)`, and `Dynamic Tree Router`.
  - System-1 decision model client (`sovra_adk::decision_client`) supporting **Laya** (`/v1/systemone`), **OpenJev / TypeSafe Jev** (`/v1/systemone` and OpenRouter `/api/alpha/decisions`), and an **Embedded Rust Heuristic** engine (`0ms` offline fallback) with `heuristic_floor`, auditable node-by-node traces, and `rc1-<tree>-<path>` route codes.

## [0.1.0] — 2026-10-24

Initial import of the native Rust desktop harness.

### Added

- Workspace of layered crates with machine-enforced dependencies
  (`app → ui → runtime → core`, table in `xtask/src/deps.rs`):
  - `sovra-core` — pure domain: types, `Command`/`Event` protocol, state
    reducers, ports (`MemoryStore`). No IO, async runtime, or GUI.
  - `sovra-adk` — ADK agent harness adapter.
  - `sovra-providers` — LLM provider adapters.
  - `sovra-runtime` — tokio on a background thread, serving the UI over
    channels (`Client`).
  - `sovra-store-surreal` — embedded SurrealDB adapter for `MemoryStore`
    with bi-temporal, supersede-don't-edit facts.
  - `sovra-ui` — GPUI views via `gpui-kit`, with the native Sovra design
    system under `src/design/` (dark + light themes).
  - `sovra-app` — binary and composition root: Velopack hook, paths,
    logging, wiring.
- `xtask` automation: `dev` (watch + rebuild + relaunch), `run`, `ci`,
  `fix`, `check-deps` (layering), `check-styles` (styling contract and
  contrast), `setup`, `dist`, and the editor `hook` (rustfmt + clippy on
  every agent edit).
- CI (`.github/workflows/ci.yml`) running every gate, and release
  packaging (`.github/workflows/release.yml`) producing signed Velopack
  installers for macOS, Windows, and Linux from a `vX.Y.Z` tag.
- Dependency policy: `deny.toml` (license allowlist, no OpenSSL, no git
  deps), `clippy.toml`, workspace-level lints, pinned Rust 1.99.1.
- Documentation: `docs/architecture.md`, `docs/development.md`,
  `docs/styling.md`, agent rules in `AGENTS.md` (plus per-crate files).

[Unreleased]: https://github.com/Sovra-AI/SovraHarness/compare/v0.89.1...HEAD
[0.89.1]: https://github.com/Sovra-AI/SovraHarness/compare/v0.89.0...v0.89.1
[0.89.0]: https://github.com/Sovra-AI/SovraHarness/compare/v0.88.0...v0.89.0
[0.88.0]: https://github.com/Sovra-AI/SovraHarness/compare/v0.87.0...v0.88.0
[0.87.0]: https://github.com/Sovra-AI/SovraHarness/compare/v0.86.0...v0.87.0
[0.86.0]: https://github.com/Sovra-AI/SovraHarness/compare/v0.85.0...v0.86.0
[0.85.0]: https://github.com/Sovra-AI/SovraHarness/compare/v0.84.0...v0.85.0
[0.84.0]: https://github.com/Sovra-AI/SovraHarness/compare/v0.83.4...v0.84.0
[0.83.4]: https://github.com/Sovra-AI/SovraHarness/compare/v0.83.3...v0.83.4
[0.83.3]: https://github.com/Sovra-AI/SovraHarness/compare/v0.83.2...v0.83.3
[0.83.2]: https://github.com/Sovra-AI/SovraHarness/compare/v0.83.1...v0.83.2
[0.83.1]: https://github.com/Sovra-AI/SovraHarness/compare/v0.83.0...v0.83.1
[0.83.0]: https://github.com/Sovra-AI/SovraHarness/compare/v0.82.0...v0.83.0
[0.82.0]: https://github.com/Sovra-AI/SovraHarness/compare/v0.81.1...v0.82.0
[0.81.1]: https://github.com/Sovra-AI/SovraHarness/compare/v0.81.0...v0.81.1
[0.81.0]: https://github.com/Sovra-AI/SovraHarness/compare/v0.80.0...v0.81.0
[0.80.0]: https://github.com/Sovra-AI/SovraHarness/compare/v0.79.0...v0.80.0
[0.79.0]: https://github.com/Sovra-AI/SovraHarness/compare/v0.78.2...v0.79.0
[0.78.2]: https://github.com/Sovra-AI/SovraHarness/compare/v0.78.1...v0.78.2
[0.78.1]: https://github.com/Sovra-AI/SovraHarness/compare/v0.78.0...v0.78.1
[0.78.0]: https://github.com/Sovra-AI/SovraHarness/compare/v0.77.0...v0.78.0
[0.77.0]: https://github.com/Sovra-AI/SovraHarness/compare/v0.76.2...v0.77.0
[0.76.2]: https://github.com/Sovra-AI/SovraHarness/compare/v0.76.1...v0.76.2
[0.76.1]: https://github.com/Sovra-AI/SovraHarness/compare/v0.76.0...v0.76.1
[0.76.0]: https://github.com/Sovra-AI/SovraHarness/compare/v0.75.5...v0.76.0
[0.75.5]: https://github.com/Sovra-AI/SovraHarness/compare/v0.75.4...v0.75.5
[0.75.4]: https://github.com/Sovra-AI/SovraHarness/compare/v0.75.3...v0.75.4
[0.75.3]: https://github.com/Sovra-AI/SovraHarness/compare/v0.75.2...v0.75.3
[0.75.2]: https://github.com/Sovra-AI/SovraHarness/compare/v0.75.1...v0.75.2
[0.75.1]: https://github.com/Sovra-AI/SovraHarness/compare/v0.75.0...v0.75.1
[0.75.0]: https://github.com/Sovra-AI/SovraHarness/compare/v0.74.0...v0.75.0
[0.74.0]: https://github.com/Sovra-AI/SovraHarness/compare/v0.73.0...v0.74.0
[0.73.0]: https://github.com/Sovra-AI/SovraHarness/compare/v0.72.1...v0.73.0
[0.72.1]: https://github.com/Sovra-AI/SovraHarness/compare/v0.72.0...v0.72.1
[0.72.0]: https://github.com/Sovra-AI/SovraHarness/compare/v0.71.0...v0.72.0
[0.71.0]: https://github.com/Sovra-AI/SovraHarness/compare/v0.70.0...v0.71.0
[0.70.0]: https://github.com/Sovra-AI/SovraHarness/compare/v0.69.1...v0.70.0
[0.69.1]: https://github.com/Sovra-AI/SovraHarness/compare/v0.69.0...v0.69.1
[0.69.0]: https://github.com/Sovra-AI/SovraHarness/compare/v0.68.0...v0.69.0
[0.68.0]: https://github.com/Sovra-AI/SovraHarness/compare/v0.67.0...v0.68.0
[0.67.0]: https://github.com/Sovra-AI/SovraHarness/compare/v0.66.0...v0.67.0
[0.66.0]: https://github.com/Sovra-AI/SovraHarness/compare/v0.65.0...v0.66.0
[0.65.0]: https://github.com/Sovra-AI/SovraHarness/compare/v0.64.0...v0.65.0
[0.64.0]: https://github.com/Sovra-AI/SovraHarness/compare/v0.63.0...v0.64.0
[0.63.0]: https://github.com/Sovra-AI/SovraHarness/compare/v0.62.0...v0.63.0
[0.62.0]: https://github.com/Sovra-AI/SovraHarness/compare/v0.61.0...v0.62.0
[0.61.0]: https://github.com/Sovra-AI/SovraHarness/compare/v0.60.0...v0.61.0
[0.60.0]: https://github.com/Sovra-AI/SovraHarness/compare/v0.59.0...v0.60.0
[0.59.0]: https://github.com/Sovra-AI/SovraHarness/compare/v0.58.1...v0.59.0
[0.58.1]: https://github.com/Sovra-AI/SovraHarness/compare/v0.58.0...v0.58.1
[0.58.0]: https://github.com/Sovra-AI/SovraHarness/compare/v0.57.1...v0.58.0
[0.57.1]: https://github.com/Sovra-AI/SovraHarness/compare/v0.57.0...v0.57.1
[0.57.0]: https://github.com/Sovra-AI/SovraHarness/compare/v0.56.0...v0.57.0
[0.56.0]: https://github.com/Sovra-AI/SovraHarness/compare/v0.55.0...v0.56.0
[0.55.0]: https://github.com/Sovra-AI/SovraHarness/compare/v0.54.0...v0.55.0
[0.54.0]: https://github.com/Sovra-AI/SovraHarness/compare/v0.53.2...v0.54.0
[0.53.2]: https://github.com/Sovra-AI/SovraHarness/compare/v0.53.1...v0.53.2
[0.53.1]: https://github.com/Sovra-AI/SovraHarness/compare/v0.53.0...v0.53.1
[0.53.0]: https://github.com/Sovra-AI/SovraHarness/compare/v0.52.0...v0.53.0
[0.52.0]: https://github.com/Sovra-AI/SovraHarness/compare/v0.51.1...v0.52.0
[0.51.1]: https://github.com/Sovra-AI/SovraHarness/compare/v0.51.0...v0.51.1
[0.51.0]: https://github.com/Sovra-AI/SovraHarness/compare/v0.50.2...v0.51.0
[0.50.2]: https://github.com/Sovra-AI/SovraHarness/compare/v0.50.1...v0.50.2
[0.50.1]: https://github.com/Sovra-AI/SovraHarness/compare/v0.50.0...v0.50.1
[0.50.0]: https://github.com/Sovra-AI/SovraHarness/compare/v0.49.0...v0.50.0
[0.49.0]: https://github.com/Sovra-AI/SovraHarness/compare/v0.48.0...v0.49.0
[0.48.0]: https://github.com/Sovra-AI/SovraHarness/compare/v0.47.0...v0.48.0
[0.47.0]: https://github.com/Sovra-AI/SovraHarness/compare/v0.46.0...v0.47.0
[0.46.0]: https://github.com/Sovra-AI/SovraHarness/compare/v0.45.1...v0.46.0
[0.45.1]: https://github.com/Sovra-AI/SovraHarness/compare/v0.45.0...v0.45.1
[0.45.0]: https://github.com/Sovra-AI/SovraHarness/compare/v0.44.0...v0.45.0
[0.44.0]: https://github.com/Sovra-AI/SovraHarness/compare/v0.43.0...v0.44.0
[0.43.0]: https://github.com/Sovra-AI/SovraHarness/compare/v0.42.0...v0.43.0
[0.42.0]: https://github.com/Sovra-AI/SovraHarness/compare/v0.41.0...v0.42.0
[0.41.0]: https://github.com/Sovra-AI/SovraHarness/compare/v0.40.0...v0.41.0
[0.40.0]: https://github.com/Sovra-AI/SovraHarness/compare/v0.39.1...v0.40.0
[0.39.1]: https://github.com/Sovra-AI/SovraHarness/compare/v0.39.0...v0.39.1
[0.39.0]: https://github.com/Sovra-AI/SovraHarness/compare/v0.38.0...v0.39.0
[0.38.0]: https://github.com/Sovra-AI/SovraHarness/compare/v0.37.1...v0.38.0
[0.37.1]: https://github.com/Sovra-AI/SovraHarness/compare/v0.37.0...v0.37.1
[0.37.0]: https://github.com/Sovra-AI/SovraHarness/compare/v0.36.0...v0.37.0
[0.36.0]: https://github.com/Sovra-AI/SovraHarness/compare/v0.35.3...v0.36.0
[0.35.3]: https://github.com/Sovra-AI/SovraHarness/compare/v0.35.2...v0.35.3
[0.35.2]: https://github.com/Sovra-AI/SovraHarness/compare/v0.35.1...v0.35.2
[0.35.1]: https://github.com/Sovra-AI/SovraHarness/compare/v0.35.0...v0.35.1
[0.35.0]: https://github.com/Sovra-AI/SovraHarness/compare/v0.34.2...v0.35.0
[0.34.2]: https://github.com/Sovra-AI/SovraHarness/compare/v0.34.1...v0.34.2
[0.34.1]: https://github.com/Sovra-AI/SovraHarness/compare/v0.34.0...v0.34.1
[0.34.0]: https://github.com/Sovra-AI/SovraHarness/compare/v0.33.0...v0.34.0
[0.33.0]: https://github.com/Sovra-AI/SovraHarness/compare/v0.32.0...v0.33.0
[0.32.0]: https://github.com/Sovra-AI/SovraHarness/compare/v0.31.0...v0.32.0
[0.31.0]: https://github.com/Sovra-AI/SovraHarness/compare/v0.30.0...v0.31.0
[0.30.0]: https://github.com/Sovra-AI/SovraHarness/compare/v0.29.1...v0.30.0
[0.29.1]: https://github.com/Sovra-AI/SovraHarness/compare/v0.29.0...v0.29.1
[0.29.0]: https://github.com/Sovra-AI/SovraHarness/compare/v0.28.2...v0.29.0
[0.28.2]: https://github.com/Sovra-AI/SovraHarness/compare/v0.28.1...v0.28.2
[0.28.1]: https://github.com/Sovra-AI/SovraHarness/compare/v0.28.0...v0.28.1
[0.28.0]: https://github.com/Sovra-AI/SovraHarness/compare/v0.27.0...v0.28.0
[0.27.0]: https://github.com/Sovra-AI/SovraHarness/compare/v0.26.0...v0.27.0
[0.26.0]: https://github.com/Sovra-AI/SovraHarness/compare/v0.25.0...v0.26.0
[0.25.0]: https://github.com/Sovra-AI/SovraHarness/compare/v0.24.2...v0.25.0
[0.24.2]: https://github.com/Sovra-AI/SovraHarness/compare/v0.24.1...v0.24.2
[0.24.1]: https://github.com/Sovra-AI/SovraHarness/compare/v0.24.0...v0.24.1
[0.24.0]: https://github.com/Sovra-AI/SovraHarness/compare/v0.23.1...v0.24.0
[0.23.1]: https://github.com/Sovra-AI/SovraHarness/compare/v0.23.0...v0.23.1
[0.23.0]: https://github.com/Sovra-AI/SovraHarness/compare/v0.22.0...v0.23.0
[0.22.0]: https://github.com/Sovra-AI/SovraHarness/compare/v0.21.0...v0.22.0
[0.21.0]: https://github.com/Sovra-AI/SovraHarness/compare/v0.20.1...v0.21.0
[0.20.1]: https://github.com/Sovra-AI/SovraHarness/compare/v0.20.0...v0.20.1
[0.20.0]: https://github.com/Sovra-AI/SovraHarness/compare/v0.19.0...v0.20.0
[0.19.0]: https://github.com/Sovra-AI/SovraHarness/compare/v0.18.7...v0.19.0
[0.18.7]: https://github.com/Sovra-AI/SovraHarness/compare/v0.18.6...v0.18.7
[0.18.6]: https://github.com/Sovra-AI/SovraHarness/compare/v0.18.5...v0.18.6
[0.18.5]: https://github.com/Sovra-AI/SovraHarness/compare/v0.18.4...v0.18.5
[0.18.4]: https://github.com/Sovra-AI/SovraHarness/compare/v0.18.3...v0.18.4
[0.18.3]: https://github.com/Sovra-AI/SovraHarness/compare/v0.18.2...v0.18.3
[0.18.2]: https://github.com/Sovra-AI/SovraHarness/compare/v0.18.1...v0.18.2
[0.18.1]: https://github.com/Sovra-AI/SovraHarness/compare/v0.18.0...v0.18.1
[0.18.0]: https://github.com/Sovra-AI/SovraHarness/compare/v0.17.0...v0.18.0
[0.17.0]: https://github.com/Sovra-AI/SovraHarness/compare/v0.16.2...v0.17.0
[0.16.2]: https://github.com/Sovra-AI/SovraHarness/compare/v0.16.1...v0.16.2
[0.16.1]: https://github.com/Sovra-AI/SovraHarness/compare/v0.16.0...v0.16.1
[0.16.0]: https://github.com/Sovra-AI/SovraHarness/compare/v0.15.0...v0.16.0
[0.15.0]: https://github.com/Sovra-AI/SovraHarness/compare/v0.14.0...v0.15.0
[0.14.0]: https://github.com/Sovra-AI/SovraHarness/compare/v0.13.0...v0.14.0
[0.13.0]: https://github.com/Sovra-AI/SovraHarness/compare/v0.12.1...v0.13.0
[0.12.1]: https://github.com/Sovra-AI/SovraHarness/compare/v0.12.0...v0.12.1
[0.12.0]: https://github.com/Sovra-AI/SovraHarness/compare/v0.11.0...v0.12.0
[0.11.0]: https://github.com/Sovra-AI/SovraHarness/compare/v0.10.0...v0.11.0
[0.10.0]: https://github.com/Sovra-AI/SovraHarness/compare/v0.9.0...v0.10.0
[0.9.0]: https://github.com/Sovra-AI/SovraHarness/compare/v0.8.0...v0.9.0
[0.8.0]: https://github.com/Sovra-AI/SovraHarness/compare/v0.7.0...v0.8.0
[0.7.0]: https://github.com/Sovra-AI/SovraHarness/compare/v0.6.0...v0.7.0
[0.6.0]: https://github.com/Sovra-AI/SovraHarness/compare/v0.4.1...v0.6.0
[0.4.1]: https://github.com/Sovra-AI/SovraHarness/compare/v0.3.0...v0.4.1
[0.3.0]: https://github.com/Sovra-AI/SovraHarness/compare/v0.2.0...v0.3.0
[0.2.0]: https://github.com/Sovra-AI/SovraHarness/releases/tag/v0.2.0
