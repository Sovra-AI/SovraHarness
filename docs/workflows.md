# Workflows

A workflow is a task Sovra does the same way every time. You say what you want in
your own words, Sovra builds it, and you press **Run**.

For example: "Say hello and ask if I am okay. If I say yes, ask me why and write
something kind about it." Or: "Every Monday at nine, count the files in my Invoices
folder and tell me."

A workflow can ask you things on the way, use files on this computer, ask your AI
about a text, and use apps such as Notion. It can also start by itself at a time you
choose. To have Sovra do just one thing at a set time, [Schedules](schedules.md) is
simpler.

## Say what you want

1. Press **Workflows** in the menu on the left.
2. Under **What should Sovra do for you?**, write what you want. Say it like you
   would to a friend. Or press one of the **Examples** and change its words.
3. Press **Build it**. A chat opens, and you watch the steps appear.

You can also ask in any ordinary chat: "Make me a workflow that says good morning."
Or describe something that repeats: "Every day at 9 in the morning remind me to drink water."
Or type `/workflows` and then what you want.
If Sovra offers to make a workflow for you, answering yes asks for it too.

Sovra builds it at once. When a workflow cannot do what a repeating message asks for, Sovra
answers it as an ordinary chat message instead without showing an extra "no workflow was made"
note first. When it is done, Sovra says in the chat what it built, for
example: When you press Run, it will say "Hello" in the chat. That is read from the
steps themselves, not from what the AI says about them. Sovra also says what is still
for you to fill in.

- **Sovra may ask you something first**, such as which folder you mean. Just answer.
  Nothing is made while Sovra only asks.
- **One message makes one workflow.** What you pasted under an empty line, as a quote or as
  a piece of code does not count as asking for one. After `/workflows`, and when you answer
  Sovra's question, your whole message counts.
- **Did you paste something?** The AI reads all of your message, so look at the cards before
  you press **Run**.
- **If nothing was made**, a line under the reply says so. Say more about what it
  should do, or start a new chat for something else.
- **Stop** stops the building. What was made is kept, and **Carry on** goes on with it.

You can also make one with your own hands: press **Build one yourself, step by step**
on the Workflows page.

### When you see a plan first

Sometimes Sovra shows a plan on a card, and builds nothing until you press **Build it**
there. This happens when:

- the workflow needs an app that is not connected yet;
- Sovra offers a workflow you did not ask for;
- you asked to see a plan or change one.

Asking for a new workflow directly replaces a waiting plan instead of stopping behind it.

The card lists what the workflow will do and **What I assumed**. Press **Change** to
put an assumption right, or **Take out** to drop it. **Change the plan** lets you write
what should be different. **Not now** closes the card. Typing "yes" does not start it.
Only the button does.

An app the plan needs stands under **What it needs**. Press **Connect**, sign in on the
app's own page in your browser, and choose what workflows may do there. Then press
**Build it**. **Leave it out** asks for the plan again without that app. If Sovra does
not know an app's address, the card says so. Sovra never guesses one.

### When it cannot start

- **No AI is chosen yet.** Your message waits in the chat, and Sovra helps you pick an
  AI there. The message is sent by itself after that.
- **The AI cannot use tools.** Sovra says so. Choose another AI in
  [Models](models.md).
- **The chat has files in it.** Sovra starts a new chat for the workflow and says so. It
  uses the same group as the chat you asked in, or none when that one is **Just me**.
- **Automate a task is switched off.** The Workflows page says so. Press **Open
  Skills** to switch it on. You can still open and run the workflows you have.

## See it

The workflow stands beside the chat as one picture. Each step is a small card. You read
it from top to bottom.

- At the top is what starts it: **When I press Run**, or a time.
- Where it can go two ways, the cards split under **Yes** and **No**.
- A card that needs something from you says **To fill in**.

Under the name, one line says how things stand, such as **Ready**, **1 thing to fill
in**, **Running**, **Waiting for you in the chat** or **Finished yesterday**. When
it waits for you, **Answer** beside that line leads to the question.

