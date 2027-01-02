- **Every conversation is drawn from one kit.** The reply row, the caption, your own
  bubble, the steps rail, event lines, the card that asks and the message pill now live in
  one place (`design/chat.rs`), shared by the Cockpit and every chat, so they look the same
  everywhere. See [Chat pieces](docs/styling.md#chat-pieces).
- **The main chat looks like the chosen drawing.** Every reply starts with a round mark and
  one small line that says who wrote it, with which model, in which project and when; its
  words are a little smaller and closer together. Your own message is a bubble at the right
  with "You" over it and its share, read aloud and copy buttons under it; the picture of
  your initials beside it is gone. The message box is one glass pill with the chip that
  says who answers inside it at the left, and the send arrow sits on a soft round ground
  until there is something to send. Nothing was taken away.
- **People, groups and the taught-model talk look like the chat.** The message box on a
  person or a WhatsApp group, the note box on **Groups → Shared**, **Ask group** and the
  box to talk to a model you taught are each one glass pill: a chip that says who the
  words go to, the words, and a round arrow. On Groups the chip opens the choice of
  audience and a paperclip attaches a file. A question to the group shows as your own
  bubble with each answer as a reply under it, and a talk with a taught model shows the
  same way. Nothing was taken away: every button is still there, with the same name.
- **Questions, plans and reviews in a chat look like the chat.** A workflow's question is
  a reply with a round mark and a small line that says which workflow asks; what a yes
  sets going, the plan of a workflow, the form before a new screen, the review of a
  WhatsApp or Telegram message, a project brief and the first step are flat cards with a
  coloured edge that says how they stand. The line that asks about a message you typed
  and did not send, in Chat and in Code, is one status line over the box. The menu under
  `/` is a narrower panel with the shortcut at the end of each row. Nothing was taken
  away: every answer, button and name is still there, and both answers to a go-ahead
  still weigh the same.
- **What a reply did is one quiet line.** Its reasoning and its steps fold on one rail
  under the reply: "Thought for 8s", then "Took 11 steps · 42s · last: …", each opening in
  place. Work that failed or was stopped keeps a mark and says what went wrong without a
  press; opened steps wrap in full with how each ended beside it, and helpers that work
  side by side are lines under each other. "Sovra is thinking…" and "Writing…" are plain
  lines, not a pill.
- **Only what asks you is a card.** A command that waits for your answer is a card with
  its state's colour at the edge, the whole command, and **Allow once**, **Always allow**
  (with the rule it saves inside the button) and **Don't allow** at the end of the row. A
  finished command folds to one line ("Ran … · Done in 4.2s") that opens its output
  again; one that failed stays open. Deep research, the team board, build progress and
  **What Sovra checked** lost their frames and stand on the same rail; a saved artifact,
  a workflow's run and "Writing code" are one line each; the apps a message needs and a
  connection to set up are cards of the same kind.
- **The Sessions panes look like the chat.** In **Code → Sessions → Live panes** a reply
  stands under the program's round mark and a small line with its number, name and
  model; what you told a session is a bubble at the right under "You to" and its name;
  steps that are over fold into one line ("Took 11 steps · last: …") that opens in
  place, and a message you sent while it works shows as a dashed bubble that says it
  waits. Each pane's message box, the box of **New session**, the box of a session of
  another app and the box of **Message several sessions** are one glass pill with a
  mark that says who the words are for and, in the first three, a round arrow. A single
  pane and a private session are as wide as the chat's column. Nothing was taken away:
  every button, name and key is still there, and **Start** and **Send to 3 sessions**
  stay where they were.
- **An open session in Code looks like the chat.** The conversation, the session's name
  and the message box share one column, wider than before, with no band under the
  conversation. The first reply to each request stands under the program's round mark
  (the Sovra logo for Sovra's own helper) and one small line with its number, name,
  model and folder; your request is a bubble at the right under "You to" and the
  session, with read aloud, fork and go back beside it. Each step is a plain line on
  one rail that runs down the whole turn, and only a step that waits for you is a card.
  How a turn ended and what it changed are one quiet line with a round mark. The
  message box rests as one rounded line (attach, how much the helper asks, your words,
  what does the coding, the arrow) and becomes two rows when you write more, attach
  something or the window is narrow; **Undo** and **Redo** are round buttons that say
  their names. The goal is one quiet line over the box, and a message that waits is a
  dashed bubble that says when it goes in. Long thinking scrolls in its own room.
  Nothing was taken away: every button and name is still there. A paired phone reads
  what it read before: the two new lines (who answered, and "You to") are captions,
  which the phone apps of today pass over.
- **The new look holds in a small window and at large text.** In a short Code pane with
  a goal or waiting messages over the box, the box keeps its height and the composer
  scrolls to **Send**. The line that says a workflow was started keeps a readable width,
  and **Show the run** goes under it where there is no room beside it. The main message
  box is 52 high with one line, as drawn. The talk with a taught model stays on its
  last line.
- **The group choice above the message box is a chip like the others.** "Just me" and
  "Uses Family" keep their names and what they do. In a short window with a group
  chosen, the message box grows to two lines before it scrolls, so **Send** stays in view.
