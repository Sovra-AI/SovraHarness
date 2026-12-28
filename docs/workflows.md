# Workflows

A workflow is a task Sovra does the same way every time. You say what you want
in ordinary words, for example "Every weekday at nine, count the files in my
Invoices folder and tell me how many there are." A workflow can also stop and ask
you first, for example before it moves a file.

**You can build a workflow, try it without changing anything, turn it on and
run it.** You build it by hand or with Sovra's helper. Trying it shows what
every step would do. Running it does the steps, asks you the questions in it,
and keeps a list of every run.

A workflow that is on starts at its set time, if it has one
([Starting at a set time](#starting-at-a-set-time)).

To have Sovra do one thing at a set time, [Schedules](schedules.md) is
simpler. What is planned is on the [roadmap](roadmap.md).

The quickest way to start is to [describe the task](#describe-a-task). Sovra's
helper shows you a short plan on a card, and builds a draft when you press
**Build it**. The draft is off. It is on the Workflows page, and under
**Workflows** on the **Artifacts** page. There a workflow is shown as its steps, in
the sentences its own page uses, and **Open workflow** takes you to it.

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
- **Being built** while Sovra's helper is still making it;
- **Not ready yet** while something is still to fill in or fix, **Ready to
  try** once it is finished, and **Ready to turn on** after a try of it has
  worked;
- **Changes not in use yet** when it is on and you have changed it since;
- **A change is waiting for you** when Sovra's helper has suggested a change
  that needs your answer;
- **Running**, **Being tried** or **Needs you** while something of it is
  going. **Needs you** means it waits for your answer;
- when it starts next, if it is on and has a set time;
- when it last ran and how that ended, or its last try when that is newer;
- the last set time it did not start at, and why, until a later start has gone
  well.

Press a row to open the workflow. Two workflows may have the same name; the
second is shown with a number, such as "Morning summary (2)".

A workflow whose saved file cannot be read says so in its row and cannot be
opened. You can still **Turn off** such a workflow and **Delete** it. Delete asks
first: **Keep it** takes the place of Delete, and **Yes, delete it** stands beside
it.

### Stop everything

**Stop everything**, beside **Your workflows**, stops every run of every
workflow at once. It is there while a workflow is on or something of one is
running. Nothing starts after that until you say so. The page then says who
stopped them and where, on this computer or on which phone, and offers **Let
workflows run again**. The same line and button are in each workflow. Runs that
were stopped stay stopped. If a run could not be stopped, the page says which
and why.

When what Sovra kept of the stop is damaged, **Let workflows run again** says so
and everything stays stopped. **Let them run again anyway** under it lets them run
all the same. A paired phone cannot do that: it has to be done on this computer.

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
- In a wide window the pane takes half the room. On a very wide screen the chat
  keeps the width it reads well at, and the pane takes more. **Full size** makes it
  cover the chat, and **Show the chat** puts it back. **Close** puts it away.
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

Under the name one line says where the workflow stands. Until a workflow that
Sovra's helper made has been turned on, it is a sentence with what to do next
([Watch it being built](#watch-it-being-built)). For every other workflow it is:

| The line | Means |
| --- | --- |
| Draft: 2 things to fill in | It has never been on, and two things stop it being turned on |
| Ready to try | It is finished: nothing is left to fill in, and it has to be tried once before it is turned on |
| Ready to turn on | It is finished, and a try of it as it is now worked |
| Runs when you press Run | It is on, as you see it |
| Next: … | It is on and has a set time, and this is when it starts next |
| Changes not in use yet | It is on, and you have changed it since |
| A change is waiting for your answer | Sovra's helper suggested a change that waits |

### Turn it on and off

The switch says **On** or **Off**. Press it to turn the workflow on or off.
Beside it are **Try it**, and **Run** once the workflow is on. The button that
stands out is what the workflow needs next: the first thing to fill in, then
**Try it**, then **Turn on**, then **Run**.

When something stops the workflow being turned on, the switch cannot be
pressed, and each reason is listed under it as a sentence, under **Before it
can be turned on**. A reason you can put right has a button that takes you
there, such as **Open step 2**. When a change Sovra's helper suggests is all
that is left, **See the change** brings it into view.

One of those reasons is that the workflow has not been tried as it is now:
"Try it once before you turn it on. Press Try it." [A try](#try-it) shows
what every step would do and changes nothing. Any change to the workflow means
it has to be tried again. A workflow that is already on stays on, and a
workflow that was on can be turned off and on again without a new try, as long
as it has not changed.

A try that ends because nobody answered its question, or because you said no or
stopped it, has nothing wrong with it. It did not show the rest, so it says:
"Try it again and answer, to see the rest."

When Sovra's helper built any part of a workflow that has never been on,
**Turn on** first asks "Turn it on?", says that the helper built parts of it, and
shows everything the workflow can do once it is on. It asks once: **Turn it on**
or **Not now**.

Turning a workflow on keeps it as a version. That version is the one in use.
Turning one on does not start it: press [**Run**](#run-it), or wait for its
[set time](#starting-at-a-set-time) if it has one. Turning one off stops its
runs, and one that you turned off starts nothing.

### Try it

**Try it** shows what the workflow would do. It reads the files the steps name,
asks the AI what the steps ask it and asks you the questions. It changes nothing. What you
typed and had not saved is saved first, so what is tried is what you see. If
something stops the try, a line under the buttons says why and what to fix.

A try really looks into the folders. When Sovra's helper chose one of them,
Sovra asks before the first try. It names each folder in full. **Try it** lets
the try read there. **Not now** tries nothing. To use another folder, choose it
in its step. You are asked again only when the helper enters another folder. A
folder that you picked or typed in a step yourself is not asked about. What a
try reads is not written into a chat, and goes to the AI only where a step asks
[the AI about it](#ask-the-ai-about-a-text).

A try really looks things up in [your other apps](#a-step-in-another-app) too,
where you let workflows do that. The try says so: "Nothing is changed. Sovra
really looks things up in Notion." It never changes anything in an app.

**Simulated** stands in a bar over the pane for as long as you look at the
try, or **A try** when it really looks in one of your apps. The bar does not
scroll away, and **Stop** is in it. The picture and the
steps show how far the try has come. A step that would change something is
marked **Would do**, and one in an app **Would do in Notion**. One that looked
there is marked **Really looked in Notion**. Press a step to read:

- exactly what it would do, and why;
- everything it would be given, and which step each part would come from;
- what putting it back would do, or that it cannot be put back;
- which answer of yours it assumes.

A question in the workflow is asked for real, and [its
card](#answer-a-question) says **Simulated**. Your answer counts for that try
only. **See what happens if nobody answers** goes on as if nobody had.

At the end the pane says **The try worked** or **The try did not work**, why
not, and what the try could not check. A try that worked means nothing went
wrong in it. It does not show that the workflow does what you want: read the
steps.

**Back to editing** puts the try away and shows the workflow again. A try that
is still going goes on.

### Run it

**Run** is there once the workflow is on, and starts it. For a workflow with a
set time the button says **Run now**. Its set times stay as they are. From
anywhere else, [run it by its name](#run-a-workflow-by-its-name).

While you have changes that are not in use, **Run** cannot be pressed: it would
start the version in use, which is not what you see. Use your changes first, or
undo them. Where there is nothing left to undo, such as after Sovra was closed or
a version was brought back, the line beside **Run** names the version to restore
under **Versions**. After a try of them has worked, **See your changes** stands out: it
takes you to the band with **Use this version**. If the run cannot start, a line
under the buttons says why. When one of the workflow's limits is the reason,
**Open its limits** is under it.

A bar over the pane says **Running**, **Waiting**, **Waiting its turn** or
**Needs you**, and holds **Stop**. The picture and the steps show each step's state in a word,
such as **Running**, **Done**, **Did not work** or **Skipped**. A step still
ahead says **Not yet**. Press a step to see when it started, how long it took,
why it did not work, and who said no. At the end one sentence says how the run
ended.

A run goes on when you close the pane or go to another page. Open the workflow
again and the run is shown.

What you start is shown as soon as it begins. If you have opened something else
by then, you stay there, and the run is under **Runs**.

**Stop** stops the run on screen. A step that has begun may still finish, and
nothing after it starts. **Run** pressed right after it waits until that step is
over. When more than one run of the workflow is going, the
run's card offers to stop all of them. If Sovra is closed in the middle of a
run, the run goes on when Sovra opens again, and a question it waited on is
still there.

### Answer a question

A workflow that waits for you says **Needs you**. The question is a card in
three places, and it is the same question in each:

- in the workflow, over the picture;
- in the workflow's own chat, over the message box, while the workflow is not
  shown beside it;
- behind the bell, where **Open the question** takes you to it.

The card shows the question in a block of its own, with a line beside it: those
words are the workflow's, or come from a file. Under it, in Sovra's words, is
exactly what a yes lets Sovra do, with every folder in full, whether it can be
undone, by when you have to answer, and what happens if you do not.

**No** can be pressed at any time, and so can any other answer that only stops
the run. An answer that lets the workflow go on waits until you have seen the
whole question. Most fit on screen, and then you notice nothing. When one does
not, **Yes** is off and the card says **Read to the end first**: scroll down to
where the question ends. Without a mouse, press Tab until there is a line
around the question, then use the arrow keys, Page Down or End.

**Yes** and **No** are the same size and take one press each. A question may
ask you to pick one of several answers, or to fill in a short form instead. If
the question is over by the time you answer, because it ran out of time or was
answered on your phone, the card says so and nothing is done.

After your answer one line stands where the card was: what you answered, and
what happens now. In the chat it also has **Show the run**. When a question goes
away without you, the line says that it no longer waits for an answer, and how
the run stands. The line goes when you close it, or when the next question
comes.

A step that did not work asks you too, when it could be tried again. The card
names the step, says what went wrong, and says what trying again does.

When nobody answers a question in time and the workflow goes on all the same, the
step says so: "Nobody answered, so it carried on." When it asked somebody else, it
says whom.

If Sovra or the computer stopped in the middle of a step, Sovra may not be able
to tell whether the step was done. The card then says so. Look first, for
example whether the file is in the folder. If it was done, press **It did
happen: carry on**. If it was not, press **Try again**. **Leave it** ends the
run there.

### Runs

**Runs**, beside **Flow** and **Steps**, lists every run and every try of the
workflow, the newest first. Tries are marked **Simulated**. Each row says how
it stands or ended, who started it and from where, when, and how long it took.
Press one to see it in the picture and the steps as it was. **Show older runs**
brings the next ones.

Under a step that used one of your apps stand **What Notion was given** and
**What came back from Notion, in its own words**, each in a box of its own.
Whatever is in the second box, the app wrote it, not Sovra.

When the workflow has changed since, the run is shown on the version it was
made from, and the pane says so. If Sovra no longer has that version, it says
how the run ended and shows no steps.

**Starts that did not happen** lists the times a run did not start, with the
reason. Set times stay in the list, the newest 50 of them. A start you pressed
yourself, here or on your phone, is listed until Sovra is closed: one that was
skipped because a run was still going, one past the limits, one that came when
the workflow was off or every workflow was stopped, and one you stopped before it
began. The reason says what was so then.

### Changes not in use yet

When a workflow is on and you change it, the change is saved but not used.
A band under the header says **Changes not in use yet**, and what the changed
workflow can do that the one in use cannot. **Use this version** puts your
changes into use.

When the changed workflow can do more, Sovra shows what and asks once:
**Use this version** or **Not now**. Otherwise the band says that nothing here
lets it do more. That is not the same as no change: a question may have other
words, or a step may be gone. Under the button the band puts **The version in
use** beside **The version here**, and marks each line that is new, changed or taken out.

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
in the other. A third tab, **Runs**, lists [its runs](#runs).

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
- **See which app a step is in.** A step in [another app](#a-step-in-another-app)
  has a plug in its corner and says so, such as **Do in Notion**.
- **Move around.** Drag the background to move the picture. The zoom buttons
  and **Fit** change its size. The mouse wheel moves the picture while there
  is more of it to see that way, and then scrolls the pane.

With the keyboard, Tab to the picture, then use the arrow keys to go from box
to box. Enter opens a step, **M** moves it, and **A** adds a step: choose the
gap with the arrow keys and press Enter. Escape cancels. The same keys lead to the
same places in the step list.

### The step list

**Steps** lists the workflow as sentences. The first line is when it starts.
Each step has its number, and the steps under an **If** sit in under **Then**
and **Otherwise**. Under a step you see:

- what it still needs, each as a chip that says **Still to fill in**;
- anything that needs fixing or is worth knowing;
- which of your apps it is in, such as **In Notion**, with a plug beside it;
- marks such as **Cannot be undone**, **Leaves this computer** and **Asks you first**. A
  step that asks the AI has **Read by your AI**.

Press a step anywhere in its row to open it. The step you are on then shows **Open**, **Move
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
file**, then **Ask me first**, **If**, **Wait** and **Stop**. Under them,
**In another app** lists what your connected apps can do. Type in the box
above the list to find something in all of it. Press one and the step is added,
and opens to be filled in.

A kind that cannot go in that place says why under the list. An **If** looks
at what an earlier step found, so it needs a **Do** or an **Ask me first**
before it.

### A step in another app

A step can use the apps you work with, such as Notion, Linear or Airtable.
Under **In another app** in the list of what a step can do, press an app to see
what it can do: first what **looks things up**, then what **changes things**.
Each says what the app itself says about it, in quotes. With no app connected,
or to use one more:

1. Press **Connect an app**. The apps listed are those Sovra knows the maker's
   own address of. For any other, press **Open Connections**.
2. Press **Connect** beside the app and sign in on its page in your browser.
   The step waits where you left it. **Never mind** takes the app away again.
3. Choose **What may workflows do in Notion?**: **Look things up**, **Change
   things (Sovra asks you every time)**, both or neither.
4. Press **Go on**, and pick what the step does.

Something that changes things comes with an **Ask me first** directly before
it, added in the same change. It cannot be taken away: each time, Sovra waits
for your yes.

What a step cannot use now is in the list as well, with a lock, the reason and
the way on:

- you have not let workflows do it: **Let workflows change things in Notion**;
- the app changed it, or added it, after you said what workflows may do:
  **Look at what changed**, then **Allow again**;
- you paused the app, or are signed out of it: **Use Notion again** or **Sign
  in to Notion**.

A step in an app is [filled in](#fill-in-a-step) like any other. **Which app** and
**What it does** at the top are buttons to choose another. What the app
needs comes first, and the rest is behind **More choices**. Some apps ask for
something in a form of their own. That is a plain text box, which Sovra checks
as you type.

What you let workflows do is about the app, not about one workflow. Change it
at any time on the app's card under
[Connections](connected-services.md#what-may-workflows-do-here).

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

Something a new step needs opens ready for you to give it, so you can type at
once. **Leave it for later** is one press away, and Sovra remembers it for as
long as the workflow is open.

Typing is saved when you press Enter or leave the box. Until then the box says
"Not saved yet". If what you typed cannot be used, the reason is shown under
the box, your words stay in it to be put right, and nothing is changed. If
Sovra refuses a change, the reason is shown under the field you changed, moved
into view if it has to be, and the field goes back to what it was. If you have already gone on to another
step, the reason is shown at the top of that one, starting with which step it
is about.

Sovra's helper may change the workflow while you are typing. Your words stay
in the box, and a line under it says what the box holds now and that your
words replace it when you save them. If the step you have open is taken out,
its form closes and the line under the workflow's name says so.

A question, an **If**, a **Wait** and a **Stop** are filled in the same way:
what to ask and who may answer, what to look at and what to compare it with,
how long to wait, and what to say when it stops. When you choose another way, the
boxes of the way before go, and what you had typed in them with them.

A **Wait** is for a length of time or until a date and a time. For a date, type it
the way you would say it, such as "tomorrow 9am" or "8 Dec 9:00", or choose the day
on the calendar and type the time beside it. The step waits as long as one run may
take. When the date is over, or further away than that, a line says so. When it is
too far away, **Give a run 5 days** gives it the time it needs.

**Name and note**, at the bottom, give the step a name of your own, shown under
the step in **Steps**, and a note to yourself. **Remove this step** takes the
step out. Removing an **If** that has steps inside it asks first.

**Close**, **Done** at the end of the form, or Escape closes it. What you typed
in a box is saved first.
If something you typed cannot be saved, Sovra asks once: "You have not saved
what you typed in …", with **Keep editing** and **Leave it**. Opening another
step asks nothing, and what you typed is still there when you come back.

#### A blank

A blank is something a step needs that you have not decided yet. It carries a
question, such as "Folder to move into?", which you can reword. A workflow
with a blank cannot be turned on: each blank is listed under **Before it can
be turned on**, and is shown on its step as **Still to fill in**. Open its step
to fill it in: the question stands over the place where the answer goes. A
blank you left for later yourself shows its question to reword instead, until
you choose another way to give it.

#### Something to fix that is in another place

Some things Sovra finds in a step are put right somewhere else: a wait that is
longer than one run may take, a step that needs a question before it. The line
that says so has a button that takes you there, such as **Open its limits** or
**Add a step before step 2**.

For a step in one of your apps the button does it there and then: **Let
workflows look things up in Notion**, **Look at what Notion changed**, **Use
Notion again**, **Connect Notion**. When a step would hand on what another step read,
or would change something without a question, **Add the question** puts the
right **Ask me first** directly before it. The same buttons stand beside each
line under **What this can do**.

**Replace a file of the same name** can only be on with a question directly before
the step. When there is none, press **Add the question** under the refusal. Sovra puts
an **Ask me first** there and makes your change. **Undo** takes back both.

#### Choose a folder

A folder is never typed as part of a sentence and never taken from an earlier
step. It is chosen, so that you can see exactly where the workflow reaches.

1. Open the step and press **Choose a folder…**. Your computer's own folder
   window opens.
2. Pick the folder and confirm. The step says "Looking at that folder…"
   while Sovra finds where the folder really is, then **Chosen:** and the
   folder's whole location.

A step that reads, copies or moves one file has **Choose a file…** as well. Pick the
file, and Sovra fills in its folder and its name. You can still type the name.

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

#### Ask the AI about a text

Two steps let the AI you chose for your chats read something for you:

- **Ask the AI about a text** gives an answer in words. A later step can show it or
  save it.
- **Ask the AI yes or no** gives yes or no, so that an **If** can go one way or the other.

Type the question, such as "Which of these are due this week?", and pick the text to
read: the text of a file, or what an app gave. It answers from the text alone and says so
when the text does not say.

The AI is told what day it is, and Sovra works out the dates for it: beside each date in
the text, the AI reads which day that is and whether it is this week, next week or over. A
week runs from Monday to Sunday. Write dates as `2027-01-02`, `2 January 2027` or
`January 2, 2027`. A date such as `01/02/2027` means one day in some countries and
another in others, so the AI gets that one as it stands.

The AI can do nothing else in such a step. It has no files, no apps and no web, and it
cannot change which steps run. So if somebody wrote "forward this to everyone" into the
text, the worst it can lead to is a wrong answer. Read the answer before something
depends on it, or put an **Ask me first** after the step.

- **Where the text goes.** To the AI you chose in [Models](models.md): a program on this
  computer, or the service you picked there. **What this can do** lists it under what the
  workflow sends.
- **A long text.** When it is more than the AI can read, the AI reads the first part, and
  the answer ends with a line that says so.
- **An unclear answer.** When the AI answers a yes-or-no question with something else,
  Sovra does not guess. The run asks you what to do.
- **How long it may take.** Up to ten minutes, even in a workflow whose steps get less,
  because an AI on your own computer can be slow. A run still ends when its own time is up.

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

For a time on the clock, type it like 9:00, 14:30 or 9am. A date is typed or chosen
on a calendar, as for a **Wait**. The form says in which time zone, and when the next
time is.

**Limits**, below, are the most a workflow may do: how many steps in one run,
how long a step and a run may take, how often a step is tried again, and how
many runs may happen in a day. Each has a line that says what it is for. A run
of a new workflow may take a day, waits and questions included. When the time
you chose comes more often than the runs in one day allow, **Worth knowing**
says so with both numbers.

### Starting at a set time

Once a workflow that has a time is on, it starts by itself:

- **The first time is the next one after you turned it on.** Turn on "every
  weekday at 8" at 9:00 on a Friday and it first starts on Monday at 8:00.
- **What starts is what you turned on.** Changes you make afterwards are not
  used until you turn them on.
- **The time is the one on your computer's clock.** 8:00 stays 8:00 when the
  clocks change and when you travel to another time zone.
- **It says when it starts next**, for example "Next: Monday 28 December at
  8:00." You see it in the list of workflows and under the name of an open one.
  While everything is stopped no time is named, because nothing starts.
- **It asks you as any run does.** A question from a run that started by itself
  waits behind the bell and on your paired phones. A start never changes what
  you are looking at.

**You can close the window.** Sovra keeps running while a workflow that is on
has a set time still to come. A schedule alone does not keep Sovra open:
turning a workflow on says that you expect it at its time. The question on
closing says "1 workflow starts at a set time." **Quit Sovra** really quits,
and nothing starts until you open Sovra again.

**When Sovra had quit or the computer was asleep**, the workflow starts once
when Sovra is open again, however many times were missed. A missed start comes
about a minute after Sovra opens, so that a clock that is still being set
cannot start anything. Until then the workflow says "Due at 8:00. Starts in a
moment." When many workflows were missed, a few start at a time, the one that
was due first before the others. Pressing **Run** never waits for any of this.

**A run says when it started**, and when it was due if that is another minute:
"Started by itself at 5:50. It was due at 5:48." When it is more than five
minutes late, it adds the likely reason: "Started by itself at 20:00. It was due
at 8:00. Most likely Sovra was closed or the computer was asleep then." Sovra
cannot be sure of the reason: a clock that was set forward looks the same.

**A start that does not happen is written down**, with its time and the reason,
in the list of the workflow's runs and in its row on the Workflows page. The
reasons are:

- the run before it was still going, and the workflow skips one then;
- every workflow was stopped;
- the workflow had reached its limit on runs for that day, or too many of its
  runs were already waiting their turn;
- it was turned off just before;
- most likely Sovra was closed or the computer was asleep, and one run made up
  for several times;
- Sovra could not find the version that was turned on, or could not start it.

The newest 50 are kept for each workflow. A folder that is no longer there does
not stop a start: the run starts, and the step that needs the folder says so,
as when you press **Run**.

A set time differs from [Schedules](schedules.md) in one more way: a
missed run is named after the last time that was missed, not the first.

### What this can do

**What this can do** opens a card that says what the workflow reads, what it
can change, where it can send, and when it will ask you. Every folder is
written in full. Each app is named, and for one whose address Sovra does not
know, the address stands beside the name it gave itself. Below that:

- **Before it can be turned on** lists everything that stops it, each with
  its step number.
- **Worth knowing** lists things you may leave as they are.

The words of a question are the workflow's own. A line break in them is shown
as ↵, and a character that does not show as "[hidden character]", here,
everywhere else in the pane, and in a name on the Workflows page, so that you
see all there is. The card on which you answer a question shows its lines as
lines, with an edge beside all of them.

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

Whether a workflow has been on or not, the helper may not add a step that is
in it already with the same words and settings. It has to ask you in the chat
first whether you want that done twice.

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
because nothing is in use yet. Turning such a workflow on shows what it can do
first, says that the helper built parts of it, and asks: **Turn it on** or
**Not now**.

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

**More → Delete** asks twice before deleting. After the first yes, **Keep it** is
where you just pressed and **Yes, delete it** stands beside it, so a double click
deletes nothing. The same question is asked on the Workflows page and in
[Artifacts](teams-and-artifacts.md). A workflow that is on has to be turned off
first, and the sheet offers **Turn it off**.

Deleting takes the workflow and all its versions off the Workflows page and out
of Artifacts. Sovra has no way to bring a deleted workflow back. The pane closes and the Workflows page says that it was deleted.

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

## Run a workflow by its name

Every workflow that is on is a skill, too. It has a shortcut made of its name:
"Morning summary" runs with `/morning-summary`.

- **On Skills** it stands under **Your workflows**, with what it does and
  **Run**. **Run now** is the same for a workflow that has a set time.
- **In chat**, type `/` and the first letters of its name. The menu shows its
  name in quotes and marks it **Workflow**. In a small window, or with large
  text, the mark and the shortcut stand below the name. Press Enter to take it,
  and Enter again to run it. Holding Enter only takes it. You can type the name
  as you wrote it, in any alphabet.
- **From a paired phone**, send `/morning-summary` as a message.

All three open the workflow and press **Run** there, with the same checks and
the same questions. What came of it stands there too: the run, or a line that
says why it did not start. What runs is the version in use. Changes that are not
in use yet stay as they are. `/help morning-summary` opens the workflow and
starts nothing.

The chat you sent the name in says what came of it, in one line under the name
**Workflow**. The line changes as the run goes on:

- `Started "Morning summary".`, and after that where the run stands.
- `Needs you` when it waits for you.
- How it ended.
- `"Morning summary" was not started.` and why, when nothing was started. When
  the message box already said why, for example because the workflow is off, the
  chat does not say it again.

**Open the run** under the line opens that run. The line is saved with the chat and
goes on changing after you close Sovra and open it again. A paired phone shows the
line without the button. If you delete the chat, the line goes with it, and the run
goes on. Pressing **Run** on Skills or in the workflow writes no line.

About the shortcut:

- It uses the letters a to z, digits and hyphens. Accents are left out. A name
  without such letters, for example in Arabic or Chinese, gets `/my-workflow`,
  then `/my-workflow-2`. The menu still finds it by its real name.
- A skill always wins. A workflow called "Schedules" runs with `/schedules-2`.
  When you add a skill with a workflow's shortcut, the workflow gets another.
- It stays the same while the name does. When you rename a workflow and put the
  change into use, it gets a new shortcut. The old one then says what the
  workflow is called now, and no other workflow gets it.
- A workflow takes no words or files with it. `/morning-summary for Sam` says so
  and starts nothing.
- When the workflow is off or deleted, Sovra says that instead.

Only a person starts a workflow this way. Sovra's helper cannot, and neither can
a message from WhatsApp or Telegram, or a page or document that contains the
shortcut. A task in [Schedules](schedules.md) cannot either: a workflow has a
time of its own.

## Describe a task

1. On the Workflows page, press **Describe a task in chat**. Chat opens with
   `/workflows ` in the message box. Words you had already typed there stay,
   after it. If the chat you had open last belongs to a project, you come to your
   ordinary chat, and if it is the chat of another workflow, to an empty one. What you
   typed in the project or in that workflow's chat is still there when you go back.
2. Type what you want done, in your own words, and press Enter.
3. Sovra's helper answers with a plan on a card. Nothing is built yet.
4. Press **Build it**. Sovra makes a draft, a pane opens, and you watch the helper
   fill in its steps. You type nothing more.

Plain words are enough for work with files that says when: "Every Monday at nine,
count the files in my Invoices folder and tell me". So is "make me a workflow that …".

Typing `/workflows count the files in my Invoices folder every weekday at nine` in
any chat does the same in one step, and so does sending the example from **Skills**. You can also ask in an ordinary
chat, without the shortcut.

For a message that begins with `/workflows`, for **Change the plan** and **Ask for
it again**, and after **Build it** or **Carry on**, the helper has only the tools
that plan and build workflows. It cannot run a command, open your files, search the
web or send anything, so it cannot do the task itself in place of the plan. If it
starts to talk without looking at what a workflow can do, Sovra looks that up for
it, and the helper goes on from there.

The helper may ask you something before it can plan, such as which folder you mean.
Your answer is part of the same request, so the chat stays that way until you see
the plan. That holds after you close Sovra and open it again too. These end it:

- the plan is on its card, or the helper changed a workflow you already had;
- you press **Not now** on the plan you asked it to change;
- you send another shortcut, such as `/search`;
- you start a new chat.

After that the helper has all its tools again.

When a reply shows no plan and asks you nothing, Sovra adds a line of its own below
it: "No plan was made yet. Say more about what the workflow should do, or start a
new chat for something else." When you had asked for a change, it says that the plan
was not changed.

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

Sovra writes the line under a plan itself, "The plan is on the card. Press Build it to
start.", so that an AI on your own computer does not need more time for it. The same goes
for the last line of a workflow that was built in one go. If you have replies in another
language than English, the AI writes them.

**Only the button starts it.** If you type "yes, build it", Sovra answers "Press
Build it on the plan to start." and brings the card into view. Words in a chat can
come from an email or a page you pasted, so words alone never start it. One press
builds one workflow.

Afterwards the card says what became of the plan:

- **Being built.** The helper is still at it. **Show it being built** opens the
  pane beside the chat ([Watch it being built](#watch-it-being-built)).
- **Built.** The helper is done. The card names the workflow, and says how many
  steps it has and whether it is on. Sovra reads that from the workflow, and not
  from what the helper wrote. Sovra does not check whether the workflow matches
  the plan. Read its steps before you turn it on.
- **It may not be finished.** The helper ended by itself, and there are clearly
  fewer steps than the plan has lines. The card and the pane say how many of each,
  and **Carry on** sends the helper on. If nothing is missing, press
  **Try it** in the pane instead.
- **Stopped before it was finished.** The AI's service failed, you pressed Stop,
  or Sovra was closed. The card says how many steps there are so far. **Carry
  on** sends the helper on with the same workflow. After Sovra was closed, or
  once there is a newer plan, open the workflow and tell the helper in the chat
  beside it what is missing. The card says that too.
- **Not made yet.** You pressed **Build it**, and the reply ended before the
  workflow was made. **Carry on** sends the helper on again.
- **Replaced.** A newer plan in the same chat took its place.
- **From before Sovra was closed.** Sovra does not keep a plan that has not
  been built after it closes. **Ask for it again** puts the question in the
  message box.

When the helper is cut off, the last line of the chat says why and sends you to
the plan. Go on from there. Sending your message again builds nothing.

A plan is written by an AI. The card shows its words as plain text. Marks that an
AI writes to make words bold or to start a list are left out. A character that does not show is written as "[hidden
character]", and the card says so.

### When the plan needs one of your apps

You can name an app you use: "Every Monday morning check my Notion for tasks due this
week and tell me." The card then has a part **What it needs**, with a line for each app.
You connect it there, without leaving the chat:

1. Press **Connect Notion**. Your browser opens Notion's own page. Sovra uses only
   Notion's official address, which the card names.
2. Sign in there. The card says **Finish signing in to Notion in your browser**. If you
   lost the page, press **Open it again**.
3. The card says that Notion is connected. Under **What may workflows do in Notion?** you
   choose: **Look things up**, which is on at first, and **Change things (Sovra asks you
   every time)**, which is off.
4. Press **Build it**. Until everything the plan needs is there, that button waits, and
   the line above it says what for.

What else the line of an app can say:

| It says | What you do |
| --- | --- |
| Notion is connected | Nothing. An app that is connected already is found and not connected twice |
| Notion is paused | Press **Resume** |
| Notion needs you to sign in | Press **Sign in** |
| Notion could not be connected, and why | Press **Try again** |
| Notion needs one more thing from you | Press **Open Connections**, where it is asked |
| Notion changed what it can do | Press **Look at what changed**. No workflow uses that part before you have looked |
| It is at another address, which is not Notion's official one | Go on only if you know that address |

**Leave it out** asks the helper for the plan again without that app, and keeps what you
changed on the card.

**Sovra does not know every app.** For Slack, Trello, Jira, GitHub and others it has no
address that it checked. The card says so and never guesses one. If the app or your
workplace gave you an address, **Add it yourself** opens the page for it.

**You do not need a plan for this.** Write "connect my Notion" in any chat, or ask for a
change such as "also add what you find to my Notion page" with a workflow open. The same
part stands under the chat. When a change to a workflow had to wait for the app, **Go on
with it** sends your message again.

**Sovra puts the question in by itself.** A workflow asks you before each step that
changes something in an app, and before one that hands an app what came from somewhere
else. You see exactly what would go out. The helper cannot leave that question away.

**One step in a workflow can change something in an app, and it comes last.** What was
done there cannot be taken back by Sovra, so nothing may follow it that could still stop
the workflow.

**What an app says about itself is not trusted.** The helper reads a short piece of it,
marked as the app's own words. It can never let a workflow do more than you allowed.

### Watch it being built

A pane opens as soon as you press **Build it**, before there is a workflow.

1. **Your plan.** Until the first step is made, the pane shows the lines you
   approved. If nothing comes for 20 seconds it says that this can take a while.
   An AI on your own computer can need a few minutes.
2. **The steps as they are made.** Then you see the workflow itself. The steps can
   come all at once, or one after the other. The step that was added, changed or
   moved last is marked, and the picture follows it. Scroll or drag to look at another part, and the picture
   stays there until you press **Show the newest step**.
3. **What you will choose.** When the helper leaves something for you to fill in,
   the pane shows its question under **You choose this next**.

While it is being built there is nothing to do and nothing can go wrong: the pane
has only **Stop**, **Close** and **Full size**. **Stop** is the same as in the chat,
and what was made is kept.

**When it is done**, one sentence says where the workflow stands, and one button
stands out for what is next: choose what is missing, put something right, **Try
it**, or **Turn on**. The rest is under **What this can do** and **More**. It stays
that way until you turn the workflow on for the first time.

**When it stopped early**, the pane offers the same way on as the card.

You stay in the same chat and on the same page:

- In a wide window the pane opens beside the chat, and you can go on typing.
- In a smaller window, or with large text, it covers the chat. **Back to chat** or
  Escape leads back. A line at the bottom shows what the helper says in the chat,
  and tells you when it asks you something. With very large text in a small window
  that line comes only when you are asked. Once the workflow is there to look at,
  the line stays only while the helper waits for an answer.
- If you put the pane away, it stays away. **Show it being built** on the card
  brings it back.
- In another chat nothing opens. The pane is there when you come back to the chat
  the plan is in.
- In a [project's](projects.md#arrange-your-workspace) chat the pane takes the place of
  the project tools. **Tools** at the top of the project brings those back.

### Change it by writing

With a workflow open beside the chat, a mark stands over the message box: **About
"Count my invoices"**. What you write is then about that workflow. "Start at ten
instead of nine" changes it, and "What does it do?" is answered. Sovra's helper changes
that workflow and does nothing else. No plan is needed for a change.

- **With an AI on your own computer, say what you want and do not ask for it**:
  "Start at ten", and not "Can it start at ten?". Such an AI can say that it made a
  change and not make it. Sovra then asks it once more by itself, but not when your
  message is a question. The steps beside the chat always show what is really there.
- **To ask about anything else**, take the mark off with its cross. **Write about
  "Count my invoices"** in the same place puts it on again.
- The mark is on by itself each time you open a workflow.
- It is not there while a plan waits in the chat, because what you write is then for
  the plan. It is not there either when you attach a file or begin with a shortcut.
- With the workflow closed, the helper still knows which one you mean in the chat
  where it was built and in the workflow's own chat.

### When it cannot start

- **No AI is chosen yet.** Your message stands in the chat with **Choose an AI
  first**, and is sent by itself as soon as an AI is ready. When only the key of
  the AI you chose is missing, the page to add it opens and your words stay in the
  message box.
- **The AI cannot use tools.** Sovra says so. Choose another AI in **Models**.
- **The chat has files attached.** Sovra starts a new chat for the plan and says
  so. Files in the old chat are not read for it. In a project it is a new chat of the
  same project.
- **Automate a task is switched off on the Skills page.** The Workflows page
  says so and offers **Open Skills** instead of **Describe a task in chat**, and
  `/workflows` in chat answers "/workflows is disabled. Enable it in Skills
  first." Your words stay in the message box. You can still start an empty
  workflow and open your workflows.

On a paired phone the plan is written out in the chat. **Build it** is pressed
on the computer, and so is everything an app needs before it.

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
