- **Code has a Cockpit: one screen that shows the session that needs you.** Sovra
  works out which of a project's sessions has waited longest for you and puts it in
  front, with the last thing you told it in your own words: never a message from
  another session, a button you pressed, or Sovra's wording around a goal. A
  decision (Allow once, Always allow, Deny, an answer) waits 5 seconds with
  **Cancel** before it is sent, while the next session that waits comes in front. A
  new request never takes the screen while you type or while another session is in
  front; it shows as one line instead. A key pressed in the moment after the screen
  moved answers nothing, and nothing is sent for a request that was already
  answered elsewhere. Words you typed for an answer that could not be sent come
  back to the message box with a line that says why, and a request you just
  answered is not offered a second time.
- **Code has a Cockpit tab.** **Code → Cockpit**, `/cockpit`, or **See which coding
  session needs you** on Skills opens it for the project in front. The title row
  names the project and its branch and counts the sessions that need an answer, are
  stuck, have failing checks or are ready; pressing a count shows the first one.
  Under it every session of the project is listed in number order, with the one
  that has waited longest for you in front. The tab shows how many wait. Phone apps that
  read the Code page see one more button, **Cockpit**; the fixtures in
  `crates/sovra-ui/tests/fixtures/phone/` are rewritten.
- **The Cockpit keeps up when you come back to it, and says what it sent.** Returning
  to the Cockpit looks at the sessions again, so one that was archived or answered
  on another page is no longer in front. A decision that is sent because you left
  the page or changed project is said above the page you went to ("Sent: Allow
  once for #1 Claude."), and is sent rather than dropped when the project changes
  first. With another tab in front nothing comes in front and the keyboard stays
  where you are typing. Before any project exists, Code's shortcuts keep working on
  the Cockpit. A long branch name is cut so the project's name stays readable, and
  a narrow window still shows how many sessions wait in other projects. Words a
  shortcut or a phone puts into the open session's message box open that
  conversation instead of waiting unseen behind the Cockpit.
- **The Cockpit shows the session in front and what it needs decided.** Under the
  row of sessions stands the one that has waited longest: who it is and on which
  model, how long it has waited, the folder and branch it works in, its goal and
  the last thing you told it, and "Needs you 1 of 3" with previous and next. Its
  card shows the exact request, never shortened, with why Sovra asks and the
  change it would make, and the answers **Allow once**, **Always allow**, **Tell
  it what to do instead** and **Deny**. A question with a few answers is answered
  with one press; a stuck session offers **Give a hint** and **Leave it for now**;
  an interrupted one **Carry on** and **Leave it**; a finished one says whether its
  changes are saved and offers **Save changes** under a message proposed from its
  goal, and **Bring into project** for a session that worked in its own copy. An
  answer is held 5 seconds before it is sent, and one pressed in the moment after
  the screen moved to another session is not taken. **More** shows the whole goal
  and opens the full conversation or the Sessions list. Esc cancels a held answer.
- **The Cockpit's card says why nothing happened, and never leaves a dead button.**
  Every answer on the card, the lettered choices, a question's own card, Skip and
  Stop included, grows solid together in the moment after the screen moved, and a
  press in that moment says "That press was not taken" instead of doing nothing
  silently. A save that fails says why on the card, keeps the message you typed and
  can be pressed again. **Save changes** that cannot be pressed says why: changes
  that clash name the way to settle them, and a folder Sovra is still checking says
  so. What a finished session said is read to its end with the arrow and page keys,
  and says so when the card holds only the start of a long reply. Work you brought
  into the project stays dealt with instead of returning to the queue ten seconds
  later, and the question before bringing in closes when you step to another
  session, so it no longer keeps new requests off a clear screen or waits there
  already open. A last reply of many short lines no longer pushes the card off the
  page.
- **Tell it what to do instead, from a session's card on Sessions, opens the
  conversation with its other choices showing.** They stayed folded before.
- **The Cockpit shows what a session changed, what it said, and the answer you can
  still take back.** Beside the card stands a rail with the files the session
  edited, the one the waiting request is about first and marked, and whether its
  changes are saved. Under the card is its conversation as compact rows: your
  messages, its replies, and each run of steps as one row that opens; what a
  command printed is never shown, and someone who scrolled up to read is left
  there. A held answer is a line with a countdown, **Cancel** and **Send now**,
  then "Sent" with **Back to #1**. A request that arrives while another session
  is in front is one line with **Show it**. With nothing in front the page says
  **Nothing needs you** and lists what every session is working on, and **All
  sessions** has **Back to what needs you**.
- **The Cockpit's held answer is always on screen, and a conversation that cannot be
  read has a way on.** In a narrow window the line with **Cancel** and **Send now**
  stands straight under the card, before the files, and the page scrolls to it the
  moment an answer is held; at a large text size its buttons go under its words
  instead of squeezing them. The line no longer says "Nothing else needs you" above a
  list of sessions that wait, or "has another request" for a session that has none.
  When a saved conversation cannot be read the page says so with **Try again** and
  **Open full conversation**. A long reply kept only in part ends with a button that
  opens the full conversation. A project with no session has its own **New session**
  button, and a session's own copy is described in the same words on the Cockpit and
  on Sessions.
- **The Cockpit has its own message box, works from the keyboard and fits any
  window.** Under the conversation is a box that says who it is for: Enter sends
  your message to the session in front at once, each session keeps its own draft,
  and a message never moves the screen unless it dealt with what the session waited
  for. **Tell it what to do instead**, **Type your own answer** and **Give a hint**
  now make that box ready for your words instead of opening the full conversation;
  words that answer a request are held 5 seconds like every answer and come back to
  the box on **Cancel**. Cancelled words are still the answer they were, so the next Enter
  answers the request again. With nothing in front, a line starts a session from
  one sentence while the Cockpit stays; when something has to be chosen first, or
  the session could not start, the **New session** form opens with your words. While the
  card has the keyboard, **A** allows, **Shift+A** always allows, **D** denies, **I**
  is what to do instead, **1** to **9** answer a question, **S** saves, **B** brings a
  copy into the project, **J** and **K** step through what waits, **R** goes to the
  box, **E** shows all sessions, **N** starts a session and **Z** cancels a held
  answer; a letter typed in a box is only a letter and Enter never answers a
  request by itself. In a narrow window the files are one line that opens in place
  and the answers stand under each other; in a low window the message box is
  straight under the card; on a wide monitor what is read is one capped column and
  the keys are named under the page. A phone that opens a session does not take the
  Cockpit away while an answer is held or while you type.
- **Starting a session from the Cockpit leaves the New session form alone.** A
  request, name or goal you left in **New session** is still there afterwards, and
  the session started from the Cockpit's line does not take that name or join that
  goal. When that form already holds a request and the new session needs something
  first (a helper that is not signed in, a folder that cannot be copied), the
  Cockpit says why under its line and keeps your words there.
- **The Cockpit's boxes say what they can do.** **Send** and **Start** are dimmed
  with "Type a message first" until there is something to send. Why a message did
  not go is said under the box it was typed in. Words typed to start a session
  show as **Draft kept for a new session** while a session is in front, and no
  longer keep a phone's **Open** off the computer unseen. After you answer the last
  waiting session from the box, the next request still comes in front. The keys
  named under a wide page are only the ones that work on what is in front. In a
  low window the whole page is one scroll, and what a session said is kept to a
  readable line length on a wide monitor.
- **A reply that is only a block of code is told by what is in it.** On the Cockpit
  and on Sessions, a session whose last reply was a block of code showed the block's
  language ("text", "sh") as what it said. It now shows the first line inside.
- **The Cockpit names a save briefly and counts changed files once.** After **Save
  changes** the card and the files rail show the save's short name (seven
  characters) instead of all forty, and a finished session with unsaved work says
  "Not saved yet: 1 file changed" without "1 file changed" in front of it.
