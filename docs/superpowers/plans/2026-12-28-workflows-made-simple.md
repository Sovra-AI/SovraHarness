# Workflows made simple

Date: 2026-12-28. Branch: `feat/workflow-connections`. Status: being built.

## Why

A person tried Workflows for the first time and said the **+** did nothing, the
screens look awful and are far too complex, and an app's answer is shown as raw
data. They asked for one thing: beautiful and obvious for a person with no
technical knowledge, with all of the power still there.

What they did, and what went wrong:

1. "create a workflow that writes hello in the chat". A plan card came first,
   then a press on **Build it**, then a reply saying it was off beside a card
   saying it was on. The "Hello" went to another chat.
2. "add another block after hello that asks if I'm okay and waits for a
   response, then if yes say good, ask why and expand". It became a straight
   list with two yes-or-no questions and no branch, and the reply claimed
   otherwise.
3. The pane then showed an ended run, a status card, a side-by-side comparison
   of versions, ten buttons, and below them a small grey picture of the old
   version with no way to add a step.

## The rules of the new design

1. **One picture.** The workflow is a column of small cards. It is where a
   person reads it, changes it, watches it run and sees what came back. There
   are no tabs and no second way to look at it.
2. **One button.** **Run** runs exactly what is on the screen. While it runs the
   same button is **Stop**.
3. **A switch only where it means something.** A workflow that starts by itself
   has an on/off switch. One that is run by hand has none, and no sentence
   anywhere calls it on or off.
4. **Everything else is behind ⋯.** Undo, redo, test run, past runs, earlier
   versions, what it is allowed to do, copy, delete.
5. **Things open where they are pressed.** The step list opens at the **+**. A
   card opens in place, with only the fields it needs.
6. **The chat is where it talks.** Its messages, its questions and the person's
   answers appear in the chat the person is in.
7. **No raw data, ever.** An app's answer is a sentence, a list or a table.
8. **Sovra says what it made from the steps**, never from what the AI claims.
9. **The safety rules in the core do not change.** An AI cannot turn on, run or
   accept. The checker's refusals, the gate and the questions before a step that
   cannot be undone all stay.

## The look

Colours, sizes and shadows live in `crates/sovra-ui/src/design/`. No view holds
a raw value.

