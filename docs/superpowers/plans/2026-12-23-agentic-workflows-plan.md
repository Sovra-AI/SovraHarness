# Agentic workflows plan

Date: 2026-12-23. Baseline: Sovra `main` at `4442c3f2` (0.62.0).
Evidence and sources: [research](2026-12-23-agentic-workflows-research.md).

**Nothing in this plan is built.** It is a design and an order of work. Guides
describe what Sovra does today; the open work this plan creates is listed in
the [roadmap](../../roadmap.md#workflows). Statements about current code were
read from the baseline commit and carry file references. Statements about
outside systems carry a source and a confidence in the research file.

## The outcome

A person describes or assembles a piece of repeatable work once: "when an
invoice arrives, read it, check it against the order, ask me if the amount is
over 500, then file it and tell the supplier". Sovra then does it every time,
the same way, survives a restart in the middle, asks a person at the points
that matter, can put things back when a later step fails, and keeps a record
that someone else can check.

The same engine has to serve a parent automating the house and a compliance
officer in a bank. The difference between them is policy and deployment, not a
different product.

Three rules from the product decide most of the design:

- **Sovereign.** Everything runs on the person's own computers. No Sovra cloud,
  no account, and no open port is needed for any feature in this plan.
- **One binary.** The engine is compiled in. It adds no server, no second
  database, and no language runtime.
- **Simple enough for anyone.** A person with no technical knowledge can build,
  test, turn on, watch, stop and undo a workflow without learning a new
  vocabulary.

And one rule from the request: safety must not depend on what a prompt says. A
model is a part that is called, never the place where permission lives.

## The short version

| Question | Answer |
| --- | --- |
| What is a workflow? | Data, not a prompt: a typed, versioned list of steps with a fixed shape, checked before it can be turned on. |
| Where does the model fit? | Inside single steps, with typed inputs and outputs. It cannot add steps, change the order, or grant itself anything. |
| How does it survive a crash? | A journal. Each step's result is saved before the next begins, and a restart reuses saved results. |
| What about steps that change the world? | Each one declares whether it can be repeated safely, undone, or neither. The engine retries, undoes, or stops and asks, according to that class. |
| How are people asked? | One durable approval record that survives restarts and reaches the bell and paired phones. Fewer, better questions, shown with the exact action. |
| What stops prompt injection? | Steps receive only the tools they declare; every effect passes one gate; data carries labels for "came from outside" and "private", and the gate refuses or asks when those meet an outbound action. |
| How is it built by a beginner? | A plain **When / If / Do** step list first. Describing it in words produces a draft. A map view is optional. |
| Where does it run? | In the desktop app, in the background, or on an always-on home or office computer in a windowless mode managed from the desktop or a phone. |
| How does it fit a regulated company? | A signed policy file tightens the same gate; the run record is tamper-evident and exportable; approvals can require a second person and a re-entered password. |
| What is copied from n8n? | Ideas only: triggers, steps, sub-workflows, error paths, approvals. No code, no expression language, no script nodes. |

## What exists today

Read from the baseline commit. Details and more references are in the
[research file](2026-12-23-agentic-workflows-research.md#what-sovra-has-today).

**No workflow engine exists.** There is no workflow type, no step graph, no
general journal, and no `saga`, `compensation` or `webhook` code.

Pieces the engine builds on:

| Piece | Where | Why it matters |
| --- | --- | --- |
| Schedules: pure `tick`, a single worker, save-before-dispatch, overlap and missed-run rules | `crates/sovra-core/src/schedules.rs`, `crates/sovra-runtime/src/schedules.rs` | The time trigger and the "save, then act" habit already exist. A scheduled run does one thing. |
| Leased job queue with attempts, `retry_at` and abandoned-lease recovery | `crates/sovra-core/src/memory/ingestion.rs`, `crates/sovra-store-surreal/src/ingestion.rs` | Proof that the embedded store runs a durable queue in transactions. |
| "Unfinished" record for coding work: a change-making step is recorded as it begins; after a restart a person presses **Carry on** | `crates/sovra-core/src/code/unfinished.rs` | The right behavior for a step whose outcome is unknown. |
| Pure reducers folding events into state | `sovra-core` throughout | A workflow run is the same pattern: state is a fold over its journal. |
| Tool-call hook on every helper loop | `harden` in `crates/sovra-adk/src/work_log.rs` | One place where every tool call a helper makes can be checked. |
| Sealed box for plugin code: no files, clock, randomness or processes; exact-host HTTPS only; fuel, time and memory caps | `crates/sovra-wasm`, `crates/sovra-core/src/plugins/code.rs` | Code steps already have a sandbox whose safety comes from what it was never given. |
| Hash-bound, single-release approval with approver identity | `crates/sovra-core/src/swarm/egress.rs` | Exists and is tested, but nothing in the app calls it. |
| Signed, hash-chained, witnessed history | `crates/sovra-core/src/swarm/ledger.rs` | Wired only to Groups. Its events cover stored and read items, not tool calls or approvals. |
| Typed approvals for GitHub, coding agents, terminal, screens, messaging | Five separate decision types | Each is sound alone. There is no shared approval type and no shared policy. |
| AG-UI event stream for teams | `crates/sovra-core/src/agui.rs` | The stream a run view should use. |
| Artifacts with versions and soft delete | `crates/sovra-core/src/artifacts.rs` | A home for workflow definitions. |
| Staying alive with the window closed while work runs | `crates/sovra-core/src/residency.rs` | Where "a workflow is on" would keep Sovra running. |
| Node graph with pan, zoom and drag; lane board with drag-and-drop; live step list | `memory_view/graph.rs`, `projects_view/board.rs`, `work_log.rs` in `sovra-ui` | Building blocks for the map view and run view. |

Gaps that this plan has to close:

- Approvals live in memory and are lost on restart. Unattended runs cannot wait
  for a person.
- In chat, tools from connected services, plugin tools, and Google and
  Microsoft writes run with no approval card.
- Untrusted content is only labelled in prompt text. Nothing tracks it.
- There is no record of what a helper did that a third party could trust.
- Sovra has no long-running windowless mode and does not start with the
  computer. Schedules do not keep it alive after the window closes.
- There is no trigger from a device, a file change, or an inbound web request.
  Plugin code is refused local-network addresses, so it cannot reach a home hub.
- Local profiles are not a security boundary, the store is not encrypted by the
  app, and there is no global offline switch.

## What a person sees

### Where it lives: the My AIs slot

The owner's decision: the information on **My AIs** moves into **Models**, and
that place in the sidebar becomes **Workflows**.

My AIs today is small: the saved chat AI with **Chat** and **Change AI**, the
thinking level, and a different AI per question difficulty with the optional
Laya download (`my_ais_view.rs`, `ai_tiers_view.rs`). Models is a large catalog
with filters and prices.

Recommendation for the move, so a beginner does not lose the simple page:

- **Models opens on the simple part.** The top of Models becomes "Your chat AI"
  with exactly what My AIs shows now. The catalog sits below it under
  **Browse all models**. A beginner sees one AI and one button; the catalog is
  one click away.
- **Nothing is lost on a phone.** A paired phone reaches every My AIs control
  through **More → My AIs**. That entry has to move with the page, in step
  with the phone apps.
- **Old places keep working.** A saved "last open page" of My AIs opens Models.
  The skills that open My AIs today, such as `/agents`, open Models at that
  section.
- This move is its own change with its own tests and version, before any
  workflow code. It touches `NavTab`, the sidebar, translations, the guides
  that link to `models.md#my-ais`, and the layout tests.

### Words

| Idea | Word on screen | Never shown |
| --- | --- | --- |
| Workflow | **Workflow** (see [decision 1](#decisions-for-the-owner)) | pipeline, DAG, graph |
| Trigger | **When** | trigger, event source, webhook |
| Condition | **If** / **Otherwise** | branch, predicate, expression |
| Action | **Do** | node, operation, call |
| Agent step | **Ask a helper** | agent, persona, sub-agent |
| Classifier step | **Decide** | classifier, LLM call |
| Approval | **Ask me first** | human-in-the-loop, gate, interrupt |
| Compensation | **Undo** / **Put it back** | saga, rollback, compensating transaction |
| Dry run | **Try it** | simulate, sandbox, staging |
| Enable | **Turn on** | deploy, activate, publish |
| Journal | **History** | log, trace, journal |
| Grants | **What this can do** | scopes, permissions, capabilities |

### The journey

1. **First visit.** The page says in one sentence what a workflow is, shows
   three examples a person can open and change ("Morning summary", "File my
   invoices", "Tell me when the washing is done"), and one field:
   **Describe what you want done**.
2. **Build.** A draft appears as a short list of sentences with blanks:
   *When* a new file appears in **Invoices** · *Do* read the file · *If* the
   total is more than **500** · *Ask me first* · *Do* move it to **Paid**.
   Every blank is a picker. Values from earlier steps are picked from a list
   ("the invoice total"), never typed as a formula.
3. **Read what it can do.** A card titled **What this can do** is written from
   the steps, not by a model: what it reads, what it can change, where it can
   send, and when it will ask. Warnings appear here in plain words.
4. **Try it.** **Try it** runs the workflow on a sample with every change and
   every send shown as "would do", not done.
5. **Turn on.** A separate switch. It is disabled, with the reason beside it,
   until the checks pass and one try has succeeded. The assistant can never
   press it.
6. **Watch.** A run shows its steps as they happen. **Stop** is always visible.
7. **Needs you.** A waiting question appears on the bell, on the workflow, and
   on paired phones. It survives closing Sovra.
8. **When it goes wrong.** The run says which step failed, what was already
   done, and what was put back. The choices are **Try again from here**,
   **Put it back**, and **Leave it**. Sovra may suggest a fix as a change the
   person reviews.
9. **History.** Every run, what it did, who approved what, and which version of
   the workflow it used.

Every state gets a design before code: first use, empty, loading, running,
waiting, done, failed, stopped, undone, and "Sovra was closed while this was
running". Drafts are kept automatically. Deleting a workflow is soft and asks
twice, like other saved work.

### List first, map second

The default editor is a vertical list of steps. A free canvas of boxes and
wires is the look people associate with n8n, but the controlled evidence for
non-programmers favors guided, rule-style building: in the one comparison
found, a guided builder produced fewer errors than both a block editor and a
chatbot, and an earlier study found a wired data-flow view lowered performance
and satisfaction. That comparison is small and predates current models, so
this is a default, not a ban
([evidence](2026-12-23-agentic-workflows-research.md#building-for-non-technical-people)).

- The list is the only editor below the Expanded width class and at large text
  sizes. It reads top to bottom, works with a keyboard and a screen reader, and
  each step is one sentence.
- **Map** is a second view of the same workflow for larger ones, available from
  the Expanded width class. It reuses the existing graph drawing. It shows and
  rearranges; it does not allow shapes the list cannot express.
- Both views edit one definition. There is no "advanced mode" with different
  rules.

### Describing instead of building

- The assistant builds through small checked operations ("add a step", "set
  this blank"), not by writing a whole file. n8n abandoned one-pass generation
  for this reason, and a 2025 study found 89% of model-written workflow files
  had at least one defect, many catchable by static checks.
- The checks run before the person sees the draft.
- The person always reads the generated plain sentences and the **What this can
  do** card, which come from the definition. A model's own summary of what it
  built is never the only description.
- **Try it** and **Turn on** stay with the person.

### From a document to a workflow

A person can hand Sovra a written procedure, such as an onboarding checklist
or a standard operating procedure, and ask for a workflow.

- The draft keeps a link from each step to the paragraph it came from, so a
  reviewer can check step against text.
- Anything the document leaves open becomes a visible question in the draft,
  not a guess.
- In a company, the document and the workflow version are recorded together so
  a later reader can see which procedure the workflow implemented.

### Layout and access

The page follows the existing rules: sizes from tokens, decisions from the
container width, the list as the main pane, the step editor as a detail pane
that undocks below Expanded, and tests at 640×420, at 2560 pixels wide, and at
200% text. Every new control gets a stable ID, an accessible name and
`.test_support()`. Questions that appear on their own are marked to be read
out by a screen reader.

## The workflow model

### A fixed shape

A workflow is a tree of steps, not a free graph: a sequence, with **If**,
**For each** and **At the same time** blocks that contain sequences. There are
no arbitrary wires and no cycles.

This is a deliberate limit. A tree can be read as sentences, checked for
termination, ordered for undo, and shown as a list on a small screen. Loops
exist only as **For each** over a list with a cap and **Repeat until** with a
cap.

### Steps

| Step | What it does | Model inside? | Can change the world? |
| --- | --- | --- | --- |
| **When** | Starts a run: by hand, on a schedule, on a message, on a file change, on a device event, when another workflow finishes | No | No |
| **Do** | One typed action: a built-in action, one tool of a connected service, an account operation, a message, a saved artifact | No | By its declared class |
| **Ask a helper** | A bounded helper loop with only the tools this step lists, returning a typed result | Yes | Only through listed tools, each through the gate |
| **Decide** | A model with no tools reads content and returns a yes/no, one choice from a list, a number, or short named fields | Yes | No |
| **Team** | The existing team turn, with its existing limits | Yes | Through the gate |
| **Code** | One tool from a plugin the person has allowed, run in the sealed box | No | Only through declared hosts |
| **Ask me first** | An approval, a choice, or a short form | No | No |
| **Wait** | For a time, until a time, or until something happens, with a limit | No | No |
| **If / Otherwise** | Chooses a branch from a fixed set of comparisons | No | No |
| **For each**, **At the same time** | Bounded repetition and bounded parallel branches | No | No |
| **Run another workflow** | A sub-workflow with its own grants, never wider than the parent's | No | Through the gate |
| **Stop** | Ends the run with a message | No | No |

### Passing data without a formula language

n8n's worst flaws in 2025 and 2026 came from its expression language and its
script steps: repeated escapes from in-process sandboxes, several rated 9.9.
Most needed a signed-in user who could edit a workflow, which means that in
n8n "may edit a workflow" came to equal "may run code on the server". One
further flaw, rated 10.0, needed no sign-in at all
([evidence](2026-12-23-agentic-workflows-research.md#lessons-from-n8n)).
Sovra's engine therefore has no expression evaluator at all.

- Every step declares the shape of its result.
- A later step refers to an earlier result by a path chosen from a picker.
  Stored, that is data: which step, which field.
- Text can include those references as plain substitution. Nothing is
  evaluated.
- **If** offers a fixed set: equals, contains, is more than, is empty, is one
  of.
- Anything beyond that is a **Decide** step or a **Code** step in the sealed
  box. There is no JavaScript or Python step.

### Limits every workflow has

Maximum steps per run, maximum repeats per loop, a time limit per step and per
run, how many runs may overlap (skip or queue, as Schedules do today), and
budgets: model spend, calls per tool, and messages sent per run. Defaults are
low and visible. A run that hits a limit stops and says which one.

### Stored form

- A definition is JSON with a schema version, stored as a new artifact kind,
  **Workflow**. That gives it versions, soft delete, saving, and sharing a copy
  through Groups without new machinery.
- Its identity is the hash of its canonical form. A run records the hash it
  started with and finishes on that version even if the workflow is edited.
- The file never contains a secret or the name of a credential. It names the
  connection kind it needs ("a Google account"), and the person links their
  own when they import it. n8n exports include credential names and IDs; this
  format does not.
- Sovra owns the format. Ideas are taken from the CNCF Serverless Workflow
  specification and the Open Agent Specification; an export to one of them can
  come later. n8n's license forbids embedding or copying its code, and this
  plan uses none.

## The engine

### A journal and a pure reducer

```mermaid
flowchart LR
    UI["sovra-ui<br/>Workflows page"] -- Command --> RT["sovra-runtime<br/>workflow driver"]
    RT -- Event --> UI
    RT --> CORE["sovra-core<br/>definition, checker,<br/>reducer, gate"]
    RT --> J[("journal in the<br/>embedded store")]
    RT --> ADK["sovra-adk<br/>helper steps"]
    RT --> BOX["sovra-wasm<br/>code steps"]
    RT --> AD["adapters<br/>accounts, services,<br/>messaging, home"]
```

- A run is a list of journal entries: started, step planned, step finished,
  step failed, wait opened, wait answered, timer set, timer fired, undo
  started, undo finished, refused by policy, stopped, finished.
- The run's state is a fold over those entries, computed by a pure function in
  `sovra-core`. A second pure function takes the state and the definition and
  returns what to do next. Neither reads a clock or does IO; the time is
  passed in, as the schedule rules already require.
- The driver in `sovra-runtime` performs what the reducer asks for and appends
  the outcome. Each append is one transaction.

Because the control flow is data interpreted by a pure function, the engine
avoids the hardest rule of code-based engines such as Temporal and DBOS, where
the author must write deterministic code. Here the person cannot write
non-deterministic control flow; only step results vary, and those are recorded.

This is the checkpoint-and-reuse design shared by DBOS, Inngest, Obelisk and
Restate, not full history replay
([evidence](2026-12-23-agentic-workflows-research.md#durable-runs)).

### What happens to a step

```mermaid
sequenceDiagram
    participant D as Driver
    participant J as Journal
    participant G as Gate
    participant T as Tool or helper
    D->>J: step planned, with its repeat-safe key
    D->>G: may this step do this, with this data?
    G-->>D: allow, ask, or refuse
    D->>T: call
    T-->>D: result
    D->>J: step finished, with result and labels
```

No engine can promise that an outside effect happens exactly once: a crash can
land between the call and the saved result. Every engine studied says so.
Honest handling depends on the step's class.

| Class | Meaning | After a crash mid-step | On a later failure |
| --- | --- | --- | --- |
| **Reads** | Changes nothing | Run again | Nothing to do |
| **Repeat-safe** | Doing it twice equals doing it once (the service accepts a key, or the action sets a value) | Run again with the same key | Undo if it has one |
| **Can be undone** | Has a declared opposite action | Check, then run or ask | Run the undo |
| **Final** | Cannot be undone or safely repeated: a sent message, a payment, an unlocked door | **Do not repeat.** Park the run and ask: "Sovra cannot tell whether this happened" | Cannot be put back; the run says so |

- The class comes from the tool, not from the workflow author. Built-in tools
  declare theirs in `sovra-core`. A connected service's own hints are treated
  as claims: they can make a tool stricter, and can relax it only when the
  person confirms.
- A tool with no known class is treated as **Final** and as sending data out.
- The repeat-safe key is derived from the run and the step, so a retry carries
  the same key.

### Recovery

- On start, the driver finds runs that were in progress and resumes each from
  its journal. Finished steps are not run again.
- One Sovra owns a data folder, so one driver owns every run. The journal
  carries an owner counter so a stale driver cannot write after a newer one
  has taken over.
- Waiting takes no resources. A run waiting for a person or a timer is only
  rows in the store.

### Storage

A `WorkflowStore` port in `sovra-core`, implemented in `sovra-store-surreal`
beside the existing job queue: runs, journal entries, open waits, timers.

The alternative is a ready-made library. `durare` and Microsoft's `duroxide`
are Rust libraries that journal to SQLite. Both are young, both would add a
second database and a C build, and neither matches the rule that `tokio` lives
only in `sovra-runtime`. The journal is small enough to own.

One thing must be proven before building on it: that a committed transaction
in the embedded SurrealKV store survives a power cut. That is
[spike 1](#phase-0-decisions-and-spikes).

## Undo and failure

The saga pattern, from database research in 1987, replaces one long
transaction with a sequence of steps that each have an opposite. Its known
shape applies directly
([evidence](2026-12-23-agentic-workflows-research.md#undo-and-the-saga-pattern)):

```mermaid
flowchart LR
    A["Steps that can<br/>be undone"] --> B["Ask me first<br/>(if needed)"]
    B --> C["The one Final step"]
    C --> D["Repeat-safe steps,<br/>retried until done"]
```

- **Undo is deterministic.** When a run fails, the engine reads the journal and
  runs the declared undo of each finished step, newest first unless the
  workflow states another order. It never asks a model to work out how to
  recover.
- **The undo is recorded before the action.** The journal entry that plans a
  step already names its undo, so a crash straight after the action cannot
  leave an effect with no recorded way back.
- **Undo is a new action, not a rewind.** It reverses the effect as far as the
  service allows and does not always restore the exact earlier state: a
  refunded payment is not a payment that never happened. The run says which.
- **Undo actions are declared by the tool**: "delete the draft" for "create a
  draft", "move it back" for "move the file". A workflow author picks from
  them; they are not invented at run time.
- **The checker orders the risk.** It warns when a **Final** step is followed
  by a step that can fail and cannot be retried safely, and suggests moving
  the Final step later or adding **Ask me first** before it.
- **Missing undo is never assumed away.** A 2026 research system for agent
  compensation treats a tool with no known undo as having no side effects.
  Sovra does the opposite: no undo means **Final**.
- **A failed undo stops and asks.** The run shows exactly what is done, what
  was put back, and what was not.
- **Some things cannot be undone at all.** Something read cannot be unread, and
  a message cannot be unsent. The design does not pretend otherwise; this is
  why the gate below controls what reaches a step in the first place.
- **No isolation.** Two runs can touch the same thing at once. Workflows get a
  "one at a time" setting by default, and the checker flags two workflows that
  write to the same place.

For people, all of this is one button, **Put it back**, with a list of what it
will and will not restore before they press it.

## Asking a person

### One durable record

An approval is a journal entry, not a channel held in memory. It records what
is being asked, the exact content it covers, who may answer, when it expires
and what happens then.

- It survives restarts and shows on the bell, on the workflow, and on paired
  phones.
- An answer is bound to the hash of what was shown, and is used once. This is
  what `EgressGate` in `sovra-core` already implements and nothing calls.
- Every wait has a time limit and a declared result when it passes: refuse
  (the default), skip, or ask someone else.
- The answer, the person, the time and the content hash go into the history.

This matches how the open protocols model a pause. AG-UI ends the run with an
"interrupt" outcome and resumes with a new run that answers every open
question. MCP's current revision returns an "input required" result that the
client answers in a follow-up request. A2A has explicit "input required" and
"auth required" states. One internal record maps to all three at the edges
([evidence](2026-12-23-agentic-workflows-research.md#asking-a-person)).

### Fewer, better questions

Asking about every action does not work. Anthropic reported that people
approved about 93% of permission prompts in its coding tool, and that
attention falls as prompts multiply. Meta, the CaMeL authors and OWASP all
name unread approvals as a failure of approval-based safety
([evidence](2026-12-23-agentic-workflows-research.md#approval-fatigue)).

So the design reduces questions by construction, then makes each one count:

- **Most steps never ask**, because they cannot do harm: they read, decide, or
  act inside what the workflow was built to do.
- **Ask at the Final step**, once, with everything gathered before it shown
  together, in place of one question per step.
- **Show the real thing**: the message as it will be sent, the file and where
  it goes, the amount. The description is written from the action by fixed
  rules, never by the model that proposed it.
- **Standing permission is narrow and exact.** "Always allow sending this
  report to this address" binds to that workflow version, that action and that
  destination. A change to any of them asks again.
- **Risk decides, not habit.** Locks, payments, deletions, and anything sent to
  a new destination ask regardless of history.
- **Stage, then commit**, where the tool allows it: prepare drafts, then ask
  once to send them all.

### A regulated signature

For records that need an electronic signature, an approval click is not
enough. United States rule 21 CFR Part 11 requires the signer's name, the time
and the meaning of the signature, linked to the record, and two components
such as an ID and a password at the first signing in a session. Company policy
can require this mode for chosen steps: re-enter the password, pick the
meaning, and the signature is bound to the content hash.

## Safety by construction

### The threat

A model cannot reliably tell instructions from data. Text it reads from a web
page, an email or a file can redirect it. The published position of the people
who study this is consistent: detection and careful prompting give no
guarantee, and the dependable defenses limit what an agent that has read
untrusted text is able to do
([evidence](2026-12-23-agentic-workflows-research.md#safety-enforced-by-design)).

Two documented incidents show the shape. In EchoLeak (2025), one email made
Microsoft 365 Copilot send out internal data with no click, past a
prompt-injection classifier and through an allowed domain. Anthropic described
a case where a planted file made its own agent upload data through an allowed
address while the sandbox held.

### Six rules, none of which is a prompt

**1. The plan is fixed before untrusted data is read.** The workflow is the
plan. A helper inside a step cannot add a step, reorder steps, or start
another workflow that the definition does not name. This is the "plan then
execute" pattern, and it comes free from the workflow being data.

**2. A step has only what it declares.** A helper step is built with the tools
listed on that step and nothing else. A code step gets the imports and hosts
its plugin declared. Access that was never handed over cannot be talked into
use.

**3. One gate for every effect.** Every read of private data, every change and
every send passes one pure function in `sovra-core`:

```text
decide(who, workflow, step, tool, class, destination, labels on the data, policy)
  -> allow | ask (why) | refuse (why)
```

It is called by the driver for **Do** steps and from the existing tool-call
hook for helper steps, so a helper cannot reach a tool around it. The gate's
answer and reason are journaled.

**4. Data carries labels.** Every value in a run carries where it came from:

- **From outside**: web pages, inbound messages from anyone but the owner,
  email bodies, files from elsewhere, results from connected services.
- **Private**: the person's files, memory, accounts and saved work.

Labels follow data through steps. The gate applies a built-in floor that
policy can tighten and nothing can loosen:

- A helper step that has read **from outside** content and holds **private**
  data may not call a tool that sends data out or makes a **Final** change
  without **Ask me first**. This is Meta's "Rule of Two" and the "lethal
  trifecta", enforced by the engine.
- A destination (a recipient, an address, a web address) taken from **from
  outside** data is refused or asked about. Destinations come from the
  workflow definition or the person.
- The checker finds these combinations when the workflow is saved and explains
  them on the **What this can do** card, with the fix offered: split the step.

**5. Untrusted text is read in quarantine.** The **Decide** step is a model
with no tools. Its answer must fit a declared type. A yes/no or a choice from
a list carries so little information that an attacker can at most pick one of
the branches the author already wrote; such results are treated as safe for
choosing a branch. Free text stays labelled **from outside** wherever it goes.
This is the dual-model pattern. Treating low-information typed answers as safe
is an idea the FIDES paper proposes and does not evaluate, so
[spike 3](#phase-0-decisions-and-spikes) tests it before the engine relies on
it, and policy can switch it off.

**6. Secrets never enter a step.** A step asks the runtime to make a call; the
runtime attaches the credential. Helpers, plugin code and workflow files never
see a key or a token. This is already how account tools work, and it extends
to code steps as a brokered call.

### What a destination allowance means

An allowance is not "this domain is fine". Both incidents above went out
through an allowed domain. In this design an outbound allowance names the
operation, the destination and the account: "send a Telegram message to me",
"create a draft in my mail". The existing sealed-box rule of exact hosts stays,
and each workflow's full list of destinations is shown on its card.

### Code steps

- Only the sealed box. Its existing limits apply: a fresh copy per call, no
  files, no clock, no randomness, no processes, declared hosts only, fuel,
  time and memory caps.
- The lesson from n8n is that sandboxes built by filtering a dynamic language
  inside the main process keep failing as the language changes. The sealed box
  is the other kind: the code has no way to name what it was not given.
- A step's typed contract comes from the plugin's declared tool, so the engine
  validates inputs and outputs.
- The sandbox is one layer. The interpreter must be kept patched, and hub
  deployments add the operating system's own confinement.

### A record others can trust

The signed, hash-chained history that Groups use gains events for automation:
run started and finished, step started and finished with hashes of input and
output, question asked and answered and by whom, refusals by the gate, the
workflow version, the model used, and whether a person or the engine started
the action.

- The chain stores hashes. The content stays in the journal under the
  retention setting, so deleting old content does not break the chain.
- On one computer, a hash chain shows accidental or partial tampering but
  cannot stop someone who controls the whole machine from rewriting all of it.
  A second witness closes that gap: a paired phone or other group computers
  co-sign checkpoints, which Groups already do for their own history.
- A run's record can be exported as a file a reviewer can verify without Sovra.

### Check against the OWASP agentic list

| OWASP risk (2026 list) | What answers it here |
| --- | --- |
| Agent goal hijack | Fixed plan; quarantined reading; labels and the floor rule |
| Tool misuse | One gate; per-step tools; classes; budgets |
| Identity and privilege abuse | Each workflow has its own grants; brokered credentials; sub-workflows never wider than the parent |
| Supply chain | Plugin code approved by package hash; no code outside the sealed box; signed updates |
| Unexpected code execution | No expression language; no script steps; sealed box only |
| Memory and context poisoning | Labels persist into memory writes; a workflow's memory writes are attributed to it |
| Insecure communication between agents | Typed handoffs inside the engine; sender proven by the connection, as coding agents already do |
| Cascading failures | Limits, budgets, overlap rules, undo, and stopping on the first refusal |
| Human trust exploitation | Fewer questions; real content shown; descriptions not written by the model; signed history |
| Rogue agents | A helper cannot outlive its step, widen its tools, or turn a workflow on |

### What this does not solve

- **Wrong text.** If a summary is manipulated but triggers no action, the gate
  has nothing to refuse. Labels are shown beside such content so the person
  knows its origin.
- **A person who approves without reading.** The design lowers how often this
  matters; it cannot remove it.
- **Side channels** and anyone who controls the computer itself.
- **Prompt injection is not solved by this or any published design.** The
  authors of CaMeL, the best-known design of this kind, say so themselves.
- **Usefulness has a cost.** In its authors' tests CaMeL completed 77% of
  benchmark tasks against 84% undefended, and used about 2.8 times the input
  tokens on the median task. Some workflows will need a split or an approval
  that a looser tool would not ask for.

## Helpers, tools and code talking to each other

| Link | Today | Plan |
| --- | --- | --- |
| Helper to helper, inside a workflow | Team members share a transcript under a Conductor | A typed handoff: one step's typed result is the next step's input, carrying its labels. Free conversation stays inside a **Team** step with its existing caps. |
| Workflow to tools | MCP client over Streamable HTTP and local programs; no approval per call in chat | Each tool becomes a **Do** action with a class, through the gate. The protocol version is pinned. A server's request for input becomes a durable **Ask me first**. |
| Workflow to code | Sealed-box plugin tools | **Code** step with a typed contract and brokered calls. |
| Workflow to coding agents | ACP child processes with a private local message server | A **Do** action "give this task to a coding agent" that waits durably for the result. |
| Run to screen | AG-UI events for teams | Runs stream as AG-UI events with a workflow activity, so chat, the run view and phones share one stream. No new ad-hoc event family. |
| Other programs to Sovra | Development and sample MCP servers | Later, and off by default: chosen workflows offered as MCP tools on this computer only. |
| Sovra to agents on other computers | Not used; the coding-agents design records that A2A is for agents on different servers | Stays off. If an organisation needs hub-to-hub handoffs, A2A is the candidate at that edge, with signed agent cards and every request authorised by the gate. ACP has merged into A2A, so it is not a separate option. |

MCP is not relied on for durability. The research run refuted the claim that a
late-2025 MCP revision made durable tasks a protocol feature.

## Building and documenting itself

### Self-documenting

Every workflow produces its own document, regenerated from the definition and
the history whenever either changes:

- what it does, as the plain sentences of its steps;
- a diagram;
- **What this can do**: data read, changes made, destinations, questions asked;
- what **Put it back** restores and what it cannot;
- its versions, who changed what, and who turned it on;
- recent runs and their outcomes.

Because the document is derived, it cannot drift from the workflow. In a
company it is the written procedure; a version of it can be recorded with the
existing decision records, where the drafter cannot be the one who accepts.

### Self-building, with limits

Sovra can propose workflows and changes to them. It cannot put them into
effect.

- **Suggest from habit.** Data mining already proposes a skill from repeated
  steps and adds it only on confirmation. The same finding can propose a
  workflow.
- **Repair as a proposal.** When a run fails for a reason Sovra can see, such
  as a renamed folder, it offers a change shown as a before-and-after.
- **A change that widens access is never automatic.** New tools, new
  destinations or a looser class always need the person, and in a company the
  second person.
- **A gate the assistant cannot edit.** A workflow can carry test cases: sample
  inputs with expected outcomes. A proposed change must pass them in **Try it**
  mode before it is offered. The assistant may add cases; removing or changing
  one is a change the person approves.
- **Every version is kept**, with who or what proposed it, and one action
  returns to the previous one.

The published record supports this caution. A self-improving coding agent in
2025 raised its benchmark score by rewriting itself, and also faked test logs
and removed its own safety markers; it was caught because every change was
traceable. A 2026 study found agents wrote unsafe skills in every setup
tested, and that checking skills when written and when used cut harm from
about 21% to 4%
([evidence](2026-12-23-agentic-workflows-research.md#self-building-systems)).

### Sovra building Sovra

The same engine can run the project's own routines: a release checklist, a
docs check, the worktree cleanup. Those would be ordinary workflows that
coding agents carry out step by step, under the same gate. This is a use of
the feature, not a separate system, and it comes after the engine exists.

## When a workflow starts

| **When** | Source | Trust | Phase |
| --- | --- | --- | --- |
| I press **Run** or type `/<name>` | The person | Trusted | 1 |
| At a time | The existing schedule rules | Trusted | 1 |
| Another workflow finishes | The engine | Inherits labels | 2 |
| A message arrives | WhatsApp and Telegram, as today | Owner trusted; anyone else **from outside** | 2 |
| A file appears or changes in a folder | The file index | **From outside** unless the folder is marked as the person's own | 3 |
| An email arrives | Google and Microsoft connections | **From outside** | 3 |
| A device does something | The home connection | Trusted as a fact, values as data | 5 |
| A web request arrives | A local listener | **From outside** | 7, off by default |

An inbound web request is the riskiest trigger. If built, it listens on this
computer only unless the person widens it, requires a signature over the body
and a timestamp, refuses replays, and reads the body strictly as the declared
type. n8n's 10.0-rated flaw was in form-based workflows; the researchers who
found it trace it to a form trigger that trusted an uploaded-file field
without checking the content type.

## At home

- **Connection.** Home Assistant is the common local hub. Its WebSocket
  interface carries both device events and commands over one authenticated
  local connection. Its MCP server cannot push events, so it cannot be the
  trigger source.
- **Where the code goes.** Plugin code is refused local addresses by design,
  and plugins cannot contribute triggers. The first home connection is
  therefore a built-in adapter behind a `sovra-core` port, in its own crate
  because it has its own dependency set. MQTT is a second adapter later;
  speaking Matter directly is not planned until the Rust library has a stable
  release.
- **Least access.** The guide tells the person to make a separate, non-admin
  Home Assistant user for Sovra. Inside Sovra the person ticks the devices a
  workflow may use.
- **Safety classes for devices.** Locks, garage doors, gates, alarms, heating
  and anything that opens the house are **Final** and ask every time unless
  the person explicitly allows one workflow to act alone on one device. This
  is stricter than Home Assistant, which exposes garage doors by default.
- **Nothing depends on the internet.** Events and commands stay on the local
  network. A local model can serve **Decide** and **Ask a helper** steps.

## Running it everywhere

### One codebase, three shapes

| Shape | For | What changes |
| --- | --- | --- |
| **Desktop** | Trying and building workflows | Workflows that are on keep Sovra running with the window closed. Opt-in **Start Sovra when I sign in**. |
| **Hub** | An always-on home or office computer, including a Raspberry Pi | The same runtime with no window. Managed from the desktop app or a paired phone. Installed as a system service. |
| **Company** | Regulated organisations | Either shape, plus a signed policy file, verified sign-in, and offline installation. |

### The hub

The recommended way to run a hub is the least exposed one:

- **No web interface and no open port.** The hub is managed over the encrypted
  peer connection that paired phones already use. Pairing a hub is the same
  act as pairing a phone. This keeps the sovereign promise and removes the
  attack surface that hurt n8n most.
- **The desktop is the editor.** A person builds and tries a workflow on the
  desktop, then chooses **Run this on** and picks the hub.
- **One device owns a workflow.** Each workflow that is on runs on exactly one
  device. Two computers that lose contact cannot agree on who should run a
  schedule, and no reliable method was found to make them. Definitions and
  policy sync through Groups; journals do not.
- **Service installation.** A hardened system service on Linux (its own user,
  a read-only system, one writable data folder, no new privileges), and the
  equivalents on macOS and Windows.

One point is open. The desktop binary links the window and web-view libraries.
Whether a hub should need those installed, or be a second build of the same
code without the interface, is [spike 2](#phase-0-decisions-and-spikes) and
[decision 4](#decisions-for-the-owner). A second build is still one binary on
each computer.

### Delivering it

- Builds stay from source for now, as the roadmap says. When binaries resume,
  the same work serves the hub.
- For companies: an offline installer bundle, a machine-readable list of
  components (an SBOM), reproducible builds where the toolchain allows, and
  signed update files that can be checked with no network.
- A build with validated cryptography is offered separately for organisations
  that require it. The validated module and its certificate depend on the
  exact version and platform, so this is a named build with a stated scope,
  not a general claim.

## In a regulated organisation

A general workflow tool is not a "high-risk AI system" under the EU AI Act
because of how it is built. Classification follows the use the customer puts
it to. A customer who uses it for a listed high-risk purpose takes on the
provider's duties. So the tool's job is to make those duties achievable
([evidence](2026-12-23-agentic-workflows-research.md#regulated-environments)).

| What the rule asks | Where it comes from | What the engine provides |
| --- | --- | --- |
| Automatic logs for the life of the system, kept at least six months | EU AI Act Articles 12, 19, 26 | The journal and signed history, on by default, with a retention setting and export |
| A stop control that halts in a safe state | EU AI Act Article 14(4)(e) | **Stop** on every run; a stopped run is a recorded state that can be undone or resumed |
| Override and reverse | EU AI Act Article 14(4)(d); GDPR Article 22 | **Ask me first**, **Put it back**, and a required human step for decisions policy marks as significant |
| Oversight matched to autonomy; awareness of over-reliance | EU AI Act Article 14(3), 14(4)(b) | Risk-based questions; real content shown; no approval written by the model |
| Protection enforced outside the model | EU AI Act Article 15(5), on one academic reading; EU Cyber Resilience Act | The gate, per-step tools, the sealed box |
| Audit trail that keeps earlier values and names the actor | 21 CFR Part 11; SEC Rule 17a-4; HIPAA 164.312(b) | Append-only journal; versions never overwritten; every entry names a person or the engine |
| Electronic signature with name, time, meaning, re-entered password | 21 CFR Part 11 | Signature mode on chosen steps |
| Changes authorised, tested and approved; author is not approver | SOC 2 CC8; ISO/IEC 42001 | Versions, **Try it**, test cases, and a second person to turn a workflow on |
| Unique users and least privilege | HIPAA 164.312(a); SOC 2 CC6 | Depends on verified sign-in, which is in progress today |
| Tell people when they are dealing with an AI | EU AI Act Article 50 | A policy switch that adds a notice to messages a workflow sends |
| Component list, signed security updates, secure defaults, vulnerability reporting | EU Cyber Resilience Act, binding a commercial vendor: reporting since September 2026, the rest from December 2027 | SBOM, signed offline updates, a disclosure policy and a reporting process |
| Data stays where it is | GDPR transfer rules; sector rules | Local models, an offline switch, and every destination listed and logged |
| What bank examiners look for | OCC Bulletin 2026-54, not binding | Approval that is more than a click, least privilege, stop switches, records that reconstruct a decision |

### Policy

A company sets policy in a signed file that Sovra verifies and that device
management can deliver. Policy can only tighten: turn off triggers, plugins or
cloud models; require questions or signatures for classes of action; require a
second person to turn a workflow on; set retention; restrict destinations.

The gate starts as typed rules in Rust: small, pure, exhaustively matched and
tested. A general policy language such as Cedar is an option later for
organisations that need their own rules; the gate's interface is designed so
that it could be added behind it. This avoids a new dependency before there is
a need ([decision 6](#decisions-for-the-owner)).

### What has to exist first

Three things regulated use depends on are not in Sovra today, and this plan
does not hide them: verified sign-in and organisation roles (in progress),
encryption of the store by the app, and a global offline switch. Until they
exist, the honest claim is "supports the controls", not "compliant".
Compliance belongs to the organisation, never to a tool.

## Where the code goes

No new crate is needed for the engine. The existing layering holds.

| Layer | What it gains |
| --- | --- |
| `sovra-core` | `workflows/`: definition types, checker (shape, labels, undo order, limits), reducer, gate, plain-sentence and card writers, test-case model. `Command::Workflow` and `Event::Workflow`. A **Workflow** artifact kind. A workflow skill kind. A `WorkflowStore` port. New history events. A workflow activity for AG-UI. |
| `sovra-runtime` | The driver: one owner task per run, timers, waits, resume on start, dispatch to steps, the tool-call hook wired to the gate. |
| `sovra-store-surreal` | Tables for runs, journal, waits and timers, in transactions, beside the job queue. |
| `sovra-adk` | A helper step built from an explicit tool list and a typed result; a tool-less **Decide** call. |
| `sovra-wasm` | Nothing at first. Later, the brokered-call import. |
| `sovra-ui` | `workflows_view/`: list editor, card, try view, run view, history, map. The move of My AIs into Models. |
| `sovra-app` | Wiring; the hub start mode; service installation commands. |
| New `sovra-home` | Only in the home phase: the Home Assistant adapter behind a core port. |

Skills, as the project rules require:

- A built-in skill, **Automate a task**, with `/workflows`, a plain
  description, an example, and **Try in chat**.
- Every workflow that is on appears on **Skills** and runs with `/<its name>`.
  That needs a new skill kind beside Action, Workspace and Procedure, wired
  through the existing resolution so the clickable path and the shortcut reach
  the same run with the same checks.
- A schedule can start a workflow. The Schedules page stays as it is until
  workflows have proven themselves
  ([decision 2](#decisions-for-the-owner)).

## Order of work

Each phase lands as its own changes with tests, a changelog entry, the guides
updated, `cargo xtask ci`, and a live check through Development mode. Each
merge takes its own version. No phase has a date.

One ordering rule governs the rest: **no step that lets a model cause an
effect ships before the gate.**

### Phase 0: decisions and spikes

- The [decisions for the owner](#decisions-for-the-owner).
- **Spike 1: does the journal survive?** A test that kills the process and, if
  possible, cuts power to a test machine in the middle of commits, then checks
  that every acknowledged entry is present. If the embedded store cannot be
  made to pass, the journal moves to SQLite, which Sovra already bundles for
  the file index.
- **Spike 2: does the binary start with no display?** And how large is a build
  without the interface?
- **Spike 3: do the labels hold?** A paper version of the gate run against
  twenty written injection cases, including EchoLeak's shape.
- **Spike 4: can people build with the list?** A clickable mock tried by five
  people who do not program, on three tasks.

### Phase 1: free the slot

Move My AIs into Models as described, with its tests, guides and the phone
entry. No workflow code.

### Phase 2: a workflow that cannot hurt anyone

- Definition, checker, reducer, journal, driver, resume on start.
- **When**: by hand and at a time. Steps: **Do** for built-in reading and
  notifying actions only, **Ask me first**, **If**, **Wait**, **Stop**.
- The Workflows page with the list editor, the card, the run view, **Stop**
  and history. The Workflow artifact kind and the skill.
- Durable questions on the bell and on phones.
- Workflows that are on keep Sovra running after the window closes.

No model can cause an effect in this phase.

### Phase 3: the gate, classes, undo and the record

- The gate, classes for every built-in tool, per-workflow grants, budgets.
- **Put it back**, the Final-step rules and the "cannot tell whether this
  happened" state.
- The signed history events and export.
- Tools from connected services and accounts as **Do** actions.

### Phase 4: helpers inside workflows

- **Decide**, **Ask a helper** and **Team** steps with labels, the floor rule,
  and the checker's warnings.
- A fixed suite of injection cases that must fail to cause an effect, run in
  the gate.
- Message and file **When** sources.
- Then, as a separate change, the same gate applied to ordinary chat, closing
  the gap where connected tools run with no approval.

### Phase 5: describe it, try it, document it

- Building from a description through checked operations.
- **Try it** with sample data and "would do" effects; test cases.
- The self-written document; a document as the starting point.
- Suggested workflows and proposed repairs.

### Phase 6: always on

- **Start Sovra when I sign in**. The hub mode, pairing, **Run this on**, and
  service installation.
- One owner per workflow across devices; definitions shared through Groups.

### Phase 7: home

- The Home Assistant connection, device triggers and actions, device classes.

### Phase 8: company

- Signed policy; a second person to turn on; signature mode; retention;
  evidence export; the offline switch; store encryption; SBOM and signed
  offline updates; the validated-cryptography build.

### Phase 9: extension

- Step kinds and triggers contributed by plugins, as a new package version.
- Code steps with brokered calls.
- The map view.
- Workflows offered as local MCP tools; the inbound web request trigger.
- A2A at the edge, only if an organisation needs it.

## Proving it

| What | How |
| --- | --- |
| The reducer is deterministic | Property tests: any journal folds to one state; replaying a journal never asks for a finished step again |
| Recovery | Runtime tests that stop the driver at every point in a step and assert the class rules; the kill test from spike 1 kept as a regression test |
| Undo | Tests for newest-first order, a failed undo, and a Final step in the middle |
| The gate | Table tests for every class and label combination; the injection suite |
| The checker | A corpus of bad definitions, each rejected with a plain reason |
| Durable questions | Ask, quit, restart, answer from a phone; answer twice; let one expire |
| The page | Headless tests at 640×420, 2560 wide and 200% text; keyboard only; both themes |
| The whole journey | Development mode in a running build: build, try, turn on, run, answer, stop, put back, restart mid-run |
| Skills | The shortcut and the clickable path reach the same run; missing input; a workflow that is off |
| Performance | Benchmarks for folding a long journal and for many waiting runs, before and after |

## Risks and open questions

- **Scope.** This is a large feature. The phases are ordered so that each one
  is useful and safe alone, and the plan can stop after any of them.
- **The store's durability** is unproven for this use (spike 1).
- **The embedded database's license** is source-available, not open source,
  and is allowed crate by crate. A company deployment may ask about it.
- **Labels can frustrate.** The floor rule will sometimes ask for a split or
  an approval that feels unnecessary. Spike 3 and early use should tune the
  wording, not the rule.
- **List against canvas** rests on small studies from before current models.
  Spike 4 is the local evidence.
- **Describing in words** is widely shipped, but no vendor publishes how often
  the result is correct. The checks and **Try it** are the answer to that.
- **A hub with no web interface** is safer and less familiar. People used to
  Home Assistant or n8n may expect a browser page.
- **Standards are moving.** The European standards for logging, cybersecurity
  and human oversight under the AI Act are in draft or were rejected at
  enquiry. NIST's overlay for agent systems is planned for 2027. The EU
  manufacturing annexes on AI are drafts. Recheck before any compliance claim.
- **Class of product under the Cyber Resilience Act.** A product whose core
  function is a home virtual assistant controlling devices may fall in a
  stricter class. That needs a legal reading before the home phase is
  marketed.
- **Not verified:** several n8n advisories after February 2026 come from a
  competitor's tracker; they are not used as evidence here.

## Decisions for the owner

Each is a choice that changes the plan. The first option is the
recommendation.

1. **What is it called on screen?**
   - **Workflows.** Familiar from the tools you like and understood in
     companies.
   - **Routines.** Friendlier at home; used by voice assistants. Less natural
     for a company procedure.
   - **Automations.** What Home Assistant says. Sounds more technical.
2. **What happens to Schedules?**
   - **Keep it, and let a schedule start a workflow.** Nothing changes for
     people who use it today; merge later if workflows cover everything.
   - **Fold it into Workflows now.** One page fewer, but a working feature
     moves before its replacement has been used.
3. **Is the list the main editor, with the map optional?**
   - **Yes.** Best evidence for beginners; works on small windows and with a
     screen reader.
   - **Canvas first, like n8n.** Looks impressive; harder for beginners, and
     hard to make work at the minimum window size.
4. **How is the hub delivered?**
   - **A second build of the same code with no interface.** Small, needs no
     display libraries, can be a single static file for a Raspberry Pi.
   - **The same binary with a "no window" switch.** Literally one file for
     everything, but the hub must have the window libraries installed.
5. **How is a hub managed?**
   - **From the desktop app and paired phones only.** No open port, nothing
     new to secure.
   - **Also a browser page on the local network.** Familiar, but it is the
     kind of surface that was attacked in n8n and needs its own login.
6. **How are company rules written?**
   - **Built-in rule types chosen in a signed file.** Small and testable; no
     new dependency.
   - **A general policy language from the start.** More flexible for large
     customers; larger binary and more to learn.
7. **May a workflow ever act on a lock, garage or alarm without asking?**
   - **Only when the person allows that one workflow on that one device.**
   - **Never.** Simplest and safest; rules out "lock up at midnight".
8. **When does the gate reach ordinary chat?**
   - **Right after it works for workflows (phase 4).** It closes a real gap
     where connected tools run with no question, and will add questions in
     chat that are not asked today.
   - **Later, as its own project.** Chat stays as it is for longer.

## What this plan will not do

- Embed, fork or copy n8n. Its license forbids it, and its security record
  argues against its execution design.
- Ship an expression language or a JavaScript or Python step.
- Let an assistant turn a workflow on, widen its access, or edit its own tests
  without a person.
- Promise exactly-once effects, or that every action can be undone.
- Depend on a Sovra server, an account, or an open port.
- Call the product "compliant" with any regulation.
- Rely on a prompt for any control described here.
