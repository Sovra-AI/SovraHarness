# Workflow internals

This page is for people working on Sovra's code. It describes the pure core of
the workflow engine in `crates/sovra-core/src/workflows/`.

**Most of it is library code with tests.** One part is wired into the app:
[the workflow desk](#the-workflow-desk) keeps workflows and changes them
through `Command::WorkflowDesk`. The [Workflows page](workflows.md) has none
of it behind it yet: no screen sends those commands and there is no driver in
the runtime. A person cannot make, run or see a workflow in Sovra yet. The design it follows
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
- **The earlier step in an `AfterFinal` refusal is read from the checker's
  sentence.** A `Finding` carries only the later step. When the sentence does
  not read as expected, the refusal says "a step that cannot be undone".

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
- **Saved form:** `{"applies_to":"<the hash as 64 hex digits>","edits":[…]}`.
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
| `SendsSomewhereNew` | A step that leaves this computer goes somewhere new, or is given something no step was given before |
| `LooserClass` | A step can now do more: change where it only read, or do something that cannot be undone |
| `UndoChanged` | A step's way back is gone or is another one |
| `RunsInOtherCases` | A step that changes or sends something moved out of a branch it was in |
| `QuestionRemoved` | A question is gone |
| `QuestionMoved` | A yes-or-no question no longer stands directly before the step it covered |
| `NotYesOrNo` | A yes-or-no question now asks for a choice or a form |
| `MorePeopleMayAnswer` | Someone new may answer, a second round included |
| `LongerToAnswer` | A question waits longer, a second round included |
| `CarriesOnUnanswered` | A question now lets the run carry on when nobody answers |
| `StopRemoved` | A **Stop** is gone |
| `IfChanged` | What an **If** looks at, or what it compares that with, changed |
| `LimitRaised` | Any limit or budget went up, or runs now queue where they were skipped |
| `WhenChanged` | The **When** changed |

- **An action does not say which input is where it sends to.** `ActionSpec`
  has `sends_to`, a description of the place, and nothing on its inputs. So
  every changed input of a step that leaves this computer counts as widening,
  the text of a message as much as who it goes to.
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
  anything is written, and so is an index larger than that. The largest
  result the core accepts is about 1.6 MiB as text. A name longer than 1024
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
