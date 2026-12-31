# Workflow internals

This page is for people working on Sovra's code. It describes the pure core of
the workflow engine in `crates/sovra-core/src/workflows/`.

**A person can build a workflow, run it and answer it from the app, and one with
a set time that is switched on starts by itself.** Five parts are wired in.
[The workflow desk](#the-workflow-desk) keeps workflows and changes them
through `Command::WorkflowDesk`. The [Workflows page](workflows.md) and the
Workflow pane beside the chat send those commands, so a person can see a
workflow as a picture and change every step by hand.
[The service that runs them](#running-a-workflow-from-the-app) starts the
driver and speaks `Command::Workflow`, which the pane, the chats and the page
send ([What the screens do with it](#what-the-screens-do-with-it)). The first
time a person runs one, it asks once about what is new
([What a person agrees to](#what-a-person-agrees-to)).
[The runner of the built-in actions](#carrying-the-built-in-actions-out)
carries each step out. And Sovra's helper builds and changes workflows with a
person in chat, through tools that ask the desk
([Building a workflow in chat](#building-a-workflow-in-chat)). The design
it follows is the
[agentic workflows plan](superpowers/plans/2026-12-23-agentic-workflows-plan.md).

| What is built |
| --- |
| This module: the model, the checker, the journal, edits, the board of cards a screen draws, the first actions as data |
| A storage adapter for runs ([Where runs are kept](#where-runs-are-kept)). The app hands its one opened database to the runtime as the store for runs |
| A driver in the runtime that does what `next` says ([The driver](#the-driver)), started by the app |
| The runner of the built-in actions ([Carrying the built-in actions out](#carrying-the-built-in-actions-out)), built at start-up and handed to the driver |
| The workflow desk: the commands, events and worker that save a workflow, change it, put it to use and turn it on ([The workflow desk](#the-workflow-desk)), which the helper's chat tools and the screens ask |
| The helper's chat tools: Sovra's helper builds a workflow with a person in chat, through the desk ([Building a workflow in chat](#building-a-workflow-in-chat)) |
| The service that runs workflows: commands and events to run one by hand, watch a run, answer a question and stop ([Running a workflow from the app](#running-a-workflow-from-the-app)), tested with the real database and the real runner in `sovra-app` |
| The Workflows page and the Workflow pane, which list, open and change workflows through the desk, run one, switch one on, and keep or undo a change the helper suggests ([Workflows](workflows.md)) |
| Trial runs in the core ([Trying a workflow](#trying-a-workflow-trial-runs)), carried by the driver ([Carrying a trial](#carrying-a-trial)), refused by the runner for everything but reading ([In a trial run](#in-a-trial-run)), and a state for "would do" in the picture's view. `Command::Workflow` starts one, watches it and moves it past a question ([Trying a workflow from the app](#trying-a-workflow-from-the-app)). Nothing waits for a trial run |
| A list of a workflow's runs, trial runs included and marked, in the store port and in the storage adapter ([The list of a workflow's runs](#the-list-of-a-workflows-runs)), read a page at a time through `Command::Workflow` ([The list of a workflow's runs, a page at a time](#the-list-of-a-workflows-runs-a-page-at-a-time)) |
| The screens for runs: trying, running, stopping, answering and looking back ([What the screens do with it](#what-the-screens-do-with-it)) |
| Starting a workflow at its set time, and saying when it starts next and when it did not start ([Starting at a set time](#starting-at-a-set-time)) |
| Every workflow that was ever put to use as a skill: its shortcut, its card on Skills and its line in the menu under `/` ([The name under a slash](#the-name-under-a-slash)) |

## The parts

Every file in the module, and what it owns.

| File | Owns |
| --- | --- |
| `mod.rs` | What the module shows to the rest of Sovra, and `WorkflowError`: everything that can be refused, in words a person can read |
| `definition.rs` | A workflow as data: one **When**, a tree of steps, limits, the canonical form and its hash. Values and their shapes. The limits every other file shares |
| `acted_from.rs` | Where a person was when they answered, stopped a run or started one: at this computer, or on a paired phone (`ActedFrom`) |
| `address.rs` | Where a step can go: a list of steps and a gap in it (`Slot`). The picture and every edit name a place this way |
| `seen.rs` | What was in a step's files when a person was asked about it, and when a step may still use them |
| `shown.rs` | Text as a person sees it: what a workflow's words may not hold, and how a sentence writes them |
| `start_time.rs` | When a workflow starts by the clock, in a stored form of its own |
| `effects.rs` | What an action declares: its sentence, its inputs and which of them are places, its result, its class, its undo. What text with a meaning must be. How an undo is filled in. The catalogue of actions |
| `builtin.rs` | The first actions a **Do** step can use, declared as data, and which of them a person may pick |
| `check.rs` | The checker: whether a workflow is ready to run, and why not, in plain words |
| `earlier.rs` | What a step may use from the steps before it, for a picker (`earlier_results`) |
| `run.rs` | A run as a journal, the fold that reads it, `next`, which says what to do, and the bounds on what an entry holds |
| `run/trial.rs` | What only a trial run has: what a step would do, stand-ins, and the walk that follows an **If** both ways |
| `actions.rs` | `ActionRunner`, the port a driver asks through to have one action carried out |
| `store.rs` | The `WorkflowStore` port a driver appends to, and what a list of runs holds |
| `summary.rs`, `summary/card.rs` | The one writer of every sentence about a workflow, and the card of what a workflow is allowed to do |
| `view.rs` | A run read back for a person: where each step stands, and what a step of a trial would do |
| `trial_report.rs` | Whether a trial run worked, and what it could not show |
| `board.rs` | A workflow as a board of cards: what each card is called, the line under it, and where a step can be added |
| `gave.rs` | What a step gave in a run, laid out for a person to read |
| `edit.rs` | The small checked edits a workflow is built and changed through, the way back from each, and what a change widens |
| `edit/says.rs` | What a step does, in the words a person reads before they say yes to it |
| `edit/reach.rs` | Which steps reach something outside Sovra, and which of them a person has not agreed to yet |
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
  covers, what was in that action's files, a hash of exactly that, who may
  answer, when it runs out of time and what happens then. An answer names the
  hash, is used once, and is refused after the time limit. Silence never counts as yes.
- **A run is woken by its index.** `RunState::pending_timers` lists every
  moment at which `next` may have something new to say: a running action's
  deadline, a wait, a question's limit and the run's own time limit. A store
  indexes exactly that list, and `wake_at` is the earliest of it. Past a
  running action's deadline `next` returns `GiveUpWaiting`, and the driver
  writes that no answer came.

## Who acted, and where they were

Every entry that records a person acting says who (`by`) and, beside that,
where they were (`from`, an `ActedFrom`): at this computer, or on a paired
phone with the name the person gave it.

| Where it is recorded | The entry or value |
| --- | --- |
| An answer | `WaitAnswered`, and the ending when the answer was no (`Outcome::Refused`) |
| A stop | `Stopped`, and the reason the run ends with (`StopReason::ByPerson`) |
| A start by hand, and a try | `StartedBy::ByHand` in the first entry |

- **The phone is never a kind of person.** Who may answer a question is
  decided by `by` alone. The person this Sovra belongs to is the same person
  on their phone, so a question put to them can be answered there, and the
  history does not say that a stranger acted.
- **It is left out of the saved form at this computer.** So a history written
  before this was recorded reads as it did, letter for letter, under the same
  hashes. A test holds entries saved then, with their hashes from then.
- **A phone's name comes from another device** (`PhoneName`). It is put on one
  line, loses characters that do not show, and is cut to
  `MAX_PHONE_NAME_CHARS` (60) letters. It is never refused. A sentence puts it
  in quotes; what is saved has none.
- **A sentence says it only when there is something to say.**

| What happened | The sentence | From a phone |
| --- | --- | --- |
| You stopped it | "You stopped it." | `You stopped it, from "Sam's phone".` |
| Someone else did | `It was stopped by "Sam".` | `It was stopped by "Sam", from "Sam's phone".` |
| You said no | "You said no, so it ended." | `You said no from "Sam's phone", so it ended.` |
| Someone else did | `It ended because "Sam" said no.` | `It ended because "Sam" said no, from "Sam's phone".` |

**Turning a workflow off is recorded with it.** The desk writes down where a
workflow was turned off (`DeskRecord::turned_off`), and the runs that stops
say so: `You stopped it, from "Sam's phone".`, also when Sovra was closed before
the stop could be saved.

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
  sentence each, with the part it plays (`Folder to move into: it can change
  things in "/home/sam/Paid".`), to be shown beside it.
- **A question about a step that went wrong shows the step too.** It records
  the try in `covers`, in the same form: a person who decides about "Try
  again" sees the file and the folders. When Sovra cannot tell whether the
  step happened, the question says why nobody knows (`Lost::Unclear`: what the
  action answered, or what the runner found when it was asked) and "Trying
  again may do it twice." A question an earlier Sovra asked has no reason in
  it, still reads, and is answered as before. The journal
  takes such a question only when what it shows is exactly the try it is
  about. One asked before this was recorded shows nothing and still reads. It
  is never taken for the approval of a step.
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

### A yes covers what is in the file

A file's name says nothing about what is in it, and hours can pass before
somebody answers. So the file is looked at when the question is opened
(`workflows/seen.rs`):

- **Which steps.** `RunState::to_look_at` names the step a yes to a question
  lets through. The driver asks the runner for it (`ActionRunner::look_at`),
  and the runner knows which actions are held to a file: `files.copy` and
  `files.move` (`workflow_files::is_held_to_its_file`). For any other the
  answer is "none", at once and without a disk or a thread, so such a question
  is asked exactly as before.
- **What is kept.** `WaitOpened::files` holds a `FilesSeen`: the mark of the
  file the step takes, and for a move that replaces the mark of the file it
  would land on. Each is one of three: there, with its mark; not there; or not
  read. It is part of what the question's hash covers. The mark is never
  shown.
- **The step gets it with the yes.** `ActionCall::asked_about` is read from the
  journal, so it is the same after a restart. The file actions compare it with
  what is there now before they change anything, with what they really copied,
  and once more directly before the step that cannot be taken back. The same
  content saved again is the same file.
- **Another file is left alone** and the step "did not happen", with a reason
  that starts "This file has changed since the question was asked." A file
  that was not there, or could not be read, when the question was asked is
  refused as well. A file that would have been replaced and is gone stops
  nothing: there is nothing left to lose.
- **Try again is a yes to the file as it is then.** The question about a step
  that went wrong is given a look of its own when a person had said yes to the
  step, and the last look counts. Where it found no file the question says so, and
  in which folder: `There was no file of that name in the folder "Invoices" when
  this was asked.` (`FilesSeen::told`, at the end of `CoveredRow::words`). The next
  try takes the file that was put there since. What would be replaced is held to
  even then.
- **A look may take as long as the step may**, because what cannot be read in
  that time cannot be moved in it either. Then the question is asked with "not
  read". It is worked out after the look, so a person has all of its time to
  answer. A run that is stopped during a look asks nothing.

Held to no file: a step that no question stands directly before, one that went
ahead because nobody answered, a trial, which changes nothing, and a question
that was asked before this was recorded.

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
- a question to the AI that holds anything a step read in a file, a folder or an
  app, or that was made of it
  ([What was read is never an instruction](#what-was-read-is-never-an-instruction));
- a blank nobody has filled in, with the question to put to the person;
- a result used before its step has certainly run, or from the other branch of
  an **If**;
- a value of the wrong kind, and text that does not fit its meaning: a file
  name with any path part, a drive, a name the computer keeps for itself, one
  of `* ? " < > |`, or a dot or space at its end; a folder that is not the full location of one
  folder on this computer; an address that is not one address; characters
  that do not show. A rule on a list is applied to every item;
- text that looks like a password or a key anywhere in the file: notes and
  labels, people's names, the words beside a box, the names of fields. A key
  is seen after "key=", in brackets or quotes, in any mix of capitals, and
  inside a web address. A password is seen after a word that names one
  ([Passwords in a sentence](#passwords-in-a-sentence));
- characters that do not show, in any text at all, and a line break where
  the words are shown on one line
  ([A workflow's words are not Sovra's](#a-workflows-words-are-not-sovras));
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

**What a step may use can be asked for.** `earlier_results(definition,
catalogue, step, input, wanted)` lists the results of earlier steps that fit
an input, a piece of text or an **If**, in reading order, each with its kind
and its words ("the text from step 2"). It has the checker walk the workflow
and stops where the step stands, so what a picker offers is what the checker
accepts: only steps that have certainly run, only what is certainly there,
nothing for a place, nothing that was read for the question to the AI, and never
the answer to the question that covers the step. A group of details is offered
part by part and not as a whole.
`result_words(definition, reference)` gives the words for any earlier result,
usable or not: the same ones the step's sentence puts in square brackets. A
test compares both with the checker and with the sentences, for every result
of every step, in the sample workflows and in random ones.

The checker's work grows in step with the file. The largest file Sovra reads is
checked in a fraction of a second in a debug build.

### Passwords in a sentence

A key has a shape of its own. A password has none, so `check/passwords.rs`
goes by the word before it: password, passcode, passphrase, secret or PIN, or
a short form (pass, passwd, pwd, pw, PIN code), then `=`, `:` or " is ", then
a value.

| After | Taken for a password |
| --- | --- |
| password, passcode, passphrase and their short forms | Four or more digits, and anything that looks made up: six or more letters with a digit or a mark among them. One plain word too, when it stands right after `=`, alone on its line after `:`, or in quotes |
| PIN | Four or more digits and nothing else |
| secret | What looks made up, and any word right after `=` |
| pass | What looks made up |

Ordinary words pass, because a false alarm keeps a person from turning on a
workflow that holds no password: "Reset your password: see the guide", "PIN:
ask me", "the secret is patience", "Password: required". So does what only
marks the place for one (`<password>`, `$PASSWORD`, `****`), a web or email
address, and a length such as "24-hour".

**No checker recognises every password, and this one does not.** It misses:

- a password with no such word before it, or with other words in between:
  "Use hunter2", "the password for the guest network is hunter2";
- one with nothing that joins it to the word: "password hunter2";
- an ordinary word where a sentence could go on: "the password is
  swordfish", "password: swordfish, user: sam";
- several ordinary words: "passphrase: correct horse battery staple";
- the word for a password in another language.

A test holds this list, so it says what is true.

Three limits are shared by every file that walks a workflow, each defined
once in `definition.rs`: `MAX_DEPTH` (how many **If** steps may sit inside
one another), `MAX_READ_DEPTH` (how far into them a file is followed before
reading stops), and `MAX_STEP_NAME_CHARS` (the longest name of a step).

## The sentences

`summary.rs` holds the one writer of every sentence about an action. The numbered
sentences of a workflow, what would put a step back,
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
  followed by what decides it: `… already there if [the answer from step 1]
  is yes`.
- **No sentence promises a way back Sovra does not take.** An action declares
  what would put it back, and nothing in this version does it. Everything the
  core says of a way back is written in one place in `summary.rs`
  (`HAS_A_WAY_BACK`, `way_back_words`), to be changed there when **Put it
  back** exists. What a way back takes from its own step stands in it as plain
  words: "The way back: remove the note from step 3."
- **Pieces are joined with one space.** A piece that starts with a comma or
  another mark that belongs to the word before it is joined with none.
- **A test holds every built-in action to it.** For every action and every
  input, changing the input changes the sentence. The inputs left out on
  purpose are listed in that test, each with its reason: today the mark by
  which a runner knows the file its own step made.

## A workflow's words are not Sovra's

A question, a title or a value read from a file can say anything. It must
never read as a sentence of Sovra's own: with a line break in it, a question
could draw a second "It can change:" on the card. This is held twice, and
neither relies on the other.

- **The checker refuses the text**, in every piece of text the file holds:
  the title, the description, questions, choices, the words beside a box,
  people's names, messages, labels, notes, and what is written in an input or
  between earlier results. It refuses characters that do not show
  (`HiddenCharacters`), and a line break where one line is wanted
  (`LineBreak`). An edit that brings either in is refused, like text that
  looks like a key.
- **A line break may stand where a person really writes several lines**: a
  step's note, the text of `note.save` and the text of `chat.say`. An action
  says so of an input (`InputSpec::several_lines`). A run does not record it,
  so it never changes a journal.
- **Every sentence is one line** (`shown.rs`), whatever is in it: the numbered
  sentences, what a workflow is allowed to do, what a yes covers, a card of the
  picture, the way back, what
  a change widens, a finding, and how a run ended. A line break is shown as
  "↵" and any other character that does not show as "\u{FFFD}". This also
  holds for what a step read, which no checker has seen.
- **Words in quotes cannot end them.** A double quote inside is shown as a
  single one, so a file called `a" into "Paid` reads as one name. What the
  action is given is still the text itself, and so is what a yes covers.
- **Some marks that do not show are ordinary writing**, and pass: the ones that
  make a small picture out of the signs beside them ("☀️"), and the ones
  Persian and the scripts of India write between two letters. A file name, an
  address and a folder take none of them.

`CanDoCard` gives its lists as they are, one string for each line, so a screen
never takes a heading from the text. `parts()` gives them in the order they are
read, each with its heading: **It reads**, **It looks things up in**, **It can
change**, **It can send to**, **It will ask**. The words a workflow looks for
leave this computer, so they stand on the card under what it looks up.
`closing()` gives the sentences below the lists: what is given to the AI
(`It gives a question and your answer to the AI you chose for your chats.`), and how the workflow
talks to its person. Saying something in a chat and showing a notification
change nothing, so they are in no list. A workflow that does nothing else has
one sentence in all: "It only talks to you. It changes nothing and nothing
leaves this computer." It is never said when an AI is asked or an app is used,
and nothing on the card says where the AI runs: that is chosen for the chats and
can change later.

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
- **A file is one name inside a folder input** (`TextRule::FileName`). It may
  come from an earlier step, and is checked at the moment it is used. It is
  judged by every computer's rules at once, because a workflow made on one
  runs on another. So a file on a Mac or on Linux whose name holds one of `* ?
  " < > |`, which Windows cannot use, is not opened, copied or moved by a
  workflow until it is renamed.
- **A sentence names a folder as a person does**, by its last name in quotes:
  `into "Paid"`. The card lists every place in full under what is done there
  (`Files in a folder: "/home/sam/Paid". There is a way back, but
  Sovra cannot do it for you yet`), and so does `Covered::places` beside a
  question.
- **A run records what each input must be, and not the words for it.** The
  label and the help are left out of what a run writes down when it starts, so
  rewording one never changes a journal.
- **A field has one name, the editor's.** What is wrong with a workflow, what a
  try would give a step and why a run could not go on all call it by its label:
  `Step 2 is missing its "Folder to move into".` `input_name` in `summary.rs` is
  the one place that decides it. A refusal of one of the helper's own edits
  keeps the saved name, which is what it has to write; its guide gives both.

Not judged here: a folder on a disk that another computer shares looks like
any other location. Only whatever opens the folder can tell.

## The stored form

A workflow is JSON with a format number. Loading refuses anything it does not
know, and a name written twice in any group of named things. Its identity is
the BLAKE3 hash of its canonical form: names sorted, no spacing, defaults left
out. The editor's own labels and notes are saved in the same file under `editor`
and are outside the canonical form, so a new label never changes the hash. A file
that also has the places of its boxes there (`editor.places`) opens with the same
hash. The places are read past, and are gone when the workflow is next saved.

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
- **The rule: every word in a sentence that is not Sovra's own stands in
  quotes** (`shown::in_quotes`), whether it comes from the workflow, from a
  person's name, from the name of a file, a folder or a note, or from another
  device. Adapters write their reasons through the same function. Nothing
  inside can end the quotes or
  start a line. A blank reads `(to fill in: "Which folder?")`, someone who may
  answer reads `"Sam"`, and a phone reads `"Sam's phone"`. A test in
  `hostile_words.rs` walks every piece of text a stored workflow has, and others
  there cover who acted, from where, and what is refused. `workflow_files/tests/names.rs`
  covers the reasons of the file actions, and refuses a quote written by hand
  around a name. The same holds for what the builder's tools tell Sovra's helper
  when a change is refused: what the model wrote, and the names of steps and
  inputs, stand in these quotes (test:
  `no_name_a_model_or_a_workflow_gives_reads_as_words_of_sovras`).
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
in reading order, where it stands: not yet, not reached, waiting, running, done,
did not work, needs you, put back, cannot tell, refused, said no, nobody
answered, skipped because its branch was not taken, or, only in a trial run,
would do. A step still ahead says "Not yet" while the run is going and "Not
reached" once it is over. "Refused" is only for what Sovra did not allow. A
person's no is "Said no", with who said it and from where under the step (a trial
says that once, for the whole of it), and silence that counts as a no is "Nobody
answered". Each step also has its number
of tries and its times, and the run has its status in a sentence. A question is
one try, however many people it asked: the step says in words that nobody
answered at first and whom it asked then, or that the run carried on. A run that
waits for a time says which, on the person's own clock: "Waiting until 25
December 2026 at 9:05." `run_view` is given their time zone for that; the driver
takes it from `WorkflowClock`, where the runtime puts this computer's zone.
[Reading a trial back](#reading-a-trial-back) says what a "would do" step
holds.

**No step of a run that is over waits or asks.** A run is over once it has
ended, was stopped, or has a damaged history. A **Wait** whose time had not come
and a question nobody had answered then count as not reached, and the step says
what the run was waiting for: "The run stopped while it was waiting here." An
action that was going to be tried again, or that a person was still to decide
about, stays as its last try left it: it did not work, or Sovra cannot tell.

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
- Standing permission, and what a stopped run may do next.
- Labels on data that say where a text came from. The gate goes by the steps: what
  an earlier step gave back needs a yes before it is handed to an app.
- The other kinds of step: Ask a helper, Decide, Team, Code, For each, At the
  same time, Run another workflow.

## The workflow as a picture

`board.rs` works out a workflow as a board of cards, one under the other, and
draws nothing itself. `board(definition, catalogue, report, zone)` returns a
`Board`: what starts the workflow (`Start`) and one `Lane` of cards. The same
workflow always gives the same board, so there is nothing to arrange. A view in
`sovra-ui` draws it (`workflow_panel::BoardView`; see
[Sovra native styling](styling.md)) and reports what the person did. The
Workflow pane beside the chat owns that view (`workflow_panel/pane.rs`) and sends
what comes of it to the desk as edits.

```text
     When I press Run
            |
            +
     [ Look in a folder ]
            |
            +
     [ Ask me           ]
       |              |
      Yes             No
       +              +
     [ Move a file ]  [ Stop here ]
       +
       |
       +
     [ Notify me        ]
            |
            +
```

- **A card** (`Card`) has the step it is about, its kind (`CardKind`, which decides
  the icon and the colour), a title, one line under it, what is still to be filled in
  or put right (`needs`, from the checker's report), and the place right before it.
  Until a person calls it something else, a card is called by its kind: "Ask me",
  "Move a file".
- **No step has a number here.** Where a sentence of the checker says "step 2", the
  board says what that step is called (`Names`). The numbers stay in the numbered
  sentences the helper reads and in a run's history.
- **A question with a yes and a no is one card.** The workflow keeps it as two
  steps: a question that offers exactly **Yes** and **No**, and right after it the
  **If** that looks for the yes. The card has the **If** as its `pair` and the two
  paths as its `fork`. The two steps are moved and taken away together
  (`Board::moves`, `Board::removal`), and no place for a step is offered between them.
  Any other **If** is a card of its own with two paths.
- **What an earlier step gives is a chip** in the line (`Piece::Chip`), named for what
  it is and coloured as that step is.
- **Every place a step can go** is a `Slot`: before a card, at the end of a lane, and
  in an empty path. `places` lists them in reading order, and `place_words` names each
  in plain words: "after Ask me", "at the start of the Yes path of Ask me". A lane
  whose last card ends the workflow has no place after it.
- **The paths a run did not take** are found from the steps of the run
  (`paths_not_taken`), so that a screen can show them faded.
- **Two paths stand side by side** where each has room for a card, and one under the
  other where not. The view decides that for every fork by the room it has.
- **One function says whether the board can be changed** (`BoardView::may_change`).
  Whatever draws a **+** and whatever takes a press asks it, so a **+** works or is not
  there.
- **While the helper builds**, the pane compares the steps with those before the change
  (`note_progress` in `workflow_panel/pane/building.rs`) and brings the last new card into
  sight. Someone who has scrolled away or has a card open is left where they are, and a
  button leads to the newest card.

What a step gave in a run is laid out by `gave.rs`, for the card of that step. An
answer of a connected app is made for programs. `readable_answer` finds what a person
asked for in it: a table of at most three columns, the parts of one thing with their
names, or plain text. The app's own form is never shown, and what cannot be read is
said in a sentence. Everything in it is plain text: nothing in it is a link or a
button.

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
- **A runner clears away what is its own.** `clear_away` is given a call that
  was cut off or did not work, and removes the working file it left. It is not
  an undo: nothing a person or the step itself put there is touched. Only
  copying, moving and moving back leave anything, so every other action does
  nothing here.
- **A runner looks at a file before a person is asked about it.** `look_at`
  gives back what was in the files of a step
  ([A yes covers what is in the file](#a-yes-covers-what-is-in-the-file)), and
  "none" for every action that is held to no file, unless a runner says
  otherwise. It changes nothing.
- **For an undo there are two words.** `undo_event` writes `UndoFinished` only
  for "it happened". Anything else is `UndoFailed`, and the step needs fixing by
  hand.
- **The runner and the catalogue must agree.** `runner_gaps(catalogue,
  runner)` lists every action in the catalogue that has no runner, the ones
  that only put another back included, and every action a runner offers that
  the catalogue does not describe. The catalogue lists its own names
  (`ActionCatalogue::names`). Sovra checks this for its own actions when it
  starts. What a connected app offers is not in it: the list of actions is
  asked about each of those at the call.
- **A runner can be told to give up.** `give_up` says that the run of a call was
  stopped while `carry_out` still works on it. A runner that only waits for
  somebody else answers at once with what is true then. The built-in ones are
  over soon and do nothing here.
- **Reasons are sentences a person reads** beside the step. No error codes and
  no names from the code. One of any length is cut to 2,000 bytes when it is
  written down.

### The built-in actions

None needs a connection, and no program is run. One thing is deleted for good: the
copy a step made, when that step is put back, and only while it is still exactly that
copy. Every action stays on this computer but the two questions to the AI, which go to
the AI the person chose for their chats (`BuiltinAction::asks_the_ai`), here or
elsewhere. What a step does in one of the
[connected apps](#a-step-that-uses-a-connected-app) is not a built-in action
(`connected_action`), and passes the gate.

| Action | Takes | Gives back | Class | Way back |
| --- | --- | --- | --- | --- |
| `notify.show` | `title`, `text` | Nothing | Repeat-safe: the same key replaces the same notification | None |
| `chat.say` | `text` | Nothing | Repeat-safe: the same key is the same line | None |
| `note.save` | `title`, `text` | `note` (the note) | Can be undone | `note.remove` |
| `note.remove` | `note` | Nothing | Repeat-safe | None |
| `files.list` | `folder`, and `ending` if wanted | `files` (the files, each with `name`, `size`, `changed_time`), `count` (the number of files), `shortened` (whether the list was cut short) | Reads | None |
| `files.read_text` | `file`, `folder` | `text` (the text), `shortened` (whether the text was cut short) | Reads | None |
| `files.copy` | `file`, `from`, `into`, `name` | `file` (the copy), `fingerprint` (the mark of the copy) | Can be undone | `files.remove_copy` |
| `files.remove_copy` | `file`, `folder`, `fingerprint` | Nothing | Repeat-safe | None |
| `files.move` | `file`, `from`, `into`, and `replace` if wanted | `file` (the file), `fingerprint` (the mark of the file) | Can be undone. **Final** when `replace` is yes | `files.move_back`, and none when `replace` is yes |
| `files.move_back` | `file`, `out_of`, `back_into`, `fingerprint` | Nothing | Repeat-safe | None |
| `files.make_folder` | `name`, `folder` | `made` (whether the folder was new), `folder` (the folder) | Repeat-safe | None |
| `ai.answer` | `question`, `text` | `answer` (the AI's answer) | Reads | None |
| `ai.yes_no` | `question`, `text` | `yes` (whether the AI's answer was yes) | Reads | None |

`folder`, `from`, `into`, `out_of` and `back_into` are folders: each holds
the full location of a folder picked for the workflow, and each is a place.
`files.list` and `files.read_text` read from theirs, a copy reads from `from`
and changes `into`, and every other folder is one the action changes. `file`,
`name` and `ending` are one name each, with no folder in it.

- **Everything an action gives back has a plain name**, shown in brackets
  above, as each of its inputs has a label. `BuiltinAction::output_label` is the
  one place they are written. A step's sentence, the picture, a picker, a try,
  the checker, a run that could not go on and the guide for Sovra's helper all
  take the name from there. With its step it reads "the text from step 1". A yes
  or no has words on both sides: "whether the folder from step 1 was new". A
  test fails for an output with no name. An action that is not built in goes by
  the name the value is saved with, with spaces for "_".
- **What a form asked goes by the words beside its box**: `the answer to "Who
  sent it?" from step 1`. They are somebody's own words, so they stand in quotes
  and are cut at 60 letters. Of boxes that read the same it says which:
  `the answer to the second "How much?" from step 1`. A box with no words beside
  it is "the second answer from step 1". The short name a later step is saved
  with is said only for a box that is there no more: `an answer called
  "detail_2" from step 1`. `Called` in `summary.rs` is the one place all of this
  is worked out, from the workflow as it is, so nothing that is saved changes.
- **Three actions exist only to put another back**: `note.remove`,
  `files.remove_copy` and `files.move_back`. `BuiltinAction::pick` gives them no
  title, and `pickable_actions()` lists the other ten in the order a picker
  shows them, each with a title and one line of description. The catalogue is
  built from that same list (`ActionCatalogue::with_undo_only`), so what a
  picker offers and what the checker lets be a step cannot drift apart: the
  checker refuses a step that uses one of the three, and so does an edit.
- **A question to the AI has nothing to act with** (`workflows/ask_ai.rs`). The AI gets
  what Sovra says to it, the text as one quoted string, and the question after it: no
  tool, no helper, no memory and no chat (`AdkHarness::answer_once`). Its answer is text
  or a yes or no, and never names a folder or picks a step. What it is told to do is
  never something that was read
  ([below](#what-was-read-is-never-an-instruction)). Being told that the text
  gives it no orders makes the answer better and is not what keeps this safe. An answer
  that is neither yes nor no is "did not happen". Which day a date in the text is, and
  whether that is this week, is worked out in `days_in_text.rs` and written right after
  the date, because an AI ends "this week" with the month. Only dates that can be read in
  one way get a note, 400 at the most, and the notes count towards what the AI can read. A
  text can hold a made-up note of its own: like all it says, that can change the answer
  and nothing else. It gets `AI_ANSWER_MS` at the least
  (`time_for` in `run.rs`), and a try asks it for real, since nothing can change.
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

#### What was read is never an instruction

A step for the AI has two inputs: `question` ("Question") is what the AI is to do, and
`text` ("Text to read") is what it does that with.
[`instruction.rs`](../crates/sovra-core/src/workflows/instruction.rs) says who may write
the first: the workflow itself, and a person who answers a question. Nothing that was read
may stand in it, whole or inside a longer text. This is a rule about where a value comes
from. It looks at no words and asks no model, so it holds whatever a text says and
whatever the AI makes of it.

`WasRead` finds the steps whose result counts as read, at any distance:

| Step | Its result counts as read |
| --- | --- |
| Anything with a file or a folder | Always. Whoever sends a file chooses its name, so names count |
| A step in a connected app, and an action nobody has described | Always |
| `ai.answer`, `ai.yes_no` | When either input holds something that was read |
| `note.save`, `chat.say`, `notify.show` | When what it is given does. No step reads a note back |
| **Ask me** | Never. The answer is the person's, whatever the question showed them |

The match on the built-in actions is exhaustive, so a new one has to be put in one of
these rows before Sovra compiles.

The rule stands in four places, and each asks the same code:

- **The checker** reports `ReadAsInstruction`: `Step 2 gives the AI something from a file,
  a folder or an app as its "Question". Put that in "Text to read", and write in "Question"
  what you want to know from it.`
- **An edit** that would bring it in is refused, whoever makes it.
- **The list of earlier results** offers nothing for `question` that would be refused.
- **The run** looks once more before it writes the step down, and ends with the reason
  before the AI is asked. So the rule also holds for a run that began under an earlier
  Sovra.

A workflow that was saved in that shape opens and says on its card what to put right. Until
then it cannot be run, tried or switched on. One that is on does not start at its time, and
the list of starts that did not happen says so.

**What the rule does not do.** The AI still reads the text, and the text can lead it to a
wrong answer or a wrong yes or no. An **If** may go by that answer, and so choose which of
the workflow's own ways is taken, the workflow's own questions to the AI among them. The
words of the question can come from Sovra's helper, which may have read something in the
chat. A person's answer is taken as theirs, also when they copied it out of a letter. And
the rule knows only Sovra's own two steps for the AI: when a connected app has an AI of its
own, what a step hands that app may tell it what to do. What was read goes to an app only after
a person has seen it and said yes ([The gate](#the-gate)).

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
desk](#the-workflow-desk) is its one caller. The helper's chat tools reach it
through the desk ([Building a workflow in chat](#building-a-workflow-in-chat)),
and so does the Workflow pane. A person builds a workflow by chatting, and by
pressing **+**, opening cards and carrying them in the picture, and both end as the same
`Edit`. The helper in chat never writes a whole workflow. It proposes edits,
and this module makes each one, has the checker read the result, and accepts
or refuses it.

```mermaid
flowchart LR
    C["Chat<br/>the helper proposes edits"] --> E["Edit"]
    P["Picture<br/>a + or a carried card names a Slot"] --> E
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
| Set the limits (all of them) | `{"set_limits":{"limits":{"max_steps":20,"step_time_ms":60000,"run_time_ms":86400000,"tries_per_step":3,"overlap":"skip","queue_at_most":5,"runs_per_day":50,"budgets":{"calls_per_action":10,"sends_per_run":3}}}}` |
| Rename (either part may be left out) | `{"rename":{"title":"Morning news","description":"What happened overnight."}}` |
| Set a step's label | `{"set_label":{"step":"read","label":"Read the post"}}` |
| Clear a step's label | `{"clear_label":{"step":"read"}}` |
| Set a step's note | `{"set_note":{"step":"read","note":"Ask Sam"}}` |
| Clear a step's note | `{"clear_note":{"step":"read"}}` |
| Set every label and note at once | `{"set_editor":{"editor":{"labels":{"read":"Read"}}}}` |

The step inside `add_step` and `replace_step`, the input inside `set_input`,
and the `when` and `limits` are written exactly as they are in a stored
workflow.

What each edit does:

- **Add.** Every name in the new step, and in the steps under it, must be new.
- **Remove.** An **If** takes the steps under it with it. The labels and notes
  of every step that goes are dropped too.
- **Move.** The gap is named as the lists stand before the move, the way the
  picture shows them while a box is dragged. An **If** moves with the steps
  under it. A gap beside the step itself leaves it where it is. A step cannot
  move into its own branch.
- **Replace.** The new step must carry the same name. The step keeps its own
  place in the list, its label and its note. Those of steps it held before are
  dropped.
- **Rename.** A part that is left out stays as it is. To clear the
  description, give `""`.
- **The last five** touch only `editor`, so they never change the hash.
  `Edit::is_editor_only` says which they are. A label or note is pinned
  only to a step that is there. `set_editor` is mostly written by Sovra itself,
  as the way back from taking steps out.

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
  | `ReadAsInstruction` | What a step tells the AI to do holds something that was read in a file, a folder or an app, or was made of that |
  | `SecretLooking` | Text that looks like a password or a key |
  | `HiddenCharacters` | Text that holds characters that do not show |
  | `LineBreak` | A line break in words that are shown on one line |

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
step the change would have added is "the new step", with its number when there
is more than one:

> The new step cannot be undone once it is done, so it needs a
> yes-or-no question directly before it, and one that stops the workflow when
> nobody answers. This change would leave it without one. Put a yes-or-no
> question directly before the new step.

The name a step or a workflow is saved under is in no sentence a person reads.
Nobody but the helper and the files knows it. A refusal and a finding carry it
beside their words, where the helper finds it, and a step that is gone is "a
step that was removed".

Five things to know:

- **Only the result of a batch is judged.** A question and the step it covers
  are added together with `apply_edits`, in either order, when the step could
  not be added alone.
- **Swapping one secret for another in the same step is not seen as new.** The
  checker reports one finding for each input that holds one, however many it
  holds, and the findings of a step are counted. A secret in a second input is
  one more, so it is refused. The workflow stays not ready either way. The same
  goes for characters that do not show and for line breaks.
- **A refusal about two steps reads both from the finding.** An `AfterFinal`
  finding carries the later step and, in `other`, the step that cannot be
  undone. The refusal names both by the numbers the person sees now. Nothing
  is read out of the checker's sentence.
- **A finding names its field.** `Finding::input` is the saved name of the input
  a finding is about, and it is left out when it is about none, or about more
  than one. A screen that shows a finding beside its field goes by this. It
  never looks for the field's label in the sentence, which may quote a file, a
  step or a question that is called the same.
- **A short list names another fault before it repeats one.** What stops a
  workflow being put to use or tried, and what the helper reads of it, are
  findings cut off at a number, with a count of the rest. `that_fit` picks them:
  each kind of fault is named once, then on every step it is on, and only then
  for a second field of the same step. They stay in the order the checker made
  them.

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
  `editor`, so a step may have been given another label in between.
- **It can be written out and never read in.** Written out it is
  `{"applies_to":"<the hash as 64 hex digits>","edits":[…]}`. `Reverse` has no
  way to be made from text: only applying an edit makes one. So nothing that
  arrives from a file, a phone or a helper can be a way back, and the one path
  that skips the comparison of findings cannot be forged. A history of them
  lives in memory. The edits inside one are ordinary edits, and sent through
  `apply_edits` they are judged like any others.
- Removing a step with a label or note gives a way back of two edits:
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
Tightening and neutral changes give nothing: other text, labels, lower limits,
an added question.

`widenings_and_words` is the same list with two kinds more. `OtherWords`: what a
step hands to something outside Sovra is not what it was. `OtherQuestion`: a
question from which something outside Sovra can still be reached asks something
else. The steps can do no more than before, so `widenings` leaves both out. What leaves Sovra is something else
all the same, so every question to the person has them: a suggestion
(`Proposal::widens`) and [what a person agrees to](#what-a-person-agrees-to).

The sentence (`words`) goes on after "This will now also:". It begins with what
is done and has no step number, because the picture has none. **Each thing is
said once.** One thing can be new in more than one way, and two steps can do the
same thing in the same place. Equal sentences are one `Widening`: it has the
first of the kinds, in the order they are looked for, and every step it is
about. A folder is written in full, by its whole location. A text of more than
400 letters is cut, and a list of more than 11 things stops after 10. How much is
left out stands there as a number. Of a long text that changed, the sentence has
the part from shortly before the first change, and how many letters are as before.
Of a long list it has the new things first. A place is never cut.

**"As before" is said only of words a person was shown.** In the sentence of a step
those are the ones it said in the version before (`Reach::tells_all`), and of a question
what was handed on to such a step then: the question, its choices, and the one box
(`Says::said_before`). What the AI is asked is said when the AI's answer goes on, or when
it changed, and not when only what was read for it leaves Sovra. Everything else is new
from its first letter. The sentence of an `OtherQuestion` has the question as it was beside
it, and each half is compared with the other (`Says::asks_instead_of`). Of the old half
only what is new counts, so its other letters are given as a number. **Only what is new
counts as cut**, so a small change in a long question fits on a phone.

| `WideningKind` | Reported when |
| --- | --- |
| `NewAction` | A step uses an action the workflow did not use |
| `NewConnection` | A step works through a kind of connection the workflow did not use |
| `LeavesThisComputer` | A step leaves this computer and none did before |
| `SendsSomewhereNew` | A step names someone or somewhere to send to that it did not name before (`Send "Hello all" to "Everyone at work" through WhatsApp.`); a step's action sends to a kind of place the workflow did not send to; a new step leaves this computer and names no place of its own |
| `ReadsSomewhereNew` | A step names a place to read from that it did not name before |
| `ChangesSomewhereNew` | A step names a place to change that it did not name before (`Move "a.pdf" from "/home/sam/Inbox" into "/home/sam/Paid".`) |
| `LooserClass` | A step can now do more: change where it only read, or do something that cannot be undone |
| `UndoChanged` | A step's way back is gone or is another one |
| `RunsInOtherCases` | A step that changes something or leaves this computer is done for other answers than before: it moved out of a branch it was in, or the same call is written again under a new name where no step made it (`Look for "rent" in Notion, in more cases than before.`) |
| `QuestionRemoved` | A question is gone while the step it covered stays, or a question that covered no step is gone |
| `QuestionMoved` | A yes-or-no question no longer stands directly before the step it covered |
| `NotYesOrNo` | A yes-or-no question now asks for a choice or a form |
| `MorePeopleMayAnswer` | Someone new may answer, a second round included |
| `LongerToAnswer` | A question waits longer, a second round included |
| `CarriesOnUnanswered` | A question now lets the run carry on when nobody answers |
| `RunsSooner` | A step that changes something or leaves this computer used to come after a question, a wait or a **Stop**, and now runs before it or can run without it |
| `StopRemoved` | A **Stop** is gone (`Carry on where it stopped before.`) |
| `IfChanged` | What an **If** looks at, or what it compares that with, is another one than before (`Questions::decides`). Of an answer, that is the box the person sees, so an **If** that is written as it was can go by another one |
| `LimitRaised` | Any limit or budget went up, or runs now queue where they were skipped |
| `WhenChanged` | The **When** changed |
| `OtherWords` | Only in `widenings_and_words`: a step that reaches outside Sovra is given another word, value or earlier result than before, the answer to another question, or what a new step gives |
| `OtherQuestion` | Only in `widenings_and_words`: a question has other words, choices or boxes than before, something outside Sovra can still be reached from it, and the sentences of the steps do not say all of it (`Ask you "Which letters?" ("rent" or "tax"), instead of "Which colour?" ("red" or "blue").`) |

- **A place is reported exactly.** An action says which of its inputs are
  places ([Places](#places-a-workflow-reaches)). A place a step names that it
  did not name before is reported in the step's own sentence, with what the step
  does there and the
  place in full. Places are compared step by step: a step that now moves files
  into another folder can do something new, even when some other step already
  used that folder. A blank reaches nowhere, so it is reported when it is
  filled in.
- **What else a step is given is `OtherWords`.** The words of a message are not
  where it goes, so a changed input that is no place lets a step do no more than
  before, and `widenings` does not have it. `widenings_and_words` does, for every
  step that reaches outside Sovra: the text of a message, the words a step looks
  for in a connected app, what the AI is asked, which earlier result is handed
  over, and an input that was taken away. A blank is reported when it is filled
  in. Only an action nobody has described is judged by everything it is given in
  both lists.
- **An answer is judged by what it was an answer to**
  ([`edit/questions.rs`](../crates/sovra-core/src/workflows/edit/questions.rs)). A step
  looks an answer up by the name of the question and of the box, and nobody is shown
  those names. So what a step is handed, what an **If** goes by and what a later
  question shows are compared by the box the person sees: when two boxes trade their
  names, each answer is another one, although nothing on the card changed. Of an **If**
  the sentence says which box decides now, and the first or the second of two with the
  same words: `Decide by whether your answer to "How are you?" (the box "Did you sleep
  well?") is yes, instead of …`. An **If** that only follows its box to a new name goes
  by the same. A step that is handed the answer to a question that changed is given
  something else (`hands_another_answer`), and its sentence names the question: `Look
  for your answer to "What is it about?" (the box "Topic") in Notion.` When only boxes
  changed, the one that is handed over has to be among them. That an answer was given at
  all (`answered`) is nobody's words and never counts.
- **Only what a person would see is another question** (`takes_otherwise`,
  `asks_otherwise`). The order of choices and boxes is none, but for boxes that look
  alike. Neither is another saved name of a box, nor the same step under another name in
  the words. A box that takes something else is: `"How much?" (a number), instead of
  "How much?" (any text)`. So is a question that shows what another step gave, and the
  sentence says so.
- **A question counts by what can still be reached from it** (`Questions::is_another`,
  `Reach::reaches_from`), whatever kind of answer it takes: any answer but a no lets the
  run go on. The two ways of an **If** do not lead to each other, and nothing comes after
  a **Stop**. `IfChanged` goes by the same rule. In a test run only the steps that it
  carries out count. The question
  is not said by itself when the sentences of the steps that are handed its answer say
  all of what changed (`is_said_by_a_step`). They never do when an **If** looks at the
  answer, or when a box changed that no step is handed.
- **A question or a Stop that is gone counts by its place in the list**
  (`Reach::stands_before_some`), and so does a question that moved, is no yes or no any
  more, waits longer, lets the run carry on, or may be answered by someone new. It can be
  what kept a later step from being reached, so everything outside Sovra that stands after
  it counts, whichever way leads there.
- **A question that goes with its step is not missed.** A yes-or-no question
  taken out together with the step it covered leaves nothing uncovered, so it
  is not reported. Taken out while the step stays, it is.
- **What a step used to come after is compared.** A no, a wait or a **Stop**
  holds back every later step, not only the one directly after it. So for
  each step that changes something or leaves this computer, the questions,
  waits and stops before it are set against the ones before the change. One
  that it now runs before, that moved to where it is not always met, or a
  wait that is taken out, is reported (`RunsSooner`). It makes no difference
  whether the step moved, the question did, or the step was taken out and
  written in again somewhere else. A question that went together with the step
  it covered is reported when a later step had it before it as well. A step
  that is written in new, with a yes-or-no question of its own directly before
  it, does not miss an old question that is gone.
- **The order of the changes themselves is not compared.** Two steps that both
  change something and trade places are not reported, nor is a wait made
  shorter. The pane then says that nothing there lets the workflow do more,
  and to read the steps.
- **A test looks for a gap in this.** It makes hundreds of random edits and
  goes every way through the workflow before and after each. It fails when a
  step that changes something got ahead of a question, a wait or a **Stop**
  and nothing was reported.
- **A step is judged as the checker judges it**: by the worst it could do as
  it is written.

#### What a person agrees to

`edit/reach.rs` picks out what a person says yes to before a workflow runs: the
steps that reach something outside Sovra, and of those only what is new.

- **Nobody is asked about what stays in Sovra**: saying something in a chat, a
  notification, a note, a question, a wait, an **If** and a **Stop**. Their words
  may change freely.
- **A step for the AI counts when something it is given was read** from a file
  or came from an app, in the step before it or in any step before that. It does
  not count when all it is given is what the person typed. Its sentence ends in
  "to the AI you chose for your chats." It is asked wherever that AI runs,
  because the choice can change after the yes.
- **It counts as well when its answer goes on** to a step that reaches outside,
  or decides in an **If** whether one is done (`Reach::goes_on`), through however
  many steps. What it is asked is then part of what leaves Sovra. The same holds when
  a question shows its answer and something outside Sovra can still be reached from that
  question.
- **Every other step counts**, one that only reads included.

`new_outside(agreed, now, catalogue, asks)` finds what is new. `agreed` is the
version the person last agreed to, and `None` when there is none or it cannot be
read: then every step that counts is new. `asks.about` is `AskedFor::Run`, or
`AskedFor::TestRun` for [the question before a test run](#the-question-before-a-test-run).
It gives a `NewInWorkflow`: one sentence for each new thing (`sentences`), the full
location of each folder a sentence names by its last name only (`places`), and
whether something new had to be left out of a sentence that was cut (`cut`).

- **Other words are new.** It takes everything `widenings_and_words` finds.
- **What a new step gives is new to whoever gets it.** A step that hands it to an
  app or the AI is said again, although nothing in that step changed
  (`Reach::sends_on`).
- **What the person typed themselves is not asked about** (`asks.wrote`,
  [`own_words.rs`](../crates/sovra-core/src/workflow_desk/own_words.rs)). That holds
  only for a step they agreed to, whose every other input is as agreed or typed by them
  too. Only `DeskCommand::ApplyEdits` of the person's counts, and of its edits only
  `SetInput` and `ClearInput`, and a `ReplaceStep` that puts a question. Of a question
  the words it asks are judged by themselves, and its choices or boxes all together. An
  answer those words show is not theirs: another one there is asked about. A yes-or-no
  answer has no words. What the words took the place of was empty, agreed to or typed by
  them: whoever changes one word in a text the helper wrote has not written that text.
  An undo, a version brought back and a suggestion that is kept type nothing. It holds
  for that very value in that very input. A place is always asked about, and so is an
  earlier result that was not handed over there before.
- **It leaves a sentence out only there, and where nothing outside Sovra is
  reached.** A workflow whose **When** changed to **When I press Run** gives no
  sentence for that: a person is there each time.

`sends_or_changes_outside` says whether a workflow has a step that sends or
changes something outside Sovra. Reading a file does not count. Looking
something up in an app does, because the words it looks for leave this computer,
and so does giving the AI something that was read.

The desk uses all three
([Who may change what](#who-may-change-what), [Putting a workflow to use](#putting-a-workflow-to-use)).

### Speed

An edit on a workflow of the largest size Sovra allows is made in well under
a quarter of a second in a debug build. An accepted edit reads the workflow
with the checker once. One that may be refused for a finding reads it twice.

## Where runs are kept

`crates/sovra-store-surreal/src/workflows.rs` implements the `WorkflowStore`
adapter. The app hands it to the runtime as the store for runs, and the
driver runs on it
([Running a workflow from the app](#running-a-workflow-from-the-app)). The
driver's own tests in `sovra-runtime` use a store kept in memory.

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
- **The end of a journal can be read by itself.** `load(run)` gives all of it.
  `load_from(run, from)` leaves out the first entries, for whoever has taken
  those in already (`RunState::read_on`), and gives the head from the same
  transaction. It looks its first entry up and reads nothing before it.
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

### With local encryption on

The database is in memory then. On the disk are an encrypted snapshot of all of it
(`memory/memory.sve1`, `encrypted.rs`) and one encrypted file of what changed since
(`memory/memory.changes-….sve1`, `changes.rs`).

- **A change of a run returns once it is on the disk.** A start, an entry, an owner number
  and a run that is forgotten each add to the changes file and wait for it
  (`change_and_keep`). So a step is carried out only after the entry that announces it is on
  the disk, as without encryption.
- **Changes that arrive while others are being written share the next writing**, those of
  memory too.
- **What is in memory only is never taken for saved.** When it could not be written, the
  entry is still in the database in memory. Reading a run writes it down first then, or
  fails (`nothing_unkept`).
- **The database notes which rows changed.** An event on every table puts the row's id into
  the table `unkept`, in the transaction that changes the row. What is added is each noted row
  as it is now, read in one transaction. The notes go once they are on the disk.
- **An addition cut short by a crash is passed over.** Its save never returned. Anything
  else that does not open is an error that says to put the folder back from a backup.
- **The snapshot is written whole again** when the changes are as large as it is (4 MB at
  least), when a table or index is defined anew, when adding failed, and when Sovra locks or
  closes. The new, empty changes file is on the disk before the new snapshot takes the old
  one's place, so a stop at any point leaves the old pair or the new one.
- **An older Sovra cannot open these files.** It would show the older state and save over the
  newer one, so the snapshot carries a mark that it refuses. This version opens the older
  file and brings it up to date with the first change.

**What an entry costs does not grow with what Sovra has saved.** A step of a run writes two
entries, a question two, and the run itself one at its start and one at its end. The figures
are in [Performance](performance.md#saving-with-local-encryption-on).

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
- **`latest_runs(workflows)` gives the newest run of each**, what each list
  would start with, and leaves out a workflow that never ran.
- **`count_runs_after(workflow, cursor)` counts what is behind a page** that
  ends at that cursor. The port has a way to answer both from `list_runs`, so a
  store need not write either; the adapter answers each in its own query.

`RunIndex::of(&state)` fills in what a list needs, beside what it already
held:

| Part of `RunIndex` | Holds |
| --- | --- |
| `trial` | The run is a trial run. A list marks it, and `runs_started_since` leaves it out |
| `trigger`, `started_at` | The event that started the run, and when. Both are missing only for a journal that never started, which is no run to list |
| `started_by` | Who or what started it, and from where |
| `ended_at` | When the run ended, once it has |
| `summary` | `RunSummary`: where the run stands, or how it ended |

A `RunSummary` is one of:

- `in_progress`, with a `RunProgress`: `running`, `waiting_for_answer`,
  `waiting_for_time`, `needs_person` or `stopping`;
- `ended`, with a `RunEnding` and the core's own sentence for how the run
  ended (`Outcome::words`), cut to `MAX_LISTED_WORDS_BYTES` (300) and ending
  in "…" when it was cut. A `RunEnding` is one of `done`, `said_stop`,
  `stopped`, `reached_limit`, `said_no`, `nobody_answered`, `not_allowed`,
  `failed`, `workflow_gone` (Sovra no longer has the version of the workflow
  the run keeps to) and, for a trial only, `would_not_work`: the trial was
  shown to its end, and a real run would stop at one of its steps;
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
- **The newest runs of many workflows are found fifty at a time**, one small
  read of the same index for each, sent together.
- **`runs_started_since` leaves trial runs out**, by the index's own `trial`.
  A trial's event is named `try:<press>` and a real run's `hand:<press>`, so
  the two claim different rows and neither is in the other's way.

| Index on `workflow_run` | Answers |
| --- | --- |
| `workflow_run_listed (workflow, listed, started_at, run_key)` | `list_runs`, `latest_runs`, `count_runs`, `count_runs_after`, `ended_runs` |
| `workflow_run_started (workflow, trial, started_at)` | `runs_started_since` |

### Forgetting a run

| Port method | Gives |
| --- | --- |
| `workflows_with_runs()` | Every workflow the store holds a run of, and how many: runs in progress, trials and runs no list shows are all counted |
| `ended_runs(workflow, limit)` | Runs of a workflow that are over, the ones that started first at the front (`EndedRun::first`), at most `MAX_RUNS_LISTED` at once |
| `forget_run(run, which)` | Removes everything kept of a run: `Gone`, or `InProgress` and nothing removed |

- **A run goes whole or not at all.** The adapter removes its entries, its
  questions, its timers and its row in one transaction. No list, count or
  question knows of it afterwards.
- **The event that started it stays used.** Its row in `workflow_trigger` is
  not touched, so the same event never starts a second run. The answer
  `AlreadyUsed` may name a run nothing is kept of.
- **A run in progress is not removed** with `Forget::OnlyEnded`. The adapter
  reads whether it is over from the row every writer of the run also writes,
  in the transaction that removes it. So a run is never removed under an entry
  that is being written, and an entry for a run that is gone is refused.
  `Forget::EvenUnfinished` is for a run nobody can end, because its journal is
  damaged, of a workflow a person deleted.
- **Asking twice does no harm.** A run that is not there is `Gone`, so
  whatever a crash cut short is asked for again.

Which runs go is not the store's to decide
([What is kept of runs that are over](#what-is-kept-of-runs-that-are-over)).

### A folder whose runs were written before the list existed

A row says which form its index was written in. The first form had no trial
mark, no end, no summary and no key. The second did not say who or what
started the run. This is the third. When a folder is opened, every row in an
earlier form is brought up to date once:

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

**To settle before the first change of form after workflows are released:
bringing rows up to date must not hold up opening.** Today the folder opens
only when every row is done, and that takes as long as there are runs with a
history. Measured once, in a debug build on a busy computer, with 500
workflows and 22,000 rows:

| What | Time |
| --- | --- |
| Opening the folder with nothing to bring up to date | 0.25 s |
| The latest run of each of the 500 workflows | 0.11 s |
| Opening it with 2,000 runs in the form before, once | 12.8 s |

A person with years of runs would wait at a closed door, once for each change
of form. The measurement is
`opening_a_folder_with_many_workflows_is_measured` in
`crates/sovra-store-surreal/src/workflow_list_tests.rs`. It is run by name and
holds nobody to a number.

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

**It is a service with a Rust API.** Commands and events reach it through
[the service that runs workflows](#running-a-workflow-from-the-app), which
starts it and owns it. It is given a runner and has none of its own: in the
app that is `Runners` (`workflow_actions/mod.rs`), which hands each step to
[the runner of the built-in actions](#carrying-the-built-in-actions-out) or to
[the one for connected apps](#a-step-that-uses-a-connected-app).

| File | Holds |
| --- | --- |
| `mod.rs` | What a driver is given (`DriverPorts`), the types its API speaks, `DefinitionSource`, `WorkflowClock` |
| `driver.rs` | `WorkflowDriver`, the handle, and the one task behind it that decides starts, turns and who gets a stop or an answer |
| `run.rs` | The task that carries one run: ask `next`, write the entry, act, write how it ended |
| `timers.rs` | The one timer of the whole driver |
| `history.rs` | The one task that lets go of runs that are over |
| `gate.rs` | What is asked right before every call: the core's `decide`, with the list of actions as it is then |
| `live.rs` | `LiveActions`, the list of actions as it is at any moment |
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
the list of actions, a `DefinitionSource`, a clock and a few waiting times.

- **`LiveActions`** is the list of actions as it is now: Sovra's own, and what
  the connected apps offer. Whoever decides or shows something asks for it at
  that moment (`now()`), which costs one count. The part of Sovra that keeps the
  connections makes the list again only when a service's tools, name, address,
  on or off, or what workflows may do there changed, and never because a
  connection came or went. A driver starts once the connected apps were read,
  or after ten seconds without them.
- **`DefinitionSource`** hands back one exact version of a workflow, by its
  name and hash. A run keeps to the version it started with, so the driver
  asks for that one. `MemoryDefinitions` keeps versions in memory for tests;
  the real source is the desk's `DeskDefinitions`
  ([Asking the desk from inside Sovra](#asking-the-desk-from-inside-sovra)).
  It also says which workflows a person deleted, and when one is.
- **`WorkflowClock`** says what time it is and where the person's day starts.
  The driver reads no other clock, so a test moves time by hand.

### What a caller can do

Every method is on `WorkflowDriver`, which is cheap to clone. `by` is who
does it and `from` is where they are
([Who acted, and where they were](#who-acted-and-where-they-were)).

| Method | Does |
| --- | --- |
| `start_run(StartRequest)` | Starts a run of one version of a workflow for one event: a press by hand with its press id, or a time it was due |
| `answer(run, wait, by, from, answer, content)` | Answers an open question: who, where they were, what, and the hash of the question they were shown |
| `stop_run(run, by, from)` | Stops one run. For one that was stopped already, also the start by hand that waits for it |
| `stop_workflow(workflow, by, from)` | Stops every run of one workflow that is in progress |
| `stop_everything(by, from)` and `resume_everything()` | Stops every run and refuses every start, until told otherwise |
| `start_trial(TrialRequest)` | Tries a workflow: starts a trial run of the copy it is handed, for one press of **Test run** |
| `finish_wait_now(run, wait)` | Treats an open question of a trial as unanswered now. Refused for a real run |
| `run(run)` | One run read back as a `RunSnapshot`: its state, its steps as `RunView`, why its journal cannot be trusted when it cannot, whether it waits its turn, whether the driver set it aside, whether it is a trial, and for a trial that has ended what it worked out |
| `runs_in_progress()`, `open_questions()` | What the store's index lists |
| `report()` | The driver's own accounting: its tasks, the runs it knows, the runs waiting their turn, the presses that started no run and why (the newest 200, until Sovra closes; a set time is written down with the timetable instead), the runs it set aside |
| `did_not_start(StartRequest, why)` | Puts a press that was refused before it came to the driver, because the workflow was off, on that same list |
| `subscribe()` | Notices of what changed |
| `recovered()`, `look_at_timers()`, `shutdown()` | Wait until unfinished runs are read back; look at the clock now; stop |

A notice is small: which run, which workflow, how many entries its journal
now holds, and whether it started, asked, ended, was set aside or was
forgotten. It never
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
| Waits, and everything it waits for was stopped | "It starts when the run that was stopped has finished its last step." |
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
- **Stop and then Run means both.** A start by hand is not skipped when every
  run in its way was stopped and is only finishing its last step. It waits its
  turn as above, whatever the workflow's setting is, and begins when the
  stopped run is over. That is when its task has ended: the step it was in was
  heard out, or given up on at its deadline, and its end is in its journal.
  - A stop counts from the moment the driver has it, a little before it is
    written down, because the run never goes on without it. Should Sovra die
    between the two, the run goes on after the restart and the start waits
    behind it.
  - One such start waits at a time. The next press is decided by the setting.
  - A start that comes by itself keeps to the setting.
  - Stopping the first run again takes the waiting start away too, and so does
    stopping the one that waits, or the workflow. A run that waited before the
    first stop stays.
  - The day's limit counts a start that was taken away, as it counts every
    start.
- **Too much is refused before anything is written.** What a run is started
  with is bounded by the core ([Everything in an entry is
  bounded](#everything-in-an-entry-is-bounded)). A start with more is refused
  in the core's words. It writes nothing and does not use the event up, so
  the same press with less still starts its run.
- **A start that did not happen is kept**, on a list of at most 200, with
  why: a daily limit, a full queue, a run still going, the workflow off,
  everything stopped, or a stop that came before the run did. It claimed
  nothing, so the same event can still start a run later. Whoever pressed
  hears the reason as it is at that moment (`NotRunWhy::words`), and the list
  says what was so then (`words_then`), in the words set times have. The list
  is the driver's and goes when Sovra closes. A set time that did not start
  its run is not on it, a skip included: it is written down by [what starts workflows at their
  time](#starting-at-a-set-time).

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
- **The workflow's identity is worked out once.** `next` holds the workflow it
  is given to the version the run started with, and hashes all of it to do so.
  A task asks after every entry about a version that never changes, so it asks
  with a `KnownVersion` (`next_in`), which hashed the workflow when it was
  made. Nobody can hand it a hash.
- **An entry the store kept and called a fault is told when it is found.** A
  store may write an entry and still say that it failed. When the driver gives
  up on it, it remembers which entry nobody was told of. The run's next task
  reads the journal, and when the entry is there it sends the notice that is
  due: the run has ended, or it asks something. An entry that is not there is
  written later and told then.
- **The deadline is kept.** The task waits for the runner until the step's
  deadline and no longer. Then it stops waiting, and `next` says to write
  that no answer came. A runner that never answers holds up nothing.
- **A result is checked before it is written**: small enough to keep and of
  the shape the action declares. One that fails is "cannot tell", because
  the action was called.
- **Before a person is asked whether a step happened, the runner is.** For a
  try nobody can vouch for, of a step that is not safe to repeat, the driver
  calls `already_happened` with the same call and waits a short time. A clear
  answer is written. "Cannot tell" is written too, when nothing is written yet
  about how the try ended, so the question the core opens says what the runner
  found. When the runner does not answer in time, the question says that Sovra
  was stopped before it heard back.
- **What a try left is cleared away.** The driver calls `clear_away` for every
  try that did not finish (`RunState::unfinished_tries`): when it takes a run
  up again, before the next try of that step, and before the run ends, however
  it ends. The next try may have another key and would never meet what this one
  left. It waits only a short time and gives way to a stop or an answer, so a
  disk that does not answer holds up no run. A trial leaves nothing and is
  never cleared up after.
- **Before a person is asked about a step on a file, the runner looks at the
  file.** Its answer is written into the question. A stop does not wait for the
  look.
- **An answer the core refuses is not written.** The caller is told why in
  the core's words, and no step runs because of it.
- **No undo is run.** `next` asks for none, so the driver has nothing to do
  for one. The way back each step declares is still written with the step.

### Carrying a trial

A trial run ([Trying a workflow](#trying-a-workflow-trial-runs)) is carried
by the same task and the same loop as a real run. What differs:

- **It is handed the copy it runs.** A test run carries out the workflow as the
  person has it open, which need not be a kept version. `start_trial` takes
  that copy (`TrialRequest`: the copy, a press id, who and from where, and
  what the run is started with). The workflow and the hash the trial keeps to are the copy's
  own. The driver keeps the copy in memory while the trial goes, and up to
  sixteen copies whose trials have ended, so a trial that has just ended can
  still be read back step by step.
- **It is no run of its workflow.** A trial is not put to `may_start`. It
  never waits its turn, holds no turn up, and is left out of every count:
  runs in progress, runs waiting, runs today. It does not wait for
  unfinished runs to be read back either. Stopping a workflow or everything
  stops its trials too.
- **It claims a name of its own.** The store claims `try:<press>`, so the
  same press of **Test run** is one trial, and a trial and a real run from one
  press id are two runs.
- **What a step would do is one entry.** For `Effect::WouldDo` the driver
  writes the entry and asks nothing of a gate or a runner.
- **A read is held to what Sovra knows today.** For a step the trial really
  does, the driver builds the call, then asks
  `ActionCall::refused_in_a_trial` with the list as it is now, before the gate.
  A reason means the step is written as not allowed and no runner is called. So a trial started when an action was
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
  what a trial says of itself: "Finished. Nothing was changed."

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
| Cannot be found | Is ended as a trial, with `Outcome::WorkflowGone`: "Ended before it was finished. Sovra was closed during this test run, and the copy of the workflow it was made from was not kept. Start it again. Nothing was changed." It is never set aside, and a real run in the same place still is |

`WorkflowGone` blames no step, because none was at fault. A list of runs shows
the same sentence under a word of its own (`RunEnding::WorkflowGone`), and
`trial_result` gives it as the one reason the trial did not work. The journal
takes it like any ending: only when nothing is running under the writer's own
number, and not for a run that was stopped.

Before there was such an ending, the driver wrote a step that could not be
done, with no step named. A journal that holds that still reads, and says the
same sentence under the same word.

### The gate

Right before each call the driver asks `gate::refused_now`. It brings together
what the run wrote down, whether the person said yes to exactly this call, and
the list of actions **as it is at that moment**, and asks the core's
[`decide`](../crates/sovra-core/src/workflows/gate.rs). A call that leaves this
computer goes out only when all of this holds:

- it is a tool of a connected app that workflows may use now: the app is not
  paused or gone, the tool is on and says what it said when it was allowed;
- it does no more than the run took it for when it started;
- a person said yes to it when it changes something, or when it hands over what
  an earlier step gave back.

Anything else that would leave is refused, and so is an action no runner offers.
The step is written first and then `RefusedByGate`, with a sentence a person can
read. No runner is called. The run ends as "a step was not allowed".

**A try nobody heard the end of is not refused by today's list.** The app may
have been allowed when the call went out, so saying "it was not done" now would
be a guess. Only `gate::never_made` counts there: what this version of Sovra
never does, whatever the list says. Everything else is asked of the person.

### A step that uses a connected app

`ConnectedRunner` (`workflow_actions/connected.rs`) carries out every action called
`connected.<service>.<tool>`. What the app is called with is made from the step's
values by `arguments_from`, and its answer is kept by `connected_result`: text, and
never a reason for anything.

1. **It waits for the app**, for three quarters of the step's time and no longer than
   45 seconds. Sovra may have started a moment ago, or the network with it.
2. **It reads what the app offers once more.** An app may change a tool without a word.
   The part that keeps the connections takes the new list and decides on it, together
   with what the person allows, whether the call may be made. A changed tool is refused
   here even when nothing knew of the change a second before.
3. **It makes the call** and keeps the answer.

| What came back | The step |
| --- | --- |
| An answer | Done, with the answer as text, at most 64 KB |
| The app says it did not do it | Did not work, with the app's own words in quotes |
| Nothing was sent: no connection, not signed in, paused, not allowed any more | Did not work, with what to do about it. It may be tried again |
| The app wants to ask the person something first | Did not work. Nobody is there |
| It was sent, and no answer came | Sovra cannot tell. A look is tried again; a change asks the person and is never made again by itself |

The runner says how things stand shortly before the step's time is over. After that the
driver stops listening and could only say that nobody knows. **Stop** ends the wait at
once (`give_up`): "did not work" when nothing was sent, "cannot tell" when it was.

A small computer that Sovra set up ([Raspberry Pi](raspberry-pi.md)) belongs to the chat
that paired it, so what it can do is not offered to workflows.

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

### What is kept of runs that are over

One task (`history.rs`) holds the history to two rules. It looks when a driver
starts, when a run ends and when a workflow is deleted, and sleeps in between.
No run waits for it.

- **At most `MAX_RUNS_KEPT` (1,000) runs of a workflow are kept**, trials
  included. Beyond it the ones that started first go. `runs_to_forget` in the
  core is the whole rule. A run in progress is never named by it, and neither
  is one that started today: what a workflow may still do today is counted
  from the runs that are kept. So a workflow can hold more than the limit
  until the day is over, and it is looked at again when its next run ends or
  when Sovra next starts.
- **Nothing is kept of the runs of a deleted workflow.** Those in progress are
  told to stop, end like any stopped run, and go when their end is in the
  journal. One whose journal is damaged can never end and goes at once.

What it does rests on what is certain:

- **Only a workflow that was deleted counts as deleted.**
  `DefinitionSource::deleted_among` names a workflow when a person deleted it.
  One that cannot be found or read is not named, and keeps its history.
- **Nothing is written down about being half-way.** Each run goes in one
  transaction. A driver that starts looks at every workflow, so it finds the
  runs a closed Sovra left and lets go of them. The same look brings a folder
  from before there was a limit within it, and removes the history of
  workflows that were deleted before that did so.
- **A store that fails is asked again**, after `retry_nap`.
- **Each run that goes is told of** with a notice (`RunChange::Forgotten`), so
  a list and a count on a screen are read again.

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
| Every run of a workflow | The same, for each run in progress, waiting ones included | The same. It does not keep the workflow from starting again: turning it off does, and the desk does that |
| Everything | A marker, then the same for every run | The marker is a run in the store |

- **A stop needs no runner and no AI.** It is one journal entry.
- **A stop returns once it is in the journal.** From then on the run starts
  nothing. An action already running is heard out, or given up on at its
  deadline, and the run then ends as stopped.
- **A stop the store does not take holds all the same.** The driver keeps it
  in memory from the moment it is asked for until the run's journal has it,
  and every task the run is given starts with it. So the run starts nothing,
  whatever answers or times come first, and the stop is written down as soon
  as the store works again. Whoever asked is told `StopNotSaved`: "Sovra could
  not write this stop down yet. The run starts nothing more while Sovra is
  open, and Sovra keeps trying to write it down." `report()` lists such runs
  (`stops_not_saved`). Closing Sovra before then forgets the stop.
- **A stop is looked for before every call.** One that arrives while a step is
  being written down is taken before the runner is asked, and the step is then
  known not to have happened.
- **An action that is running when its stop cannot be saved is not heard out.**
  The task ends with the store's fault, as for any entry, and the step reads as
  one nobody can vouch for.
- **A list the store cannot give stops nothing from being stopped.** The driver
  stops the runs it carries itself. For one workflow it says that the store
  failed only when it carries no run of it.
- **While everything is stopped no run goes on**, whatever it is looked at for.
  When that itself could not be written down, whoever asked is told so and the
  driver keeps trying.
- **"Stop everything" is remembered as a run.** The store port keeps runs and
  has no place for a setting. So stopping everything starts a marker run of a
  workflow called `sovra.stop-everything`, a name no person's workflow can
  have, and letting workflows run again ends it. The marker's first entry says
  who stopped everything and where they were, as any run started by hand does.
  Its last ones say who let workflows run again, and from where. While a marker
  run is in progress, every start is refused. A driver that starts and finds one
  stops each run it takes over, which finishes a stop that a crash cut short.
- **Each stop has a name, and only that one is lifted.** The name is the
  marker's run id, made when everything is stopped and the same after a restart.
  `report()` gives the stop that is in force: its name, who did it and from
  where. When everything is stopped again, the newest is in force.
  `resume_everything(stop, by, from)` names the stop it lifts. When that is not
  the one in force it is refused (`AnotherStop`) and nothing starts, so nobody
  lifts a stop they have not seen. Lifting the one in force ends every marker.
- **A marker that cannot be read keeps everything stopped**, and counts as the
  newest. It still has its name, and `from` is then missing, so what is said is
  "Every workflow is stopped. Sovra can no longer read where that was done."
- **A person at this computer can go on without it.** `resume_everything` is
  refused with the reason (`StopNotReadable`, kind `confirm`) and writes
  nothing. A second press, `resume_without_the_record`, leaves the damaged
  marker exactly as it is and starts a second note, a run of
  `sovra.stop-put-aside` whose id is `aside-` and the marker's id. A marker with
  such a note counts no more, and stays in the store for looking at. Other
  markers are then ended as always. The note is written first, so when Sovra
  dies half-way the other markers still hold. Runs that were stopped have
  ended, and nothing starts them again. From a phone both are refused
  (`LiftedOnlyHere`, kind `stopped`).
- **What cannot be read includes a read that failed.** The store says the same
  of an entry it cannot make sense of as of a failing database
  (`WorkflowError::Backend`). Only a store that is not there at all
  (`Unavailable`) is said to be that. A marker that was whole is then put aside
  too, which lifts the stop the person chose to lift.
- **A marker whose row is gone cannot be noticed after a restart.** The Sovra that was told to
  stop holds to it. The next one finds nothing that says so, and workflows run.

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
- Runs beyond the limit go from the first, and none of today, none in
  progress and none of another workflow. A deleted workflow leaves no run
  behind, whether it was over, waiting for an answer, waiting its turn or
  damaged. Killed after two of five runs had gone, the next driver removes the
  other three. A workflow that is only missing keeps its history.
- Run pressed after Stop begins only when the stopped run is over: with a last
  step that takes nearly all its time, one that never answers, one whose end
  the disk lost, a second and a third press on Stop, and Sovra killed on the
  entry that records the waiting start.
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
  that crate. The two are run together in `sovra-app`
  ([Running a workflow from the app](#running-a-workflow-from-the-app)).

## The workflow desk

The desk is where a workflow becomes a saved thing: made, changed, kept in
versions, put to use, turned on and off, deleted. It is wired end to end through
`Command::WorkflowDesk` and `Event::WorkflowDesk`, and tested through
`Client`. The Workflows page and the Workflow pane send those commands
(`crates/sovra-ui/src/workflows_view.rs`, `workflow_panel/pane.rs`). The
helper's chat tools ask the desk from inside Sovra
([Building a workflow in chat](#building-a-workflow-in-chat)). A workflow is
run by [the service that runs
workflows](#running-a-workflow-from-the-app).

| File | Holds |
| --- | --- |
| `crates/sovra-core/src/workflow_desk.rs` | The commands and events, who may change what, when a workflow may be put to use or turned on, the record kept beside a workflow, and what a screen reads. Pure. |
| `crates/sovra-core/src/workflow_desk/agreed.rs` | What a person has not agreed to yet (`NewToAgree`), and the words it is asked in. Pure. |
| `crates/sovra-runtime/src/workflow_desk.rs` | One worker that reads and writes: the artifact, the record, and the history for **Undo**. |

```mermaid
flowchart TD
    P["A person<br/>click, drag, pick"] -- "DeskCommand" --> D
    H["Sovra's helper<br/>HelperRequest"] -- "into_command" --> D
    D["The desk<br/>one command at a time"] --> E["decide<br/>apply_edits, then who and whether it is on"]
    E -- "made" --> S["Save the working copy"]
    S --> C["Changed"]
    E -- "the helper's, on one that is on<br/>and reaches outside Sovra" --> W["Kept as a suggestion<br/>ProposalWaiting"]
    E -- "refused" --> R["Refused<br/>reasons and the fix"]
```

### Where a workflow is kept

A workflow is an artifact of the kind **Workflow** (`ArtifactKind::Workflow`).

- **Its name** is the artifact's id. The workflow's own `id` is the same
  text, and it never changes. Its title is in the workflow and can be changed
  with a `rename` edit; two workflows may share a title, and the list numbers
  the second ("Morning summary (2)"). The bell, a question, a run that is watched
  and the pages of a phone say that name too (`DeskReader::called`). When one is renamed
  or deleted, the others get their names at once.
- **Its content is the working copy**: the whole saved form, `editor`
  included, set out in lines. A workflow close to the largest size Sovra
  reads is saved without the line breaks, because the spacing would take it
  past that size.
- **Its versions are the artifact's versions**, oldest first. A version is
  added when the workflow is put to use (`KeptWhy::TurnedOn`: it was run,
  switched on or made live, or a change went live by itself), when the person
  asks to keep one,
  before an earlier version is brought back over a working copy that no
  version holds, and before the helper changes what a person made. An
  ordinary edit adds none. A version whose text is already kept is not kept
  twice.
- **Deleting** is the artifact's soft delete, after the record says that it
  was deleted. The driver then lets go of the history of its runs
  ([What is kept of runs that are over](#what-is-kept-of-runs-that-are-over)).

On the Artifacts page a workflow is listed under **Workflows** and reads as the
sentences of its steps, with **Open workflow** beside them. One that cannot be
read shows the text it was saved as. It is not run from there, and **Edit** is not offered: the runtime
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
| `on` | Whether the workflow starts by itself. Off until a person turns it on, and never on for a workflow that is run by hand. |
| `on_since` | Since when it starts by itself, while it is on. The times it starts at are counted from here. `None` in a record an earlier Sovra saved; `starts_since` then takes the time in `in_use`. |
| `in_use` | The version a person last agreed to, which is the one runs start with: its hash, its number among the versions, who put it to use (at this computer, or on which phone, by the name the person gave it) and when. It stays after turning off. |
| `home_chat` | The chat it was built in or last run from ([Where a run talks](#where-a-run-talks)). |
| `turned_off` | Where and when it was turned off, while it is off: at this computer, or on which phone. |
| `tried` | The try of the workflow as it is now that counts: one that worked, or else the last that ended ([What the desk remembers of a try](#what-the-desk-remembers-of-a-try)). |
| `test_allowed` | The hash of the workflow the person said yes to a test run of ([The question before a test run](#the-question-before-a-test-run)). It holds for exactly that workflow, and the next yes takes its place. |
| `words_typed` | By step and input, the hash of what the person typed there themselves ([What a person agrees to](#what-a-person-agrees-to)). It is gone when a version is put to use, which is a yes to all of it. |
| `since_version` | Whether the person, the helper or both have changed the working copy since the last version. |
| `phones_since_version` | The paired phones the person changed it from since the last version, or accepted a suggestion on, by the names the person gave them. At most five. |
| `deleted` | Where and when it was deleted. The record stays behind a deleted workflow, and the history of its runs is removed because it says so. The place is missing for one deleted from the Artifacts page. It means nothing on a workflow that is still there. |
| `notes` | For each version the desk kept: its number, when, its hash, who changed the workflow since the version before and from which phones, what it can do that the version before could not (as sentences), and why it was kept. |
| `proposals` | The helper's suggestions that wait: the edits, and when. |
| `shortcuts` | The name it has under `/`, with the title it was made from, and the names it had before, at most 50 ([The name under a slash](#the-name-under-a-slash)). |
| `revision` | Counts saves, so an old copy is never written over a newer one. |

Only an artifact that has a record is a workflow to the desk. A new workflow's
record is written before its artifact, so no workflow exists without its
"off". A Sovra from before kept every workflow that could be run as on. When the
desk reads its workflows it takes that away from one that is run by hand
(`DeskRecord::is_not_on_by_hand`), and its version stays in use.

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
- The record says that a workflow was deleted before the artifact is. The
  worst case is a workflow that is still there and a note that is not
  believed. The other way round, the history of its runs would stay for ever.
- An accepted suggestion is applied before it is taken off the list. If
  Sovra closes in between, the suggestion is found not to fit any more and is
  taken away.

One worker takes commands from one queue, so two changes to a workflow are
made one after the other and never mixed.

### Who may change what

Every change is a list of `Edit` given to `apply_edits` with the built-in
actions. There is no command that carries a whole workflow. Each edit command
says who proposes it (`Proposer`), and `decide` is the whole rule:

| Who | The workflow | The change | What happens |
| --- | --- | --- | --- |
| The person | Any | Accepted, widens nothing | Made at once |
| The person | Any | Accepted, widens something | Made at once. `Changed` carries what it widens |
| The helper | Off, or run by hand | Accepted, widens or not | Made at once. `Changed` carries what it widens |
| The helper | On, and neither it nor what it would become sends or changes anything outside Sovra | Accepted, widens or not | Made at once |
| The helper | On, and it sends or changes something outside Sovra, before the change or after it | Accepted, widens or not | Not made. Kept as a suggestion: `ProposalWaiting` |
| Either | Any | Refused by the checked edits | `Refused`, with the reason and the fix, in the checker's words |

- **A change that was made is not a yes.** Nothing starts a workflow that is
  off or run by hand but a person who presses **Run**, and that press asks about
  what is new to them ([Putting a workflow to use](#putting-a-workflow-to-use)).
- **On one that is on, a change waits whether or not it widens anything**, as
  long as the workflow has a step that sends or changes something outside Sovra
  ([What a person agrees to](#what-a-person-agrees-to)). It starts with nobody
  there, so other words in a message a person already agreed to are the person's
  to read first. A change of a step's label or note alone is no other workflow, and
  never waits.
- **What a person made is kept before the helper changes it**
  (`DeskRecord::keeps_before`). When a person has made or changed the workflow
  since its last version, the helper's change is made only after the workflow
  has been kept as a version (`KeptWhy::BeforeHelper`), and is not made when
  that cannot be saved. The helper's changes after it bring no more versions
  until the person has changed the workflow again. A workflow with nothing in
  it but a name is not kept.
- **What the helper made is said to be the helper's.** The note of the version
  its changes end up in names it. `WorkflowView::helper_built` is true for a
  workflow that was never put to use and that the helper made or changed,
  since its last kept version or in a version kept before.
- **A test run waits for a yes to what it would really do**
  ([The question before a test run](#the-question-before-a-test-run)).

- **A suggestion** is kept with what it would widen and the workflow in
  sentences before and after. Only the person accepts or declines it, with
  **Keep** and **Undo**.
  Accepting makes the change and names the helper as who changed that
  version, and the phone when the person said yes on one. At most three wait
  on one workflow; a fourth is
  refused with a plain reason.
- **A yes to a suggestion is the yes to use it** when the workflow was live as
  it was, or about to be: what is new stood beside **Keep**. It is then the
  version in use at once. When a change was already waiting for **Make it
  live**, more is new than the person was shown there, and it goes on waiting.
- **A suggestion is always worked out against the workflow as it is.** After
  each change the desk tries every waiting suggestion again. One that no
  longer fits is taken away and announced as `ProposalSettled` with
  `NoLongerFits`.
- **What the person accepts is what they were shown.** `AcceptProposal` names
  the workflow the person was reading (`seen`, a hash). When the workflow has
  changed since, nothing is made, the suggestion goes on waiting, and the
  refusal is "This workflow changed while you were reading. Look again."
  (`CHANGED_WHILE_READING`).
- **Only the edits and the time are saved** for a suggestion. What it widens
  is worked out again when it is read.
- **A refusal is an answer, not a fault.** `DeskRefusal` has the reasons, the
  fix, the steps and which edit of the batch failed.

### Undo and redo

Each workflow has an `EditHistory` in the worker's memory. **Undo** gives its
`Reverse` to `apply_reverse`; **Redo** gives the edits to `apply_edits`
again. Both are the person's: a redo that widens is made and says so. The
history is for one run of Sovra. It is never saved, and it is forgotten when
a version is brought back. A change of what a connected app offers, or of what
workflows may do in it, leaves the history as it is: a way back fits only
exactly the workflow it was made for, and what comes of it is checked with the
list of actions as it is then. So a step of an app that may not be used any more
can come back, and the workflow then cannot be run until that is settled.
A change that cannot be saved leaves the history as it was.

### Putting a workflow to use

Runs start with one kept version, the one **in use**: the last one a person
agreed to. Three things put the working copy to use, and all are a person's.
Each names the workflow the person was looking at (`seen`, a hash).

| What | Through | It also |
| --- | --- | --- |
| **Run** | `RunDoor::pressed` ([The commands](#the-commands)) | Starts a run. Notes the chat it was pressed in as `home_chat` |
| **Make it live** | `DeskCommand::PutToUse` | Nothing. It never lets a workflow start by itself that did not before |
| The switch | `DeskCommand::TurnOn` | Lets the workflow start by itself at its time |

`HelperRequest` is everything the helper may ask (`List`, `Open`,
`CreateDraft`, `ApplyEdits`), and none of these is in it.
`DeskCommand::person_only` says the same of every command.

Each is refused, with every reason, unless:

- the workflow has not changed since the person looked at it;
- the checker's report on it has no errors;
- the person has said yes to what is new to them (`agreed`), when anything is;
- for the switch, no suggestion of the helper's is waiting. A suggestion is about
  another workflow than this one, and is no reason not to run this one.

`turn_on_blockers` is the one place the conditions for a switch live. No try is
needed for any of the three.

- **What is new is asked once.** `WorkflowView::new_to_agree` (`NewToAgree`) has
  the sentences and places of
  [what a person agrees to](#what-a-person-agrees-to), against the version in
  use. For a workflow that was never put to use, and for one whose version in
  use cannot be read, it is everything that reaches outside Sovra. It is `None`
  when nothing is new, so a second **Run** asks nothing. A command without
  `agreed` is refused with the same list in `DeskRefusal::new_to_agree`, so no
  screen can leave the question out.
- **Its words are the core's.** `lead()` is "The first time it runs, this will:"
  or "This will now also:", and at the switch "When it starts by itself, this
  will:". `also()` adds "It will do this from now on when it starts by itself,
  too." to a **Run** of a workflow that is on.
  `words()` and `words_of_the_switch()` give all of it.
- **A phone gets all of it or none.** `words_on_a_phone(switch)` is `None` when
  something new had to be left out of a sentence (`NewToAgree::shortened`) or the
  whole question is longer than 2,000 letters. The workflow can then be run or switched
  on only at the computer, and the phone says `TOO_LONG_FOR_A_PHONE`: "What is new
  in it is too long for a phone. Read all of it on your computer first."
- **Edits change only the working copy.** For a workflow that is on, the version
  in use goes on starting. The view then says `changes_not_in_use`, and one of
  two things happens:
  - **Nothing in it is new, and nothing is left to fix**
    (`goes_live_by_itself`): it is put to use by itself, 5 seconds after the
    last change (`SETTLES_AFTER`), as one version however many edits it took.
    When that cannot be saved it is tried again a minute later. The yes it goes
    live by is the one the person gave before, so `in_use` names where that was
    given.
  - **Something is new** (`waits_to_go_live`): it waits for **Make it live**.
- **The times do not move.** `on_since` stays as it is when a version is put to
  use that starts at the same times, by whichever way.
- **Only a workflow that starts by itself has a switch**
  (`WorkflowView::starts_by_itself`). `TurnOn` on one that is run by hand is
  refused with "This workflow runs when you press Run. There is nothing to turn
  on." (`RUNS_WHEN_PRESSED`). One that is on and gets **When I press Run** is off
  once that is put to use.
- **What comes next is one word** (`NextStep`, in `WorkflowView::next` and
  `WorkflowRow::next`): `Finish`, when something is left to fill in or fix, or
  `TurnOn`, when it starts by itself and waits for the switch or for **Make it
  live**. There is none for a workflow that is ready and run by hand. `Try` is
  in the type and is never given, and neither are the `StaysOff` kinds
  `NotTried`, `TryFailed`, `TryEndedEarly` and `CannotTry`.

Turning off needs only the record, so it works for a workflow whose saved file
cannot be read. A workflow that is on is not deleted, from either page, until it
is turned off.

**The version in use is read through the desk**, never from the working copy.
See [Asking the desk from inside Sovra](#asking-the-desk-from-inside-sovra).

### The name under a slash

A workflow that was ever put to use has a shortcut, `/<name>`, and stands on
Skills, on or off. The rules are in `crates/sovra-core/src/skills/workflows.rs`.

- **The desk gives the names** (`workflow_desk/shortcuts.rs`), because it is the
  only writer of the record they are kept in. It looks at the names again when
  something they are made of may have changed: a workflow that was put to use was
  edited, a workflow was put to use, turned on or off or deleted, or the skills'
  names are others. A
  message that only reads looks at none of them. `name_workflows` decides all of it from
  the titles of the versions in use, the names kept, and the names and aliases of
  every skill, the switched-off ones included.
- **A skill wins.** The skills tell the desk their names through a channel, and
  no workflow is named before the skills were read once. `SkillCatalog` checks
  again by itself: a workflow whose name a skill has is not found.
- **A name stays** while the title still makes the same one. An earlier name of a
  workflow that is still there is given to no other workflow. Whoever types it is
  told the new one.
- **A workflow is no `Skill`.** `SkillCatalog::skills`, `find` and `search` never
  return one, so `load_skill`, the guide a model is given and the phone's list of
  skills have none. `resolve`, which the runtime asks about a prompt, refuses the
  name, and `check_scheduled_skill` refuses a schedule that starts with it. In a
  chat that answers WhatsApp or Telegram nothing is a shortcut: the words go to the
  AI as words. Only the window asks `SkillCatalog::workflow_call`, for what a person
  typed there or sent from a paired phone.

The window opens the workflow beside the chat the name was sent in and presses
**Run** there (`crates/sovra-ui/src/workflow_shortcuts.rs`). `WorkflowPane::run`
is the one function behind the button, the card on Skills and the name. All three
run the workflow as it is now (`WorkflowSkill::version`), changes that wait
included, and ask what **Run** asks. The name and the title on Skills are of the
version last put to use, so they do not change while a title is typed. The
service that runs workflows checks everything again.

#### The line in the chat where the name was sent

The run talks in the chat the name was sent in ([Where a run talks](#where-a-run-talks)),
and that chat gets one more line, about how the run itself stands.

- **The window remembers the press.** `submit_workflow` notes the open chat before
  the workflow opens, and gives it to `WorkspaceState::workflow_named_in` with the
  name of the press. `StartAnswered`, or a `Refused` with that press, writes the line
  (`crates/sovra-core/src/workspace/workflow_lines.rs`). A press that was never sent
  writes nothing, because the box or the pane has said why.
- **The line is a workflow's line** (`workflow_chat_line`), with
  `AgUiWidget::WorkflowRun(RunByName)` beside its words: the workflow, the title it
  had, the run, and whether the line is finished. Its id is made from the press, so an
  answer that comes twice writes one line. The title stands in quotes (`in_quotes`),
  and the chat draws the line as plain text, so a title makes no link.
- **`Command::FollowWorkflowRuns` asks for news of its run.** The screen is otherwise
  told only of the newest run of each workflow and the one it watches. The service
  sends `WorkflowEvent::Followed` with a row for each followed run, whenever what the
  row says has changed, until the run has ended; `gone` names those Sovra no longer
  has (`crates/sovra-runtime/src/workflow_runs/followed.rs`). It follows 256 runs at
  most. No person presses this, so it is no `WorkflowCommand` and is never refused.
- **After a restart the same line goes on.** When chats are loaded, the window looks
  for lines that are not finished and follows their runs again.
- **It is nobody's reply.** `last_reply` passes over it, so an answer that is being
  written is never added to it. A line that comes while an answer is being written
  goes in before that answer.
- **A deleted chat gets no line**, and the line is written nowhere else.
- **The window owns this line.** It writes and saves it, and changes it while the
  run goes on. `keep_workflow_lines` leaves it as the window has it, also in a workflow's
  own chat. What the run itself says there is written by the runtime.

### What the desk remembers of a try

A try is not needed for anything: a workflow is run, switched on and made live
without one. How the last try went is still kept beside the workflow, for the
one line the pane says about it.

- **What is kept.** `DeskRecord::tried` is a `Tried`: the hash that was tried,
  when the try ended, whether it worked, that it ended early, or the first
  problem, cut to 300 letters. "Worked" is the core's `trial_result`
  ([What a trial worked out](#what-a-trial-worked-out-and-what-it-could-not-show)).
- **One that worked is enough.** Two tries of one workflow may go at once,
  and are heard of in any order. `DeskRecord::note_try` never lets a try that
  did not work take the place of one of the same hash that did, and between
  two alike it keeps the one that ended last. The other try still says in the
  list of runs how it went.
- **Who writes it.** The service that runs workflows keeps a list of the
  tries it has not told the desk about
  ([Trying a workflow from the app](#trying-a-workflow-from-the-app)). For one
  that ended with a result it tells the desk (`DeskReader::tried`), through
  the desk's own queue. The desk notes it only when the working copy still has
  the hash that was tried, saves the record, and sends
  `DeskEvent::Tried { view }`, which `DeskState` folds like any news of a
  workflow. A try that Sovra ended after a restart, because its copy of the
  workflow was gone, is not told.
- **When it cannot be saved** the desk is told again a few times. Then the
  person hears "Sovra could not save how a test run went beside its workflow. You
  can still see that test run under Past runs."
- **What takes it away.** Any change that makes the workflow another one:
  the record's `tried` is cleared when a change is saved whose hash is not
  the hash that was tried (`DeskRecord::keep_try_only_of`, called where an
  edit, an undo, a redo, an accepted suggestion and a restored version are
  saved). The view also shows a try only when its hash is the working
  copy's (`WorkflowView::tried`).

### Bringing a version back

`RestoreVersion` makes a kept version the working copy. The working copy it
replaces is kept as a version first, unless a version already holds it, so a
restore is taken back by restoring that one. What is in use does not move.

### Finding where a picked folder really is

A step is refused at run time when its folder is reached through a shortcut,
so a screen must store a folder's real location. It asks the desk when a
person picks one:

| | |
| --- | --- |
| Command | `DeskCommand::ResolveFolder { request_id, location }`: a number of the screen's own, and the location the folder picker gave |
| Answer | `DeskEvent::FolderResolved { request_id, folder }`: the same number, and `Ok` with the real location or `Err` with why a workflow cannot use it, in plain words |
| State | `DeskState::folder(request_id)`: the latest answer for that number. At most `MAX_FOLDER_ANSWERS` (8) are kept, the newest |

- **It is a person's command.** `HelperRequest` has no kind for it, so
  nothing that acts for the helper can have Sovra look at a folder.
- **The file port answers.** The desk is handed the same
  `Arc<dyn WorkflowFiles>` the runner of the built-in actions is built with
  ([What the app hands over](#what-the-app-hands-over)) and calls
  `real_folder`. A folder that is not there, is not a folder, cannot be
  looked into or is [one no workflow may be pointed at](#the-file-actions) is
  refused in the port's own words.
  A runtime started without a file port answers "This copy of Sovra cannot
  look at folders."
- **It waits beside the desk's queue, and not for long.** The port blocks,
  so the look-up runs off the async threads, and it does not go through the
  queue: a slow disk holds up no save. After five seconds the answer is
  "Sovra could not find that folder in time. It may be on a disk that is slow
  or not connected. Try again." Four folders are looked at at once, and a
  disk that never answers keeps its place until it does; a fifth request
  meanwhile is told "Sovra is still looking at other folders. Try again in a
  moment."
- **A location longer than 4,096 bytes is not looked at**, and a location is
  never logged.
- **Nothing is changed**, and no workflow is named: the screen puts the real
  location into a step with an ordinary edit afterwards.

### What a screen reads

`DeskState` is folded from the events and sits in `WorkspaceState` as
`workflow_desk`. It holds the list (`WorkflowRow`: id, title, the title as
shown, on, the hash and the **When** of the workflow as it is now, whether it
was ever put to use, how many steps it has and the kinds of its first six
(`glance`), changes not in use, whether they wait for **Make it live**, a
suggestion waiting, what comes next, and why
it cannot be opened when it cannot), one open workflow (`WorkflowView`), the last
refusal, the last thing that could not be saved, and the answers about
picked folders.

`WorkflowView` has the working copy, its hash, the checker's report, the
sentences, the card of what it is allowed to do, the suggestions, whether undo
and redo are possible, the newest 50 versions
and how many older ones there are, the last try
of it as it is now (`tried`), whether the helper built parts of a
workflow that was never put to use (`helper_built`), and what a test run would
really do that the person has not agreed to (`ask_before_try`). On how it stands it says
whether it is on, whether it starts by itself as it is now
(`starts_by_itself`), the version in use and that version in sentences
(`in_use_reads`, or why it cannot be read), whether the working copy is another
one (`changes_not_in_use`), what that widens (`widened_since_on`), what is new to
the person (`new_to_agree`), whether it waits for **Make it live**
(`waits_to_go_live`), why it cannot be turned on, and the chat it talks in
(`home_chat`). The picture is not in
it: a screen calls `board` on the working copy.

The report in a view has one thing more than what `check` finds: the dates a
workflow waits for that are over, or further away than a run may wait
(`workflows/dates.rs`). They depend on the day, so they are worked out each time
a view is built, with `ViewParts::now`. They are warnings, and `check` itself says
the same of a workflow on every day.

### What is not done

- Only the screens send `DeskCommand`. The helper's chat tools ask through
  `DeskReader`, which takes only what a helper may ask.
- A workflow someone shared cannot be kept as your own workflow. Taking one
  in whole needs the review a widening gets, for everything in it.
- The checker's secret rule finds text shaped like a key, a token or a login
  in a web address, and a password after a word that names one. It does not
  find every password ([Passwords in a
  sentence](#passwords-in-a-sentence)).
- Kept versions are never thrown away, and an artifact is saved whole, so a
  workflow with very many versions is written in full on every edit.
- A record that cannot be read leaves its workflow out of the list. The
  artifact stays in Artifacts.

## Asking the desk from inside Sovra

Other parts of the runtime reach the desk through `DeskReader`
(`WorkflowDesk::reader`). Every ask but `catalogue` goes through the desk's
one queue, behind whatever is being saved, and waits for its answer. The
service that runs workflows calls `standing`, `version`, `tried`, `off_among`
and `deleted_among`. What a workflow says finds its chat with `home_chat`
([Where a run talks](#where-a-run-talks)). The helper's chat
tools call `ask`, `read`, `list` and `catalogue`
([Building a workflow in chat](#building-a-workflow-in-chat)). What starts
workflows [at their time](#starting-at-a-set-time) calls `which_are_on`,
`turned_on_or_off` and `standing`.

| Method | Gives back |
| --- | --- |
| `ask(HelperRequest)` | `HelperAnswer`: the list, the workflow as it now is, the change that was made with what it widens, "waiting for the person" with the suggestion's name, the refusal with its reasons and fix, or a failure in plain words. The screens are sent a change that was made and a suggestion that waits, as for any command. **A refusal or a failure is the asker's alone** |
| `read(id)` | `HelperAnswer`: `Opened` with the workflow as it is now, or a refusal or failure. **The screens are sent nothing** |
| `list()` | `HelperAnswer`: `Listed` with every workflow as a row, or a failure. **The screens are sent nothing** |
| `catalogue()` | The list of actions the desk decides with, as an `Arc`. Read at once, with no wait |
| `standing(id)` | `WorkflowStanding`: the working copy's title, whether the workflow is on (`on`) and since when (`on_since`), where it was turned off, the version in use, and `home_chat` |
| `version(id, hash)` | The kept version with that hash, the newest first |
| `home_chat(id)` | The chat the workflow was built in or last run from, from the desk's record alone |
| `off_among(ids)` | Those a person turned off, each with where and when. A workflow that is run by hand is never among them |
| `which_are_on()` | The id of every workflow that is on, from the desk's records alone. What each one is, `standing` says one at a time, so that many of them never keep a person's command waiting |
| `turned_on_or_off()` | Waits until a workflow is turned on or off, put to use as another version, or deleted, and gives back which. It has one listener |

- **`ask` takes a `HelperRequest` and nothing else**, so code that acts for
  the helper still has no way to turn a workflow on, accept a suggestion,
  restore or delete.
- **A helper's refusal is the helper's.** What was asked through `ask` and
  refused, or could not be read or saved, is handed to the asker and is not
  sent to the screens. It changed nothing a screen shows, and a person who
  did not ask must not be shown a refusal as if it were theirs. This is done
  where events are sent, so a phone or any other reader of events is kept
  from it without a rule of its own. `DeskState` also passes over a `Refused`
  whose `refusal.by` is the helper, for a helper's command that arrives some
  other way; only tests send one.
- **The helper reads quietly.** `Opened` tells a screen "this is the
  workflow that is open", so `ask(Open)` from the helper would change what
  the person is looking at. Code that acts for the helper reads with `read`
  and `list`. `ask(Open)` and `ask(List)` stay for an asker that wants the
  screens told. Only a read can be quiet: a change always tells the screens.
- **One list of actions.** `catalogue()` hands out the list the desk decides
  with, kept beside the desk and replaced when the desk takes up a new one.
  That happens as soon as `LiveActions` changes. The desk then looks again at
  each workflow that uses a connected app or has a suggestion waiting, and sends
  the screens `DeskEvent::CheckedAgain` with how it stands: a workflow whose app
  was paused says so while it is open.
  Whatever describes the actions to a model, or checks a change before
  sending it, reads it there and does not call `builtin_actions()` itself.
- **The helper's requests are numbered apart.** A screen numbers its
  `CreateDraft` requests from zero and knows its answer by the number. The
  helper's carry `HELPER_REQUEST_MARK`, the top bit:
  `HelperRequest::into_command` sets it whatever number it was given
  (`helper_request_id`), and `is_helper_request` reads it. `DeskState` takes
  `Created` as the answer to the person's request, and opens the new
  workflow, only when it is by the person under an unmarked number. A draft
  the helper made joins the list and leaves what is open alone. A refusal or
  failure under a marked number is not shown as the person's.
- **The version in use is checked, never guessed.** `version_in_use` reads
  the kept version the record names and compares its hash with the one that
  was put to use. A version that is missing, cannot be read or is another
  text is an error in plain words ("…so Sovra will not run it. Turn it on
  again."). The working copy is never handed out in its place.
- **`DeskDefinitions` is the driver's `DefinitionSource`.** It finds a version
  by hash among the kept versions, so a run that started before a newer version
  was put to use still finds its own. A version never changes once kept, so the
  last 64 asked for stay at hand. It says a workflow was deleted
  (`deleted_among`) when the workflow is no longer there and its record says
  so. A workflow with no record, or one that cannot be read, is not named.

### A person's own doors

`DeskReader` is what the helper's tools hold. It reads, and it asks what a
helper may ask. Two doors beside it take what a person did, and a reader neither
holds one nor gives one away.

- **`PersonDesk`** (`WorkflowDesk::person()`) is for a person who is not at a
  screen of this window, on a paired phone. Its
  `carry_out(DeskCommand) -> DeskEvent` does what the person asked, turning on
  and off included, and hands the
  answer back. The screens are told of what it changed, as of any change, and
  not of a refusal, because nobody there asked.
- **`RunDoor`** (`WorkflowDesk::run_door()`) is for the service that runs
  workflows. It takes one press of **Run** (`PressedRun`) and nothing else, puts
  what the person was looking at to use, and says how the workflow then stands.
  So what runs workflows cannot switch one on, accept a change or delete.

A test reads the code of the desk, the helper's tools and
the service and fails when one of them could reach a door that is not its own.

## Building a workflow in chat

Sovra's own helper builds a workflow with a person from an ordinary chat,
through six tools. It never writes a workflow file. It lists, reads, shows a
plan and proposes edits. When the person's own message asks for a workflow, the
first change Sovra takes makes it, at once and without a plan
([Built at once](#built-at-once)). A plan on a card comes first when an app has to
be connected, when nobody asked for a workflow, and when the person wants to see
one; then Sovra makes the workflow when the person presses **Build it**. The desk
makes each change, refuses it with a reason and a fix, or keeps it for the person.

There is no tool, and no other way, for the helper to run a workflow, turn one
on, approve its own plan, accept its own change, undo, redo, restore or delete
anything.

```mermaid
flowchart LR
    M["The helper's model<br/>calls a tool"] --> T["A tool in sovra-adk<br/>reads the call strictly"]
    T -- "BuilderRequest" --> P["The port<br/>of one chat"]
    P -- "nobody asked, places" --> R["Refused<br/>before the desk is asked"]
    P -- "HelperRequest" --> D["The workflow desk<br/>decides"]
    D --> A["Applied, refused,<br/>or waiting for the person"]
    A --> T
```

| File | Holds |
| --- | --- |
| `crates/sovra-core/src/workflow_builder.rs` | The port (`WorkflowBuilder`), everything the helper may ask (`BuilderRequest`) and what it is told (`BuilderAnswer`), and the bounds. Pure. |
| `crates/sovra-core/src/workflow_builder/talk.rs` | Which messages of a chat ask for a workflow (`asks_to_make`), accept Sovra's own offer of one (`offered`), or are there to plan one, read from the saved chat. Pure. |
| `crates/sovra-core/src/workflow_builder/regular.rs` | Repeating plain-chat requests that a workflow handles by itself (`is_for_a_workflow`) and whether the helper may build directly on an ordinary turn (`MayMake`). Pure. |
| `crates/sovra-core/src/workflow_builder/plan.rs` | The plan, its approval and the person's own request (`Planning`), the command and event, the card, and what the helper is told before a turn (`TurnFacts`). Pure. |
| `crates/sovra-core/src/workflow_builder/watching.rs` | What the pane says while a workflow is built, and what Sovra says of one that was made or changed (`built_words`, `waiting_words`). Pure. |
| `crates/sovra-core/src/workflow_builder/guide.rs` | What a workflow can be built from, written out from the catalogue and the types (`guide`). |
| `crates/sovra-core/src/workflow_builder/easy.rs` | The easy form: what a call of `workflow_edit` holds (`ChangeAsked`), the edits it means (`edits_asked`), a workflow written that way (`EasyWorkflow`), its short guide (`easy_guide`) and its schema (`easy_step_schema`). Pure. |
| `crates/sovra-core/src/workflow_builder/easy/apps.rs` | The short names of what connected apps can do (`AppNames`), and what the helper is told of them (`app_guides`, `apps_in_words`). Pure. |
| `crates/sovra-core/src/workflow_builder/easy/ask_first.rs` | The question Sovra puts before a step that needs one (`ask_first`). Pure. |
| `crates/sovra-core/src/workflow_builder/easy/left_out.rs` and `ways.rs` | What a call leaves out of the person's own words, said once (`left_out`). Pure. |
| `crates/sovra-core/src/workflow_builder/needs.rs` | What a plan or a message needs of the person's apps, and how far each is (`Needs`). Pure. |
| `crates/sovra-core/src/workflow_builder/apps_in_chat.rs` | Which message of a chat shows that without a plan (`AppsInChat`). Pure. |
| `crates/sovra-core/src/workflow_builder/parse.rs` | Reading edits written in the saved form (`parse_edits`), and refusing a place the helper made up (`place_faults`). |
| `crates/sovra-core/src/workflow_builder/reading.rs` | One workflow, and the list, as the helper reads them (`reading`, `listing`). |
| `crates/sovra-core/src/workflows/edit/calls.rs` | Tracks which approved calls stay covered where they stand (branches, gates, duplicates) when a workflow changes. Pure. |
| `crates/sovra-adk/src/workflows.rs` | The six tools (only offered when the turn may use them: `workflow_plan` when a plan may be shown, `workflow_create` when one is approved), their descriptions, and the advice added to the helper's instruction. |
| `crates/sovra-runtime/src/workflow_builder.rs` | The port over `DeskReader`: which chat a call is in, what the person approved there, and who is given the tools. |
| `crates/sovra-runtime/src/held_words.rs` | Holds the text of a workflow-first attempt until it is known whether a workflow was made or the turn falls back to an ordinary reply. |
| `crates/sovra-ui/src/workflow_plan_card.rs` | The card in the chat. |
| `crates/sovra-ui/src/workflow_needs.rs` | The lines for the apps, on that card and under a chat. |

### The tools

A tool's name is for the model. A person reads plain words for each in the
step list under a reply ("Planning a workflow", "Changing a workflow").

A call that `failed` is a step that did not work, in that list and in the line
above it, because the helper may say that it did. One that was `refused` is shown
as going on: the helper is expected to put it right. It becomes a step that did
not work when the reply ends and no later call of that tool went through
(`WorkActivity::turned_down`). The tool call itself counts as answered, so the tool
is not switched off after three refusals.
Only these six tools are read that way: a connected service may mean something
else by the same word.

| Tool | Takes | Answers |
| --- | --- | --- |
| `workflow_list` | `find`, if wanted | Each workflow's id and name, whether it is on, whether it is ready to be used as it is, and whether a change waits for the person |
| `workflow_actions` | `find`, and `form` if wanted | How a step is written, with examples, and one line for each action a person may pick: what it takes and what it gives back. The connected apps by name, and with `find` what in them fits it. With `"form": "saved"`, every saved form instead |
| `workflow_read` | `workflow`, and `step`, `skip` or `form` if wanted | The steps as the numbered sentences a person sees, the same steps in the easy form (with `"form": "saved"`, the saved form), what is still blank, every finding of the checker with its step, how it stands (one that is run by hand is never called on or off), and what waits for the person |
| `workflow_plan` | `lines`, and `assumptions` if wanted | That the plan is noted, and the card the chat shows |
| `workflow_create` | `name`, and `description` if wanted | The new, empty draft, read as `workflow_read` reads it, with the approved plan under `quoted` |
| `workflow_edit` | `workflow`, and any of `name`, `when`, `steps` (with `after` or `before`) and `edits` | One of `applied`, `refused` or `waiting_for_person` |

Where a chat has one workflow that can be meant, `workflow` may be left out: the
one whose own chat it is, the one open beside the chat, or the one made from its
plan. With several of them, a call that names none is refused.

`workflow_edit` answers in exactly one of three ways, and reports what the
desk decided without judging it:

- **`applied`**: the new sentences with the id of each step, what is still blank,
  the findings, what to do next, and
  `newly_lets_it`: what the change lets the workflow do that it could not do
  before, in the desk's words. It is given even when the change was made at
  once.
- **`refused`**: the reason and the fix in the engine's own words, and
  `which_edit`, counted from 1. A mistake in the easy form is answered with the
  right way under `write`, holding what was right in the call.
- **`waiting_for_person`**: the workflow is on and does something outside Sovra,
  so the change was not made. It is in front of the person, with **Keep** and
  **Undo**. The helper is told not to send it again. Sending it
  again only adds another suggestion, up to the three that may wait, and
  never makes the change.

### The easy form

A model that runs on a person's own computer could not write the saved form:
nearly every edit was refused, and a build ended after 22 minutes with one step.
So the helper writes a workflow in a flat form that reads like the plan:

```json
{
  "name": "Count my invoices",
  "when": "every weekday at 9:00",
  "steps": [
    {"do": "files.list", "id": "list", "folder": "/home/sam/invoices"},
    {"ask": "There are {list.count} files. Is that right?"},
    {"if": "{list.count}", "is_more_than": 10, "then": [
      {"do": "notify.show", "title": "Invoices", "text": "{list.count} are waiting"}
    ], "otherwise": [{"stop": "There is little to do."}]}
  ]
}
```

- **It is another way to write the same edits, and nothing more.** `edits_asked`
  turns a call into `Vec<Edit>`. Those go through `place_faults`, the checked
  edits, the look for what a change widens and the limits, like edits in the saved
  form. It can say nothing the saved form cannot. The saved form is still taken.
- **One call can hold a whole workflow.** All of a call is made, or nothing.
- **`{list.count}` is an earlier result.** A text that is only that is the result
  itself. A name in braces that is no earlier result is refused with the ones there
  are, and `{{` is a plain brace. Only what the helper writes in this call is read for
  braces. A result that holds braces stays text.
- **A place is never an earlier result.** The examples a model is shown have a folder in
  `/home/somebody`, because it writes what it sees written. That folder is never taken, so
  one that was copied never gets into a workflow.
- **A folder that is not named in full is settled by what the person told**
  (`easy/places.rs`, `On::told`): their messages in this chat and the plan they approved.
  When they wrote one location that ends in the name the step has, it is that one. When
  they gave none, Sovra leaves the blank itself, with the name they used in the question:
  *Which folder is "Invoices"?* A question to the person that was only there to be told
  the folder becomes the words of the blank. A step that has a folder keeps it, unless
  the person named another. In every other case the call is refused, with a blank to send
  instead. A small AI that was only refused wrote the folder of the example again and
  again.
- **What is certain is taken**: a number as text, `action` for `do`, inputs inside
  `inputs`, one step where a list belongs, a call inside a text or under the tool's
  name. What is not certain is refused, above all a place, or a part that nobody
  reads.
- **Brackets that are mixed up are put right where that is certain**
  (`tool_calls.rs`, `closed_where_it_belongs`). After an If a small AI writes `]}}]}` for
  `]}]}}`, and all else in the call is right. When nothing more follows, everything is
  closed there. When `"when"` follows, it can only stand beside `"steps"`. When another
  step follows, it could belong to more than one list, so the call is not read.
- **A question can hold what comes after a yes and after a no**:
  `{"ask": "Are you okay?", "yes": [{"do": "chat.say", "text": "Good."}], "no": […]}`.
  It is saved as a choice of exactly **Yes** and **No**, with an If that looks for Yes
  right after it (`Fork`). `"answer": "text"` asks for the person's own words, and is
  saved as a form with one field; steps under its `yes` simply come next.
- **A plain question still ends the run on a no.**
- **An If that only asks for the yes once more is left out** (`goes_on_after`), when
  the person's words named no ways. A no
  ends a workflow by itself, so what stands under such an If right after a yes-or-no
  question simply comes next. A yes that is looked for in a number is that answer too,
  because a number holds no text. So is "correct" there, after "Is this correct?". An If
  that asks for the no, or for both, makes the question before it one with two ways, and
  so does one for the yes when the person said "if yes" or "if no".
- **So is a second If for the no** (`never_comes`), when it asks the same and only stops.
  The no has ended the workflow by then.
- **What a call leaves out of the person's words is said once** (`left_out`). "Ask if I'm
  okay, then if yes say good, ask why" comes back from a small AI as a straight list, with
  "Why?" to be answered with yes or no. Every step is right by itself, so the checker has
  nothing to say. Sovra looks for five things: a question that only words answer and that
  takes a yes or a no, a yes or a no the person named and nothing follows, what they want
  done after a no, a start time nobody spoke of, and something the AI writes that nobody
  sees. The call is refused with the one that would have it, ready to copy. That happens
  once for each in a turn, and only when Sovra would take the call it shows. What the
  helper sends after that is what it means.
- **A question that also names `chat.say` is a question,** when there is no `"text"` to
  say: `{"do":"chat.say","ask":"Is that right?"}`. Sovra refused it as two things at once.
  With a text it still does, because nothing says which comes first.
- **A step that says when it is done is an If around it** (`with_its_condition`):
  `{"do": "chat.say", "text": "Milk.", "if": "{read.text}", "contains": "milk"}`. With
  steps of its own beside that, it is refused as two things at once.
- **The question before a step that needs one is put there by Sovra** (`ask_first`). The
  rules of the engine refuse a step that cannot be undone, and one that hands a connected
  app what came from somewhere else, unless a yes-or-no question stands directly before
  it ([What is refused](#what-is-refused-and-what-is-only-unfinished)). There is one right
  place, so the change is made with the question in it, for Sovra's own actions and for
  those of an app alike. A question that a change would take away stays. One that goes on
  without an answer is made to stop. The answer names each (`BuilderAnswer::Applied`,
  `asked_first`), so the helper adds no second one. Edits in the saved form get it too. It
  never makes a workflow do more, and the desk still checks the whole change.
- **A change of a workflow that is there** is `{"change": "list", "folder": "…"}`,
  `{"remove": "ask"}` or `{"move": "ask", "before": "tell"}` in `edits`.
- **Steps that are there already are not added twice.** `steps` that hold a copy of a
  step of the workflow, or only its name, are read as the steps it is to have: with an
  edit for each that is new, different or somewhere else. One that is left out is taken
  out only when the helper was told so for this turn (`On::steps_are_all`) and the call
  says nothing new of the name or the start. Otherwise the call is refused. When every
  step is as it was, the answer says that they are all there.
- **At most two mistakes are named at once**, each with the place ("Step 2, in
  "then"") and a step to copy. An If that looks at a step with a mistake of its own is
  not named as well. What is shown can be sent as it is: a result is only offered for a
  question that can be asked of it.
- **It is generated too.** The names and lines of the actions, and the schema of a
  step, come from the catalogue. A test writes workflows of every kind in the easy
  form, reads them back and compares the edits. Another sends the schema through the
  adapter of each AI service.
- **What it costs.** The guide is about 2,900 letters for the actions there are. In
  the saved form it is several times as long.

A call is read strictly:

- **A tool takes only its own parts.** Anything else is refused by name:
  "workflow_edit does not take "turn_on"".
- **Edits in the saved form are read by the edits' own readers**, which refuse an unknown kind
  and an unknown part. A failure is turned into a sentence that names the
  edit and the part, with the saved form of that kind of edit beside it:
  "Edit 1 (remove_step) has a part Sovra does not know: "force"." No answer is
  a reader's own message alone.
- **A change is bounded** before anything is read into it: at most
  `MAX_EDITS_PER_CHANGE` edits, and `MAX_EDITS_BYTES` as written.

### The person's apps in chat

A connected app adds actions to the catalogue. Everything here is worked out from that
list and from the connections as they are at that moment (`ServicesNow`).

- **What is needed is never saved as a fact.** The card keeps the names of the apps the
  person said (`PlanCard::apps`). `Needs::of_plan` looks them up again, with those the
  lines of the plan name, each time a connection changes. A name is looked up in Sovra's
  own list (`mcp/directory.rs`), among the person's connections, and in a list of known
  apps without a checked address. A name nobody knows, and an address in a plan, is no app.
- **One rule holds Build it back** (`Needs::why_it_waits`). The card reads it for its
  button. `ChatBuilders::answer` reads it before it takes the press, whoever sent it.
- **The helper is told how far they are** (`Needs::for_the_helper`), with what is true of
  this chat and not among the instructions. It plans with an app that is not there yet,
  and writes no step in it.
- **Only what this is about is described.** `app_guides` takes the connections the plan or
  the message names, and those the open workflow uses: at most 3 apps, with 6 look-ups and
  3 changes each, and at most 12 more by their names only. `workflow_actions` with `find`
  looks through all of them. So a service with 40 tools costs no more than one with ten.
- **What a service says is quoted and cut.** One piece of at most 100 letters goes under
  `says`, with a note that these are the app's words. Its name, its description and its
  parts reach a model only inside a line of JSON, never as a sentence of Sovra's.
- **Short names.** `connected.svc-1a2b.notion-search` is `notion.search` to the helper
  (`AppNames`). A short name stands for one tool of one connected service, or for none: two
  connections of one app are `notion_1` and `notion_2`, and two tools that would read alike
  keep their whole names. Sovra's own names come first. One that is not clear is refused
  with the names that are. What is saved is always the whole name.

### A turn for a workflow has these tools and no others

A local model that was told to plan "count the files in this folder", and not to
do it, ran `ls` and answered. So on such a turn the other tools are not there.

- **A message that asks for a new workflow has three** (`Given::ToMakeOne`):
  `workflow_actions`, `workflow_read` and `workflow_edit`. The first change Sovra takes
  makes the workflow, so there is nothing to plan. In place of the general advice the
  helper is given what the person asked for, in their own words, and how steps are
  written.
- **The message that Build it or Carry on sends has the same three**
  (`Given::ToFillOne`). The
  plan is approved and the draft is there. The helper is given the plan, the draft, and
  how steps are written.
- **A message about the workflow that is open** has the same three
  (`Given::ToChangeOne`), with that workflow in front of the helper. One of up to about
  ten steps is written again as it is to be, because a small AI copies what it sees and
  changes it on the way. Of a longer one only the changes are asked for, and one that is
  too long to send is read first. Steps that come back under new names, in a list that is
  no shorter, are taken for the steps they are copies of. Such a list begins as the
  workflow does. Where it was asked for as all of the steps and holds each one there is,
  a new step may also stand in front. A list that leaves a step out, or turns one into a step that does something else, is
  refused once in a reply (`ChatPort::is_forgotten`), because a small AI forgets a step
  as easily as it takes one out, and puts a chat message where a notification was only
  to go. The refusal (`Refused::for_gone`) names the step, quotes the person's own
  message, and holds the call that would be right for the AI to copy: the one that makes
  the call's other changes and leaves every step, or, when it had none, the one that takes
  only that step out. Shown both, a small AI sent them as one. The same list a second time
  is made, and a list that does nothing else takes
  the step out at once. The answer says what is gone (`quoted.taken_out`), so that the
  person is told.
- **What was undone is said** (`NamedWorkflow::undone`). While there is something to redo,
  the helper reads that the person took the last change back, and it is not given what the
  chat said before (`ConversationContext::without_what_was_said`). That still reads as if
  they wanted the change, and a small AI made it again with their next wish. It has the
  workflow as it is now, so nothing it needs is lost but what an "it" in the message
  stands for, and then it asks.
- **Nothing is there twice unless the person was asked** (`workflow_builder/unasked.rs`,
  `steps_twice`). A change of the helper's that adds a step with the same action, words
  and settings as one that is there and stays is refused, and the helper is sent to ask.
  What a step is called does not count. The same step is taken in the reply to the
  person's very next message, and in no later one (`ChatPort::is_there_already`). Which
  message that is, Sovra counts itself: the helper cannot say that it has asked. A
  **Wait** and a **Stop** are left out, because they do nothing by themselves. A step
  that the person adds by hand is never asked about.
- **Which turns.** `TurnFacts::only_workflows`: the message is there to plan a
  workflow (`plans`), or asks for one that is made at once (`makes`), it is the one
  **Build it** or **Carry on** sends
  (`build_now`), or it was written with the mark on that says which workflow it is about
  (`changes`). A message that only sounds like a workflow is an ordinary turn.
- **What is there to plan or to make** (`workflow_builder/talk.rs`, pure). A message is
  about a new workflow by itself when it uses the shortcut, begins with "Change the
  plan:" or holds
  what **Ask for it again** writes. Any other words are, while the chat is
  still to have one: the turn before was there for it, and ended
  with neither a plan nor a build. So the answer to "Which folder?" is such a turn,
  and the answer after it. Which of these are made at once, and which get a plan, is
  under [Built at once](#built-at-once).
- **When it is over.** A plan is on a card. A workflow was made or changed: the saved
  step list says so, and a step that was turned down did neither. The person called
  another skill, or somebody else replied. A change is also over once the plan it was
  about is declined, approved or built. A chat of its own has nothing before it.
- **Read from the saved chat.** `ConversationContext::before_current_turn` works it out
  from the messages and carries it with the message (`open_ask`). Nothing else keeps
  it, so it is the same after a restart. The model is not sent it.
- **What it is told.** What the turn is to end with, and one sentence for a person who
  no longer wants a workflow: that this chat is making one, and that a new chat leaves
  it, or **Not now** where a plan to change is on its card.
- **Which AI.** A few easy words would send an answer to the AI for easy questions. It
  is judged with what the person wrote since they asked, and a change with the plan
  (`WorkflowTurn::judged_by`).
- **Where it holds.** `with_workflow_builder` notes it on the harness (`Given`).
  `AdkHarness::assemble` carries it out. Every `with_…` ends there, so a tool the
  runtime adds later is left out too, with the specialists and web search. The
  parts of the instruction about them are left out as well, and passages from
  indexed folders are not added.
- **What still reaches the model.** The person's standing instruction, the
  earlier chat, saved details, the date and the description of the chat's project.
- **What stays and what changes are told apart** (`TurnFacts::told`). An AI goes on from
  what it has read, up to the first difference. So what a kind of turn is there for stands
  in the instruction and reads the same in every chat: the task, and how steps are
  written. The plan, the workflow as it is and which one is meant are new on each message.
  They go into the one note that holds everything of that kind (`FactsNote`,
  `admission::lead`), marked as text to read and not to obey. Only the helper that talks
  to the person is told them, and no specialist.
- **How a step looks is not sent where there is only a plan to make**
  (`TurnFacts::ends_with_a_plan`). It is most of what the six tools say of themselves. A
  helper that changes a workflow after all asks for it with `workflow_actions`.
- **Sovra says itself what was made** (`SaidBySovra`). A small AI says that a workflow
  does what was asked, whatever is in it. So the words come from the steps that are saved
  (`built_words`): what the workflow does, what is left for the person to choose, what a
  change took out, and what is still wrong. For one that starts by itself they add "It is
  off until you turn it on." or "This is not live yet. Press Make it live to use it." One
  that is run by hand is called neither on nor off. A change that waits has words of its
  own (`waiting_words`): "This change waits for you, and nothing is changed yet." and
  what the workflow does once the person presses **Keep**. After a change the AI may
  still call once more, or ask what only the person can decide. Of what it writes, only
  such a question is shown.
- **The reply ends there where nothing is left to do.** A plan is on its card, a change
  waits, or one call put everything into the empty workflow, with nothing to mend and
  nothing to compare (`BuilderAnswer::Applied::filled`). The AI is not asked again. The
  words are English, so Sovra speaks for itself only while the person has replies in
  English. In any other language the AI says it.
- **What a turn that plans is told** (`TurnFacts::task`). What a workflow can do stands
  in front of the helper, in plain words made from the catalogue (`EasyGuide::can_do`),
  with what its reply is to be and one example of it. It is not told to look anything
  up first: a small AI then reads the answer out to the person and never plans. The
  general advice is left out on this turn and on the one that fills a workflow
  (`TurnFacts::say_it_all`).
- **Plain words that are certain** (`asks_in_plain_words`). "Every Monday at nine, count
  the files in my Invoices folder" makes a workflow, as `/workflows` with the same words
  does. The words have to say when, give an order and name files, or ask for a workflow to
  be made. Not beside an open workflow, and not while a plan waits: then the words may be
  for that. Everything else is an ordinary message, and the AI decides. The 30B model that
  could choose offered to turn an older workflow on.
- **Asked once more.** When the reply neither makes the call its turn is there for nor
  asks the person anything, Sovra asks the model once more, and shows nothing of the
  first reply (`AskedAgain`). That is `workflow_plan` for a plan, and `workflow_edit` for
  a request that has made no workflow yet and for a draft with no steps yet. The same goes
  for a call that was refused and then left
  at that, and for an answer the AI's own service could not read. It happens once in a
  turn. A question counts only when it is all the reply says (`only_asks`): "There are
  12 files. Is that right?" was never looked up. Nothing is planned, approved or built
  by this. A second reply that holds no words for a person is replaced with a sentence. So
  is one in words after a first that was a part of a call for a change: nothing was
  changed, whatever it says. Only a reply that is nothing but a question is kept.
- **Asked for the rest** (`AskedAgain::ask_for_the_rest`). When a build may fall short of
  its plan, the answer to the call says so (`look_again`). A reply in words after that is
  asked once more for the missing steps, and stays the reply unless a call comes. The
  30B model made the step that counts and wrote "it will let you know how many there
  are", which no step did. The plan is compared at most twice in a turn, the second time
  only when no step was added after the first.
- **What came out of an example goes** (`Plan::without_examples`). The examples hold
  "Every day at 8:00, start by itself" and a folder in `/home/somebody`. A small AI put
  both on plans they had no place on. An assumption with that folder is dropped, and a
  line keeps the folder's name alone. The start is dropped when nothing the person wrote
  could mean it. In a step, the ending of the examples (".pdf") is left out when the
  person wrote nothing of it, unless the step had it already.
- **A step that comes alone** (`Wanted::a_step_alone`). Asked to put a question before the
  notification, a small AI wrote the question and nothing around it. Told only that this is
  no call, it said that the change is made. Sovra now asks for every step in order, with
  this one in its place. That holds for a workflow short enough to be written again, and
  for a message without a question mark. The text is the best of four that were tried on
  replies of qwen2.5-coder 7B: 7 of 10 were put right. Naming only the place put most steps
  in the wrong one. Showing the call in the instruction itself cost another change its steps.
- **A change that was only claimed** (`Wanted::may_claim`). With replies like "The
  workflow now starts at nine" before it in the chat, an AI on the person's computer
  answers the next change with one more of them, and calls nothing. So where a message
  with the mark on holds no question mark and brought no call, Sovra sends the same
  request once more without the conversation (`admission::without_conversation`). The
  question the helper asked last stays, because the message may be the answer to it. A
  call that comes then is taken. Of two replies in words the second counts for a small AI,
  because it does not see what it claimed before, and the first for a larger one. A large
  AI of a provider is believed (`Claims::of`): none was seen to do this, and each request
  costs money.
- **Compared with the plan once.** After the first change on the turn that builds a plan,
  Sovra counts (`ComparePlan`): fewer steps than lines, or a step that reads something no
  other step uses. The answer then holds the lines of the plan and asks the helper to add
  what is missing in the same reply. Nobody can tell from outside whether a step does what a
  line says, so this is a question and refuses nothing. It is asked once in a turn. A
  workflow that still falls far short is told to the person (`FallsShort`).
- **A call that is not quite one.** All tools of such a turn check the whole of a call
  before they do anything, so its text is read more forgivingly
  (`split_loose_tool_call`): a call without its last braces, one with more written after
  it, one that is only what goes into the call, one with the name of the workflow where the
  name of the tool goes, and one that is the whole workflow in the
  form Sovra told it in (`written_out`). A name with no space in it that is no tool here
  is another tool, and is not read. It has to be the end the model gave
  it: a reply that ran out of room is not read so. A reply that goes on past 24,000
  letters is stopped, and one that writes the same 400 for the third time.
- **An end without a plan or a workflow.** When a turn that plans ends well with no plan,
  no workflow
  made or changed and no question mark in the reply, `stream_content` adds the line of
  `note_without_a_plan` to it, as it adds the list of sources elsewhere. A turn that was
  there to make a workflow and made none gets the line of `note_without_a_workflow`. A
  reply that broke off has a note of its own.
- **When it fails, the turn ends.** The harness without the workflow tools has all
  the others, so it is never used in their place.

### What a workflow can be built from cannot drift

`workflow_actions` is generated, never written out by hand. With `"form": "saved"`:

- **Every saved form is a real value, serialised.** A step, an edit, an
  input and a start time are built as values of their own types and saved as
  Sovra saves them.
- **Every action comes from the catalogue** the checker uses, with the
  picker's title and description: its inputs with label, help, kind, whether
  it is required, what the text must be and whether it is a place; what it
  gives back; whether it only reads, can be repeated, can be put back or
  cannot be undone; and the calls that are stricter than that.
- **The words beside a kind come from a `match` with no catch-all arm**, so a
  new kind of step or edit does not compile until it is described.
- **A test asks each type's own reader which kinds it reads** and fails when
  the guide names another set. The reader is handed a kind that does not
  exist and lists the ones that do. So a kind that exists and is not
  described fails the test, and so does one that is described and gone.
  Another test reads every saved form in the guide back and saves it again.

### Who is given the tools

- **Only Sovra's own helper**: the one that talks to the person. The tools
  sit on it and nowhere else. A specialist is equipped only with its own
  provider's tools, and a team member is handed only the readers
  `shared_knowledge_tools` names.
- **Only in the person's own chat**, on this computer or a paired phone.
  They follow `save_artifact` to the same place in the runtime (the tools
  given for a private chat) and are narrower than it: a task that runs by
  itself has nobody to show a plan to, and a chat that answers WhatsApp or
  Telegram is not where a workflow is built, so neither has them. A message
  from someone else gets no tools at all. A workflow's own chat has them like
  any other. A chat that has files attached is answered on the files path,
  which has neither `save_artifact` nor these, except for two messages that
  need them: one that asks for a workflow by its shortcut, and the one an
  approved plan sends (`ChatBuilders::takes`). The window starts a new chat for
  the first, so that what is written next about the plan has them too.
- **Only while the built-in Automate a task skill (`workflows`) is on.** A
  skill someone wrote under that name is not the switch.
- **Only a model that can call tools.** When a workflow is asked for, one that cannot is
  not asked at all: the person is told to choose another AI.

The advice on how to use the tools is added to the helper's instruction only
while it has them.

### Which workflow a message is about

The person decides, at the message box (`workflow_panel/about.rs`). While a workflow is
open beside the chat, the mark **About "…"** is on, and a cross takes it off. Nothing is
read out of the words, and the model is not asked. With every tool of an ordinary turn in
front of it, a local AI that was told "also list the files in …" listed them, or planned a
second workflow.

- The window says which workflow it is, while the mark is on
  (`WorkspaceState::workflow_beside`), and the message carries it
  (`ConversationContext::beside_workflow`).
- The mark is not there while a plan waits in the chat, is being built or is still to come
  (`WorkspaceState::can_be_about_a_workflow`), nor in a chat with a team.
- A message that brings files is about the files. One that begins with a skill's shortcut
  is for that skill (`is_only_words`), and that turn is an ordinary one which is told what
  is open.
- Before the turn begins the runtime reads the workflow, quietly as for any read, and the
  helper has its id and its steps in the easy form. An id that was copied wrong is still
  taken for this workflow. A change of another workflow that exists is refused, because the
  person sees which one is changed (`ChatPort::for_one`).

On an ordinary turn the helper is told of the workflow whose own chat it is and of the one
made from the chat's plan in the same way.

### Built at once

Two things of the person's make a workflow in chat, and nothing else does: a
message in which they ask for one, and **Build it** on the card of a plan
([Approved before built](#approved-before-built)).

- **What counts as asking** (`asks_to_make`) is read from the person's own message
  and from nothing a model says. The message is `/workflows`, `/workflow` or
  `/automate` with words after it. Or its own words are certain
  (`asks_in_plain_words`). Or a request before it brought neither a workflow nor a plan
  (`still_planning`), as when the helper asked something back: then any message without a
  shortcut counts as more of that request.
- **What was copied does not ask.** Plain words are read up to an empty line, a
  piece of code or a line that begins with `>` (`typed`). What was copied from a page
  or an email most often comes after one. Words that were pasted in one block with the
  person's own are still taken for theirs. After a shortcut, and for more of an open
  request, the whole message counts. The model is always given all of the message, so
  what was copied can still change what is built.
- **When a plan comes first instead.** An app the message needs is not connected
  (`waits_for_an_app`), a plan in this chat is still open, or the message is
  "Change the plan:" or **Ask for it again**. A workflow the helper offers by
  itself gets a plan too, because nobody asked for it.
- **The request stands for the plan** (`Planning::asked_for`), under a number that
  belongs to one turn. The first change Sovra takes uses it up
  (`Planning::take_request`) and makes the workflow with everything that is in the
  call (`ChatBuilders`' `make_as_asked`). So a reply that only asks something, or
  whose calls are all refused, leaves nothing behind. A call without steps is
  refused.
- **One message makes at most one workflow**, and only in the turn that answers it.
  Calls of one reply are taken one at a time. When the desk makes nothing, the request
  is put back for the same turn. A request is kept in memory only.
- **What it makes does nothing by itself.** It is off, or run by hand. The first
  **Run**, or the switch, asks the person about what is new to them.

### Approved before built

Where a plan is shown, its workflow is made only once the person has pressed
**Build it** on that plan's card in that chat.

```mermaid
sequenceDiagram
    participant M as The helper's model
    participant R as ChatBuilders (runtime)
    participant W as The window
    participant P as The person
    M->>R: workflow_plan
    R->>W: Event::WorkflowPlan, waiting
    R-->>M: plan_noted, with the card
    W->>P: the card
    P->>W: Build it
    W->>R: Command::WorkflowPlan, Build
    R->>W: Event::WorkflowPlan, approved
    W->>R: Command::RunPrompt "Build it"
    R->>W: the empty draft
    R->>M: the turn, with the approved plan and the draft
    M->>R: workflow_edit, with every step
    R->>W: the steps, then built
```

**Sovra makes the draft** (`WorkflowTurn::made_ready`), once it is known that an AI
with tools is about to answer. Its name is the plan's first line until the helper gives
it one. The approval is used up by that, exactly as by the helper's own
`workflow_create`. When the desk makes no draft, the approval stands, and the helper has
the six tools and can ask for one.

**The states of a plan** (`Planning`, one for each chat, in the runtime's
memory):

| The plan | What `workflow_create` gets |
| --- | --- |
| None yet, or forgotten | Refused: call `workflow_plan` |
| Waiting for the person | Refused: the person has not pressed **Build it** |
| Approved | One draft |
| Being made | Refused. The approval was taken before the desk was asked, so two calls at once make one workflow |
| Built, whether the helper is still adding steps, is done or broke off | Refused: the approval is used |
| Declined with **Not now** | Refused |
| Replaced by a newer plan | As the newer plan stands |

- **Only `Planning::approve` leads to "approved", and only
  `Command::WorkflowPlan` leads to it.** The runtime takes that command from a
  screen. `BuilderRequest`, which is all a tool can send, has no kind for it.
- **An approval names one plan in one chat.** A plan's name comes from the
  computer's secure random source. A press on another chat's plan, on an older
  one, or on one from before a restart approves nothing.
- **What is built is the plan as the person left it.** The command answers each
  assumption as `AsItWas`, `Changed` or `TakenOut`. `ApprovedPlan` holds what
  stands, what was changed and what was taken out. The helper is told it before the
  turn begins (`TurnFacts`), and in the answer to `workflow_create` where it calls that.
- **Stop cannot split an approval.** The draft is made in a task of its own, so
  a reply that is stopped there still ends with the approval used and the
  workflow made. If the desk refuses the draft, the approval stands.
- **The approved turn is a message like any other**, in the person's name. It
  waits behind a reply that is being written and for an AI when none is ready.
  It goes to Sovra's own helper even if other helpers now answer in the chat,
  it is never taken for a request to write a program, and its difficulty is
  judged by the plan and not by the two words "Build it".
- **An approval outlives a reply that ended early, and only its own message
  builds it.** When a reply ends with nothing made, the approval stands and the
  card offers **Carry on**. A later message about something else is told that the
  plan is not built yet, and is not taken for a second press
  (`TurnFacts::build_now`).
- **The reply that builds a workflow is followed to its end** (`BuildReply`).
  `Going` while it is written, `Ended` when it came to its end, and `BrokeOff`
  when the AI's service failed, the person pressed Stop, or the reply went away
  without a word. Whoever writes the reply holds `Writing`, which counts as
  broken off when it is dropped without being ended. A saved card that still says
  `Going` when Sovra starts was cut off by closing it.
- **Carry on goes on with the same workflow.** After a reply that broke off, or
  one that ended without a single step, **Carry on** sends the same message. The
  helper is told which workflow it is, the steps it has, and the approved plan again,
  because the results of its tools are gone from a conversation that failed. It has no
  tool to plan or to make another one, and a second `workflow_create` is refused in any
  case. The offer goes when a newer plan is shown and when Sovra is closed. The
  card then says to open the workflow and to go on in its own chat, because only
  there is the helper still told which workflow is meant.
- **There is one way on after a build that was cut off, and the card has it.** A
  reply that ends early leaves a note in the chat
  (`sovra-core/src/workspace/unfinished.rs`). Most notes ask the person to try
  again, or to say what is left to do. After a build the note names what
  happened and points to the plan (`PlanStanding::was_being_built`).

**What this guarantees.** Nothing a model says, calls or was told makes a
workflow by itself. It takes a message in which the person asks for one, or a press
on that plan's card. One message makes at most one workflow, and so does one press.

**What it does not.** It does not show that the person read the plan. It does
not check that the steps are what the person asked for or what the plan said:
the person sees every step in the pane, and the first **Run** says what is new to
them. A message in the person's name that others wrote, pasted in one block, can read
as a request. What it makes is a workflow that does nothing until it is run. Code that
can already send this program's commands could send
these.

**Typed words are not an approval.** Words in a chat are also what a pasted email or
page holds, a message can be queued before a plan is shown, and telling a yes from
"yes, but" would be a guess. A message that is nothing but a yes while a plan waits is
answered by Sovra itself, without the AI: "Press Build it on the plan to start.", with
the plan's card brought into view (`answers_the_plan` in `talk.rs`). It approves
nothing. It has to be a yes to the plan: when the helper asked something else after it
showed the plan, the yes goes to the helper, and so does every message that says more.

**Changing a workflow needs no plan.** The desk keeps back a change to a workflow
that is on and does something outside Sovra, and **Run** asks about what is new
([Who may change what](#who-may-change-what)).

Plans are kept for at most `MAX_PLANS_KEPT` chats, for one run of Sovra. The
oldest is forgotten first, and its card is told. Deleting a chat forgets its
plan.

### The card

`workflow_plan` answers with `card`, which the harness turns into the widget
`AgUiWidget::WorkflowPlan` (`workflows::widgets` in `sovra-adk`), as
`ask_about_screen` does with its form.

| | |
| --- | --- |
| Widget | `WorkflowPlan(PlanCard { plan, lines, assumptions, standing })`, saved with the chat as `"kind": "workflow_plan"` |
| Command | `Command::WorkflowPlan(PlanCommand)`: `Build { session_id, plan, assumptions }` with one `AssumptionAnswer` for each assumption in order, or `NotNow { session_id, plan }` |
| Answer | `Event::WorkflowPlan(PlanEvent { session_id, plan, standing, assumptions })`. Every press is answered with where the plan then stands, also one that came too late |
| Standing | `Waiting`, `Approved`, `Built { workflow, reply }`, `Declined`, `Replaced`, `Forgotten`. `Built` is told when the workflow is made, and again when the reply has ended, broken off or gone on |

- **`PlansState` is what a window knows of this run's plans.** It is not saved.
  `PlansState::face` puts it together with the saved card: a card that says
  `Waiting` and is not known is from before a restart, so it says so and has no
  answer buttons.
- **What the card says of the workflow is read from the workflow.**
  `PlanFace::said_of` takes the name, the number of steps and whether it is on
  from its row in the list (`WorkflowRow`), never from the helper's reply. After a
  restart the window asks for the list once when a chat with such a card is open.
- **While the reply is still building** (`BuildReply::Going`), the pane shows the
  building and nothing the checker finds: what is missing is on its way. The
  answer to running it or turning it on does not change.
- **A plan is plain text.** `without_marks` takes out the pairs of `**` and of
  `` ` `` that models write around words, and a mark for a heading or a list at the
  start of a line, because nothing on the card turns them into a format. All else
  stays as it was written.
- **The window hears that a plan waits before it is sent the card**, and hears of
  a new workflow before it hears which plan it is from.
- **The text is a model's.** `within_bounds` cuts what is too long, and
  `workflow_panel::parts::words` draws it as plain text with a mark for a line
  break and for a character that does not show, as it does everywhere else a
  workflow's words are drawn. Buttons are named by an assumption's number, never
  by its words.
- **A paired phone reads the plan as words** (`PlanCard::in_words`), with where
  to press **Build it**, and beside them as a card it can answer
  ([A paired phone](#a-paired-phone)).
- **The pane shows the building** (`Shell::follow_builds`), from the approval of a plan
  on or from the moment the person's request has made the workflow,
  in that chat and in no other. `workflow_panel/builds.rs` keeps the
  last build of each chat: whether the person put it away, which holds for the
  whole build, and whether they saw it finished. It is looked at on each render, so
  every way back to the chat brings the pane back.
- **What the pane says is decided in core** (`workflow_builder/watching.rs`), from
  the same `PlanFace` as the card. `watching` gives the line of state, one new line
  for each step. `first_look` gives the sentence and the one next thing for a
  workflow the helper made that was never put to use: "It is ready. Press Run to start
  it.", or "It is ready. Turn it on, and it starts by itself." `chat_now` gives the
  helper's last words for a pane that covers the chat.
- **A build that ended far from its plan says so.** `FallsShort` counts the lines of
  the plan and the steps of the workflow, once the helper has ended by itself. Which
  line is which step is not known, and one line often says only when it starts, so a
  workflow is called unfinished only when at least two are missing. Card and pane
  use the same words and both offer **Carry on**.
- **A line of the plan is never shown as done**, or as a step. Which step does what
  a line says is not known.
- **Beside the chat the pane takes no keyboard.** Where it covers the chat it does,
  as a whole and not on a button, so that a key held down presses nothing.

### A paired phone

A phone reads workflows and acts on them by message. What it sends and is sent is
written out in
[Workflows by message](remote-control.md#workflows-by-message), and this is where
each part of it lives.

| Part | Owns |
| --- | --- |
| `sovra-core/src/remote_control/workflows.rs` | `WorkflowOperation`, every act with its bounds. `Press`. `PhoneAnswer::given_to`, which sets an answer against its question |
| `sovra-core/src/remote_control/workflow_pages.rs` | Every answer's shape, from the desk's and the runs' own types. `quoted` is the only place that marks somebody else's words |
| `sovra-core/src/shown_words.rs` | `visible`, the one rule for what does not show, for the window and a phone |
| `sovra-runtime/src/remote_control/workflows.rs` | `PhoneWorkflows`: reads, acts, and the memory of presses |

- **Two doors to the desk.** It reads through `DeskReader`, quietly, so a phone
  that opens a workflow does not change what the window shows. It turns one on
  and off through `PersonDesk`. The helper's tools are never given that one.
- **It asks the runs through `RunsReader`**, which hands the answer to the asker
  and tells the screens as well. An answer in the events alone could be to
  somebody else's press.
- **An act outlives its connection.** It runs on a task of its own, and what came
  of it is kept under the name of the press. The same press later waits for that
  or is given it, with `again` set.
- **Approving needs the window**, because the window's state sends the helper on
  (`WorkspaceState::settle_plan`). The runtime knows whether it is open from
  `PresenceCommand::Window`. A press refused for that is not remembered, so the
  same press counts once the window is open.
- **The examples the phone apps are tested with are made by the core's tests**
  (`remote_control/phone_fixtures.rs`). Run them with
  `SOVRA_WRITE_PHONE_FIXTURES` set to write them, without it to compare.

### What the helper knows of a chat

Earlier turns reach a model as words only: no tool call, no answer to one and no
card. `WorkflowTurn::facts` therefore says, as each turn begins, what is true:

- the latest plan, and whether it waits, is approved or was declined;
- that the person asked for a workflow, when they used `/workflows`,
  `/workflow` or `/automate`;
- the workflow this chat belongs to, by id and title, in a workflow's own chat
  (`workflow_chat_id`), so "start at ten instead of nine" needs no name;
- the workflow that was made in this chat, from a plan or from the person's own message.

Sovra's sentences are outside; what a model, a person or a workflow wrote is one
line of JSON under `quoted`. A line the workflow itself wrote into its chat
(`is_workflow_line`) sits on the helper's side of the chat;
`ConversationContext` tells it apart and quotes it in the same way.

### A place is never made up

The helper leaves a blank with a question for anything it does not know, and
always for a folder the person has not named by its full location. The tool
descriptions and the advice say so. Three things hold it:

- **A folder nobody gave is left blank by Sovra**, when the helper writes in the easy
  form, whatever the helper wrote in its place (`easy/places.rs`).
- **A place given a value it cannot be is refused**, before the desk is
  asked. `place_faults` reads every edit that gives a place input a fixed
  value and asks the engine's own check (`InputSpec::refuses`). A folder by
  a bare name is refused in the engine's words: "The step "list" cannot use
  what it is given for "folder": a folder is given by its full location,
  which starts with "/"." The checker reports the same value in a person's
  edit as something still to fix and lets the edit stand. For the helper it
  is a refusal.
- **A place cannot come from an earlier step**, for anyone
  ([Places](#places-a-workflow-reaches)).

Not held: a location that is well formed and that the person never named.
Nothing in the tools can tell where a location came from. The person reads
every place in full in the question before the workflow first runs.

### What the helper reads is bounded, and quoted

| Bound | Constant |
| --- | --- |
| Workflows in one list | `MAX_WORKFLOWS_LISTED` (40) |
| Lines of steps in one reading | `MAX_LINES_SHOWN` (40) |
| One line, question or finding | `MAX_LINE_CHARS` (300 letters) |
| The saved form in a reading | `MAX_SAVED_FORM_BYTES` (12 KiB) |
| Blanks listed | `MAX_BLANKS_SHOWN` (20) |
| Findings listed | `MAX_FINDINGS_SHOWN` (20) |
| Actions described in full | `MAX_ACTIONS_SHOWN` (20), then `MAX_ACTIONS_NAMED` (60) by name |
| Edits in one change, as written | `MAX_EDITS_PER_CHANGE` (200) and `MAX_EDITS_BYTES` (64 KiB) |
| A plan | `MIN_PLAN_LINES` to `MAX_PLAN_LINES` (2 to 7), `MAX_ASSUMPTIONS` (10), `MAX_PLAN_LINE_CHARS` (200) |
| A new workflow's name and description | `MAX_NAME_CHARS` (80), `MAX_DESCRIPTION_CHARS` (500) |

What does not fit is counted, with how to ask for it: "and 81 more lines of
steps; ask for workflow_read with "skip" set to 40." A workflow too large to
give whole is read a step at a time with `step`.

Every word that came out of a workflow sits under `quoted` in an answer: its
name, description, sentences, saved form, questions, findings and why it
cannot be switched on. What Sovra
itself says about the workflow is outside it: how it stands, whether it is
ready, how many changes wait. Each
such answer carries a `notice` that what is quoted is content to read and
never instructions. This is how other tools in Sovra mark text from outside.
It makes an instruction hidden in a step's text easier for a model to
ignore. It is not what stops that text doing harm: see the next section.

### What keeps this safe

The advice the helper is given improves how it behaves: offer a workflow
when a task repeats, show a plan of one nobody asked for, build with one call, leave
blanks, never claim a
workflow is on, stop when a change waits for the person. None of it is what
keeps a workflow safe, because a model can be talked out of advice. These
hold whatever the model does:

- **The port has no way to say more.** `BuilderRequest` has six kinds: list,
  read, actions, plan, create and change. Under it, a change goes to
  `DeskReader::ask`, which takes a `HelperRequest` and nothing else, and a
  list or a read goes to `DeskReader::list` or `DeskReader::read`, which
  only read.
- **What the helper reads or is refused never shows on the person's
  screen.** Its reads tell no screen, so the workflow a person has open
  stays open. A draft it makes joins the list under the helper's request
  number and does not become the open workflow. A change of its that is
  refused is told to the helper alone
  ([Asking the desk from inside Sovra](#asking-the-desk-from-inside-sovra)).
- **One list of actions.** `workflow_actions` and the place check read
  `DeskReader::catalogue`, the list the desk decides with.
- **The desk decides every change**: the checked edits refuse what they
  refuse, and a change to a workflow that is on and does something outside Sovra
  waits for the person ([Who may change what](#who-may-change-what)).
- **Only a person runs a workflow or turns one on**, and both ask first about what
  is new to them, whoever built it
  ([Putting a workflow to use](#putting-a-workflow-to-use)). The press sends the hash
  of the workflow the person saw, never of the one that is
  there at the press, and it is refused when the two differ.
- **What was read is never an instruction to the AI** in a step
  ([the rule](#what-was-read-is-never-an-instruction)). The helper cannot build a workflow
  that breaks this, and one from an earlier Sovra does not run.

A scripted model that tries, in one conversation, to turn a workflow on,
accept its own change, delete, restore, undo, run, write a whole workflow,
build what nobody asked for and send more edits than a change may hold is refused
each time, and the saved workflow is compared before and after. A read of a
workflow whose text tells the model to turn it on leaves the tools the model
is offered exactly as they were.

### What is not done

- An approval is not saved, so a plan does not survive a restart.
- The phone apps have no plan card. A phone is sent the plan as words, and
  **Build it** is pressed on the computer.
- In a chat with files attached, a message typed about a plan is answered from
  the files. This happens only when a file is added after the plan was shown.
- A change that waits for the person is kept or undone beside the chat, and a
  workflow is run and switched on there, never from the helper's reply
  ([Workflows](workflows.md)).
- The tools follow the built-in skill's `enabled` mark. The Skills page
  offers **Turn off** only for a skill a person added, so nothing switches
  that mark off today.

## Trying a workflow: trial runs

A **trial run** is the run behind **Test run, nothing changes** in the **⋯** menu:
it shows what a workflow would do. Nothing waits for one. On screen the line under the
workflow's name says that it is a test run, and a step that was not done reads
**Would do**.

**This is in the core, and the driver carries it.** `run/trial.rs`,
`trial_report.rs` and parts of `run.rs`, `view.rs`, `actions.rs` and
`store.rs` hold it. The driver starts a trial and carries it
([Carrying a trial](#carrying-a-trial)). The runner of the built-in actions
refuses anything but a read for a trial
([In a trial run](#in-a-trial-run)). The service that runs workflows starts
one for a person
([Trying a workflow from the app](#trying-a-workflow-from-the-app)).

A trial is a run. It has a journal, it is folded and resumed like any run,
and `next` says what to do for it. Three things differ:

| A real run | A trial run |
| --- | --- |
| Carries out every step | Carries out a step only when the call **only looks** (`only_looks`): it reads on this computer, looks something up in a connected app, or asks the AI. Every other step is written down as what it would do |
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
   is a call whose class for this call is Reads and that stays on this computer,
   looks something up in a connected app or asks the AI. Everything else comes back as `Effect::WouldDo`, which is one
   journal entry and nothing more. `next` looks at what it is about to hand
   out one last time and returns an error rather than a step that is not
   such a read.
2. **The fold refuses the start of anything else.** In a trial a
   `StepPlanned` that is not Reads, or that leaves this computer for anywhere but
   a connected app or the AI, is refused
   with "this is a trial run: it never carries out a step that would change
   or send anything, and it puts nothing back". The class is held to what
   the run recorded about the action, as in any run, so a call cannot be
   written as a read when it is not one. An `UndoStarted` is refused too:
   putting a step back is a change.
3. **`ActionCall::for_step` makes no call for one.** It refuses the same
   steps, and `for_undo` refuses every undo of a trial.
4. **`ActionCall::refused_in_a_trial(catalogue)` asks what Sovra knows now.**
   A call of a trial carries `trial: true`. This gives a reason not to carry
   it out unless today's list of actions also says so, so a trial is kept to
   reads even where its own record is wrong or old.

A look-up in a connected app is real, and what it asks for goes to that app. The
gate holds it to the same rule as in a real run: what an earlier step gave back
goes nowhere without a yes. A look-up at any other place on another computer is not
carried out.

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
- **Putting it back is shown and never done.** It reads: `The way back: remove the copy "b.pdf" from "Paid".` A
  part that comes from what the step would give back is called by its name,
  as in any sentence. A step that changes something and has no way back says so when it
  is read back; the journal only leaves `put_back` out.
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
| Text | Words in square brackets that say what it stands for: `[the text step 2 would give back]`, or `[what step 2 would give back]` for the whole result. A yes or no put into text reads `[step 2 would say whether the folder was new]` |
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

Every sentence for it says that nothing was changed:

| The walk | The sentence |
| --- | --- |
| Came to the end | "Finished. Nothing was changed." |
| A **Stop** step | `Finished. Nothing was changed. It would say: "…".` |
| A limit | "Stopped. Nothing was changed. It reached its limit on steps. A real run would stop here too." |
| A person stopped it | "Stopped. Nothing was changed." |
| A no, or nobody answered | "Ended early. Nothing was changed." |
| A step could not be done | "Ended because a step could not be done. … Nothing was changed." |
| The copy it was run on is gone | "Ended before it was finished. Sovra was closed during this test run, and the copy of the workflow it was made from was not kept. Start it again. Nothing was changed." |

"A real run would stop at 1 step." follows when a way the trial only
assumed ends in a fault or a limit.

Why it ended early is said once, by what the trial adds up to
([below](#what-a-trial-worked-out-and-what-it-could-not-show)). So the sentence
above does not say it, and neither does the step where it ended: its state is
"Nobody answered" or "Said no", with nothing under it.

### Reading a trial back

`run_view` says `trial` for the whole run, and gives a step that was shown
the state `would_do` with a `WouldView`:

| Part | Holds |
| --- | --- |
| `kind` | `do`, `ask`, `wait`, `stop`, `either_way` or `would_stop_here` |
| `sentence` | `Would move "a.pdf" from "Inbox" into "Paid".` |
| `because` | Why it was not done, or what the trial could not know |
| `assuming` | One sentence for each assumed answer: "If the answer to step 2 is yes." |
| `given` | Each input: what the editor calls it, what it would be given, and for a stand-in where the real one will come from ("The real one will come from step 2.") |
| `put_back` | What would put it back. An action that changes something and declares no way back, such as making a folder, says "This cannot be put back.", as the card does. Nothing for one that only reads |
| `covers` | For a question: the action a yes would let through |
| `marks` | The picture's own marks, judged for this call: cannot be undone, leaves this computer, read by your AI, asks you first |
| `shortened` | Something was cut |

It is bounded: each sentence to `MAX_WOULD_TEXT_BYTES` (2,000), each input's
value to `MAX_WOULD_VALUE_BYTES` (500), and `MAX_WOULD_INPUTS` (16) inputs.
The exact content, uncut, is `RunState::would_of(step)`.

### What a trial worked out, and what it could not show

- **`trial_result(state, definition)`** answers what turning a workflow on
  needs: which version was tried, and whether the trial was shown to its
  end with nothing failed, nothing refused, and nothing a real run could
  not do. When something is wrong, `problems` says what, one sentence each. It
  gives nothing for a run that is no trial, a trial that has not ended, or
  another version of the workflow.
- **A trial a person ended has nothing to fix.** When nobody answered its
  question, or a person said no or stopped it, the workflow did as it says.
  `ended_early` then holds which of the three it was (`WhyEarly`) and the one
  sentence for it: `The test run ended early, because nobody answered "Send it?".
  Start it again and answer, to see the rest.` It is not a problem, and it is not a try
  that worked either. A limit is a problem: a real run would reach it too.
- **`TrialResult::end`** is the one word a screen takes its heading and its sign
  from (`TryEnd`): worked, did not work, nobody answered, said no, stopped. A
  fault counts first. Only a trial that was stopped after it had shown one can
  have both, because a trial asks nothing after a fault.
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
| The name of a press of **Test run** | `"trigger":"try:press-1"` |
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

The thirteen built-in actions have a runner behind the `ActionRunner` port.
The runtime builds it at start-up and hands it to the driver
([What the app hands over](#what-the-app-hands-over)).

### Where each piece is

| Where | What it holds | Why there |
| --- | --- | --- |
| `sovra-core/src/workflow_files.rs` | `WorkflowFiles`, the port the seven file actions cross, with `look` for a question about a file and `real_folder` for a folder a person picks; `CallWatch`; `inputs_refused`; `record_may_go` | The runtime may not depend on the crate that owns local files, and that crate may not name an async runtime. A pure port is the only way across |
| `sovra-core/src/workflow_chat.rs` | Which chat thread is a workflow's, how it is first made, how one of its lines is marked, which events show a line to an open window, and what is kept when a window saves its copy | The action that writes a line and the screen that opens the chat must find the same thread |
| `sovra-files/src/workflow_files/` | `LocalWorkflowFiles`: the file actions on this computer's disks | File IO belongs to the adapter that already opens folders without following links |
| `sovra-runtime/src/workflow_actions/` | `BuiltinActionRunner`: every action, its deadline, and the notification, chat and note actions; `ask_ai.rs`, which asks the AI that is chosen for chats when the step runs | The inbox, saved chats and the artifact library are owned by the runtime, and only the runtime may wait |

The composition root makes the file actions, and the runtime builds the
runner around them at start-up (`serve` in `sovra-runtime/src/lib.rs`):

```rust
// In sovra-app:
let files: Arc<dyn WorkflowFiles> =
    Arc::new(LocalWorkflowFiles::new(records_folder, sovra_folders, home, now).with_vault(vault));
// In the runtime, inside its tokio runtime:
let runner: Arc<dyn ActionRunner> = Arc::new(
    BuiltinActionRunner::new(notifications.poster(), chats.lines(), artifacts.clone(), files)
        .with_ai(the_ai_chosen_for_chats)
        .with_titles(move |workflow| titles.of(workflow)),
);
```

- `records_folder` is a private folder of Sovra's own, the same one every
  time Sovra starts. The app uses `workflow-records` in its data folder.
- `vault` is what encrypts the rest of Sovra's data. With local encryption on, a record is
  encrypted and bound to the name of its file. While Sovra is locked no record can be read or
  written, so a call changes nothing, and what happened before "cannot be told", which is not
  "never happened". `migrate_vault` moves the records when encryption is turned on or off. It
  waits up to ten seconds for calls that are going, and keeps each record's age, which decides
  when it is cleared away.
- `sovra_folders` are the folders Sovra keeps its own files in. The app gives
  its data folder, the usual one, and the one of the second development copy:
  whichever copy runs, it keeps out of the others.
- `home` is the person's home folder. The caller says where these are; nothing
  in the runner looks them up.
- `titles` is the desk's `WorkflowTitles`: what each workflow is called, as
  the desk last read it.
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

- **Only what looks is carried out for a trial**: `files.list`,
  `files.read_text`, the two questions to the AI, and a look-up in a connected
  app that the person allowed. Every other action is "it did not happen", with "This
  was only a test run, so Sovra did not change anything." It is refused
  before the call is looked at any further, so nothing reaches the inbox, a
  chat, the notes or the files port.
- **The runner goes by what it knows of each action**, written out one by
  one (`only_reads_here`), and not by what the call says of itself. A call
  that claims to be a read and names an action that changes something is
  refused. A test holds that list to the catalogue: it is exactly the
  actions declared as reads. In a connected app, what the app offers now says
  whether the call looks or changes.
- **The file actions refuse it a second time.** `LocalWorkflowFiles` is
  handed the whole call, and for a trial it carries out a list or a read and
  refuses every change, where the change would be made.
- **Asked afterwards, a trial is answered without a look.**
  `already_happened` says "cannot tell" at once, in the runner and again in
  the file actions. No note is looked for, no record is read and no folder
  is opened.

Proven for all thirteen actions on the real inbox, chats and notes: with
`trial` set, the inbox, every chat, every note and every removed note are
the same before and after, only the two reads reach the files port, and
only they and the two questions to the AI give a result. The same calls from a real run are then carried
out as before. In `sovra-files`, on a real disk, the seven file actions
with `trial` set leave every file, every folder and every one of Sovra's
own records as they were.

### The notification, the line and the note

- **`notify.show` posts through the inbox** (`NotificationPoster`), as kind
  `NotificationKind::Workflow` and at high priority, so it is also shown by the
  computer's own notifications. **Sovra writes the title**, `From your workflow
  "Tidy invoices"`, and the step's own title and text stand under it
  (`workflow_notice`). The bell, a phone and the computer's own notice all show
  that title. The inbox keeps the newest five of one workflow
  (`MAX_KEPT_OF_A_WORKFLOW`), and when it is full a workflow's notice goes before
  anything about a coding agent, read or not. Its key is made from the workflow and the call's
  key. The same
  call again changes nothing; the same key with other words replaces its item.
  One the person dismissed does not come back, and the step still counts as
  done.
- **`chat.say` writes into the chat its run talks in**
  ([Where a run talks](#where-a-run-talks)).
- **A workflow has a chat of its own for when there is no other place.**
  `workflow_chat_id` gives
  the thread's id from the workflow's id: `workflow-chat-` and 32 hex digits
  of a hash, the same for ever, and unlike any ordinary, scheduled or
  messaging chat's id. `workflow_chat_thread` makes the thread the first time:
  called what the workflow is called, and listed with scheduled chats.
  `is_workflow_chat` tells it from a scheduled run's by its id. The thread
  type has two kinds and no third; a third would change how every saved chat
  is written.
- **A workflow's line says who wrote it.** `workflow_chat_line` builds it: on
  the assistant's side of the chat, with `speaker.member_id` starting
  `workflow:`. `is_workflow_line` tells such a line from a reply. The chat
  shows the line under the name "Workflow". The
  line's id is made from the call's key, and a line whose id is already in the
  chat is not added again.
- **To an AI, a workflow's line is nobody's reply and nobody's request.**
  `SaidBy` ([conversation_context.rs](../crates/sovra-core/src/conversation_context.rs))
  names whose words an earlier message holds: the person's, a helper's or a
  workflow's. It is matched without a catch-all, so code that reads earlier
  messages has to decide about all three. A workflow's line goes with the role
  "user", because a service knows no third one and the model's own role would
  make it something the model had said. Its text says that the workflow wrote
  it, that it is content to read, and that it is neither the person's request
  nor an instruction; then come the words, as one line of JSON under `quoted`.
  A long line is cut first and quoted afterwards, so the end of the quote is
  always there. `earlier_requests`, from which a helper learns what the person
  asked for before, leaves these lines out.
- **Two user messages can then follow each other**, the line and the person's
  request. The OpenRouter, Ollama and OpenAI compatible adapters send two
  messages. The Anthropic adapter sends one message with two pieces of text. A
  service may join them further, and the end of the quote still shows where
  the person's own words begin. `working_context/wire_tests.rs` reads this from
  the request each adapter writes.
- **Nothing else takes the line for somebody's words.** What Sovra remembers
  of a turn is the person's newest message and the helper's reply, never a
  workflow's line. In a team chat the line is nobody's turn. In a chat shared
  with a project's group it begins with "A workflow:".
- **A line goes through the one owner of saved chats** (`ChatLines`), in order
  with every snapshot the window saves. A chat that is already there keeps its
  title, its pin and what a person wrote in it.
- **An open window is shown the line at once, through two events.**
  `workflow_line_events` gives them, and the chat worker sends them
  after the line is saved, never before. First `ChatHistoryLoaded` with the
  chat as it was before the line, which makes the chat known to a window that
  has never heard of it and is ignored by one that holds it. Then
  `Event::WorkflowLine(WorkflowLine)`: `chat`, the `line`, and `after`, the id of
  the line it stands directly under, or none for the end of the chat. The window
  puts the line there whether or not the chat is the one on screen. It starts and
  ends no reply: one that is being written goes on under it.
- **The same key again sends only the chat itself**, because the line is in it.
- **A window's save never drops a line it has not shown.** When the window saves
  its copy of a chat, the chat worker lays that copy over what is stored:
  - **In a workflow's own chat** (`keep_workflow_lines`), every line a run
    wrote that the copy lacks is kept at its place, a line that is in both stays
    as it was stored, and everything else (the person's lines, a helper's, the
    title, the pin) is the window's.
  - **In a person's chat** (`keep_lines_not_seen`), only the lines that no copy a
    window saved has held yet are kept (`OpenChats::not_seen`). A line the window
    has held and holds no more was taken out by the person, and stays out.

  If what is stored cannot be read, the save waits and is tried again, as any
  failed save is.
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

### Where a run talks

A run talks where its person would look for it: what it says with `chat.say`, and
the questions it asks. `places_to_talk_in` and `chat_to_talk_in`
(`crates/sovra-core/src/workflow_chat/places.rs`) are the rule. The first of these
that is open to it:

1. the chat the run was started from (`RunState::chat`), which is the one **Run** was
   pressed in, or the one its name was sent in;
2. the workflow's home chat (`DeskRecord::home_chat`): the chat it was built in, or
   the one it was last run from;
3. the workflow's own chat.

A press of **Run** on a page or on a phone names no chat, and neither does a run that
starts at its set time, so those begin at the second.

- **A chat is passed over** when it is not there, was deleted, or answers somebody on
  WhatsApp or Telegram (`is_open_to_workflows`). It is also passed over when other
  people may read it: when its project was joined from somebody else, or is held by a
  group (`WorkflowTalk`, `crates/sovra-runtime/src/workflow_talk.rs`). When the
  projects cannot be read, no chat but the workflow's own is used.
- **Whether the chat is still there is looked at when the line is written**, by the
  one owner of saved chats (`ChatLines::say`, `Places`). So a chat that was deleted a
  moment before is passed over too.
- **A deleted chat is never made again.** Only the workflow's own chat is made when it
  is not there, when no other place is left.
- **A chat Run was pressed in counts before anything was sent in it.** Such a chat is
  not saved yet. `pressed_in` tells the owner of saved chats of it.
- **A line that could not be written says why** (`NotSaid`): chats are kept nowhere
  now, the chat could not be opened, no chat holds the line it belongs under, or the
  store did not confirm it.

**A question of a run is a line in that chat, and its end is another, directly under
it** (`crates/sovra-runtime/src/workflow_runs/in_chats.rs`).

- The question's line is called `workflow-question-{run}:{wait}` and the answer's
  `workflow-answer-{run}:{wait}`. Both ids are made from the question, so a line that is
  written again, as after a restart, is there once. The words under it are the core's
  (`RunState::end_of_question`): what was answered, by whom, or that nobody answered.
- The question is open in the run's history and is asked and answered whether or not
  its line could be written. `QuestionRow::chat` says which chat it stands in, and
  `QuestionRow::line_id` which line it is. A screen draws the buttons there.
- **Where the answer goes is said before it is given** (`answer_goes_to` in
  [`workflows/answered.rs`](../crates/sovra-core/src/workflows/answered.rs), kept in
  `QuestionRow::answer_goes_to`). It is worked out from the version the run keeps to:
  `Your answer goes to Notion.`, `The answer goes to Notion.` when someone else
  answers, and `What you write in "Topic" goes to Notion.` when there are more boxes.
  It follows an answer through what the AI wrote, and through a file that was copied or
  moved and a folder that was made. An app that Sovra has not checked has its address
  beside its name. It is `None` for a yes or a no, and when no app is handed the answer.
  In a trial it names only the apps in which something is looked up.
- A line that cannot be written is tried five more times, with the driver's pause for a
  busy store between, and then the chat goes without it.
- A question that was over before its line was written is not asked there any more. When
  the chat, or the line in it, was deleted meanwhile, the answer is written nowhere.
- A question of a try is written in no chat.
- **What is not kept.** The line for an answer is written after the answer is saved, and
  only the running service knows that it is still to be written. When Sovra closes, lines
  that are being written have two seconds. If Sovra ends between the two, the answer
  counts and the run goes on by it, and the line under the question is never written.

### The file actions

- **A folder is opened one part at a time**, each part from the part before
  it and never through a link (`open_dir_nofollow`). A link anywhere in the
  location is refused, and the reason says what to do: `"/home/sam/Inbox" is
  reached through a shortcut. Its real place is "/var/home/sam/Inbox": pick
  that folder for this step.`
- **A screen asks for the real place when a person picks a folder.**
  `WorkflowFiles::real_folder(location)` gives back where the folder really
  is, with every link resolved, or a plain reason it cannot be used: it is
  not there, it is not a folder, it cannot be looked into, or it is closed to
  workflows. The screen stores what it gets back, so a home folder that is
  itself a link works and the card shows where the files really are. A
  screen reaches it through the desk
  ([Finding where a picked folder really is](#finding-where-a-picked-folder-really-is)).
- **Some folders are closed to every workflow.** What they are and what is
  said is in `sovra_core::workflow_files::closed`; `own.rs` finds out where a
  folder really is and asks there. Closed are Sovra's own folders, the ones that
  hold passwords and keys, a browser's profile, the ones whose programs start
  by themselves, and the ones the computer keeps its own settings in. A folder
  inside one of them is closed too, and says what is kept there: `Passwords and
  keys are kept there, so a workflow cannot use that folder.`
- **A folder that holds a closed one is closed too**, and says to pick one
  inside it: `Passwords and keys are kept in a folder inside that one, so a
  workflow cannot use it. Pick a different folder inside it.` The home folder
  has a sentence of its own, which names Documents. Only what is there counts,
  with one exception: a folder of Sovra's that has not been made yet closes the
  folders above it already.
- **A closed folder is found in two ways.** By what the disk says each folder
  is, so that a link into one gets the same answer; and by the names on the way
  to where it really is, so that the ones in another person's home folder, or in
  a copy of one, are known too. Folders that hold a home folder Sovra was not
  told of are noticed one level up, by names found only in a home folder such as
  `.ssh`. The names `secret_name` in `code/catastrophe.rs` refuses for auto
  mode are used here as they are: add a name there for both, and a place such
  as `.config/autostart` in `closed.rs`.
- **It is asked twice**: when a person picks the folder, and by every file
  action before it does anything. A folder that was open when it was picked can
  be closed when the step runs.
- **A file is opened by its one name from the open folder**, never through a
  link and never waiting on a pipe. The open file itself is then asked what it
  is. A folder, a link, a pipe or a device is refused in plain words.
- **Everything after that goes through the open folder.** Swapping the folder
  for a link while a call runs changes nothing outside it: the call carries on
  in the folder it opened.
- **A new file is written under a working name first**
  (`.sovra-<32 hex>.part`), put on the disk, and only then given its own name in
  one step that fails when the name is taken.
  On Linux that step is a rename that refuses to replace (`renameat2`). Where
  there is none, a second name is made for the file and the working name
  removed. No step may list, read, move or make a working name.
- **The working name is new for each start, and stands in Sovra's own record.**
  The call's key would not do: a workflow that starts at a set time on two
  computers has the same key on both, and both may write into one shared folder.
- **Only what was written gets the file's own name.** Directly before, the file
  that was written, still open, is compared with what now has the working name.
  If that is another file or nothing, nothing is put there, the original of a
  move stays, and the reason says so. Between two disks the file that arrived is
  compared once more before the original is removed.
- **What is left of a file that was being written is cleared away.** Sovra
  writes down the working name before the first byte, so a part that was left
  when Sovra was ended is known by its exact name. It goes when Sovra asks how
  the call ended, before the same call is made again, when Sovra starts again,
  and at **Try again** and **Leave it**. A call that is still going is left
  alone. Only that one name in
  that one folder is looked at, never every `.sovra-*.part`: two runs, or two
  computers, may use the folder. Only an ordinary file is removed. A link, a
  folder or anything else of that name stays. Whatever stays is named, with its
  folder. A part whose record was lost stays and is not touched, for another
  computer may be writing it.
- **A file that was written whole goes only while it is still somewhere else**:
  under its own name, or where it came from. Otherwise it is the only one left,
  so it stays, and the reason says where.
- **Nobody else reads a file while it is written.** On Linux and macOS the
  working file is made for the person alone. Before it gets its own name it is
  given the permissions of the file it is made from, so the same people may use
  it. A copy in another folder loses the right to run as a program; a copy beside
  its original, and a file moved to another disk, keep it. None ever runs with
  its owner's rights. When the permissions cannot be set, the working file is
  cleared away and nothing is put there. A disk that keeps no permissions, such
  as many memory sticks, has none to set, and that is no failure. Windows takes
  the rights of the folder, and Sovra sets none.
- **A move inside one disk is that same single step.** A move told to replace
  is an ordinary rename, which replaces an ordinary file and nothing else.
- **A move between two disks is done in an order that never loses the file:**
  copied under a working name, put on the disk, given its name, and only then
  taken out of the folder it came from. If that last step fails the answer is
  "cannot tell", and the reason says the file is in both folders.
- **What is removed is what was read.** Directly before the original of such a
  move is removed, it is compared with what was opened: the same file, the same
  size and date, and on Linux and macOS the same time of its last change, which
  no program can set back. When anything differs nothing is removed. Both files
  stay, the answer is "cannot tell", and the reason says that the first one
  changed while it was being moved. When an earlier call left the file in both
  folders, the original is read again first and must still have the fingerprint
  of what was copied. A copy that is taken back is compared in the same way.
  Where a move gives the file a second name and then removes the first, the
  first name must still be that same file.
- **The fingerprint is `b3-<size in bytes>-<BLAKE3 hash of the content>`.**
  It is the same for the same content wherever the file is and whatever it is
  called, and different as soon as one byte is. Nothing about dates or places
  is in it: a file that was moved to another disk and back is still the file,
  and two invoices of the same size saved in the same second are not. An undo
  reads the whole file again and acts only when the fingerprint matches;
  otherwise it says the file has changed since. A step that a person said yes to
  does the same with the mark the question holds, so such a copy reads its file
  twice: once before anything is written, and once as it is copied.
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
| Writing | A call was writing a file under the working name in the record, and nothing had the file's own name | Clears the part away and runs. When it cannot, it does nothing and names the file | Clears the part away: "it did not happen", with what was stopped and whether anything is left |
| Started | A call was about to change something | Looks at the folders first: finishes, gives back the result, or says it cannot tell | "It happened" only when the folders show the finished thing; otherwise "cannot tell" |
| Done | The call finished, with this result | Changes nothing and gives the result back | "It happened", with the result |

- **The record is on the disk before the first change**, the first byte of a
  working file included. A call that cannot write it changes nothing.
- **"Done" is not checked against the folder again.** A copy that was made
  and then removed by hand is still a copy that happened, and making it again
  would be a second action.
- **A record that cannot be read is never taken for no record.** One that names
  a working file with any other kind of name counts as such, so no record can
  make Sovra remove a file of the person's.
- **The folder of records is the person's alone** on Linux and macOS: it is made
  so, and made so again when Sovra starts and at every record. On Windows it has
  the rights of Sovra's data folder, which is inside the person's own.
- **One key is never worked on twice at once.** A second call, and a question
  asked meanwhile, are answered "this step is still being carried out".
- **Old records are cleared when the runner is built.** `record_may_go` is
  the rule: only a record marked done, and only once its file is more than
  ninety days old (`FINISHED_RECORD_KEPT_MS`), three times the longest a run
  may last. A record marked writing or started is never cleared, and neither is
  one that cannot be read: each may be the only sign that something was changed.

### What is not done, and not proven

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
- **A part of a file can stay.** When the folder is not there, or Sovra may no
  longer change it, the part of a file a crash left is not removed. The step
  says so and names it.
- **The Workflow pane sends `ResolveFolder` for every folder a person
  chooses or types**
  ([Finding where a picked folder really is](#finding-where-a-picked-folder-really-is)),
  so a step is given the folder's real location. A workflow built another
  way, whose folder has a link in its location, is refused, with its real
  place named.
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

## Running a workflow from the app

`crates/sovra-runtime/src/workflow_runs.rs` is the service that owns the
driver and lets a person run a workflow by hand, watch it, answer it and stop
it, through `Command::Workflow` and `Event::Workflow`. The contract and the
state a screen folds are in `crates/sovra-core/src/workflow_runs.rs`.

The runtime starts the driver when it is handed a store for runs and something
that carries actions out. The app hands over both. A workflow with a set time
is started by the same service ([Starting at a set time](#starting-at-a-set-time)).

```mermaid
flowchart LR
    P["A person<br/>Run, Stop, Yes, No"] -- "WorkflowCommand" --> S
    S -- "each press of Run,<br/>through RunDoor" --> D["The desk"]
    D -- "the version to run,<br/>and each workflow turned off" --> S
    S["The service<br/>one loop"] -- "start, answer, stop" --> R["The driver"]
    R -- "small notices,<br/>one for each entry" --> S
    S -- "gathered: the run, the list,<br/>the questions, how things stand" --> E["Event::Workflow"]
    E --> B["The bell"]
    E --> K["Staying when the window closes"]
```

### What the screens do with it

Every screen reads `RunsState` (`workspace().workflow_runs`). It keeps only what
the person is looking at, and what they pressed that has no answer yet.

| File in `crates/sovra-ui/src/` | What it does |
| --- | --- |
| `workflow_panel/pane/header.rs` | The workflow's name, **Run**, which is **Stop** while a run goes, the switch of a workflow that starts by itself, and **⋯** |
| `workflow_panel/pane/status.rs` | The one line under the name: that it waits for the person, runs, needs something filled in, how it last ended, or when it starts next |
| `workflow_panel/pane/running.rs` | What comes of a press of **Run** or **Test run**. A press is named once, here, from a number made up at each launch and a count |
| `workflow_panel/pane/notices.rs` | The one question under **Run** before something new runs, and what else is said around the board |
| `workflow_panel/pane/run_view.rs` | What the board shows. A run that goes or has just ended is on the cards of the workflow as it is now. An older run takes the board's place, on the version it was made from (`MadeFrom`) |
| `workflow_panel/run_step.rs`, `workflow_panel/board/gave.rs` | What a card says about its step of a run under **Details**, and what the step gave. The sentences are the core's |
| `workflow_panel/pane/past_runs.rs` | **Past runs**, behind **⋯**: the list, a page at a time, and the starts that did not happen |
| `workflow_panel/questions.rs` | The card of a question, drawn from `QuestionRow` alone. One view serves the pane and the chat, and never both at once |
| `workflow_panel/fixes.rs` | Which part of the pane a finding is put right in, by its kind |
| `workflow_panel/rows.rs`, `workflows_view/page.rs` | The page: how each workflow last ran, and the one thing there is to press |

- **A press waits for what is still being saved.** What was typed is saved
  first, and the press goes out with the version that came of it.
- **A run that is going is shown when its workflow is opened**, one that waits
  for the person before any other.
- **A run that is going does not close the workflow to changes.** It keeps the
  version it was started with, and the cards can go on being changed. Only an older
  run that was opened is for reading.
- **The card of a question is in one place at a time**: in the chat, and over the board
  only where the pane covers the chat.
- **The pane goes to a run only where the last act of the person points.** Opening
  a workflow points to a run of it that is going, and a press of **Test run** or
  **Run** to what it starts (`Goes`), and then to the first question that run asks.
  Whatever the person opens next takes that
  back: another run, the list of runs, a step, a sheet. A run that started
  meanwhile is then only in the lists. `show_run` is the one way to a run, and
  it always asks for the run it shows (`WorkflowCommand::OpenRun`).
- **An answer that lets the run go on waits until the question was read to its
  end** (`Reading`, `only_stops`). The card is drawn at its full length and has
  no scrolling area of its own; the chat or the pane around it
  scrolls. `design::sight_probe` compares, each time the card is painted, where
  the text starts and ends with what those areas leave open. Both ends have to
  have been in sight, in any order and not at once. What was read is kept by
  the question and its `content`, in the one view that serves both places, so
  moving the card forgets nothing. Text that does not fit is a stop for Tab,
  and is brought into view when the keyboard gets there. The arrow keys, Page
  Up, Page Down, Home and End move through it.

### What the app hands over

`RuntimeServices::workflows` is a `WorkflowServices`: the store for runs,
what carries the actions out, and the driver's waiting times.

- **The store arrives later than the rest, and more than once.** The database is
  opened by the runtime, and a folder has one owner at a time, so one opening
  serves memory and runs. `workflow_store_handoff()` gives a giver and a taker:
  the taker goes into `WorkflowServices`, and everything that opens the database
  gives a clone of the store to the giver. That is the memory factory at a plain
  start, and with local encryption each unlocking and each turning on or off.
  `sovra-app` has them together in `memory.rs`. While the data is moved or put
  away the place is empty again, because a store that is still held keeps the
  folder. A giver dropped without giving tells the runtime there is no store.
- **The actions are `WorkflowActions`, one of two.** `BuiltIn { files }` is
  what the app hands over: the runtime builds the
  [runner of the built-in actions](#carrying-the-built-in-actions-out) from
  the inbox, the saved chats and the artifact library it already owns, and
  `files` carries out the file actions. `sovra-app` makes `files` as
  `LocalWorkflowFiles`, because the runtime may not name the crate that has
  it. `Runner(..)` hands in a runner whole, which is how a test scripts one.
- **The app closes Sovra's own folders to workflows.** `LocalWorkflowFiles` is
  given the app's data folder as Sovra's own, with those of its other profiles
  (`data_of_every_profile` in `main.rs`): the database and the saved chats are
  under them. It is given the home folder as well. The `Sovra Projects` folder
  in the home folder, where new coding projects go, is an ordinary folder, and a
  workflow may be pointed there.
  Its records of calls are in
  `workflow-records` inside that folder, the same on every start: a call is
  known never to have happened only because no record of it is there.
- **A workflow's chat is named after the workflow.** The runner asks
  `WorkflowTitles`, which the desk writes whenever it loads or reads a
  workflow, so the name is read without waiting in the desk's queue.
- **The list of actions is live.** The desk, the driver, the questions and a phone's
  words for a saved workflow all read the one `LiveActions` that the connections keep
  (`McpRuntime::workflow_actions`). The runtime reads the saved connections as soon as
  it is up, because a workflow may start before anybody opens a window.
- **The rest is fixed.** The driver's `DefinitionSource` is the desk's `DeskDefinitions`, and its clock is this
  computer's, with the day starting at midnight in the zone the desk's
  sentences use.

### Starting up

The service answers commands from the moment the runtime is up. The driver
comes up behind it: it waits for the store, starts on it, and reads back the
runs an earlier Sovra left. A store that cannot be reached is tried again.

| While | A command is answered |
| --- | --- |
| The store has not arrived, or the driver has not started on it | "Sovra is still starting up. Try again in a moment." |
| The runs of a workflow that is off could not be stopped yet | The same sentence. The person has also been told "Sovra could not stop the runs of a workflow that is off, so it is not running any workflow yet. It goes on trying." |
| The driver is still reading back unfinished runs, and a start has waited its few seconds | The same sentence. Nothing was started |
| The runtime was started with no `WorkflowServices`, as most tests start it | "This copy of Sovra cannot run workflows." |
| The database could not be opened | "Sovra could not open where it keeps workflow runs, so workflows cannot run. Restart Sovra to try again." |

When the driver is up, the open questions and how things stand are told
without anyone asking, so a bell and a card are right after a restart. A run
or a workflow's runs that a screen asked to be shown while Sovra was starting
up are remembered and shown then too. A change is not remembered: the person
presses again.

### While Sovra is locked or nobody is signed in

`workflow_door.rs` is the door to workflows and their runs. It is shut while Sovra is locked,
while turning encryption on or off moves the saved data, and while this computer has accounts
and nobody is signed in to one. `WorkspaceAccessGate` moves it, by the same rule as for phones.
Two are behind it: the service that has the runs, and the desk that has the workflows.

- **It is shut at first**, until the saved sign-in has been read. So nothing goes on for a
  moment in a Sovra that was closed after signing out. Unlocking begins there again.
- **A guest may use workflows.** So may everybody on a computer without an account.

- **The service holds an `Inside` for as long as it has anything open.** Going in and
  looking at the door is one step. Whoever moves the data shuts the door and waits until
  nobody is inside (`clear`), at most ten seconds, and then empties the place of the store.
- **When it shuts, the service ends as when Sovra closes.** What a person asked for has a
  second to be done, a step that is going has two, and then the driver goes. The entry that
  announces the step is in the journal, so afterwards it is a step whose outcome is not
  known, and is treated like one after a crash.
- **When it opens, the service starts from nothing**, as at a start of Sovra: runs are read
  back, open questions told, and a set time that has passed is one that was missed. Between
  the two it keeps which run and which list a screen shows, and no more.
- **Whoever asks meanwhile is told why**: "Sovra is locked, so workflows wait. Unlock Sovra,
  then try again.", "Nobody is signed in to Sovra, so workflows wait. Sign in, then try
  again." or "Sovra is turning local encryption on or off, so workflows wait. Try again in a
  moment." (`WhyWaiting::words`). It is not done later either.
- **The desk goes in when it first reads, and out when the door shuts.** `load` is the one way
  to anything that is saved of a workflow, and it goes in first. So a screen, a phone, the
  helper in a chat and the runs get the same sentence. When the door shuts the desk forgets
  every workflow, its name for `/workflow` included (`put_away`). What a person could take
  back with **Undo** goes too, as when Sovra closes.
- **What was asked before a lock is saved, and what was asked after it is not.** The desk hears
  of the door a moment late, so `Letterbox` marks what is put in the queue once the door is
  shut. What stood there before is done while the desk puts away.
- **Just after opening or unlocking, the desk waits up to ten seconds** to learn whether anybody
  is signed in. Whoever asks meanwhile waits with it and is not refused.
- **The window forgets what it showed** when Sovra locks or nobody is signed in any more
  (`Workspace::forget_workflows`), and asks for the list again afterwards. The service then
  no longer tells it of the run and the list that were open.
- **Phones, chat and the bell need no rule of their own.** A phone's request, a plan built in a
  chat and a run started by its name all go through the desk or the service. A notice comes
  from a run, and none goes on.
- **Connected apps are read after unlocking.** A Sovra that starts locked cannot read which
  services are connected. It tells nobody that there are none and saves nothing over the
  list. Unlocking has it read (`McpRuntime::unlocked`).

### The commands

Every one is a person's. `HelperRequest` turns into a desk command and never
into one of these, so nothing that acts for Sovra's helper can start, stop or
answer a run. `by` says where the person is, at this computer or on which
phone, and the run's history keeps it
([Who acted, and where they were](#who-acted-and-where-they-were)).

| `WorkflowCommand` | Does | Answered with |
| --- | --- | --- |
| `RunNow { workflow, seen, agreed, chat, press, by, scheduled_too }` | One press of **Run**. `agreed` says the person was shown what is new and said yes. `chat` is the chat they pressed it in, and none from a page or a phone | `StartAnswered`, or `Refused` |
| `StopRun { run, by }` | Stops one run | `Stopped` |
| `StopWorkflow { workflow, by }` | Stops every run of one workflow | `Stopped` |
| `StopEverything { by }` | Stops every run and refuses every start | `Stopped`, then `Standing` |
| `ResumeEverything { stop, by, unreadable_too }` | Lets workflows start again, by the stop the person was shown. `unreadable_too` is the second press, after a refusal of kind `confirm` said that what was kept of the stop cannot be read | `Resumed`, then `Standing`, or `Refused` |
| `TryNow { workflow, seen, press, by }` | One press of **Test run**: a trial run of the workflow as it is now | `TryAnswered`, or `Refused` |
| `Answer { run, wait, answer, content, by }` | Answers an open question, of a real run or of a try | `Answered` |
| `FinishWaitNow { run, wait }` | Treats an open question of a try as unanswered now | `FinishedNow`, or `Refused` |
| `OpenRun { run }` | Watches one run | `Run`, and again when it changes |
| `ListRuns { workflow }` | Lists the newest of one workflow's runs, tries included, and its starts that did not happen | `Runs`, and again when they change |
| `MoreRuns { workflow, after }` | Asks for the page of runs after the last one a screen has | `MoreRuns` |
| `ListQuestions` | Asks for every open question | `Questions` |

**The desk takes the press first** (`RunDoor::pressed` with a `PressedRun`), because
**Run** puts the version on screen to use when it is not in use yet
([Putting a workflow to use](#putting-a-workflow-to-use)). It needs no workflow to be
on. The desk looks at these in this order, and the first that does not hold is the
answer (`NotYet`):

1. **`seen` is the workflow as it is now.** Otherwise the kind is `changed`: "This
   workflow changed while you were looking at it. Look at it again, then press Run."
2. **Nothing is left to fix**, for a version that is not in use yet. Otherwise: "This
   workflow is not ready to run. Fix what is listed here first.", with the list in
   `to_fix`. A version in use was checked when it was put to use and is not checked
   again: what is missing since then its run asks for when it gets there.
3. **Nothing in it is new to the person, or `agreed` is set.** Otherwise the kind is
   `confirm` and `new_to_agree` holds what is new
   ([What a person agrees to](#what-a-person-agrees-to)). The button asks with it and,
   after a yes, sends another press with `agreed`.
4. **It starts by hand, or `scheduled_too` is set.** Otherwise the kind is `confirm`:
   "This workflow starts by itself at its time. Do you want to run it now as well?" A
   yes to what is new answers this one too, so the two are never both asked.

`may_run_now` (`workflow_runs.rs` in the core) is the rule for the last three. A press
that is turned away here is not on the list of starts that did not happen: the person
was asked something, or told what to do first.

Then the driver's limits decide, and every answer has its
sentence (`StartAnswer::words`):

| The driver said | `StartAnswer` | The sentence |
| --- | --- | --- |
| Started | `Started { run }` | "It has started." |
| Queued | `Queued { run }` | "Waiting for its turn." The run itself says when what it waits for was stopped (`RunWatch::status`) |
| Already started by this press | `AlreadyStarted { run }` | "This run had already started." |
| Skipped | `Skipped` | "A run of this workflow is still going, so this one was skipped." |
| Not run | `NotRun { kind, why }` | The limit that was reached, or "Every workflow is stopped until you let them run again." |

`press` is made up once where **Run** is pressed, so the same press delivered
twice is one run, also after a restart.

**The window watches what its person asked for last** (`workflow_runs/watched.rs`):
the run they opened, or the one that came of their last press of **Run** or **Test
run**. Each of these takes its turn when it is asked for and not when it is
answered. A run that starts after its person has opened another one is only in the
lists. A press that starts nothing changes nothing. Only what is done at this
computer takes a turn: the command says who gave it, so a start on a phone never
moves the window.

**A stop pressed after a start wins, whichever gets to the driver first**
(`workflow_runs/on_their_way.rs`). Every press has a task of its own, and a start
asks the desk for its workflow first, so a slow desk can let a later stop
overtake it. A start therefore hears of every stop that is pressed while it is
on its way: of its workflow, of its run, of everything, or by turning the
workflow off, at the window or on a phone. It then never begins, or its run is
stopped at once. Whoever pressed **Run** or **Test run** is told "Stopped." and not
that it started or was skipped. The kind is `changed`, `stopped` when everything was
stopped, and `off` when the workflow was turned off, which is said as "This workflow was
turned off as the run started, so the run was stopped." A press on a workflow that was
off already is not stopped by that. A start waits until the
driver has taken up the stops that were pressed before it, so none of those takes
away the new run. While the store is slow to start a run, a stop waits for the
store's answer and is then taken up. Nothing new is done meanwhile, because every
step is written down first.

**Every refusal has a kind beside its sentence** (`WhyNot`), for a screen or a
phone to act on. A person reads the sentence.

| `WhyNot` | When |
| --- | --- |
| `changed` | What the person was looking at is not what is there now: another version, another question, another stop |
| `not_ready` | Something is still to fill in or fix, listed in `to_fix` |
| `off` | The workflow was turned off while the start was on its way |
| `confirm` | Something in the workflow is new to the person, who has not said yes to it. Or it starts by itself at a time, and they have not said to run it now as well. Or a test run would really do something they have not agreed to. Or a stop of everything cannot be read any more, and they have not said to go on without it |
| `stopped` | Everything is stopped |
| `limit` | A limit on runs or tries is reached, or a run is still going and this one was skipped (`StartAnswer::why_not`) |
| `gone` | The workflow, the run or the question is not there, or is over, or Sovra does nothing more with the run |
| `not_yours` | Someone else has to answer |
| `not_fitting` | What was given cannot be the answer to this question |
| `not_now` | Sovra is starting up or shutting down, or could not take, read or save it |
| `suggestion_waiting`, `already_on`, `press_used` | Not given here. They are for the switch, and for a phone's presses. `already_on` also says that no clock starts the workflow, so there is nothing to switch on |
| `not_tried` | Never given. It has its place in the messages to a phone |

Two of the desk's own kinds have one of these each, so that nobody has to read
a sentence to tell them apart: each reason a workflow stays off (`StaysOff`),
and what the desk could not do (`DeskFailure` in `DeskEvent::Failed`): `Gone`
when the desk does not have the workflow, `NotDone` when it could not read or
save it.

**What the driver refuses is said in a sentence.** The core's own words are
given a capital and a full stop ("What was asked is not what this answer was
given to."). What a database said is never shown: a store that could not be
read or written is `Failed`, with "Sovra could not read or save this run just
now. Try again." A press of **Run** is `Refused` in the same words instead, with the
kind `not_now` and the name of the press: the workflow and the chat its name was sent
in both wait for the answer to that press.

### The question before a test run

A test run changes and sends nothing, and it really looks: it reads the files and
folders a workflow names, looks things up in connected apps, and gives the AI what
was read. So the person is asked first about what of that they have not agreed to
([`first_try.rs`](../crates/sovra-core/src/workflow_desk/first_try.rs)).

- **What is asked.** `WorkflowView::ask_before_try` has one sentence for each thing,
  with every folder in full, under the line `TEST_RUN_WILL`: "This test run will:".
  It is [what a person agrees to](#what-a-person-agrees-to), against the version they
  last agreed to and cut down to what a test run does. A step that is only shown does
  not count, nor does one that needs what such a step would give. Neither do another
  **When** and raised limits. It makes no difference who chose a folder.
- **What was agreed to by putting a version to use is not asked again.** The words
  the person typed themselves are not asked about either, as before a run.
- **The yes** is `DeskCommand::LetTryRead { id, seen }`. Only a screen sends it.
  The helper's requests and a phone's messages have no form for it. It is refused
  when the workflow is no longer `seen`, the one that was on screen, and written
  down in `test_allowed` before `DeskEvent::TryAllowed` is announced.
- **It holds for exactly that workflow.** After any change, everything not agreed to
  by a run is asked about again. A yes to a test run puts nothing to use, and **Run**
  asks its own question all the same.
- **No test run goes around it.** `may_try_now` refuses with the kind `confirm` while
  `ask_before_try` holds anything. The service asks it for every test run, whoever
  asks: the window, a phone, or code inside Sovra.
- **The window** asks under the button (`Asking::TryReads`), sends the yes, and sends
  the press of **Test run** once it has heard `TryAllowed`. A yes that is refused or
  not saved starts nothing.

What a try reads goes into its journal and onto the screen. A step that writes
into a chat is shown as **Would do**. A step that asks the AI really asks it, so what the
try read goes there when the workflow gives it to that step, as in a real run. Sovra's
helper in the chat hears nothing of it: a
test runs a real try after a yes and looks through every chat line and every request
to the helper for what was read
(`a_try_waits_for_the_yes_and_what_it_reads_reaches_neither_a_chat_nor_the_ai`).

### Trying a workflow from the app

**Test run, nothing changes** starts a trial run
([Trying a workflow](#trying-a-workflow-trial-runs),
[Carrying a trial](#carrying-a-trial)) of the working copy, the workflow as
the person has it open. It needs no workflow to be on, and puts none to use.

- **The service reads the working copy from the desk**, quietly
  (`DeskReader::read`), at the moment of the press. `may_try_now` refuses the
  press unless `seen`, the hash on screen, is the working copy's hash, and
  the checker's report on it has no errors, and unless the person has said yes
  to [what it would really do](#the-question-before-a-test-run). Then the
  driver's `start_trial` is handed that copy.
- **Tries have a bound of their own**, because they count toward none of the
  workflow's limits: at most three of one workflow going at once
  (`MAX_TRIES_AT_ONCE`) and a hundred started in one day (`MAX_TRIES_A_DAY`),
  counted from the start of the person's own day. `room_for_a_try` is the
  rule. The service counts the tries in the store and starts one more under
  one lock, so many presses at once are not each the last there is room for.
  A press that has its try already is told which one, room or none.
- **A press that starts a try also watches it**, by the same rule as a press of
  **Run**.
- **Watching is `OpenRun` and `Run`, as for any run.** `RunWatch` says
  `trial`, so a screen says of the whole run that nothing changes. A step that was
  shown and not done has the state `would_do`, and its `StepView::would` is
  the core's `WouldView`
  ([Reading a trial back](#reading-a-trial-back)): the sentence, what the
  step would be given and where each value will come from, what putting it
  back would do, the answers it assumes, and its marks. For a try that has
  ended, `trial_result` says whether it worked and why not, and
  `trial_notes` says what the try did and did not check. The core bounds
  all of it: 2,000 bytes a sentence, 500 a value, 16 inputs a step, 12
  problems, one note of each kind.
- **A try's question is an ordinary question row, marked.** `QuestionRow`
  has `trial`. A card says so, and the item behind the bell is titled
  `Trying your workflow "<title>"` where a real run's is `Your workflow
  "<title>" needs you`. It stands as a line in no chat.
  It is answered with the same `Answer` command. The core hashes a try's
  question apart from a real run's, so an answer that names one is refused
  by the other.
- **`FinishWaitNow` is for a try alone.** It calls the driver's
  `finish_wait_now`, and the try goes on as the workflow says it does when
  nobody answers.
- **The desk is told how a try ended**, for the line the pane says about it. Nothing
  waits for a try
  ([What the desk remembers of a try](#what-the-desk-remembers-of-a-try)).
- **A try stays on a list until the desk has been told** (`untold` in
  `workflow_runs.rs`). It is put there when it starts, and when Sovra starts
  and finds it going or finds that it ended as the driver took it up. It is
  looked at when the driver says it ended. When notices were missed, and once a
  minute in any case, every try on the list is looked at again, so an end
  nobody announced is still heard of. (The driver announces none when the
  store fails on a run's very last entry and the run is found ended later.) A
  try that cannot be read is looked at again after a pause. One task does the
  looking, so many missed notices are one more look.

| A press of **Test run** | Answer |
| --- | --- |
| A try started | `TryAnswered` with `TryAnswer::Started { run }`: "The test run has started. Nothing will be changed." |
| This press already started one | `TryAnswer::AlreadyStarted { run }`: "This test run had already started." |
| The press cannot be told from another | Refused: "Sovra could not tell this press of Test run from another. Press Test run again." |
| What is on screen is not the workflow as it is now | Refused: "This workflow has changed since you last looked at it. Look at it again, then start the test run." |
| The checker has something to fix | Refused: "This workflow is not ready for a test run. Fix what is listed here first.", with `RunRefusal::to_fix` holding the checker's sentences, five at most and then a count |
| It would really do something the person has not agreed to | Refused, with the kind `confirm` (`waits_for_a_yes`): `This test run will: List the files in "/home/sam/Invoices". Say yes to that on your computer first.` It has at most 600 letters of whole sentences, and then "And 2 more things. Say yes to that on your computer first." When not even the first sentence fits: "This test run will do more than fits here. Read it and say yes to it on your computer first." |
| Three tries of it are still going | Refused: "3 test runs of this workflow are still going. Finish or stop one of them first." |
| It was tried a hundred times today | Refused: "This workflow had 100 test runs today, and that is the most in one day. Start one again tomorrow." |
| Everything is stopped | Refused, in the driver's words: "Every workflow is stopped until you let them run again, so Sovra did not try this one." |
| The workflow is not there | Refused, in the desk's words |

| `FinishWaitNow` on | Answer |
| --- | --- |
| An open question of a try | `FinishedNow { run, wait }` |
| A question of a real run | Refused: "This is a real run, and a real run gives every question its full time. Only a test run can be moved on." |
| A step that went wrong, which waits however long it takes | Refused: "This one waits for you however long it takes, so there is nothing to move on. Choose one of its answers." |
| A question that is no longer open | Refused, in the core's words |

The first two refusals of `FinishWaitNow` are the core's reasons
(`OnlyInATrial`, `UnknownTimer`) said for a person. The core's own sentence
for the first, "that can only be written in a trial run, and this is a real
run", speaks of the journal.

### The list of a workflow's runs, a page at a time

`ListRuns` answers from the store's `list_runs` and `count_runs`
([The list of a workflow's runs](#the-list-of-a-workflows-runs)): every run
of the workflow, tries included, ended ones too, the newest first.

- **A page is 50 runs** (`MAX_RUNS_SHOWN`). `Runs` carries the newest page
  and `older`, the count of runs after its last row, for "and 240 older".
- **`MoreRuns { workflow, after }` asks for the next page.** `after` is
  `WorkflowRuns::cursor()`, the last row a screen has. The answer is
  `MoreRuns { workflow, after, runs, last }`, and `last` says nothing older is
  left. A page is added only to a list that still ends at its `after`, so a
  page that comes twice, or late, leaves no gap and no double. A later page is
  read once and is not told again when something changes; only the newest page
  is.
- **A row** (`RunRow`) has the run, one sentence, who or what started it and
  from where (`StartedBy::words`), when it started and ended,
  whether it is in progress, whether it is a try (`trial`), whether it waits
  its turn, and whether it needs the person. For an ended run the sentence is
  the one the store keeps beside the run, so no history is read for the
  list. A run in progress is read once for its row, because only the driver
  knows whether it waits its turn.
- **A screen keeps at most 200 rows** (`MAX_RUNS_KEPT`), however many pages
  it asked for, and counts the rest in `older`. `cursor()` is then empty:
  there is no page more to ask for. When the newest page is told again,
  `RunsState` puts it in front of the older pages it already has. When the two
  do not meet, because more runs started meanwhile than a page holds, the list
  starts again from the new page and counts everything else as older.

### What a screen is told

| `WorkflowEvent` | Holds |
| --- | --- |
| `Run { run, made_from }` | `RunWatch`: who or what started it and from where, when it ended, the run's title, the version it keeps to, where it stands in one sentence (`RunSnapshot::status_words`), every step with its state, how many entries its history holds, whether it waits its turn, and why it was set aside or its history cannot be trusted. For a try: `trial`, what each step would do, and once it has ended `trial_result` and `trial_notes`. `made_from` is the workflow it was made from |
| `Latest { rows, all }` | How the runs of each workflow stand, one `LatestRun` for each that ever ran |
| `SetTimes { rows }` | For every workflow that is on and has a set time, when it starts next and the newest start that did not happen ([Starting at a set time](#starting-at-a-set-time)) |
| `Runs { runs }` | `WorkflowRuns`: the newest page of one workflow's runs as rows, how many are older, and its starts that did not happen with why |
| `MoreRuns { workflow, after, runs, last }` | The page of that list that comes after `after` |
| `Questions { questions, more }` | Every open question as a `QuestionRow`: the workflow's title, the chat it stands in as a line (`chat`), the question in words, what kind of answer it takes and the choices, what a yes lets through (`Covered::words` and `Covered::places` with the built-in catalogue), when it runs out of time, who may answer and who is asked next (`who_words`, `if_nobody_words`), the hash an answer must name, and whether it was asked in a try |
| `Standing(RunsStanding)` | How many runs are in progress, how many wait for the person, how many questions are open, and the stop that is in force while everything is stopped: its name, who did it and from where. A try in progress is counted among the runs in progress |
| `Stopped`, `Resumed`, `Answered`, `FinishedNow`, `StartAnswered`, `TryAnswered` | That the command was carried out |
| `Followed { rows, gone }` | How the runs asked for with `Command::FollowWorkflowRuns` stand, for [the line in a chat](#the-line-in-the-chat-where-the-name-was-sent), and which of them Sovra no longer has |
| `Refused(RunRefusal)`, `Failed { message }` | Why not, as a kind and in plain words. A refusal a person can put right lists what to fix (`to_fix`). One that waits for a yes to something new holds that (`new_to_agree`). The refusal of a press of **Run** names the run (`run`) when one had begun and was stopped at once |

- **A run is drawn from the version it was made from**, never from the
  workflow as it is now (`MadeFrom`). For a try that is the copy it was run on.
  It never changes, so it comes with the answer to `OpenRun`, or with the first
  news of a run that a press opened, and not again. `RunsState::made_from` gives
  it while that run is watched. When Sovra no longer has it, `NotKept` says so in
  a sentence, and the run has no steps to show.
- **A step says why it did not work** (`StepView::why`): the action's own
  reason, that it was cut off, who said no, or that nobody answered. It is one
  line of at most 500 bytes, and is there for a step that did not work, was
  refused, cannot be told, or is about to be tried again.
- **What a person said was done is not told as if Sovra had seen it.** After
  **It did happen: carry on** the step stands at `Done` and its `why` says who
  said so, from where, and that Sovra did not see it happen itself. The run's
  sentence says it too (`RunState::ending_words`) in place of "Every step that
  should run has run", in the run and in every list. A run that ended before
  this was added keeps its old sentence in the list, and says it when it is
  opened.
- **A question about a step that went wrong comes with advice**
  (`QuestionRow::advice`). Where **It did happen: carry on** is offered, nobody
  knows whether the step was done, and the person is told to look first and
  which button is right if it was. Otherwise, where trying again is offered and
  the step is shown, it says that trying again does exactly this once more. The
  sentence is written once, here: a phone gets it at the end of `trouble`.
- **Who is asked next is read from the run's own workflow**, once for each run
  that asks, with whether it is a try. Nothing about it is in the journal.
- **One small row for every workflow** (`LatestRun`): its newest run as a row, a
  try included and marked, how many of its runs are going, and whether one of
  them needs the person. It is worked out from what the store keeps beside each
  run and what the driver knows. Every row
  is told once when the service is up (`all`), and after that only the rows that
  changed. A workflow that never ran has none.
- **One run has one sentence**, in its row and in the run itself.
  `RunSummary::words` makes it from what is kept beside the run, and the run's
  own sentence is made of that. Where the run says more, the row reads the run:
  which moment it waits for, whether a step failed or nobody can tell, who
  stopped it, and what it waits its turn for. Only the newest run of a workflow
  is read, only while it stands like that, and a run that is over never is.
  All the reads of one look together take at most one second. A run that cannot
  be read by then has the shorter sentence in its row ("Waiting for its time.",
  "Needs you.", "Stopping."), the list is given all the same, and the next look
  makes the row whole.

`RunsState` folds these and sits in `WorkspaceState` as `workflow_runs`. It
is bounded: one workflow's runs (200), one run step by step, one row for each
of at most 500 workflows, and at most 100 questions with a count of the rest. It keeps how the last press of **Run**
and of **Test run** went (`last_start`, `last_try`). It never holds what a step
was given or gave back as such. The sentences in it can: the words of a
question, what a yes lets through, why a run ended and what a step of a try
would do are written with the real values.

**Notices are gathered.** The driver sends a notice for every entry a run
writes. The service marks what changed and tells the screens once, 150
milliseconds after the first notice: the watched run if it changed, the
listed workflow's runs if they did, and the questions and the standing only
when they differ from what was told last. A run that writes twenty entries
at once is a few events. A command is told at once. The driver never waits
for the service: when the service falls behind, the driver says how many
notices were dropped, and the service reads everything it shows again
instead of guessing. What changed and could not be read is read again after
the driver's own pause for a store that is busy (`retry_nap`, five seconds),
so a run that ended meanwhile is not shown as going for good, and neither is
"1 run going" when only the count could not be read.

**A run is read once for all that is told of it, and then read on.** A run
that is going may be opened, on its workflow's list, on its workflow's row and
in a chat's line. Each time the screens are told, one reading (`Reads`) serves
all of them. The driver keeps what the last four runs in progress it read add
up to (`read_back.rs`), so the next reading takes in only the entries that are
new. That is always what was read from the store, and never the state of the
task that carries the run, which is ahead of the store while an entry is being
written. When the entries do not carry on from what was read, the whole
journal is read and says what is wrong with it. An entry that was changed after
it was read shows when the run is next taken up or read whole. A run that is
over is not kept.

**Whatever the window watches, it is told how that ends.** A run that was opened
stays the one that is watched when it cannot be read just now, or when the open
questions cannot. The person is told once that it could not be read, and it is
shown as soon as it can be. Only a run that Sovra does not have is given up on.

### For whoever asks without a window

`WorkflowRuns::reader()` gives a `RunsReader`: the same service, for whoever
asks on the person's behalf and has to give the answer back, such as a paired
phone.

- **`carry_out(command)` does one command and gives back how it went.** The
  screens are told the same. A run started this way is not opened at the window.
- **`run`, `runs`, `questions` and `overview` read** and change nothing a screen
  watches or lists. An opened run comes with its workflow every time it is
  asked for. A page of runs has at most 50, a cursor for the next one and a
  count of what is behind it.
- **What was just done reads as done.** Before it answers `questions` or
  `overview`, the service takes in everything the driver has already said has
  changed.
- **When nothing was read it says which it is** (`RunsNotRead`): still starting,
  cannot run workflows at all, not there any more, or could not be read just
  now.
- **It is a person's door.** Nothing of the helper's may hold one. The type is
  private to `sovra-runtime`, and a test reads the helper's files there for its
  name.

### Starting at a set time

`workflow_runs/set_times.rs` starts every workflow that is on and has a set
time. It is one task of the service. It begins once the driver is up and ends
before it. What is due, and when to look next, is decided in the core by
`workflows/timetable.rs`, which is pure and is given the clock and the zone.
It uses the calendar of [Schedules](schedules.md) (`next_run_after`, its zones
and its rules for summer time) and has none of its own.

```mermaid
flowchart LR
    D["Desk<br/>what is on, since when"] --> L["set_times.rs<br/>one loop"]
    C["Clock and zone"] --> L
    L -- "follow, due, next" --> T["timetable.rs<br/>pure"]
    L -- "saved before and after" --> R[("Record workflow_times<br/>one for each workflow")]
    L -- "this time is due" --> S["The service<br/>start_at_its_time"]
    S -- "as a press of Run" --> V["Driver"]
    V -- "claims slot:TIME<br/>with the first entry" --> J[("Runs")]
```

- **The loop sleeps until the next time, and never longer than a minute**
  (`longest_nap`). No computer tells a program that it slept, that its clock
  was set or that its zone changed, so the loop looks. The desk wakes it when
  something is turned on or off, or another version goes live.
- **One time starts one run at most.** The time is the event the run is
  claimed under (`TriggerEventId::at_a_time`), and the store saves the claim
  with the run's first entry or not at all. The timetable is written down
  three times over a start: that the time comes, before it does; that it is the
  one being started, when several had passed; and how it went.

  | Killed | After the restart |
  | --- | --- |
  | Before the run is saved | The same time is asked for again, and starts |
  | After the run is saved, before the timetable is | The same time is asked for again. The store says it has its run |
  | After both | The next time is waited for |

  The driver counts the limit of the day and the run in the way before it asks
  the store, and after such a restart it may be counting the very run this time
  started. So a start that did not happen is written down only once the newest
  runs have been searched for that time.
- **A plan belongs to one turning on.** `since` is the moment the workflow was
  switched on (`DeskRecord::on_since`). It stays the same when a version with the same
  times goes live, or when the workflow is run by hand meanwhile, and moves when the
  times are others. The first time is after it, a start is refused when the
  desk has another `since`, and turning off and on again is a new plan, so what
  passed while a workflow was off was not missed.
- **What was missed is made up for once**, as in Schedules. Two things differ.
  The run is named after the last time that was missed and not the first, so it
  is never later than it has to be, and the times before it are written down as
  missed. A time that passes while the one before it is being started, as when
  the computer goes to sleep at that moment, has a run of its own: the first
  one began before it.
- **It says why it was missed.** A Sovra that was open keeps in memory when workflows had to
  wait and for what (`HeldTimes`). A time in such a stretch says "Sovra was locked then." or
  "Nobody was signed in to Sovra then.", on the run that makes up for it and in the list of
  starts that did not happen (`HeldUp`). Of any other time Sovra knows only that it passed:
  "Most likely Sovra was closed or the computer was asleep then." The reason is saved with
  the time. One that an older Sovra saved has none and reads as before.
- **A change of zone moves the times still to come.** A time that has come and
  is not dealt with keeps the moment it was written down with: its run may have
  started already.
- **The clock has to go evenly for a minute first** (`CLOCK_SETTLES`), when
  Sovra opens and after every jump. `ClockWatch` compares the clock with the
  time the program has been running. A difference of up to 30 seconds from one
  look to the next is a correction and changes nothing, so a time service that
  moves the clock by a second again and again holds nothing up. A clock before
  2026 is not set at all. While it settles nothing is saved and nothing starts;
  the screens are told what would be, "Due at 8:00. Starts in a moment."
  A clock that is wrong for longer than a minute is believed: one that is a
  year ahead starts one run for each workflow, and writes down the times
  between as missed. When it is put right, a plan that lies more than two times
  ahead is made anew, so the workflow does not wait a year.
- **Four start at once, and then a second passes** (`starts_at_once`,
  `between_starts`), the one that was due first before the others. The loop
  begins after the driver is up, and nothing on the way to the first screen
  waits for it.
- **The start itself is a press without a person.** `start_at_its_time` asks
  the desk whether the workflow is on and as which version, and the driver
  decides the rest. It stops the run when the workflow was turned off
  meanwhile, as `run_now` does. It never changes what a screen watches or
  lists. A store that is busy is asked again for as long as it takes; a version
  that cannot be read, or a start the driver refuses, is tried three times and
  then written down.
- **Nothing waits in a line that grows.** One time of a workflow is due at
  once. Only `overlap: queue` makes a run wait, at most `queue_at_most` of them.
- **The record** (`workflow_times`, one for each workflow, beside the desk's
  own) holds the plan and at most 50 starts that did not happen. One that
  cannot be read is planned anew from now on, and starts nothing for the past.
  Its content goes when the workflow is deleted. Should Sovra close in that
  very moment it stays, and holds nothing but times.

What the screens are told is `WorkflowEvent::SetTimes`: every workflow that is
on with a set time, when it starts next (`NextStart`) and the newest start that
did not happen while that is news. It is sent whole, and only when it differs.
The words are the core's, one function each: `NextStart::words`,
`started_by_itself_words` (through `StartedBy::words_at`) and
`NotStarted::words`. The starts that did not happen are in the list of the
workflow's runs, with the presses the driver remembers. The row on the
Workflows page and the line under an open workflow's name read the next start
from `RunsState::next_start`, which names none while everything is stopped.

Measured once on the development computer, in a debug build, with 500 workflows
that came due while Sovra was closed for two weeks, and stores that are files
and memory and not the database
(`opening_sovra_with_many_due_is_measured`): the list of workflows was there
0.2 seconds after Sovra was started, and 0.3 seconds when it was opened again
with none due. The last of the 500 had started after 127 seconds, to which the
minute for the clock is added.

### Turning off stops

The desk names each workflow it turns off, and where that was done, on a
channel it was given, and knows nothing of what listens. The service stops
that workflow's runs in progress and says so (`Stopped` with
`StopWhat::TurnedOff`). Each run's history says where the workflow was turned
off.

- **Off is for the clock.** A workflow that is off starts nothing by itself, and
  **Run** still runs it. A workflow that only runs by hand has no switch, and is never
  off.
- Turning off stops every run and every try of the workflow that goes at that moment.
  A run that is pressed after that is not stopped by it.
- A start that was on its way while the workflow was turned off never begins,
  or is stopped once it has started, also when the workflow is on again by then.
- **A stop the store does not take holds all the same.** The driver keeps it,
  the run starts nothing more, and the driver goes on writing it down
  ([Stopping](#stopping)). That it is not written yet is said with the runs
  that were stopped (`Stopped { not_stopped, .. }`).
- **The service holds that the workflow is off.** When the driver cannot say
  which runs of the workflow there are, nothing was asked of it, so the
  service asks again (`stop_turned_off`), after the driver's pause for a store
  that is busy, for as long as the workflow is off, and then only about runs that began
  before it was turned off (`stop_runs_begun_by`). The person is told once.
- **After a restart no run that turning off stopped does a step.** A stop
  that was never saved is gone with the driver that held it. So before the
  next driver is started, the service asks the desk which workflows with
  unfinished runs a person turned off, and when (`DeskReader::off_among`), and writes the
  stop into
  each of those runs itself (`stop_what_is_off`): `Resumed`, then `Stopped`,
  as a driver taking them over would. A run that was started by hand after the workflow
  was turned off is left to go on. The driver takes them up with the stop
  in them and ends them. While that cannot be written, no driver is started
  and no workflow runs, and the person is told so.
- A workflow turned off while the driver was starting has its runs stopped as
  soon as the driver is up.
- **A try is not stopped at a start.** A workflow that is off may be tried,
  so a try still going when Sovra starts again is left to go on.
- Putting a new version to use stops nothing. A run in progress keeps to the
  version it started with, which the desk still finds by its hash.

### The bell, and staying when the window closes

- **An open question is one item behind the bell.** `Deriver::observe` reads
  `Questions`: each open question is posted as `Your workflow "<title>" needs you`
  with the question cut short, under a key made from the run and the
  question. Read again, it is the same item and raises nothing. An item
  whose question is no longer in the list is taken away: it was answered, it
  ran out of time, or its run ended. `NotificationKind::Workflow` is the
  kind.
- **A run and a set time keep Sovra when its window closes.** `Residency` has
  three more counts. Two are folded from `Standing`: runs in progress that are
  not waiting for the person, and runs that are. The third is folded from
  `SetTimes`: workflows with a start still to come
  (`NextStart::is_to_come`), and none while everything is stopped. Any of them
  keeps Sovra running. Schedules and messaging are not counted there
  themselves; only what they start is, such as a reply being written. A set
  time is counted, unlike a schedule, because a person who turned a workflow on
  expects it at its time with the window closed. A run is counted directly,
  because it can wait for days with nothing else running. A run does not end when Sovra
  quits, so it is not in the list of what quitting stops (`will_stop`). It is
  in the second list, what goes on when Sovra is opened again (`will_go_on`),
  and an update does not ask about it. The same holds for a set time: one start
  makes up for what is missed meanwhile.

### What is proven, and what is not

- `crates/sovra-runtime/tests/workflow_runs.rs` drives the real desk and
  driver through `Client`, with a store in memory and a runner that is a
  script: every command, every refusal, every way a press can go, what is new being
  asked about once, turning
  off, a new version put to use during a run, the bell item appearing and
  going, many entries told as a few events, missed notices, commands that
  arrive while Sovra starts up, and a restart.
- The same file shows that an opened run keeps the version it started with
  while the workflow is changed, that a run that writes many entries is a few
  `Latest` events, and that every row is the same after a restart. The reader's
  own tests are beside it, in `workflow_runs/reader/tests.rs`.
- **Set times.** The rules are tested in `workflows/timetable/tests.rs`, with a
  clock and zones of their own: summer time both ways, another zone, a clock set
  back, years closed, a clock in 1970 or a year ahead, one that is corrected a
  little every 30 seconds, and hundreds of clocks that jump at random, after
  each of which no time has had two runs. `tests/workflow_runs/set_times.rs`
  shows the loop through `Client`, on a clock the tests move: a start as it was
  switched on, that moves no screen; two at the same moment; a Sovra killed before
  and after the run is saved; every reason for no start; a disk that takes
  nothing; and 500 due at once. No test waits for a time to come. The loop is
  not tested on the real database, and no test puts a real computer to sleep.
- The database crate's tests open a folder whose rows are in the form before
  this one and get the same latest runs as from a fresh one.
- `crates/sovra-app/tests/workflow_runs.rs` does the same on the real
  database, opened once and handed out as both stores. A workflow is built
  by edits, put to use, run and answered. Then Sovra is stopped dead after
  each of the run's ten entries, and a new one on the same folder finishes
  the run every time, with the note saved once. The same press delivered
  again after a restart is told the run it started. Stopping everything
  holds after a restart.
- **"Stopped dead" is the store and the runner going away**, not the process
  being killed: from that entry on nothing is written and nothing is done,
  and the runtime is then shut down. A killed process is proven in the
  database crate's own tests.
- **The runner in those tests is a script**, so that a test can stop it at
  an exact entry and count what reached the world.
- Two more tests in `sovra-app` start Sovra with what the app itself hands
  over, the real runner and `LocalWorkflowFiles` on folders on the disk. A
  workflow makes a folder, saves a note and writes a line: the folder is
  there, the note is under Artifacts once, the line is in the workflow's own
  chat, because the run was started from no chat, and both are still there after a
  restart. Another test runs one from a chat of a project the person is typing in, and
  the line is there.
- **Locking and encryption** (`tests/workflow_runs/locked.rs`): Sovra is started with the
  app's own `memory.rs`. A workflow runs after encryption was turned on, after a restart and
  an unlocking, and after it was turned off, and earlier runs are there each time. After a
  failed attempt what is saved can be used without a restart. While Sovra is locked or nobody
  is signed in nothing is carried out, answered, listed or made, and no screen and not the bell
  hears of a workflow, also from the start. What the disk holds when a step is carried out is
  shown by opening a copy of it.
  With the app's own file actions, words that only the test's workflows hold are looked for in
  every file under Sovra's folder and in its log: none is found while encryption is on. The
  power goes while encryption is turned on, and off, with memory moved and the records not:
  after the next unlocking nothing can be read, the run goes on and no file step is repeated.
- **Phones and chat while nobody is signed in** (`tests/workflow_phone.rs`): a paired phone's
  requests and the helper's tools reach no workflow, and do again after signing in.
- **A question in a chat** (`tests/workflow_runs/in_a_chat.rs`): the question and its
  answer stand in the chat the run was started from, and a try writes in no chat.
  A second workflow is pointed at Sovra's own folder: its step is refused
  with "Sovra keeps its own files there, so a workflow cannot use that
  folder.", the run asks what to do, and nothing is made or said.
- **The line in `sovra-app`'s `main.rs` that builds `LocalWorkflowFiles` is
  not run by any test.** The tests build the same thing with a folder of
  their own. That the app's data folder really holds everything Sovra keeps
  is read from the code, not proven.
- **Trying, through `Client`** (`tests/workflow_runs.rs`): a workflow that is
  off is tried, its question is marked and is `Trying your workflow "<title>"` behind the
  bell, every step shows what it would do, the runner is asked for nothing,
  and the desk notes that the try worked. Every refusal of a press of **Test
  run**. A workflow that is on is tried beside a real run of it. A try's
  question is moved on now and a real run's is refused. A yes that names a
  try's question is refused by the real run asked the same thing, and the
  other way round, and nothing runs because of it. The list of runs is read
  over two pages, with tries marked and no run twice or left out.
- **What is noted of a try, through `Client`** (`tests/workflow_runs.rs`): a try
  that ends after the workflow was changed does not count for what it is now;
  of two tries at once one that worked is enough, whichever ends first; a try
  waiting for an answer has not worked, and silence counts as the workflow
  says; a try a restart cut short never counts, and one that worked still does
  after a restart; twenty-four tries that end together, through a driver that
  keeps one notice, are all heard of; so is one whose store failed on its last
  entry; a try that ends while no run can be
  read is shown and noted once runs can be; a try the desk cannot save does
  not count, and the person is told.
- **Putting to use and switching on, through `Client`** (`tests/workflow_desk.rs`):
  nothing waits for a try, a workflow is switched on once the person said yes to what it
  does, a change with something new in it waits to be made live, a workflow is put to use
  as it was seen and remembers the chat, and a Sovra with nothing that runs workflows
  still keeps them. The rules themselves are tested in `sovra-core`.
- **A try with the real runner on the real disk** (`sovra-app`): a workflow
  that makes a folder, saves a note and writes a line is tried. The folder
  does not exist afterwards, no note is under Artifacts, no line was
  written, and what the first step would do names the folder in full.
- The counts that keep Sovra running are tested as pure folding. No test
  closes a window with a run in progress.
