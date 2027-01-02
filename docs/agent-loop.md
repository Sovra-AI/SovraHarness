# The agent loop

How Sovra's helpers reason and act, which guard rails every loop runs under, and
how the person sees each step while it happens.

## Deep Research in chat

Start with `/deep-research` and a question, or say “Please do deep research on home batteries”.
Turn on web search in Models. This runs a web report even in a chat with earlier attachments.
For a report that uses your files, ask a separate question about the files.
Sovra uses the report length in **Settings → Deep research defaults**.
Include “short overview” or “very detailed report” in the question to choose a different length.

Open a step in **Deep research** to read its full question, current activity,
finding and web links. The source count opens a single list across steps.
**Page read** means the web tool returned some page text, which may be just
the opening paragraphs. **Search result** means it found a listing. Open
a link to check the original. Neither label guarantees that a claim is correct.
Citations in the report link to web addresses the tools actually returned.
A section with references at the end gets numbered links to its sources.
The short overview keeps a complete paragraph with its links. If it exceeds
180 words, Sovra uses a brief finding from each question instead. It can
also list pages consulted or search results.

**Very detailed** asks for five or six distinct chapters of 750–1,100 words,
plus a comparison and practical recommendations. The target is about 5,000
words. Length depends on what the model can find and support. **Detailed**
asks for three or four sections of 350–600 words. Both ask for links beside
the claims they support. The source list at the end combines repeated links.

For a very detailed report, Sovra asks for search terms and optional official
documentation links before drafting each chapter. For shorter reports it does
this if the model skips the web tools or cannot call them directly. When web search is enabled, Sovra
runs that search and opens public pages before asking for a fresh answer.
An answer written without sources is discarded.

When a chapter is too short, repetitive or missing citations, Sovra can
ask the model once to improve it using excerpts from that step. This may
take longer and use more model credit. A detailed report leaves out sections
that repeat earlier answers, repeat the same passage after revision, or have no
matching source. A write-up that mostly copies the chapters is left out of a
very detailed report. A very detailed chapter needs a matching link beside
a claim even after revision. The comparison also needs an inline citation.
Links in a bibliography alone do not qualify.
**Partial report**
means some requested depth or evidence is missing. Look for the gaps listed
in the report and ask a follow-up about those questions.

By default you have **60 seconds** to review the questions before searches
begin. Choose **Pause** to take your time or **Start now** to skip the wait.
Choosing **Edit plan** or skipping a step also pauses the countdown.

1. Choose **Edit plan** and describe what to add or change. For example, enter
   “Also compare annual maintenance costs.” You can change the report length here.
2. Choose **Update plan**. The revised questions stay paused. To add another
   topic, open **Edit plan** again and add it to your request. Sovra sends the
   current questions and your request to the planner each time.
3. Select a step to skip it or bring it back. Keep at least one research
   question. Choose **Start research** when the questions look right.

A plan can have up to six research questions. If the update fails or the
planner returns too many questions, your previous steps and note stay
available. You can combine topics, skip a step or reword the request and
choose **Retry update**. **Start with these questions** uses the questions
shown and gives your note to the helpers.

Sovra picks a built-in helper for each question and shows what each one
checks. **Edit plan → Research options** lets you choose helpers yourself.
**Questions to research at once** controls how many can run together.
Auto allows up to four. Choosing one still covers the whole plan.

Choose **Remember as my defaults** to reuse the length, helpers and
parallel limit and set the review time for future plans. These settings save
when you update successfully or start. Your note and skipped steps apply
only to this report. **Settings → Deep research defaults** also offers
**Always pause**, **Start immediately** and **Reset defaults**. If you
already have a saved timer, choose **60s** there to change just the timer.

A paired phone with research controls can review the same plan. Scheduled
tasks and unattended messages skip the review pause.

While researching, the card and the compact bar above the message box track live sites found, pages read, distinct domains, searches run, facts noted, and the sites being viewed right now. Switch between the highlighted **Plan** view and the three-lane **Board** view anytime. The report can still be writing or saving after the searches finish. After 30 seconds of silence the step shows that it is waiting. A step can take hours as long as it continues to make progress. Press **Stop** to cancel. The steps and sources already shown stay in chat. Send the question again to start a fresh run.

The report appears in chat and Sovra saves a copy in **Artifacts**. If saving
fails, read it in chat. If a helper returns no usable web links, fails, or goes
silent for an hour, the report keeps the completed findings and lists unfinished
steps. A failed final write-up also leaves the findings available. If no step
returns findings with web sources, Sovra explains why it could not save a
report. Check web search and choose a model that can use tools before retrying.

## What the loop is

