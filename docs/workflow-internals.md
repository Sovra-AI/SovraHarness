# Workflow internals

This page is for people working on Sovra's code. It describes the pure core of
the workflow engine in `crates/sovra-core/src/workflows/`.

**It is library code with tests, and nothing in Sovra runs it.** The
[Workflows page](workflows.md) has none of it behind it. A person cannot make,
run or see a workflow in Sovra yet. The design it follows is the
[agentic workflows plan](superpowers/plans/2026-12-23-agentic-workflows-plan.md).

| Built | Not built |
| --- | --- |
| This module: the model, the checker, the journal, edits, the picture's layout, the first actions as data | The driver in the runtime that does what `next` says |
| A storage adapter for runs ([Where runs are kept](#where-runs-are-kept)), which nothing uses yet | Anything that starts the runner of the built-in actions |
| The runner of the built-in actions ([Carrying the built-in actions out](#carrying-the-built-in-actions-out)), which nothing starts yet | |
| A Workflows page and a view that draws the picture, both wired to nothing | Any `Command` or `Event`, and any screen wired to the engine |

## The parts

Every file in the module, and what it owns.

| File | Owns |
| --- | --- |
| `mod.rs` | What the module shows to the rest of Sovra, and `WorkflowError`: everything that can be refused, in words a person can read |
| `definition.rs` | A workflow as data: one **When**, a tree of steps, limits, the canonical form and its hash. Values and their shapes. The limits every other file shares |
| `address.rs` | Where a step can go: a list of steps and a gap in it (`Slot`). The picture, the step list and every edit name a place this way |
| `start_time.rs` | When a workflow starts by the clock, in a stored form of its own |
| `effects.rs` | What an action declares: its sentence, its inputs and which of them are places, its result, its class, its undo. What text with a meaning must be. How an undo is filled in. The catalogue of actions |
| `builtin.rs` | The first actions a **Do** step can use, declared as data, and which of them a person may pick |
| `check.rs` | The checker: whether a workflow may be turned on, and why not, in plain words |
| `run.rs` | A run as a journal, the fold that reads it, `next`, which says what to do, and the bounds on what an entry holds |
| `actions.rs` | `ActionRunner`, the port a driver asks through to have one action carried out |
| `store.rs` | The `WorkflowStore` port a driver appends to |
| `summary.rs` | The one writer of every sentence about a workflow, and the "What this can do" card |
| `view.rs` | A run read back for a person: where each step stands |
| `flow.rs` | Where everything in a picture of a workflow goes |
| `edit.rs` | The small checked edits a workflow is built and changed through, the way back from each, and what a change widens |
| `testing.rs` | Workflows and made-up actions the tests share. Not part of what Sovra ships |
| `regressions.rs` | One test for each fault a review of this module found |

Nothing in the module reads a clock, touches a disk or runs anything. Every
function is given the instant it needs.

## How a run moves

```mermaid
flowchart LR
    J[("Journal<br/>numbered entries")] --> F["fold<br/>journal to RunState"]
    F --> N["next<br/>state + workflow + now"]
    N --> E["Effects<br/>run a step, ask, wait,<br/>reach a limit, finish"]
    E --> D["Driver<br/>(sovra-runtime, not built)"]
    D -- "appends what happened" --> J
```

- **A run is its journal.** `fold` turns the entries into a `RunState`. `next`
  takes that state, the workflow and the time, and returns what a driver must
  do. A driver does it and appends the result. Stopping anywhere and reading
  the journal back gives the same state.
- **A step is written down before it is done.** The `StepPlanned` entry holds
  the action, its inputs, the class of this call, the undo the action declares,
  the repeat-safe key and the answered question it relies on. A crash straight
  after the action cannot leave an effect with no record.
- **A finished step is never run again.** `next` does not ask for it and the
  fold refuses an entry that tries.
- **Each entry carries its own number, its run and the hash of the entry before
  it.** A journal with a missing or repeated entry, an entry from another run,
  or an entry that does not follow the one before it is marked as damaged: the
  fold takes in nothing after that point and `next` refuses to go on.
- **The store keeps the journal's head apart from the entries**: how many
  there are and the hash of the last. `load` compares the two, which is what
  shows a journal that was cut short at the end or whose last entry was
  changed. `RunState::entry` builds the next entry, so a driver never fills in
  the number, the run or the hash by hand.
- **An owner counter stops a stale driver.** A driver that starts takes a higher
  number, and an entry carrying a lower one is refused. A driver that takes a
  run over writes `Resumed` first, so a step the old driver left open is known
  to be interrupted. The current owner is the highest on any entry in the
  journal, whether or not the entry fitted, so the fold and a store that looks
  only at the entries always name the same one.
- **A question is one journal entry.** It holds what is asked, the action it
  covers, a hash of exactly that, who may answer, when it runs out of time and
  what happens then. An answer names the hash, is used once, and is refused
  after the time limit. Silence never counts as yes.
- **A run is woken by its index.** `RunState::pending_timers` lists every
  moment at which `next` may have something new to say: a running action's
  deadline, a wait, a question's limit and the run's own time limit. A store
  indexes exactly that list, and `wake_at` is the earliest of it. Past a
  running action's deadline `next` returns `GiveUpWaiting`, and the driver
  writes that no answer came.

## Everything in an entry is bounded

Much of what a run writes down comes from outside: what an action gave back,
a service's own error, what started the run. Each is bounded in the core,
before it reaches the journal, so a store never has to refuse an entry for
its size in words nobody can act on.

| What | Bound | When it is more |
| --- | --- | --- |
| What a step gives back, and what a person fills into a form | `MAX_RESULT_BYTES` (256 KiB of letters) and `MAX_RESULT_DEPTH` (16 deep): `Value::check_size` | A runner reports "cannot tell". The fold refuses the entry |
| What a step is given, every reference looked up | The same rule, names counted too: `Value::check_named` | The run ends before the action is called, with a reason that names the step. The fold refuses a `StepPlanned` or a covered action that holds more |
| What a run is started with | The same rule | `start` refuses, and so does the fold |
| What an undo is given | The same rule | The step cannot be put back, and the reason says so |
| Text built from earlier results | Stopped once it passes 256 KiB, before it is built to its full length | The run ends at that step |
| A question, once every result is dropped in | `MAX_SAID_BYTES` (16 KiB) | The question is not asked and the run ends: a person is shown the whole question or none of it |
| The message a **Stop** ends with | `MAX_SAID_BYTES` | It is cut and ends in "…". The run ends as it should |
| The reason a try, a gate or an undo gives | `MAX_REASON_BYTES` (2,000) | It is cut on a whole letter and ends in "…". It is never refused: how a try ended must always be able to be written down. `RunEvent::failed`, `unknown`, `refused_by_gate` and `undo_failed` do the cutting |
| What a run records about its actions | Whatever is left of an entry | `start` refuses a start that would not fit |
| A whole entry | `MAX_ENTRY_BYTES` (3 MiB of saved text): `JournalEntry::saved_size` | The fold refuses it: "that is too much for Sovra to keep as one entry of a run's history" |

Saved as JSON, 256 KiB of letters is at most about six times as much, when
every letter needs escaping. So the largest entry the engine itself writes
is about 1.6 MiB, the journal takes in nothing over 3 MiB, and a store keeps
4 MiB. A test builds the largest entry of every kind and measures it.

Not bounded here: the names of a run, a workflow and the event that started
it. A store keeps those to 1,024 bytes.

## Asking for a yes

- **Only a yes to a yes-or-no question lets a step that cannot be put back
  run.** The checker refuses a choice or a form in that place, because none of
  their answers is a yes. `next` holds the same line for a run that was started
  some other way.
- **A yes covers one exact action.** A yes-or-no question that stands directly
  before a step that changes something records that step in `covers`: its
  action, its connection, every input already looked up, the class of this
  call, whether it leaves this computer and its declared undo. A screen shows
  it as the real thing; `Covered::words` writes it as a sentence by fixed
  rules.
- **That sentence says everything the call will do.** It is written by the
  writer of every other sentence about an action
  ([The sentences](#the-sentences)), so a move that replaces a file reads as
  one. A folder is named in it as a person names it, by its last name, and
  `Covered::places` gives every place the action reaches in full, one
  sentence each (`It can change things in "/home/sam/Paid".`), to be shown
  beside it.
- **The hash covers all of it**, with the run and the version of the workflow.
  The same question in another run, or before a step that sends to someone
  else, has another hash.
- **The step is compared again when it starts.** A `StepPlanned` names the
  question it relies on. The fold recomputes what it covers from the step and
  refuses the step if the question was not answered yes, or if anything
  differs from what was shown.
- **So a covered step may not use the answer to its own question.** What a yes
  covers cannot depend on the yes. The checker says so.
- A choice or a form before a step covers nothing: it collects something the
  step may use.

## What happens after a crash

It depends on the class of the call. The class belongs to the call, not only to
the action: an action names the cases where one call is stricter.

| Class | After a crash in the middle of the step |
| --- | --- |
| Reads | Runs again |
| Repeat-safe | Runs again with the same key |
| Can be undone | Never runs again by itself. The run parks and asks a person |
| Final | Never runs again by itself. The run parks and asks: "Sovra cannot tell whether this happened" |

An action nobody has described is treated as Final and as leaving this
computer. A look-up on another computer counts as leaving it too, because it
hands over what it asks for. "Can be undone" with no undo declared is Final,
for a stricter case as much as for the action's usual class. A stricter class a
driver writes for one try is kept by every later try of that step.

The repeat-safe key is made from the event that started the run, the workflow,
the step and its place in any repeat. The same event delivered twice carries
the same keys. The store port also lets one event start at most one run.

**The key freezes once a try may have happened.** A try that is known not to
have happened is followed by a new action with a new key. From the first try
that may have gone through, every later try carries that try's key, however
the tries in between ended. A step that is not safe to repeat keeps asking
"Sovra cannot tell whether this happened" for as long as an earlier try may
have gone through, and the button to try again says what that risks.

**A step nobody can vouch for is asked about before the clock ends the run.**
`next` works out what the journal shows before it looks at the run's time
limit: a lost step is asked about however late Sovra comes back, and a run
whose steps have all run ends as done.

**A driver that learns the truth may write it.** After "no answer came back",
and before a person has answered, a driver may record that the step did
happen or did not. The open question is closed as settled, with how. Once a
person has answered, their answer stands and a late word is refused.

A run started by hand takes its event from a press id. The caller mints that id
once, where the button is pressed, and carries it unchanged through every hop.
An id minted where the press is received is new on every delivery, and one
press would start a run each time.

## Stopping

A run that reaches a limit stops exactly as when a person presses **Stop**.
Both write one entry (`LimitReached` or `Stopped`), after which nothing more is
started and nothing is put back by itself. The run then ends as stopped and
says which limit it reached or who stopped it.

A run that falls due while others are already waiting goes behind them, even
when nothing is running at that moment.

## What the checker refuses

The checker returns sentences a person can act on, each naming the step by its
number. Among other things it refuses:

- a step that cannot be put back with no yes-or-no **Ask me first** directly
  before it, or with one that carries on when nobody answers;
- after a step that cannot be put back, anything that can end the run early: a
  step that can fail for good, a question, a wait that can run out, and a
  **Stop** with steps still after it;
- a step that uses the answer to the question that asks whether it may go
  ahead;
- a step that uses an action which exists only to put another step back;
- a place a step reads from, changes or sends to that is taken from an earlier
  step, or built from one in a piece of text
  ([Places](#places-a-workflow-reaches));
- a blank nobody has filled in, with the question to put to the person;
- a result used before its step has certainly run, or from the other branch of
  an **If**;
- a value of the wrong kind, and text that does not fit its meaning: a file
  name with any path part, a drive, a name the computer keeps for itself or a
  dot or space at its end; a folder that is not the full location of one
  folder on this computer; an address that is not one address; characters
  that do not show. A rule on a list is applied to every item;
- text that looks like a password or a key anywhere in the file: notes and
  labels, people's names, the words beside a box, the names of fields. It is
  seen after "key=", in brackets or quotes, in any mix of capitals, and inside
  a web address;
- a workflow that cannot fit inside its own limits: more steps on its shortest
  way through than it allows itself, a step that sends with nothing allowed
  out, waits that are certain to outlast the run;
- a start time that is not a time on the clock, a date that does not exist, or
  one too far off to do arithmetic with.

Waits that only *may* add up past the run's time are a warning, not a refusal.

A finding that lies between two steps names both: the later step and the step
that cannot be put back, or the step and the question it must not depend on
(`Finding::other`). Whoever words a finding again reads the steps from the
finding and never from its sentence.

The checker's work grows in step with the file. The largest file Sovra reads is
checked in a fraction of a second in a debug build.

Three limits are shared by every file that walks a workflow, each defined
once in `definition.rs`: `MAX_DEPTH` (how many **If** steps may sit inside
one another), `MAX_READ_DEPTH` (how far into them a file is followed before
reading stops), and `MAX_STEP_NAME_CHARS` (the longest name of a step).

## The sentences

`summary.rs` holds the one writer of every sentence about an action. A line of
the step list, the words in a box of the picture, what would put a step back,
and the action a person says yes to all come from it. They differ only in
what they know of the inputs, so none can leave out what another says.

An action declares its sentence as pieces (`Phrase`):

| Piece | Reads as |
| --- | --- |
| `Words` | Fixed words: `move` |
| `Input` | The value of an input the step must give. "…" when it is not given |
| `WhenGiven` | Words, then the value, only when an input that may be left out is given: `whose names end in ".pdf"` |
| `WhenYes` | Words only when a yes-or-no input is yes: `, replacing any file of that name already there` |

- **A sentence says everything the call will do.** A move that replaces reads
  `move "a.pdf" from "Inbox" into "Paid", replacing any file of that name
  already there`, and never like an ordinary move.
- **What is only known once the workflow runs is still said.** When a
  yes-or-no input comes from an earlier step or is a blank, the words are
  followed by what decides it: `… already there if [the replace from step 1]
  is yes`.
- **Pieces are joined with one space.** A piece that starts with a comma or
  another mark that belongs to the word before it is joined with none.
- **A test holds every built-in action to it.** For every action and every
  input, changing the input changes the sentence. The inputs left out on
  purpose are listed in that test, each with its reason: today the mark by
  which a runner knows the file its own step made.

## Places a workflow reaches

An action says which of its inputs is a place, and what it does there
(`InputSpec::place`): it reads from it, changes things in it, or sends to it.
Every input also has a label and one line of help, for a picker and for
telling a model what the input is.

- **A place is written in the workflow.** It is a fixed value, or a blank the
  person fills in later. The checker refuses one that is taken from an earlier
  step or built from one in text: "Type or pick the folder for step 3; a
  folder cannot come from an earlier step." A run that was started some other
  way is held to the same line: `next` ends it at that step. So where a
  workflow can reach is fixed before it reads anything from outside.
- **A folder is the one picked for the workflow, by its full location**
  (`TextRule::FolderLocation`): `/home/sam/Invoices`, or
  `C:\Users\Sam\Invoices` on Windows. Each system takes only its own form.
  Every part is a plain name: no ".", no "..", no empty part, nothing that
  does not show, and at most 1,024 bytes. On Windows a folder on another
  computer (`\\server\share`) is not taken. A workflow that comes from another
  kind of computer has its folders picked again.
- **A file is one name inside a folder input** (`TextRule::FileName`), as
  before. It may come from an earlier step, and is checked at the moment it is
  used.
- **A sentence names a folder as a person does**, by its last name in quotes:
  `into "Paid"`. The card lists every place in full under what is done there
  (`Files in a folder you choose: "/home/sam/Paid". This can be put back`), and
  so does `Covered::places` beside a question.
- **A run records what each input must be, and not the words for it.** The
  label and the help are left out of what a run writes down when it starts, so
  rewording one never changes a journal.

Not judged here: a folder on a disk that another computer shares looks like
any other location. Only whatever opens the folder can tell.

## The stored form

A workflow is JSON with a format number. Loading refuses anything it does not
know, and a name written twice in any group of named things. Its identity is
the BLAKE3 hash of its canonical form: names sorted, no spacing, defaults left
out. Layout and the editor's own labels and notes are saved in the same file
under `editor` and are outside the canonical form, so moving a box never
changes the hash.

Today's kinds of step are Do, Ask me first, If, Wait and Stop. Each kind is
saved under its own name, so a kind added later does not change how a workflow
saved today reads or hashes. A field added later must be optional and left out
when it holds its default, for the same reason.

- **A start by the clock is kept in the workflow's own form** (`StartTime`),
  and turned into a schedule's timing only when it is scheduled. Nothing added
  to Schedules can change a workflow's hash. A test pins the stored form.
  Every number in it is bounded before any arithmetic, so an absurd date is
  refused in plain words and never overflows. A one-off time is written one
  way, `2026-12-08T09:00`.
- **A blank** (`Input::Blank`) is a value whoever built the workflow could not
  know, with the question to put to the person. It is part of the stored form
  and of the hash. A workflow that holds one is never ready and never starts.
- **An entry says which pass of a repeat it belongs to** (`Occurrence`), so
  the history written today reads the same once **For each** exists. It is
  empty today, left out of the saved form when empty, and the fold refuses
  one that is not.
- **A step's result is bounded** in size and in depth. A driver calls
  `Value::check_size` before it writes one, and the fold refuses a larger one.
  So is everything else an entry holds
  ([Everything in an entry is bounded](#everything-in-an-entry-is-bounded)).
- **A run records what its actions were when it started**: for every action a
  step uses, and for every action one of those declares as its way back. A
  step is put back next month under the class the run started with, whatever
  the catalogue has become.
- **What travels to a screen or a phone is written out under plain names.**
  A refusal, a widening, a finding, a report, a sentence, the card and a run
  read back all serialise in `snake_case`, and a test pins one value of each.
  They are written out only: nothing reads them back in.
- **Text is compared as it is written.** Titles, choices and the text an
  **If** compares are not brought to one Unicode form first, so two spellings
  of "é" that look alike count as different. The core carries no Unicode
  tables; doing this needs one added to what the core may depend on.

## Reading a run back

`run_view` sets a run's journal against its workflow and gives, for every step
in reading order, where it stands: not reached, waiting, running, done, did not
work, needs you, put back, cannot tell, refused, or skipped because its branch
was not taken. Each step also has its number of tries and its times, and the
run has its status in a sentence.

## What the journal cannot show

The chain and the head show an entry that was lost, repeated, changed or put in
from another run. They do not show a database that was put back whole to an
earlier moment: the head goes back with the entries and the two still agree.
That is not detectable from inside the database. A witness kept outside it is
a later piece.

## Not built yet

- Deciding to run an undo. The journal takes in `UndoStarted`, `UndoFinished`
  and `UndoFailed`, `RunState::undo_for` fills the first of them in, and
  `ActionCall::for_undo` turns it into a call. `next` never asks for one: what
  puts a failed run back, and in which order, is still to come.
- A trial run that shows what each step would do without doing it.
- Standing permission, and what a stopped run may do next.
- The gate that allows, asks about or refuses each call, and the labels on data.
- The other kinds of step: Ask a helper, Decide, Team, Code, For each, At the
  same time, Run another workflow.
- The driver in the runtime. The runner it will hand calls to exists
  ([Carrying the built-in actions out](#carrying-the-built-in-actions-out))
  and nothing starts it.
- Any `Command` or `Event`, and any screen wired to the engine. A Workflows
  page and a view that draws the picture exist, and neither is wired to it.

## The workflow as a picture

`flow.rs` works out where everything in a picture of a workflow goes, and
draws nothing itself. `layout(definition, catalogue, zone)` returns a
`FlowScene`, and the same workflow always gives the same scene. A view in
`sovra-ui` draws a scene and lets a person move around it and drag steps
(`workflow_panel::FlowCanvas`; see
[Sovra native styling](styling.md#workflow-picture)). That view is on no page
yet, so no screen shows a workflow.

Sizes are grid units, never pixels. A box is 24 wide and 8 tall, and a screen
multiplies by one size of its own. A saved place (`editor.places`) is the
top-left corner of a box in the same units.

The invoice example, with `*` for each place a step can be dropped:

```text
        +-----------+
        |When       |
        +-----------+
              *
        +-----------+
        |1 Do       |
        +-----------+
              *
        +-----------+
        |2 If       |
        +-----------+
      +-------+-------+
    Then         Otherwise
      |               |
      *               *
+-----------+   +-----------+
|2.1 Ask me |   |2.2 Do     |
+-----------+   +-----------+
      *               *
      +-------o-------+
              *
        +-----------+           +-----------+
        |3 Do       |...........|undo 3     |
        +-----------+           +-----------+
              *
```

- **Boxes.** The **When**, then one box per step in the order of the step
  list. Each carries its number, its kind, where it is (`slot`: the list it is
  in and its place there; none for the **When**), and its marks: "Cannot be
  undone", "Leaves this computer", "Asks you first". A mark is judged as the
  checker judges the step: by the worst it could do as it is written.
- **Words in a box.** The sentence in a box is the one the step list shows
  without its leading kind word, because the box shows the kind once as its
  heading: under "3 Do", `Move the email called … to the label "Paid".` The
  step list keeps the kind word (`Do: move the email …`). Both are written by
  `summary`, the short one by taking the start off the long one, so they
  cannot disagree. Standing by itself under its heading, the short one starts
  with a capital when it starts with a letter, and so does the **When**'s line
  (`Weekdays at 9:00.`). A line that starts with an earlier result in
  brackets, a quoted question or a number is left as it is.
- **Columns and joins.** The two lists of an **If** are columns side by side
  under its box, and they meet again at a join. Each column has a heading at
  its top, in room of its own: no box and no drop target shares it, so the gap
  above the first step of a column is as tall as every other gap. An empty
  list keeps its column. Columns never overlap, however deep or uneven.
- **Lines.** Each runs straight down or straight across and never through a
  box. The line into a column is marked with the column it enters.
- **The last gap.** A short line (`tail`) runs from under the last step of the
  workflow's own list into the middle of the gap after it, so the last place
  to add a step is joined to the picture. While there are no steps it runs
  from the **When** to the room kept for the first one. It is apart from
  `lines` because it ends at no box and no join.
- **Undo lane.** A step whose action declares a way back has an item on the
  right ("Put it back: …"), joined to it by a line. A step written as a call
  that cannot be put back has none.
- **Two bounds.** `bounds` holds everything. `steps_bounds` holds the steps
  alone, without the undo lane and the lines to it, for a view to centre on.
- **Drop targets.** One for every gap a step can go into, each carrying its
  `Slot` and its name in plain words: "Before step 2", "After step 3", "In
  Otherwise of step 2", "The first step". The name is written here so that the
  picture, a step list and a screen reader all say the same words.
  `slot_at(scene, x, y)` gives the nearest target within 6 units, so a drag
  ends as a `Slot`.
- **Moved boxes.** A box with a saved place is drawn there and still reports
  its tidy place. Its lines follow it and may then cross other boxes. A place
  for a step that is gone is ignored, and no place changes which drop targets
  there are.
- **Arrow keys.** Each box names the box before and after it in the step
  list, and the nearest box in the other column of an **If** around it.

The picture holds exactly the steps `Definition::outline` lists. An **If**
nested deeper than the outline reads is drawn closed, and `not_shown` counts
the steps inside it. The walk over the steps never calls itself, so a deep
workflow cannot run the stack out.

## The first actions, and the port that runs them

Two more files, both pure. Neither does anything by itself, and no screen
lists the actions. What carries them out is described under
[Carrying the built-in actions out](#carrying-the-built-in-actions-out).

| File | Holds |
| --- | --- |
| `actions.rs` | `ActionRunner`, the port a driver asks through to have one action carried out, with `ActionCall` and `ActionOutcome` |
| `builtin.rs` | `BuiltinAction` and `builtin_actions()`: the first actions a **Do** step can use, declared as data |

### One call, three answers

- **A call is what the journal planned.** `ActionCall::for_step` reads a
  `StepPlanned`: the action, the kind of connection, the inputs already looked
  up, the repeat-safe key, the deadline, the class of this call and whether it
  leaves this computer. It adds the run and the workflow, for a runner's own
  record. A driver fills in nothing by hand.
- **An undo is a call too, and the journal fills it in.**
  `RunState::undo_for(step)` gives the `UndoStarted` entry for a step: the
  undo its own entry declared, under the key worked out for it, with every
  input taken from what the step was given and gave back. One pure rule does
  the filling (`UndoDeclaration::fill`) and checks each input against what the
  undo action takes. It refuses in plain words when a part is missing: "Sovra
  cannot put this step back: Sovra never learnt what the step gave back, and
  putting it back needs that." The fold takes an `UndoStarted` only when it
  holds exactly those inputs.
- **`ActionCall::for_undo` reads that entry.** The entry holds less than a
  step's, so the connection comes from the try that is being put back, and
  the class from what the run recorded about the undo action when it started.
  No catalogue is asked. An undo action the run recorded nothing about is
  final and leaves this computer, like any unknown action. The driver gives
  the deadline.
- **A runner answers in one of three ways**, the three the journal keeps apart.

| Answer | When | What the journal does with it |
| --- | --- | --- |
| It happened | The call was carried out, and its result is small enough to keep and of the shape the action declares | `StepFinished`. The step is never run again |
| It did not happen | The runner **knows** nothing was sent and nothing was changed: the call was refused before it started, or the place it went to said clearly that nothing was done | `StepFailed`. The next try is a new action under a new key |
| Cannot tell | Anything after the first thing was sent or changed that did not end in a clear answer: the deadline came, the connection was lost, the answer could not be read or was not what the action declares | `OutcomeUnknown`. A step that is not safe to repeat is never run again by itself |

- **A runner never guesses "it did not happen".** When it is not sure, the
  answer is "cannot tell". That costs a question to a person. A wrong "did not
  happen" costs a message sent twice.
- **A result is checked before it counts.** `ActionOutcome::happened` checks
  the size and the declared shape. A result that fails is "cannot tell", never
  "did not happen": the action was called.
- **A runner can be asked afterwards.** `already_happened` asks the place a
  call went to whether it has seen the call's key. A driver uses it to settle a
  try nobody could vouch for before it asks a person. Most places cannot be
  asked, so the method says "cannot tell" unless a runner does better. "It is
  not there now" is not "it did not happen".
- **For an undo there are two words.** `undo_event` writes `UndoFinished` only
  for "it happened". Anything else is `UndoFailed`, and the step needs fixing by
  hand.
- **The runner and the catalogue must agree.** `runner_gaps(catalogue,
  runner)` lists every action in the catalogue that has no runner, the ones
  that only put another back included, and every action a runner offers that
  the catalogue does not describe. The catalogue lists its own names
  (`ActionCatalogue::names`). Sovra is to check this when it starts.
- **Reasons are sentences a person reads** beside the step. No error codes and
  no names from the code. One of any length is cut to 2,000 bytes when it is
  written down.

### The built-in actions

Every one stays on this computer and needs no connection. Nothing is sent,
no program is run and nothing is deleted for good. Actions that send, or that
read from outside, wait for the gate.

| Action | Takes | Gives back | Class | Way back |
| --- | --- | --- | --- | --- |
| `notify.show` | `title`, `text` | Nothing | Repeat-safe: the same key replaces the same notification | None |
| `chat.say` | `text` | Nothing | Repeat-safe: the same key is the same line | None |
| `note.save` | `title`, `text` | `note` | Can be undone | `note.remove` |
| `note.remove` | `note` | Nothing | Repeat-safe | None |
| `files.list` | `folder`, and `ending` if wanted | `files` (each with `name`, `size`, `changed_time`), `count`, `shortened` | Reads | None |
| `files.read_text` | `file`, `folder` | `text`, `shortened` | Reads | None |
| `files.copy` | `file`, `from`, `into`, `name` | `file`, `fingerprint` | Can be undone | `files.remove_copy` |
| `files.remove_copy` | `file`, `folder`, `fingerprint` | Nothing | Repeat-safe | None |
| `files.move` | `file`, `from`, `into`, and `replace` if wanted | `file`, `fingerprint` | Can be undone. **Final** when `replace` is yes | `files.move_back`, and none when `replace` is yes |
| `files.move_back` | `file`, `out_of`, `back_into`, `fingerprint` | Nothing | Repeat-safe | None |
| `files.make_folder` | `name`, `folder` | `made`, `folder` | Repeat-safe | None |

`folder`, `from`, `into`, `out_of` and `back_into` are folders: each holds
the full location of a folder picked for the workflow, and each is a place.
`files.list` and `files.read_text` read from theirs, a copy reads from `from`
and changes `into`, and every other folder is one the action changes. `file`,
`name` and `ending` are one name each, with no folder in it.

- **Three actions exist only to put another back**: `note.remove`,
  `files.remove_copy` and `files.move_back`. `BuiltinAction::pick` gives them no
  title, and `pickable_actions()` lists the other eight in the order a picker
  shows them, each with a title and one line of description. The catalogue is
  built from that same list (`ActionCatalogue::with_undo_only`), so what a
  picker offers and what the checker lets be a step cannot drift apart: the
  checker refuses a step that uses one of the three, and so does an edit.
- **Making a folder gives back where it is.** `files.make_folder` gives back
  `folder`, the full location of the folder, new or already there. A person
  can pick it for a later step, which then names it as a value written in the
  workflow. No step takes a folder from what an earlier one gave back.
- **Each undo is filled from its step.** `files.remove_copy` gets its file and
  folder from what `files.copy` was given, and `fingerprint` from what the copy
  gave back. The fingerprint is text by which the runner knows the exact file
  again, and it changes when the file's contents do. An undo removes or moves
  the file only while the fingerprint still matches, so a file someone has
  changed since is left alone. A removed copy is deleted, not put in the
  computer's bin ([why](#what-is-not-done-and-not-proven)). A removed note is
  a soft delete.
- **A move that replaces is final.** The file it lands on is gone, so that call
  has no way back and the checker asks for a yes-or-no question directly before
  it. An ordinary move never lands on a file that is already there.
- **A list and a text are bounded.** `files.list` gives back at most
  `MAX_FILES_LISTED` files and `files.read_text` at most `MAX_TEXT_READ_BYTES`
  of text. Both say `shortened` when there was more.

### How a runner must find a file

A file input never takes a location: it carries the `FileName` rule, so the
checker and the journal already refuse a path part, a drive, a name the
computer keeps for itself and characters that do not show. A folder input
carries the `FolderLocation` rule and is written in the workflow
([Places](#places-a-workflow-reaches)). A runner holds three more rules, so
that nothing a file name contains can reach outside its folder:

1. **A folder is the one picked for this workflow, opened by its full
   location.** The runner checks the location again and opens that folder
   itself, following no link on the way and none at the end. A location that
   is not there, is not a folder, or is reached through a link is "it did not
   happen".
2. **A file is one name directly inside that folder.** The runner checks the
   name again and opens it from the folder it has open, never by gluing text
   into a location, and follows no link. A name that is a link is refused.
   The runner checks what it opened, not what it looked at a moment before.
3. **Nothing is written over.** A copy, a move and a new folder are made so
   that they fail when the name is taken, in one step and not by looking
   first. Only a move told to replace may replace.

### Not done here

- The journal hands an undo only what its step recorded. Whether the thing is
  still that thing, the core cannot tell: the runner refuses a note this run
  did not save and a file whose fingerprint does not match
  ([Carrying the built-in actions out](#carrying-the-built-in-actions-out)).
- A run does not refuse a step that uses an undo-only action when it was
  started some other way than through `start`. The checker refuses the
  workflow, and `start` runs the checker.

## Building a workflow through checked edits

`edit.rs` is how a workflow is built and changed. Nothing calls it yet: there
is no `Command`, no chat tool and no screen. A person will build a workflow by
chatting and by dragging boxes in the picture, and both end as the same
`Edit`. The helper in chat never writes a whole workflow. It proposes edits,
and this module makes each one, has the checker read the result, and accepts
or refuses it.

```mermaid
flowchart LR
    C["Chat<br/>the helper proposes edits"] --> E["Edit"]
    P["Picture<br/>slot_at turns a drag into a Slot"] --> E
    E --> A["apply_edits<br/>on a copy, then check"]
    A -- "accepted" --> R["Applied<br/>workflow, way back,<br/>report, what it widens"]
    A -- "refused" --> X["Refusal<br/>reason, fix, steps"]
```

| Function | Does |
| --- | --- |
| `apply_edit(definition, edit, catalogue)` | Makes one edit |
| `apply_edits(definition, edits, catalogue)` | Makes several as one change: all of them or none |
| `apply_reverse(definition, reverse, catalogue)` | Takes a change back |
| `widenings(before, after, catalogue)` | Lists what a change lets the workflow do that it could not do before |
| `edit_widens(definition, edit, catalogue)` | Whether one edit widens anything |
| `Definition::draft(id, title)` | An empty workflow: started by hand, starter limits, no steps |
| `Definition::new_step_id(hint)` | A name for a new step that nothing else has |
| `EditHistory` | The order of changes, for **Undo** and **Redo** |

`Applied` holds the new workflow, the way back (`Reverse`), the checker's
report on the new workflow, and `widens`.

### The edits and their saved form

An edit is saved as its kind's name around its parts, like a step. Names are
in `snake_case`, anything unknown is refused, and a part that is required and
missing is refused. A list of edits is a plain JSON list. A test pins every
line below.

A step is named by its short name (`"step": "file"`). A place for a step is a
`Slot`: the list (`"top"`, `{"then": {"of": "large"}}` or
`{"otherwise": {"of": "large"}}`) and the gap in it, counted from 0.

| Edit | Saved form |
| --- | --- |
| Add a step at a gap | `{"add_step":{"at":{"sequence":"top","index":0},"step":{"wait":{"id":"pause","wait":{"duration":{"ms":60000}}}}}}` |
| Remove a step | `{"remove_step":{"step":"tell"}}` |
| Move a step to a gap | `{"move_step":{"step":"file","to":{"sequence":{"then":{"of":"large"}},"index":1}}}` |
| Replace what a step is, keeping its name | `{"replace_step":{"step":"pause","with":{"stop":{"id":"pause","message":[{"text":"Done"}]}}}}` |
| Give a **Do** step an input | `{"set_input":{"step":"file","input":"label","give":{"value":{"text":"Paid"}}}}` |
| The same, as a blank | `{"set_input":{"step":"file","input":"label","give":{"blank":{"ask":"Which label?"}}}}` |
| The same, from an earlier step | `{"set_input":{"step":"file","input":"subject","give":{"from":{"step":"read","field":["subject"]}}}}` |
| Take an input away | `{"clear_input":{"step":"file","input":"label"}}` |
| Set the **When** | `{"set_when":{"when":"by_hand"}}` or `{"set_when":{"when":{"at_a_time":{"cadence":{"weekdays":{"hour":9,"minute":0}}}}}}` |
| Set the limits (all of them) | `{"set_limits":{"limits":{"max_steps":20,"step_time_ms":60000,"run_time_ms":3600000,"tries_per_step":3,"overlap":"skip","queue_at_most":5,"runs_per_day":50,"budgets":{"calls_per_action":10,"sends_per_run":3}}}}` |
| Rename (either part may be left out) | `{"rename":{"title":"Morning news","description":"What happened overnight."}}` |
| Place a box | `{"place_box":{"step":"read","place":{"x":4,"y":-2}}}` |
| Clear a box's place | `{"clear_place":{"step":"read"}}` |
| Tidy: clear every place | `"tidy"` |
| Set a step's label | `{"set_label":{"step":"read","label":"Read the post"}}` |
| Clear a step's label | `{"clear_label":{"step":"read"}}` |
| Set a step's note | `{"set_note":{"step":"read","note":"Ask Sam"}}` |
| Clear a step's note | `{"clear_note":{"step":"read"}}` |
| Set every place, label and note at once | `{"set_editor":{"editor":{"places":{"read":{"x":1,"y":2}},"labels":{"read":"Read"}}}}` |

The step inside `add_step` and `replace_step`, the input inside `set_input`,
and the `when` and `limits` are written exactly as they are in a stored
workflow.

What each edit does:

- **Add.** Every name in the new step, and in the steps under it, must be new.
- **Remove.** An **If** takes the steps under it with it. The places, labels
  and notes of every step that goes are dropped too.
- **Move.** The gap is named as the lists stand before the move, the way the
  picture shows them while a box is dragged. An **If** moves with the steps
  under it. A gap beside the step itself leaves it where it is. A step cannot
  move into its own branch.
- **Replace.** The new step must carry the same name. The step keeps its own
  place, label and note; those of steps it used to hold are dropped.
- **Rename.** A part that is left out stays as it is. To clear the
  description, give `""`.
- **The last eight** touch only `editor`, so they never change the hash.
  `Edit::is_editor_only` says which they are. A place, label or note is pinned
  only to a step that is there. `set_editor` is mostly written by Sovra itself,
  as the way back from **Tidy** and from taking steps out.

### What is refused, and what is only unfinished

A change is made on a copy, the checker reads the result, and its findings
are compared with the findings on the workflow as it was. A finding is matched
by its kind and its step, never by its words, because adding a step changes the
numbers of the ones after it. So a fault that was already there never blocks
another edit, or the edit that mends it.

**Refused**, whichever edit causes it:

- A step or a gap that is not there; a step moved into its own branch; an
  input set on a step that is not a **Do**; new contents under another name; a
  name that is already used.
- A change that brings in one of these checker findings, which the workflow
  did not have before:

  | `FindingKind` | Means |
  | --- | --- |
  | `StepName` | A step name Sovra cannot use |
  | `TooManySteps` | More steps than Sovra allows |
  | `TooDeep` | More **If** steps inside one another than Sovra allows |
  | `NeedsAskFirst` | A step that cannot be undone has no yes-or-no question directly before it |
  | `AfterFinal` | Something that can end the run comes after a step that cannot be undone |
  | `UsesOwnApproval` | A step uses the answer to its own approval |
  | `UndoOnlyAction` | A step uses an action that exists only to put another step back |
  | `PlaceFromEarlierStep` | A place a step reads from, changes or sends to is taken from an earlier step |
  | `SecretLooking` | Text that looks like a password or a key |

- A result that could not be saved and read back, such as one too large to
  keep.
- A change that could not be taken back exactly. This happens only in a
  workflow from a file where two steps share a name.

**Accepted as a draft.** Every other error only means the workflow is not
finished: `Format`, `Names`, `Limits`, `StartTime`, `NoSteps`,
`UnknownAction`, `Connection`, `Input`, `Blank`, `Reference`, `Comparison`,
`Question` and `Waiting`. The edit is made and `Applied::report` carries
them. Such a workflow is not ready, and `start` still refuses it.

A `Refusal` has a kind, a reason, a fix where one is obvious, the steps it is
about, and which edit of a batch could not be made. The reason is written for
a person with no technical knowledge. A step that is in the workflow is named
by the number the person sees now, because the workflow stays as it is. A
step the change would have added is named as new:

> The new step "send" cannot be undone once it is done, so it needs a
> yes-or-no question directly before it, and one that stops the workflow when
> nobody answers. This change would leave it without one. Put a yes-or-no
> question directly before the new step "send".

Three things to know:

- **Only the result of a batch is judged.** A question and the step it covers
  are added together with `apply_edits`, in either order, when the step could
  not be added alone.
- **Swapping one secret for another on the same step is not seen as new.** The
  checker reports one finding for a step however many secrets it holds. The
  workflow stays not ready either way.
- **A refusal about two steps reads both from the finding.** An `AfterFinal`
  finding carries the later step and, in `other`, the step that cannot be
  undone. The refusal names both by the numbers the person sees now. Nothing
  is read out of the checker's sentence.

### The way back

`Applied::reverse` is a `Reverse`: the edits that undo the change, in order,
and the hash of the workflow they are for. `apply_reverse` gives back a
workflow equal to the one before in every part, `editor` included, and with
the same hash.

- **It is tried before an edit is accepted.** For an edit that adds, removes,
  moves or replaces a step, the way back is run on a copy and compared.
- **It is a type of its own** because `apply_reverse` does not compare
  findings: going back to where a workflow was must always work, even to a
  workflow that has a fault. Such a workflow is not ready. Edits written by a
  person or a helper are a list of `Edit` and always go through `apply_edits`.
- **It is refused for any other workflow.** The hash covers everything but
  `editor`, so the picture may have been tidied in between.
- **It can be written out and never read in.** Written out it is
  `{"applies_to":"<the hash as 64 hex digits>","edits":[…]}`. `Reverse` has no
  way to be made from text: only applying an edit makes one. So nothing that
  arrives from a file, a phone or a helper can be a way back, and the one path
  that skips the comparison of findings cannot be forged. A history of them
  lives in memory. The edits inside one are ordinary edits, and sent through
  `apply_edits` they are judged like any others.
- Removing a step with a place, label or note gives a way back of two edits:
  `add_step`, then `set_editor` with everything the editor kept.

`EditHistory` keeps the order for **Undo** and **Redo** and makes no edits
itself. `record(edits, reverse)` notes a change that was made and clears what
could be redone. `undo()` hands back the `Reverse` to give `apply_reverse`.
`redo()` hands back the edits to give `apply_edits` again. It keeps a bounded
number of changes (100 unless told otherwise) and forgets the oldest first.

### What a change widens

`widenings` compares two workflows and returns a list of `Widening`: a kind,
the steps it is about, and a sentence. `Applied::widens` holds the same list
for every accepted change, so a screen can show it first and by itself.
Tightening and neutral changes give nothing: other text, labels, layout, lower
limits, an added question.

| `WideningKind` | Reported when |
| --- | --- |
| `NewAction` | A step uses an action the workflow did not use |
| `NewConnection` | A step works through a kind of connection the workflow did not use |
| `LeavesThisComputer` | A step leaves this computer and none did before |
| `SendsSomewhereNew` | A step names someone or somewhere to send to that it did not name before (`Step 2 can now send to "Everyone at work".`); a step's action sends to a kind of place the workflow did not send to; a new step leaves this computer and names no place of its own |
| `ReadsSomewhereNew` | A step names a place to read from that it did not name before (`Step 2 can now read from "/home/sam/Inbox".`) |
| `ChangesSomewhereNew` | A step names a place to change that it did not name before (`Step 3 can now change things in "/home/sam/Paid".`) |
| `LooserClass` | A step can now do more: change where it only read, or do something that cannot be undone |
| `UndoChanged` | A step's way back is gone or is another one |
| `RunsInOtherCases` | A step that changes or sends something moved out of a branch it was in |
| `QuestionRemoved` | A question is gone while the step it covered stays, or a question that covered no step is gone |
| `QuestionMoved` | A yes-or-no question no longer stands directly before the step it covered |
| `NotYesOrNo` | A yes-or-no question now asks for a choice or a form |
| `MorePeopleMayAnswer` | Someone new may answer, a second round included |
| `LongerToAnswer` | A question waits longer, a second round included |
| `CarriesOnUnanswered` | A question now lets the run carry on when nobody answers |
| `StopRemoved` | A **Stop** is gone |
| `IfChanged` | What an **If** looks at, or what it compares that with, changed |
| `LimitRaised` | Any limit or budget went up, or runs now queue where they were skipped |
| `WhenChanged` | The **When** changed |

- **A place is reported exactly.** An action says which of its inputs are
  places ([Places](#places-a-workflow-reaches)). A place a step names that it
  did not name before is reported with what the step can do there and the
  place in full. Places are compared step by step: a step that now moves files
  into another folder can do something new, even when some other step already
  used that folder. A blank reaches nowhere, so it is reported when it is
  filled in.
- **What else a step is given may change freely.** The words of a message are
  not where it goes, so a changed input that is no place is not a widening,
  for a step that leaves this computer as for any other. Only an action
  nobody has described is judged by everything it is given.
- **A question that goes with its step is not missed.** A yes-or-no question
  taken out together with the step it covered leaves nothing uncovered, so it
  is not reported. Taken out while the step stays, it is.
- **A step is judged as the checker judges it**: by the worst it could do as
  it is written.
- A step is numbered in the sentence as it is after the change. A step the
  change took out is described without a number.

### Speed

An edit on a workflow of the largest size Sovra allows is made in well under
a quarter of a second in a debug build. An accepted edit reads the workflow
with the checker once. One that may be refused for a finding reads it twice.

## Where runs are kept

`crates/sovra-store-surreal/src/workflows.rs` implements the `WorkflowStore`
port on the embedded database that already holds memory. It is the storage
adapter, and nothing uses it yet: the app does not hand it to anything, and
there is still no driver.

`SurrealStore` implements both `MemoryStore` and `WorkflowStore`. The
database lets one opening hold a folder at a time and turns a second away, so
both ports are served by one opened store and its clones.

| Table | Holds | Key |
| --- | --- | --- |
| `workflow_entry` | The journal: one row for each entry | Run and position |
| `workflow_run` | One row for each run: the head (how many entries, the hash of the last), the highest owner on any entry, the workflow, when it started, whether it is still going | Run |
| `workflow_wait` | Questions waiting for an answer | Run and the question's name (`WaitId::key`) |
| `workflow_timer` | Every moment a run must be looked at again | Run and place in the list |
| `workflow_trigger` | Which run an event started | Workflow and event |
| `workflow_counter` | The last owner number handed out | One row |

- **An entry is kept as the text of its JSON.** The database has its own
  numbers, tells "missing" from "null" in its own way and orders the names in
  a row itself. An entry is named by the hash of its exact content, so it is
  stored as text, which comes back byte for byte. Before an entry is written
  it is read back from that text and its hash compared. Questions and timers
  in the index are kept the same way.
- **Every write is one transaction.** The entry, the head and the index go in
  together or not at all. The index is the one `RunIndex::of` gives, replaced
  whole: the adapter never folds a journal and decides nothing about a run.
- **The refusals are checked inside that transaction**, against the run's
  row, in this order: no such run, an entry that names another run, an entry
  that is not the next one (its number is not the count, or it does not
  follow the last hash), an owner lower than one already in the journal. Two
  writers racing for one position write the same rows, so the database lets
  one commit; the other is run again and refused.
- **Starting a run claims its event and writes the first entry together.** An
  event that was already used answers with the run it started and writes
  nothing. The first entry is held to the rule every other entry is: it
  names this run, it is entry 0 and it follows nothing. A run that already
  has a journal is refused and never written over.
- **Owner numbers come from one row**, so each is higher than every one
  before it, across restarts.
- **What is waiting is found without reading a journal.** Runs in progress,
  runs started since a time, open questions and due timers are each one
  query on an index of the tables above.
- **Sizes are bounded.** An entry larger than 4 MiB as text is refused before
  anything is written, and so is an index larger than that. The core bounds
  everything an entry holds before it gets here
  ([Everything in an entry is bounded](#everything-in-an-entry-is-bounded)):
  the largest entry the engine writes is about 1.6 MiB as text, and the
  journal itself takes in none over 3 MiB. A name longer than 1024
  bytes is refused. Entry and owner numbers above the largest signed 64-bit
  number are refused, because the database's whole numbers are signed.
- **Nothing an entry holds is logged.** The adapter logs the run, the entry
  number, the owner and the size. Errors carry at most 300 bytes of the
  database's own words.

### The tables on a folder that already exists

The workflow tables are defined outside the definitions every store has
carried, with a fingerprint of their own in `meta:workflow_schema`. A folder
written before workflows existed gains them the first time it is opened, and
nothing it holds is changed. Memory's indexes are not rebuilt, and the
memory schema version stays where it was, so an earlier Sovra still opens the
folder and leaves the workflow tables alone.

### Every commit waits for the disk

`StoreConfig::address` opens the embedded store as
`surrealkv://<folder>?sync=every`. That is what the pinned database (3.3.5)
does when nothing is said, so nothing changes for a folder that already
exists. It is stated so that a later version with another default cannot
weaken it without a line of Sovra changing.

The database drops a setting it cannot read without an error and falls back
to its default. A test therefore listens to what the database reports when it
opens: it must say it syncs every commit, and the same test hears "never"
when it opens a second folder with `sync=never`.

### What is proven, and what is not

- A child process drives runs through the adapter and is killed at random
  moments (`crash_durability_tests.rs`). After each kill every acknowledged
  entry is there, every journal passes `load`, the index is the index of each
  journal as it stands, and the next child takes the unfinished run over.
- **A power cut is not tested.** A killed process leaves the operating
  system's memory of written files intact. For the same reason the kill test
  cannot tell whether a commit waited for the disk: run once with the address
  changed to `sync=never`, it passed too.
- A database put back whole to an earlier moment is not detected, as above:
  the head, the index, the used events and the owner counter go back with
  the entries. An owner number could then be handed out a second time.

## Carrying the built-in actions out

The eleven built-in actions now have a runner behind the `ActionRunner` port.
**Nothing starts it yet:** no driver is handed one, Sovra's start-up does not
build one, and no screen reaches it. A caller builds it, and the tests do.

| Where | What it holds | Why there |
| --- | --- | --- |
| `sovra-core/src/workflow_files.rs` | `WorkflowFiles`, the port the seven file actions cross; `CallWatch`; `inputs_refused` | The runtime may not depend on the crate that owns local files, and that crate may not name an async runtime. A pure port is the only way across |
| `sovra-core/src/workflow_chat.rs` | Which chat thread is a workflow's, how it is first made, and how one of its lines is marked | The action that writes a line and the screen that opens the chat must find the same thread |
| `sovra-files/src/workflow_files/` | `LocalWorkflowFiles`: the file actions on this computer's disks | File IO belongs to the adapter that already opens folders without following links |
| `sovra-runtime/src/workflow_actions/` | `BuiltinActionRunner`: every action, its deadline, and the notification, chat and note actions | The inbox, saved chats and the artifact library are owned by the runtime, and only the runtime may wait |

A caller builds the runner like this, inside the runtime:

```rust
let files: Arc<dyn WorkflowFiles> = Arc::new(LocalWorkflowFiles::new(records_folder));
let runner: Arc<dyn ActionRunner> = Arc::new(
    BuiltinActionRunner::new(notifications.poster(), chats.lines(), artifacts.clone(), files)
        .with_titles(|workflow| /* what the workflow is called */ None),
);
```

`records_folder` is a private folder of Sovra's own, the same one every time
Sovra starts. The composition root makes `LocalWorkflowFiles` and passes it
down, as it does every other adapter.

### One call, three answers, and a deadline

- **Every call is checked again.** `inputs_refused` holds what a call was
  given against what its action takes, on both sides of the files port: each
  required input is there, each is of its shape and passes its rule, and
  nothing else came with them. A refusal is "it did not happen", in words that
  name the input: `"File" cannot be used, because a file name may not be empty
  or name a folder.`
- **A call whose time is already up does nothing.** After that, the runner
  waits for each action no longer than the call's deadline.
- **A deadline never guesses.** A disk cannot be stopped in the middle of a
  write, and a thread that is writing cannot be cancelled. So the caller and
  the worker share a `CallWatch`. The worker calls `begin_changes` directly
  before the first thing it changes. A caller that gives up calls `stop`,
  which answers in one step that cannot be raced: either nothing had been
  changed, and the worker is now barred from beginning ("it did not happen"),
  or the worker had begun ("cannot tell"). The worker looks at the watch
  between the parts of long work and takes back what it still can.
- **The log holds the action, the key, the run and which of the three
  answers.** Never a title, a line, a note, a name, a location or a reason.

| Action | "It did not happen" | "Cannot tell" |
| --- | --- | --- |
| `notify.show` | The inbox took nothing in: it is stopped or has too much waiting | The inbox took the post in and did not answer in time, or stopped first |
| `chat.say` | Chats are kept nowhere, have stopped, or the chat could not be read | The chat was written and the store did not confirm it, or no answer came in time |
| `note.save` | Saved work could not be read | The note was sent to the store and not confirmed, or time ran out while saving |
| `note.remove` | Saved work could not be read; the note is not this run's; the note was changed since | The removal was sent to the store and not confirmed, or time ran out |
| `files.list`, `files.read_text` | Every refusal and every deadline: a read changes nothing | Never |
| `files.copy` | Refused before the copy got its name: no such file, a name that is taken, a link, no room, out of time while writing | An earlier call with the same key had started and the folder does not show how it ended |
| `files.remove_copy` | The file changed since, is not an ordinary file, or the disk refused to remove it | As for a copy |
| `files.move`, `files.move_back` | Refused before the file moved, or the disk refused the move | The file is in both folders; something else changed it at the same moment; an earlier call had started |
| `files.make_folder` | Something else has the name, or the disk refused | An earlier call had started and the folder is not there |

A file action that outlasts its deadline is "it did not happen" when the
worker had not begun to change anything, and "cannot tell" when it had.

### The notification, the line and the note

- **`notify.show` posts through the inbox** (`NotificationPoster`), as kind
  `NotificationKind::Workflow` and at high priority, so it is also shown by the
  computer's own notifications. Its key is made from the call's key. The same
  call again changes nothing; the same key with other words replaces its item.
  One the person dismissed does not come back, and the step still counts as
  done.
- **`chat.say` writes into the workflow's own chat.** `workflow_chat_id` gives
  the thread's id from the workflow's id: `workflow-chat-` and 32 hex digits
  of a hash, the same for ever, and unlike any ordinary, scheduled or
  messaging chat's id. `workflow_chat_thread` makes the thread the first time:
  called what the workflow is called, and listed with scheduled chats.
  `is_workflow_chat` tells it from a scheduled run's by its id. The thread
  type has two kinds and no third; a third would change how every saved chat
  is written.
- **A workflow's line says who wrote it.** `workflow_chat_line` builds it: on
  the assistant's side of the chat, with `speaker.member_id` starting
  `workflow:`. `is_workflow_line` is what a renderer asks. The line's id is
  made from the call's key, and a line whose id is already in the chat is not
  added again.
- **A line goes through the one owner of saved chats** (`ChatLines`), in order
  with every snapshot the window saves. A chat that is already there keeps its
  title, its pin and what a person wrote in it.
- **`note.save` saves under an id made from the call's key**
  (`ArtifactRuntime::save_once`), so the same save twice is one note, even
  when the first answer was lost. The note's source names the workflow's chat
  and the run that saved it.
- **`note.remove` is the library's soft delete** (`remove_own`). It removes a
  note only when the note's own record names this run and the note has not
  been changed since. A note that is already gone counts as removed.

### The file actions

- **A folder is opened one part at a time**, each part from the part before
  it and never through a link (`open_dir_nofollow`). A link anywhere in the
  location is refused: `"/home/sam/Inbox" is reached through a link, and Sovra
  only opens a folder where it really is.`
- **A file is opened by its one name from the open folder**, never through a
  link and never waiting on a pipe. The open file itself is then asked what it
  is. A folder, a link, a pipe or a device is refused in plain words.
- **Everything after that goes through the open folder.** Swapping the folder
  for a link while a call runs changes nothing outside it: the call carries on
  in the folder it opened.
- **A new file is written under a working name first**
  (`.sovra-<32 hex>.part`, made from the call's key), put on the disk, and
  only then given its own name in one step that fails when the name is taken.
  On Linux that step is a rename that refuses to replace (`renameat2`). Where
  there is none, a second name is made for the file and the working name
  removed. No step may list, read, move or make a working name.
- **A move inside one disk is that same single step.** A move told to replace
  is an ordinary rename, which replaces an ordinary file and nothing else.
- **A move between two disks is done in an order that never loses the file:**
  copied under a working name, put on the disk, given its name, and only then
  taken out of the folder it came from. If that last step fails the answer is
  "cannot tell", and the reason says the file is in both folders.
- **The fingerprint is `b3-<size in bytes>-<BLAKE3 hash of the content>`.**
  It is the same for the same content wherever the file is and whatever it is
  called, and different as soon as one byte is. Nothing about dates or places
  is in it: a file that was moved to another disk and back is still the file,
  and two invoices of the same size saved in the same second are not. An undo
  reads the whole file again and acts only when the fingerprint matches;
  otherwise it says the file has changed since.
- **`files.list` keeps only the first 500 names in order while it walks the
  folder**, so a folder of a million files costs no more memory than a small
  one. A name that is not text is left out.
- **`files.read_text` reads at most four times `MAX_TEXT_READ_BYTES` of the
  file** to find that much text, decodes it strictly, and never makes up a
  letter: a file that does not decode is "not a text file".

### Sovra's own record of what it started

A folder cannot be asked whether a key was already carried out. So each
changing file action keeps one small file for each key, in Sovra's private
record folder and never in a folder a workflow names:

| Record | Means | A call with that key | Asked afterwards |
| --- | --- | --- | --- |
| None | No call ever got as far as changing anything | Runs | "It did not happen" |
| Started | A call was about to change something | Looks at the folders first: finishes, gives back the result, or says it cannot tell | "It happened" only when the folders show the finished thing; otherwise "cannot tell" |
| Done | The call finished, with this result | Changes nothing and gives the result back | "It happened", with the result |

- **The record is on the disk before the first change.** A call that cannot
  write it changes nothing.
- **"Done" is not checked against the folder again.** A copy that was made
  and then removed by hand is still a copy that happened, and making it again
  would be a second action.
- **A record that cannot be read is never taken for no record.**
- **One key is never worked on twice at once.** A second call, and a question
  asked meanwhile, are answered "this step is still being carried out".

### What is not done, and not proven

- **Nothing starts the runner.** It is not given to a driver and Sovra's
  start-up does not build it.
- **The window is not told about a new line.** It sees it the next time chats
  are loaded. A snapshot of the same chat that the window saves afterwards,
  from before the line, would write over it.
- **A removed copy is deleted, not put in the computer's bin.** Nothing in
  the workspace reaches a bin. The copy is removed only while it is exactly
  what the step made, so the file it was copied from still holds its content
  unless someone has removed that too.
- **Old records and stray working files are not cleared away.** A record is
  about 200 bytes. A working file is left only by a crash, and is cleared by
  the next call with the same key.
- **A folder whose location has a link in it cannot be used**, even an
  ordinary one such as `/home` on a system where that is a link.
- **Between a last look and the step it guards there is a moment.** A file
  swapped for another in that moment is caught where it can be (the open
  refuses a link, and a moved file is compared with the one that was read),
  and a removal can still take away a file that took the name in the same
  instant.
- **Tested on Linux only.** On macOS and Windows the rename that refuses to
  replace is not used, so a move there gives the file a second name and then
  removes the first, with a moment when it has both. Folders on disks that
  fold capitals or accents, Windows locations, and disks with no second names
  for a file (FAT, exFAT) are untested.
- **Two real disks are not tested.** The path for a move between disks is
  driven by making one disk answer as two would.
- **A power cut is not tested**, as for the store.