- **The Cockpit tells sessions apart by their program.** A session's round mark now
  shows the letters of its program on that program's colour (Cl, Cx, Gk, Oc, Ag, and S
  for Sovra) instead of its number. The ring round it says how the session stands:
  whole when it needs you or is ready, dashed when it is stuck, one arc while it works
  and dots when it is idle, with a small solid badge (a dot, an exclamation mark or a
  tick) on the three that wait for you. The state beside the name in front is a filled
  pill with a shape before its words, and the files rail is wider. The arc of a working
  session starts at the right of its ring, as in the chosen drawing.
- **Sovra keeps when each thing in a coding conversation was said.** Every message,
  reply and step is saved with the time it first appeared, so the sessions of a
  project can be read as one conversation in time order. A conversation saved before
  this opens as before; its entries have no time and are never given one.
- **The Cockpit's seats say more in fewer words.** A seat is titled with the name of
  its work (its own copy's folder, else the session's name) instead of "project
  folder" on every seat, and its line says which kind it is: "Asks to run npm test",
  "Asks to fetch https://…", "Stuck: …", "Finished: 3 files changed", or "Ready for
  a task". A session that does
  nothing is **Idle** on its pill as on its card, and the note about a message to a
  session at work is one sentence everywhere: "If you send it a message, it reads it
  when its current step ends."
- **A Cockpit seat is heard by the name it shows, and answers the pointer quietly.**
  A screen reader and the tooltip now say the name of a seat's work with who does it
  and where ("Show #1 Claude in project folder, named Fix the login page"); the name
  was shown and not said. Under the pointer a seat takes the bar's soft ground, and
  the seat in front keeps the page's colour.
