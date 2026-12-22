# Code helper loop: parity with OpenCode, and why the helper "froze"

Date: 2026-12-02. Reference: the Go OpenCode checkout at
`~/Developer/opencode/opencode` (`internal/llm/agent/agent.go`,
`internal/llm/provider/*.go`, `internal/tui/components/chat/{list,message}.go`).

## What OpenCode's loop does (read, not guessed)

1. **One turn = a loop of steps** (`processGeneration`): stream one model step, run every
   tool call it made, append the assistant message and the tool results, and go round
   again **only while the step ended with `tool_use`**. A step that ends with
   `end_turn` returns the turn. There is no auto-continue in OpenCode; the model is
   expected to keep calling tools until it is done.
2. **Every step carries a finish reason** (`end_turn`, `max_tokens`, `tool_use`,
   `canceled`, `error`, `permission_denied`) stored on the message. The TUI renders
   `*Finished without output*` for a finished step with no content, and shows errors.
3. **Output limit is the model's own**: `DefaultMaxTokens` is 50,000 for Gemini models
   (`internal/llm/models/gemini.go`), 8,000-ish for small ones, never a blanket 4,096.
4. **The working line is specific** (`list.go: working()`): `Thinking...` before the
   first token, `Generating...` while text streams, `Building tool call...` while a
   tool call's arguments stream, `Waiting for tool response...` while a tool runs.
5. **Tool rows** (`message.go: renderToolMessage`) show the tool's action while it runs
   (`Reading file...`), its parameters once built, `Waiting for response...` until the
   result lands, and the error text inline when it fails.
6. **A denied permission cancels the rest of that step's tool calls** and finishes the
   message with `permission_denied`.
7. Title generation runs on the first message; `Summarize` compacts long sessions.

## Why Sovra's helper stopped for no visible reason

Not the loop, not the prompt, not Gemini thought signatures (each ruled out with
direct OpenRouter probes). `ContextBudget::allowance` defaulted to **4,096 output
tokens** whenever a request named no limit, and Gemini counts its reasoning against
`max_tokens`. Probe: a 150-line CSS write with `max_tokens: 4096` ends with
`finish=length`, 3,933 reasoning tokens, no tool call, no text; uncapped it returns the
write. So every sizeable write, and often the whole reply, was cut off before the tool
call. Small steps (reads, a one-line file) fit and worked, which is why it looked random.

## Plan (ticked = on the branch)

- [x] Output limit = the model's own when a request names none, bounded by a quarter
      of the window and 65,536 (`sovra-core/src/context_budget.rs`).
- [x] Log why a step ended with nothing visible (finish reason, error, interrupted).
- [x] Nudge: a step that ends without a word, or with plan items still open, is told to
      do the next step now, up to three times, with a line in the conversation each time.
- [x] The conversation says when a turn ended silently, and when it stopped with plan
      items open and how to carry on.
- [x] Working status: `Thinking…` (with the live thought line), `Writing the reply…`,
      `Now: <step>` with the latest output line, `Deciding what to do next…` with the step
      just finished, a wait timer, plan progress and step counts.
- [x] Tool rows: live output under a running command, result hints on finished rows.
- [x] `Building a tool call…` → **Preparing the next step…** (plain words): the ADK
      OpenRouter adapter hands tool calls over only at the end of a step and yields
      nothing at all while their arguments stream (checked live: an 860-line file read
      "Writing the reply… · waiting 1m 33s"). The session loop ticks once a second
      while its stream is silent (the headers are back, so the body is streaming) and
      sends `CodeDelta::Preparing` per tick, which sets `Live::Preparing`; the same
      ticks make up the stall bound.
- [x] A dead request ends the step with a plain error and a retry hint instead of
      holding the turn open: the transport's idle limit (2 minutes with no byte at
      all, 10 minutes for a server on this computer; not retried) ends it, and
      `MODEL_STALL` (15 minutes without an event) is only a backstop, because the
      adapters yield no event while tool-call arguments stream.
- [ ] Surface the finish reason on the row: `max_tokens` → "cut off at the model's
      output limit" (and nudge with that wording), `permission_denied` → "declined".
- [ ] When a tool call is declined, cancel the remaining calls of that step (OpenCode)
      instead of running them.
- [x] Reasoning budget: Gemini spent 45,000 reasoning tokens on one CSS file when
      uncapped (three minutes of silence per step). Probed: OpenRouter's
      `reasoning.max_tokens` is ignored by Gemini 3.8 Flash and cannot be combined with
      `effort`; `effort: low` gives zero reasoning tokens and the same tool call in
      about ten seconds. A Code session now asks for the light level through each
      service's own reasoning setting (not tied to any model or vendor) when the person
      left the thinking level at the model default; a chosen level wins.
- [x] The person chooses the level: a chip above the box ("model · Think a little") and a
      **How much the helper thinks** choice under More with each level's cost, saved per
      project, carried into the helper on any service (OpenRouter, Ollama, OpenAI-compatible,
      Anthropic) through `thinking::request_fields`.