In a small window the workflow covers the chat, and **Back to chat** leads back. **Make
it fill the window** gives it all the room. **Show the chat beside it** undoes that.

All your workflows are on the Workflows page under **Your workflows**. Press one to open
it. Its own chat opens with it. Each row says when the workflow runs and how it last
went, and has one button: **Run**, **Answer** when it waits for you, or a switch when it
starts by itself. Two workflows with one name are told apart by a number, such as "Say
Hello (2)". It is called that everywhere: in the list, in its questions, behind the bell
and on your phone.

## Press Run

Press **Run**. Sovra runs exactly what you see. You do not have to test it first. If
something is still to fill in, Run opens that card instead.

**The first time, Sovra may ask once.** If the workflow does something outside Sovra,
such as read or move a file, use an app, or give your AI what it read, a short list says
so:

> The first time it runs, this will:
>
> - Read the text of "tasks.txt" in "Documents".
> - Give the text of "tasks.txt" in "Documents" to the AI you chose for your chats.

Below the list every folder is written in full. Press **Run it**, or **Not now**. The
sentence about the AI is there even when your AI runs on this computer, because you can
choose another one later.

After that, Run does not ask again until something in it is new. Then it says **This will
now also** and lists only that. A workflow that only talks to you, asks you things or
saves notes in Sovra never asks.

**Other words count as new when they leave Sovra**, such as what is looked for in an app,
or the text of a page an app is given. Words you typed into a card yourself need no
question, if you had said yes to that step before. Neither do words that stay in Sovra,
such as a line in a chat or a note.

**Another question, or other answers to choose from, count as new too**, when the workflow
can still do something outside Sovra after your answer. A question you wrote yourself is not
asked about, if you had said yes to that step before.

**Sovra also asks when another answer than before decides, or when a step is done in more
cases than before**, such as a look-up that waited for your yes and would now always be done.

If the list is longer than the space it has, an arrow leads down, and **Run it** can be
pressed once you have seen the end. A very long text is shortened in the list, and the list
says how many letters are missing. Press **Read all of it** under it to open the card. Then
press **Run** again.

### While it runs

**Run** becomes **Stop**. The card at work is marked. A finished card shows what it gave:
your answer, a sentence or a table. If there is more, press **See all** or **Show all of
it**. What an app gave back is never shown as raw data.

**Stop** ends the run. A step that has begun may still finish, and nothing after it
starts.

You can close the workflow, go to another page, or close Sovra. The run goes on when
Sovra is open again, and a question it asked is still there.

### Where it talks

What a workflow says and asks appears in the chat you pressed Run in. If you did not
press Run in a chat, for example because it started by itself, it appears in the chat
the workflow was built in or last run from. If there is none, it appears in the
workflow's own chat.

Three kinds of chat are left out: one you deleted, one that answers people on WhatsApp
or Telegram, and one in a project you share with other people.

### Test run

**⋯** then **Test run, nothing changes** shows what each step would do. It changes nothing
in your files or your apps, and writes in no chat. It does really look: it reads the files,
gives your AI what the workflow gives it, and looks things up in your apps where you allow
that. So a list that begins with **This test run will** first says what of that is new to
you, and you press **Test run** or **Not now**. Your yes allows test runs only: **Run** asks
its own question.

A test run asks you the questions too. Your answers count for that test run only. When it
worked, nothing went wrong in it. That does not mean the workflow does what you want:
read the cards.

### Past runs

**⋯** then **Past runs** lists every run, the newest first. Press one to see it on the
picture as it was then. **Back to now** returns to the workflow. **Starts that did not
happen** lists the times it did not run, and why.

Sovra keeps the last 1,000 runs of each workflow. Older ones are deleted, but never one
that is not over or that began today.

## Answer a question

A question is the last line of the chat, with its buttons or a box to write in. It is behind
the bell as well. There are four kinds:

- **Yes or no.** After each answer the workflow can go another way.
- **Your own words.** Write your answer and press **Send**.
- **A choice.** Press one of the answers.
- **Your go-ahead.** With a yes the workflow goes on. A no ends it there.