- **The Cockpit's title row and bar of sessions look like the chosen drawing.** What
  waits is counted in filled pills with a dot, a triangle or a tick before the words.
  **All sessions** and **New session** show their keys, E and N. The session in front
  is a tab in the colour of the page with a violet line along its top, the sessions
  share a wide bar evenly, and a bar with more sessions than fit ends with **All 9**,
  which lists them all.
- **The status bar under the Cockpit is about the session in front.** It shows what
  that session has used, and nothing on the screen of all sessions. It showed the
  numbers and the model of whichever project was last open.
- **The Cockpit's rail and the screen with nothing in front look like the chosen
  drawing.** The rail is a flush column beside the page with a hairline at its side.
  The file a waiting request is about is filled in amber and says why. File names
  stand out from their folders. **Changes** says where unsaved changes are, and is
  left out for a session that changed nothing. The line "Sovra does not read test
  results yet" is gone: the rail says nothing of checks until Sovra reads them. With
  nothing in front, the heading is large beside its round mark, and each session is
  one row: its program's letters, the name of its work, what it is for and what it
  is doing, with a hairline between rows. **Back to what needs you** is a link in
  the sentence. A narrow page stands these rows closer and leaves out what each
  session is for.
- **The Cockpit's conversation is one chat of every session.** Under the card the
  session in front is read in full, with its program's letters and its name over what
  it wrote and your own messages as bubbles at the far side, while every other session
  of the project is one line among them that shows it when pressed. **Everyone** and
  **Only #1** switch between that and the session in front alone. Rows are in time
  order and show a time where one was recorded; older saved rows stand first under
  "Earlier, time not recorded". A run of steps is a row on a rail that opens in
  place, and over the message box one line names who is next and how long it has
  waited.
- **The Cockpit's band and card of the session in front look like the chosen
  drawing.** The name stands out and what it runs on is quieter after it. Previous,
  next and More are round buttons, and the place is a small chip with the branch in
  small letters. The goal ends in "…" inside the page instead of being cut at its
  edge. The card is a flat lifted surface with the state's colour down its side. A
  short request is shown once, as one chip beside **Wants to run**; a long one keeps
  its room to be read in. Buttons show their keys (A, D, 1 to 9, S, B). **Tell it what
  to do instead** is a filled button and **Deny** has red words. A question is a set of
  lettered tiles in two columns. **Save changes**, **Bring into project** and **Leave
  it for now** are one row. **Stop** is a solid red button at the end of the line, and
  an idle session says "Write below to give Claude something to do in" its folder.
- **The Cockpit's message box, its lines and its frame look like the chosen
  drawing.** The message box is one rounded glass box: a chip inside it says who
  the words are for ("To #1 checkout-validation"), the empty box says "Reply to #1
  Claude", and a round arrow sends. Words the card asked for turn the chip amber,
  with a round **x** back to a plain message. The paperclip for files is a quiet
  sign inside the box. Messages the session has not read yet and **Draft kept for
  …** stand in one quiet row over the box, the drafts at its far end. With nothing
  in front the same box, with the chip **New session**, is at the foot of the page,
  and a list of sessions longer than the page scrolls over it.
  The lines under the card say what was done in stronger words than the rest, with
  a round sign before them; **Cancel** and **Back to #1** show their key, Z; a
  request that arrived has its state's colour down its side; **Send now** is quiet
  after **Cancel**. The bar of keys shows each key as its own cap ("J" "K" next,
  previous; the numbers a question really has) and ends with how many sessions the
  project has. Every band of what is read shares one column, narrower than before,
  with the same room at both sides.
- **The Cockpit in an ordinary laptop window, and what it said that was not so.**
  The conversation now scrolls by itself while the rest of the page stays where it
  is: it takes all the room left under the card, and a small scroll up (a trackpad
  sends a few points at a time) is no longer pulled back to the end. So that it has
  that room in a window about 800 high, the line that names the keys is left out
  (each key is on its button) and "You last said …" is read under **More**. The card
  says a verb once: "Wants to run" and then `touch notes.txt`, "Wants to read" and
  then the file, and a seat keeps "Asks to run …" while your answer is held. "After
  this, nothing else needs you." is only said in front of a session that itself
  waits. The rail no longer says "Nothing changed yet" over "Not saved yet: 1 file
  changed": when the session edited no file itself and its folder has changes,
  **Changes** speaks alone. One finished step reads like several ("Took 1 step ·
  last: Ran a command (exit 0)"). Another session's line is never the line that
  opens a block of code. A seat in the presence bar is no wider than a seat, so one
  session is not a tab across the whole bar. The screen with nothing in front no
  longer shows a cut-off violet frame after a key is pressed.
