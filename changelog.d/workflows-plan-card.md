- **Describe a task, press Build it, and Sovra makes the workflow.** Say what you
  want done and Sovra's helper answers with a short plan on a card. Change or
  take out anything it assumed, then press **Build it**: the helper builds that
  plan, and you type nothing more. **Change the plan** starts a message for you to
  finish, and **Not now** closes the plan. See
  [Workflows](docs/workflows.md#describe-a-task).
- **Only the button starts the building.** The helper can no longer make a
  workflow because you wrote something after its plan. Typed words, a pasted email
  and the AI itself cannot approve a plan, and one press makes one workflow. A
  plan from before Sovra was closed says so and has to be asked for again.
- **Every way to describe a task now builds one.** `/workflows`, `/workflow` and
  `/automate` with words after them, the example on the **Automate a task** card,
  and **Describe a task in chat** all send your words to the helper. Before, they
  only showed your words back. With no AI chosen yet, your message waits in the
  chat and is sent as soon as one is ready.
- **The draft opens beside the chat and fills in as you watch.** You stay in the
  same chat and on the same page. In a small window the card has **Open the
  workflow** instead.
- **The helper knows which workflow you mean.** In a workflow's own chat, and in
  the chat where it was built, "start at ten instead of nine" changes that one.
- **Enter pressed twice on a plan's button sends no half-written message.** With
  words waiting in the message box, press Tab to go on writing after **Build
  it**, **Change the plan**, **Not now** or **Carry on**.
- **The card says what was really built.** While Sovra's helper is at work it says
  that, and the workflow beside the chat does not call missing steps a mistake.
  Then the card names the workflow, says how many steps it has and whether it is
  on, and says that Sovra does not check whether it matches the plan. If the
  helper was cut off, the card says so, and **Carry on** goes on with the same
  workflow. The last line of the chat sends you to the card.
- **A try asks before it looks into a folder Sovra's helper chose.** It names each
  folder in full, once. A folder you chose yourself is not asked about.
- **Asked for a workflow, the helper plans it and does not do the task itself.** After
  `/workflows`, **Change the plan**, **Build it** and **Carry on** it has only the tools for
  workflows. It cannot run a command, open your files or search the web then. When it asks you
  something first, that holds for your answers too, until you see the plan. Another shortcut
  or a new chat leaves it. A helper that starts to talk first is shown what a workflow can do.
- **A reply without a plan says so.** When the helper was asked for a plan, and shows none and
  asks you nothing, Sovra adds a line that says what you can do.
