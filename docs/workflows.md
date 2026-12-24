# Workflows

A workflow is a task Sovra does the same way every time. You say what you want
in ordinary words, for example "When an invoice arrives, read it, ask me if it
is over 500, then file it".

**Sovra cannot run a workflow in this version.** What is here is the
place where workflows will live: a page, a way to describe a task, and a
shortcut. Nothing you describe is carried out, and nothing runs by itself. To
have Sovra do one thing at a set time today, use [Schedules](schedules.md).
What is planned is on the [roadmap](roadmap.md).

Sovra's helper can build a draft from a description: say what you want done
in an ordinary chat, and it shows a short plan, waits for your answer, then
builds the steps. The draft is off and cannot be turned on yet. You find it
under **Workflows** on the **Artifacts** page.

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

- The Workflows page does not build a workflow from your words, and nothing
  runs one.
- It keeps what you asked for only until you sign out or close Sovra. Nothing
  is saved to disk, so write down anything you want to keep.
- It does not send your words to an AI.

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
