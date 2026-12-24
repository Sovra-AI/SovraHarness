# Workflow internals

This page is for people working on Sovra's code. It describes the pure core of
the workflow engine in `crates/sovra-core/src/workflows/`.

**It is library code with tests and nothing else.** There is no Workflows page,
no `Command` or `Event`, no driver in the runtime and no storage adapter. A
person cannot make, run or see a workflow in Sovra yet. The design it follows
is the [agentic workflows plan](superpowers/plans/2026-12-23-agentic-workflows-plan.md).

## The parts

| File | Holds |
| --- | --- |
| `definition.rs` | A workflow as data: one **When**, a tree of steps, limits, the canonical form and its hash |
| `start_time.rs` | When a workflow starts by the clock, in a stored form of its own |
| `effects.rs` | What an action declares: its inputs, its result, its class, its undo |
| `check.rs` | The checker: whether a workflow may be turned on, and why not, in plain words |
| `run.rs` | A run as a journal, the fold that reads it, and `next`, which says what to do |
| `summary.rs` | The workflow as sentences, and the "What this can do" card |
| `view.rs` | A run read back for a person: where each step stands |
| `store.rs` | The `WorkflowStore` port a driver appends to |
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
- a blank nobody has filled in, with the question to put to the person;
- a result used before its step has certainly run, or from the other branch of
  an **If**;
- a value of the wrong kind, and text that does not fit its meaning: a file
  name with any path part, a drive, a name the computer keeps for itself or a
  dot or space at its end; an address that is not one address; characters that
  do not show. A rule on a list is applied to every item;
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

The checker's work grows in step with the file. The largest file Sovra reads is
checked in a fraction of a second in a debug build.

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

- Running an undo. The journal already takes in `UndoStarted`, `UndoFinished`
  and `UndoFailed`, and nothing asks for them.
- A trial run that shows what each step would do without doing it.
- Standing permission, and what a stopped run may do next.
- The gate that allows, asks about or refuses each call, and the labels on data.
- The other kinds of step: Ask a helper, Decide, Team, Code, For each, At the
  same time, Run another workflow.
- The driver, the storage adapter, the editor and the page.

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
  heading: under "3 Do", `move the email called … to the label "Paid".` The
  step list keeps the kind word (`Do: move the email …`). Both are written by
  `summary`, the short one by taking the start off the long one, so they
  cannot disagree.
- **Columns and joins.** The two lists of an **If** are columns side by side
  under its box, and they meet again at a join. Each column has a heading at
  its top, in room of its own: no box and no drop target shares it, so the gap
  above the first step of a column is as tall as every other gap. An empty
  list keeps its column. Columns never overlap, however deep or uneven.
- **Lines.** Each runs straight down or straight across and never through a
  box. The line into a column is marked with the column it enters.
- **Undo lane.** A step whose action declares a way back has an item on the
  right ("Put it back: …"), joined to it by a line. A step written as a call
  that cannot be put back has none.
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

Two more files, both pure. Neither does anything: nothing in Sovra carries an
action out yet, and no screen lists them.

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
- **An undo is a call too.** `ActionCall::for_undo` reads an `UndoStarted`. That
  entry holds less, so the connection comes from the try that is being put
  back and the class from the catalogue's entry for the undo action. An undo
  action the catalogue does not know is final and leaves this computer, like
  any unknown action. The driver gives the deadline.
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
- **The runner and the catalogue must agree.** `runner_gaps` lists every action
  a workflow may name that has no runner, and every action a runner offers that
  the catalogue does not describe. Sovra is to check this when it starts.
- **Reasons are sentences a person reads** beside the step. No error codes and
  no names from the code.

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
| `files.make_folder` | `name`, `folder` | `made` | Repeat-safe | None |

- **Three actions exist only to put another back**: `note.remove`,
  `files.remove_copy` and `files.move_back`. `BuiltinAction::pick` gives them no
  title, and `pickable_actions()` lists the other eight in the order a picker
  shows them, each with a title and one line of description.
- **Each undo is filled from its step.** `files.remove_copy` gets its file and
  folder from what `files.copy` was given, and `fingerprint` from what the copy
  gave back. The fingerprint is text by which the runner knows the exact file
  again, and it changes when the file's contents do. An undo removes or moves
  the file only while the fingerprint still matches, so a file someone has
  changed since is left alone. A removed copy goes to the computer's bin where
  there is one. A removed note is a soft delete.
- **A move that replaces is final.** The file it lands on is gone, so that call
  has no way back and the checker asks for a yes-or-no question directly before
  it. An ordinary move never lands on a file that is already there.
- **A list and a text are bounded.** `files.list` gives back at most
  `MAX_FILES_LISTED` files and `files.read_text` at most `MAX_TEXT_READ_BYTES`
  of text. Both say `shortened` when there was more.

### How a runner must find a file

No action takes a path. Every input that names a file or a folder carries the
`FileName` rule, so the checker and the journal already refuse a path part, a
drive, a name the computer keeps for itself and characters that do not show.
A runner holds three more rules, so that no name can talk it out of a folder:

1. **A folder is one the person chose, found by its name.** The folder input
   holds the name of a folder the person added to Sovra. The runner looks the
   name up in the person's own list and takes the place on disk from that
   list, never from the input. No folder of that name, or more than one, is
   "it did not happen".
2. **A file is one name directly inside that folder.** The runner checks the
   name again, opens it from the folder itself, and follows no link. A name
   that is a link, or that turns out to sit anywhere but directly inside the
   chosen folder, is refused. The runner checks what it opened, not what it
   looked at a moment before.
3. **Nothing is written over.** A copy, a move and a new folder are made so
   that they fail when the name is taken, in one step and not by looking
   first. Only a move told to replace may replace.

### Not done here

- No runner: the runtime does not carry these actions out yet.
- A sentence cannot yet say what an input that may be left out holds. A move
  that replaces reads the same as one that does not, and `files.list` does not
  read out its `ending`. The step is still marked as one that cannot be put
  back and still needs a yes.
- The checker does not know which actions exist only as undos, so a workflow
  written by hand may name one as a step. A runner of one of the three must
  refuse anything that is not what its own step made: a note this run did not
  save, or a file whose fingerprint does not match.
- A folder made by `files.make_folder` is not a folder the person chose, so no
  later step can name it.
