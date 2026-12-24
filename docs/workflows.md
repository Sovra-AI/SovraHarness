# Workflows

A workflow is a task Sovra does the same way every time. You say what you want
in ordinary words, for example "When an invoice arrives, read it, ask me if it
is over 500, then file it".

**Sovra can build a workflow with you in chat, and cannot run one in this
version.** What you build is saved as a draft that is off. There is nowhere
to turn it on yet, so nothing you describe is carried out and nothing runs by
itself. To have Sovra do one thing at a set time today, use
[Schedules](schedules.md). What is planned is on the [roadmap](roadmap.md).

## Build one in chat

1. In an ordinary chat, say what you want done the same way every time: "Every
   weekday morning, tell me how many invoices are in my invoices folder."
2. Sovra shows a short plan of three to seven lines, and under it what it
   assumed. It asks whether to build it.
3. Answer in your own words. Correct anything it assumed wrongly, and give
   the full location of any folder it should use, such as
   `/home/sam/Invoices`.
4. Sovra builds the workflow a few steps at a time and tells you the steps as
   numbered sentences. Anything it does not know it leaves blank, with a
   question for you, such as "Which folder holds your invoices?". It never
   guesses a folder.

What you get is a draft. Sovra does not turn it on and cannot: only you will
be able to, once this version has a place for it. You find the draft on the
**Artifacts** page under **Workflows**, where it opens as source.

Sovra builds only in your own chat, on this computer or a paired phone, with
an AI that can use tools. It does not build in a chat that has files
attached, in a chat that answers WhatsApp or Telegram, or in a task that
runs by itself.

## Open Workflows

- Press **Workflows** in the menu on the left, under **Schedules**.
- Or type `/workflows` in chat and press Enter, then **Open Workflows**.
  `/workflow` and `/automate` are the same shortcut.
- Or open **Skills** and find **Automate a task**. **Try in chat** puts
  `/workflows ` in the message box for you to finish, and **Try the example**
  fills in an example to send.
- On a paired phone, tap **More → Workflows**.

## Describe a task

1. On the Workflows page, press **Describe a task in chat**. Chat opens with
   `/workflows ` already in the message box and the cursor after it.
2. Type what you want done, in your own words, and press Enter.
3. The Workflows page opens again and shows your words under **You asked
   for**.

Typing `/workflows file my invoices` in any chat does the same in one step.

**Change it in chat** puts your words back in the message box so you can edit
them. Sending them again replaces what the page shows.

## What this version does not do

- It does not run a workflow, and it has nowhere to turn one on.
- The Workflows page and `/workflows` do not build anything: they show what
  you asked for. Building happens in an ordinary chat, as described above.
- The Workflows page keeps what you asked for with `/workflows` only until
  you sign out or close Sovra, and does not send those words to an AI. A
  draft Sovra built in chat is saved.
- It does not show the plan as a card with buttons, and it has no place to
  accept a change Sovra suggests to a workflow.

If **Automate a task** is switched off on the Skills page, the Workflows page
says so and offers **Open Skills** instead of **Describe a task in chat**, and
`/workflows` in chat answers "/workflows is disabled. Enable it in Skills
first." Your words stay in the message box. Switch it on again in **Skills**.

## Related

- [Schedules](schedules.md): run one prompt once or repeatedly.
- [Skills and folder knowledge](skills-and-file-knowledge.md): every skill and
  its shortcut.
- [Workflow internals](workflow-internals.md): for people working on Sovra's
  code.