- **Tile**: a rounded square with an icon, tinted in the colour of the kind of
  step. Talk (lilac): say, notify, save a note. Ask (amber). AI (periwinkle).
  Files (sky). Apps (rose, with the app's initial). Paths and waiting (mint).
  Stop (coral). Start (green). Each has a value for both themes and passes the
  contrast tests. Colour is never the only sign: the icon and the words say it.
- **Card**: one title of a few words, one or two lines about what it does, with
  values from earlier steps as small chips. No numbers, no badges, no kind name
  in front of the sentence. A soft shadow and a hairline, not an outline.
- **Line**: a short line between cards with the **+** in its middle. The **+**
  can always be seen, always be pressed, and has room around it to hit.
- **Start**: a pill at the top, "When I press Run" or "Every Monday at 9:00".
- **Paths**: a rounded fork with "Yes" and "No" as small pills, side by side
  where the pane has room and one under the other where it does not.
- **End**: a dashed "Add a step".
- **Backdrop**: the faint dots and a soft glow at the top.

### Header

Name (press it to rename), one short status under it, then the switch where
there is one, **Run**, **⋯**, full size, close. The status is one thing at a
time, in this order: needs you, running, something to fill in, finished or
failed and when, next start, "Ready".

### The step list

Opens beside the **+** that was pressed, over the picture, which stays where it
is. A field "What should happen here?", then a grid of icon and two or three
words, then the connected apps and **Connect an app**. Everything is in sight
without scrolling at a normal size. Typing filters it, and the last row is
always "Ask Sovra to add …", which sends those words to the chat with the place
they are for. Choosing one adds the card and opens it with the keyboard in its
first field. Escape and a press outside close it.

### A card that is open

Only its own fields, each with a plain label. What is typed is saved as it is
typed. A value from an earlier step is a chip inside the text, put in with "Use
something from an earlier step". **Remove** at the bottom left. **More** holds
the rest: a name, a note, how long to wait for an answer and what happens then.
A question asks "You answer with": **Yes or no**, **Your own words**, **A
choice**, **Your go-ahead**. The last stops the workflow on a no, and is the one
that covers a step that cannot be undone.

### While it runs and after

The card at work has a violet ring and a turning mark. One waiting for a person
has an amber ring and "Your turn". A finished one has a green tick and, under a
hairline, what it gave: "You said Yes", a sentence, or a table of the first few
rows with "See all 12". A path not taken fades. When it ends nothing else
changes: the same cards, the ticks, and a status that says so. The next edit or
Run clears them.

A run from **Past runs** is shown the same way, with "Back to now" in the status
line.

### Changes made by chat

They are made in the picture. New and changed cards glow once and carry a small
"New" or "Changed" until the next press. There is no comparison of versions.
Where a change has to wait for a person (see below), a bar at the bottom of the
picture says so in one sentence with **Keep** and **Undo**.

### The page

"What should Sovra do for you?", one field, three examples, then the person's
own workflows as rows: the tiles of its steps, the name, when it runs, how it
last ended, and one control: **Run**, the switch, or **Answer**.

## What changes underneath

### Run

- `in_use` is the version a person last agreed to. `on` means only that it
  starts by itself. A new `on_since` keeps the timetable's own start, so a Run
  never moves it.
- A desk command for a person only: put the version I see to use. It refuses
  what the checker refuses, then compares with the version last agreed to. When
  something is new and was not agreed, it answers with those sentences, and the
  button asks once: "The first time it runs, this will …" with **Run it**.
- Steps that reach nothing outside Sovra (say, notify, note, ask, wait, if,
  stop) are never new. A step for the AI is new when what it reads comes from a
  file or an app, and not when it is only what the person typed.
- No try is needed first. **Test run** stays, behind ⋯.
- A run started by hand is not stopped because the workflow is not on.
- A `/name` works once a workflow has been put to use.

### A workflow that starts by itself

- A person's change that adds nothing new is live once editing settles.
- One that does waits behind one button, **Make it live**, with the sentences.
  The comparison is with what they last agreed to, so small steps do not add up.
- A change by an AI always waits when the workflow sends or changes anything
  outside Sovra, since its words would go out with nobody there.
- By hand or switched off, a change by an AI is made at once. **Run** asks.

### Where it talks

- The run remembers the chat it was started from, and the workflow remembers the
  chat it was built in or last run from. In that order, then the workflow's own
  chat. A chat that was deleted is passed over and never made again.
- In a project that is shared with other people it uses its own chat, and the
  picture says where.
- A question and its answer are saved as lines of that chat.
- An event of its own, never run started and run finished, which would end a
  reply that is being written.

### Questions

- "Yes or no" with paths is a choice of `Yes` and `No` followed by an **If** on
  it. The picture draws the two as one card with a fork. This is agreed between
  the easy form and the picture: the options are exactly `Yes` and `No`, and the
  **If** compares the answer with `Yes`.
- Plain approval stays for a go-ahead, and still ends the run on a no.
- "Your own words" is a form with one text field, drawn as one plain field.

### The builder

- In the easy form a question can hold `yes` and `no` steps, and can take the
  answer as text. The guide's example is the "are you okay?" workflow above.
- A "why", "what" or "how" question answered with yes or no is refused once with
  a corrected call. So is "if yes" or "if no" in the request when nothing
  branches.
- A clear request that needs no app that is missing is built at once, with no
  plan card. The card stays when an app must be connected first, when the helper
  offers a workflow nobody asked for, and for "change the plan".
- The first accepted edit makes the draft, so a reply that only asks something
  leaves nothing behind.
- Sovra writes the closing sentence from the saved steps.

## Who builds what

| Part | Owns |
| --- | --- |
| Engine | The shared types first, alone and on its own commit. Then Run and going live. Then where it talks. `sovra-core` `workflow_desk*`, `workflow_runs*`, `workflow_chat*`, `workspace*`, `workflows/{run,actions,edit}.rs`, `protocol.rs`, `remote_control/*workflow*`, `skills/workflows.rs`; `sovra-runtime` `workflow_desk*`, `workflow_runs*`, `workflow_actions/mod.rs`, `chat_history.rs`, `remote_control/workflows.rs` |
| Builder | `sovra-core` `workflow_builder*`, `workflows/summary.rs`; `sovra-runtime` `workflow_builder.rs`; `sovra-adk` `workflows*` |
| Picture | `sovra-ui` `workflow_panel/*`, `workflows_view.rs`, `workflow_shortcuts.rs`, `workflow_plan_card.rs`, `workflow_needs.rs`, `design/*`; a new pure file `sovra-core` `workflows/board.rs` |

`docs/`, `changelog.d/` and `skills/builtin.rs` are brought up to date at the
end by whoever puts the parts together. Each part lists the sentences that are
no longer true.

## Proof

- A regression test first for each fault above.
- Headless at 640×420, at 2560 wide and at 200 % text, in both themes, by
  keyboard alone.
- A workflow of 200 steps stays as fast as it was: 2.9 s for a watched run, at
  most 13 redraws a second, 49 ms to change a field.
- The three requests above, word for word, with a local AI, at least five times
  each, counting how many come out right.
- Live, in front of the person.