Each built-in chat helper uses a **ReAct loop**: it reasons, calls a tool,
reads the result ("the observation"), and repeats until it can answer. Models
do this through native function calling. Sovra does not parse
"Thought: / Action:" scripts. If the whole reply is one JSON call, or one
`<tool_call>` block, naming a tool that was offered, that text becomes the
call. A `<tool_call>` at the end of a reply with nothing in it, or cut off half
way, is left out (`before_an_empty_call`). Words about such a tag stay. ADK
(`adk-agent`'s `LlmAgent`) runs the loop. The rules and the progress log are
pure, in `sovra-core/src/work.rs`.

What the model says before a tool call and after it is one reply. The words after
the call begin a paragraph of their own, also where the model writes no break
(`ClosingReply::break_before`). The screen, the saved chat and the phone get the
same text.

```mermaid
flowchart LR
    U[Person's message] --> P[Sovra plans]
    P -->|tool call| T[Tool]
    P -->|ask a helper| H1[Helper A]
    P -->|ask a helper| H2[Helper B]
    T -->|result| P
    H1 -->|own tool calls| H1
    H2 -->|own tool calls| H2
    H1 -->|summary| P
    H2 -->|summary| P
    P --> A[Answer]
```

The parent ("Sovra", `OrchestratorAgent`) delegates to specialist helpers
through ADK `AgentTool`s. Helper requests that the model makes next to each
other run **at the same time** (`parallelize_agent_delegations`). A call that
is not a helper stays in order, and it splits those batches. `run_config`
lets at most four tool calls overlap, and cancelling the turn drops both the
ones running and the ones still queued. A helper whose tools are all
read-only and concurrency-safe uses ADK's `Auto` strategy: those safe reads
run together first, then the other calls run one at a time in their order.
Team members use the same rule. `Parallel`, which ignores those flags, is
never selected.

Sovra's own helper on the **Code** tab is the same kind of loop, with a step
cap of 120. A helper it starts may ask for fewer steps, not more. External
coding helpers selected in **Code** run their own engines and authentication.
The limits below do not cover Claude Code, Codex, Grok, OpenCode or Antigravity processes.
See [Choose who does the coding](code-tab.md#choose-who-does-the-coding).

## Guard rails

`work_log::harden` applies these limits to the parent, every specialist,
every team member, every deep-research helper, the coding file-writing run
and the Code tab's own helper. The step cap is chosen per loop. The circuit
breaker and the repeat guard are the same on each of them.

| Guard | Value | Why |
| --- | --- | --- |
| Step cap (`max_iterations`) | parent 25, helpers 25, team members 10, Code-tab helper 120 | ADK's default is 100 model calls. A hard cap guarantees the loop ends, and the person pays for every call on their own key. The Code tab allows 120 because a real change reads, edits and checks many times. |
| Circuit breaker | 3 consecutive failures | A broken connection should not consume every remaining step. After that many failures the tool is temporarily disabled for the rest of that run, and the model is told so it can adapt. |
| Repeat guard (`RepeatGuard`) | 3 identical calls per invocation | The most common runaway loop is the same call with the same arguments. The fourth identical call is refused with a message telling the model to use the earlier result or change course. Argument key order does not matter. |
| Step-limit message | plain words, not a crash | A chat turn shows `STEP_LIMIT_MESSAGE`: Sovra stopped to save credit, and how to continue. The Code-tab helper then takes one step with its tools removed and says what is left. A chat request that was writing files keeps what it saved and says it may be unfinished. |
| Closing words | one chat follow-up; Code may nudge | Some models finish a turn of tool calls without saying anything. When a chat turn used tools and wrote nothing after them, Sovra asks once (`WRAP_UP_PROMPT`), in the same reply, what happened and what to do next. That prompt says not to call tools; the tools stay available. On the Code tab, an empty reply or an open plan is asked to carry on, up to three times. |
| Tool timeouts | one timeout for every tool on that agent | ADK's default is 300 seconds. When the parent includes the terminal tool, that shared timeout is long enough for an approval card and the longest command. The Code-tab helper always uses that longer timeout. Other helpers keep 300 seconds. |
| Deep research | one hour of inactivity per helper | Each event restarts that helper’s clock. Planning, research and writing have independent waits, with no time limit on the whole report. Web requests and tool calls have their own limits. |
| Quiet deadline | chat and teams | Those turns stop only after no progress for the whole connection timeout (`quiet_deadline`). On a chat turn the clock pauses while a terminal approval card is waiting (`ApprovalWatch`). A team turn does not pause it. A chat request that writes files can also continue while it makes progress. |
| Cancellation | **Stop** → `InterruptSession` | Stopping calls `Runner::interrupt` and aborts the turn task. Running and queued helper work is dropped (`concurrency_tests`). |

Tool errors are returned to the model as observations (ADK `{"error": …}`),
never thrown away, so the model can recover. Sovra sets no retry budget, so a
failed or timed-out call runs once. A send or save is not tried again on its
own.

## Showing the work

Sovra streams tool activity as the AG-UI `ACTIVITY_SNAPSHOT` event with activity type
`sovra.work` (`LiveActivity::Work(WorkActivity)`). AG-UI activity messages are
meant for live, replaceable progress.

- **One log per reply.** The workspace reducer puts the log on the reply being
  written (`AgUiWidget::WorkLog`), above its answer, and replaces it in place
  with each snapshot. A reply that used no tools shows no log.
- **Plain words.** `describe_step` turns each call into a sentence: "Searching
  the web for “soup recipes”", "Reading budget.xlsx", "Asking the Web Search
  helper about “…”". A tool it does not know (an MCP tool, say) still reads
  as words ("Using render table"), never as JSON. Arguments are clipped
  to a short quote.
- **Parallel helpers have lanes.** Each request to a helper opens its own lane
  (`WorkHelper`), keyed by the request, so the same helper asked two things at
  once shows two lanes. Each lane shows what the helper is doing *now* and its
  step count. When several steps run at once, the status says so: "Doing 3
  things at once — …".
- **A helper's own steps are visible.** `AgentTool` forwards a child's events
  through the parent's tool context. `work_log::StepTap` wraps that context and
  re-emits only *who called which tool* as content-free, **partial** events.
  ADK never persists partial events, so the parent's history (what the model
  reads next turn) is unchanged.
- **Durations and totals.** Each step records start and finish times as
  milliseconds from the start of the turn. The closed log reads "Worked
  through 6 steps with 2 helpers in 14s", or "Stopped after …" when the turn
  ended early. A snapshot keeps at most 60 steps and counts older ones, so
  long turns stay small in memory and in saved chats.
- **A reply that only looked at, planned, made or changed workflows shows no log.** The
  plan and the picture of the workflow show it step by step. The log is there all the
  same when the reply was stopped or cut off, or when the last thing it did to a
  workflow did not work.
- **What did not work is said.** A step whose tool reported an error is not
  one of those worked through: "Worked through 5 steps in 14s · 1 didn’t
  work", with a warning sign. The green check is only for work in which every
  step worked, because it stands above the words of an AI that may claim more
  than it did. In the list such a step has a mark of its own and says
  "Didn't work". Older failed steps that are only counted stay counted as
  failed.
- **The record is always closed.** **Stop**, locking Sovra, signing out, a failure,
  and opening Sovra again after it was closed in the middle of a reply all end it. A
  step they end in the middle of has no finish time and reads "Not finished", never
  "Didn't work": nobody can tell whether it did its work. The chat is saved while the
  reply goes on, at most every 5 seconds, and at once when it ends, is stopped, or
  Sovra closes or locks, so that the record says what was done. Only a computer that
  loses power, or a Sovra that is ended by force, can miss the last seconds of it.
  A snapshot that was on its way when the person pressed **Stop** is not taken in,
  and neither are words. When nothing of the reply had come yet, a note in the chat
  says that it was stopped.

## Teams: a kanban board, members side by side

A team turn ([Teams and artifacts](teams-and-artifacts.md)) runs in rounds.
Up to three members answer at a time. Each sees the conversation as it stood
when the round began, and their replies stream into separate messages. The
Conductor then reads every reply and decides
whether another round helps. A moderated turn stops after 3 rounds or 8
replies. A continue that only repeats the round hands back instead of starting
another. Reply slots and AG-UI ids are handed out before the round starts, so
the reply cap and every id are deterministic.

The team card (`activityType: "sovra.team"`) is a kanban board with
**Waiting / Working / Done** lanes (`TeamActivity::lanes`). Each member card
shows its latest tool step ("Searching the web for …") and step count. A card
moves to Done the moment its member finishes, while the others keep working.
Replies streaming into the chat push that card out of view, so while the turn
runs the same board is also **docked above the chat box** as compact lanes of
member chips ("Priya · Searching the web for …"), and the dock gives the space
back when the turn ends.

## Implementation and verification

[Core work state](../crates/sovra-core/src/work.rs) defines activity records and
limits. The ADK work-log adapter applies the guards and translates events; team
execution lives in [team.rs](../crates/sovra-adk/src/team.rs). A reply that is
only a tool call is recovered in
[text_tool_calls.rs](../crates/sovra-adk/src/text_tool_calls.rs). The Code tab's
loop is [code_session.rs](../crates/sovra-adk/src/code_session.rs). It and the helpers
it starts use the same recovery with stricter rules of their own
([text_calls.rs](../crates/sovra-core/src/code/text_calls.rs)), because a coding call
can carry a whole file. ADK's own reader of written calls is kept away from this text, as
it would run a quoted one. The recovery runs after retries, and a recovered call goes through the
same permission rules and approval card as any other.
Scripted-model tests cover repeated calls, iteration limits, helper concurrency,
ordered tools, and team streaming. Headless UI tests check the docked work board
at minimum/wide sizes and enlarged text. These tests do not establish a model's
reasoning quality or guarantee that every external tool succeeds.
