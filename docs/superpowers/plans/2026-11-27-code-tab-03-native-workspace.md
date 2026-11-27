# Code Tab Sub-plan 3: Native Workspace

Stage 3 of the [release roadmap](2026-11-27-code-tab-roadmap.md), following the
[session service](2026-11-27-code-tab-02-session-service.md). This is the native
GPUI workspace for developers. Stage 4 connects its composer to the real coding
loop; the release is not complete with session controls alone.

## Experience

- A quiet Code navigation entry opens a project welcome screen. **Open project**
  invokes the native folder picker; cancelling leaves the current session intact.
  Recent sessions show their name and folder, with clear resume and archive actions.
- With a project open, a compact toolbar shows its folder, permission mode and
  selected model. Long paths truncate with the full path available on demand.
  Mode descriptions explain what may happen without another approval; unavailable
  modes explain their prerequisite. Changing a choice waits for its saved event.
- A session rail supports search, rename, archive and restoring archived work.
  Each session retains its own draft and selections. Pending actions, failed
  saves, missing folders and retry are visible without discarding current work.
- The main pane prioritizes the conversation, with a bounded reading width and
  an anchored, multiline composer. Example prompts fill an editable draft.
  Enter sends; Shift+Enter inserts a newline. Stop remains reachable during a run.
  A disclosure controls Normal / Thinking / Verbose detail without changing the
  underlying transcript. No simulated activity or invented progress is shown.
- The file/review/editor and terminal regions arrive in their later sub-plans.
  They must dock only when the measured pane has room, retaining conversation
  width and preserving access through an overlay or pane switch at smaller sizes.

## Implementation

- [ ] Register `NavTab::Code`, navigation labels/tooltips, sidebar icon and shell.
- [ ] Add `SkillAction::Code`, beginner-friendly catalogue copy and a concrete
  example. This opens the real workspace; `/coding` keeps its existing behavior.
- [ ] Add `code_view.rs` with owned native controls and retained task/subscription
  handles. Fold Code events through core state, never maintain a separate model.
- [ ] Add per-session model selection through the core protocol and durable store;
  show usable configured models, their tool support and the path to model setup.
- [ ] Add folder picking, session search, rename, archive/restore and instruction
  disclosure, including error recovery and explicit pending acknowledgements.
- [ ] Add a per-session composer draft and transcript presentation that stage 4
  connects to real execution. Never route these prompts into ordinary chat.
- [ ] Use shared design tokens, native focus behavior, accessible labels and stable
  observed IDs. Measure the Code pane with `design::width_probe`; undock the rail
  before the conversation becomes too narrow. Keep controls scrollable at 200%.
- [ ] Test navigation, real command dispatch, failure recovery and bounds at
  640×420, 2560×1440 and 200% in both themes. Cover keyboard operation and a
  nonempty session list with long names and paths.
- [ ] Launch with `cargo xtask dev`, inspect and operate the page through Development
  MCP, capture its rendered appearance, restore test changes and run `cargo xtask ci`.

## Pinned implementation sources

Read the installed `gpui-component-0.8.0` and `gpui-pre-0.3.9` source before using
new component APIs. The existing `training_view.rs` demonstrates event delivery;
`file_index_view.rs` demonstrates native folder picking; `tests/styling/training.rs`
demonstrates control interaction at each supported window/text size. Follow
[the shared design system](../../styling.md), including its container-width and
reading-width rules. Extend shared recipes only when an existing token or control
cannot express the needed behavior.
