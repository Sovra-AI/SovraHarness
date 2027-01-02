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
