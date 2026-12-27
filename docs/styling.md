# Sovra native styling

The native design system: tokens, both themes, branding, and how layouts
follow the pane at every window size.

Begin with the [product philosophy](../AGENTS.md#product-philosophy-effortless-for-people-with-no-technical-knowledge).
Design the full journey for someone with no technical knowledge before choosing
the visual treatment. That shared policy also governs how to question a proposed
interaction and how capabilities appear in Skills with `/<skill>` shortcuts.

The product design lives in `crates/sovra-ui/src/design/`. GPUI Component receives
registered **Sovra Dark** and **Sovra Light** themes during `sovra_ui::init`, before
the first window. Dark is the initial mode. The
**Settings → Appearance** control switches modes and is saved with model
preferences (`ModelCommand::SetAppearance`), so it is restored on the next launch.

## Branding

Only the Sovra mark is imported as an image asset. It remains SVG, including its
original radial gradient. `assets.rs` embeds it with `include_bytes!` and delegates
other paths to the GPUI icon bundle. No asset fetches, runtime file paths, browser
framework, CSS engine, external fonts or added runtime dependencies are required.
Use `img(assets::SOVRA_LOGO)` with a named image wrapper; GPUI's `svg()` paints an
alpha mask and would discard the brand colours. Do not add raster/logo variants.

## Using the system

- Standard controls: use GPUI Component. Colours and interaction states already
  come from `cx.theme()`; `design::button(id, label, cx)` adds Sovra button geometry.
  Use `design::primary_button` for the brand gradient and neutral shadow. GPUI owns
  hover/pressed/focus styling; do not register a second `.hover()` on its buttons.
- Product surfaces: `SovraStyled::sovra_surface` provides `Canvas`, `Chrome`, `Glass`,
  `Subtle`, `Matte`, `Elevated`, `UserBubble`, `HeroBanner` and `NavActive` recipes.
  Use subtle/matte for repeated rows; reserve elevation for floating panels. Set
  spacing with `design::tokens(cx).space`.
- Text: `sovra_text(TextRole::{Display,PageTitle,SectionTitle,Body,Reading,Caption}, cx)` sets
  family, size, leading and weight together. Use `theme.foreground`,
  `tokens.text_secondary` or `theme.muted_foreground` for text. Use `theme.link` for
  text accents, not `theme.primary` (which is a fill).
- Layout: use `tokens.layout` for reading/page widths and control geometry. Use
  flexible containers and `max_w` so the window can shrink. Space, layout and chat
  geometry are rems and radii are root-scaled pixels, so everything follows the
  interface scale with typography. See *Responsive layout* below.
- Category badges: `tokens.tiles.categories` is a six-tone categorical palette for
  telling catalogue groups apart (the Skills page gives each section one), and
  `tokens.tiles.neutral` marks quiet states such as "Off". Each `TileTone` pairs a
  background with an ink that keeps 4.5:1 in both themes; use the pair together.
- Code/transcripts: use `theme.mono_font_family` and `mono_font_size`,
  `tokens.code_background` and `assistant_background`; virtualize long lists.
- Theme changes: `Theme::change(mode, None, cx)` uses the registered Sovra palettes.
  For theme edits use `Theme::update`, which reconciles component backgrounds,
  solid colours and the Base theme projection, then refreshes windows. Never
  cache a theme snapshot in a view or mutate `Theme::global_mut` directly.

```rust,ignore
use crate::design::{self, SovraStyled as _, Surface, TextRole};
use gpui_kit::component::{button::ButtonVariants as _, v_flex};

let t = design::tokens(cx);
v_flex()
    .w_full().max_w(t.layout.reading_width)
    .sovra_surface(Surface::Matte, cx)
    .p(t.space.large).gap(t.space.small)
    .child(div().sovra_text(TextRole::SectionTitle, cx).child("Providers"))
    .child(design::button("add-provider", "Add provider", cx).primary());
```

New reusable roles belong in `design/` with semantic names, not feature names or
colour names in views. Keep theme-private palette details private. This is a typed
Rust system; do not duplicate it in JSON, CSS, another crate, or agent rule files.
Extend recipes when behaviour is already supplied by GPUI, and extract a widget
when two real callers share behaviour. Avoid wrapper frameworks and parallel
theme globals.

## Native materials and controls

Use the current palettes and tokens in `design/` as the source of truth. Material
fills are precomposed against the canvas; the app does not use browser CSS or
per-frame backdrop filters. Controls use system fonts, native keyboard behavior,
visible focus, and labelled icon actions. The logo preserves its original SVG colors.

Theme and token tests check contrast and scale behavior. Motion tokens honor
`cx.reduce_motion()`. This does not establish automatic synchronization with every
operating system's accessibility settings.

## Checks

`cargo xtask ci` includes `check-styles`, which rejects common raw colour constructors
and hex literals outside `src/design/`, `Button::new` in views, `Checkbox::new` and
`Select::new` that omit `.cursor_pointer()`, literal `px(` and `rems(` sizes (method
calls such as `.px(token)`, a zero length, and code after `mod tests` are allowed),
`viewport_size()` and `of_window(` outside `shell.rs`, and extra or missing branding
assets. Agent hooks also run this check. It is a lightweight source guard, not a
complete Rust parser; review semantic choices and avoid bypassing it with aliases/strings.

UI tests exercise both modes, component/Base synchronization, gradient survival,
text/control/focus contrast, reduced-motion tokens, pointer/keyboard appearance switching and bounds
at minimum/default window sizes. An asset test decodes/rasterizes the real embedded
SVG and checks that it has coloured pixels and that GPUI icons still load. Headless
tests do not prove platform font appearance or GPU pixel fidelity; review actual
windows when changing typography, layout or renderer behaviour.

## Researched guidance

Use the pinned crate source for APIs; the following references explain the
design and accessibility principles:

- [GPUI Kit theme guidance](https://gpui-kit.com/component/theme/): semantic colours,
  registered themes and renderable gradient tokens.
- [GPUI Kit crate documentation](https://docs.rs/gpui-kit/0.8.1/gpui_kit/): use the
  umbrella dependency and its component/assets layers together.
- [GPUI asset source](https://docs.rs/gpui-kit/0.8.1/gpui_kit/trait.AssetSource.html):
  application-provided loading/listing. The bundled source is composed, not replaced.
- [W3C text contrast](https://www.w3.org/WAI/WCAG22/Understanding/contrast-minimum.html):
  4.5:1 normal text; used as a desktop readability benchmark, not a conformance claim.
- [W3C non-text contrast](https://www.w3.org/WAI/WCAG22/Understanding/non-text-contrast.html):
  3:1 for control identification and meaningful states.

The native adaptations are application decisions based on these constraints, not
claims that the upstream library prescribes Sovra's visual design.

## Conversational chat

Chat uses plain assistant prose, a compact user bubble, and aligned transcript
and composer widths. `chat.column_width` caps the reading column. Enter submits
and Shift+Enter inserts a newline. Each assistant
message retains a `TextViewState`: incremental Markdown parsing preserves text
selection and supports incomplete formatting while streaming. Code and tables
scroll horizontally within the reading column; copy controls use native buttons.
Sovra does not call `TextView::stream_fade`, so new words are not faded in.
Streamed reply events wait one frame (8 ms) and then apply together, up to 1024
queued events, instead of redrawing once per token.

The pinned GPUI `ListState` owns variable-height virtualization and `FollowMode::Tail`.
It follows additions and Markdown remeasurement until the user scrolls up, keeps
the reading position during further updates, and resumes at the bottom or via
Jump to latest. Sending a new message also resumes following. This uses the
native list's layout/scroll state rather than estimated text heights or timers.

Make every GPUI `List` with `design::list_state`. A list measures only the rows it
draws, and its wheel cannot go past what is measured, so with nothing measured
beyond its edges it stops for good where a row ends right at an edge.

In Code, More and the terminal take at most half the room left above the message box.

Code remembers a separate reading position for each agent. Other logs follow the same rule through
`crates/sovra-ui/src/follow_end.rs`: a command's output,
the Code terminal, a thinking box, an expanded terminal card and the training
talk transcript. Only the reader's own scrolling leaves the end or comes back
to it. Text that arrives, a box whose height lands a frame late, or less room
for the same text is not the reader leaving, so the view returns to the end on
every frame. Scrolling up stops it; reaching the very end starts it again; the
reader's own message and another conversation start at the end. Turning the
wheel inside one of these boxes moves the box, not the page around it. A new
log uses `FollowEnd` or `EndScroll` instead of its own scroll check.


## Workspace composition

The original migration is provenance, not a constraint to preserve every web
visual. The current native design emphasizes reading and one obvious next action.
It retains the embedded Sovra SVG, registered light/dark themes and violet identity.

### Design principles

These are product decisions drawn from the guidance, not
claims that a design system prescribes this exact palette or layout.

| Evidence | Application in Sovra |
| --- | --- |
| [Cloudscape: generative AI chat](https://cloudscape.design/gen-ai/patterns/generative-ai-chat/) distinguishes authors, constrains dedicated chat bubbles and separates contextual actions. | Bare assistant prose, quiet right-aligned user bubbles and a stable reading column. Prompt starters fill an editable draft. Conversation actions are named icon buttons on the selected thread. |
| [Cloudscape: generative AI loading states](https://cloudscape.design/gen-ai/patterns/generative-ai-loading-states/) separates processing from generation and pairs indicators with readable status. | Keep the existing thinking/elapsed state, incremental answer, stop action and visible queued-message count. No invented percentage progress. |
| [Carbon for AI](https://carbondesignsystem.com/guidelines/carbon-for-ai/) treats explainability as part of the workflow and makes detail available on demand. | Reasoning, model attribution, routing details and advanced connection fields remain discoverable without dominating the answer or setup. |
| [Nielsen Norman Group: progressive disclosure](https://www.nngroup.com/articles/progressive-disclosure/) places common actions first while retaining secondary functionality. | State-aware model setup, one-line setting descriptions, collapsed technical settings and selected-thread actions. |
| [W3C: contrast](https://www.w3.org/WAI/WCAG22/Understanding/contrast-minimum.html), [focus](https://www.w3.org/WAI/WCAG22/Understanding/focus-visible.html) and [target size](https://www.w3.org/WAI/WCAG22/Understanding/target-size-minimum.html). | Test normal text at 4.5:1 and input/focus identification at 3:1 in both palettes. Native buttons provide keyboard operation. Compact controls and navigation rows are at least 28px high in the 16px reference; standard controls are 36px (`layout.compact_control_height`, `layout.navigation_height`, `layout.control_height`). These are desktop design benchmarks, not a web-conformance claim. |

### Component intent

- **Shell:** quiet chrome, a compact status line and a 256px sidebar. Navigation
  rows have consistent icon/text alignment and comfortable targets. At narrow
  widths, the existing icon rail preserves content space.
- **Conversation:** reading comes first. Neutral user bubbles replace repeated
  gradients; the brand remains in the avatar. The composer is an 18px rounded
  surface with a clear focus treatment, send/stop controls and keyboard hint.
- **Chat composer:** a compact **+** menu holds attachments, helpers and thinking
  choices. The microphone stays visible as an icon; Voice controls appear in a
  bounded native popover. Popovers scroll at small sizes and restore focus when
  dismissed. Installation names each real stage while unpacking continues.
- **Welcome:** a small brand mark, one clear greeting and four editable starters.
  No dashboard statistics or decorative motion compete with the message box.
- **Pages:** `design::page_header` keeps title, description and spacing consistent.
  Wide task pages use a bounded content column. Form and catalog controls wrap at
  smaller widths instead of pushing actions outside the window.
- **Settings and models:** short labels, brief explanations and grouped surfaces.
  Persistent choices are visually quieter than a next-step setup action. Avoid
  gradients on every recommended model.
- **Knowledge:** readable explanatory cards, no nested elevation. The optional
  inspector yields its width on compact windows.
- **Schedules:** the same page/card rhythm, a swimlane of past and upcoming runs,
  and a “now” marker. Repeating tasks run in the background; pause one anytime.
- **Agent cards and forms:** shared matte surfaces, section typography and native
  actions inherit the same system. Reserve shadows for floating material, not
  every repeated row.
- **Training:** one bounded column that reads top to bottom as a single task:
  what this computer has, what to learn, the starting point, how thorough, and
  one primary **Start training** action. Recommended choices are preselected
  so the page works without a decision; expert settings stay collapsed under
  **Advanced** (progressive disclosure). Words stay plain ("round", "helper",
  "computer"); technical terms appear only inside Advanced.
- **Training chart:** the kit's `AreaChart` with transparent fills draws the
  loss and the check loss as two lines on one scale, coloured from
  `cx.theme().chart_1` and `chart_2`. The kit's `LineChart` holds one series,
  so it is not used here. The chart has no gaps for missing values, so
  `TrainingMetrics::chart` in core carries the check value forward, and the
  view draws a single series when no check was ever measured. The view
  converts core's whole-number thousandths to floats; core stays integer. The
  chart takes its height from `tokens.training.chart_height` (a shorter
  `chart_compact_height` in compact panes) and the pane's full width, with
  `appear(false)` because it repaints on every progress event. Colour is
  never the only signal: a legend names each line, the same values are in
  the number tiles, and the wrapper carries a role and a spoken summary
  because the chart itself exposes none. Axis text is the kit's fixed-pixel
  text and does not follow the interface scale; the tiles carry the readable
  numbers.
- **Training numbers:** hardware facts and progress tiles are wrapping rows of
  `tokens.training.tile_width` tiles, measured from the pane with
  `design::width_probe`, so they reflow at the minimum window and at 200%
  text size instead of shrinking. Written sample text and a tried model's
  answer scroll inside `sample_max_height`. Loss is shown with a plain-word
  reading from core beside the figure.

### Rust and GPUI implementation rules

Verified against the installed pinned sources: `gpui-component-0.8.1/src/button/button.rs`,
`src/theme/mod.rs`, and `gpui-pre-0.3.10/src/elements/div.rs`.
`Button` owns keyed focus, keyboard activation, accessibility, hover, selection
and disabled behavior. A div with `Role::Button` alone does not implement those
behaviors. Use a real button for cards that act as a single choice. Multi-line
button children must explicitly reset `whitespace_normal()` because ordinary
button labels use a nonwrapping inner container.

Keep colors and reusable geometry in `design/`; derive extension tokens from
`cx.theme().mode`. Do not introduce per-view theme snapshots, runtime assets,
remote fonts, CSS classes or additional styling dependencies. Preserve the cached
transcript and variable-height virtualization; a visual refinement must not make
unrelated controls reparse streamed Markdown. Validate native pixels as well as
headless layout, focus and protocol tests.


## Workflow picture

`workflow_panel::FlowCanvas` draws a workflow as boxes joined by lines. The
Workflow pane beside the chat owns it (see [The Workflow pane](#the-workflow-pane)).
It is given a `FlowScene` from `sovra_core::workflows::layout`,
shows it, and reports what a person did as `FlowCanvasEvent`s. It never changes
a workflow, and a drag moves nothing until the pane hands it a new scene.

Its sizes and its few colours of its own are `tokens.workflow`
(`design/workflow.rs`). Text, borders, the focus ring and the state colours come
from `cx.theme()`.

- **One unit, in rems.** The scene is in grid units. One unit is
  `workflow.unit` (0.875rem) at zoom 1, so a box is 21rem by 7rem and the whole
  picture follows **Text size**. Where the picture is looking is kept in grid
  units, so it stays put when the text size changes.
- **Words never go below a readable size.** Text in a box is `workflow.text`
  times the zoom. Below `workflow.min_readable_zoom` it would be smaller than
  `workflow.min_text` (0.6875rem), so it stays at that size and the box shows
  what its room holds: fewer lines of its sentence, one icon for its marks, and
  at the smallest zoom its number and kind only. The full words are always in
  the tooltip and read out by a screen reader.
- **First sight is readable.** The picture opens at the start of the workflow,
  no smaller than the readable zoom and no larger than life. Only a pane too
  short to hold the first box and what comes under it at that size opens
  smaller (the minimum window at 200% text), so the first step, or the way to
  add it, is never out of sight. **Fit** shows the whole picture; a picture
  too large for the smallest zoom is shown from its first box.
- **The steps sit in the middle.** Across, the picture is placed so that the
  middle of the steps (`FlowScene::steps_bounds`) is the middle of the pane,
  as far as that keeps the whole picture in sight. The lane of what can be
  put back is beside the steps, so a workflow with one does not sit off to
  the left.
- **The last gap is joined on.** The scene's `tail` is painted as a plain
  line from the last step into the gap after it, with no arrowhead, so the
  last place to add a step does not hang under the picture.
- **Never colour alone.** A state is an icon and a word. A mark is an icon and
  its words. A step in a connected app has a plug where the other steps have the
  icon of their kind, and names the app ("Do in Notion"). The box the keyboard is on and the selected box have a thicker
  edge as well as the ring colour. The edge that slides along a running step
  is still, and the whole width, when `cx.reduce_motion()` is on.
- **One Tab stop.** The picture takes focus as a whole. Arrow keys move
  between boxes, Enter opens one, **M** moves a step and **A** adds one (arrow
  keys choose the gap, Enter confirms, Escape cancels), and plus, minus and 0
  zoom and fit. The line under the picture says what is happening and is read
  out when it changes. With the keyboard on a box, its whole sentence is shown
  in a card above or below it, because a box cuts its sentence short. The
  card is left out where there is no room for it clear of the box, and for the
  chosen step of a run, which is in full beside the picture or under it.
- **One order for the places.** `FlowScene::moves` says where a step can go, in
  the order the steps are read, and which place comes first. The picture and the
  step list both ask it. The two places that would leave the step where it is are
  never offered.
- **A double click is one press.** A box or a row opens its step at the first press
  only. The second lands on whatever came to be there, such as a box where the
  open step had its **Close**.
- **Zoom with the wheel needs Alt.** The wheel moves the picture. With Alt (or
  ⌘) held it zooms, as on the knowledge map. Ctrl and the wheel changes the
  text size everywhere in Sovra before any page sees it.
- **Only what is in the pane is built.** Boxes, headings and gaps outside the
  pane are neither built nor painted, and the scene is never laid out again
  while the picture is moved, so the largest workflow (200 steps) moves freely.
- **The plus in each gap** is quiet until the pointer is on it and keeps its
  size (1.5rem) at every zoom. It is left out when a gap is too small to hold
  it; **A** still reaches every gap. The first gap of a column keeps its plus
  as long as any other gap does: the heading over it has room of its own, and
  its words, which never shrink below the readable size, grow upwards out of
  that room and not down into the gap.
- **A box says its kind once.** Its header is the number and the kind ("3
  Do"), and the sentence under it has no kind word. Read aloud, a box is
  "Step 3, Do." and then the sentence.
- **States have the words a run uses.** `StepState` has the eleven states
  `sovra_core::workflows::run_view` reports, each with the run view's own
  words (`From` converts them). "Would do" is one of them: the state of a
  step a trial run showed and did not do.

`tests/styling/workflow_flow.rs` checks this at the minimum window, a 2560px
window and 200% text in both themes, the contrast of every ink it uses, the
keyboard alone, every kind of drag, and the time one frame of the largest
workflow takes.

### The Workflow pane

`workflow_panel/pane.rs` is the pane a workflow opens in, beside the chat. It
reads the open workflow from the desk's state (`WorkspaceState.workflow_desk`)
and keeps no copy of it: what a person does is sent as a desk command, and
the pane draws again from the event that answers.

Opening a workflow opens the workflow's own chat first
(`sovra_core::workflow_chat::workflow_chat_id`, the thread its **Say something
in the chat** action writes into), and the pane sits beside that chat. Like a
screen, it shows only for the chat it was opened beside.

- **One column that scrolls as one.** Header, bands, the row of tabs, then
  what the tab shows. That last part takes the height that is left and never
  less than `workflow.pane_picture_min_height` (20rem). A pane too short for
  that scrolls as a whole, so the picture, the list and the editor are never a
  strip. The wheel over the picture moves the picture while there is more of
  it to see that way (`Pane::wheel_shows_more`), and then scrolls the pane.
- **Two tabs, one workflow.** **Flow** is the picture and **Steps** is the
  step list (`pane/editing.rs`). Until the person chooses, the pane shows
  **Steps** where it is narrower than Expanded or the text size is 150% or
  more, and **Flow** everywhere else. The choice is kept while Sovra is open.
  The tab that is showing has a line under it and says "Showing" in its
  accessible name. There is no tab for anything that is not built.
- **The editor keeps the person's bearings.** Opening a step, the **When** or
  a new step opens the step editor. In a pane that is Expanded or wider it
  sits beside the picture or the list, `workflow.pane_editor_width` (26rem)
  wide, and the step stays marked in both. In a narrower pane it takes their
  place, and the row of tabs becomes one button, **Back to the picture** or
  **Back to the steps**. **Close** and Escape close it either way and hand
  the keyboard back to the tab it came from. With the editor beside the
  list, it follows the keyboard from step to step.
- **One chooser for a new step.** A **+** in the picture and a **+** in the
  list both open the editor's own list of what a step can do, which names the
  place the step will go. The step is added and opens to be filled in.
- **What just appeared is scrolled into view.** A sheet that opens, the
  editor when it opens, and the reason a change in the picture or the list was
  refused are each brought into view once, by the least scrolling
  (`ScrollHandle::scroll_to_item`). The parts are the pane's own children so
  that it can.
- **The header wraps.** The name and the slot's own buttons are one row, the
  state is a line under it, and the controls are a wrapping row. In a
  Compact pane **Undo** and **Redo** show their icons only; the others keep
  their words, because an icon would not say what they are.
- **Reasons are sentences, in view.** Why a workflow cannot be turned on is
  listed under the switch, each reason with an icon and the words "To fix".
  A change the editor asked for is refused beside the field it was made in,
  and the field is put back. A change made in the picture or the list is
  refused in a line under them. Any other refusal is a line in the header.
  Each is said once, is announced, and stays until the next change.
- **Never colour alone.** **On** and **Off** are words. A line that is new or
  changed in a suggestion has the word in front of it. A finding has an icon
  and "To fix", "To fill in" or "Worth knowing"; what a change lets the
  workflow do has one and "Lets it do more" (`parts::Sign`).
- **Sheets open inside the pane.** The card, the versions and the questions
  take the place of the tabs and what they show. Each has a heading and
  **Close**, takes the keyboard when it opens, and closes with Escape, which
  hands the keyboard back to the pane.
- **Saying no is as easy as yes.** **Accept** and **Decline** are the same
  size and the same look, side by side.
- **A yes counts for what was read.** A sheet or a band that asks for a yes
  keeps the hash of the version it was first shown with, and the press sends
  that one. When the workflow is another by then, nothing is sent, the sheet
  closes and a line says to look again. A change the person made themselves
  does not count as one they have not read.
- **A workflow's own words are never drawn as they are.** Names, questions,
  messages and choices may be written by a model or come in a shared file.
  `words::visible` writes a line break as ↵ and a character that does not show
  as "[hidden character]". The helpers that draw a line (`parts::words`,
  `said`, `signed`, `tag`, and the editor's own `line`, `label`, `help` and
  `section`) go through it. Anything drawn another way calls `parts::shown`.
  The box of a question is the one place with real lines (`visible_lines`): it
  has an edge beside every line, and it tells who only hears them how many
  there are.
  A sheet is drawn from the fields of what it shows, never by splitting text.
  A text box is one line: it shows line breaks as spaces, says so under it,
  and does not count that as a change.
- **Lists inside a band are shown whole.** The steps of a suggestion, before and
  after, and those of the version in use beside the ones here, scroll with the
  pane. A box with a scroll of its own cut its last line in half and hid that
  there was more to read before the answer.
- **Reading widths are capped.** Sheets and the editor's form keep to
  `layout.reading_width` in a pane made full size on a large monitor.

`tests/styling/workflow_building.rs` checks the pane at the minimum window, a
2560px window and 200% text in both themes: nothing runs past its sides, no
two header controls overlap, and Tab reaches every control.
`tests/styling/workflow_editing.rs` checks, at the same sizes, which tab opens
first, where the editor sits when a step is opened from the picture and from
the list, the one chooser, each kind of step changed through the editor, a
refusal beside its field, leaving with text that is not saved, and the folder
window.

## Workflow step list and step editor

`workflow_panel::StepsList` shows a workflow as numbered sentences, and
`workflow_panel::StepEditor` is where one step, what starts the workflow, or
its limits are filled in, and where a new step is chosen. The Workflow pane
mounts both ([The Workflow pane](#the-workflow-pane)). Each is given the
workflow, reports what a person did as an event carrying checked edits
(`StepsListEvent`, `StepEditorEvent`), and changes nothing itself.

Their sizes and the two colours of a blank are in `tokens.workflow`
(`design/workflow.rs`), beside the picture's. Everything else comes from the
theme and the shared tokens.

| Token | Value | What it is for |
| --- | --- | --- |
| `list_indent` | 1.25rem | How far the steps under an **If** sit in, for each **If** around them. `list_inset(depth, narrow)` halves it in a Compact pane, so a step five deep keeps most of the pane for its words. |
| `list_number` | 2.5rem | The room a step's number takes ("12.3"). |
| `picker_max_height` | 16.25rem | The tallest a list to choose from grows before it scrolls. |
| `number_width` | 6rem | A box for a count or a length of time. |
| `blank`, `blank_border` | amber, tinted | Behind and around a blank that is still to be filled in. |

- **One wording.** A step's sentence is the one
  `sovra_core::workflows::sentences` wrote, and it starts with the step's kind
  ("Do:", "Ask me first:", "If"), so a row shows the kind's icon and does not
  say the kind twice. A place a step can go is named as the picture names it
  (`DropTarget::name`: "Before step 2", "In Otherwise of step 2"). Marks are
  the picture's words with the picture's icons.
- **Never colour alone.** A blank is a chip with a pen icon and the words of
  its question. A finding is an icon and "Needs fixing" or "Worth knowing"
  before the checker's sentence. The row the keyboard is on has a thicker edge
  as well as the ring colour. A chosen option has a tick.
- **What an app says is never said by Sovra.** The name of an app and what it calls the
  things it does are cut and cleaned in one place (`connected_app_name`,
  `connected_tool_words`). What it says about them stands in quotes that nothing in it
  can end (`apps::quoted`), and what came back from it in a run stands in a box of its
  own under **What came back from Notion, in its own words**, with hidden characters
  marked. An app has a tile with its first letter: Sovra ships no logos of others.
- **The list is one Tab stop, then the buttons of one row.** Arrow keys move
  between rows, Enter opens one, **M** moves a step and **A** adds one (arrow
  keys choose the place, Enter confirms, Escape cancels), the same keys as the
  picture. The row the keyboard is on shows **Open**, **Move up**, **Move
  down**, **Move to…** and **Remove** as ordinary buttons, for a person who
  knows no shortcut. **Move up** and **Move down** go into and out of the
  branches of an **If** in reading order, and each says where the step will
  land in its accessible name and its tooltip. A step can also be dragged by
  its handle; the places it can go are shown while it is carried and the one
  it would go to is named.
- **Only the rows in sight are built.** The list is a GPUI `list`, so the
  largest workflow (200 steps) scrolls freely and the keyboard brings the row
  it lands on into view.
- **A form that reads top to bottom.** The editor is one column capped at
  `layout.reading_width`. Each field has its label, one line of help and its
  control. Choices are buttons that wrap, never a row that scrolls sideways.
  What is said about a field sits directly under it: why its text cannot be
  used, "Not saved yet", and the reason a change was refused.
- **A change is one deliberate act.** Leaving a box or pressing Enter saves
  it; typing alone reports nothing. Text that is typed and not saved is kept
  for each field until the editor is closed, so opening another step and
  coming back loses nothing.
- **Close drops nothing without asking.** **Close** saves the boxes on screen
  first, as leaving them would, and closes once the desk has answered. Text
  that cannot be saved is asked about once, naming the box and its step:
  **Keep editing** or **Leave it**. The pane's own **Close** goes the same way
  (`StepEditor::request_leave`): at once when nothing is waiting, and with
  `StepEditorEvent::Leave` when the editor had to save or ask first.
  Text in a workflow another one takes the place of is set aside and is there
  again when that workflow is shown again (`set_aside`, `take_up`).
- **Each change is answered in turn.** The desk answers changes in the order
  they were sent, and the editor keeps them in that order with the field each
  was made in. The pane says which event answers one (`change_made`,
  `show_refusal`), and gives it a change by Sovra's helper or by Undo as news
  (`set_workflow`), so neither is taken for the other. The next change is
  built on the workflow with the changes before it already made, because a
  question, an **If** and a **Wait** are replaced whole. A change that could
  not be saved leaves its text in the box to try again (`unanswered`).
- **What is typed wins over what arrives.** A box a person has typed in keeps
  their words when the workflow changes under it, and the line under it says
  what it holds now. Words typed after Enter are not replaced by the answer to
  it. A refusal that comes after the person moved to another step is shown at
  the top of that step, naming the one it is about.
- **A folder is chosen, not typed.** **Choose a folder…** asks the pane for
  the computer's own folder window (`StepEditorEvent::PickFolder`). Only when
  that window cannot open, or the press came from a paired phone, does the
  editor show a box to type the whole location in
  (`StepEditor::folder_window_failed`). Either way the pane asks the desk
  where the folder really is (`DeskCommand::ResolveFolder`) and gives the
  step that location. The editor says "Looking at that folder…" until the
  answer comes, and shows the desk's reason beside the input when the folder
  cannot be used. Each input has a look-up of its own, so several can be on
  their way; a newer choice for the same input takes the place of the older
  one, and an answer nobody waits for any more is let go. While the folder
  window is open, every folder input says so.

`tests/styling/workflow_steps.rs` and `tests/styling/workflow_step_editor.rs`
check both at the minimum window, a 2560px window and 200% text in both themes,
the keyboard alone, a drag by the handle, the 200-step list, and that every
field reports the exact edit a person meant.

## Responsive layout

The rules for agents are in root `AGENTS.md` →
*Responsive layout*. `check-styles` enforces literal sizes and window reads.

### Scale: rems everywhere, one root

GPUI's `Root` sets `window.set_rem_size(theme.font_size)` every frame. `rems()`
lengths therefore scale "just like zooming a web page" (`Window::set_rem_size`),
and so do the gpui-component controls, which use the rem-based `h_8`/`px_2`
scale. Sovra tokens are authored in 16px reference pixels and stored as `Rems`.
Radii are pixels (GPUI buttons take `Pixels`) multiplied by the live root. Only
1px hairlines, shadows and OS window bounds stay as logical pixels.

| Concern | Decision | Source |
| --- | --- | --- |
| Display density | Lay out in logical pixels/rems only. GPUI converts with `scale_factor()` and snaps to device pixels. | [Windows: effective pixels and scaling](https://learn.microsoft.com/en-us/windows/apps/design/layout/screen-sizes-and-breakpoints-for-responsive-design) |
| User text size | macOS has no Dynamic Type for Mac apps, so Sovra provides **Text size** 75–200% (Settings, Ctrl+wheel, View menu, ⌘= ⌘- ⌘0), persisted as `InterfaceScale`. `design::set_interface_scale` rewrites both registered theme configs, so mode switches keep it. | [Apple HIG: Typography](https://developer.apple.com/design/human-interface-guidelines/typography), [Accessibility (200% text)](https://developer.apple.com/design/human-interface-guidelines/accessibility), [Zed `ui_font_size`](https://zed.dev/docs/reference/all-settings) |
| Breakpoints | `WidthClass` uses Material 3 window classes in rems: compact <37.5, medium <52.5, expanded <75, large <100, extra-large. Because they are rems, zooming in moves a window into a narrower class, like `em` media queries. | [Material 3 window size classes](https://developer.android.com/develop/ui/compose/layouts/adaptive/use-window-size-classes) |
| Container, not device | Only the shell (the window root) reads the window. Nested views use `design::width_probe`, a `canvas` that measures the parent's bounds in prepaint and notifies only when the class changes. This is Zed's centre-pane measurement pattern. | [Apple HIG: Layout](https://developer.apple.com/design/human-interface-guidelines/layout), [MDN: container queries](https://developer.mozilla.org/en-US/docs/Web/CSS/Guides/Containment/Container_queries) |
| Pane order | Below Large, the Knowledge inspector undocks; the model detail pane undocks when the models pane itself is below Expanded. Below Expanded, the sidebar becomes an icon rail with an overlay. The user's explicit collapse still wins. | [Apple HIG: Sidebars](https://developer.apple.com/design/human-interface-guidelines/sidebars), [Material canonical layouts](https://developer.android.com/develop/ui/compose/layouts/adaptive/canonical-layouts), [Windows responsive techniques](https://learn.microsoft.com/en-us/windows/apps/design/layout/responsive-design) |
| Large monitors | Chat prose is capped at `chat.column_width` (46rem, ≈80 characters of reading text) and centred. Forms use `reading_width` (48rem), card pages `page_width` (67.5rem). There are no full-bleed paragraphs. | [WCAG 1.4.8 Visual presentation](https://www.w3.org/WAI/WCAG22/Understanding/visual-presentation.html), [Practical Typography: line length](https://practicaltypography.com/line-length.html) |
| Short windows | The minimum window at 200% text is only 13rem tall, and on macOS and Windows Sovra's own title bar takes another 34px. `design::is_short_window` (under 20rem, read by the shell) reduces the gap above the message box, tightens the message box's own padding, and keeps the model chip on one line, so the conversation keeps room. It also leaves out the keyboard tips below the message box once a conversation shows anything. A message waiting to be sent keeps Send, Cancel and Save on one row in that pane. An empty chat still shows how to get help, and notes about attached files stay. Pages whose lists keep a minimum height (the model catalog's `layout.catalog_min_height`) scroll as a whole rather than letting rows run under the status bar. | [Apple HIG: Accessibility (200% text)](https://developer.apple.com/design/human-interface-guidelines/accessibility) |
| Window | First launch uses 1280×820, clamped to 90% of the display's visible area (dock and taskbar excluded) and centred. The minimum is 640×420. | [Apple: Designing for macOS](https://developer.apple.com/design/human-interface-guidelines/designing-for-macos) |

### Checking the whole workspace

Check the space left **inside** a page. At 640×420 and 200% text, the
window is 20rem wide. After a 3.5rem rail and two 1.5rem insets, Team has
13.5rem for a card. Use `FitsPane::prefer_width` for Team cards, the tour's
AI choices and the **Try a question** field on Models. The preferred 14rem
tells the row when to wrap. A single item can shrink to its column.
The Team introduction gets the same preference so that its actions move
to the next line before the explanation becomes a sliver.

The full sidebar measures its own height after the title, notices, tour and
status bar take their share. Below 30rem, scroll the sidebar to reach pages,
history and the profile together. Above that threshold the page list and
history can scroll independently. The drawer always uses the short layout.
This decision is independent of the chat box's 20rem window threshold.

The page list is longer than its room in the default window, so its last
entries are reached by scrolling. Tab reaches every entry in every form, and
the list scrolls the least it can to show the entry that holds the keyboard
(`NavKeyboard` in `sidebar.rs`), in the full list, the short list, the icon
rail and the drawer.

Use these checks when reviewing a layout change. The web guidance supplies
test cases for the native app, not a claim of browser conformance.

| Area | What to verify | Rationale |
| --- | --- | --- |
| Sign-in, tour, navigation and Settings | Resize while the tour is open. Reach the next step, leave the tour and open Settings. Try a wide, short window as well as portrait. | [Material window size classes](https://developer.android.com/develop/ui/compose/layouts/adaptive/use-window-size-classes) treat height independently of width. |
| Chat, Team, Skills, Groups and Your chat AI on Models | Keep a draft, resize, then reach the action beside it. Check the child bounds against the padded column. | [W3C reflow](https://www.w3.org/WAI/WCAG22/Understanding/reflow.html) and [text resizing](https://www.w3.org/WAI/WCAG22/Understanding/resize-text.html) cover narrow layouts and intermediate sizes. |
| Connections, Models, Plugins, Training and Schedules | Check loading, errors and retry with long names. Tab to the last action and check it is visible above fixed controls. | [W3C focus visibility around fixed content](https://www.w3.org/WAI/WCAG22/Understanding/focus-not-obscured-minimum.html) and [target size](https://www.w3.org/WAI/WCAG22/Understanding/target-size-minimum.html). |
| Knowledge, Code and saved work | Keep diagrams, terminal output and source scrolling locally. Check the surrounding text and commands still fit when details undock. | [Windows responsive techniques](https://learn.microsoft.com/en-us/windows/apps/design/layout/responsive-design) describe moving controls and changing pane arrangements. |

### The pane beside the chat

One pane at most sits beside the chat: a screen an AI made, a workflow, or the
code a reply is writing. `crates/sovra-ui/src/side_pane.rs` owns that slot, so
no pane has docking rules of its own.

- **Which pane.** Of the panes that are open and have something to show for the
  chat on screen, the one the person asked for last shows: opening a workflow
  puts it in front of a screen, and opening a screen puts it in front of the
  workflow. The other has the slot back when the one in front is closed. A
  pane that opens by itself (the code panel, when a reply writes code) never
  takes the slot from one the person opened. Among panes nobody asked for,
  the order is the one in `SidePane`: a screen, a workflow, the code panel.
- **Where it sits.** The shell tells the slot the window's width class each
  frame. Large or wider, the pane sits beside the chat: a screen and a
  workflow share the room evenly with it, and the code panel takes
  `layout.inspector_width`. Below Large the pane covers the chat. **Full
  size** makes a docked pane cover the chat and **Show the chat** puts it
  back.
- **What it covers is not drawn.** While a pane covers the chat, the chat and the
  sidebar are left out of the window, so neither the Tab key nor a screen reader
  goes under it. Closed, or beside the chat again, everything is reached as before.
- **The keyboard.** A pane the person opened, or one that covers the chat,
  takes the keyboard, and Tab goes on to its controls. A pane that opens by
  itself beside the chat leaves the keyboard in the message box, so a sentence
  being typed is not cut off. **Close** and **Back to chat** give the keyboard
  back to the message box. Pressed with a key while words or files wait in the
  box, they give it to the area around the box instead
  (`Shell::return_to_message_box`): a second Enter would send a message the
  person is still writing. The next Tab is on the box. The area is called “Your
  message” only while it has the keyboard, because a phone reads every name on
  the page. Escape puts no pane away.
- **A new pane** is one name in the `side_panes!` list and one render function
  that returns a `SidePaneView`. It measures its own width with
  `design::width_probe`, as the screen pane does. A pane with keys of its own
  (the workflow's Undo and Escape) takes the keyboard from the slot when the
  slot holds it (`SideSlot::holds_keyboard_itself`).

### Patterns

```rust,ignore
// A nested view adapts to its own pane, not the window.
struct MyView { width_class: design::WidthClass, /* … */ }

impl Render for MyView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = design::tokens(cx);
        let two_pane = self.width_class.fits_side_pane();
        div()
            .relative()
            .size_full()
            .min_w_0()
            .child(design::width_probe(cx, |view: &mut Self| &mut view.width_class))
            .child(
                h_flex().size_full().min_w_0()
                    .child(div().flex_1().min_w_0().max_w(t.layout.reading_width) /* main */)
                    .when(two_pane, |row| row.child(div().w(t.layout.detail_width).flex_shrink_0())),
            )
    }
}
```

A missing size is a new semantic token in `design/tokens.rs`, never a literal in a view.

### The keyboard in an area that scrolls

Use this wherever a page, a pane or a list scrolls and holds controls. The Tab
key goes to a control below the edge as well, and without this nobody sees where
the keyboard is.

```rust,ignore
div()
    .id("my-page")
    .overflow_y_scroll()
    .child(
        v_flex()
            .child(design::button("save", "Save", cx).on_click(..).map(design::in_sight))
            .child(div().id("sound").child(Switch::new("sound-on")).map(design::group_in_sight))
            .child(v_flex().child(label).child(Input::new(&self.name)).child(design::label_in_sight())),
    )
    // The last word on the area. It sets `track_scroll` as well.
    .map(|page| design::follows_keyboard(&self.scroll, page))
```

- `design::follows_keyboard` lets the area follow. It moves only when the keyboard has just come
  to something that is not wholly in sight, by as little as shows it, and never for a click or
  the wheel. It moves at once, with and without `cx.reduce_motion()`. An area inside another one
  has a line of its own, and what it cannot show it asks of the area around it.
- `design::scrolls_before_its_page` is the same for a short list with a height of its own inside
  a page that scrolls. The wheel moves the list first and the page once the list is at its end.
  GPUI alone moves both at once.
- A GPUI `List` follows the keyboard by itself. Where it lies in an area that scrolls, wrap it in
  `design::list_beside_others`, or it forgets what the controls beside it asked for.
- Where something lies over the lower edge of a GPUI `List`, or the list keeps to its end, as in a
  conversation, `design::row_follows_keyboard` is the last child of each row instead. What lies
  over the list tells it with `Covered::probe` how much it takes away. **Jump to latest** does.
- `design::in_sight` is for a button, and `design::group_in_sight` for whatever holds another kind
  of control. A text box needs neither: GPUI lets it ask by itself.
- `design::label_in_sight` keeps the words over a field in sight with it, where both fit.
- `design::mark_in_sight` is for a picture or a list that holds the keyboard as a whole and moves a
  mark with the arrow keys. It says where the marked part is.

### When the control with the keyboard goes away

Many buttons are gone once they are pressed: **Dismiss**, **Turn on**, an answer. `keyboard.rs`
looks after this for the whole window. The area around the button gets the keyboard, never the
button beside it, so a second Enter sets nothing off. The next Tab goes on from where the button
was. A view does two things for it:

- An area whose buttons go away tracks a focus handle that is no tab stop, and has an `id`, a role
  and a name. A screen reader then says the name, for example “Notifications”.
- Items that take each other’s place, such as the next question where the last one was, are each
  inside an element with an `id` made from what the item is, not from its place in the list. With
  the place alone the next item’s button counts as the one that was just pressed, keeps the
  keyboard, and a second Enter presses it. The rule in short: a row whose button removes it needs
  an identity of its own.

A message box is no safe place either: Enter there sends. After a press of Enter or Space it
gets the keyboard only while Enter in it does nothing. With words in it, the area around it gets
the keyboard. Tab goes on to the box, and so does a letter: somebody who types on is heard.
`keyboard::around_box` makes that area. `Shell::return_to_message_box` decides who gets it for the
chat, and every place that goes to the box by itself uses it: a pane that closes, another page, a
button beside the box. A new one joins the list in `crates/sovra-ui/src/keyboard/tests.rs`. The
lists under `/` and `@` are worked from the box alone. And Enter that put words into the box,
such as a line of such a list, does not send them while it stays down:
`Shell::enter_in_message_box`.
The box of **New session** in Code starts a session on Enter. It follows the same rule:
`CodeView::keyboard_to_prompt`. So do the forms of Code that save a checkpoint, or start or change a
branch: `GitPanel::toggle`. They keep their words when they are put away. Any box that keeps words
and does something with them on Enter needs this, and a place in that same file of tests.

### Verification

`crates/sovra-ui/tests/styling.rs` covers:

- every workspace page at the minimum window, and again at 200% text size;
- a 2560×1440 window, where the chat column stays capped and centred;
- the sidebar's lists scrolled into view before a click (`tests/support/nav.rs`),
  because they scroll at small sizes and under the title bar Sovra draws on macOS
  and Windows. Headless tests on Linux draw no title bar, so the macOS CI run is
  where that layout is checked;
- zoom collapsing the sidebar to a rail and surviving a light/dark switch;
- unit tests for the width classes and the window fitting.

The tests in `crates/sovra-ui/src/side_pane.rs` cover the pane beside the chat:
one pane at a time, beside the chat from 75rem and over it below, and the
keyboard going into a pane and back to the message box.

Headless tests do not prove GPU pixel fidelity. Also look at a real window at a
small size, on a large monitor and at a 1.0 or 2.0 scale factor.

### Voice input feedback

Recording uses a compact row above the draft with measured input history and
labelled icon controls for Finish and Cancel. Zero input stays still; reduced
motion uses a static shape with a readable listening status. Setup, permission
recovery and playback controls use the microphone popover. Recording and
transcription never obscure the draft. Waveform geometry belongs to chat tokens.
