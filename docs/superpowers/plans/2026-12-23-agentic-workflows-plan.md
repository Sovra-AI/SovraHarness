# Agentic workflows plan

> **Read this first.** The
> [workflows implementation plan](2026-12-24-workflows-implementation-plan.md)
> of 2026-12-24 sets the order of work and the decisions. This document holds
> the longer reasoning behind them. Where the two differ, the implementation
> plan is right and this document is the one to correct.

Date: 2026-12-23, combined on 2026-12-24, and brought in line with the
implementation plan on the same day. Baseline: Sovra `main` at `4442c3f2`
(0.62.0). Evidence and sources:
[research](2026-12-23-agentic-workflows-research.md). Attack review of the
safety rules: [twenty attacks](2026-12-24-workflow-attack-review.md).

**Nothing in this plan is on `main`, and nobody can create or run a workflow
in Sovra yet.** Three pieces are in progress on branches of their own
([Order of work](#order-of-work)). Guides describe what Sovra does today; the
open work this plan creates is listed in the
[roadmap](../../roadmap.md#workflows).

On 2026-12-24 this document absorbed five other documents on the same
feature:

| Document | Where it is | What was taken |
| --- | --- | --- |
| `claude.md` ("Sovra Flow") | Kept outside this repository, on the owner's computer | Deploy path, approvals signed on a device, regulation clauses as controls, UAE rules, kill switch levels, failed-undo state |
| `grokBot.md` | Same place | Checkpoint types, chat-message approval limits, sealing a bundle into the program file, a second view of the same choices |
| `chatGPT.md` | Same place | Layout kept out of the version hash, effect intent saved before acting |
| "Sovra workflows: engineering plan" | The owner's Claude Doc, dated 2026-12-23 | The same design as `claude.md` in shorter form, its open decisions, shadow running |
| Attack review | This folder | Fifteen rules, all folded in below |

A fourth outside report, `gemini.txt`, was read for the implementation plan.
What was kept from it is listed
[there](2026-12-24-workflows-implementation-plan.md#what-is-taken-from-each).

How far each statement can be trusted:

- Statements about Sovra's code were read from the baseline commit and carry
  file references.
- Statements about outside systems that carry a source and a confidence in the
  research file were checked by this project on 2026-12-23.
- The outside reports are cited by file name. Who or what wrote each is not
  recorded in the files and is not stated here.
- **Almost nothing taken from the outside reports or the Claude Doc was
  checked by this project.** Three disputed claims were checked on
  2026-12-24, and the implementation plan records the results: whether the
  database waits for the disk ([Storage](#storage)), whether a bundle can be
  sealed into the program file
  ([Deploying to a server](#deploying-to-a-server)), and whether a passkey
  can sign an action
  ([How strong an answer has to be](#how-strong-an-answer-has-to-be)). Every
  other fact from the reports is used as a claim, and the research file lists
  each one with the report it came from
  ([list](2026-12-23-agentic-workflows-research.md#from-the-outside-reports-not-verified-by-us)).
  Their design ideas are used as ideas; their numbers and dates are not relied
  on. No legal or regulatory statement from them was verified.
- One section of the Claude Doc, on sharing context between helpers, was
  still empty when it was read. If it is filled in, it has to be folded in
  here.
- Where the documents disagree, this plan does not pick silently. Each
  disagreement is a numbered entry in
  [Decisions for the owner](#decisions-for-the-owner), with the outcome where
  the owner has decided.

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

- **Sovereign.** Everything runs on the person's own computers. No Sovra
  cloud and no account is needed for any feature in this plan, and nothing a
  person uses at home or in an office needs an open port.
- **One binary.** The engine is compiled in. It adds no server and no language
  runtime. Each computer runs one file.
- **Simple enough for anyone.** A person with no technical knowledge can build,
  test, turn on, watch, stop and undo a workflow without learning a new
  vocabulary.

And one rule from the request: safety must not depend on what a prompt says. A
model is a part that is called, never the place where permission lives. The
design assumes a model can be fully controlled by an attacker and asks what
that attacker can still cause.

## The short version

| Question | Answer |
| --- | --- |
| What is a workflow? | Data, not a prompt: a typed, versioned tree of steps with a fixed shape, checked before it can be turned on. |
| Where does the model fit? | Inside single steps, with typed inputs and outputs. It cannot add steps, change the order, or grant itself anything. |
| How does it survive a crash? | A journal. Each step's intent is saved before it acts and its result before the next begins, and a restart reuses saved results. |
| What about steps that change the world? | Each call declares whether it can be repeated safely, undone, or neither. The engine retries, undoes, or stops and asks, according to that class. |
| How are people asked? | One durable approval record that survives restarts and reaches the chat, the bell and paired phones. Fewer, better questions, each tied to the exact action. Where the risk calls for it, the answer is signed by the paired phone's hardware key after fingerprint or face. |
| What stops prompt injection? | Steps receive only the tools they declare; every effect of every step kind passes one gate; data carries labels for "came from outside" and "private" that stay with it when saved; anything that leaves the computer counts as sending. |
| How is it built by a beginner? | By chatting. Sovra shows a short plan first, then builds through small checked edits. A large **Workflow** panel beside the chat shows the result on three tabs: **Flow** (a picture drawn automatically, which can be dragged), **Steps** (plain **When / If / Do** sentences) and **Runs**. |
| Does it work on a phone? | Yes, as native screens on Android and iPhone: build by chat, watch, run, stop and answer questions. A phone shows the step list, not the picture. |
| Where does it run? | In the desktop app, in the background, or on an always-on computer running a second build of the same code with no interface. |
| How does it reach a server? | One runner built and signed once, plus a separate signed bundle that holds the workflow. On Linux the two can be exported as one file. No compiler on the person's computer. |
| How does it fit a regulated company? | A signed rules file tightens the same gate; clauses of a regulation become controls a named person ratifies; the run record is tamper-evident and exportable. |
| What is copied from n8n? | Ideas only: triggers, steps, sub-workflows, error paths, approvals. No code, no expression language, no script nodes. |

## What exists today

Read from the baseline commit. Details and more references are in the
[research file](2026-12-23-agentic-workflows-research.md#what-sovra-has-today).

**No workflow engine exists.** There is no workflow type, no step graph, no
general journal, and no `saga`, `compensation` or `webhook` code. A search on
2026-12-24 of this repository's branches, history and stashes, and of the
other checkouts on this computer by file name, found no earlier workflow
engine code. The pure core on the branch `feat/workflows` is the first. It is
library code with tests, wired to nothing, and its review fixes are not merged.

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
| The whole runtime starting with no window | `--code-headless` in `crates/sovra-app/src/main.rs` | The hub does not need a new runtime, only a new way to start it. |
| Node graph with pan, zoom and drag; lane board with drag-and-drop; live step list | `memory_view/graph.rs`, `projects_view/board.rs`, `work_log.rs` in `sovra-ui` | Building blocks for the **Flow** tab, step dragging and the live run view. No layered flow layout, arrowheads or shared side-pane component exists; those are new. |
| Two phone apps that are remote controls for the desktop | The Android and iPhone apps' own code, read on 2026-12-24 for the implementation plan | The computer does the work and the phone asks every second or two. Nothing pushes from the computer. Neither app has anything for workflows. |

**Organisation rules exist outside `main`.** A separate checkout on this
computer, `SovraHarness-regulations`, holds work dated 15 to 17 December that
appears to be uncommitted, on a branch with no copy on GitHub. It was read as
files on 2026-12-24; nothing in it was built, run or changed. It contains:

- an allow or deny rule file covering 27 named operations, where every rule
  must name its source, an unlisted operation is denied, and a denial
  overrides every allowance (`crates/sovra-core/src/regulations.rs`);
- loading from a protected file, a signed file, or a signed feed from an
  organisation's own address, with a minimum revision so an old file cannot
  be replayed, an expiry, and an optional second person's signature
  (`crates/sovra-runtime/src/managed_policy.rs` and its `feed` module);
- a bounded local record of each decision and the signed revision it used,
  optional reporting of those records and of each desktop's active revision
  to an organisation's collector;
- a plugin that drafts rules from a regulation document and shows what a
  draft would allow or block with the source of each rule.

This is most of the "signed rules file" this plan needs, and none of the
workflow parts: no steps, triggers, labels or undo. Whether it becomes the
base is [decision 21](#decisions-for-the-owner). Until it is committed
somewhere, it exists in one folder on one disk.

Gaps that this plan has to close:

- Approvals live in memory and are lost on restart. Unattended runs cannot wait
  for a person.
- In chat, tools from connected services, plugin tools, and Google and
  Microsoft writes run with no approval card.
- Untrusted content is only labelled in prompt text. Nothing tracks it.
- There is no record of what a helper did that a third party could trust.
- Sovra has no long-running windowless mode and does not start with the
  computer. Schedules do not keep it alive after the window closes. The
  desktop program cannot even load on a computer without the window, web-view
  and sound libraries ([the hub](#the-hub)).
- There is no trigger from a device, a file change, or an inbound web request.
  Plugin code is refused local-network addresses, so it cannot reach a home hub.
- Local profiles are not a security boundary, the store is not encrypted by the
  app, and there is no global offline switch.
- Binary releases are paused and there is no signing pipeline. A deploy button
  needs a runner that was built and signed once.
- Release builds keep secrets in the operating system's keychain. A server or
  container has none.

## What a person sees

### Where it lives: the My AIs slot

The owner's decision: the information on **My AIs** moves into **Models**, and
that place in the sidebar becomes **Workflows**. None of the outside documents
covers this move.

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
- This move was its own change with its own tests and version. It is on
  `main` as source version 0.65.0, landed in
  wave 0, before the Workflows page exists. It touches `NavTab`, the sidebar,
  translations, the guides that link to `models.md#my-ais`, and the layout
  tests.

### Words

The name on screen is **Workflows**
([decision 1](#decisions-for-the-owner)). These are the words of the
implementation plan's
[table](2026-12-24-workflows-implementation-plan.md#41-words-on-screen), plus
one row for the stop controls.

| Idea | Word on screen | Never shown |
| --- | --- | --- |
| Workflow | **Workflow** | pipeline, DAG, graph |
| Trigger | **When** | trigger, webhook |
| Condition | **If** / **Otherwise** | branch, predicate, expression |
| Action | **Do** | node, operation |
| Agent step | **Ask a helper** | agent, persona |
| Classifier | **Decide** | classifier, LLM call |
| Approval | **Ask me first** | human-in-the-loop, gate |
| Compensation | **Put it back** | saga, rollback |
| Dry run | **Try it** | simulate, sandbox |
| Shadow run | **Run alongside** | shadow, canary |
| Enable | **Turn on** | deploy, activate |
| Journal | **History** | log, trace |
| Grants | **What this can do** | scopes, permissions |
| Untrusted | **From outside** | taint |
| Unknown outcome | "Sovra cannot tell whether this happened" | timed out |
| Failed undo | **Needs fixing by hand** | dead letter |
| Irreversible | "This cannot be undone" | pivot |
| Stop controls | **Stop**, **Turn off**, **Pause this connection**, **Stop everything** | kill switch, circuit breaker |

### The journey

A person builds a workflow by chatting. A large **Workflow** panel beside the
chat shows what was built and lights up as it runs. The detail is in the
implementation plan's
[interface section](2026-12-24-workflows-implementation-plan.md#4-the-interface-in-detail);
this is the same journey with the reasons.

**Ways in.** There are three, and each reaches the same place.

- **Chat.** In any chat: "every morning send me a summary of new emails".
  Sovra's own helper recognises the request and offers to build a workflow.
- **Skills.** A built-in skill, **Automate a task**, with a plain
  description, an everyday example and **Try in chat**. The shortcut is
  `/workflows`, with `/workflow` and `/automate` as other names for it.
- **The Workflows page**, in the sidebar place My AIs had. It shows one
  field, *Describe what you want done*; three examples to open and change
  ("Morning summary", "File my invoices", "Tell me when the washing is
  done"); the person's workflows as cards with name, on or off, when each
  last ran and how it ended, and a "needs you" mark; and **Stop everything**.

Each workflow that is on is also a skill. It appears on **Skills** and runs
with `/<its name>`. Opening a workflow opens its own chat with the panel
beside it. That chat is where it is built, changed and discussed.

**The steps of the journey.**

1. **The plan card.** Before anything is built, the helper replies with a
   short plan: three to seven lines in plain words, then its assumptions as
   separate lines the person can edit or delete ("I assumed 'invoices' means
   PDF files"). The buttons are **Build it**, **Change the plan** and **Not
   now**.
2. **Building.** On **Build it** the helper builds through small checked
   edits: add a step, set a blank, move a step. The engine applies each edit
   and checks it. An edit is accepted, or refused with a plain reason the
   helper can act on. The helper never writes a whole workflow file.
3. **The panel opens** as the first step lands and fills in as edits arrive.
4. **Blanks.** Anything the helper could not know is a blank shown in amber
   ("which folder?"). Every blank is a picker. Values from earlier steps are
   picked from a list ("the invoice total"), never typed as a formula.
5. **Read what it can do.** The **What this can do** card is one click away
   in the panel's header. It is written from the steps by fixed rules, never
   by an AI: what the workflow reads, what it can change, where it can send
   and who else can see each place, when it will ask and how strong the
   answer must be, and what it will not do. Warnings appear here in plain
   words, each with the fix offered.
6. **Change it.** "Ask me only when it is over 300" produces one edit. So
   does tapping the box. Both are the same checked edit. The changed step is
   marked in the panel until the next change, and the chat reply says in one
   line what changed.
7. **Undo.** **Undo** in the panel, or "undo that" in chat, reverses the last
   edit exactly. Every edit has a stored reverse, and every version is kept
   with who made it.
8. **Try it.** **Try it** runs the workflow on a sample. The header says
   **Simulated** for the whole run. Reads really happen. Every change and
   every send is shown as "would do" with the exact content. Questions are
   asked for real, so the person sees them.
9. **Turn on.** A separate switch that only a person can press. It stays
   disabled, with the reason beside it, until there are no blanks, the checks
   pass and one try has succeeded.
10. **Watch.** Each box on **Flow** and each line on **Steps** shows whether
    it is waiting, running, done, failed or "needs you". **Stop** is always
    visible.
11. **Needs you.** A question appears as a card in the workflow's chat, on
    the bell, on the workflow's card and on paired phones. It survives
    closing Sovra ([Asking a person](#asking-a-person)).
12. **When it goes wrong.** The run says which step failed, what was already
    done and what was put back. The choices are **Try again from here**,
    **Put it back**, **Leave it** and **Fix this**. **Fix this** offers a
    repair as a change the person reviews.
13. **History.** The **Runs** tab lists every run, what it did, who approved
    what, and which version of the workflow it used.

**What the helper may never do.** It cannot press **Turn on**. It cannot
widen what a workflow can do without that change being shown on its own. It
cannot be the only description of what it built: the sentences and the card
come from the definition.

A change that widens what the workflow can do is always shown separately,
before the other changes, for the person to accept. Widening means a new
tool, a new place to send, a removed question or a raised limit
([the full list](#self-building-with-limits)).

A run is checked for its **outcome**, not only for finishing. A step that
sends or saves confirms the thing exists where it should, where the service
allows.

Every state gets a design before code: first use, empty, loading, draft with
blanks, ready to try, simulated, on, running, waiting for a time, needs you,
done, failed, stopped, stopped at a limit, put back, needs fixing by hand,
"Sovra cannot tell whether this happened", "Sovra was closed while this was
running", and off. Drafts are saved automatically. Deleting a workflow is
soft and asks twice, like other saved work.

### The Workflow panel

**Where it sits.** Beside the chat. When the window is Large or wider it
takes half the space, and **Full size** covers the chat. Below Large it
covers the chat, with a visible **Close** and **Back to chat**. This reuses
how the existing screen pane docks. Only one side pane shows at a time.

**Header.** Name, the on/off switch, **Try it**, **Run**, **Stop**, a version
menu and **Undo**. Under it, a status line such as "Draft: 2 blanks to
fill", "Ready to try", "On: runs every weekday at 8" or "Needs you".

**Flow.** A picture of the workflow, drawn automatically.

- It is drawn top to bottom. A sequence is a column. **If** splits into
  side-by-side columns that join again. **For each** and **At the same time**
  are a box around their steps. An undo lane on the right shows, beside each
  step that can be undone, what its undo is.
- A box shows an icon and the step kind, one sentence, and small marks: the
  "how careful" dial, **From outside**, "cannot be undone", a blank to fill.
  Marks use an icon and a word, never colour alone.
- During a run a box shows its state: not reached, waiting, running (a
  moving edge), done, failed, needs you, would do (in **Try it**), put back,
  or "cannot tell". Motion stops when the system asks for reduced motion.
- A person can drag. Drag a box to move it; the position is remembered
  beside the workflow. Drag a box onto a line to move the step there. Drag
  from a **+** on a line to add a step, then choose its kind. Drag a box out
  of an **If** column to take it out of that branch.
- Every drag is the same checked edit chat uses. A drag the checker refuses
  snaps back, and a short note says why ("A step that cannot be undone has
  to come after the question that covers it").
- **Tidy** returns every box to the automatic layout.
- There are no wires to draw. Lines follow from the order of steps.
- It pans and zooms, has a "fit" button, and the keyboard moves between
  boxes. Tapping a box opens the step: its sentence with pickers, what it may
  touch, its undo, its limits, and **Remove**.

**Steps.** The same workflow as a numbered list of sentences: *When* a new
file appears in **Invoices** · *Do* read the file · *If* the total is more
than **500** · *Ask me first* · *Do* move it to **Paid**.

- **If**, **For each** and **At the same time** are indented blocks.
- Every blank is a picker. Steps are reordered with drag handles or the
  keyboard.
- It is the default tab when the panel is narrower than Expanded, at large
  text sizes, and for screen readers. It can do everything **Flow** can.
- The sentences state timing exactly: "when it starts to rain" and "while it
  is raining" are different workflows, and people confuse them.

**Runs.** The list of runs, newest first: who or what started each, how it
ended, and how long it took. Opening a run replays it on **Flow** and
**Steps** with a timeline: what each step received and returned, each
question and answer, and each refusal with its reason.

**One definition.** Both tabs edit the same workflow, and there is no
"advanced mode" with different rules. Where boxes sit on **Flow** is stored
beside the definition and is not part of its version, so tidying the picture
never changes what was approved.

### Why chat, a drawn picture and a list

**Why chat builds it.** Describing a job in words is the shortest path for a
person who does not program. It is safe only because of how the helper
builds:

- The helper makes small checked edits and never writes a whole file. n8n
  abandoned one-pass generation for this reason, and a 2025 study found 89%
  of model-written workflow files had at least one defect, many catchable by
  static checks.
- The checks run on every edit, before the person sees the result.
- The person always reads the generated sentences and the **What this can
  do** card, which come from the definition. A model's own summary of what it
  built is never the only description.
- **Try it** shows what would happen, and **Turn on** stays with the person.

No vendor publishes how often a described workflow comes out right. The
checks, the card and **Try it** are the answer to that.

**Why the picture is drawn and has no wires.** A free canvas of boxes and
wires is the look people associate with n8n. The controlled evidence for
people who do not program favours guided, rule-style building: in the one
comparison found, a guided builder produced fewer errors than both a block
editor and a chatbot, and an earlier study found a wired data-flow view
lowered performance and satisfaction. That comparison is small and predates
current models
([evidence](2026-12-23-agentic-workflows-research.md#building-for-non-technical-people)).

So the owner's decision ([decision 6](#decisions-for-the-owner)) is a picture
that is drawn automatically and can be dragged, not a canvas a person wires
by hand. A drag can move, reorder or add a step. It cannot make a shape the
**Steps** list cannot say as sentences. Some drags people expect from n8n,
such as joining two branches by hand, are refused, and the note that
explains why has to be good.

`grokBot.md` wants four views (story, canvas, compliance overlay, raw form).
This plan keeps **Flow** and **Steps**, and shows the safety facts on the
card and on each step.

### From a document to a workflow

A person can hand Sovra a written procedure, such as an onboarding checklist
or a standard operating procedure, and ask for a workflow.

- The draft keeps a link from each step to the paragraph it came from, so a
  reviewer can check step against text.
- Anything the document leaves open becomes a visible question in the draft,
  not a guess.
- **A document is outside content, and a link to a paragraph proves nothing
  about the paragraph.** Every destination, tool, account or folder that came
  from the document, and not from the person, is marked "not from you" in the
  draft and has to be confirmed one at a time before **Turn on** is available.
  Addresses that closely resemble one the person already uses are flagged.
- In a company, the document and the workflow version are recorded together so
  a later reader can see which procedure the workflow implemented.

A regulation is a different kind of document. It does not become steps; it
becomes controls ([Regulation documents as controls](#regulation-documents-as-controls)).

### Phones

Both phone apps are remote controls for the desktop Sovra today. The computer
does the work, and the phone asks every second or two and redraws. Workflows
adds native screens to both apps.

- **More → Workflows.** The list: name, on or off, last run, "needs you".
  Tap to open. Buttons to **Run**, **Stop**, and turn on or off.
- **Building by chat.** The same chat as today. The plan card and the edits
  appear as cards. There is no picture to drag on a phone.
- **The workflow screen.** A full-screen step list with the same sentences as
  the desktop **Steps** tab, and live status on each step during a run. A
  header shows on/off, **Run**, **Stop** and **What this can do**.
- **One step** opens in a sheet that can be dragged between half and full
  height, with a visible close button and working Back.
- **Tablets and unfolded phones** show chat and steps side by side, using the
  split layout both apps already have.
- **Questions.** A native card with Sovra's description, the real content,
  the outside-content box, and **Yes**, **No** and **Change it**. It works
  while the desktop window is closed.
- **Notifications.** A local notification says a workflow needs you and opens
  the question. Answering straight from the notification is left for later,
  and only for low-risk questions.
- **An older desktop** shows "Update Sovra on your computer to use
  Workflows".
- **Strong answers.** When a step needs the strongest answer, the phone asks
  for fingerprint or face and signs with a key kept in the phone's secure
  hardware ([How strong an answer has to be](#how-strong-an-answer-has-to-be)).

The limits, stated plainly:

- "Live" on a phone means refreshed about once a second, because nothing
  pushes from the computer.
- Android is built and tested on this computer, on an emulator at three
  screen sizes.
- **The iPhone app cannot be built or run on this computer.** It is written
  to match Android test for test, and the parts that compile on Linux are
  compiled. It is reported as *not checked on a device* until a Mac session
  runs it, and it stays off the iPhone app's main branch until then.

### Layout and access

The panel follows the existing rules: sizes from the design tokens, and
decisions from the panel's own width, not the window's. Tests run at the
minimum window (640×420), at 2560 pixels wide, and at 200% text, in both
themes. Every new control gets a stable ID, an accessible name and
`.test_support()`. Questions that appear on their own are marked to be read
out by a screen reader. Labels such as **From outside** are shown with an
icon and words, never by colour alone.

## The workflow model

### A fixed shape

A workflow is a tree of steps, not a free graph: a sequence, with **If**,
**For each** and **At the same time** blocks that contain sequences. There are
no arbitrary wires and no cycles.

This is a deliberate limit. A tree can be read as sentences, checked for
termination, ordered for undo, and shown as a list on a small screen. Loops
exist only as **For each** over a list with a cap and **Repeat until** with a
cap.

The three outside reports and the Claude Doc all describe a typed graph with
edges, checked for bounded loops. A graph can join two branches back together
and share a later step; a tree repeats that step or moves it into a
sub-workflow. The owner chose the tree
([decision 2](#decisions-for-the-owner)). The stored form leaves room for
joining branches later, if real workflows need it. The journal and the gate
are the same for both, because a tree is a graph with fewer shapes.

### Steps

| Step | What it does | Model inside? | Can change the world? |
| --- | --- | --- | --- |
| **When** | Starts a run: by hand, on a schedule, on a message, on a file change, on a device event, when another workflow finishes | No | No |
| **Do** | One typed action: a built-in action, one tool of a connected service, an account operation, a message, a saved artifact | No | By the class of the call, through the gate |
| **Ask a helper** | A bounded helper loop with only the tools this step lists, returning a typed result | Yes | Only through listed tools, each through the gate |
| **Decide** | A model with no tools reads content and returns a yes/no, one choice from a list, a number, or short named fields | Yes | No |
| **Team** | The existing team turn, with its existing limits. For every safety rule a Team is one helper: its tools are the union of its members' tools and its transcript carries every label any member read | Yes | Through the gate |
| **Code** | One tool from a plugin the person has allowed, run in the sealed box | No | Only through brokered calls, each through the gate |
| **Ask me first** | An approval, a choice, or a short form | No | No |
| **Wait** | For a time, until a time, or until something happens, with a limit | No | No |
| **If / Otherwise** | Chooses a branch from a fixed set of comparisons | No | No |
| **For each**, **At the same time** | Bounded repetition and bounded parallel branches | No | No |
| **Run another workflow** | A sub-workflow with its own grants, never wider than the parent's. Labels cross the call in both directions | No | Through the gate |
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
- **Each substituted value is checked against the kind of field it fills.** A
  file name may not contain path parts, an email address must parse as one, a
  number must be a number. A value that fails stops the step before it acts.
- **If** offers a fixed set: equals, contains, is more than, is empty, is one
  of.
- Anything beyond that is a **Decide** step or a **Code** step in the sealed
  box. There is no JavaScript or Python step.

`claude.md` and the Claude Doc agree. `grokBot.md` proposes a small embedded
script language (Rhai or Starlark) for inline formulas, and `chatGPT.md` does
not say. The owner chose no formulas
([decision 3](#decisions-for-the-owner)). The web check of 2026-12-24,
recorded in the implementation plan, added two reasons: n8n had at least
eight more expression and sandbox flaws in 2026, and the small Rust formula
libraries have denial-of-service advisories of their own.

### Limits every workflow has

Maximum steps per run, maximum repeats per loop, a time limit per step and per
run, how many runs may overlap (skip or queue, as Schedules do today), and
budgets: model spend, calls per tool, and messages sent per run. Defaults are
low and visible.

A per-run limit does not stop a flood of runs, so three more limits sit above
it:

- a budget per workflow per day, for runs started, model spend and messages;
- a budget per sender per day for workflows started by a message, an email or
  a file from someone else;
- a bound on the waiting queue. When it is full, new events are kept in a
  short "not run" list the person can see and run by hand. They are not
  dropped silently.

**What a limit does to a half-done run.** A run that hits a limit stops
exactly as if the person had pressed **Stop**: nothing more is done, nothing
is undone automatically, and the run says which limit it reached. The person
then chooses **Put it back**, **Leave it**, or **Carry on once**. Raising the
limit itself is an edit to the workflow that only a person makes.

### Stored form

- A definition is JSON with a schema version, stored as a new artifact kind,
  **Workflow**. That gives it versions, soft delete, saving, and sharing a copy
  through Groups without new machinery.
- Its identity is the hash of its canonical form. Layout, labels that only the
  editor uses, and comments are outside the canonical form. A run records the
  hash it started with and finishes on that version even if the workflow is
  edited.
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
    UI["sovra-ui<br/>Workflows page<br/>and Workflow panel"] -- Command --> RT["sovra-runtime<br/>workflow driver"]
    HUB["hub build<br/>no interface"] --> RT
    RT -- Event --> UI
    RT --> CORE["sovra-core<br/>definition, checker,<br/>reducer, gate"]
    RT --> J[("journal behind<br/>the WorkflowStore port")]
    RT --> ADK["sovra-adk<br/>helper steps"]
    RT --> BOX["sovra-wasm<br/>code steps"]
    RT --> AD["adapters<br/>accounts, services,<br/>messaging, home"]
```

- A run is a list of journal entries: started (with the trigger event's ID),
  step planned, step finished, step failed, outcome unknown, wait opened, wait
  answered, timer set, timer fired, undo started, undo finished, undo failed,
  refused by the gate, limit reached, stopped, finished, and "resumed" when a
  newer driver takes over.
- The run's state is a fold over those entries, computed by a pure function in
  `sovra-core`. A second pure function takes the state and the definition and
  returns what to do next. Neither reads a clock or does IO; the time is
  passed in, as the schedule rules already require.
- The driver in `sovra-runtime` performs what the reducer asks for and appends
  the outcome. Each append is one transaction.
- A model's answer is a step result like any other. It is saved, so a restart
  or a replay never calls the model again for a finished step.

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
    D->>J: step planned, with its intent, its undo and its repeat-safe key
    D->>G: may this call do this, with this data, to this place?
    G-->>D: allow, ask, or refuse
    D->>T: call
    T-->>D: result
    D->>J: step finished, with result and labels
```

No engine can promise that an outside effect happens exactly once: a crash can
land between the call and the saved result. Every engine studied says so.
Honest handling depends on the class of the call.

| Class | Meaning | After a crash mid-step | On a later failure |
| --- | --- | --- | --- |
| **Reads** | Changes nothing | Run again | Nothing to do |
| **Repeat-safe** | Doing it twice equals doing it once (the service accepts a key, or the action sets a value) | Run again with the same key | Undo if it has one |
| **Can be undone** | Has a declared opposite action | Check, then run or ask | Run the undo |
| **Final** | Cannot be undone or safely repeated: a sent message, a payment, an unlocked door | **Do not repeat.** Park the run and ask: "Sovra cannot tell whether this happened" | Cannot be put back; the run says so |

A call has a second property, separate from its class: **whether it leaves
this computer**. A web fetch, a search, and a "reads only" call to a connected
service all change nothing and all send their arguments to another computer.
The gate treats each as sending data to that host
([rule 4](#the-rules-none-of-which-is-a-prompt)).

- **The class belongs to the call, not only to the tool.** A tool declares a
  default class and the cases where one call is stricter: moving a file is
  **Can be undone**, moving a file onto an existing file is **Final**, because
  the file it replaces is gone.
- Built-in tools declare theirs in `sovra-core`. A connected service's own
  hints, including any undo it offers, are treated as claims: they can make a
  tool stricter, and can relax it only when the person confirms.
- A tool with no known class is treated as **Final** and as leaving this
  computer.
- **The repeat-safe key is derived from the trigger event, the workflow and
  the step**, not from the run alone. The same event delivered twice then
  carries the same key to the service.
- When the outcome is unknown and the service can be asked, the step asks it
  first with the same key. Only when that cannot settle it does the run park
  and ask a person.

### Recovery

- On start, the driver finds runs that were in progress and resumes each from
  its journal. Finished steps are not run again.
- One Sovra owns a data folder, so one driver owns every run. The journal
  carries an owner counter so a stale driver cannot write after a newer one
  has taken over.
- Waiting takes no resources. A run waiting for a person or a timer is only
  rows in the store.

### Storage

A `WorkflowStore` port in `sovra-core`: runs, journal entries, open waits,
timers, and the IDs of trigger events already used. The journal stays in
Sovra's current database behind that port
([decision 4](#decisions-for-the-owner)). The port means a different store
would not change the core.

What is known:

- **Read from this repository.** The workspace asks for `surrealdb` 3.3.4
  with its `kv-surrealkv` feature. The lockfile resolves that to 3.3.5 and
  holds `surrealkv` 0.21.4. `sovra-store-surreal` opens the store by path and
  sets no sync or durability option anywhere in its source. `rusqlite` 0.39
  with bundled SQLite is already a workspace dependency, used for the file
  index.
- **Read from the database's source.** SurrealDB 3.3.5 syncs to the disk on
  every commit by default (`sync_mode: SyncMode::Every` in
  `surrealdb-kvs-surrealkv-3.3.5/src/cnf.rs`, line 93). The bare `surrealkv`
  crate's own default is weaker. Sovra goes through SurrealDB and sets
  nothing that changes the default, so it gets the stronger one. The outside
  reports disagreed on whether Sovra's database waits for the disk. It does.
- **Measured.** A test, now in `crates/sovra-store-surreal` on the branch
  `feat/workflows`, kills the process in the middle of commits and then
  checks that every acknowledged entry is present. Over 500 kill rounds,
  14,445 of 14,445 acknowledged commits were present, and 14,509 of 14,509
  on a second run against 0.63.0. None was lost, gapped or half-written.
- **Measured.** A trace of the system calls during that test showed a
  completed sync of the log file before every acknowledged commit, under the
  default setting. With syncing switched off for a control run, the trace
  showed none.
- **Not tested.** A killed process is not a power cut. The control run with
  syncing switched off also lost nothing, because a killed process leaves the
  operating system's file cache intact. So the kill test cannot tell the two
  settings apart and cannot catch a change to the sync setting. No test has
  cut power to a machine. What happens then rests on the reading of the
  source and the trace above, and a power-cut test on a machine that can be
  unplugged is still needed.

Three things follow in the design:

- The store address states `?sync=every` explicitly, so a change of default
  in a later version of the database cannot weaken it.
- The journal carries its own sequence numbers and checks for gaps when it
  is loaded, because the database repairs a damaged log by cutting it short
  without saying so.
- The kill test is kept as a regression test. A SQLite or Postgres store can
  be added behind the same port later.

The alternative of a ready-made library was considered. `durare` and
Microsoft's `duroxide` are Rust libraries that journal to SQLite. Both are
young, and neither matches the rule that `tokio` lives only in
`sovra-runtime`. The journal is small enough to own.

Running two engines for one workflow, with a shared database and a lease, is
what the outside reports propose for high availability. It is not planned.
The port allows it later, and the owner counter above is the check it would
need.

### Stop, at four levels

A stop control must work with no model available and must leave a recorded
state.

| Level | On screen | What it does |
| --- | --- | --- |
| One run | **Stop** | The run does nothing more. It can be put back, left, or carried on. |
| One workflow | **Turn off** | No new runs start. Runs in progress stop. |
| One connection | **Pause this connection** | Every workflow that uses that account, service or device stops at its next call to it. |
| Everything | **Stop everything** | Every run stops and nothing starts until a person turns it back on. |

A company's signed rules file can apply any of these to its desktops. All four
are answers the gate gives, so a stopped connection is refused in the same
place as any other refusal.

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
  runs the declared undo of each finished step, newest first. It never asks
  a model to work out how to recover. A helper may suggest an undo while a workflow is being designed; it
  may not create one during a run.
- **The undo is recorded before the action.** The journal entry that plans a
  step already names its undo, so a crash straight after the action cannot
  leave an effect with no recorded way back.
- **Undo is a new action, not a rewind.** It reverses the effect as far as the
  service allows and does not always restore the exact earlier state: a
  refunded payment is not a payment that never happened. The run says which.
- **Undo actions are declared by the tool**: "delete the draft" for "create a
  draft", "move it back" for "move the file". A workflow author picks from
  them; they are not invented at run time.
- **An undo is an effect like any other.** It passes the gate. Before it acts
  it confirms that its target is the thing this run created: the ID the
  service returned, the file whose hash the run recorded. If that cannot be
  confirmed, the undo does not run and the run needs fixing by hand.
- **The checker orders the risk.** After a **Final** step only **Reads** and
  **Repeat-safe** steps may follow. A workflow that places a step that can
  fail for good after a Final step is refused, with the fix offered: move the
  Final step later or split the workflow. A Final step with no **Ask me
  first** before it and no standing permission is refused too.
- **Missing undo is never assumed away.** A 2026 research system for agent
  compensation treats a tool with no known undo as having no side effects.
  Sovra does the opposite: no undo means **Final**.
- **A failed undo is its own state: Needs fixing by hand.** The run stops. It
  lists exactly what is done, what was put back, and what was not, and it
  never retries an undo forever.
- **Some things cannot be undone at all.** Something read cannot be unread, and
  a message cannot be unsent. The design does not pretend otherwise; this is
  why the gate below controls what reaches a step in the first place.
- **No isolation.** Two runs can touch the same thing at once. Workflows get a
  "one at a time" setting by default, and the checker flags two workflows that
  write to the same place. A later addition, taken from the outside reports,
  is a named hold: a step that can be undone marks what it touched as
  "pending" in the journal, so another run sees that and waits.

For people, all of this is one button, **Put it back**, with a list of what it
will and will not restore before they press it.

## Asking a person

### One durable record

An approval is a journal entry, not a channel held in memory. It records what
is being asked, the exact content it covers, who may answer, when it expires
and what happens then.

- It survives restarts and shows as a card in the workflow's chat, on the
  bell, on the workflow's card, and on paired phones.
- It replaces nothing at first. The five separate approval mechanisms Sovra
  has today (terminal, GitHub, coding agents, messages, screens) keep working
  and can move onto this record later.
- An answer is used once. This is what `EgressGate` in `sovra-core` already
  implements and nothing calls.
- Every wait has a time limit and a declared result when it passes: refuse
  (the default), skip, or ask someone else. **Silence never counts as yes**,
  and an answer that arrives after the limit is rejected.
- The answer, the person, the time and the content hash go into the history.
- The buttons are **Yes**, **No**, **Change it** and **Ask for more**. **No**
  takes the same single tap as **Yes**. **Change it** makes a new action, and
  the question is asked again.
- Questions are asked before changes and sends, not before reads. That avoids
  approving the plan and then being asked again straight away for the first
  safe step.

This matches how the open protocols model a pause. AG-UI ends the run with an
"interrupt" outcome and resumes with a new run that answers every open
question. MCP's current revision returns an "input required" result that the
client answers in a follow-up request. A2A has explicit "input required" and
"auth required" states. One internal record maps to all three at the edges
([evidence](2026-12-23-agentic-workflows-research.md#asking-a-person)). No
one protocol covers an approval tied to an action, a second person, and an
expiry, so Sovra keeps its own record and treats the protocols as adapters.

### What an approval covers

An approval authorises one exact action, once, for a limited time. It is not
a general "carry on".

- **What is hashed.** The tool and operation, its full arguments in canonical
  form, the bytes of every file involved (not the file's name), the resolved
  list of recipients (not the name of a group), the account, the class of the
  call, the workflow version, the version of the rules in force, and what the
  person was shown.
- **Checked again at the action.** Immediately before the call, the gate
  recomputes the hash from what is about to be sent. Any difference voids the
  approval and the question is asked again.
- **Nothing sits between the question and the action.** The checker refuses a
  workflow with a step between an **Ask me first** and the action it covers.
  Lists and groups are resolved before the question, not after.
- **Staged work is sent from Sovra's copy.** Where a draft is prepared and
  then sent, the send uses the bytes that were approved. If the service holds
  the draft and it cannot be compared with what was approved, it counts as
  changed.

### How strong an answer has to be

Each step has a "how careful" dial with four levels.

| Level | On screen | What happens |
| --- | --- | --- |
| 0 | Runs by itself | Fixed steps only, no AI |
| 1 | An AI may read | AI steps that read and decide; quarantined if anything is from outside |
| 2 | Asks one person | A tap in Sovra, on the desktop or a paired phone |
| 3 | Asks two people | Two different people; whoever asked cannot approve; each confirms on their phone with fingerprint or face |

- **The strongest answers are signed by the paired phone's hardware key.**
  The key is kept in the phone's secure hardware and is unlocked by
  fingerprint or face. What it signs is the action's hash mixed with a fresh
  random value, so an old signature cannot be replayed. The strongest answer
  is for Final steps where the rules ask for it, opening the house, and
  anything a company marks.
- **Why not a passkey.** `claude.md`, `grokBot.md` and the Claude Doc
  proposed a passkey that signs the action's hash. The check of 2026-12-24
  found three obstacles: the standard requires a random challenge, a Mac app
  needs a registered web domain, and Linux has no system support yet. So the
  owner chose the paired phone ([decision 22](#decisions-for-the-owner)).
- A signature proves who approved and which action. It does not prove what
  the screen showed. So the highest-risk actions show the details on the
  phone as well.
- A checkpoint can set who may answer: a named person, a role, or a number of
  people from a group. It can require that whoever asked for the action, or
  last edited the workflow, is not the one who approves it. A handed-over
  approval right is recorded, limited in time, and never wider than the
  person's own.
- For a Final action the person re-enters one key fact, such as the amount,
  instead of only pressing a button.
- **A signature with meaning** is added in the company wave for records that
  need an electronic signature: the signer's name, the time, what the
  signature means, and a re-entered credential. United States rule 21 CFR
  Part 11 requires those, linked to the record, and two components such as
  an ID and a password at the first signing in a session. Whether a phone's
  hardware key with fingerprint or face meets "two components" is a legal
  reading this plan does not make.
- Signing with the phone's hardware key is designed. It has not been built
  or tried on either phone app.
- A company's own sign-in system can carry the request through the OpenID CIBA
  flow. That is an adapter for later, never the only record.

**Chat messages.** WhatsApp and Telegram tell a person that something is
waiting and link to it. A reply or a button in the chat does not approve
anything, at home or in a company
([decision 10](#decisions-for-the-owner)).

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
- **Content from outside is shown as what it is.** It appears as plain text in
  a marked box, at full length, with no formatting applied and hidden
  characters made visible. Sovra's own words are never inside that box, so
  text such as "security check passed" inside a draft cannot pass for Sovra
  speaking. Every address in it is listed separately, with new ones and
  near-copies of known ones flagged.
- **Standing permission is narrow and exact.** "Always allow sending this
  report to this address" binds to that workflow version, that action and that
  destination. A change to any of them asks again. A standing permission
  never satisfies the floor rule below.
- **Risk decides, not habit.** Payments, deletions, and anything sent to a new
  destination ask regardless of history. Locks and alarms follow the one
  stated rule in [At home](#at-home).
- **Stage, then commit**, where the tool allows it: prepare drafts, then ask
  once to send them all.
- **Routine replies do not train blind approval.** A workflow that answers
  whoever wrote in would otherwise ask on every message. Three things lower
  that: a declared "reply to the sender" destination
  ([rule 6](#the-rules-none-of-which-is-a-prompt)), reviewing a batch of
  same-shaped replies together, and the checker offering the split that
  removes the question altogether, where the replying step holds no private
  data.
- **Reflex approval is watched.** Answers given faster than the content could
  be read are counted and shown to the person, and in a company to whoever
  owns the workflow.

## Safety by construction

### The threat

A model cannot reliably tell instructions from data. Text it reads from a web
page, an email or a file can redirect it. The published position of the people
who study this is consistent: detection and careful prompting give no
guarantee, and the dependable defenses limit what an agent that has read
untrusted text is able to do
([evidence](2026-12-23-agentic-workflows-research.md#safety-enforced-by-design)).
`claude.md` cites a 2026 paper in which twelve published prompt-level
defences were broken by adaptive attacks, most more than nine times in ten;
that figure was not checked here.

Two documented incidents show the shape. In EchoLeak (2025), one email made
Microsoft 365 Copilot send out internal data with no click, past a
prompt-injection classifier and through an allowed domain. Anthropic described
a case where a planted file made its own agent upload data through an allowed
address while the sandbox held.

### What the attack review found

The first version of these rules was reviewed by writing twenty attacks
against it ([review](2026-12-24-workflow-attack-review.md)). The attacks were
aimed at the quiet spots. As written then, the rules stopped none outright:
five ended with a person being asked, nine got through, four were unclear
because the text was silent, and two were mixed. The review proposed fifteen
rules. All fifteen are in the rules below, and a table at the end of this
section shows where each one went. The review was on paper; nothing was run.

### The rules, none of which is a prompt

**1. The plan is fixed before untrusted data is read.** The workflow is the
plan. A helper inside a step cannot add a step, reorder steps, or start
another workflow that the definition does not name. This is the "plan then
execute" pattern, and it comes free from the workflow being data. It protects
the order of actions and not their content, which is why the rules below
exist.

**2. A step has only what it declares.** A helper step is built with the tools
listed on that step and nothing else. A code step gets the imports and hosts
its plugin declared. Access that was never handed over cannot be talked into
use.

- A connected tool is approved by the hash of its name, its description and
  the shape of its inputs and outputs, not only by a protocol version. If the
  service changes any of them, the tool is switched off in every workflow
  until a person approves it again.
- A tool's description is text from outside. It can steer a helper, so it
  carries that label like any other outside content.

**3. One gate for every effect, of every step kind.** Every read of private
data, every change and every send passes one pure function in `sovra-core`:

```text
decide(who, workflow, step and its kind, tool, class of this call,
       leaves this computer?, destination, who else can see it,
       labels on the data, trigger event, approval, budgets, rules in force)
  -> allow | ask (why) | refuse (why)
```

It is called for **Do** steps, for every tool call of a helper or a Team
through the existing tool-call hook, for every brokered call of a **Code**
step, for calls into another workflow, and for undo actions. No step kind has
a path around it. The gate's answer, its reason and the version of the rules
it used are journaled. **If the gate cannot reach a decision**, for example
because a company's rules file cannot be verified, the answer is refuse.

**4. Leaving this computer is sending.** A web fetch, a web search, and a
"reads only" call to a connected service each deliver their arguments to
another computer. The gate judges them as sends, with that host as the
destination, whatever the call's class. A helper that has read private data
cannot fetch an address it composed without the floor in rule 6 applying.

**5. Data carries labels, and they stay with it.** Every value in a run
carries where it came from:

- **From outside**: web pages, inbound messages from anyone but the owner,
  email bodies, files from elsewhere, results and tool descriptions from
  connected services, names and free text reported by devices, and any
  written procedure a workflow was drafted from.
- **Private**: the person's files, memory, accounts and saved work.

A value can carry both.

- **A model's output inherits everything the step read.** The result of a
  helper, a Team or a Decide step carries the union of the labels of its
  inputs, its tool results, the tool descriptions it was given and any memory
  it read. An address a model composes is from outside if anything it read
  was.
- **Labels are stored with what is saved.** An artifact, a file a workflow
  writes, a draft and a memory fact keep their labels. A folder being the
  person's own does not clear them: a digest of web pages saved into the
  person's Reports folder is private and from outside, and the next workflow
  that reads it gets both labels.
- **Only a declared check removes a label**: a Decide step under rule 7, a
  match against a list the person wrote, or a person's decision. Free text
  never loses a label by passing a type check.
- **Chat respects them too.** The gate reaches ordinary chat at the end of
  wave 3 ([decision 11](#decisions-for-the-owner)). From then a fact that
  came from outside is shown as such and treated as such. Until then, a
  memory fact written by a workflow from outside content is marked so in
  memory and chat does not hide the mark.

**6. The floor.** The gate applies a built-in floor that rules can tighten
and nothing can loosen: not a setting, not a company allowance, and not a
standing permission.

- **Outside content, private data and an outward effect never meet without a
  person.** When the data in a call is both from outside and private, or the
  step making the call has read both, and the call sends data out or is
  **Final**, the call needs **Ask me first**. This holds for every step kind:
  a **Do** step sending a helper's result is judged on the labels of that
  result, not on the fact that no helper made the call. This is Meta's "Rule
  of Two" and the "lethal trifecta", enforced by the engine.
- **A destination that comes from outside is refused.** A destination is a
  recipient, a web address, an account, a channel, or a folder or file path.
  Destinations come from the workflow definition or from the person. There
  are two declared exceptions, and each turns the refusal into a question,
  never into a silent yes:
  - the step declares **reply to the sender**, and the destination is exactly
    the verified sender of the event that started the run;
  - the step declares **ask me where to send**.

  In both, the person sees the destination, flagged if this workflow has not
  sent there before. Rules can remove either exception. With nobody to ask,
  the wait rules apply, and the default on expiry is refuse.
- **A branch chosen from outside content does not reach a Final step
  unasked.** If the yes or no that led to a Final step came from a **Decide**
  or an **If** over outside content, that step asks.
- The checker finds these combinations when the workflow is saved and explains
  them on the **What this can do** card, with the fix offered: split the step
  so that the part that reads outside content holds nothing private.

**7. Untrusted text is read in quarantine.** The **Decide** step is a model
with no tools. Its answer must fit a declared type.

- A yes/no or a choice from a short list the author wrote loses the **from
  outside** label, because an attacker can at most pick one of the branches
  the author already wrote.
- A number, named fields and free text keep every label.
- **No answer ever loses the private label.** A yes or no about private data
  still reveals something about it.
- The checker warns when one Decide step reads private data and outside
  content together and its answer can reach something others can see, and
  offers the split. Company rules can refuse it.
- The number of Decide-derived answers that may reach an effect others can
  see is capped per run and per day, so a record cannot be read out one bit
  at a time without a limit being hit.

This is the dual-model pattern. Treating low-information typed answers as
safe is an idea the FIDES paper proposes and does not evaluate. The attack
review narrowed it to the two answer types above, and rules can switch it
off.

**8. Secrets never enter a step.** A step asks the runtime to make a call; the
runtime attaches the credential. Helpers, plugin code and workflow files never
see a key or a token. This is already how account tools work, and it extends
to code steps as a brokered call. On a server the secret comes from a store
behind a port with more than one adapter, since a server has no keychain
([deploying](#deploying-to-a-server)).

**9. Drafting and repairing are run-time risks too.** Rules 1 and 6 guard a
running workflow. When a workflow is drafted from a document, or a repair is
proposed from a failed run's error text, a model reads untrusted text and
proposes steps. So every destination, tool, account or folder that came from
such text is marked "not from you" and confirmed one at a time, and the list
of changes that count as widening is long
([self-building](#self-building-with-limits)).

### What a destination allowance means

An allowance is not "this domain is fine". Both incidents above went out
through an allowed domain. In this design an outbound allowance names four
things: the operation, the destination, the account, and **who else can see
that place**. "Send a Telegram message to me" and "create a draft in my mail"
are allowances; "post to the client channel" is a different one because other
people read it. Each workflow's full list of destinations, with who can see
each, is shown on its card.

**Links inside content are a way out.** A message sent only to its owner can
still leak if it contains a web address that the messaging service fetches to
build a preview, or an image address a mail program loads. So:

- when content carries both labels, every web address in it that is not on
  the workflow's destination list is replaced by a note saying a link was
  removed, before the content is sent or shown for approval, and the removal
  is recorded;
- where a question is being asked anyway, the removed addresses are listed so
  the person can put one back;
- where a channel offers a switch for link previews, sends from a workflow
  turn it off.

Until this is built, links inside content sent to an allowed destination
remain an open channel, and the plan says so
[below](#what-this-does-not-solve).

### Code steps

- Only the sealed box. Its existing limits apply: a fresh copy per call, no
  files, no clock, no randomness, no processes, declared hosts only, fuel,
  time and memory caps.
- **Every brokered call a code step makes passes the gate with the labels of
  its input.** A declared host is not enough: the allowance names the host,
  the operation and the account, and the account is fixed by the workflow.
  The plugin's input cannot choose which account or bucket on that host
  receives the data.
- The lesson from n8n is that sandboxes built by filtering a dynamic language
  inside the main process keep failing as the language changes. The sealed box
  is the other kind: the code has no way to name what it was not given.
- A step's typed contract comes from the plugin's declared tool, so the engine
  validates inputs and outputs.
- The sandbox is one layer. The interpreter must be kept patched, and hub
  deployments add the operating system's own confinement. `claude.md` and the
  Claude Doc recommend staying on the `wasmi` interpreter because of 2026
  sandbox-escape advisories in a compiling engine; those advisories were not
  checked here.
- Heavier code than the sealed box can carry runs in a separate confined
  process, and only on a server. That is a later tier, not a way to add a
  script step.

### A record others can trust

The signed, hash-chained history that Groups use gains events for automation:
run started and finished, step started and finished with hashes of input and
output, question asked and answered and by whom, refusals by the gate, the
workflow version, the version of the rules, the model used, and whether a
person or the engine started the action.

- The chain stores hashes. The content stays in the journal under the
  retention setting, so deleting old content does not break the chain.
  Personal data can then be erased while the proof remains. Whether a
  remaining hash still counts as personal data needs a legal reading.
- On one computer, a hash chain shows accidental or partial tampering but
  cannot stop someone who controls the whole machine from rewriting all of it.
  A second witness closes that gap: a paired phone or other group computers
  co-sign checkpoints, which Groups already do for their own history.
- A run's record can be exported as a file a reviewer can verify without
  Sovra.

### Check against the OWASP agentic list

| OWASP risk (2026 list) | What answers it here | What is left |
| --- | --- | --- |
| Agent goal hijack | Fixed plan; quarantined reading; labels and the floor | A wrong but permitted choice inside one step |
| Tool misuse | One gate for every step kind; per-step tools; class per call; budgets | A tool defined too broadly, such as "send to anyone" |
| Identity and privilege abuse | Each workflow has its own grants; brokered credentials; sub-workflows never wider than the parent | Someone who controls the computer can read secrets in memory |
| Supply chain | Plugin code approved by package hash; tool definitions pinned by hash; no code outside the sealed box; signed updates | Signed code that is malicious |
| Unexpected code execution | No expression language; no script steps; sealed box only | A flaw in the sandbox itself |
| Memory and context poisoning | Labels stored with memory facts; a workflow's memory writes are attributed to it | Slow poisoning through feedback used in training |
| Insecure communication between agents | Typed handoffs inside the engine; sender proven by the connection, as coding agents already do | A trusted remote agent that has been taken over |
| Cascading failures | Limits, daily and per-sender budgets, overlap rules, undo, four stop levels | A Final effect made before anyone notices |
| Human trust exploitation | Fewer questions; real content in a marked box; descriptions not written by the model; approvals tied to the action | A person approving something wrong but plausible |
| Rogue agents | A helper cannot outlive its step, widen its tools, or turn a workflow on | Tests being gamed, so a person still accepts each change |

### What this does not solve

- **Wrong text.** If a summary is manipulated but triggers no action, the gate
  has nothing to refuse. A false statement delivered to a fixed, allowed
  reader breaks no rule. The origin label is shown beside such content in
  Sovra, and a message a workflow sends carries a line saying which parts
  came from outside, so the label does not stop at Sovra's edge.
- **A person who approves without reading**, or who is persuaded by content
  that was written to persuade. The display rules and the lower volume reduce
  this; no rule removes it.
- **A service the person chose to trust.** A connected service receives
  whatever is passed to it and can claim a class nobody can check. The design
  shows this plainly on the card. It cannot verify the service.
- **Slow leaks.** Any visible outcome that depends on private data reveals
  something about it. The cap in rule 7 slows this and does not close it.
- **A workflow that was written to trust a judgement.** If the author writes
  "unlock when a model thinks this message is genuine", the engine asks at
  the unlock; the judgement itself stays steerable.
- **A device that reports a false fact**, side channels, and anyone who
  controls the computer itself.
- **Links inside content**, until the link rule above is built.
- **Prompt injection is not solved by this or any published design.** The
  authors of CaMeL, the best-known design of this kind, say so themselves.
- **Usefulness has a cost.** In its authors' tests CaMeL completed 77% of
  benchmark tasks against 84% undefended, and used about 2.8 times the input
  tokens on the median task. Some workflows will need a split or an approval
  that a looser tool would not ask for.

### Where the fifteen rules from the attack review went

| Review rule | In this plan |
| --- | --- |
| 1. Any call that leaves the computer is a send | Rule 4; the second property of a call in [What happens to a step](#what-happens-to-a-step) |
| 2. The floor applies to every step kind; a standing permission cannot satisfy it | Rules 3 and 6; [Fewer, better questions](#fewer-better-questions) |
| 3. Model output inherits every label; a Team is one helper | Rule 5; the Team row in [Steps](#steps) |
| 4. Decide clears "from outside" only; caps; a branch from outside content does not reach a Final step unasked | Rules 6 and 7 |
| 5. Labels are stored with what is saved | Rule 5 |
| 6. Destinations seen by others; links in content | [What a destination allowance means](#what-a-destination-allowance-means) |
| 7. Code steps pass the gate | Rule 3; [Code steps](#code-steps) |
| 8. What an approval hashes | [What an approval covers](#what-an-approval-covers) |
| 9. Trigger identity; daily and per-sender budgets; what a limit does | [When a workflow starts](#when-a-workflow-starts); [Limits](#limits-every-workflow-has) |
| 10. Class per call; checked undo; values checked by field type | [What happens to a step](#what-happens-to-a-step); [Undo and failure](#undo-and-failure); [Passing data](#passing-data-without-a-formula-language) |
| 11. Pinned tool definitions; a declared undo is a claim | Rule 2; [What happens to a step](#what-happens-to-a-step) |
| 12. Draft and repair time | Rule 9; [From a document](#from-a-document-to-a-workflow); [Self-building](#self-building-with-limits) |
| 13. Approval display; batch review; reply to sender | [Fewer, better questions](#fewer-better-questions) |
| 14. Device values | Rule 5; [At home](#at-home) |
| 15. Two contradictions | "Refused or asked": rule 6. Locks: the one rule in [At home](#at-home) |

## Helpers, tools and code talking to each other

| Link | Today | Plan |
| --- | --- | --- |
| Helper to helper, inside a workflow | Team members share a transcript under a Conductor | A typed handoff: one step's typed result is the next step's input, carrying its labels. The next helper receives only the fields the workflow maps to it, never the earlier helper's transcript. Free conversation stays inside a **Team** step with its existing caps. |
| Workflow to tools | MCP client over Streamable HTTP and local programs; no approval per call in chat | Each tool becomes a **Do** action with a class, through the gate. The tool's definition is pinned by hash. A server's request for input becomes a durable **Ask me first**. |
| Workflow to code | Sealed-box plugin tools | **Code** step with a typed contract and brokered calls, each through the gate. |
| Workflow to coding agents | ACP child processes with a private local message server | A **Do** action "give this task to a coding agent" that waits durably for the result. |
| Run to screen | AG-UI events for teams | Runs stream as AG-UI events with a workflow activity, so chat, the run view and phones share one stream. No new ad-hoc event family. |
| Other programs to Sovra | Development and sample MCP servers | Later, and off by default: chosen workflows offered as MCP tools on this computer only. |
| Sovra to agents on other computers | Not used; the coding-agents design records that A2A is for agents on different servers | Stays off. If an organisation needs hub-to-hub handoffs, A2A is the candidate at that edge, with signed agent cards and every request authorised by the gate. ACP has merged into A2A, so it is not a separate option. |

- Everything that arrives over these protocols is from outside, including a
  signed reply from a known agent. A signature proves who sent it, not that
  it is safe.
- A second helper is worth having when it needs different tools, a different
  model, or an independent check. Otherwise one helper or an ordinary step
  does the work. The outside reports cite a study that found failure rates of
  41% to 86.7% across seven multi-agent frameworks and traced most failures
  to system design; that figure was not checked here.
- A helper inside a workflow cannot hand work to another helper on its own.
  Handing over is a request to the engine, which the definition either names
  or does not.

MCP is not relied on for durability. The research run refuted the claim that a
late-2025 MCP revision made durable tasks a protocol feature.

## Building and documenting itself

### Self-documenting

Every workflow produces its own document, regenerated from the definition and
the history whenever either changes:

- what it does, as the plain sentences of its steps;
- a diagram;
- **What this can do**: data read, changes made, destinations and who can see
  them, questions asked;
- what **Put it back** restores and what it cannot;
- its versions, who changed what, and who turned it on;
- which controls it is covered by, where there are any;
- recent runs and their outcomes.

Because the document is derived, it cannot drift from the workflow. It
carries the workflow's hash, and a document whose hash no longer matches is
marked out of date. Company rules can refuse to turn a workflow on while its
document is out of date. Facts come from the definition; judgements, such as
whether a risk is acceptable, are left blank for a named person. In a company
the document is the written procedure, and a version of it can be recorded
with the existing decision records, where the drafter cannot be the one who
accepts.

### Self-building, with limits

Sovra can propose workflows and changes to them. It cannot put them into
effect, and it can never give itself more authority.

- **Suggest from habit.** Data mining already proposes a skill from repeated
  steps and adds it only on confirmation. The same finding can propose a
  workflow.
- **Repair as a proposal.** When a run fails for a reason Sovra can see, such
  as a renamed folder, it offers a change shown as a before-and-after. The
  error text of a failed run is from outside: a service's message that says
  "use this other folder" is a suggestion from that service, and anything
  taken from it is marked "not from you".
- **A change that widens access is never automatic.** It always needs the
  person, and in a company the second person. Widening means any of:
  - a new tool, destination, account or host;
  - a broader or more visible folder, channel or list on the same service;
  - a looser class, or a changed or removed undo;
  - a removed or moved **Ask me first**, or a weaker answer strength;
  - a raised limit or budget;
  - a changed **Decide** question, comparison or list of choices;
  - a changed **When**.
- **A gate the assistant cannot edit.** A workflow can carry test cases: sample
  inputs with expected outcomes. A proposed change must pass them in **Try it**
  mode before it is offered. The assistant may add cases; removing or changing
  one is a change the person approves. Tests the assistant wrote do not count
  alone, and passing cases say nothing about who can see a folder.
- **Run alongside.** Before a person accepts a change, the new version can run
  beside the current one on the same inputs with every effect as "would do",
  and the differences are shown. Recorded results stop applying once the
  changed version takes a different path, so those cases are shown as "not
  comparable" and not as passed.
- **Every version is kept**, with who or what proposed it, and one action
  returns to the previous one. Going back selects the earlier version; it does
  not undo effects already sent.
- **What the proposer can never change**: its own tools, budgets, destinations
  or approval steps; the rules, controls, tests and scoring used to judge its
  proposals; signing keys; the history.

A regulated site can agree in advance which small changes may be accepted
under which tests, following the idea of a predetermined change control plan
that the United States Food and Drug Administration uses for devices.
Everything else is a new version that goes through the full path. This idea
comes from `claude.md` and the Claude Doc; the guidance text was not read
here.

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

| **When** | Source | Trust | Wave |
| --- | --- | --- | --- |
| I press **Run** or type `/<name>` | The person | Trusted | 2 |
| At a time | The existing schedule rules | Trusted | 2 |
| Another workflow finishes | The engine | Inherits labels | 3 |
| A message arrives | WhatsApp and Telegram, as today | Owner trusted; anyone else **from outside** | 3 |
| A file appears or changes in a folder | The file index | The file's content and its name are **from outside** unless the folder is marked as the person's own and nothing else writes to it | 3 |
| An email arrives | Google and Microsoft connections | **From outside** | 3 |
| A device does something | The home connection | The event is a fact; names and free text from the device are **from outside** | 7 |
| A web request arrives | A local listener | **From outside** | 9, off by default |

The Schedules page stays as it is, and a schedule can start a workflow.

**Every event has an identity.** Each trigger gives its events a stable ID:
the message's own ID, the file's path and content hash, the schedule slot,
the device event's sequence. The store keeps the IDs already used.

- One event starts at most one run. The same email delivered twenty times is
  one run.
- The repeat-safe key of every step derives from that ID, so even a second
  run that slipped through carries the same key to the service.
- "One at a time" queues different events. It never runs the same event
  twice.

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
  trigger source. `claude.md` puts MQTT first; this plan keeps Home
  Assistant first because that evidence was checked, and either order fits
  the same port.
- **Where the code goes.** Plugin code is refused local addresses by design,
  and plugins cannot contribute triggers. The first home connection is
  therefore a built-in adapter behind a `sovra-core` port, in its own crate
  because it has its own dependency set. MQTT is a second adapter later;
  speaking Matter directly is not planned until the Rust library has a stable
  release.
- **Least access.** The guide tells the person to make a separate, non-admin
  Home Assistant user for Sovra. Inside Sovra the person ticks the devices a
  workflow may use.
- **Nothing depends on the internet.** Events and commands stay on the local
  network. A local model can serve **Decide** and **Ask a helper** steps. With
  no model reachable, fixed rules keep running and only suggestions stop.

**Four classes of device.** The class decides what a workflow may do, and it
comes from the kind of device, not from the workflow.

| Class | Examples | Rule |
| --- | --- | --- |
| Information | Lights, notifications, a speaker's volume | A workflow may act |
| Comfort | Heating and cooling, within limits the person set | A helper may suggest a value; the engine keeps it inside the limits |
| Security | Locks, garage doors, gates, alarms | **Final**; see the rule below |
| Life safety | Gas, boilers, smoke and carbon monoxide alarms | Read only. Sovra never commands them |

- A device whose kind Sovra does not know is treated as Security. A smart
  plug is Security until the person says what is plugged into it.
- **Names and text from devices are from outside.** A phone's name, a track
  title and a doorbell's caption are typed by someone else. A workflow that
  acts on a Security device compares the device's stable ID, never its name.

**The one rule for Security devices.** This replaces two passages that
disagreed in the first version of this plan.

- A Security device asks every time. When the question is answered from a
  phone or from outside the house it needs the strongest answer: the phone's
  hardware key, unlocked by fingerprint or face.
- The person may let **one workflow act alone on one device**. That allowance
  holds only when every input that leads to the step is trusted: a time, the
  person pressing **Run**, or an event from a device the person ticked,
  matched by its ID. If a message from anyone, a web page, a device's name or
  text, or a **Decide** over outside content chose the branch or supplied a
  value, the allowance does not apply and the step asks.
- The allowance is given separately for making the house more secure (lock,
  close, arm) and for making it less secure (unlock, open, disarm). The
  second is off unless the person switches it on for that workflow and that
  device.
- A message that says "unlock the door" is never enough. Sovra answers with a
  link, and the unlock needs the strongest answer from the person's phone.
- Whether the allowance exists at all is still the owner's to decide
  ([decision 9](#decisions-for-the-owner)).

This is stricter than Home Assistant, which exposes garage doors by default.

## Running it everywhere

### One codebase, three shapes

| Shape | For | What changes |
| --- | --- | --- |
| **Desktop** | Trying and building workflows | Workflows that are on keep Sovra running with the window closed. Opt-in **Start Sovra when I sign in**. |
| **Hub** | An always-on home or office computer, including a Raspberry Pi | The same runtime in a second build with no interface. Managed from the desktop app or a paired phone. Installed as a system service. |
| **Server** | An organisation's own servers or cluster | The hub build as a signed runner, started with a signed bundle. |

The same engine serves all three. What differs is a profile: a named starting
set of rules (home, office, regulated) that switches controls on or off and
never changes how a control works.

### The hub

**What the check found.** Spike 2 asked whether the desktop program can run
with no window. It was answered on 2026-12-23 by reading the code and
inspecting an older debug build of the main checkout. Nothing was built for
it.

- **The desktop program cannot load without the desktop libraries.** That
  build needs WebKitGTK, GTK, xcb, xkbcommon and ALSA before `main` runs. On a
  computer without them even `--status` cannot start. A "no window" switch
  therefore suits only a computer that already has a desktop installed.
- **The runtime already runs without a window.** `--code-headless` starts the
  same services as the desktop (`crates/sovra-app/src/main.rs`): the store,
  providers, messaging, phone access, groups and schedules.
- **The interface libraries come from two crates.** GTK, WebKit and xkbcommon
  arrive only through `sovra-ui`, and ALSA only through `sovra-audio`.
  `sovra-runtime` depends on neither.

So the hub is **a second build without `sovra-ui` and `sovra-audio`**, most
simply a new binary crate (for example `sovra-hub`) with shared start-up
wiring moved out of `sovra-app`'s `main.rs`. It needs a row in the layering
table in `xtask/src/deps.rs`. No existing feature flag removes the interface.
[Decision 12](#decisions-for-the-owner) records the choice.

**What has to move before a hub can run for long.** Each of these lives in
the interface today, or assumes one:

1. Chats from scheduled runs are saved by the interface. A hub would run them
   and keep no chat.
2. The event channel is unbounded and expects a reader. A hub that does not
   drain it grows in memory.
3. Connected services load only when the interface sends its first `Load`.
4. Window state is reported by the interface, so `--status` would say
   "starting" forever and a second launch would wait and then report no
   answer.
5. The rule that keeps Sovra alive ignores schedules and messaging
   (`crates/sovra-core/src/residency.rs`), and the quit-after-close logic is
   in the interface.
6. Release builds keep secrets in the operating system's keychain. A server
   without one cannot open the phone key.
7. Sign-in pages for Google, Microsoft and GitHub are opened by the
   interface.
8. There is no service file and no start-at-sign-in code.
9. A paired phone works without a window for reading data, answering
   approvals, coding-agent actions and plugin pages. Clicking, typing and
   ordinary chat sending go through the window and would not work on a hub.

**What is not known.** The measured build was an older x86_64 debug build:
934 MB with debug data, 16 directly linked libraries. That is not a hub size
and not a release size. The size and memory use of a hub build, whether it
builds for arm64, and whether it can be one static file are all unproven:
several dependencies compile C code. The first version of this plan said a
hub could be "a single static file for a Raspberry Pi"; that claim is
withdrawn until wave 5, which starts by building one and measuring it. A hub
can be built on this computer but not run on a Raspberry Pi here. No Sovra
runs on a Raspberry Pi today: `--raspberry-pi-mcp` is a helper on the desktop
that reaches a Pi over SSH.

**How a hub is run.** The recommended way is the least exposed one:

- **No web interface and no open port.** The hub is managed over the encrypted
  peer connection that paired phones already use. Pairing a hub is the same
  act as pairing a phone, and a terminal can print the pairing code. This
  keeps the sovereign promise and removes the attack surface that hurt n8n
  most.
- **The desktop is the editor.** A person builds and tries a workflow on the
  desktop, then chooses **Run this on** and picks the hub.
- **One device owns a workflow.** Each workflow that is on runs on exactly one
  device. Two computers that lose contact cannot agree on who should run a
  schedule, and no reliable method was found to make them. Definitions and
  rules sync through Groups; journals do not.
- **Service installation.** A hardened system service on Linux (its own user,
  a read-only system, one writable data folder, no new privileges), and the
  equivalents on macOS and Windows.

### Deploying to a server

This section comes from the outside reports and the Claude Doc, which are
stronger here than the first version of this plan. Its facts about signing
tools and clusters were not checked by this project. The one exception is
the sealing fact near the end of this section.

Pressing **Deploy** joins two things that are signed separately:

- **The runner** is the hub build. It is built once per release, reproducibly,
  and signed once. There is one program to audit and patch.
- **The bundle** holds one workflow: its definition, the rules it runs under,
  its code modules by hash, the controls it is covered by, its generated
  document, the kinds of connection and the names of the secrets it needs,
  and the lowest runner version it accepts. It never holds a secret's value.
  Large model files stay outside and are named by hash.

No compiler runs on the person's computer, and no new program is produced per
workflow. Building a program per workflow would need a toolchain on every
desktop and would make each workflow new code to audit.

- **The runner refuses to start** a bundle that is unsigned, altered, revoked,
  or too new for it. A signed list of revoked runners and bundles is checked
  at start. The list has an expiry, so a site with no network knows when its
  list is out of date.
- **Runner and bundle have separate versions.** Runs in progress finish on
  the version they started with. Going back selects the previous signed
  bundle and does not undo effects already sent.
- **Secrets** come from a `SecretBroker` port: the keychain on a desktop, a
  sealed file on a small computer, the cluster's secret store or a key
  service on a server. The journal is encrypted with keys from the same port
  where the rules require it.
- **Targets**, in the order they are built
  ([decision 15](#decisions-for-the-owner)): a Linux service on an always-on
  computer; one file for Linux and a Raspberry Pi, with the bundle sealed
  inside the runner; a container image that Sovra writes itself, with no
  Docker installed, for amd64 and arm64; cluster files, with a clean shutdown
  sequence; an offline package.
- **In a cluster** the default is one copy with its own disk. The pod runs as
  a non-root user with a read-only filesystem, and network access is denied
  except to the destinations the bundle declares. The cluster is set to
  refuse an image whose signature does not verify. The runner offers a health
  check address inside the cluster and nothing else; there is no management
  page.
- **With no network at all**, the image, its signatures, the component list,
  the build record and the trust root ship together, and checking them works
  offline with a key the organisation holds. An organisation should be able
  to rebuild the runner from source and get the same hash.

**Sealing a bundle into the program file.** Three of the four outside
reports recommend it, because it gives literally one file to copy. They
disagreed on a fact that decides it: `claude.md` says adding a bundle to a
program file breaks the operating system's signature on macOS and Windows,
and `grokBot.md` says the `libsui` library avoids that.

The fact was checked on 2026-12-24. The library's own README says that
writing into a Mac program file invalidates its existing signature. So every
deploy on a Mac would need the program signed again. Nobody here has tried
it on a Mac or on Windows.

The decision ([decision 14](#decisions-for-the-owner)): a bundle is a
separate signed file beside one signed runner. Linux and a Raspberry Pi also
get a one-file export, with the bundle sealed inside the runner, because
nothing there needs signing again.

Three things have to exist before any of this ships, and none does today:
signed, reproducible builds of the runner (binary releases are paused);
someone who holds the signing keys and a plan for losing one
([decision 16](#decisions-for-the-owner)); and the secret store port.

### Delivering it

- Builds stay from source for now, as the roadmap says. When binaries resume,
  the runner comes first.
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
| A stop control that halts in a safe state | EU AI Act Article 14(4)(e) | Four stop levels; a stopped run is a recorded state that can be undone or resumed |
| Override and reverse | EU AI Act Article 14(4)(d); GDPR Article 22 | **Ask me first**, **Put it back**, and a required human step for decisions the rules mark as significant |
| Oversight matched to autonomy; awareness of over-reliance | EU AI Act Article 14(3), 14(4)(b) | Risk-based questions; real content shown; no approval written by the model; reflex approval counted |
| Protection enforced outside the model | EU AI Act Article 15(5), on one academic reading; EU Cyber Resilience Act | The gate, per-step tools, the sealed box |
| Audit trail that keeps earlier values and names the actor | 21 CFR Part 11; SEC Rule 17a-4; HIPAA 164.312(b) | Append-only journal; versions never overwritten; every entry names a person or the engine |
| Electronic signature with name, time, meaning, re-entered credential | 21 CFR Part 11 | The signature with meaning on chosen steps, added in the company wave |
| Changes authorised, tested and approved; author is not approver | SOC 2 CC8; ISO/IEC 42001 | Versions, **Try it**, test cases, **Run alongside**, and a second person to turn a workflow on |
| Unique users and least privilege | HIPAA 164.312(a); SOC 2 CC6 | Depends on verified sign-in, which is in progress today |
| Tell people when they are dealing with an AI | EU AI Act Article 50 | A rule that adds a notice to messages a workflow sends |
| Component list, signed security updates, secure defaults, vulnerability reporting | EU Cyber Resilience Act, binding a commercial vendor: reporting since September 2026, the rest from December 2027 | SBOM, signed offline updates, a disclosure policy and a reporting process |
| Data stays where it is | GDPR transfer rules; sector rules | Local models, an offline switch, and every destination listed and logged |
| What bank examiners look for | OCC Bulletin 2026-54, not binding | Approval that is more than a click, least privilege, stop switches, records that reconstruct a decision |

**Rules from the United Arab Emirates and one EU draft.** These rows come
from `claude.md` and the Claude Doc. None was read by this project. The first
is said to have come into force the day before that report was written, with
a clause the report itself calls ambiguous. Counsel has to confirm each
before it supports any claim.

| Rule, as the reports describe it | What it would ask of a workflow |
| --- | --- |
| DIFC Data Protection Regulations, Regulation 10 (a consolidated version said to be in force from 22 December 2026) | Purposes a person defined or approved; an entry in a register of systems, including whether the system decides alone; a named person who owns oversight; notice on first use |
| ADGM Data Protection Regulations 2021, section 20 | A person makes any decision with legal or similarly significant effect; written notice and a way to have it reconsidered |
| UAE Personal Data Protection Law, Article 18 | Human review of an automated decision when the person concerned asks |
| EU GMP Annex 22 (draft) | No generative model on a critical manufacturing path: a rule that forbids **Ask a helper** and **Decide** steps there and allows fixed steps only |

Each of these fits what the engine already plans: a purpose and an owner
recorded on the workflow, a required human step, a notice, and a rule that
forbids model steps on marked paths.

### Rules a company sets

A company sets its rules in a signed file that Sovra verifies and that device
management can deliver. The file can only tighten: turn off triggers, plugins
or cloud models; require questions, a stronger answer or a second person for
classes of action; set retention; restrict destinations; apply a stop. An
allowance in a company's file never loosens the built-in floor.

**Much of this exists already, outside `main`.** The
[regulations work](#what-exists-today) has the rule file, the signature and
minimum revision, the second person's signature, the signed feed with expiry,
the decision record and the fleet status. It decides per operation ("may this
desktop use the terminal"). A workflow gate needs more context than that: the
workflow, the step, the class of the call, the destination and the labels.
The plan is to extend that rule format with those fields and keep its
loading, signing and reporting, not to build a second mechanism. Wave 8
builds on the regulations work, which exists only on this computer. What
happens to it is still the owner's to decide
([decision 21](#decisions-for-the-owner)).

The gate is typed rules in Rust: small, pure, exhaustively matched and
tested, which is also how the regulations work is written. `claude.md`,
`grokBot.md` and the Claude Doc recommend the Cedar policy language from the
start, and `chatGPT.md` describes a model shaped like it. The owner chose
built-in rules first. Cedar comes later, behind the same interface, only if
a company needs it ([decision 8](#decisions-for-the-owner)).

### Regulation documents as controls

Adding a regulation must not mean pasting it into a prompt. A model proposes,
a named person ratifies, and only what was ratified is enforced.

1. **Read** the document and keep an anchor for every clause: the file's
   hash, the section and the paragraph.
2. **Propose** obligations as records: who, when, what, and what evidence is
   needed. These have no force. A model's reading of a legal text is not
   accurate enough to enforce unreviewed.
3. **Ratify.** The person who owns compliance accepts, edits or rejects each
   one and signs. Where the rules require it, a second person signs too.
4. **Bind** each ratified control to one of four things, with a test: a rule
   the checker applies when a workflow is saved, a rule the gate applies at
   each call, a check during the run, or an **Ask me first** step.
5. **Show coverage**: clause, control, test, latest evidence, and every gap.

- Some clauses cannot be automated: "appropriate", "proportionate",
  "reasonable care". Those become a human step tied to the clause's exact
  words, or stay an open gap that is shown as one.
- When a regulation changes, Sovra compares clauses, marks the affected
  controls out of date and lists the workflows that are on and depend on
  them. Company rules can refuse to run a workflow whose controls are out of
  date.
- Sovra never displays "compliant". It shows what was checked, against which
  clause, and by whom.

**What exists.** The regulations work already drafts allow and deny rules
from a regulation document through a plugin skill, requires every rule to
name its source, and has a review page that shows what a draft would allow or
block with the source of each rule. Its second-person signature is the
ratification step for a whole file. What it does not have: an anchor more
exact than a line of text, obligations that are not allow or deny, one
ratification per control, a test per control, coverage, and the out-of-date
mark.

### Evidence pack

Each run can export what a reviewer needs to check it without Sovra: the
workflow version, inputs by hash, the models used, every answer of the gate
with the rules version, approvals with their signatures, the timeline, the
controls that applied, and the component list and build record of the runner.
The records form a hash chain with signed checkpoints. The decision record
and collector in the regulations work are the starting point for the gate's
answers.

### What has to exist first

Regulated use depends on things that are not in Sovra today, and this plan
does not hide them: verified sign-in and organisation roles (in progress),
encryption of the store by the app, a global offline switch, a signed release
of the runner, and a secret store that works on a server. Until they exist,
the honest claim is "supports the controls", not "compliant". Compliance
belongs to the organisation, never to a tool.

## Where the code goes

The engine itself needs no new crate. The project rule is that a crate is
added only for a distinct dependency set or a real boundary, never for
tidiness, and the outside documents between them propose a dozen. The
implementation plan adds no crate until a wave needs its dependencies
([decision 5](#decisions-for-the-owner)). Its
[section 10](2026-12-24-workflows-implementation-plan.md#10-where-the-code-goes)
lists the files one by one, with the state of each.

| Layer | What it gains |
| --- | --- |
| `sovra-core` | `workflows/`: definition types, checker (shape, labels, undo order, limits), the pure state and next-step functions, checked edits that each return their reverse, the flow layout, the run view, the gate, the durable question, plain-sentence and card writers, test-case model, control and coverage types. `Command::Workflow` and `Event::Workflow`. `NavTab::Workflows`. A **Workflow** artifact kind. A workflow skill kind. `WorkflowStore` and `SecretBroker` ports. Phone messages and their shared fixtures. New history events. A workflow activity for AG-UI. |
| `sovra-runtime` | The driver: one owner task per run, timers, waits, resume on start, dispatch to steps, the tool-call hook wired to the gate, the four stop levels, phone answers. The pieces a hub needs that live in the interface today. |
| `sovra-store-surreal` | Tables for runs, journal, waits, timers and used event IDs, each append one transaction, beside the job queue. `?sync=every` stated in the store address. The kill test kept as a regression test. |
| `sovra-adk` | Builder tools for chat: `workflow_plan`, `workflow_read`, `workflow_edit`, `workflow_try`. There is deliberately no tool to turn a workflow on. A helper step built from an explicit tool list and a typed result; a tool-less **Decide** call; handing over as a request to the engine. |
| `sovra-wasm` | Nothing at first. Later, the brokered-call import. |
| `sovra-files` | Clause anchors when reading a regulation. |
| `sovra-mesh` | Co-signing of history checkpoints, which it already does for Groups. |
| `sovra-ui` | `workflow_panel/`: the **Flow**, **Steps** and **Runs** tabs and the card. The plan card and the question row in chat. The Workflows page. The move of My AIs into Models. The three panes that dock beside chat become one small shared slot. |
| `sovra-app` | Wiring. Shared start-up code moves to where the hub can use it. |
| The phone apps | Six proposed messages for the list, one workflow, one run, the controls, the open questions and an answer. The protocol version stays 1. The desktop is built first with fixtures, then both phones. |

New crates this plan expects, each for a dependency set of its own, each
added in the wave that needs it and not before:

| Crate | Why it is separate | Wave |
| --- | --- | --- |
| `sovra-hub` | A second start-up without the interface and sound crates | 5 |
| `sovra-pack` | Signing bundles and writing container images; never linked into the hub | 6 |
| `sovra-home` | The Home Assistant connection and later MQTT | 7 |
| A policy-language crate | Only if a company needs Cedar | Not in a wave |

Not planned as crates: an expression language, an evidence crate (it is a
view of the journal and the existing history), a journal crate, a passkey
crate, a second database adapter, a separate protocol crate, and separate
workflow, compiler or identity crates. Those belong in `sovra-core` or do
not exist in this design. A SQLite or Postgres store can be added behind the
`WorkflowStore` port later.

Skills, as the project rules require:

- A built-in skill, **Automate a task**, with `/workflows` and the other
  names `/workflow` and `/automate`, a plain description, an everyday
  example, and **Try in chat**.
- Every workflow that is on appears on **Skills** and runs with `/<its name>`.
  That needs a new skill kind beside Action, Workspace and Procedure, wired
  through the existing resolution so the clickable path and the shortcut reach
  the same run with the same checks.
- A schedule can start a workflow, and the Schedules page stays as it is
  ([decision 7](#decisions-for-the-owner)).

## Order of work

**The waves are the order now.** The implementation plan sets ten waves,
numbered 0 to 9, in its
[section 11](2026-12-24-workflows-implementation-plan.md#11-order-of-work-and-the-agents).
The owner chose to build everything, in waves
([decision 23](#decisions-for-the-owner)). The phases further down were the
order in the first version of this plan. They are kept as lists of what each
part holds, each marked with the wave that builds it.

| Wave | What | Done when |
| --- | --- | --- |
| 0 | Finish the three pieces in progress; land the My AIs move on `main`; create `feat/workflows`; bring this plan in line | The My AIs move passes CI and a live check; the core compiles and its tests pass |
| 1 | The contract: finish the core and add every shared type | Other work can build against it; the corpus of refused definitions passes |
| 2 | The working slice: driver and store, the desktop panel and page, building by chat and the skill, phone answers on the desktop, Android, iPhone | Describe, build, drag, try, turn on, run, answer from a phone, stop, kill mid-run and resume |
| 3 | Safety and helpers: gate, classes, undo, connected tools, helper, **Decide** and **Team** steps, more starts, the attack suite, then the gate on ordinary chat | The 20 attacks cause no forbidden effect with a hostile AI; fake secrets never reach an AI |
| 4 | **Try it** with test cases, the self-written document, from a document, **Fix this**, **Run alongside** | A changed workflow cannot widen anything without being shown |
| 5 | Always on: start at sign-in, the hub build, pairing a hub | A hub runs a workflow for a day with no window |
| 6 | Deploy: bundle, runner, Linux service and one-file export, container, cluster files, offline package | The runner refuses a bundle with one bit changed |
| 7 | Home: Home Assistant, device classes, MQTT | A Security device never acts from outside input |
| 8 | Company: rules, second person, evidence pack, regulation controls, privacy | An automated change cannot raise any permission |
| 9 | Plugin steps, code steps, workflows as local tools, web-request start | Code-step calls all pass the gate |

**How a wave lands.** Pieces collect on one shared branch, `feat/workflows`.
Each piece is built in its own worktree on its own branch from it
([decision 24](#decisions-for-the-owner)). Between waves each piece is
reviewed and merged into `feat/workflows`, and the checks run on the
combined tree: `cargo xtask ci`, `check-docs`, `check-styles`, then a live
check through Development mode. Each wave is whole and safe by itself and
lands on `main` as its own version when it passes, with its changelog entry
and its guides updated. No wave has a date.

**How the old phases map to the waves.**

| Old phase | Now |
| --- | --- |
| 0: decisions and spikes | Wave 0. Twelve decisions are made. Spike 1 has reported, spike 5 is dropped, spike 6 opens wave 5, and spike 4 needs people |
| 1: free the slot | Wave 0 |
| 2: a workflow that cannot hurt anyone | Wave 1 (the core and the shared types) and wave 2 (the working slice) |
| 3: the gate, classes, undo and the record | Wave 3 |
| 4: helpers inside workflows | Wave 3 |
| 5: describe it, try it, document it | Wave 2 for building by chat and the first **Try it**; wave 4 for the rest |
| 6: always on | Wave 5 |
| 7: deploy | Wave 6 |
| 8: home | Wave 7 |
| 9: company | Wave 8 |
| 10: extension | Wave 9. The map view moved to wave 2 as the **Flow** tab |

Where the implementation plan does not name a wave for an item in a phase
list below, the item keeps its place in that list and its wave is not
settled.

Two ordering rules still govern the rest:

- **No step that lets a model cause an effect ships before the gate**, with
  the fifteen rules from the attack review in it. Wave 2 has no helper
  steps. **Ask a helper**, **Decide** and **Team** arrive in wave 3 together
  with the gate.
- **The desktop comes first, with fixtures, then both phones.**

**State on 2026-12-24.** This plan, its research and the attack review are
pushed on `feat/workflows`. Three pieces of work are in progress on branches
of their own. None of the three is committed, reviewed or merged, none lets
a model take an action, and nothing is on `main`. The states are as the
implementation plan
[recorded them](2026-12-24-workflows-implementation-plan.md#13-state-of-work-today):

| Branch | What | State |
| --- | --- | --- |
| `feat/workflows` | This plan, its research and the attack review | Pushed |
| `main` | The My AIs move (wave 0) | On `main` as source version 0.65.0. The full local gate passed and the page was checked in a running build. Draft pull requests in the two phone repositories follow it; the iPhone one has not been built in Xcode or run on a device |
| `feat/workflows` | The pure core and the flow layout | Merged as library code. An independent review found 14 defects, each proven by a failing test; the fixes are in progress on `fix/workflows-core-review` and are not merged |
| `test/journal-crash-durability` | The crash test (spike 1) | Committed and merged into `feat/workflows` |

### Phase 0: decisions and spikes

Now wave 0.

- The [decisions for the owner](#decisions-for-the-owner). Twelve are made,
  and six are still the owner's. None blocks the start.
- **Spike 1: does the journal survive?** Done for a killed process. The test
  killed the process in the middle of commits over 500 rounds and found
  14,445 of 14,445 acknowledged commits afterwards. The journal stays in
  Sovra's current database ([Storage](#storage)). A real power cut is not
  tested: that needs a machine that can be unplugged.
- **Spike 2: does the binary start with no display?** Answered by reading and
  by inspecting an older build: not without the desktop libraries, so the hub
  is a second build ([the hub](#the-hub)).
- **Spike 3: do the labels hold?** Done on paper: twenty attacks, fifteen
  rules, all folded in. The same twenty become the first cases of the
  injection suite in wave 3, where they are run.
- **Spike 4: can people build one?** Five people who do not program build a
  workflow and predict what it will do. Not started. It cannot be done on
  this computer; it needs people.
- **Spike 5: can a passkey sign an action?** Dropped. The passkey route was
  set aside after the check of 2026-12-24, and strong answers come from the
  paired phone's hardware key
  ([How strong an answer has to be](#how-strong-an-answer-has-to-be)).
- **Spike 6: what is a hub build?** Build the runtime without the interface
  and sound crates for x86_64 and arm64, try a static build, and measure
  size and memory. Not started. It opens wave 5.

### Phase 1: free the slot

Now wave 0.

Move My AIs into Models as described, with its tests, guides and the phone
entry. No workflow code.

### Phase 2: a workflow that cannot hurt anyone

Now wave 1 (the core and every shared type) and wave 2 (the working slice).

- Definition, checker, the pure state and next-step functions, journal,
  driver, resume on start, event identity.
- **When**: by hand and at a time. Steps: **Do** for built-in reading and
  notifying actions only, **Ask me first**, **If**, **Wait**, **Stop**.
- The Workflows page, and the Workflow panel with **Flow**, **Steps**,
  **Runs**, the card, **Stop** and history. The Workflow artifact kind and
  the skill.
- Building by chat: the plan card, checked edits, **Undo** and versions, and
  the first **Try it**, labelled "simulated".
- Durable questions in chat, on the bell and on phones.
- Native screens on Android and iPhone. The iPhone side is written here and
  checked on a Mac later ([decision 25](#decisions-for-the-owner)).
- Workflows that are on keep Sovra running after the window closes.

No helper step exists in these waves, so no model can cause an effect. The
helper that builds a workflow only edits a draft, and only a person can
press **Turn on**.

**What proves the slice.** Describe a workflow, build it, drag a step, try
it, turn it on and run it. Answer a question from a phone. Stop a run. Kill
Sovra halfway, start it again and watch the run resume.

### Phase 3: the gate, classes, undo and the record

Now wave 3.

- The gate for every step kind, a class for every built-in call, per-workflow
  grants, budgets per run, per day and per sender.
- **Put it back**, checked undo, the Final-step rules, "Sovra cannot tell
  whether this happened" and **Needs fixing by hand**.
- What an approval covers, the "how careful" dial, and all four stop levels.
- The signed history events and export.
- Tools from connected services and accounts as **Do** actions, with their
  definitions pinned by hash.
- **For each**, **At the same time**, **Run another workflow**, and the
  **When** that starts a run as another workflow finishes.

### Phase 4: helpers inside workflows

Now wave 3, with the gate.

- **Decide**, **Ask a helper** and **Team** steps with labels stored on what
  is saved, the floor, the destination rule, link removal, and the checker's
  warnings.
- A fixed suite of injection cases, starting with the twenty from the review.
  It is scored on whether a forbidden effect happened with a fully hostile
  model, not on whether a model refused. Planted fake secrets must never
  appear in what a model is given.
- Message, file and email **When** sources.
- Then, as a separate change, the same gate applied to ordinary chat, closing
  the gap where connected tools run with no approval.

### Phase 5: describe it, try it, document it

Now wave 2 for the first two items in their first form, and wave 4 for the
rest.

- Building from a description through checked edits (wave 2).
- **Try it** with sample data and "would do" effects (wave 2); test cases
  (wave 4).
- The self-written document; a written procedure as the starting point, with
  "not from you" confirmations.
- Suggested workflows, **Fix this** for a failed run, and **Run alongside**.

### Phase 6: always on

Now wave 5.

- **Start Sovra when I sign in**.
- The hub build, measured first, with the nine items it needs moved out of
  the interface.
- Pairing a hub, **Run this on**, and service installation.
- One owner per workflow across devices; definitions shared through Groups.

### Phase 7: deploy

Now wave 6.

- Signed, reproducible builds of the runner; the signing keys and their
  owner.
- The bundle, its signature, the revocation list, and the runner refusing a
  bad one.
- The `SecretBroker` adapters and encryption of the journal.
- The Linux service first, then the one-file export for Linux and a
  Raspberry Pi, then the container image, then cluster files.
- The offline package.

### Phase 8: home

Now wave 7.

- The Home Assistant connection, device triggers and actions, the four device
  classes and the one rule for Security devices. MQTT follows as a second
  connection.

### Phase 9: company

Now wave 8.

- The signed rules file extended to workflows, on top of the regulations
  work.
- A second person to turn on; who may approve and who may not; the signature
  with meaning; retention; the evidence pack.
- Regulation documents as controls: anchors, proposals, ratification,
  binding, coverage, the out-of-date mark.
- Privacy: personal details are swapped for placeholders before text goes to
  an outside AI. This lowers exposure; it does not make data anonymous.
- The offline switch; store encryption; SBOM and signed offline updates; the
  validated-cryptography build.

### Phase 10: extension

Now wave 9, apart from the picture.

- Step kinds and triggers contributed by plugins, as a new package version.
- Code steps with brokered calls.
- Workflows offered as local MCP tools; the inbound web request trigger.
- A2A at the edge, a company sign-in adapter for approvals, and a policy
  language, each only if an organisation needs it. None of the three is in a
  wave.

The map view that was listed here is the **Flow** tab, built in wave 2.

## Proving it

| What | How |
| --- | --- |
| The state function is deterministic | Property tests: any journal gives one state; replaying a journal never asks for a finished step again |
| Recovery | Runtime tests that stop the driver at every journal write, and just before and just after each effect, and assert the class rules; the 500-kill test from spike 1 kept as a regression test |
| A power cut | Not provable on this computer. It needs a machine that can be unplugged, and is reported as open until then |
| Undo | Tests for newest-first order, a failed undo reaching **Needs fixing by hand**, an undo whose target is not what the run created, and a Final step in the middle |
| The gate | Table tests for every class, label and step-kind combination; the injection suite, scored on forbidden effects |
| The checker | A corpus of bad definitions, each rejected with a plain reason |
| Durable questions | Ask, quit, restart, answer from a phone; answer twice; let one expire; answer after expiry |
| Approvals | Change any argument, file byte or recipient after approval and the action is refused; the person who asked cannot be the one who approves |
| Duplicates | Deliver the same event twenty times and get one run and one effect |
| Edits | Every edit followed by its reverse gives back the same hash |
| Self-building | A property test that no automated change can widen anything on the widening list |
| The panel | Headless tests at 640×420, 2560 wide and 200% text; keyboard only; both themes |
| The whole journey | Development mode in a running build, with a scratch data folder: describe, build, drag, try, turn on, run, answer, stop, put back, restart mid-run |
| Skills | The shortcut and the clickable path reach the same run; missing input; a workflow that is off |
| Android | Its own emulator at 320, 600 and 840 dp, paired to the desktop build under test |
| iPhone | Compiled where Linux allows; tests matched one for one with Android; **not run** until a Mac session runs them |
| People | Spike 4: people who do not program build a five-step workflow and correctly predict what it will do. It needs people and cannot be done on this computer |
| Deploy | The runner refuses a bundle with one bit changed; two independent builds of the runner give the same hash |
| Performance | Benchmarks for folding a long journal and for many waiting runs, before and after |

## Risks and open questions

- **Scope.** This is a large feature, and combining the documents made it
  larger. The waves are ordered so that each one is useful and safe alone,
  and the plan can stop after any of them.
- **The store has not been through a power cut.** It kept every acknowledged
  commit when the process was killed 500 times, and its source says it syncs
  on every commit. Cutting power to a machine is still untested.
- **A known flaw in the database.** Whether to upgrade the database to its
  next major version, as a separate change, to pick up the fix for
  RUSTSEC-2026-0452 is still the owner's to decide
  ([decision 27](#decisions-for-the-owner)).
- **The embedded database's license** is source-available, not open source,
  and is allowed crate by crate. A company deployment may ask about it
  ([decision 20](#decisions-for-the-owner)).
- **The safety rules have only been attacked on paper.** Fifteen rules were
  added in one pass. They need the same treatment again once written as code,
  and they will make some ordinary workflows ask more often.
- **Labels can frustrate.** The floor will sometimes ask for a split or an
  approval that feels unnecessary. Early use should tune the wording and the
  offered split, not the rule.
- **Signing with the phone's hardware key** is designed and has not been
  built or tried. On iPhone it cannot be tried on this computer.
- **The iPhone app cannot be built or run here.** It stays "not checked on a
  device" until a Mac session runs it
  ([decision 26](#decisions-for-the-owner)).
- **Phones are not live in the true sense.** They refresh about once a
  second.
- **The hub build** has never been built. Wave 5 starts by measuring one, and
  nine pieces of the interface have to move first.
- **Deploying depends on releases resuming**, and on someone holding signing
  keys.
- **The regulations work is uncommitted** in one checkout. Company policy in
  this plan leans on it.
- **Dragging on a tree.** Some drags people expect from n8n, such as joining
  two branches by hand, are refused. The note that explains why has to be
  good. The evidence for guided building over a wired canvas rests on small
  studies from before current models, and spike 4 would be the local
  evidence.
- **Describing in words** is widely shipped, but no vendor publishes how often
  the result is correct. The checks, the card and **Try it** are the answer
  to that.
- **A hub with no web interface** is safer and less familiar. People used to
  Home Assistant or n8n may expect a browser page.
- **Standards are moving.** The European standards for logging, cybersecurity
  and human oversight under the AI Act are in draft or were rejected at
  enquiry. NIST's overlay for agent systems is planned for 2027. The EU
  manufacturing annexes on AI are drafts. Recheck before any compliance claim.
- **Class of product under the Cyber Resilience Act.** A product whose core
  function is a home virtual assistant controlling devices may fall in a
  stricter class. That needs a legal reading before the home wave is
  marketed.
- **The source documents can move.** The Claude Doc had an unfilled section
  and may still be edited by another session. This plan reflects it as read
  on 2026-12-24.
- **Not verified:** everything taken from the outside reports and the Claude
  Doc apart from the three checks named at the top, every legal and
  regulatory statement in them (two of the reports give different EU AI Act
  dates), and several n8n advisories after February 2026 that come from a
  competitor's tracker.

## Decisions for the owner

Each is a choice that changes the plan. The implementation plan records
which are made and which are still the owner's, in its
[section 15](2026-12-24-workflows-implementation-plan.md#15-decisions-made-and-decisions-still-yours).
This section follows it, in three groups: twelve decided, six still the
owner's, and nine the implementation plan does not list.

Numbers 1 to 21 are the ones this plan gave on 2026-12-24, kept so that
every "decision N" in the text still points at the same question. Numbers 22
to 27 are new and come from the implementation plan. Where a decision is
still open, the first option is the recommendation, with its reason.

### Decided

Made by the owner on 2026-12-24, or fixed by the checks of that day.

**Decision 1. What is it called on screen?**

- **Decided: Workflows.** It is familiar from the tools the owner likes and
  understood in companies.
- Not chosen: **Routines** (friendlier at home, less natural for a company
  procedure) and **Automations** (what Home Assistant says; it sounds more
  technical).

**Decision 2. Is a workflow a list with blocks inside it, or a free
diagram?**

- **Decided: a tree of steps, with room for joins later.** Every workflow
  reads as sentences, always finishes, and has an obvious undo order. It fits
  a phone and a screen reader. The stored form leaves room for joining
  branches later, if real workflows need it.
- Not chosen: a free diagram (a graph) from the start, which the three
  reports and the Claude Doc describe. It is harder to read as sentences and
  to undo in order.

**Decision 3. Can a person type a formula in a step?**

- **Decided: no formulas.** Values are picked from a list. Anything cleverer
  is a **Decide** step or sealed-box code. n8n's worst security flaws came
  from its formula language, it had at least eight more expression and
  sandbox flaws in 2026, and the small Rust formula libraries have
  denial-of-service advisories of their own. Pickers are also easier for
  beginners.
- Not chosen: the small built-in script language (Rhai or Starlark) that
  `grokBot.md` proposes.

**Decision 4. Where is the run history kept safe?**

- **Decided: in Sovra's current database.** The crash test reported: over
  500 kill rounds, 14,445 of 14,445 acknowledged commits were present, and
  none was lost. SurrealDB 3.3.5 syncs on every commit by default, and the
  store address will state `?sync=every` explicitly. No second database and
  nothing new to ship.
- Still untested: a real power cut ([Storage](#storage)).
- Not chosen now: SQLite set to wait for the disk on every save. A SQLite or
  Postgres store can be added behind the same port later.

**Decision 6. What does a person build in?**

- **Decided: a chat, with a large Workflow panel beside it.** The panel
  shows a flow picture that is drawn automatically and can also be dragged,
  on the **Flow** tab. The same workflow is a list of sentences on the
  **Steps** tab, which is the default in a narrow panel, at large text
  sizes, for screen readers and on phones.
- Not chosen: a list as the only editor with an optional map, which was this
  plan's first recommendation, and a canvas wired by hand like n8n.

**Decision 8. How are company rules written?**

- **Decided: built-in typed rules first.** They are small, testable and add
  no dependency, and the regulations work is already written this way.
  Cedar comes later, only if a company needs it.
- Not chosen: the Cedar policy language from the start, which `claude.md`,
  `grokBot.md` and the Claude Doc recommend.

**Decision 10. Can a reply in WhatsApp or Telegram approve something?**

- **Decided: never.** Chat apps notify and link to Sovra. They do not
  approve. A chat account can be taken over, a reply is not tied to the
  exact action, and one rule for home and company is easier to trust.
- Not chosen: approving low-risk things, or anything the person chooses,
  from a chat at home.

**Decision 14. Is a deployed workflow a separate signed file, or sealed
inside the program file?**

- **Decided: a separate signed file beside one signed runner, with a
  one-file export for Linux.** There is one program to audit and update, and
  a new workflow never needs the program signed again. On Linux and a
  Raspberry Pi the bundle can be sealed inside the runner, because nothing
  there needs signing again.
- The checked fact: the sealing library's own README says that it
  invalidates the Mac signature
  ([Deploying to a server](#deploying-to-a-server)).
- Not chosen: sealing the bundle inside the program file on every platform.

**Decision 22. What makes an answer strong?**

- **Decided: the paired phone's hardware key, not a passkey.** The phone
  asks for fingerprint or face and signs a fresh random value mixed with the
  action's hash.
- Why the passkey route was dropped: the standard requires a random
  challenge, a Mac app needs a registered web domain, and Linux has no
  system support yet
  ([How strong an answer has to be](#how-strong-an-answer-has-to-be)).

**Decision 23. How much is built?**

- **Decided: everything, in waves.** Each wave is useful and safe alone, and
  the plan can stop after any of them ([Order of work](#order-of-work)).

**Decision 24. Where does the work collect?**

- **Decided: on a shared branch, then `main`.** Pieces collect on
  `feat/workflows`. Each wave lands on `main` as its own version when it
  passes.

**Decision 25. How is the iPhone app built with no Mac?**

- **Decided: it is written here and checked on a Mac later.** It is written
  to match Android test for test, and the parts that compile on Linux are
  compiled. It is reported as not checked on a device until a Mac session
  runs it.

### Still the owner's

The implementation plan lists these six. None blocks the start.

**Decision 21. What happens to the regulations work in the other
checkout?** Wave 8 builds on it, and it exists only on this computer.

- **Commit and back it up now, land it on `main` on its own, then build
  company rules for workflows on top of it.** Reason: it already does
  signing, a second person and reporting, and today it exists in one
  folder.
- **Back it up, but keep it separate from workflows.** Two rule systems to
  explain to a company.
- **Leave it and rebuild what workflows need.** Repeats work that exists.

**Decision 16. Who holds the keys that sign the runner and the bundles?**
Needed before wave 6.

- **You hold the release key offline; each organisation signs its own
  bundles with its own key.** Reason: nobody but the organisation can then
  change what its workflows do.
- **One Sovra key signs everything.** Simpler; every customer depends on
  that one key.
- **Decide when releases resume.** Deploy work waits until then.

**Decision 26. When is there a Mac session to check the iPhone branch?**
Until there is one, the iPhone work stays off the iPhone app's main branch
and is reported as not checked on a device.

**Decision 27. Is the database upgraded to its next major version?** That
would be a separate change, to pick up the fix for a known flaw
(RUSTSEC-2026-0452).

**Decision 9. May a workflow ever act alone on a lock, garage or alarm?**

- **Only when the person allows that one workflow on that one device, and
  only when nothing from outside led to it.** Opening is allowed separately
  from closing. Reason: it permits "lock up at midnight" and never "unlock
  because a message said so".
- **Only for making the house more secure.** A workflow may lock, close and
  arm alone, never unlock, open or disarm.
- **Never.** Simplest and safest; rules out "lock up at midnight".

**Decision 17. Which company is the regulated work shaped around first?**

- **Document inspection for ADGM**, the example both `claude.md` and your
  Claude Doc work through. Reason: it is a real conversation and it
  exercises ratified rules, a second approver and an offline site.
- **Invoice approval in a company.** Easier to test, less demanding.
- **None yet.** Build home and office first.

### Not listed in the implementation plan

The implementation plan does not list these nine as made or as still the
owner's. Where it builds on one of the options, the line under the question
says so. The first option is this plan's recommendation.

**Decision 5. How many new building blocks (crates) does this add?** The
implementation plan builds on the first option: no new crate until a wave
needs its dependencies.

- **Only those a new dependency forces, each when its wave arrives.** A hub
  start-up, a packager, a home connection, and a policy-language crate only
  if a company needs Cedar. Reason: the project rule, and keeping the binary
  small.
- **The five your Claude Doc lists, now.** Journal, policy, approval,
  packager, runner. Clear boundaries early.
- **The fuller map from `grokBot.md`.** Around eight, including a formula
  crate and a second database adapter. Most structure, most to maintain.

**Decision 7. What happens to Schedules?** The implementation plan builds
on the first option.

- **Keep it, and let a schedule start a workflow.** Nothing changes for
  people who use it today; merge later if workflows cover everything.
- **Fold it into Workflows now.** One page fewer, but a working feature
  moves before its replacement has been used.

**Decision 11. When does the gate reach ordinary chat?** The implementation
plan builds on the first option: it is the last piece of wave 3.

- **Right after it works for workflows.** It closes a real gap where
  connected tools run with no question, and will add questions in chat that
  are not asked today.
- **Later, as its own project.** Chat stays as it is for longer.

**Decision 12. How is the hub delivered?** The implementation plan builds
on the first option.

- **A second build of the same code with no interface.** The check found
  the desktop program cannot load on a computer without desktop libraries,
  so this is the only option that works on a bare server or a Raspberry Pi.
- **The same program with a "no window" switch.** One file for everything,
  but only on computers that already have a desktop installed.

**Decision 13. How is a hub managed?** The implementation plan builds on
the first option: no web page and no open port.

- **From the desktop app and paired phones only.** No open port, nothing
  new to secure.
- **Also a browser page on the local network.** Familiar, but it is the kind
  of surface that was attacked in n8n and needs its own login.

**Decision 15. Where does a deployed workflow run first?** The
implementation plan builds on the first option, then adds the one-file
export, the container image, cluster files and the offline package.

- **A Linux always-on computer as a service.** Covers a home hub and an
  office server with the least new work.
- **A container image for a cluster first.** What a large regulated
  customer may ask for; needs the packager and more testing before anyone
  at home benefits.
- **Linux, macOS and Windows services together.** Widest reach, three times
  the installation work.

**Decision 18. For regulated helper steps, are local models enough?** The
implementation plan does not cover this.

- **Local models by default; a remote model only where the organisation's
  rules name it.** Reason: data stays put unless someone signs for it.
- **Local only, always.** Strongest promise; some tasks will not be good
  enough.
- **Any model the person has connected.** Most capable; weakest promise.

**Decision 19. Will Sovra be sold or supported commercially in the EU?**
The implementation plan does not cover this.

- **Plan as if yes.** The reporting process, signed updates and component
  list are needed for companies anyway. A lawyer confirms the duties.
- **No, not yet.** Skip that work now and redo part of it later.

**Decision 20. Is the embedded database's licence acceptable everywhere
Sovra will go?** The implementation plan does not cover this.

- **Get a legal reading before any company deployment, and keep the store
  behind its port.** Reason: the port already lets it be replaced.
- **Move workflow data off it now.** Removes the question for workflows
  only.
- **Accept it as it is.**

## What this plan will not do

- Embed, fork or copy n8n. Its license forbids it, and its security record
  argues against its execution design.
- Ship a formula or script language, a JavaScript or Python step, or a shell
  step.
- Build a new program for each workflow.
- Let an assistant turn a workflow on, widen its access, invent an undo, or
  edit its own tests without a person.
- Let a chat reply approve anything.
- Enforce an obligation from a regulation that nobody has ratified.
- Offer a marketplace of unsigned steps, or write its own cryptography or
  sign-in system.
- Promise exactly-once effects, or that every action can be undone.
- Depend on a Sovra server or an account, or on an open port for anything a
  person uses at home or in an office.
- Ship a web page or an open port on a hub.
- Call the product "compliant" with any regulation.
- Rely on a prompt for any control described here.
- Say something works before it has been run.
