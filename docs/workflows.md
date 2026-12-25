# Workflows

A workflow is a task Sovra does the same way every time. You say what you want
in ordinary words, for example "When an invoice arrives, read it, ask me if it
is over 500, then file it".

**You can build a workflow in this version, by hand or with Sovra's helper. It
cannot be turned on or run yet.** You can start an empty workflow, add steps
to it, move them, name it and keep versions of it. Three things are not here
yet:

- A new workflow cannot be turned on. A workflow has to be tried once before
  it is turned on, so that you see what it would do first, and there is no
  **Try it** button yet. Until there is, **Before it can be turned on** says
  "Try it once before you turn it on. Press Try it."
- Nothing runs a workflow, even one that is on.
- What a step says cannot be changed by hand after it is added. By hand, a
  step can be added, moved and removed.

To have Sovra do one thing at a set time today, use
[Schedules](schedules.md). What is planned is on the [roadmap](roadmap.md).

Sovra's helper can build a draft from a description: say what you want done
in an ordinary chat, and it shows a short plan, waits for your answer, then
builds the steps. The draft is off. You find it on the Workflows page, and
under **Workflows** on the **Artifacts** page. Open it from the Workflows page
to see it and change it.

## Open Workflows

- Press **Workflows** in the menu on the left, under **Schedules**.
- Or type `/workflows` in chat and press Enter, then **Open Workflows**.
  `/workflow` and `/automate` are the same shortcut.
- Or open **Skills** and find **Automate a task**. **Try in chat** puts
  `/workflows ` in the message box for you to finish, and **Try the example**
  fills in an example to send.
- On a paired phone, tap **More → Workflows**.

## Your workflows

The page lists your workflows under **Your workflows**, by name. Each row
says:

- **On** or **Off**;
- **Ready** when it could be turned on, or **Not ready yet**;
- **Changes not in use yet** when it is on and you have changed it since;
- **A change is waiting for you** when Sovra's helper has suggested a change
  that needs your answer.

Press a row to open the workflow. Two workflows may have the same name; the
second is shown with a number, such as "Morning summary (2)".

A workflow whose saved file cannot be read says so in its row and cannot be
opened. You can still **Turn off** such a workflow and **Delete** it. Delete
asks you to press it a second time.

While Sovra is looking for your workflows the page says "Looking for your
workflows…". If it cannot read them it says why and offers **Try again**.

## Start an empty workflow

1. Press **Start an empty workflow**. A box for the name opens on the page.
2. Type a name and press Enter, or press **Create**. You can leave the name
   empty and change it later. **Cancel** or Escape closes the box.
3. The workflow opens beside the chat.

If the workflow cannot be made, the reason is shown under the name, which
stays in the box.

## The workflow beside the chat

Every workflow has a chat of its own. Opening a workflow opens that chat, with
the workflow in a pane beside it.

- The chat is named after the workflow as it was called when the chat was
  first opened. It is listed under **Scheduled** in the chat list on the
  left, apart from the chats you started yourself.
- Another chat does not show the workflow. Go back to the workflow's chat, or
  open the workflow from the Workflows page, and it is beside the chat again.
- If you deleted the workflow's chat, the workflow opens beside the chat you
  are in.
- In a wide window the pane takes half the room. **Full size** makes it cover
  the chat, and **Show the chat** puts it back. **Close** puts it away.
- In a smaller window the pane covers the chat, and **Back to chat** puts it
  away.

You can type in the workflow's chat like in any other.

There is no Save button. Every change is saved as you make it, and the pane
says "Saved." after each one. Closing the pane loses nothing: open the
workflow again from the Workflows page.

Only one pane sits beside the chat. If you open a screen or the code panel
while a workflow is open, the one you opened last is shown, and the workflow
comes back when you close it.

### Name and state

The workflow's name is at the top. Press it to rename the workflow: type the
new name and press Enter or **Save**. Escape leaves the name as it was.

Under the name one line says where the workflow stands:

| The line | Means |
| --- | --- |
| Draft: 2 things to fill in | It has never been on, and two things stop it being turned on |
| Ready to turn on | It is finished: nothing is left to fill in. When it still has to be tried first, that is said under the switch |
| On | It is on, as you see it |
| On. Changes not in use yet | It is on, and you have changed it since |
| Off | It was on before and is off now |
| A change is waiting for your answer | Sovra's helper suggested a change that waits |

### Turn it on and off

The switch says **On** or **Off**. Press it to turn the workflow on or off.

When something stops the workflow being turned on, the switch cannot be
pressed, and each reason is listed under it as a sentence, under **Before it
can be turned on**.

One of those reasons is that the workflow has not been tried as it is now:
"Try it once before you turn it on. Press Try it." A try shows what every
step would do and changes nothing. Any change to the workflow means it has to
be tried again. A workflow that is already on stays on, and a workflow that
was on can be turned off and on again without a new try, as long as it has
not changed. There is no **Try it** button in this version yet, so a workflow
that has never been on cannot be turned on yet.

When Sovra's helper built any part of a workflow that has never been on, the
pane says so under the switch: "Sovra's helper built parts of this. Read what
it can do before you turn it on." Pressing the switch then shows everything
the workflow can do and asks once: **Turn it on** or **Not now**.

Turning a workflow on keeps it as a version. That version is the one in use.
Nothing runs a workflow yet, so turning one on does not start anything.

### Changes not in use yet

When a workflow is on and you change it, the change is saved but not used.
A band under the header says **Changes not in use yet**, and what the changed
workflow can do that the one in use cannot. **Use this version** puts your
changes into use.

When the changed workflow can do more, Sovra shows what and asks once:
**Use this version** or **Not now**.

### Undo and Redo

