# Workflows

A workflow is a task Sovra does the same way every time. You say what you want
in ordinary words, for example "When an invoice arrives, read it, ask me if it
is over 500, then file it".

**You can build a whole workflow in this version, by hand or with Sovra's
helper. It cannot be turned on or run from the screen yet.** You can start an
empty workflow, add steps, fill in what each one says, choose when it starts,
move steps, name it and keep versions of it. Two things are not here
yet:

- A new workflow cannot be turned on. A workflow has to be tried once before
  it is turned on, so that you see what it would do first, and there is no
  **Try it** button yet. Until there is, **Before it can be turned on** says
  "Try it once before you turn it on. Press Try it."
- Nothing starts a workflow yet, even one that is on. There is no button to
  run one, and a workflow is not started at the time you set.

To have Sovra do one thing at a set time today, use
[Schedules](schedules.md). What is planned is on the [roadmap](roadmap.md).

The quickest way to start is to [describe the task](#describe-a-task). Sovra's
helper shows you a short plan on a card, and builds a draft when you press
**Build it**. The draft is off. It is on the Workflows page, and under
**Workflows** on the **Artifacts** page.

## Open Workflows

- Press **Workflows** in the menu on the left, under **Schedules**.
- Or type `/workflows` in chat and press Enter, then **Open Workflows**.
  `/workflow` and `/automate` are the same shortcut. With words after it, the
  shortcut [describes a task](#describe-a-task) instead of opening the page.
- Or open **Skills** and find **Automate a task**. **Try in chat** puts
  `/workflows ` in the message box for you to finish, and **Try the example**
  fills in an example to send.
- On a paired phone, tap **More → Workflows**.

## Your workflows

The page lists your workflows under **Your workflows**, by name. Each row
says:

- **On** or **Off**;
- **Not ready yet** while something is still to fill in or fix, **Ready to
  try** once it is finished, and **Ready to turn on** after a try of it has
  worked;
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
workflow again from the Workflows page. If you typed something that is not
saved yet, closing the pane saves it first, or asks you about it when it
cannot be saved. If you open another workflow instead, what you typed is
there again when you come back to this one, until you close Sovra or sign
out.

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
| Ready to try | It is finished: nothing is left to fill in, and it has to be tried once before it is turned on |
| Ready to turn on | It is finished, and a try of it as it is now worked |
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

A try that ends because nobody answered its question, or because you said no or
stopped it, has nothing wrong with it. It did not show the rest, so it says:
"Try it again and answer, to see the rest."

When Sovra's helper built any part of a workflow that has never been on, the
pane says so under the switch: "Sovra's helper built parts of this. Read what
it can do before you turn it on." Pressing the switch then shows everything
the workflow can do and asks once: **Turn it on** or **Not now**.

Turning a workflow on keeps it as a version. That version is the one in use.
Nothing starts a workflow yet, so turning one on does not start anything.

### Changes not in use yet

When a workflow is on and you change it, the change is saved but not used.
A band under the header says **Changes not in use yet**, and what the changed
workflow can do that the one in use cannot. **Use this version** puts your
changes into use.

When the changed workflow can do more, Sovra shows what and asks once:
**Use this version** or **Not now**. Otherwise the band says that nothing here
lets it do more. That is not the same as no change: a question may have other
words, or a step may be gone. The band puts **The version in use** beside **The
version here**, and marks each line that is new, changed or taken out.

If the version in use can no longer be read, the band says so, and Sovra does
not run it. **Use this version** then shows everything the workflow can do
before it asks.

Your yes counts for what you were shown. If Sovra's helper changes the
workflow while you are reading, nothing is turned on or accepted, and the pane
says "This workflow changed while you were reading. Look again."

### Undo and Redo

**Undo** takes back your last change, and **Redo** makes it again. Ctrl+Z and
Ctrl+Shift+Z (⌘Z and ⇧⌘Z on a Mac) do the same while the pane has the
keyboard; Ctrl+Y also redoes. Undo goes back through the changes made since
Sovra was opened.

### Flow and Steps

Two tabs show the same workflow. **Flow** is a picture of it, and **Steps** is
the same workflow as a numbered list. Everything you can do in one you can do
in the other.

A wide pane opens on **Flow**. A narrow pane, and any pane at a large text
size, opens on **Steps**, because the picture's words are small there. Press
the other tab to change. Sovra shows the tab you chose last until you close
Sovra.

### The picture

The workflow is drawn from the top down: **When** it starts, then one box for
each step. The two sides of an **If** are side by side.

- **Add a step.** Press a **+** between two boxes, or **Add the first step**,
  then [choose what the step does](#add-a-step).
- **Move a step.** Drag its box onto a gap. Dropping it anywhere else keeps
  the box where you put it; **Tidy** puts every box back in line.
- **Open a step.** Press its box to [fill it in](#fill-in-a-step). Press the
  **When** box to choose [when the workflow starts](#when-it-starts).
- **Move around.** Drag the background to move the picture. The zoom buttons
  and **Fit** change its size. The mouse wheel moves the picture while there
  is more of it to see that way, and then scrolls the pane.

With the keyboard, Tab to the picture, then use the arrow keys to go from box
to box. Enter opens a step, **M** moves it, and **A** adds a step: choose the
gap with the arrow keys and press Enter. Escape cancels.

### The step list

**Steps** lists the workflow as sentences. The first line is when it starts.
Each step has its number, and the steps under an **If** sit in under **Then**
and **Otherwise**. Under a step you see:

- what it still needs, each as a chip that says **Still to fill in**;
- anything that needs fixing or is worth knowing;
- marks such as **Cannot be undone** and **Asks you first**.

Press a step to open it. The step you are on then shows **Open**, **Move
up**, **Move down**, **Move to…** and **Remove**. **Move up** and **Move
down** say where the step will land before you press. You can also drag a
step by the handle at its left. Press a **+** between two steps, or **Add a
step** at the end, to [add one](#add-a-step).

With the keyboard, Tab to the list, then use the arrow keys. Enter opens a
step, **M** moves it and **A** adds a step: choose the place with the arrow
keys, then press Enter. Escape cancels.

If a change is not allowed, nothing moves, and a line under the picture or the
list says why and what to do instead. The line stays until your next change.

### Add a step

Pressing a **+** opens **New step**, which says where the step will go and
lists what it can do: every action, such as **Save a note** or **Move a
file**, then **Ask me first**, **If**, **Wait** and **Stop**. Type in the box
above the list to find one. Press one and the step is added, and opens to be
filled in.

A kind that cannot go in that place says why under the list. An **If** looks
at what an earlier step found, so it needs a **Do** or an **Ask me first**
before it.

### Fill in a step

Opening a step shows everything about it, as a form. In a wide pane the form
is beside the picture or the list. In a narrow pane it takes their place, and
**Back to the picture** or **Back to the steps** above it closes it.

At the top is the step's sentence, which changes as you fill the step in.
Under it, each thing the step needs has its name, **(needed)** or
**(optional)**, a line of help and **How to give it**:

- **Type it.** Type the value.
- **Use something from an earlier step.** Press **Choose from earlier steps**
  and pick what an earlier step found, such as "the text from step 2". Only
  steps that have certainly run by then are offered.
- **Write text with earlier results in it.** Type your words, and press **Put
  in something from an earlier step** where a result should go. A result can
  be moved earlier or later in the text, or taken out.
- **Leave it for later.** This leaves a **blank**.

Typing is saved when you press Enter or leave the box. Until then the box says
"Not saved yet". If what you typed cannot be used, the reason is shown under
the box and nothing is changed. If Sovra refuses a change, the reason is shown
under the field you changed, and the field goes back to what it was. If you
have already gone on to another step, the reason is shown at the top of that
one, starting with which step it is about.

Sovra's helper may change the workflow while you are typing. Your words stay
in the box, and a line under it says what the box holds now and that your
words replace it when you save them. If the step you have open is taken out,
its form closes and the line under the workflow's name says so.

A question, an **If**, a **Wait** and a **Stop** are filled in the same way:
what to ask and who may answer, what to look at and what to compare it with,
how long to wait, and what to say when it stops.

**Name and note**, at the bottom, give the step a name of your own, shown under
the step in **Steps**, and a note to yourself. **Remove this step** takes the
step out. Removing an **If** that has steps inside it asks first.

**Close**, or Escape, closes the form. What you typed in a box is saved first.
If something you typed cannot be saved, Sovra asks once: "You have not saved
what you typed in …", with **Keep editing** and **Leave it**. Opening another
step asks nothing, and what you typed is still there when you come back.

#### A blank

A blank is something a step needs that you have not decided yet. It carries a
question, such as "Folder to move into?", which you can reword. A workflow
with a blank cannot be turned on: each blank is listed under **Before it can
be turned on**, and is shown on its step as **Still to fill in**. Fill a blank
by opening its step and choosing another way to give it.

#### Choose a folder

A folder is never typed as part of a sentence and never taken from an earlier
step. It is chosen, so that you can see exactly where the workflow reaches.

1. Open the step and press **Choose a folder…**. Your computer's own folder
   window opens.
2. Pick the folder and confirm. The step says "Looking at that folder…"
   while Sovra finds where the folder really is, then **Chosen:** and the
   folder's whole location.

The location Sovra saves is the folder's real one. If you picked the folder
through a shortcut to it, the step shows the place the shortcut leads to.

If the folder window cannot open, the step says so and shows a box, **Where
the folder is**. Type the folder's whole location there and press Enter. From
a paired phone the folder window never opens, because it would open on the
computer where you could not see it. The same box is shown instead.

A folder that cannot be used is not saved, and the step says why: for
example that there is no folder there, or that Sovra could not find it in
time on a slow or unplugged disk. Choose again to try once more.

Some folders are never used by a workflow: the ones that hold passwords and
keys, a browser's sign-ins, programs that start by themselves, the computer's
own settings or Sovra's own files. Your home folder holds several of these, so
pick a folder inside it, such as Documents. Sovra looks again each time the
step runs. If a folder a step uses is refused then, nothing in it is changed
and the run asks you what to do.

You can choose the next folder while Sovra is still looking at the last one.
If you choose twice for the same thing, the last choice counts. Closing the
step waits until Sovra has looked, so that you see it if a folder cannot be
used.

#### Ask before a file is copied or moved

When an **Ask me first** that asks yes or no stands directly before a step that
copies or moves a file, your yes is for the file as it was when you were asked.
If what is in it changes before you answer, Sovra leaves the file alone, says
that it has changed since the question was asked, and asks you what to do. Look
at the file, and press **Try again from here** if it is still the one you mean.
The same holds for the file that a step would replace. If there was no such
file when the question was asked, the question says so.

### When it starts

Press the **When** box in the picture, or the first line of the step list.
**When it starts** offers:

- **When I press Run**;
- **On weekdays at** a time, or **Every week on** a day at a time;
- **Every few hours** or **Every few minutes**;
- **Once, at a date and time**.

For a time on the clock, type it like 9:00 or 14:30. The form says in which
time zone, and when the workflow would next start if you turned it on now.

**Limits**, below, are the most a workflow may do: how many steps in one run,
how long a step and a run may take, how often a step is tried again, and how
many runs may happen in a day. Each has a line that says what it is for.

### What this can do

**What this can do** opens a card that says what the workflow reads, what it
can change, where it can send, and when it will ask you. Every folder is
written in full. Below that:

- **Before it can be turned on** lists everything that stops it, each with
  its step number.
- **Worth knowing** lists things you may leave as they are.

The words of a question are the workflow's own. A line break in them is shown
as ↵, and a character that does not show as "[hidden character]", here,
everywhere else in the pane, and in a name on the Workflows page, so that you
see all there is.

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
more. The band then says that nothing there lets the workflow do more. It does
not show which steps are different, so read them before you press **Use this
version**.

Before Sovra's helper changes something you made or changed yourself, Sovra
keeps your workflow as a version, so you can bring it back. The version says
"Kept before Sovra's helper changed it."

While a workflow has never been on, the helper's changes are made at once,
because nothing is in use yet. The pane then says "Sovra's helper built parts
of this. Read what it can do before you turn it on." Turning such a workflow
on shows what it can do first and asks: **Turn it on** or **Not now**.

### Versions

**Versions** lists the versions that were kept, newest first. Each says when
it was kept, who changed the workflow before it and from which paired phone,
why it was kept, and what it could do that the version before could not. The
one in use is marked **In use**.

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
The pane closes and the Workflows page says that it was deleted.

The history of its runs is deleted too: what each run was given, what it gave
back, its questions and your answers. A run that is still going is stopped
first. These stay:

- the files, folders and notes its runs made or moved;
- its own chat;
- the workflow as it was saved, in Sovra's data folder on this computer,
  where no page shows it any more.

### How many runs are kept

Sovra keeps the last 1,000 runs of each workflow, tries included. When there
are more, the ones that started first are deleted. A run that has not ended
is never deleted this way, and neither is one that started today.

## Describe a task

1. On the Workflows page, press **Describe a task in chat**. Chat opens with
   `/workflows ` in the message box. Words you had already typed there stay,
   after it.
2. Type what you want done, in your own words, and press Enter.
3. Sovra's helper answers with a plan on a card. Nothing is built yet.
4. Press **Build it**. The helper makes a draft and fills in its steps. You
   type nothing more.

Typing `/workflows file my invoices` in any chat does the same in one step, and
so does sending the example from **Skills**. You can also ask in an ordinary
chat, without the shortcut.

### The plan

The card says **Here is the plan** and lists what the workflow will do, in three
to seven lines. Under **What I assumed** it lists what the helper took for
granted:

- **Change** puts one of them in a box to rewrite. **Save** or Enter keeps what
  you wrote. **Cancel** or Escape leaves it as it was.
- **Take out** crosses it out, and the helper does not build on it. **Put it
  back** undoes that.

The card has three buttons:

| Button | What it does |
| --- | --- |
| **Build it** | The helper builds this plan, with the assumptions as you left them |
| **Change the plan** | Puts "Change the plan:" in the message box, with what you rewrote on the card, for you to finish and send. The helper answers with a new plan |
| **Not now** | Closes the plan. The helper does not bring it up again by itself |

**Only the button starts it.** If you type "yes, build it", the helper asks you
to press **Build it** on the card. Words in a chat can come from an email or a
page you pasted, so words alone never start it. One press builds one workflow.

Afterwards the card says what became of the plan:

- **Built.** **Open the workflow** opens it in its own chat.
- **Not made yet.** You pressed **Build it**, and the reply ended before the
  workflow was made. **Carry on** sends the helper on again.
- **Replaced.** A newer plan in the same chat took its place.
- **From before Sovra was closed.** Sovra does not keep a plan that has not
  been built after it closes. **Ask for it again** puts the question in the
  message box.

A plan is written by an AI. The card shows its words exactly as they are, with
no formatting. A character that does not show is written as "[hidden
character]", and the card says so.

### The draft

When there is room beside the chat, the draft opens there as soon as it is made,
and you watch it fill in. You stay in the same chat and on the same page. In a
smaller window, where it would cover the chat, press **Open the workflow** on
the card instead. If you are in another chat with a workflow open, that one
stays.

In the chat where it was built, and in the workflow's own chat, the helper knows
which workflow you mean: "make it 300 instead of 500" changes that one. Changing
a workflow needs no plan.

### When it cannot start

- **No AI is chosen yet.** Your words stay in the message box, and the chat
  offers the way to choose one. Send them after that.
- **The AI cannot use tools.** Sovra says so. Choose another AI in **Models**.
- **The chat has files attached.** Sovra starts a new chat for the plan and says
  so. Files in the old chat are not read for it.
- **Automate a task is switched off on the Skills page.** The Workflows page
  says so and offers **Open Skills** instead of **Describe a task in chat**, and
  `/workflows` in chat answers "/workflows is disabled. Enable it in Skills
  first." Your words stay in the message box. You can still start an empty
  workflow and open your workflows.

On a paired phone the plan is written out in the chat. **Build it** is pressed
on the computer.

The computer can already be asked about workflows by a phone without its window:
to list them, try, run and stop one, turn it on or off, answer its questions, and
approve a plan. The phone apps do not show this yet. The one thing that needs
Sovra's window open is building by chat. See
[Workflows by message](remote-control.md#workflows-by-message).

## Related

- [Schedules](schedules.md): run one prompt once or repeatedly.
- [Skills and folder knowledge](skills-and-file-knowledge.md): every skill and
  its shortcut.
- [Workflow internals](workflow-internals.md): for people working on Sovra's
  code.
