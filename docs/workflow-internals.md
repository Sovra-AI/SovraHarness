# Workflow internals

This page is for people working on Sovra's code. It describes the pure core of
the workflow engine in `crates/sovra-core/src/workflows/`.

**It is library code with tests and nothing else.** The [Workflows page](workflows.md)
has none of it behind it: there is
no `Command` or `Event`, no driver in the runtime and no storage adapter. A
person cannot make, run or see a workflow in Sovra yet. The design it follows
is the [agentic workflows plan](superpowers/plans/2026-12-23-agentic-workflows-plan.md).

## The parts

| File | Holds |
| --- | --- |
| `definition.rs` | A workflow as data: one **When**, a tree of steps, limits, the canonical form and its hash |
| `effects.rs` | What an action declares: its inputs, its result, its class, its undo |
| `check.rs` | The checker: whether a workflow may be turned on, and why not, in plain words |
| `run.rs` | A run as a journal, the fold that reads it, and `next`, which says what to do |
| `summary.rs` | The workflow as sentences, and the "What this can do" card |
| `store.rs` | The `WorkflowStore` port a driver appends to |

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
  the action, its inputs, the class of this call, the undo the action declares
  and the repeat-safe key. A crash straight after the action cannot leave an
  effect with no record.
- **A finished step is never run again.** `next` does not ask for it and the
  fold refuses an entry that tries.
- **Each entry carries its own number.** A journal with a missing entry is
  marked as damaged: the fold takes in nothing after the gap and `next` refuses
  to go on. `load` also compares the journal with the store's own count of it,
  which is what shows a journal that was cut short at the end.
- **An owner counter stops a stale driver.** A driver that starts takes a higher
  number, and an entry carrying a lower one is refused. A driver that takes a
  run over writes `Resumed` first, so a step the old driver left open is known
  to be interrupted.
- **A question is one journal entry.** It holds what is asked, a hash of exactly
  that, who may answer, when it runs out of time and what happens then. An
  answer names the hash, is used once, and is refused after the time limit.
  Silence never counts as yes.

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
hands over what it asks for.

The repeat-safe key is made from the event that started the run, the workflow
and the step. The same event delivered twice carries the same keys. The store
port also lets one event start at most one run.

## Stopping

A run that reaches a limit stops exactly as when a person presses **Stop**.
Both write one entry (`LimitReached` or `Stopped`), after which nothing more is
started and nothing is put back by itself. The run then ends as stopped and
says which limit it reached or who stopped it.

## What the checker refuses

The checker returns sentences a person can act on, each naming the step by its
number. Among other things it refuses:

- a step that cannot be put back with no **Ask me first** directly before it,
  or with one that carries on when nobody answers;
- a step that can fail for good placed after a step that cannot be put back;
- a result used before its step has certainly run;
- a value of the wrong kind, a file name that names a folder, and text that
  looks like a password or a key.

## The stored form

A workflow is JSON with a format number. Loading refuses anything it does not
know. Its identity is the BLAKE3 hash of its canonical form: names sorted, no
spacing, defaults left out. Layout and the editor's own labels and notes are
saved in the same file under `editor` and are outside the canonical form, so
moving a box never changes the hash.

Today's kinds of step are Do, Ask me first, If, Wait and Stop. Each kind is
saved under its own name, so a kind added later does not change how a workflow
saved today reads or hashes. A field added later must be optional and left out
when it holds its default, for the same reason.

## Not built yet

- Running an undo. The journal already takes in `UndoStarted`, `UndoFinished`
  and `UndoFailed`, and nothing asks for them.
- The gate that allows, asks about or refuses each call, and the labels on data.
- The other kinds of step: Ask a helper, Decide, Team, Code, For each, At the
  same time, Run another workflow.
- The driver, the storage adapter, the editor and the page.

## The workflow as a picture

`flow.rs` works out where everything in a picture of a workflow goes. It draws
nothing, and no screen uses it yet. `layout(definition, catalogue, zone)`
returns a `FlowScene`, and the same workflow always gives the same scene.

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
  list. Each carries its number, the sentence `summary` writes for it, and its
  marks: "Cannot be undone", "Leaves this computer", "Asks you first". A mark
  is judged as the checker judges the step: by the worst it could do as it is
  written.
- **Columns and joins.** The two lists of an **If** are columns side by side
  under its box, each with a heading, and they meet again at a join. An empty
  list keeps its column. Columns never overlap, however deep or uneven.
- **Lines.** Each runs straight down or straight across and never through a
  box. The line into a column is marked with the column it enters.
- **Undo lane.** A step whose action declares a way back has an item on the
  right ("Put it back: …"), joined to it by a line. A step written as a call
  that cannot be put back has none.
- **Drop targets.** One for every gap a step can go into, each carrying its
  `Slot`. `slot_at(scene, x, y)` gives the nearest one within 6 units, so a
  drag ends as a `Slot`.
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
