# Code Tab Sub-plan 13: Headless / CI

This implements stage 13 of the [full roadmap](2026-11-27-code-tab-roadmap.md).
A headless run is not a finished Code tab; stages 6, 7, 9–12 and 14 remain.

## Design

`sovra --code-headless --folder <dir> --prompt <text> [--mode manual|accept-edits|plan|auto]`
runs one Code request without a window. The composition root (`sovra-app/src/main.rs`)
parses the arguments before anything starts (a usage error exits 2 and prints the
usage to stderr), builds the same runtime the window uses, and then calls
`sovra_runtime::run_code_headless` instead of `sovra_ui::run`. The exit code is 0
when the request finishes, 1 when it fails. `main` returns `ExitCode`, so destructors
and the log flush still run (`std::process::exit` is denied).

The pure part lives in `sovra-core/src/code/headless.rs`: argument parsing (Bypass is
refused: it needs a sandbox the run can't confirm the developer meant to rely on), the
JSON line each `CodeEvent` becomes, the session an event belongs to, and the next step
after each event: approval cards are declined (nobody can answer them), `TurnEnded`
decides the exit, a runtime `Error` fails the run.

The driver in `sovra-runtime/src/code/headless.rs` uses the `Client` exactly as the
window does: `ModelCommand::Load` (the window normally sends it), wait for
`ActiveModelStatus` (a problem fails the run; no answer within a minute still lets the
request run and report the model problem itself), `CodeCommand::Load`, `Open`,
`SetMode` when not Manual, `Send`, then stream events for that session only, answering
cards with `Decline`. Output is written and flushed per line to the writer the root
passes (stdout); logs go to the log file and, in debug builds, stderr. A request is
stopped after an hour.

## Implementation and evidence

- [x] `HeadlessRequest::parse`, `headless_line`, `headless_step`, `event_session` with
  unit tests: required and trimmed arguments, refused modes and options, prompt bound,
  declines, exit decisions, JSON escaping, output only once a call settles.
- [x] Driver tested against `Client::loopback()`: the full command sequence, a declined
  card, another session's events ignored, a model problem, a failed turn, a folder
  that doesn't open.
- [x] `main.rs` early argument check, `ExitCode` return, stdout reserved for JSON.
- [x] README and CHANGELOG.
- [ ] Run against a real model from a terminal once the app builds again.
