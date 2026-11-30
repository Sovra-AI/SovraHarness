# Code tab: the simple flow

> **For agentic workers:** this reshapes Phase 2 of the
> [OpenCode conversion plan](2026-11-29-opencode-conversion-plan.md). The engine work
> (Phase 1) stays as it is; this plan decides what a person sees. Steps use `- [ ]`.

**Goal (user, 2026-11-30):** "The UI/UX is far too complex. It should just be: add your
SSH or whatever the correct way to connect; it then takes you to a Cursor-style coding
interface where you can code; you can make it draw schematics and then write the code;
then a single button to deploy. Super simple. The multiple save-work steps are not
wanted. Really focus on simplicity."

## The four steps a beginner sees

1. **Connect.** One screen with two big choices: **Open a folder on this computer**, or
   **Connect to another computer or board** (address such as `pi@raspberrypi.local`,
   user and key handled the way SSH expects, board picked from a short list or detected).
   Choosing one creates the project and opens the workspace. Recent projects are a short
   list under the two choices. Nothing else.
2. **Work.** A Cursor-style workspace: files on the left, the editor in the middle with the
   helper's changes shown inline and accepted or rejected per hunk, the helper's chat on
   the right, output at the bottom. One top bar: project name, where it runs ("This
   computer" or the address), a quiet `⋯` menu (permission mode, model, instructions,
   git, sessions) and **Deploy**.
3. **Draw and code.** Asking for a schematic draws it in the workspace (wiring/GPIO
   drawings from the pin maps; Mermaid/SVG the helper writes render in a Drawing tab).
   Asking for code edits files with inline diffs.
4. **Deploy.** One primary button. It runs the deploy request for the connected target
   and shows the result in the output pane. On this computer it runs the project.

## What goes

- The project header block (title, rename, archive, path, mode picker, model picker,
  instructions disclosure, copy draft, draft status): all behind the `⋯` menu or gone.
- The sessions rail as a default pane: it becomes "Projects" in the menu.
- Artifact/save steps on this tab. Code lives in files; the editor shows them.
- Board buttons on the welcome screen: the connect choice covers them.

## Slices (each lands green on `feat/code-git`)

- [x] **S1 Connect + top bar.** (landed; the Projects rail keeps "New") New start screen with the two choices and recent
  projects; the connect form (address, board) creates a project folder and the target.
  The top bar replaces the header; the `⋯` menu holds mode, model, instructions, git and
  sessions; **Deploy** sits at the right. Transcript and composer keep working.
  Tests at 640×420, 2560×1440 and 200 %; control ids kept where a control moved.
- [x] **S2 Files and editor.** (landed) File tree (git status colours) and read-only file tabs
  on `component::input` with syntax colours; ⌘P to open a file; ⌘B toggles the tree.
- [x] **S3 Changes.** (landed in the simpler form: a "Changed by the helper" list in
  Files and a Changes view in the file's tab; Undo stays one click. Per-hunk Accept /
  Reject was left out: Manual mode already asks before each edit, and a second place to
  accept or reject would be one more thing to learn.)
- [x] **S4 Deploy results.** (landed as the simpler form: Deploy shows as one line in the
  conversation with the helper's steps and the board's output underneath; a bottom
  output pane was left out on purpose, as one more pane for a beginner to manage.)
- [x] **S5 Drawings.** (landed: SVG files draw in their tab with a Source toggle; Pi and
  Pico projects get Board pins in Files; the helper is asked to draw schematics as SVG
  files and gets the pin reference. Mermaid still opens in the browser from Saved work.)
- [x] **S8 Quiet bar, language.** (landed) No board or folder controls in the bar unless
  the project has a board; no suggestion chips; Copy draft under More; a language per
  project chosen on the start page or under More and passed to the helper.
- [x] **S7 Two-step start.** (landed) The start page is a model picker and Choose a
  folder; the board connect is one quiet line; the picked model applies to the opened
  project.
- [ ] **S6 Live check** through Development MCP: connect, ask, draw, code, deploy.

## Rules that still hold

Developer words only on this tab; plain sentences on every card; the responsive yield
order from `docs/styling.md`; every new control gets an id, a label and `.test_support()`;
`cargo xtask ci` before any slice is called done.