Your answer then stands under the question at the right, like everything you write.

When your answer is given to an app, a line above the choices or the boxes says so: **Your
answer goes to Notion.** With more than one box it says which of them.

Before a step that cannot be undone or that sends something out, the question says **If
you say yes, Sovra does exactly this**, and names every place in full.

If a question is long, the line **Read to the end first** stands under the buttons. Scroll
to the end, and you can answer. **No** can always be pressed. In a small window the workflow
shows one question at a time. If more are waiting, press **2 questions wait. Show the
next**.

When Sovra asks before it copies or moves a file, your yes is for the file as it was
then. If the file changes before you answer, Sovra leaves it alone and asks you what to
do.

The question says how long it waits. After that the workflow stops, goes on without an
answer, or asks someone else, as you chose on its card.

If a step did not work and can be tried again, Sovra asks you what to do. If Sovra was
cut off in the middle of a step, it may not know whether the step was done, and it says
so. Look first, then choose.

## Change it

### By writing

With a workflow open beside the chat, **About "Count my invoices"** stands over the
message box. What you write is then about that workflow: "Start at ten instead of nine",
or "What does it do?" Take the mark off with its cross to talk about something else.
In a small window the mark stays when you press **Back to chat**, and **Open** in it leads
back to the workflow.

New and changed cards are marked, and Sovra says in the chat what the workflow does now.
If you do not want the change, press **Undo** in the line **Sovra changed this.**, or
later **⋯** then **Undo**.

With an AI on your own computer, say what you want and do not ask for it: "Start at ten",
not "Can it start at ten?"

### In the picture

- **Add a step.** Press a **+** between two cards, or **Add a step** at the end. Choose
  what should happen there, or type to find it. The last row, **Ask Sovra to add**,
  sends your words to the chat.
- **Open a card.** Press it. It opens where it is, with only what it needs. Press it
  again to close it.
- **Move a card.** Drag it to another place. Or open it, press **More**, then **Move up**
  or **Move down**.
- **Take one out.** Press **Remove** in the open card.
- **Rename the workflow.** Press its name.

What you type is saved as you type it. If something cannot be used, the reason stands
under the field and your words stay in it.

With the keyboard, the arrow keys go from card to card and **Enter** opens one. **A**
adds a step after it, **M** moves it, **Delete** takes it out, and **Escape** closes what
is open. While you look at a past run, **Escape** leads back to the workflow.

### What a step can do

| Step | What it does |
| --- | --- |
| **Say something** | Writes to you in the chat |
| **Ask me** | Waits for your answer, then goes on |
| **Ask the AI** | Reads a text and writes an answer |
| **AI decides** | Reads a text and says yes or no |
| **Notify me** | Shows a small message on your screen |
| **Save a note** | Keeps it with your notes in Sovra |
| **Read a file** | Gives the text of a file |
| **Look in a folder** | Gives the files that are in it |
| **Move a file**, **Copy a file** | Puts it in another folder |
| **Make a folder** | Makes a new, empty one |
| **Choose a path** | Goes one way or another |
| **Wait** | Waits a while, or until a day |
| **Stop here** | Ends the workflow and says why |

