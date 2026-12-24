# Workflow internals

This page is for people working on Sovra's code. It describes the pure core of
the workflow engine in `crates/sovra-core/src/workflows/`.

**It is library code with tests, and nothing in Sovra runs a workflow.** One
part is wired into the app: [the workflow desk](#the-workflow-desk) keeps
workflows and changes them through `Command::WorkflowDesk`, which no screen
sends yet. The [Workflows page](workflows.md) has none of it behind it. A
person cannot make, run or see a workflow in Sovra yet. The design it follows
is the [agentic workflows plan](superpowers/plans/2026-12-23-agentic-workflows-plan.md).

| Built | Not built |
| --- | --- |
| This module: the model, the checker, the journal, edits, the picture's layout, the first actions as data | Anything that hands the runner of the built-in actions to the driver |
| A storage adapter for runs ([Where runs are kept](#where-runs-are-kept)), which nothing uses yet | A `Command` or `Event` for running a workflow: none reaches the driver |
| A driver in the runtime that does what `next` says ([The driver](#the-driver)), which nothing starts yet | The driver and the real database run together: the layering rules keep the runtime from depending on the database crate, even in its tests |
| The runner of the built-in actions ([Carrying the built-in actions out](#carrying-the-built-in-actions-out)), which nothing starts yet | Any screen wired to the engine, to runs or to the desk |
| The workflow desk: the commands, events and worker that save a workflow, change it and turn it on ([The workflow desk](#the-workflow-desk)), which no screen uses yet | |
| A Workflows page and a view that draws the picture, both wired to nothing | |
| Trial runs in the core ([Trying a workflow](#trying-a-workflow-trial-runs)), carried by the driver ([Carrying a trial](#carrying-a-trial)), and a state for "would do" in the picture's view | Anything that starts a trial from a screen, or shows one |
| A list of a workflow's runs, trial runs included and marked, in the store port and in the storage adapter ([The list of a workflow's runs](#the-list-of-a-workflows-runs)) | Anything that reads that list: no screen shows a workflow's runs |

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
| `run/trial.rs` | What only a trial run has: what a step would do, stand-ins, and the walk that follows an **If** both ways |
| `actions.rs` | `ActionRunner`, the port a driver asks through to have one action carried out |
| `store.rs` | The `WorkflowStore` port a driver appends to, and what a list of runs holds |
| `summary.rs` | The one writer of every sentence about a workflow, and the "What this can do" card |
| `view.rs` | A run read back for a person: where each step stands, and what a step of a trial would do |
| `trial_report.rs` | Whether a trial run worked, and what it could not show |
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
    E --> D["Driver<br/>(sovra-runtime)"]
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
work, needs you, put back, cannot tell, refused, skipped because its branch
was not taken, or, only in a trial run, would do. Each step also has its
number of tries and its times, and the run has its status in a sentence.
[Reading a trial back](#reading-a-trial-back) says what a "would do" step
holds.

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
- Anything that starts a trial run from a screen, or shows one. The core has
  trial runs ([Trying a workflow](#trying-a-workflow-trial-runs)) and the
  driver starts and carries them ([Carrying a trial](#carrying-a-trial)).
  The runner of the built-in actions holds a trial to reads as well. No
  `Command` reaches any of it, and no screen shows a trial.
- Standing permission, and what a stopped run may do next.
- The gate that allows, asks about or refuses each call, and the labels on data.
- The other kinds of step: Ask a helper, Decide, Team, Code, For each, At the
  same time, Run another workflow.
- Anything that connects the two halves that now exist.
  [The driver](#the-driver) is built and is handed a runner, and
  [the runner of the built-in actions](#carrying-the-built-in-actions-out) is
  built. Nothing builds the one and hands it to the other.
- A `Command` or `Event` for running a workflow. None reaches the driver and
  the app does not start it. [The workflow desk](#the-workflow-desk) has its
  own commands and events for saving and changing a workflow.
- Any screen wired to the engine, to runs or to the desk. A Workflows page and
  a view that draws the picture exist, and neither is wired to them.
- The driver and the real database run together. The layering rules keep the
  runtime from depending on the database crate, even in its tests, so the
  driver is tested on a store kept in memory and the adapter is tested alone.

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

Every one stays on this computer and needs no connection. Nothing is sent
and no program is run. One thing is deleted for good: the copy a step made,
when that step is put back, and only while it is still exactly that copy.
Actions that send, or that read from outside, wait for the gate.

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

`edit.rs` is how a workflow is built and changed. [The workflow
desk](#the-workflow-desk) is its one caller. There is no chat tool and no
screen yet. A person will build a workflow by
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
adapter, and nothing uses it yet: the app does not hand it to anything, and the
driver in `sovra-runtime` has only been run against a store kept in memory.

`SurrealStore` implements both `MemoryStore` and `WorkflowStore`. The
database lets one opening hold a folder at a time and turns a second away, so
both ports are served by one opened store and its clones.

| Table | Holds | Key |
| --- | --- | --- |
| `workflow_entry` | The journal: one row for each entry | Run and position |
| `workflow_run` | One row for each run: the head (how many entries, the hash of the last), the highest owner on any entry, the workflow, and the parts of the run's index that are one value each: whether it is still going, whether it is a trial, the event that started it, when it started and ended, and what a list says of it | Run |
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

### The list of a workflow's runs

The port can list the runs of one workflow and count them, for a history on
screen. The adapter described above does both, and so does the store kept in
memory in the core's own tests.

| Port method | Gives |
| --- | --- |
| `list_runs(workflow, limit, before)` | One page of the workflow's runs, the newest first, as `RunListing` values |
| `count_runs(workflow)` | How many runs `list_runs` would list over all its pages, for "and 240 older runs" |

- **A page is bounded.** At most `limit` runs come back, and never more than
  `MAX_RUNS_LISTED` (100), whatever `limit` is.
- **The order never ties.** Runs are ordered by when they started, the newest
  first, and by name among runs that started at the same instant
  (`RunListing::newest_first`). Names are compared as text, byte by byte.
- **The cursor is the last run of the page before** (`RunListing::cursor`: its
  start time and its name). The next page holds only runs that come after it
  in that order, so no run is repeated or skipped, even when a page ends
  between two runs that started together. `RunListing::page` is the whole
  rule, written once; a store that sorts and cuts in its own query must give
  the same page.
- **No journal is read.** Everything in a `RunListing` is in the run's
  `RunIndex`, which a store is handed with every entry and keeps whole.

`RunIndex::of(&state)` fills in what a list needs, beside what it already
held:

| Part of `RunIndex` | Holds |
| --- | --- |
| `trial` | The run is a trial run. A list marks it, and `runs_started_since` leaves it out |
| `trigger`, `started_at` | The event that started the run, and when. Both are missing only for a journal that never started, which is no run to list |
| `ended_at` | When the run ended, once it has |
| `summary` | `RunSummary`: where the run stands, or how it ended |

A `RunSummary` is one of:

- `in_progress`, with a `RunProgress`: `running`, `waiting_for_answer`,
  `waiting_for_time`, `needs_person` or `stopping`;
- `ended`, with a `RunEnding` and the core's own sentence for how the run
  ended (`Outcome::words`), cut to `MAX_LISTED_WORDS_BYTES` (300) and ending
  in "…" when it was cut. A `RunEnding` is one of `done`, `said_stop`,
  `stopped`, `reached_limit`, `said_no`, `nobody_answered`, `not_allowed`,
  `failed` and, for a trial only, `would_not_work`: the trial was shown to
  its end, and a real run would stop at one of its steps;
- `not_started` or `damaged`, which no driver writes for a run it carries.

A `RunListing`, a `RunCursor` and a `RunSummary` can be saved and read back as
JSON under those names. A test keeps one run of every standing and every
ending in the store kept in memory, checks each listing against what
`run_view` and `Outcome::words` say, then throws every journal away and gets
the same list.

How the adapter keeps and answers it:

- **The new parts are columns of the run's row**, written in the transaction
  that writes the entry and replaced whole each time, like the rest of the
  index. The summary is kept as the text of its JSON, so its words come back
  byte for byte. They may be words a person typed into a workflow, and they
  are never logged.
- **What is a run to list is the core's rule.** With each index the adapter
  asks `RunListing::of` whether it lists the run and stores the answer. A list
  and a count are then one query each on an index, and `count_runs` counts
  exactly what `list_runs` hands out, trial runs included.
- **A page is chosen and ordered by the database, then put to
  `RunListing::page`** once more, so what is handed back is in the core's
  order by the core's own comparison.
- **Runs that started together are ordered by a key, not by their names.**
  The port compares names as text, byte by byte. How a database orders text
  is its own business, so the row also holds the bytes of the name in hex
  (`run_key`). Sixteen plain letters in the order of the bytes sort the same
  way under any rule for text. A cursor's name is turned into the same key,
  so a cursor that names no run still cuts the list at its place. The pinned
  database (3.3.5) does order names themselves byte by byte: that was checked
  once for every Unicode character, by value and through an index. The key
  is kept so that the list does not rest on it staying so.
- **A page is read from the index in order, newest first**, and a later page
  starts reading at its cursor's instant, not at the newest run.
- **`runs_started_since` leaves trial runs out**, by the index's own `trial`.
  A trial's event is named `try:<press>` and a real run's `hand:<press>`, so
  the two claim different rows and neither is in the other's way.

| Index on `workflow_run` | Answers |
| --- | --- |
| `workflow_run_listed (workflow, listed, started_at, run_key)` | `list_runs`, `count_runs` |
| `workflow_run_started (workflow, trial, started_at)` | `runs_started_since` |

### A folder whose runs were written before the list existed

A run's row written before this had no trial mark, no end, no summary and no
key. When a folder is opened, every such row is brought up to date once:

- The adapter reads the run's journal back and stores the index the core's
  own `RunIndex::of` gives for it, exactly as a driver would have handed it
  over with the run's last entry. It still decides nothing about a run.
- **A journal that no longer reads back sound** cannot be folded into an
  index. Its run is listed as `damaged`, with the event and the start its
  remaining entries or its row still show. Whether it counts as in progress,
  its questions and its timers stay as its last sound write left them. It
  does not stop the folder opening.
- **One run is one transaction**, and a row is marked in the transaction that
  brings it up to date. A crash part of the way leaves the rest unmarked, and
  the next opening carries on with those. The folder records that it is done
  only when no row is left. Runs are looked up a hundred at a time and one
  journal is held at once.
- **A row an earlier Sovra writes afterwards is caught too.** That Sovra
  leaves its own fingerprint of the tables when it opens the folder. The next
  opening by this one sees the fingerprint, and brings up to date every row
  whose index was not written with its last entry.

Nothing of workflows is on `main` yet, so such folders exist only on the
computers of people working on Sovra.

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
  Every fourth run is a trial run, and after each kill the list of runs, read
  page by page, is the list of the journals: every run once, in the port's
  order, each saying where its journal stands.
- The list is checked against `RunListing::page` for runs whose names hold
  what a database might order in a way of its own (other alphabets, letters
  outside the first plane, a NUL), at start times from the smallest to the
  largest, with cursors that name no run. It is read again with every journal
  row deleted, and again after the store is closed and opened.
- **A power cut is not tested.** A killed process leaves the operating
  system's memory of written files intact. For the same reason the kill test
  cannot tell whether a commit waited for the disk: run once with the address
  changed to `sync=never`, it passed too.
- A database put back whole to an earlier moment is not detected, as above:
  the head, the index, the used events and the owner counter go back with
  the entries. An owner number could then be handed out a second time.

## The driver

`crates/sovra-runtime/src/workflows/` is the service that carries runs
forward. It does what `next` says, writes every outcome into the journal
through the `WorkflowStore` port, and picks unfinished runs up again when
Sovra starts.

**It is a service with a Rust API and nothing else.** No `Command` or `Event`
reaches it, the app does not start it, and no screen shows a run. It is given
a runner and has none of its own. The runner of the built-in actions exists
([Carrying the built-in actions out](#carrying-the-built-in-actions-out)),
and nothing hands it to a driver yet: every test of the driver gives it a
runner of its own.

| File | Holds |
| --- | --- |
| `mod.rs` | What a driver is given (`DriverPorts`), the types its API speaks, `DefinitionSource`, `WorkflowClock` |
| `driver.rs` | `WorkflowDriver`, the handle, and the one task behind it that decides starts, turns and who gets a stop or an answer |
| `run.rs` | The task that carries one run: ask `next`, write the entry, act, write how it ended |
| `timers.rs` | The one timer of the whole driver |
| `gate.rs` | What the driver refuses by itself until the gate exists |
| `control.rs` | Where "stop everything" is remembered |
| `copies.rs` | The copies of workflows that trial runs are run on |
| `signals.rs` | How a stop, an answer or a nudge reaches a run's task |

```mermaid
flowchart LR
    A["Caller<br/>start, answer, stop"] --> S["Supervisor<br/>one task"]
    T["Timer<br/>one task"] -- "these runs are due" --> S
    S -- "starts a task for a run<br/>that has something to do" --> R["Run task<br/>one for each active run"]
    R -- "entry first, then the action" --> J[("Journal<br/>through the store port")]
    R -- "one call" --> X["Runner<br/>through the runner port"]
    J -- "what is due" --> T
```

### What it is given

Everything arrives when it starts, in `DriverPorts`: the store, the runner,
the action catalogue, a `DefinitionSource`, a clock and a few waiting times.

- **`DefinitionSource`** hands back one exact version of a workflow, by its
  name and hash. A run keeps to the version it started with, so the driver
  asks for that one. `MemoryDefinitions` keeps versions in memory for tests;
  the real source comes with the piece that keeps workflows.
- **`WorkflowClock`** says what time it is and where the person's day starts.
  The driver reads no other clock, so a test moves time by hand.

### What a caller can do

Every method is on `WorkflowDriver`, which is cheap to clone.

| Method | Does |
| --- | --- |
| `start_run(StartRequest)` | Starts a run of one version of a workflow for one event: a press by hand with its press id, or a time it was due |
| `answer(run, wait, by, answer, content)` | Answers an open question: who, what, and the hash of the question they were shown |
| `stop_run(run, by)` | Stops one run |
| `stop_workflow(workflow, by)` | Stops every run of one workflow that is in progress |
| `stop_everything(by)` and `resume_everything()` | Stops every run and refuses every start, until told otherwise |
| `start_trial(TrialRequest)` | Tries a workflow: starts a trial run of the copy it is handed, for one press of **Try it** |
| `finish_wait_now(run, wait)` | Treats an open question of a trial as unanswered now. Refused for a real run |
| `run(run)` | One run read back as a `RunSnapshot`: its state, its steps as `RunView`, why its journal cannot be trusted when it cannot, whether it waits its turn, whether the driver set it aside, whether it is a trial, and for a trial that has ended what it worked out |
| `runs_in_progress()`, `open_questions()` | What the store's index lists |
| `report()` | The driver's own accounting: its tasks, the runs it knows, the runs waiting their turn, the not-run list, the runs it set aside |
| `subscribe()` | Notices of what changed |
| `recovered()`, `look_at_timers()`, `shutdown()` | Wait until unfinished runs are read back; look at the clock now; stop |

A notice is small: which run, which workflow, how many entries its journal
now holds, and whether it started, asked, ended or was set aside. It never
holds what an entry holds. A subscriber that falls more than 256 notices
behind is told how many it missed and reads again.

**One sentence says where a run stands.** `RunSnapshot::status_words` gives
the sentence a screen shows. It is the core's own sentence for the run, with
what only the driver knows said first:

| The run | The sentence |
| --- | --- |
| Was set aside | The reason it was set aside |
| Has a journal that cannot be trusted | What is wrong with the journal |
| Waits behind another run of its workflow | "Waiting for its turn." |
| Any other | The core's sentence: `RunView::status` |

### Starting

- **The limits decide.** The driver counts the workflow's runs in progress,
  those waiting their turn and those started today, and asks `may_start`.
  The answer is one of five: started, waiting its turn, already started by
  this event, skipped, or not run.
- **One event, one run.** The store claims the event and writes the first
  entry together, so the same event never starts two runs, whatever the
  timing and whichever copy of Sovra asked.
- **A run that waits its turn is in the journal.** It is claimed like any
  start and has only its first entry. It keeps its place after a restart,
  and the same event delivered again is told which run it is. When the run
  before it ends, the one that has waited longest goes. Its time limit counts
  from when it was claimed, so a run that waits past its limit ends without
  starting. By its journal it looks like a run that has just started: the
  core has no word for "waiting its turn". Its snapshot says so
  (`waiting_its_turn`), and `report()` lists these runs.
- **Too much is refused before anything is written.** What a run is started
  with is bounded by the core ([Everything in an entry is
  bounded](#everything-in-an-entry-is-bounded)). A start with more is refused
  in the core's words. It writes nothing and does not use the event up, so
  the same press with less still starts its run.
- **A start that did not happen is kept**, on a list of at most 200, with
  why: a daily limit, a full queue, or everything stopped. It claimed
  nothing, so the same event can still start a run later. A skip is the
  workflow's own setting and is not listed.

### Carrying a run

A run has a task only while it has something to do. The task:

1. takes what arrived for the run: a stop first, then answers;
2. asks `next`;
3. writes the entry each effect starts with, at the head of the journal,
   **before** it does anything;
4. for a step, calls the runner, and writes how the call ended;
5. ends when `next` has nothing for it. The journal and its index are then
   all that is left of the run.

- **The state is kept by applying each entry that was written.** The journal
  is read again only when the store says another writer got there first.
- **The deadline is kept.** The task waits for the runner until the step's
  deadline and no longer. Then it stops waiting, and `next` says to write
  that no answer came. A runner that never answers holds up nothing.
- **A result is checked before it is written**: small enough to keep and of
  the shape the action declares. One that fails is "cannot tell", because
  the action was called.
- **Before a person is asked whether a step happened, the runner is.** For a
  try nobody can vouch for, of a step that is not safe to repeat, the driver
  calls `already_happened` with the same call and waits a short time. A clear
  answer is written. Without one, the question the core opens stands.
- **An answer the core refuses is not written.** The caller is told why in
  the core's words, and no step runs because of it.
- **No undo is run.** `next` asks for none, so the driver has nothing to do
  for one. The way back each step declares is still written with the step.

### Carrying a trial

A trial run ([Trying a workflow](#trying-a-workflow-trial-runs)) is carried
by the same task and the same loop as a real run. What differs:

- **It is handed the copy it runs.** **Try it** runs the workflow as the
  person has it open, which need not be a kept version. `start_trial` takes
  that copy (`TrialRequest`: the copy, a press id, who, and what the run is
  started with). The workflow and the hash the trial keeps to are the copy's
  own. The driver keeps the copy in memory while the trial goes, and up to
  sixteen copies whose trials have ended, so a trial that has just ended can
  still be read back step by step.
- **It is no run of its workflow.** A trial is not put to `may_start`. It
  never waits its turn, holds no turn up, and is left out of every count:
  runs in progress, runs waiting, runs today. It does not wait for
  unfinished runs to be read back either. Stopping a workflow or everything
  stops its trials too.
- **It claims a name of its own.** The store claims `try:<press>`, so the
  same press of **Try it** is one trial, and a trial and a real run from one
  press id are two runs.
- **What a step would do is one entry.** For `Effect::WouldDo` the driver
  writes the entry and asks nothing of a gate or a runner.
- **A read is held to what Sovra knows today.** For a step the trial really
  does, the driver builds the call, then asks
  `ActionCall::refused_in_a_trial` with its own catalogue, before the rule
  that stands in for the gate. A reason means the step is written as not
  allowed and no runner is called. So a trial started when an action was
  recorded as a read is still kept from it once Sovra knows better.
- **Only such a read reaches the runner**, marked `trial: true`.
- **No undo is started**, as for any run.
- **A question can be finished now.** `finish_wait_now` writes the entry
  `RunState::cut_short` gives, and the trial goes on as the workflow says it
  does when nobody answers. The core gives that entry to a trial only, so
  for a real run the call is refused and nothing is written.
- **Its snapshot needs no second call.** `RunSnapshot` says `trial`, and for
  a trial that has ended it carries `trial_result` and `trial_notes`.
  `status_words` gives the core's sentence, which is written to stand under
  the word "Simulated": "Finished. Nothing was changed."

**While everything is stopped, nothing is tried.** A trial changes nothing,
but it still reads and still asks, and "stop everything" means Sovra does
nothing until told otherwise. A driver that starts while everything is
stopped also stops the trials it finds. So `start_trial` is refused then,
with "every workflow is stopped until you let them run again, so Sovra did
not try this one", and writes nothing. The same press works once workflows
may run again.

**After a restart, a trial goes on only if its copy can be found.** The copy
is kept in memory and nowhere else: the store port keeps runs, and a copy
nobody saved is no version. A trial found unfinished is taken over like any
run. Then:

| Its copy | The trial |
| --- | --- |
| Is a kept version, or anything else the `DefinitionSource` can find by its hash | Goes on from its journal, and still changes nothing |
| Cannot be found | Is ended as a trial, with "Sovra was closed while this was being tried, and the copy of the workflow it was trying was not kept. Try it again." It is never set aside, and a real run in the same place still is |

The core has no ending for "the workflow is gone". So the journal holds this
one as a step that could not be done, with no step named, and two places
word it differently:

| Where | The sentence |
| --- | --- |
| `RunSnapshot::status_words`, which knows this ending (`ended_without_its_copy`) | "Ended before it was finished. Sovra was closed while this was being tried, and the copy of the workflow it was trying was not kept. Try it again. Nothing was changed." |
| The core's own words for the outcome, which a list of runs keeps | "Ended because a step could not be done. Sovra was closed while this was being tried, … Nothing was changed." |

No step was at fault, so the second is not quite true. It takes an ending
of its own in the core to put that right.

### What is refused before a gate exists

There is no gate yet. Until there is, one function,
`gate::refused_before_the_gate`, refuses two things:

- a call whose facts say it leaves this computer, a look-up included;
- an action the runner does not list.

The step is written first and then `RefusedByGate`, with a sentence a person
can read. No runner is called and none is asked. The run ends as "a step was
not allowed". The gate replaces that one function.

### Waiting, and the one timer

- **A waiting run holds no task.** A run that waits for a person, a time or
  its turn costs its rows in the store and one small entry in the driver:
  its workflow, the event that started it and two times.
- **One timer serves every run.** It asks the store what falls due within the
  next minute, sleeps until the earliest of those, and names the runs that
  are due. It reads no journal. A run that starts to wait for something
  sooner rings it.
- **It looks again at least once a minute**, so a computer that slept or a
  clock that was set is noticed.
- **The port has no "what is next" query.** `due_timers` takes an instant,
  so the timer asks for everything due up to a minute ahead. A query for the
  earliest moment alone would let it sleep longer.

### Starting again after a crash

When a driver starts it takes a new owner number, lists the runs in progress
and reads each one back, sixteen at a time.

- **A run that reads back whole is taken over.** The driver writes `Resumed`
  with its number and goes on from what `next` says. What that means for a
  step that was running is in the table under
  [What happens after a crash](#what-happens-after-a-crash).
- **A run that does not read back is set aside.** A gap, a changed entry or a
  cut-short end means the run is listed with the reason in plain words, and
  left exactly as it is. Nothing is written to it, an answer or a stop for it
  is turned away, and it no longer counts as a run of its workflow, so the
  workflow can run again.
- **A run whose version of the workflow is gone is set aside too.** It can
  still be stopped. A trial in that place is ended instead
  ([Carrying a trial](#carrying-a-trial)).
- **No start is decided until every run has been read back**, and no start
  hangs. A start that arrives before then waits for it, five seconds at
  most. After that the caller is told `Busy`, which from a start always means
  "Sovra is still starting up", and nothing was started. A run the store
  cannot hand over is tried again every five seconds and counts as not read
  back until it is.

### Two copies of Sovra on one store

The copy that started later has the higher number and owns every run. The
store refuses an entry from the earlier copy. When that happens, the earlier
copy stops what it is doing with the run at once and reads it back. If a
newer owner has written to it, the run is set aside as taken over. Because a
step is written before it is called, a copy that can no longer write can no
longer start a step.

### Stopping

| Stop | Writes | Holds after a restart because |
| --- | --- | --- |
| One run | `Stopped`, then `Finished` | Both are in the journal |
| Every run of a workflow | The same, for each run in progress, waiting ones included | The same. It does not keep the workflow from starting again: turning a workflow off is not built |
| Everything | A marker, then the same for every run | The marker is a run in the store |

- **A stop needs no runner and no AI.** It is one journal entry.
- **A stop returns once it is in the journal.** From then on the run starts
  nothing. An action already running is heard out, or given up on at its
  deadline, and the run then ends as stopped.
- **"Stop everything" is remembered as a run.** The store port keeps runs and
  has no place for a setting. So stopping everything starts a marker run of a
  workflow called `sovra.stop-everything`, a name no person's workflow can
  have, and letting workflows run again ends it. While a marker run is in
  progress, every start is refused. A driver that starts and finds one stops
  each run it takes over, which finishes a stop that a crash cut short.
- **A marker that cannot be read keeps everything stopped.** Letting
  workflows run again is then refused with the reason.

### What is logged

Run and step names, entry numbers, kinds and counts. Never an input, a
result, the words of a question or an answer.

### What is proven, and what is not

The tests in `crates/sovra-runtime/tests/workflows/` drive the service
through its API and read the journal and what the runner saw.

- **Killed at every point.** A workflow that reads, tells, asks and then does
  something that cannot be put back is stopped dead after each of its ten
  entries, and just before and just after each of its three calls. A second
  driver on the same store ends the run every time. The last step is done
  once and called once. A step that is safe to repeat is called again under
  the same key. A last step lost in the middle of its call ends in "Sovra
  cannot tell whether this happened".
- The same event delivered twenty times at once, through one driver and
  through two, starts one run.
- A thousand runs waiting on a question hold no task, and each wakes when
  answered.
- A store that fails on an entry, whether or not the entry was written, and
  a runner that panics: no step is called that was not written down, and
  none is called twice.
- A step that is given more than a run's history keeps ends the run before
  its action is called. A start with too much is refused and writes nothing.
- A start while unfinished runs cannot be read back is told to try again
  after its short wait, and starts nothing. Once they are read back, the
  same start is decided with them counted.
- **A trial changes nothing.** The runner in these tests writes down, as a
  fault that fails the test, every call of a trial that is anything but a
  read that stays on this computer. With that runner: trials of workflows
  that read, ask, change, send and wait call it for the read alone; an
  **If** that rests on a stand-in is shown both ways, each step once; a
  trial killed after each of its nine entries and around its one call is
  picked up and ends the same; a trial's question is answered, left to run
  out, and finished now; a yes given to a trial is refused by a real run of
  the same workflow asked the same thing, and the other way round; trials
  are counted by no limit, and real runs start, skip and queue as if no
  trial were there.
- **The check against today's catalogue is tested by removing it.** With
  `refused_in_a_trial` taken out of the driver, the test of a trial whose
  read was later learnt to change something fails, and no other does. It
  passes with the check back.
- **The store in these tests is in memory.** The runtime may not depend on
  the database crate. That the database keeps what it is given is proven in
  that crate; the two have not been run together.

## The workflow desk

The desk is where a workflow becomes a saved thing: made, changed, kept in
versions, turned on and off, deleted. It is wired end to end through
`Command::WorkflowDesk` and `Event::WorkflowDesk`, and tested through
`Client`. No screen and no chat tool sends those commands yet, and nothing
runs a workflow that is on.

| File | Holds |
| --- | --- |
| `crates/sovra-core/src/workflow_desk.rs` | The commands and events, who may change what, when a workflow may be turned on, the record kept beside a workflow, and what a screen reads. Pure. |
| `crates/sovra-runtime/src/workflow_desk.rs` | One worker that reads and writes: the artifact, the record, and the history for **Undo**. |

```mermaid
flowchart TD
    P["A person<br/>click, drag, pick"] -- "DeskCommand" --> D
    H["Sovra's helper<br/>HelperRequest"] -- "into_command" --> D
    D["The desk<br/>one command at a time"] --> E["decide<br/>apply_edits, then who and what it widens"]
    E -- "made" --> S["Save the working copy"]
    S --> C["Changed"]
    E -- "the helper's, and it widens" --> W["Kept as a suggestion<br/>ProposalWaiting"]
    E -- "refused" --> R["Refused<br/>reasons and the fix"]
```

### Where a workflow is kept

A workflow is an artifact of the kind **Workflow** (`ArtifactKind::Workflow`).

- **Its name** is the artifact's id. The workflow's own `id` is the same
  text, and it never changes. Its title is in the workflow and can be changed
  with a `rename` edit; two workflows may share a title, and the list numbers
  the second ("Morning summary (2)").
- **Its content is the working copy**: the whole saved form, `editor`
  included, set out in lines. A workflow close to the largest size Sovra
  reads is saved without the line breaks, because the spacing would take it
  past that size.
- **Its versions are the artifact's versions**, oldest first. A version is
  added when the workflow is turned on, when the person asks to keep one, and
  before an earlier version is brought back over a working copy that no
  version holds. An ordinary edit adds none. A version whose text is already
  kept is not kept twice.
- **Deleting** is the artifact's soft delete.

On the Artifacts page a workflow is listed under **Workflows** and opens as
source. It is not run from there, and **Edit** is not offered: the runtime
refuses `ArtifactCommand::Edit` on a workflow, so typing over the saved form
cannot skip the checks. Nothing but the desk can save an artifact of this
kind: `save_artifact`, **Save** and a kept copy of someone else's are told to
use the Workflows page. **Delete** on the Artifacts page goes to the desk
first, which applies its own rule.

Beside the artifact the desk keeps one small record for each workflow
(`DeskRecord`), in the table company records use, under the kind
`workflow_desk` and the workflow's id. The artifact machinery has nowhere to
say who changed a version or what it widened, and being on is no part of a
workflow, so both live here:

| In the record | Means |
| --- | --- |
| `on` | Whether the workflow is on. Off until a person turns it on. |
| `in_use` | The version last turned on: its hash, its number among the versions, who turned it on (at this computer, or on which phone) and when. It stays after turning off. |
| `since_version` | Whether the person, the helper or both have changed the working copy since the last version. |
| `notes` | For each version the desk kept: its number, when, its hash, who changed the workflow since the version before, what it can do that the version before could not (as sentences), and why it was kept. |
| `proposals` | The helper's suggestions that wait: the edits, and when. |
| `revision` | Counts saves, so an old copy is never written over a newer one. |

Only an artifact that has a record is a workflow to the desk. A new workflow's
record is written before its artifact, so no workflow exists without its
"off".

### Saved before it is told

Every accepted change is written to the artifact, and the write acknowledged,
before the event that announces it. A test copies the store's folder the
moment each event arrives and starts a second runtime on the copy: the change
is there, and the workflow reads back through `Definition::from_json` with
the hash the event carried.

Where two things are written, the order is chosen so that closing Sovra
between them leaves nothing wrong:

- Who changed the workflow is saved before the change. The worst case is a
  version that names someone who changed nothing.
- A version is added to the artifact before the record says it is in use, so
  the version in use can always be found.
- An accepted suggestion is applied before it is taken off the list. If
  Sovra closes in between, the suggestion is found not to fit any more and is
  taken away.

One worker takes commands from one queue, so two changes to a workflow are
made one after the other and never mixed.

### Who may change what

Every change is a list of `Edit` given to `apply_edits` with the built-in
actions. There is no command that carries a whole workflow. Each edit command
says who proposes it (`Proposer`), and `decide` is the whole rule:

| Who | The change | What happens |
| --- | --- | --- |
| The person | Accepted, widens nothing | Made at once |
| The person | Accepted, widens something | Made at once. `Changed` carries what it widens, and it shows in what changed since the workflow was last turned on |
| The helper | Accepted, widens nothing | Made at once |
| The helper | Accepted, widens something | Not made. Kept as a suggestion: `ProposalWaiting` |
| Either | Refused by the checked edits | `Refused`, with the reason and the fix, in the checker's words |

- **A suggestion** is shown with what it would widen and the workflow in
  sentences before and after. Only the person accepts or declines it.
  Accepting makes the change and names the helper as who changed that
  version. At most three wait on one workflow; a fourth that widens is
  refused with a plain reason.
- **A suggestion is always worked out against the workflow as it is.** After
  each change the desk tries every waiting suggestion again. One that no
  longer fits is taken away and announced as `ProposalSettled` with
  `NoLongerFits`. So what the person accepts is what they were shown.
- **Only the edits and the time are saved** for a suggestion. What it widens
  is worked out again when it is read.
- **A refusal is an answer, not a fault.** `DeskRefusal` has the reasons, the
  fix, the steps and which edit of the batch failed.

### Undo and redo

Each workflow has an `EditHistory` in the worker's memory. **Undo** gives its
`Reverse` to `apply_reverse`; **Redo** gives the edits to `apply_edits`
again. Both are the person's: a redo that widens is made and says so. The
history is for one run of Sovra. It is never saved, and it is forgotten when
a version is brought back and when the list of actions is no longer the one
the ways back were made under. A change that cannot be saved leaves the
history as it was.

### On and off

Only a person turns a workflow on. `HelperRequest` is everything the helper
may ask (list, open, make a draft, propose edits), and turning on is not in
it. `DeskCommand::person_only` says the same of every command.

`TurnOn` names the workflow the person was looking at (`seen`, a hash).
`turn_on_blockers` is the one place the conditions live, and it refuses, with
every reason, unless:

- the workflow has not changed since the person looked at it;
- the checker's report on it has no errors;
- no suggestion of the helper's is waiting.

"One successful try first" is not built. It is one more field in
`TurnOnFacts` and one more line in that function.

Turning on keeps the working copy as a version and records it as the one in
use. Later edits change only the working copy: the view says
`changes_not_in_use`, lists `widened_since_on`, and the same command puts the
new version into use. Turning off needs only the record, so it works for a
workflow whose saved file cannot be read. A workflow that is on is not
deleted, from either page, until it is turned off.

**Nothing reads the version in use yet.** A driver finds it in the artifact's
versions at `in_use.version`, and checks its hash against `in_use.hash`.

### Bringing a version back

`RestoreVersion` makes a kept version the working copy. The working copy it
replaces is kept as a version first, unless a version already holds it, so a
restore is taken back by restoring that one. What is in use does not move.

### What a screen reads

`DeskState` is folded from the events and sits in `WorkspaceState` as
`workflow_desk`. It holds the list (`WorkflowRow`: id, title, the title as
shown, on, changes not in use, a suggestion waiting, ready, and why it cannot
be opened when it cannot), one open workflow (`WorkflowView`), the last
refusal and the last thing that could not be saved.

`WorkflowView` has the working copy, its hash, the checker's report, the
sentences, the "What this can do" card, the suggestions, what widened since
it was turned on, whether undo and redo are possible, the newest 50 versions
and how many older ones there are, and why it cannot be turned on. The
picture is not in it: a screen calls `layout` on the working copy.

### What is not done

- No screen and no chat tool. Nothing sends `DeskCommand` but tests.
- Nothing runs a workflow that is on, and nothing asks for one successful try.
- A workflow someone shared cannot be kept as your own workflow. Taking one
  in whole needs the review a widening gets, for everything in it.
- The checker's secret rule finds text shaped like a key, a token or a login
  in a web address. It does not know an ordinary password typed into a
  sentence.
- Kept versions are never thrown away, and an artifact is saved whole, so a
  workflow with very many versions is written in full on every edit.
- A record that cannot be read leaves its workflow out of the list. The
  artifact stays in Artifacts.

## Trying a workflow: trial runs

A **trial run** is the run behind **Try it**: it shows what a workflow would
do before the workflow is turned on. On screen the whole run is headed
**Simulated**, and a step that was not done reads **Would do**.

**This is in the core, and the driver carries it.** `run/trial.rs`,
`trial_report.rs` and parts of `run.rs`, `view.rs`, `actions.rs` and
`store.rs` hold it. The driver starts a trial and carries it
([Carrying a trial](#carrying-a-trial)). The runner of the built-in actions
refuses anything but a read for a trial
([In a trial run](#in-a-trial-run)). No screen starts a trial or shows one.

A trial is a run. It has a journal, it is folded and resumed like any run,
and `next` says what to do for it. Three things differ:

| A real run | A trial run |
| --- | --- |
| Carries out every step | Carries out a step only when the call **reads and stays on this computer**. Every other step is written down as what it would do |
| A step gives back its result | A step that was not done gives back a **stand-in** |
| An **If** has one answer | An **If** that looks at a stand-in is followed **both ways** |

### A run is a trial from its first entry

- **`start_trial` writes the first entry.** It takes what `start` takes,
  with a press id and the person in place of an event and a way of starting.
  It refuses a workflow exactly when `start` does.
- **The mark is one part of `Started`**: `trial`, there for a trial and left
  out for a real run. Every journal written before trials existed reads as
  the real run it is, letter for letter. Nothing written later can add the
  mark or take it away.
- **A trial is always started by hand**, under a name of its own.
  `TriggerEventId::trying(press)` is `try:<press>`. The fold refuses a trial
  under any other name, a real run under that name, and a trial said to have
  started by the clock. So the event a store claims for a trial is never the
  event of a real run, and no step of a trial carries the key a real step
  would.
- **`trial` also holds what only a trial needs** (`TrialFacts`): for every
  action a step uses, and every action one declares as its way back, the
  pieces of its sentence and what it says it gives back. A trial keeps to
  these, as a run keeps to the facts in `actions`.

### Nothing is changed or sent

The rule is held in four places, each without the others:

1. **`next` asks for nothing else.** For a trial, the only `RunStep` it gives
   is a call whose class for this call is Reads and that does not leave this
   computer. Everything else comes back as `Effect::WouldDo`, which is one
   journal entry and nothing more. `next` looks at what it is about to hand
   out one last time and returns an error rather than a step that is not
   such a read.
2. **The fold refuses the start of anything else.** In a trial a
   `StepPlanned` that is not Reads, or that leaves this computer, is refused
   with "this is a trial run: it never carries out a step that would change
   or send anything, and it puts nothing back". The class is held to what
   the run recorded about the action, as in any run, so a call cannot be
   written as a read when it is not one. An `UndoStarted` is refused too:
   putting a step back is a change.
3. **`ActionCall::for_step` makes no call for one.** It refuses the same
   steps, and `for_undo` refuses every undo of a trial.
4. **`ActionCall::refused_in_a_trial(catalogue)` asks what Sovra knows now.**
   A call of a trial carries `trial: true`. This gives a reason not to carry
   it out unless today's catalogue also says the action reads and stays
   here, so a trial is kept to reads even where its own record is wrong or
   old.

A look-up on another computer is not carried out either: it hands over what
it asks for.

A test goes through every action of the built-in catalogue and of the test
catalogue, the ones that only put another back included, and writes the
start of a step under every class, leaving this computer and not. The
journal takes it only for `files.list` and `files.read_text` written as
reads that stay here. A second test builds 500 workflows from those
catalogues, starts each as a trial, and drives it twice: once carefully and
once by a driver that crashes, loses answers, stops the run and writes
starts, undos, timers and real endings it should not. A runner that panics
on anything but a read on this computer is never given anything else, and no
journal holds the start of a change.

### What a step would do

`RunEvent::Would` is the entry. It holds the step, the answers the trial
assumed on the way to it (`assuming`), and one of:

| `Would` | For | Holds |
| --- | --- | --- |
| `do` | A **Do** step that was not done | The action, the connection, the inputs with every reference looked up, the class of this call, whether it leaves this computer, the declared undo, the sentence, what putting it back would do, which inputs rest on a stand-in, the question it relied on, why it was not done, and the stand-in for its result |
| `ask` | A question shown and not asked | The question's words, the kind of answer, who would be asked, for how long, what silence does, the action a yes would cover, and the stand-in for the answer |
| `wait` | A **Wait** | How long a real run would wait, and whether the wait's own limit comes first |
| `stop` | A **Stop** on a way the trial only assumed | The message |
| `either_way` | An **If** with no answer | The stand-ins it looks at |
| `end` | A step a real run would stop at | The reason, or the limit |

- **A step has one such entry at most**, and never beside a real try. The
  fold refuses a second one, one for a step that was started, and one in a
  real run.
- **What it says the call is cannot be milder than the run recorded**: the
  class, leaving this computer and the undo are checked as for a real step.
  Nothing is carried out for it, so this is not what keeps a trial from
  changing anything. It keeps a person from being shown a call as safer
  than it is.
- **The sentence is written when the entry is**, by the writer of every
  other sentence about an action, from the pieces the trial recorded. It is
  cut to `MAX_SAID_BYTES`; the inputs beside it are whole.
- **Putting it back is shown and never done.** It reads as the picture's
  undo lane reads: `Put it back: remove the copy "b.pdf" from "Paid".` A
  part that comes from what the step would give back is named in brackets,
  as there.
- **Why a step was not done** is one of: it would change something
  (`changes`); it only looks something up, on another computer
  (`leaves_computer`); it only reads, and what it would read depends on a
  step that was not done (`rests_on_stand_in`); it only reads, and the trial
  cannot tell whether a real run would come to it (`not_sure`).
- **An entry is held to what a journal takes in before it is asked for.** A
  step given so much that the entry would not fit ends as a step that could
  not be done.

### Stand-ins

A step that was not done has no result, and later steps may use it. It gets
a stand-in built from what its action says it gives back:

| Kind of value | Stand-in |
| --- | --- |
| Text | Words in square brackets that say what it stands for: `[the file step 2 would give back]`, or `[what step 2 would give back]` for the whole result |
| A number | 0 |
| A yes or no | no |
| A list | An empty list |
| A group of details | Each of its parts, by these rules |

- **It is of the declared kind**, so the steps after it take it as they
  would take the real thing.
- **A number, a yes-or-no and a list cannot say what they are.** So
  stand-ins are tracked by step (`RunState::is_stand_in`), and a stand-in is
  never read out as a value: dropped into text it is the words in brackets,
  and an input that is nothing but a stand-in is shown as those words
  (`StandIn::shown_as`).
- **Every entry says which of its inputs rest on one** (`stand_ins`: for
  each such input, the earlier results it stands for). The same is in what
  a question covers.
- **What text must be is not judged for a stand-in.** A stand-in file name
  is checked for being text and not for being a file name. A yes-or-no
  stand-in could turn out to be yes, so a call that could be stricter with
  another value is judged at its strictest.
- **A step given a stand-in is not done**, even when it only reads: there
  is nothing real to read.

### An If that looks at a stand-in is followed both ways

The trial does not pretend to know the answer. It writes `either_way` for
the **If**, then follows the steps under it, then the steps under
**Otherwise**, and then goes on after it.

- **Each entry says what it assumes**: `yes` for a step under the **If**,
  `no` for a step under **Otherwise**, and `either_way` for everything after
  it. An **If** inside an assumed list adds its own answer to the list.
  After an **If** that was followed both ways, only that **If** is carried
  on, and no longer which way it went.
- **Once anything is assumed, nothing more is done.** Every later step is
  written as what it would do, a read included, and a question is shown
  and not asked: a person cannot answer a question that may never be put.
- **An If that looks only at real values is decided**, wherever it stands.
- **A way that would end, ends there.** A **Stop**, a step that could not
  be done and a limit end the way they are on, with `stop` or `end`, and
  the trial goes on with whatever does not depend on that way. When both
  lists of an **If** end, nothing after it is shown.
- **It is bounded by the workflow.** Each step is visited once, so a trial
  writes at most one such entry for each step, however the **If** steps are
  nested: no more than 200 for a workflow the checker lets start.
- **Limits are counted for each way apart.** The journal holds the entries
  of both lists, and a real run takes one, so the journal's own count would
  report a limit no real run reaches. The walk counts steps, calls of each
  action, calls that leave this computer and time waited along each way,
  and takes the larger where two ways meet.

The other choice, to stop at such an **If**, was not built: it shows
nothing after the first look-up of most workflows.

### Questions

- **Where a real run certainly asks, the trial asks for real.** The entry
  is an ordinary `WaitOpened`, with what a yes covers worked out from the
  step that would follow, stand-ins included.
- **An answer counts only in the trial.** A trial's questions are hashed
  under a context of their own (`WaitOpened::in_trial`). An answer names
  the hash, so a yes given while trying a workflow is refused by a real run
  and a real yes is refused by a trial, even for two runs of one name asked
  the same thing at the same moment. The fold of each refuses the other's
  question too.
- **The step after a yes is still only shown**, with the question it relied
  on (`approved_by`), and is held to that yes exactly as a real step is.
- **A question can be cut short.** `RunState::cut_short(wait)` gives the
  entry `WaitCutShort`, which treats an open question as having run out of
  time now. What follows is what follows silence in the workflow. Only a
  trial takes it: a real run gives every question its full time. A step
  that went wrong still waits for a person.

### Waits, and the clock

- **A trial waits for nothing but a person and a read.** A **Wait** is
  written as `wait` with how long a real run would wait, and the next step
  follows at once. The fold of a trial refuses a timer.
- **The time not waited still counts.** It is added to the clock when the
  run's time limit and a later wait's own limit are looked at, so a trial
  reports the time limit a real run would reach.
- **A wait whose own limit comes first stops a real run**, and so the trial.
- **The When is shown and not waited for.** A workflow on a schedule is
  tried by hand, and the trial says so.

### Limits, and what is never counted

- **A limit a real run would reach, a trial reaches.** Where a real run
  certainly comes to the step, the trial stops there with `LimitReached`, as
  a run does. Where the trial only assumed the way, it writes `end` and
  goes on.
- **A trial is never counted as a run.** `StartLoad::counting` adds a run to
  what `may_start` looks at, and a trial adds nothing: not to the runs in
  progress, not to those waiting their turn, not to today's. A trial itself
  is not put to `may_start`. `RunIndex::trial` tells a store to leave it
  out of `runs_started_since`.

### How a trial ends, and the words for it

A trial ends as `Outcome::Trial`, which holds how the walk ended and at how
many steps a real run would stop. The fold takes no other ending for a
trial, and never this one for a real run. `RunState::ending` gives a run
the ending it may have, for a driver that ends a run by itself.

Every sentence for it stands under the word "Simulated" and says that
nothing was changed:

| The walk | The sentence |
| --- | --- |
| Came to the end | "Finished. Nothing was changed." |
| A **Stop** step | "Finished. Nothing was changed. It would say: …" |
| A limit | "Stopped. Nothing was changed. It reached its limit on steps. A real run would stop here too." |
| A person stopped it | "Stopped. Nothing was changed. It was stopped by me." |
| A no | "Ended because you said no. Nothing was changed." |
| Nobody answered | "Ended because nobody answered in time, and no answer counts as a no. Nothing was changed." |
| A step could not be done | "Ended because a step could not be done. … Nothing was changed." |

"A real run would stop at 1 step." follows when a way the trial only
assumed ends in a fault or a limit.

### Reading a trial back

`run_view` says `trial` for the whole run, and gives a step that was shown
the state `would_do` with a `WouldView`:

| Part | Holds |
| --- | --- |
| `kind` | `do`, `ask`, `wait`, `stop`, `either_way` or `would_stop_here` |
| `sentence` | `Would move "a.pdf" from "Inbox" into "Paid".` |
| `because` | Why it was not done, or what the trial could not know |
| `assuming` | One sentence for each assumed answer: "If the answer to step 2 is yes." |
| `given` | Each input: its name, what it would be given, and for a stand-in where the real one will come from ("The real one will come from step 2.") |
| `put_back` | What putting it back would do |
| `covers` | For a question: the action a yes would let through |
| `marks` | The picture's own marks, judged for this call: cannot be undone, leaves this computer, asks you first |
| `shortened` | Something was cut |

It is bounded: each sentence to `MAX_WOULD_TEXT_BYTES` (2,000), each input's
value to `MAX_WOULD_VALUE_BYTES` (500), and `MAX_WOULD_INPUTS` (16) inputs.
The exact content, uncut, is `RunState::would_of(step)`.

### What a trial worked out, and what it could not show

- **`trial_result(state, definition)`** answers what turning a workflow on
  needs: which version was tried, and whether the trial was shown to its
  end with nothing failed, nothing refused, and nothing a real run could
  not do. When it did not, `problems` says why, one sentence each. It gives
  nothing for a run that is no trial, a trial that has not ended, or
  another version of the workflow.
- **`trial_notes(state, definition)`** says what the trial did and did not
  check, at most one sentence of each kind, in a fixed order:

| `TrialNoteKind` | Says |
| --- | --- |
| `really_done` | Which steps were really done: they only read |
| `not_done` | Which steps would change something and were only shown |
| `not_sent` | Which steps reach another computer and were only shown |
| `not_read` | Which steps only read and were still not done |
| `stand_ins` | Which steps were shown with a stand-in among what they are given |
| `assumed_both_ways` | Which **If** steps were followed both ways |
| `not_asked` | Which questions were shown and not asked |
| `answered_for_the_try` | Which answers counted only for the trial |
| `not_waited_for` | Which questions were cut short |
| `did_not_wait` | Where a real run would wait, and for how long in all |
| `started_by_hand` | When a real run starts, for a workflow on a schedule |
| `outcome_not_checked` | That nothing was changed or sent, and which places were not checked |

**A trial does not check an outcome.** The plan says a run is checked for
its outcome and not only for finishing. A trial carries out nothing that
changes or sends, so it cannot confirm that a file arrived or that a folder
is there, and it says so in these notes. It finds the faults that show
before anything is done: a result that is missing, a value of the wrong
kind, a step with no yes, a limit.

### What a driver must do for a trial

The driver in the runtime does each of these:
[Carrying a trial](#carrying-a-trial) says how.

- **Start one with `start_trial`**, and claim its event like any start. Do
  not put it to `may_start`, and leave trials out of `StartLoad`
  (`StartLoad::counting` does).
- **Handle `Effect::WouldDo` by writing its entry and nothing else.** No
  gate, no runner.
- **For `Effect::RunStep` in a trial**, build the call with
  `ActionCall::for_step`, ask `refused_in_a_trial` with today's catalogue,
  and when it gives a reason write that the step was not allowed
  (`RunEvent::refused_by_gate`) and call no runner. A runner handed a call
  with `trial: true` must refuse anything but a read.
- **Never start an undo for a trial.**
- **End a run with `RunState::ending`** wherever the driver writes
  `Finished` by itself.
- **Offer `RunState::cut_short`** for an open question of a trial.
- **Every match on `RunEvent`, `Effect`, `Outcome`, `StepState` and
  `WorkflowError` gains its new cases.**

### The stored form of a trial

Left out of every real run's journal, and pinned by a test:

| Where | Saved as |
| --- | --- |
| The mark, in `started` | `"trial":{"actions":{"mail.move":{"sentence":[{"words":"move the email called"},{"input":"subject"},…],"gives_back":{"moved":"yes_no"}}}}` |
| The name of a press of **Try it** | `"trigger":"try:press-1"` |
| What a step would do | `{"would":{"step":"file","assuming":[{"step":"large","answer":"either_way"}],"would":{"do":{…}}}}` |
| An **If** both ways | `{"would":{"step":"large","would":{"either_way":{"because":[{"step":"read","field":["total"]}]}}}}` |
| A wait | `"would":{"wait":{"ms":600000,"cut_short":false}}` |
| A way that ends | `"would":{"end":{"why":{"limit":{"limit":"steps"}}}}` |
| A question cut short | `{"wait_cut_short":{"wait":{"step":"ask","about":{"question":{"round":1}}}}}` |
| How it ended | `{"finished":{"outcome":{"trial":{"end":"done"}}}}`, with `"would_stop_at":2` when it is not 0 |
| Inputs of a covered step that rest on a stand-in | `"stand_ins":{"subject":{"from":[{"step":"read","field":["subject"]}],"shown_as":"[the subject step 1 would give back]"}}` |

### What is proven, and what is not

- The two tests under [Nothing is changed or sent](#nothing-is-changed-or-sent).
- A trial is picked up from its journal after a crash at every entry of
  eighty random trials, goes on to its end, keeps what it had shown, and
  still changes nothing.
- A real run's journal is letter for letter what it was: an entry saved
  before trials existed is read, compared with what is written today, and
  hashed the same.
- The fourth of the four places above is a function a driver must call. The
  driver in the runtime calls it, and a test there fails when it does not
  ([Carrying a trial](#carrying-a-trial)).
- The runner of the built-in actions refuses, for a trial, every action but
  the two that read, and so do the file actions themselves
  ([In a trial run](#in-a-trial-run)).
- **Not proven: anything about a real folder or a real service.** A trial
  does not look at one unless a step reads it.

## Carrying the built-in actions out

The eleven built-in actions now have a runner behind the `ActionRunner` port.
**Nothing starts it yet:** no driver is handed one, Sovra's start-up does not
build one, and no screen reaches it. A caller builds it, and the tests do.

### To remove when the runner is connected

Three marks say "nothing calls this yet". Each is an
`#[cfg_attr(not(test), expect(dead_code, ...))]`, and each turns into a
warning the moment something does call it, so they go in the same change that
builds the runner at start-up:

- on the `impl BuiltinActionRunner` block that holds `new` and `with_titles`
  (`crates/sovra-runtime/src/workflow_actions/mod.rs`);
- on `NotificationsRuntime::poster`
  (`crates/sovra-runtime/src/notifications.rs`);
- on `ChatHistoryRuntime::lines` (`crates/sovra-runtime/src/chat_history.rs`).

### Where each piece is

| Where | What it holds | Why there |
| --- | --- | --- |
| `sovra-core/src/workflow_files.rs` | `WorkflowFiles`, the port the seven file actions cross, with `real_folder` for a folder a person picks; `CallWatch`; `inputs_refused`; `record_may_go` | The runtime may not depend on the crate that owns local files, and that crate may not name an async runtime. A pure port is the only way across |
| `sovra-core/src/workflow_chat.rs` | Which chat thread is a workflow's, how it is first made, how one of its lines is marked, which events show a line to an open window, and what is kept when a window saves its copy | The action that writes a line and the screen that opens the chat must find the same thread |
| `sovra-files/src/workflow_files/` | `LocalWorkflowFiles`: the file actions on this computer's disks | File IO belongs to the adapter that already opens folders without following links |
| `sovra-runtime/src/workflow_actions/` | `BuiltinActionRunner`: every action, its deadline, and the notification, chat and note actions | The inbox, saved chats and the artifact library are owned by the runtime, and only the runtime may wait |

A caller builds the runner like this, inside the runtime:

```rust
let files: Arc<dyn WorkflowFiles> =
    Arc::new(LocalWorkflowFiles::new(records_folder, sovra_folders, now));
let runner: Arc<dyn ActionRunner> = Arc::new(
    BuiltinActionRunner::new(notifications.poster(), chats.lines(), artifacts.clone(), files)
        .with_titles(|workflow| /* what the workflow is called */ None),
);
```

- `records_folder` is a private folder of Sovra's own, the same one every
  time Sovra starts.
- `sovra_folders` are the folders Sovra keeps its own files in. The caller
  says where they are; nothing in the runner looks them up.
- `now` is the moment Sovra starts. Old records are cleared against it, once,
  inside `new`, which therefore reads the record folder and belongs where
  Sovra starts.

The composition root makes `LocalWorkflowFiles` and passes it down, as it
does every other adapter.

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

### In a trial run

A call says whether it belongs to a trial run (`ActionCall::trial`; see
[Trying a workflow](#trying-a-workflow-trial-runs)). A trial changes
nothing, and the runner holds that line by itself, after the journal and
the driver have each held it:

- **Only the two reads are carried out for a trial**: `files.list` and
  `files.read_text`. Every other action is "it did not happen", with "This
  was only being tried, so Sovra did not change anything." It is refused
  before the call is looked at any further, so nothing reaches the inbox, a
  chat, the notes or the files port.
- **The runner goes by what it knows of each action**, written out one by
  one (`only_reads_here`), and not by what the call says of itself. A call
  that claims to be a read and names an action that changes something is
  refused. A test holds that list to the catalogue: it is exactly the
  actions declared as reads that stay on this computer.
- **The file actions refuse it a second time.** `LocalWorkflowFiles` is
  handed the whole call, and for a trial it carries out a list or a read and
  refuses every change, where the change would be made.
- **Asked afterwards, a trial is answered without a look.**
  `already_happened` says "cannot tell" at once, in the runner and again in
  the file actions. No note is looked for, no record is read and no folder
  is opened.

Proven for all eleven actions on the real inbox, chats and notes: with
`trial` set, the inbox, every chat, every note and every removed note are
the same before and after, only the two reads reach the files port, and
only they give a result. The same calls from a real run are then carried
out as before. In `sovra-files`, on a real disk, the seven file actions
with `trial` set leave every file, every folder and every one of Sovra's
own records as they were.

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
- **An open window is shown the line at once, through events that already
  exist.** `workflow_line_events` gives them, and the chat worker sends them
  after the line is saved, never before. First `ChatHistoryLoaded` with the
  chat as it was before the line, which makes the chat known to a window that
  has never heard of it and is ignored by one that holds it. Then one short
  AG-UI run in the chat's own session, as a helper's line in a team chat
  arrives: `RUN_STARTED`, `SUBAGENT_STARTED` with the workflow as the speaker,
  `TEXT_MESSAGE_START`, `_CONTENT` and `_END` under the line's own id, and
  `RUN_FINISHED`. The window folds these into the chat whether or not it is
  the one on screen, so its next save of the chat holds the line.
- **The same key again sends only the chat itself.** Sending a line's events
  twice would write its words twice into the same line.
- **A window's save never drops a workflow's line.** When the window saves a
  thread that is a workflow's chat, the chat worker reads what is stored and
  `keep_workflow_lines` lays the window's copy over it: every line a workflow
  wrote that the copy lacks is kept at its place, a line that is in both stays
  as it was stored, and everything else (the person's lines, a helper's, the
  title, the pin) is the window's. If what is stored cannot be read, the save
  waits and is tried again, as any failed save is.
- **A chat the person deleted stays deleted.** A window that holds a deleted
  chat ignores a line for it. The next thing the workflow says starts a fresh
  chat in the store, holding only that, and the window shows it when chats
  are next loaded.
- **`note.save` saves under an id made from the call's key**
  (`ArtifactRuntime::save_once`), so the same save twice is one note, even
  when the first answer was lost. The note's source names the workflow's chat
  and the run that saved it.
- **`note.remove` is the library's soft delete** (`remove_own`). It removes a
  note only when the note's own record names this run and the note has not
  been changed since. A note that is already gone counts as removed.
- **A note is never a workflow.** A saved workflow is an artifact of its own
  kind that only the workflow desk may save or change. `save_once` refuses to
  save one and `remove_own` refuses to remove one, whatever they are asked.

### The file actions

- **A folder is opened one part at a time**, each part from the part before
  it and never through a link (`open_dir_nofollow`). A link anywhere in the
  location is refused, and the reason says what to do: `"/home/sam/Inbox" is
  reached through a shortcut. Its real place is "/var/home/sam/Inbox": pick
  that folder for this step.`
- **A screen asks for the real place when a person picks a folder.**
  `WorkflowFiles::real_folder(location)` gives back where the folder really
  is, with every link resolved, or a plain reason it cannot be used: it is
  not there, it is not a folder, it cannot be looked into, or it is one of
  Sovra's own. The screen stores what it gets back, so a home folder that is
  itself a link works and the card shows where the files really are.
- **Sovra's own folders are off limits.** A folder is refused when it is one
  of the folders the runner was built with, lies inside one, or holds one:
  `Sovra keeps its own files there, so a workflow cannot use that folder.` The
  record folder is one of them without being listed. Which folder is which is
  judged by what the disk says each folder is, not by the text of its
  location, so a link into one of them gets the same answer. A folder of
  Sovra's that has not been made yet closes the folders above it already.
  This closes the home folder itself when Sovra's data is somewhere under it:
  a folder beside Sovra's, such as Documents, is open.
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
- **Old records are cleared when the runner is built.** `record_may_go` is
  the rule: only a record marked done, and only once its file is more than
  ninety days old (`FINISHED_RECORD_KEPT_MS`), three times the longest a run
  may last. A record marked started is never cleared, and neither is one that
  cannot be read: each may be the only sign that something was changed.

### What is not done, and not proven

- **Nothing starts the runner.** It is not given to a driver and Sovra's
  start-up does not build it.
- **A line that arrives while a helper is answering in that same chat ends
  the "still answering" mark early.** The line comes as a short run of its
  own, and a chat has one run at a time in the window. The helper's words
  still arrive. The window's own state would have to tell the two apart.
- **A line the store took and did not confirm is not shown at once.** The
  step is "cannot tell"; when it is tried again the line is found saved, and
  a window that holds the chat sees it when chats are next loaded.
- **A removed copy is deleted, not put in the computer's bin.** Nothing in
  the workspace reaches a bin. The copy is removed only while it is exactly
  what the step made, so the file it was copied from still holds its content
  unless someone has removed that too.
- **Stray working files are not cleared away.** A working file is left only
  by a crash, and is cleared by the next call with the same key.
- **No screen calls `real_folder` yet**, so until one does a folder whose
  location has a link in it is only refused, with its real place named.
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
