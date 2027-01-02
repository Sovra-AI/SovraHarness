- **Every conversation is drawn from one kit.** The reply row, the caption, your own
  bubble, the steps rail, event lines, the card that asks and the message pill now live in
  one place (`design/chat.rs`), shared by the Cockpit and every chat, so they look the same
  everywhere. See [Chat pieces](docs/styling.md#chat-pieces).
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