Your [connected apps](#use-your-apps) stand below these.

**To use what an earlier step found**, press **Use something from an earlier step** in a
text field and choose it. It stands in your text as a small label.

**To choose a folder**, press **Choose a folder…** and pick it in the window that opens.
Sovra saves where the folder really is. A workflow cannot use folders that hold
passwords, a browser's sign-ins, the computer's settings or Sovra's own files. Your home
folder holds some of these, so pick a folder inside it, such as Documents.

**To replace a file of the same name**, there has to be a question directly before the
step. Press **Add the question** when Sovra says so.

**To wait until a day**, type it as you would say it, such as "tomorrow 9am".

### Ask the AI

**Ask the AI** and **AI decides** use the AI you chose for your chats in
[Models](models.md). That can be a program on this computer or a service on the
internet. The text the step reads goes there.

A card for the AI has two boxes. In **Question** you write what you want to know. In
**Text to read** goes what an earlier step found.

- **What was read never tells the AI what to do.** Nothing from a file, a folder or an app can
  go into **Question**. Sovra does not leave that to the AI: a workflow built that way does not
  run, and the card says what to put right.
- **The AI can only answer.** In such a step it cannot use files, apps or the web, and it cannot
  add a step. A letter that says "send this to everyone" sends nothing.
- **Its answer can still be wrong**, and a letter can be written to mislead it. With **AI
  decides**, a wrong answer takes the workflow the other way. If that would matter, put **Ask
  me** before the step.
- Sovra tells it what day it is and which dates in the text are this week. Write dates as
  `2 January 2027` or `2027-01-02`. A date such as `01/02/2027` means different days in
  different countries, so the AI gets it as it stands.
- If the text is too long, the AI reads the first part, and the answer says so.
- If the AI gives no clear yes or no, Sovra does not guess. It asks you what to do.
- A question to the AI may take up to ten minutes.

## Let it start by itself

Say it in the chat: "Do this every Monday at nine." Or press **When I press Run** at the
top of the picture, choose **At a time**, and set **How often**.

A workflow with a time has a switch beside its name. Switch it on, and it starts by
itself. Sovra asks once about what is new, as Run does. Switch it off, and it no longer
starts by itself, and a run that is going is stopped.

You can still press **Run** at any time. Its times stay as they are. When it is switched
on, Sovra asks whether to run it now as well.

- **The first time is the next one after you switched it on.** The line under the name
  says when that is.
- **The time is the one on this computer's clock.** 8:00 stays 8:00 when the clocks
  change.
- **Sovra has to be running.** You can close the window: Sovra goes on while a workflow
  has a time to come. If you quit Sovra, nothing starts until you open it again.
- **If Sovra was closed or locked, you were signed out, or the computer was asleep**, the
  workflow runs once when Sovra is back, about a minute later, however many times were missed.
  The run says that it is late and why.

### When you change one that is switched on

A change with nothing new in it goes live by itself a few seconds after you stop. When
the change lets the workflow do something new, a bar says **Your changes are not live
yet** and lists what is new. Press **Make it live**. Until then the workflow starts as it
was before.

A change by Sovra's helper always waits for you when the workflow sends or changes
anything outside Sovra. You see the change in the picture, and a bar asks **Sovra changed
this. Keep it?** Press **Keep** or **Undo**. If the bar has more to say than fits, scroll to
its end before you press **Keep** or **Make it live**. If the workflow changed while you were
reading, Sovra asks you to look again.

### Limits

Every workflow has limits, so that it cannot run without end: how many steps a run may
have, how long it may take, and how many runs there may be in a day. Open what starts the
workflow, at the top of the picture, and press **Limits**. A run of a new workflow may
take a day, with the time it waits for you included.

## What it is allowed to do

**⋯** then **What it is allowed to do** says what the workflow reads, what it can change,
where it can send something, and when it will ask you. Every folder is written in full.

**Before it can run** lists what is still to fill in or put right, each with a button that
takes you there. **Worth knowing** lists things you may leave as they are.

You can count on this:

- An AI can never run a workflow, switch one on, or press **Keep** for you.
- Nothing runs unless you press **Run**, send the workflow's name, or switched it on.
- Anything new it can do outside Sovra is shown to you before it can happen.
- A step that cannot be undone always asks you first.
- What a file, a page or a letter says never tells the AI in a step what to do.

## Undo and earlier versions

**⋯** then **Undo** takes back the last change, and **Redo** brings it back. **Ctrl Z** and
**Ctrl Y** do the same. Undo works until you close Sovra.

**⋯** then **Earlier versions** lists how the workflow was before. Sovra saves a version
when you run the workflow after a change, when a change goes live, and before Sovra's
helper changes something you made. **Save this version** saves one now.

**Bring it back** makes an earlier version the workflow again. What you had is saved as a
version first, so nothing is lost.

## Copy it or delete it

**⋯** then **Make a copy** makes a second one to change as you like. The copy is a new
workflow: it is not switched on, and its first Run asks you again.

**⋯** then **Delete** asks you twice. A workflow that starts by itself has to be switched
off first. Its versions and the history of its runs are deleted with it, and Sovra cannot
bring them back. The files, folders and notes it made stay, and so does what it wrote in
your chats.

## Use your apps

A step can use an app such as Notion, Linear or Airtable.

1. Press a **+**. Under **In your apps**, choose the app, or press **Connect an app**.
2. For a new app, press **Connect** and sign in on the app's own page in your browser.
   Sovra uses only the official address it knows.
3. Under **What may workflows do in Notion?**, choose **Look things up**, **Change things
   (Sovra asks you every time)**, or both.
4. Press **Go on**, and choose what the step does.

**Changing something in an app always asks you first**, every time, and shows exactly what
will be sent. You cannot take that question out. A workflow can change something in an app
once, near its end, because Sovra cannot undo what was done there.

A lock means that something cannot be used now. The row says why and has the button that
helps, such as **Sign in to Notion** or **Look at what changed**.

You can also just write it: "Every Monday morning check my Notion for tasks due this week
and tell me."

What workflows may do in an app holds for all of them. Change it on the app's card under
[Connections](connected-services.md#what-may-workflows-do-here). What an app says about
itself is never trusted: it cannot let a workflow do more than you allowed.

## Run it by its name

Once you have run a workflow or switched it on, its name is a shortcut. "Morning summary"
runs when you send `/morning-summary` in a chat. Type `/` and the first letters to find
it. It also stands on **Skills** under **Your workflows**.

Sending the name is the same as pressing Run. The workflow opens beside the chat, runs as
it is now, and asks about what is new. A line in the chat says how it goes, with **Show
the run**.

- The shortcut uses the letters a to z, digits and hyphens. A name in another alphabet
  gets `/my-workflow`. The menu still finds it by its real name.
- Skills come first. If a skill has the same name, the workflow gets a number, such as
  `/schedules-2`.
- When you rename a workflow and run it, its shortcut changes. The old one says what the
  workflow is called now.
- It takes no other words and no files.

Only you can start a workflow this way. Sovra's helper cannot, and neither can a schedule,
a message from WhatsApp or Telegram, or a page that contains the shortcut.

## Stop everything

**Stop everything** on the Workflows page stops every run at once. Nothing starts after
that until you press **Let workflows run again**. The page says who stopped them and
where. Runs that were stopped stay stopped.

## When Sovra is locked or you sign out

If you lock Sovra or sign out, every run waits. None starts, goes on or takes an answer. You
also cannot see, change or make a workflow then, here or on your phone. A step that is going
gets about two seconds to finish.

After you unlock Sovra and sign in, each run goes on where it was. If a step was cut off in the middle,
Sovra looks at what it had done first. When it cannot tell, it asks you. If you use a workflow
with a set time, choose an auto-lock time that suits it: Sovra does not count a workflow as you
being there.

If you [encrypt Sovra's data](login-and-server-alpha.md#opt-in-local-data-encryption), that
covers your workflows, what their runs keep and the short record of each file step.

## On your phone

In a chat on a [paired phone](remote-control.md) you can ask for a workflow in the same
words, and run one by sending its name. When something in it is new, the chat says what,
and you say yes on the computer. Connecting an app, choosing a folder and pressing
**Build it** on a plan are done on the computer too.

A phone can also list, run, stop and switch workflows and answer their questions while
Sovra's window is closed. The phone apps do not show that yet. See [Workflows by
message](remote-control.md#workflows-by-message).

## Related

- [Schedules](schedules.md): have Sovra do one thing, once or again and again.
- [Skills and folder knowledge](skills-and-file-knowledge.md): every skill and its
  shortcut.
- [Workflow internals](workflow-internals.md): for people who work on Sovra's code.