**Undo** takes back your last change, and **Redo** makes it again. Ctrl+Z and
Ctrl+Shift+Z (⌘Z and ⇧⌘Z on a Mac) do the same while the pane has the
keyboard; Ctrl+Y also redoes. Undo goes back through the changes made since
Sovra was opened.

### The picture

The workflow is drawn from the top down: **When** it starts, then one box for
each step. The two sides of an **If** are side by side.

- **Add a step.** Press a **+** between two boxes, or **Add the first step**.
  Choose the kind: **Do**, **Ask me first**, **If**, **Wait** or **Stop**.
  For **Do**, then choose what it does. The new step is added and picked,
  and a line under the picture lists what it still needs.
- **Move a step.** Drag its box onto a gap. Dropping it anywhere else keeps
  the box where you put it; **Tidy** puts every box back in line.
- **Open a step.** Press its box. A sheet shows its sentence, what it works
  with, what would put it back, and what it still needs. **Remove** takes
  the step out. Removing an **If** that has steps inside it asks first.
- **Move around.** Drag the background to move the picture. The zoom buttons
  and **Fit** change its size.

With the keyboard, Tab to the picture, then use the arrow keys to go from box
to box. Enter opens a step, **M** moves it, and **A** adds a step: choose the
gap with the arrow keys and press Enter. Escape cancels.

If a change is not allowed, nothing moves, and a line under the picture says
why and what to do instead. The line stays until your next change.

A new **If** looks at what the step before it found, so it can only be added
after a **Do** or an **Ask me first**. A new **Wait** waits one minute and a
new **Stop** says "This workflow stopped here". These cannot be changed yet.

### Read it as steps

**Read it as steps**, under the picture, lists the same workflow as numbered
sentences. What is still blank and what needs fixing is shown under the step
it belongs to. The list is open to begin with in a narrow pane.

### What this can do

**What this can do** opens a card that says what the workflow reads, what it
can change, where it can send, and when it will ask you. Every folder is
written in full. Below that:

- **Before it can be turned on** lists everything that stops it, each with
  its step number.
- **Worth knowing** lists things you may leave as they are.

**Close**, Escape, or pressing the button again closes the card.

### A change Sovra's helper suggests

Once a workflow has been turned on, a change by Sovra's helper that Sovra
counts as letting it do more is never made without you. It waits in a band at
the top of the pane, which shows:

- what the change would let the workflow do;
- the steps as they are now and as they would be, with **New**, **Changed**
  and **Taken out** beside the lines that differ;
- **Accept** and **Decline**.

When more than one waits, the band says "1 of 3" and shows the oldest. A
workflow cannot be turned on while a change waits. **Accept** counts for the
workflow as the pane shows it. If it has just changed, nothing is made and
Sovra says "This workflow changed while you were reading. Look again." If you
change the workflow so that a waiting change no longer fits, the change is
taken away and the pane says why.

The helper's other changes are made at once and are shown under **Changes not
in use yet**. These are new words in a question or a message, another file in
the same folder, a **Do** step taken out, one more step of a kind the workflow
already has that names no folder, a shorter wait, and two steps that trade
places. A step that changes something and comes to run before a question it
used to follow waits for you like any other change that lets the workflow do
more.
The band can then say that nothing the workflow can do has changed, so read
the steps before you press **Use this version**.

Before Sovra's helper changes something you made or changed yourself, Sovra
keeps your workflow as a version, so you can bring it back. The version says
"Kept before Sovra's helper changed it."

While a workflow has never been on, the helper's changes are made at once,
because nothing is in use yet. The pane then says "Sovra's helper built parts
of this. Read what it can do before you turn it on." Turning such a workflow
on shows what it can do first and asks: **Turn it on** or **Not now**.

### Versions

**Versions** lists the versions that were kept, newest first. Each says when
it was kept, who changed the workflow before it, why it was kept, and what it
could do that the version before could not. The one in use is marked **In
use**.

- A version is kept each time you turn the workflow on, and before Sovra's helper
  changes something you made or changed yourself.
- **More → Keep this version** keeps the workflow as it is now.
- **Restore this version** asks once, then makes that version the workflow
  you are working on. The workflow as it was is kept as a version first, and
  the version in use does not change.

### Delete

**More → Delete** asks twice before deleting. A workflow that is on has to be
turned off first, and the sheet offers **Turn it off**.

Deleting takes the workflow off the Workflows page and out of
[Artifacts](teams-and-artifacts.md). Sovra has no way to bring a deleted workflow back.
What was saved of it stays in Sovra's data folder on this computer.
The pane closes and the Workflows page says that it was deleted.

## Describe a task

1. On the Workflows page, press **Describe a task in chat**. Chat opens with
   `/workflows ` already in the message box and the cursor after it.
2. Type what you want done, in your own words, and press Enter.
3. The Workflows page opens again and shows your words under **You asked
   for**.

Typing `/workflows file my invoices` in any chat does the same in one step.

**Change it in chat** puts your words back in the message box so you can edit
them. Sending them again replaces what the page shows.

Describing a task this way does not build a workflow. The Workflows page
shows your words back and does not send them to an AI, and it keeps them only
until you sign out or close Sovra. To have Sovra's helper build a draft, say
what you want done in an ordinary chat, without the `/workflows` shortcut.

If **Automate a task** is switched off on the Skills page, the Workflows page
says so and offers **Open Skills** instead of **Describe a task in chat**, and
`/workflows` in chat answers "/workflows is disabled. Enable it in Skills
first." Your words stay in the message box. Switch it on again in **Skills**.
You can still start an empty workflow and open your workflows.

## Related

- [Schedules](schedules.md): run one prompt once or repeatedly.
- [Skills and folder knowledge](skills-and-file-knowledge.md): every skill and
  its shortcut.
- [Workflow internals](workflow-internals.md): for people working on Sovra's
  code.
