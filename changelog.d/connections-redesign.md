- **A modern, colourful Connections gallery on desktop and paired phones.**
  **Connections** now opens as a responsive bento gallery (`page_width`, 1–3 columns)
  with one floating glass toolbar holding search, a live status chip, and **Check
  links** (collapsing into scroll flow on short windows and at 200% text). Every
  connection, category group, Storage service, and **Sovra on your phone** card uses
  contrast-tested colour badges (`make_tone` / `tiles`) and tinted status pills with
  subtle hover lift, ordered **Needs you** → **Your connections** → **Add a
  connection** (with neutral **Coming soon** cards) → **Sovra on your phone**. Every
  detail view shares one flat reading-column layout with a fixed **Back to
  Connections** header, coloured badge, status pill, and preserved home scroll
  position; Storage service choices and folder rows are real keyboard-focusable
  controls.
- **Native Connections on paired phones, even when Sovra's window is closed.** Paired
  phones can view status, search, run **Check links**, reconnect dropped links, check
  online storage places, toggle WhatsApp/Telegram reply switches, toggle
  already-granted Google and Microsoft 365 services, pause or resume a connected
  NotebookLM account, pause or resume approved MCP servers, and switch known MCP tools
  on or off via a secret-free protocol. Signing in, QR pairing, keys, approving local
  commands, installing MySQL, NotebookLM deletes/sharing, and unlinking stay on the
  computer. See [Phone-control protocol](docs/remote-control.md#connections).
- **NotebookLM connection (Personal & Enterprise).** Connect Google's Personal Gemini
  Notebook API (`notebook.googleapis.com/v1`, Public Preview) or Enterprise NotebookLM
  (`discoveryengine.googleapis.com/v1alpha`, Global / `us` / `eu` `.rep.` hosts) under
  **Connections → Your accounts → NotebookLM**, with isolated credentials separate from
  consumer Google, a plain two-step setup, optional read-only mode, pause/resume toggle,
  guided recovery for Workspace and uninitialized accounts, and **Allow** cards before
  deleting or sharing notebooks, sources, or audio overviews. See
  [NotebookLM](docs/connected-services.md#notebooklm).
