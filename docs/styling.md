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
Use `img(design::logo(size))` with a named image wrapper, as `shell::logo` does. It draws
the mark for the pixels it has on the screen; from the file itself the toolkit makes a
picture of thousands of pixels and shrinks it, with jagged edges. GPUI's `svg()` paints an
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

Use the current palettes and tokens in `design/` as the source of truth. The fills of
pages, cards and panels are precomposed against the canvas; only glass and the veil of a
button let what is behind them through. The app does not use browser CSS or per-frame
backdrop filters. Controls use system fonts, native keyboard behavior,
visible focus, and labelled icon actions. The logo preserves its original SVG colors.

Theme and token tests check contrast and scale behavior. Motion tokens honor
`cx.reduce_motion()`. This does not establish automatic synchronization with every
operating system's accessibility settings.

### Settings

Settings uses one reading column with plain sections under headings. The
search field uses the shared `Glass` surface and keeps the native focus ring.
In a tall pane the title and search stay visible. In a short pane, including
at large text sizes, they scroll with the page. Search filters the existing
controls using labels and everyday terms. Drafts live in the view so hiding
a section keeps its input intact.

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
and composer widths. Every conversation is drawn from the shared [Chat pieces](#chat-pieces):
its rows, bubbles, cards and message box share the 860 frame (`design::chat_frame`), and
the paragraphs of a reply are capped at `chat.column_width` (46rem) inside it. Enter submits
and Shift+Enter inserts a newline.

In the main chat (`chat_view.rs`) a reply is a `reply_row`: the round 28 mark (the Sovra
logo, a helper's emoji, or a workflow's tile), then one line that names who wrote it and,
for Sovra, the model (`response-model`, whose tooltip and spoken label give the model id,
the connection and why it was chosen), then the project the chat is in and the time. A
time shows only for a message that recorded one and once the person's clock is known. The
words are 15 / 1.6. The connection and the reason a model was chosen also stay in sight
as a small pill in the row of buttons under the reply (`response-route`). The person's own
message is an `own_bubble` with no picture beside it: "You", or "You to" and the helper or
team, over the bubble, and share, read aloud and copy in a row under it. Two messages are
15 apart.

Each assistant message retains a `TextViewState`: incremental Markdown parsing preserves text
selection and supports incomplete formatting while streaming. Code and tables
scroll horizontally within the reading column; copy controls use native buttons.
Sovra does not call `TextView::stream_fade`, so new words are not faded in.
Streamed reply events wait one frame (8 ms) and then apply together, up to 1024
queued events, instead of redrawing once per token.

The pinned GPUI `ListState` owns variable-height virtualization and `FollowMode::Tail`.
A saved conversation opens on a recent page of messages and proactively loads
earlier pages when the reader scrolls within 4 rows of the top (while not
following the tail and earlier messages remain), so only loaded assistant
messages retain a `TextViewState` while older messages wait until scrolled near
or jumped to. **Jump to top** loads all earlier messages immediately. Prepending
an earlier page splices rows at the start so the reader keeps their place.
It follows additions and Markdown remeasurement until the user scrolls up, keeps
the reading position during further updates, and resumes at the bottom or via
**Jump to latest**. Sending a new message also resumes following. This uses the
native list's layout/scroll state rather than estimated text heights or timers.

Whenever the conversation scrolls, it shows an always-visible vertical scrollbar
(`ScrollbarMode::Always`) using the list’s own viewport for pointer input
and a floating glass navigation pill (`Role::Toolbar`,
`chat-nav-pill`) anchored at the bottom-trailing edge (`t.space.small` from the
bottom, reduced to `t.space.hair` in short windows, and `t.space.large` from
the trailing edge). The pill holds **Jump to top**
(`Alt+Home`), **Previous message** (`Alt+Up`), a `{cur} / {total}` position
counter (hidden in short windows or when fewer than 2 messages exist), and
**Next message** (`Alt+Down`). **Jump to latest** (`chat-jump-latest`) appears
only while scrolled away from the tail, placed on the leading side of the pill
inside the same bottom-trailing floating container so showing or hiding it never
shifts the pill buttons. In a compact pane the button uses a labeled down arrow
beside the other icons. The toolbar blocks clicks on the message behind it and
lets the mouse wheel scroll the chat. The last row leaves room for the toolbar
below the reply so its actions remain reachable at the end. A delivery review with no messages has
no toolbar. When the conversation pane has less than two action buttons and
a small gap of height, the scrollbar and keyboard shortcuts remain available
and the floating controls hide to leave space for the message.

In the Chat pane, `Alt+Up` (previous message), `Alt+Down` (next message),
`Alt+Home` / `Alt+PageUp` (jump to top), `Alt+End` / `Alt+PageDown` (jump to
latest), `Shift+PageUp` (page up), and `Shift+PageDown` (page down) stay active
even while the composer has focus (unless skill help or the model picker is
open). When focus is not in the composer text input, plain `PageUp`, `PageDown`,
`Home`, and `End` perform the same page scrolling and top/latest jumps.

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
| [Cloudscape: generative AI chat](https://cloudscape.design/gen-ai/patterns/generative-ai-chat/) distinguishes authors, constrains dedicated chat bubbles and separates contextual actions. | Bare assistant prose, quiet right-aligned user bubbles and a stable reading column. Tips and starters fill an editable draft and never send it. Conversation actions are named icon buttons on the selected thread. |
| [Cloudscape: generative AI loading states](https://cloudscape.design/gen-ai/patterns/generative-ai-loading-states/) separates processing from generation and pairs indicators with readable status. | Keep the existing thinking/elapsed state, incremental answer, stop action and visible queued-message count. No invented percentage progress. |
| [Carbon for AI](https://carbondesignsystem.com/guidelines/carbon-for-ai/) treats explainability as part of the workflow and makes detail available on demand. | Reasoning, model attribution, routing details and advanced connection fields remain discoverable without dominating the answer or setup. |
| [Nielsen Norman Group: progressive disclosure](https://www.nngroup.com/articles/progressive-disclosure/) places common actions first while retaining secondary functionality. | State-aware model setup, one-line setting descriptions, collapsed technical settings and selected-thread actions. |
| [W3C: contrast](https://www.w3.org/WAI/WCAG22/Understanding/contrast-minimum.html), [focus](https://www.w3.org/WAI/WCAG22/Understanding/focus-visible.html) and [target size](https://www.w3.org/WAI/WCAG22/Understanding/target-size-minimum.html). | Test normal text at 4.5:1 and input/focus identification at 3:1 in both palettes. Native buttons provide keyboard operation. Compact controls and navigation rows are at least 28px high in the 16px reference; standard controls are 36px (`layout.compact_control_height`, `layout.navigation_height`, `layout.control_height`). These are desktop design benchmarks, not a web-conformance claim. |

### Component intent

- **Surfaces:** a tone tells a surface apart, never an outline. `Surface::Matte`,
  `Subtle` and `Elevated` keep a one-pixel transparent border in the layout, so a page
  can colour it to say "selected" or "wrong" without anything moving, before or after
  the call to `sovra_surface`. Panels on top of a page add a shadow.
- **Boxes to type in:** a box on a page or in a panel keeps a visible edge at 3:1
  (`theme.input`). The two message boxes, in Chat and Code, are glass instead and are told
  apart by their edge, shadow, hint and buttons; a violet line shows while they have the
  keyboard.
- **Glass:** `Surface::Glass` is for what floats over a page and for nothing else: the
  message box, menus, pop-ups, bars and notices. Menus and pop-ups get it from
  `theme.popover`. It is a tint with a light edge and a soft shadow. There is no blur:
  GPUI can blur what is behind the whole window, not behind one panel, and words that show
  through unblurred are read together with the ones on it. So the tint is 97% solid and
  lets only a trace through. The smallest words on it keep 4.5:1 over a white or a black
  picture. Never put it on content such as cards, lists or an answer (use `Matte` or
  `Subtle`), and never on other glass. Apple's
  [Materials](https://developer.apple.com/design/human-interface-guidelines/materials)
  page is the model.
- **Edges of a scrolling page:** `design::scroll_edge` fades the words of a list, or of a
  page with a `ScrollHandle`, out under a bar or the message box instead of cutting them off.
  It is not drawn at an end the page stands at, or its first or last line would stay faint.
- **Rows of a menu:** `design::menu_row` starts at the start of the line. The toolkit
  centres what a button holds, also in a wide one, so a row with more in it than a picture
  and a name puts that in `design::row_line`.
- **Buttons:** `design::button` is a pill in a veil of the text colour. It has no
  outline, also under the mouse, and shows on the page, on a card and in a panel alike,
  so do not add `.outline()`. The chosen one of several is violet. A veil lets what is
  behind it show, so a button that floats over text is a `floating_button`.
  `primary_button` is for the one thing to press.
- **Shapes:** buttons are pills (18px, half a control), cards 20px, big panels and the
  speech bubble 28px. A speech bubble has one small corner, at whoever speaks.
- **`speech`:** `t.speech` and `t.speech_foreground` stand behind what Sovra itself says
  in an empty chat, and nothing else, so that colour always means Sovra is talking.
- **Shell:** quiet chrome, a compact status line and a 256px sidebar. Navigation
  rows have consistent icon/text alignment and comfortable targets. At narrow
  widths, the existing icon rail preserves content space.
- **Conversation:** reading comes first. Neutral user bubbles replace repeated
  gradients; the brand remains in the round mark beside Sovra's replies. The composer is
  a 26px rounded piece of glass, and the conversation fades out above it.
- **Chat composer:** one glass pill (`design::message_pill_growing`), 52 high with one
  line, that grows with what is written while its buttons stay on the last line. A compact
  **+** menu at its far left holds attachments, helpers and thinking choices; beside it
  the chip (`chat-model-chip`) names the AI that answers, or says "To" and the helper or
  team in their chat, and opens the list of models. The chip stands above the pill where
  the column is narrower than one bubble (560), at a large text size, or in a short window.
  The lines above the pill are 12.5 and the tip under it 11.5. The microphone stays visible as an icon; Voice controls appear in a
  bounded native popover. Popovers scroll at small sizes and restore focus when
  dismissed. Installation names each real stage while unpacking continues.
- **Welcome:** Sovra speaks first. The bird says one thing it can really do in a
  speech bubble, with **Try it**, which only fills the message box, and **Something
  else**. Three quiet starters stand under it. When a session or a workflow waits for
  the person, the bird says that first, with **Answer** and **Later**. The words, their
  order and what is left out (a skill that is off, a question for someone else) are
  `sovra_core::tips`; the view is `welcome.rs`. Nothing changes on a timer
  ([WCAG 2.2.2](https://www.w3.org/WAI/WCAG22/Understanding/pause-stop-hide.html)): the
  next tip comes when it is asked for and with each new chat. The bird hops once when it
  says something else, and rests with reduced motion. The tips are written in English and
  Arabic. Every other language keeps its own greeting and four starters rather than
  showing English. Until an AI is connected the one missing step stands here instead.
- **Pages:** `design::page_header` keeps title, description and spacing consistent.
  Wide task pages use a bounded content column. Form and catalog controls wrap at
  smaller widths instead of pushing actions outside the window.
- **Settings and models:** short labels, brief explanations and grouped surfaces.
  Persistent choices are visually quieter than a next-step setup action. Avoid
  gradients on every recommended model.
- **Knowledge:** one calm page and a page of its own for each part. The home page is
  a search box, what waits for an answer, and a few lines each of About you, Folders,
  People and the Map, with **See all** for the rest. An empty part is one sentence with
  its button. Each other place (`KnowledgePlace`) has its title, one **Back to
  Knowledge** and one column: reading width for what is read, page width for a list
  beside what is open in it. The frame in `knowledge_view.rs` is the only page scroller.
  The search box is the one glass surface and floats only where the page is tall enough
  (a quarter of its height at most); otherwise it scrolls with the page. Lines, rows and
  **See all** come from `projects_view/parts.rs`, shared with Projects. What is used
  rarely is behind **•••**.
- **Connections:** a responsive bento gallery (`layout.page_width`, 1–3 columns via
  `design::columns_probe`) with a single floating `Surface::Glass` toolbar containing
  search, a live tinted status chip (**N linked** or **N needs you**), and **Check
  links**, paired with `design::scroll_edge` (collapsing into the scroll flow when the
  bar plus margins exceed a quarter of the pane's height). The **Connections** title,
  subtitle, and tinted summary chips scroll inside the column so short windows and
  200% text keep full height. Sections appear in order: **Needs you** (only when a link
  needs attention), **Your connections** (linked and working items), five grouped
  sections under **Add a connection** with coloured category badges (`tiles.categories`)
  and `Surface::Matte` cards lifted on hover (`design::library::lifted`), each with its
  own luminous `design::library::make_tone` icon squircle (`board.kinds`) and tinted
  status pill (subtle coral/emerald border on **Needs you** / **Linked**), neutral
  **Coming soon** cards (secondary text, no lowered opacity), and **Sovra on your
  phone** (1–2 coloured cards) at the bottom. Opening any item shows a fixed top bar
  with one **Back to Connections** button, the connection's coloured badge, a tinted
  status pill, and a single flat `layout.reading_width` scroller, preserving the home
  scroll position on return. Storage service choices use coloured `Surface::Matte`
  cards and browser folders use real `design::button` controls so keyboard focus and
  activation work natively.
- **Schedules:** the same page/card rhythm, a swimlane of past and upcoming runs,
  and a “now” marker. Repeating tasks run in the background; pause one anytime.
- **Artifacts gallery:** saved items render as first pages inside soft frames on plain ground (`Surface::Matte`), never glass; search, tabs, filters, and open-item controls float on one `Surface::Glass` bar with `design::scroll_edge` fading the gallery beneath it. Gallery dimensions live in `crates/sovra-ui/src/design/library.rs`. A **Make something new** row starts documents, checklists, tables, web pages, pictures, diagrams, and programs in Chat.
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


## Cockpit pieces

Code's Cockpit is drawn from the chosen drawing, "Option C · Conductor chat"
(`c-conductor-chat.html`; the line numbers below are that file's). Its shared parts are
built once in `crates/sovra-ui/src/design/cockpit.rs` and its sizes are
`design::tokens(cx).cockpit`. A view draws these and adds nothing of its own beside
them: no second avatar, pill or key cap. The parts a conversation is made of (the
program mark, the message pill, its chip, the round arrow, the round tinted mark) are
not the Cockpit's alone: every chat draws the same ones, with the rest of the
[Chat pieces](#chat-pieces).

A session's state is `design::Standing` (`Needs`, `Stuck`, `Ready`, `Working`, `Idle`),
made with `Standing::of(need, state)`. A failing check stands as `Stuck`. Each state has
three colours, `Standing::tone(cx)` → `StateTone { line, ground, ink }` (lines 79-83), and
a shape of its own, so colour is never the only sign.

| State | `line` (ring, badge, edge) | `ground` | `ink` | Shape |
| --- | --- | --- | --- | --- |
| Needs | theme `warning` | warning ground `#36260f` / `#fdeed2` | amber tile ink | dot |
| Stuck | theme `danger` | danger fill `#322027` / `#f5e6ea` | theme `danger` | triangle |
| Ready | theme `success` | `status_pill_background` | green tile ink | tick |
| Working | `accent.violet_light` | `chat.thinking_pill` | violet tile ink | open ring, turning |
| Idle | control border (theme `input`) | theme `button` | theme `muted_foreground` | dash |

The two grounds written out above are new with the Cockpit and live only in
`tokens.rs`. Every ink is at 4.5:1 or better on its ground, and every line at 3:1 or
better on the page, in both themes (`design/cockpit_tests.rs`).

| Piece | Call | Drawing |
| --- | --- | --- |
| Program mark | `design::avatar(id, engine, AvatarSize)`, then `.standing(..)`, `.on(Surface)`, `.turning(bool)` | 84-101, 155-158, 541-548, 777-783 |
| State shape | `design::state_mark(standing)` | 106-110 |
| Tone pill | `design::tone_pill(id, standing, label, count, cx)`; to press: `tone_pill_button` | 105, 143-145, 785, 790-793 |
| Key cap | `design::key_cap(key, KeyOn::{Button, Primary, Bar}, cx)` | 120-122, 370 |
| Round plain button | `design::round_fill_button(id, icon, size, name, cx)` | 191-192 |
| Card button | `design::card_button(id, label, key, cx)`; **Deny**: `danger_words_button`; **Stop**: `stop_button` | 112-122, 840-857, 872 |
| Message pill | `design::message_pill(id, focused, cx)` with `message_chip` and `send_button`; where a press without words still says something: `send_button_pressable` | 287-298, 920-924 |
| Status line | `design::status_line(id, LineKind, lead, rest, cx)`; one that asks, over a message box: `status_line_asking(.., one_line, cx)`, whose words keep a readable width so its buttons go under them in a narrow pane, or stay on one cut line in a short window | 232-237, 903-907 |
| Round tinted mark | `design::round_mark(RoundMark::{Done, Problem, Held, Quiet}, size, cx)` | 232-237, 262 |

- **Program mark.** The letters come from the session's engine id through
  `sovra_core::code::cockpit::monogram` (`Seat::engine`; `None` is Sovra): Cl, Cx, Gk, Oc,
  Ag, S, and the first two letters of an engine Sovra has no letters for. Never read them
  from a name on screen. `design::program_tone` gives the tile: amber, neutral, sky, teal,
  pink, violet (`tiles.categories[3]`, `tiles.neutral`, `[1]`, `[5]`, `[4]`, `[0]`).
  Without `.standing` it is the letters alone (the drawing's `miniAv`). With it, the ring
  is whole for Needs and Ready, dashed for Stuck, one arc over a faint track for Working
  and dotted for Idle, and Needs, Stuck and Ready get the solid 16 badge (dot,
  exclamation mark in a rounded square, tick) with a halo in the colour of `.on(..)`.
  Sizes: `AvatarSize::Line` 20, `Reply` 28 (`chat.avatar`), `Seat` 34, `Calm` 40, `Front`
  52. A ring's pattern begins at three o'clock, as the drawing's does. The arc goes
  round only with `.turning(true)`, and stands still under reduced motion.
- **Tone pill.** 24 high, 10 to each side, the state's shape first, 12px medium words,
  a count in bold.
- **Key cap.** 17 high and at least 17 wide, radius 5, 10.5px semibold. It is not part
  of a button's accessible name.
- **Card button.** A `design::button` with the key that does the same at its end:
  `KeyOn::Primary` in the filled one, `KeyOn::Button` in a plain one. Only a key that is
  bound is shown (A, D, 1 to 9, S, B). `danger_words_button` is the plain ground with
  its words in the theme's `danger`; `stop_button` is solid `chat.stop_background` with
  white words. The card itself is the matte surface with a radius of 14
  (`radius.input`), no outline, and the state's `line` as its own start edge
  (`cockpit.edge`); inside it has 12 above and below (`cockpit.inset`), 16 at the start,
  14 at the end (`cockpit.card_pad_end`) and 9 between its rows (`cockpit.card_gap`).
- **Message pill.** Glass, at least 52 high, radius 26 (`chat.composer_radius`), the
  violet edge and glow with `focused`. The chip is 32 high, at most 300 wide and has 11
  to each side (`chat.message_padding`):
  `ChipKind::To` on the plain button ground, `New` with a plus on the chosen ground,
  `Answer` in the Needs tone, `Problem` in the Stuck tone. The send button is the round
  36 arrow (`chat.send_size`), solid when `ready`; before that it is the quiet arrow on
  the plain button ground and cannot be pressed.
- **Status line.** `lead` in the text colour at medium weight, `rest` in the secondary
  colour, 13px, on the subtle ground with a radius of 10. `LineKind::Held` has a clock
  on the violet tint and a dashed edge; `Done` a tick on the green tile
  (`tiles.categories[2]`); `Problem` an exclamation mark on the red tint;
  `About(standing)` that state's shape and a 3-wide start edge in its colour, which
  stands in place of the hairline on that side. Buttons are added as children and stand
  at the end.

The conversation (239-285, 875-901) is drawn from these in
`code_view/cockpit/talk_rows.rs`: a reply under `AvatarSize::Reply` with a `Fine` caption
over `TextRole::Reply` words; the person's message in the chat's own bubble
(`chat.user_bubble`, radii 20/20/6/20) capped at `cockpit.bubble_width`; steps and notes
start at the edge a reply's words start at (`chat.avatar` plus `cockpit.inset`), steps
beside a 2-wide rail; another session is one `cockpit.talk_row` (28) line with
`AvatarSize::Line`; the fold of a run of steps is `cockpit.fold_height` (26); a choice
of the Everyone / Only switch is `cockpit.switch_height` (22) on the chosen button
ground. Rows are `cockpit.gap_small` apart.

The page's frame (138-139, 176-177, 232, 287-288, 351-352, 368-370) is
`code_view/cockpit/page.rs`. Every band of what is read (the band of the session in
front, the card, the status lines, the conversation, the row over the box and the
message pill) is one column capped at `cockpit.column_width` (860) and
`cockpit.gutter` (28) in from both sides; a Compact page keeps `space.medium` at its
sides instead. The band has `cockpit.band_pad` (14) above and below and a hairline
under it; blocks are `cockpit.gap` (10) apart; nothing is drawn between the
conversation and the pill, which has 8 above and 14 below. The pill is at the foot of
the column, and the line that starts a session is the same pill at the foot of the
calm screen (`ChipKind::New`). In the pill the words and the arrow are one group with a
basis of `cockpit.seat_min_width`: where the pill has no room for that beside the chip
(a narrow page, double text size) the group goes under the chip. The bar of keys is
one `KeyOn::Bar` cap per key, `cockpit.band_pad` between hints and `cockpit.gap_small`
inside one and above and below, which with a cap's height is the drawing's 28; the
count of sessions stands at its far end.

Type, with the drawn size each role stands for:

| Drawn | Role | Used for |
| --- | --- | --- |
| 10.5 | inside `key_cap` | key caps |
| 11.5 | `TextRole::Fine` | a seat's second and third line, captions, times, the key bar |
| 12 | `TextRole::Caption` | pills, headings of the rail, labels of the band |
| 12.5 | `TextRole::Small` | a seat's name, card labels, chips, one-line rows, steps |
| 13 | `TextRole::Note` | why Sovra asks, status lines, file paths, checks |
| 13.5 | `TextRole::Detail` | the goal, buttons, a choice |
| 14 / 14.5 | `TextRole::Body` | the card's line, the person's own message, the message box |
| 15 | `TextRole::Reply` | what a session said |
| 18 | `TextRole::Title` | the name of the session in front |
| 28 | `TextRole::PageTitle` | the calm screen's heading |

Grounds, which are three levels of one page (lines 17, 39): the title row, the presence
bar and the key bar stand on `Surface::Chrome` (the drawing's `--side`), the page on
`Surface::Canvas`, the rail and the status lines on `tokens.subtle`, and the card on
`tokens.matte` (`--surface`). `Surface::ground(cx)` gives a surface's colour to something
that has to take it, such as the halo of a badge.

Sizes in `tokens.cockpit`, in the drawing's pixels:

| Token | Value | Drawing |
| --- | --- | --- |
| `column_width`, `gutter` | 860, 28 | 176-177, 232, 241-242, 279, 287-288, 351-352 |
| `band_pad` | 14 | 176, 178, 368 |
| `title_height`, `presence_height` | 40, 82 | 139, 153 |
| `seat_min_width` | 192 | 155 |
| `ring`, `ring_calm`, `ring_front`, `avatar_small` | 34, 40, 52, 20 | 788, 1013, 958, 890 |
| `rail_width`, `rail_pad` | 392, 18 | 306, 308, 353 |
| `calm_name_width` | 210 | 359 |
| `calm_mark`, `calm_sign` | 56, 26 | 354, 1009 |
| `bubble_width` | 560 | 257 |
| `pill_height`, `mark` | 24, 8 | 105-106 |
| `chip_height`, `chip_max_width`, `box_min_height` | 32, 300, 52 | 288, 290 |
| `line_mark`, `dismiss`, `turn_button` | 18, 26, 30 | 234, 191, 905 |
| `key_cap`, `key_radius` | 17, 5 | 120 |
| `edge` | 3 | 194, 237 |
| `gap`, `gap_small` | 10, 5 | 180, 195, 232, 241, 369 |
| `inset`, `inset_row`, `inset_seat` | 12, 7, 9 | 194, 201, 251, 311, 155 |
| `chip_radius`, `line_radius`, `row_radius` | 7, 10, 12 | 129, 183, 155, 232, 201, 359 |
| `idle_opacity` | 0.72 | 163 |

Values the drawing shares with the rest of Sovra keep their existing names: radius 14
is `radius.input`, 20 is `radius.card` and the bubble's `chat.user_bubble_radius`, 26
is `chat.composer_radius`, 8 is `radius.small`; heights 28 and 36 are
`layout.compact_control_height` and `layout.control_height`; the badge's 16 is
`layout.badge_size`. Do not add a second name for a value in this table.


## Chat pieces

Every conversation in Sovra is drawn from one kit, `crates/sovra-ui/src/design/chat.rs`,
after the same drawing as the Cockpit (`c-conductor-chat.html`; the line numbers are that
file's): the main chat, the open session in Code, the Sessions panes, People, groups, and
the small boxes that ask something. A page composes these and sets no chat size, radius
or colour of its own. The kit adds no second token set: it reads `cockpit.*` and `chat.*`.
The pieces are checked in `design/chat_tests.rs` at 100% and 200% text, in a 640×420 and
a 2560-wide window, in both themes.

**Column and type.** `design::chat_measures(cx)` gives the widths: `frame` 860
(`cockpit.column_width`), `gutter` 28, `prose` 736 (`chat.column_width`), `bubble` 560,
`indent` 40 (the 28 mark and the 12 after it) and `row_gap` 5. `chat_gutters(cx)` holds a
centred `chat_frame(cx)`; rows, bubbles, cards, tables, code and the message box take the
frame, and only the paragraphs of a reply are narrowed with `chat_prose(cx)`. The ramp is
`TextRole::Fine` 11.5 for captions, times and hints; `Small` 12.5 for steps, events,
one-line rows and chips; `Note` 13 for why-lines and opened reasoning; `Detail` 13.5 for
buttons and choice labels; `Body` 14 for the bubble and card lines; `Reply` 15 / 1.6 for
what a helper says. `chat_markdown_style(cx)` is the Markdown of a reply (headings 17.25,
16, 15); `markdown_style` and `TextRole::Reading` (16 / 1.7) stay for the pages that are
not a conversation.

| Piece | Call | Drawing |
| --- | --- | --- |
| Reply | `reply_row(mark, caption, body, cx)`; later parts of a turn: `reply_row_continued(body, cx)`; a pane under about 480: `reply_row_compact(mark20, caption, body, cx)` | 251-255, 260 |
| Round mark | a program: `avatar(id, engine, AvatarSize::Reply)`; Sovra: `logo_mark(id, size, ring, cx)`; a team helper: `emoji_mark(id, emoji, size, name, cx)` | 84-101 |
| Caption | `caption(id, lead, rest, cx)`; from parts: `caption_line(cx)` with `caption_lead` and `caption_rest` | 253-254 |
| Own message | `own_bubble(id, body)`, then `.caption(..)`, `.under(..)`, `.beside(..)`, `.waiting(bool)`, `.share(f32)` | 256-259 |
| Action row | `action_row(cx)` | — |
| Steps | `steps_rail(rows, cx)` with `steps_header(id, open, title, tail, mark, cx)` (`steps_header_live` shimmers its title while the work goes on) and `step_row(key, words, result, bad, cx)`; the rail alone: `rail(rows, cx)` | 263-272 |
| Event | `event_row(id, RoundMark, words, cx)` | 261-262 |
| One-line row | `compact_row(id, mark, name, text, end, cx)`; where there is nothing to press and nothing may be cut: `compact_line(id, mark, name, text, end, cx)` | 244-250 |
| Card that asks | `ask_card(id, standing, cx)` with `ask_label`, `ask_why` and `choice_row(id, label, detail, cx)` | 194-206 |
| Message box | `message_pill_growing(id, focused, cx)` with `pill_slot`, `pill_chip_slot`, `pill_field`; the chip to press: `message_chip_button(id, kind, lead, name, chosen, cx)` | 288-297 |
| Menu from the box | `menu_panel(id, cx)` with `menu_panel_row(id, cx)` | 298-301 |
| Text edge | `chat_inset(content, cx)` | 261 |

- **Reply.** No bubble. The 28 round mark stands under the caption's line, beside the
  first line of the words, with 12 (`cockpit.inset`) between them and 5 above and below the
  row. Sovra's own replies keep the logo in the round mark (`logo_mark`; with `ring` it
  makes way for the thin ring of a reply being written); programs in Code use their
  letters; team helpers keep their emoji in the same round shape.
- **Caption.** `lead` ("name · model") in semibold in the secondary colour, then `rest`
  ("place · time") muted, 11.5, on one line that is cut at its end, 2 over the words. It
  reads as the whole line with the role `Caption`, never `Note`: a paired phone reads the
  notes of a Code conversation as lines of it (and as the note of the step before them),
  and skips a caption. A time is part of it only where the data has one.
- **Own message.** At the far side, at most 560 wide and never wider than its pane, on
  `chat.user_bubble` with radii 20/20/6/20, 9 above and below and 15 to each side, 14 / 1.5
  words that wrap. No avatar. `.under` holds the `action_row` (copy, share, read aloud),
  `.beside` the buttons Code keeps before the bubble, `.waiting(true)` draws a message that
  is not sent yet with no fill and a dashed `cockpit.control_edge`; say so in its caption.
- **Steps.** A 2-wide rail in the border colour at the text edge, the rows 14 further in.
  The header is one line of at least 26: chevron, title in medium weight, and while folded
  "· last: …" cut at the end. A clean finished run folds to it; a run that failed or was
  stopped gets a 16 `round_mark` before its title and keeps its status as a wrapping line;
  a live run stays open. A step has a 44-wide muted key column, words that wrap and a
  result that is muted, or in the danger colour and in words when it is bad.
- **Event.** A 16 round mark and 12.5 secondary words, at least 24 high, at the text edge.
  The green tick is only for something that worked; `RoundMark::Quiet` is the neutral dot
  and `Problem` the exclamation mark with danger words.
- **One-line row.** 28 high, radius 8, the 20 mark, a medium-weight name, text cut at the
  end and an 11.5 end word. Only for lists of helpers or sessions: a question and words
  that go out always wrap in full.
- **Card that asks.** Matte, radius 14, no outline or shadow, the state's `line` as a
  3-wide start edge; 12 above and below, 16 at the start, 14 at the end, 9 between rows.
  The label is 12.5 semibold in the state's `ink`, the why-line 13 secondary. A choice is
  the button ground with a radius of 12 and 10/12 inside, 13.5 semibold over 12.5.
- **Message box.** The glass pill of the Cockpit, 52 high with one line and growing with
  the words; the chip and the buttons stay on the last line. The chip is inside at the
  start; at a compact pane, 200% text or a short window the page puts it above the pill.
  `send_button` turns solid with words and cannot be pressed before; `send_button_pressable`
  looks the same and can.

What a reply did stands under its caption on one rail, in this order: its reasoning
("Thought for 8s"), then its work log ("Took 11 steps · 42s · last: …"). Both fold to one
line and open in place (`chat_view::render_thinking`, `work_log::block`, joined by
`work_log::on_rail`). The rules the main chat keeps:

- **A live run is open**, and its title says so ("6 steps so far", "3 helpers working side
  by side"). A run in which every step worked folds to the one line, with no mark. A run
  that failed or was stopped keeps a round mark before its title and its status as a
  wrapping line under it, without a press.
- **Opened steps are read whole.** A step's words wrap, and how it ended stands beside
  them ("· 2.0s", "· Didn't work" in the danger colour with its own icon). Helpers are
  lines under each other (`compact_line`): the state's sign, the name, the state's word,
  then what it was asked, what it does and its step count.
- **Reasoning is read at 13** (`TextRole::Note`), a size over the 12.5 of the steps, in its
  own box of at most `chat.thinking_max_height` that stays on the newest thought.
- **Waiting is a plain line**, not a pill: "Sovra is thinking… · 12s" and "Writing… · 12s"
  in 12.5, on no ground and never in italics.
- **Only what asks is boxed.** A command waiting for an answer, a command that runs, the
  apps a message needs and a connection to set up are `ask_card`s with their state as the
  edge. Deep research, the team board, build progress and **What Sovra checked** stand on
  the rail with no frame; a saved artifact, a run of a workflow and "Writing code" are
  `event_row`s. A tick stands only on what worked: a saved artifact has one, the line
  about a workflow's run has the plain dot, because the line does not keep how the run
  ended.
- **A command that is over is one line** ("Ran `npm test` · Done in 4.2s") that opens the
  command, its output and the copy buttons again. One that failed is open with its mark.
  A command that waits for an answer is never cut.

A reply and the person's message in a page:

```rust
let says = TextView::markdown(("reply", key), text).style(design::chat_markdown_style(cx));
let reply = design::reply_row(
    design::avatar(("mark", key), engine, design::AvatarSize::Reply),
    design::caption(("caption", key), "Claude · Opus", "checkout · 2 min ago", cx),
    design::chat_prose(cx).child(says),
    cx,
);
let yours = design::own_bubble(("bubble", key), words)
    .caption(design::caption(("you", key), "", "You to #1 checkout", cx))
    .under(design::action_row(cx).justify_end().child(copy));
design::chat_gutters(cx).child(design::chat_frame(cx).child(reply).child(yours))
```

The smaller boxes are the same pieces inside the column their page already has (Groups
768, the People pane, a Training card), so they add no frame or gutters of their own:

- **People** (`knowledge_view/people.rs`): `message_pill_growing` with a `message_chip`
  ("To" and the name, with the number when there are several; a `Problem` chip while
  WhatsApp is not connected), the text area, and `send_button_pressable`, because a press
  on an empty box says "Write a message first." The press prepares a review and sends
  nothing, so the arrow keeps its name and a tooltip that says so. What was done is an
  `event_row` with the tick and **Undo**; words kept from a joined card are a waiting
  `own_bubble`.
- **Group note** (`groups_view/feed.rs`): `message_pill` whose chip is a
  `message_chip_button` for the audience, which opens a `menu_panel` under the box, then
  the field, a round paperclip and `send_button`. It stays at the top of the feed.
- **Ask group** (`groups_view/ai_settings.rs`): `message_pill` with a "To" chip; the
  question is an `own_bubble` and each answer a `reply_row` with Sovra's mark and a
  caption of who, which computer and when it was saved. Answers and the log of what was
  asked of this computer always wrap in full.
- **Training talk** (`training_view/tune.rs`): `own_bubble` and `reply_row` (the compact
  row in a narrow card) for the turns and the comparison, and `message_pill` with a "To"
  chip, whose arrow becomes a round Stop while a reply is written.

In each of them the chip stands above the pill when its pane is `WidthClass::Compact`.

The cards and answer boxes that stand in a conversation are drawn from the same pieces:

- **A workflow's question** (`workflow_panel/questions.rs`): in a chat it is a `reply_row`
  with the workflow's round mark, a caption of its name in semibold then "asks you",
  "needs you" or "test run", and its words at 15 / 1.6. The caption wraps, so a long name
  is never cut. In the Workflow pane the same caption stands in the card, and a tight
  pane has neither mark nor caption. Answers are pills on the plain button ground, all
  the same weight; a field for your own words is a bordered field on the canvas ground
  (radius 10, at least 36 high) with the round `send_button_pressable` beside it. "Sovra
  does exactly this" is an `ask_card` with the needs edge whose values always wrap in
  full. The line about the last question is an `event_row`: a tick for an answer that
  was given, the plain dot for a question that only went away.
- **The plan of a workflow** (`workflow_plan_card.rs`) and **the form before a screen**
  (`screen_questions.rs`) are `ask_card`s, with the needs edge while they wait and a quiet
  one afterwards. The form's choices are `choice_row`s, two side by side where the card
  has room for both and one under the other where it has not; a chosen one has a tick
  and a deeper ground.
- **The review of an outgoing message** (`message_review.rs`): an `ask_card` whose edge
  follows the delivery (needs while it waits, stuck when it expired or failed, ready once
  sent), the channel as its `ask_label`, the recipient and the exact words in full at 14
  with the words on a `rail`, and **Send** and **Cancel** of equal weight with **Cancel**
  at the far end.
- **A project brief and the first step** (`project_prep.rs`, `chat_view::render_first_step`):
  what goes on by itself is a `status_line`; what asks is an `ask_card`, and each folder
  to choose from is a `choice_row` with its whole path.
- **A message that was typed and not sent** (`unsent.rs`, in Chat and in Code): a held
  `status_line_asking` over the box, with **Keep my message** and **Replace it** at its
  end. It is announced as one sentence.
- **The menu under `/` and `@`** (`skill_menu.rs`, `workflow_shortcuts::menu_line`): a
  `menu_panel` of `menu_panel_row`s, with `/name` in the muted colour at the end of the row.
- **Shared with a group** (`chat_share.rs`): an `event_row` with the tick.
- **The Sessions panes** (`code_view/panes.rs`, through the thin wrappers in
  `code_view/talk_rows.rs`): a reply is a `reply_row` with the program's 28 `avatar` in
  a single pane and in the open pane of a folded page, and a `reply_row_compact` with the
  20 one in the caption's line where panes stand side by side, so a 400-wide pane loses
  no width to a hanging mark; the mark and caption ("#1 Claude · Sonnet · title") are on
  the first of a run of replies. The person's own words are an `own_bubble` at 85% of the
  pane at most; queued messages are `waiting` bubbles at the end. Steps that are over are
  folded by `sovra_core::code::cockpit::talk::fold` into a `steps_header` on a `rail`
  that opens in place (a run with a failed step keeps a `RoundMark::Problem`); a running
  or waiting step is a `step_row` of its own. Notes are `event_row`s with the quiet dot,
  or the problem mark. A single pane is `cockpit.column_width` wide with prose in
  `chat_prose`; the multi-column grid keeps `layout.content_min_width`. The folded row
  is a `compact_row`; the pane's box, the new-session box, the private session's box
  and the box of **Message several sessions** are `message_pill_growing` with a
  `message_chip` and (but for the last, whose **Send** ends its form) the round
  `send_button`, wrapping the words under the chip where there is no room beside it.
- **A private session** (`code_view/session_list/detail.rs`): "You" is an `own_bubble`,
  "Activity" a `step_row` on the rail, anything else a `reply_row` under the program's
  mark (`sovra_core::code::cockpit::bands::provider_engine` gives its letters), in the
  860 frame with its gutters when the team list is not beside it.
- **The open session in Code** (`code_view.rs`, `code_view/transcript.rs`): the strip,
  the session's name, the conversation and the message box share one `chat_frame` in
  `chat_gutters`; the name has no line under it and the box stands on the page, with no
  band. The first reply of a request is a `reply_row` under the program's `avatar` (the
  `logo_mark` for Sovra's own helper) and a `caption` "#1 Claude · Sonnet · folder"; the
  later replies of that request are `reply_row_continued`. The model is said only on the
  newest request's replies, because it is the session's current one, and no time is
  shown: a Code entry has none. Read aloud stands at the caption's end, **Save** in an
  `action_row` under the words, thinking between the two on its violet rule at 12.5 in
  a room of at most `chat.thinking_max_height`; the words are in `chat_prose`. A request
  is an `own_bubble` under "You to #1 folder" with read aloud, fork and go back `beside`
  it. Every step is a `step_row` on a `steps_rail` of its own, and a 5-high joint drawn
  out of the lower row closes the rail over the room between two rows, so each entry
  stays one row of `code_view/rows.rs`; past requests are not folded, because a paired
  phone reads every step. A step that asks is an `ask_card` with the needs edge. Notes
  and the line about what a turn changed are `event_row`s (quiet dot, problem mark, or
  the tick for what was changed); what the helper is doing and its plan start at the
  same edge on the quiet ground with a radius of 10. Rows are `chat_measures().row_gap`
  apart and a message keeps its own 5 above and below inside its row, so the height
  kept for a row that is put away holds them. The box rests as a
  `message_pill_growing` (a 32 round attach button, the mode as a `message_chip_button`,
  the words, what does the work, 32 round undo and redo, the `send_button` or Stop) and
  is two rows, the words over the buttons, once the draft has a line break, something
  is attached, a list is open, it was dragged taller, or its pane is narrower than
  about 640 (`CodeView::rests_now`). The goal is one 12.5 line over it, a queued message
  a `waiting` `own_bubble` that says when it goes in, and the lists of commands, files
  and modes are `menu_panel`s in the flow over the words. The goal and the queued
  messages stand in a `chat_frame` of their own over the box's, which keeps its height;
  the box's frame gives way only down to one line of words over the buttons (or the
  pill), so in a short pane the composer scrolls to **Send** and never cuts it.

## Workflow picture

`workflow_panel::BoardView` (`workflow_panel/board.rs`) draws a workflow as cards one under the
other, joined by a line with a **+** on it. There is one picture of a workflow and no other view of
it: a step is opened, filled in, added, moved and watched in the same place. The Workflow pane owns
the board (see [The Workflow pane](#the-workflow-pane)).

What is on it is decided in the core. `sovra_core::workflows::board` turns a definition into a
`Board`: cards with their kind, a short title and one plain line, the places a step can come to, and
the two paths under a card. It has no sizes and no positions. The view lays it out with ordinary
flex elements and reports what a person did as `BoardEvent`s. It never changes a workflow itself.

Its sizes and colours are `tokens.board` (`design/workflow.rs`). Everything else comes from the
theme and the shared tokens.

- **One answer to "can this be changed?".** `BoardView::may_change` is asked by everything that is
  drawn and by everything that is pressed. A **+** is there and works, or it is not there and the
  line under the name says why. The board can be changed while a card is open, while the helper
  writes and while the workflow runs. It cannot be changed while an older run, or a change that
  waits for **Keep** or **Undo**, is on it.
- **A + is easier to press than it looks.** It is 1.5rem to look at and 2.75rem to press
  (`plus`, `plus_hit`). Pressing it clears whatever was open or marked, opens the step list there
  and stays filled in. Pressing it again closes the list.
- **A sign on purple is white, whatever is done with it.** The **+**, **Run** beside a workflow in the
  list and the arrow down long words are quiet until they are pointed at. Under the mouse they fill
  with `accent_fill` and while they are pressed with `accent_deep`, and the sign is `action_ink` on
  both. A round button like that is a `design::filling_button`, and the sign in anything else that
  fills is a `design::sign`. An `Icon` does not do: it takes its colour while the window is laid out,
  and what lies under the mouse is only known when it is painted. Purple words, and a purple sign on
  `accent_soft`, are `theme.link`. `accent` is for lines and rings.
- **A double click is one press.** What opens something and what lies where that opens takes only
  the first press of a double click (`parts::pressed_once`), and a press outside of a popup closes it
  only when it is a first one too. Without that a double click opens and closes at once, and it looks
  as if nothing happened.
- **A colour for each kind, and never colour alone.** `tokens.board.kinds` has a tone for what talks,
  asks a person, asks the AI, works with files, uses an app, chooses a path, starts it and stops it.
  `workflow_panel/look.rs` is the one place that gives a kind its icon and its tone, for the board,
  the step list, the chat and the Workflows page. An app has a tile with its first letter: Sovra
  ships no logos of others. The words on a card always say what its colour says.
- **A value from an earlier step is a chip** in the tone of that step's kind, with its name in plain
  words.
- **What is left to fill in is said on the card** in amber words, and the card can be opened there.
- **Two paths** stand side by side where each has room for a card, and one under the other with a line
  down the side where not. Every fork decides that for the room it has itself. The first card after
  both starts where they meet.
- **A card opens in place** and has its fields in it, at most `card_open_width` wide. Everything
  that is seldom needed is under **More**.
- **A run is on the same cards.** A card that is being done has a ring in the accent colour, one
  that waits for the person an amber one and the words "Your turn", and one that is done a tick. A
  path that was not taken fades to `faded`. What a step gave is written on its card. It
  comes from `sovra_core::workflows::readable_answer`, which makes a table, a few named lines or a
  sentence of it. The raw answer of an app is under **Details** only, in a box with the app's name.
- **One stop for the Tab key.** The arrow keys go from card to card and left and right into a path.
  Enter opens a card, **A** adds after it, **M** moves it (arrow keys choose the place, Enter puts it
  there), Delete takes it away and Escape ends one thing at a time. The card the keyboard is on is
  told to a screen reader as the one that has it (`aria_active_descendant`), and it is brought into
  sight.
- **A card is carried by its first line.** After `drag_slop` it follows the pointer, the places it can
  go to show, and the nearest one is lit. Escape puts it back. What cannot take it is not offered.
  An open card has **Move up** and **Move down** under **More** as well.
- **Taking a card away asks nothing.** A line at the foot says what went, with **Undo**.
- **Only the rows in sight are built.** The board is a GPUI `list` with a row for each card of the
  first level, so the largest workflow (200 steps) scrolls freely. A row that has to come into sight
  is asked for with `BoardView::show_step`.
- **Nothing on the board moves by itself.** The ring of a card that is being done is still, so there is
  nothing for `cx.reduce_motion()` to stop.

`tests/styling/workflow_board.rs` checks this at the minimum window, beside the chat, in a 2560px
window and at 200% text: the **+** with the events a mouse makes in every state a board can be in, a
double click, the keyboard alone, carrying a card, every card in both themes, and 200 steps. The
contrast of every tone is checked beside the tokens, and `tests/styling/workflow_signs.rs` reads the
colours that were painted: every round sign keeps 4.5:1 at rest, under the mouse, while it is pressed,
with the keyboard on it and while its list is open. `workflow_panel/redraws.rs` counts how often
anything is built.

### The step list and an open card

`workflow_panel::StepEditor` is what is in the list at a **+** and in an open card. The board draws it
where it belongs. It is given the workflow, reports what a person did as `StepEditorEvent`s carrying
checked edits, and changes nothing itself.

- **The step list is a popup at the + that was pressed** (`design::popup`). It is
  over the + or under it, whichever has room, and always wholly inside the pane. It starts with a
  search field, has Sovra's own steps in groups, then the connected apps with what each can do, and
  ends with **Ask Sovra to add …** and **Connect an app**. What an app may not do stays in the list
  with the reason and the way to allow it.
- **What an app says is never said by Sovra.** The name of an app and what it calls the things it
  does are cut and cleaned in one place (`connected_app_name`, `connected_tool_words`). What it says
  about them stands in quotes that nothing in it can end (`apps::quoted`).
- **Typing saves.** A text box saves a moment after the last key, on Enter and when it is left. Words
  that cannot be saved stay in the box, with the reason under it.
- **Close drops nothing without asking.** Closing a card saves what is in its boxes first. Text that
  cannot be saved is asked about once, naming the box and its step: **Keep editing** or **Leave it**.
  The pane's own **Close** goes the same way (`StepEditor::request_leave`). Text in a workflow another
  one takes the place of is set aside and is there again when that workflow is shown again
  (`set_aside`, `take_up`).
- **Each change is answered in turn.** The desk answers changes in the order they were sent, and the
  editor keeps them in that order with the field each was made in. The pane says which event answers
  one (`change_made`, `show_refusal`), and gives it a change by Sovra's helper or by Undo as news
  (`set_workflow`), so neither is taken for the other. The next change is built on the workflow with
  the changes before it already made, because a question, an **If** and a **Wait** are replaced whole.
- **What is typed wins over what arrives.** A box a person has typed in keeps their words when the
  workflow changes under it, and the line under it says what it holds now.
- **A folder is chosen, not typed.** **Choose a folder…** asks the pane for the computer's own folder
  window (`StepEditorEvent::PickFolder`). Only when that window cannot open, or the press came from a
  paired phone, does the editor show a box to type the whole location in
  (`StepEditor::folder_window_failed`). Either way the pane asks the desk where the folder really is
  (`DeskCommand::ResolveFolder`) and gives the step that location.

`tests/styling/workflow_step_editor.rs` checks every kind of step and every field at the minimum
window, a 2560px window and 200% text, that each field reports the exact edit a person meant, and
that nothing typed is lost. `workflow_filling_in.rs` checks the file and folder windows, a press from a
phone, a save that fails, a change by the helper meanwhile, and putting a workflow away with words that
are not saved.

### The Workflow pane

`workflow_panel/pane.rs` is the pane a workflow opens in, beside the chat. It reads the open workflow
from the desk's state (`WorkspaceState.workflow_desk`) and keeps no copy of it: what a person does is
sent as a desk command, and the pane draws again from the event that answers.

Opened from the Workflows page, a workflow has the chat it was built in or last run from beside it.
Named in a chat, it opens beside that chat. Like a screen, it shows only for the chat it was opened
beside.

- **From top to bottom:** the header, a question that waits, what has to be said now, the board, and the
  bar for a change that waits. A question, and what is said under it, take at most six tenths of the
  height each. In a pane with hardly room for one step they may take the room of the board.
- **What decides something is always in sight.** The answers of a question in the pane, **Keep** and
  **Undo**, **Make it live** and the answers under **Run** stay at the bottom, and the words over them
  scroll (`parts::over_buttons`, `pane/to_read.rs`). While some of the words were never on screen, a
  round arrow lies over their end and leads down them, and the button that says yes rests. The one that
  says no never does. The pane shows one question at a time, with a way to the next. In a chat a
  question is one line of it, and scrolls with it.
- **Said once where there is little room.** In a pane that is low and narrow (`WorkflowPane::is_tight`)
  a question has neither the workflow's name nor its time to answer: the header right above it says
  both ("Until tomorrow at 9:01").
- **One main button.** **Run** is **Stop** while a run goes. A workflow that starts by itself has a
  switch beside it, and no other workflow does. Everything else is under ⋯: Undo, Redo, a test run,
  past runs, earlier versions, what it is allowed to do, a copy and Delete. In a pane under 22rem the
  buttons beside the name are signs alone (`beside_the_name`), so the header stays one row.
- **A question is the last line of the chat its run talks in** (`Row::Questions`), right under what was
  said last. In the pane it stands only where the pane covers that chat. What the person answered is
  drawn as their own bubble at the right. It stays a line of the workflow, which
  `sovra_core::workflow_chat::own_answer_in` reads the answer out of, and no AI is sent it as a message.
  An answer that is handed to an app has a line right above the answers that says which
  (`QuestionRow.answer_goes_to`).
- **One line says how it stands** (`pane/status.rs`): what needs the person, then a run that goes, then
  what is left to fill in, then how the last run ended and when, then the next start, then "Ready". Where
  the line is about something to do, it is a button that leads there.
- **What is new is asked once, under the button.** Run, the switch and **Make it live** show the
  sentences of `NewToAgree` in a small dialog at the button. A yes counts for what was read: the press
  sends the hash of the workflow the dialog was opened with, and when it is another by then nothing is
  sent and a line says to look again.
- **Sheets open inside the pane.** Past runs, earlier versions, what it is allowed to do and Delete take
  the place of the board. Each has a heading and **Close**, takes the keyboard when it opens, and closes
  with Escape, which hands the keyboard back to the pane. Delete asks twice, and **Keep it** stands
  where **Delete** was.
- **A change by Sovra's helper is on the board** with the word "New" or "Changed". One that lets the
  workflow do more waits for **Keep** or **Undo** in a bar that says what more. Any other is
  made at once, and a line at the foot says so, with **Undo**.
- **Reasons are sentences, in view.** A change the editor asked for is refused beside the field it was
  made in. Any other refusal is said over the board. Each is announced and stays until the next change.
- **A workflow's own words are never drawn as they are.** Names, questions, messages and choices may be
  written by a model or come in a shared file. `sovra_core::shown_words::visible` writes a line break as ↵ and a character
  that does not show as "[hidden character]". The helpers that draw a line (`parts::words`, `said`,
  `signed`, `tag`) go through it. Anything drawn another way calls `parts::shown`. The box of a question
  and an answer of several lines on a card are the only places with real lines (`visible_lines`): they
  have an edge beside every line, and tell who only hears them how many there are. A sheet is drawn from the fields of what it shows, never by
  splitting text.
- **Reading widths are capped.** Sheets, questions and bars keep to `layout.reading_width` in a pane made
  full size on a large monitor.

`tests/styling/workflow_building.rs`, `workflow_running.rs`, `workflow_runs.rs`, `workflow_watch.rs` and
`workflow_questions.rs` check the pane at the minimum window, a 2560px window and 200% text in both
themes: nothing runs past its sides, no two header controls overlap, Tab reaches every control, and each
press sends exactly the command it stands for.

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
| Pane order | What is open beside a list in Knowledge takes the list's place when that pane is below Expanded; the model detail pane undocks when the models pane itself is below Expanded. Below Expanded, the sidebar becomes an icon rail with an overlay. The user's explicit collapse still wins. | [Apple HIG: Sidebars](https://developer.apple.com/design/human-interface-guidelines/sidebars), [Material canonical layouts](https://developer.android.com/develop/ui/compose/layouts/adaptive/canonical-layouts), [Windows responsive techniques](https://learn.microsoft.com/en-us/windows/apps/design/layout/responsive-design) |
| Large monitors | A conversation is one centred frame of 53.75rem (`design::chat_frame`, 860) with 1.75rem gutters; inside it the paragraphs of a reply are capped at `chat.column_width` (46rem, ≈80 characters of reading text). Forms use `reading_width` (48rem), card pages `page_width` (67.5rem). There are no full-bleed paragraphs. | [WCAG 1.4.8 Visual presentation](https://www.w3.org/WAI/WCAG22/Understanding/visual-presentation.html), [Practical Typography: line length](https://practicaltypography.com/line-length.html) |
| Short windows | The minimum window at 200% text is only 13rem tall, and on macOS and Windows Sovra's own title bar takes another 34px. `design::is_short_window` (under 20rem, read by the shell) reduces the gap above the message box, tightens the message box's own padding, keeps the model chip on one line, and hides the conversation navigation pill's position counter (`{cur} / {total}`), so the conversation keeps room. It also leaves out the keyboard tips below the message box once a conversation shows anything. A message waiting to be sent keeps Send, Cancel and Save on one row in that pane. An empty chat still shows how to get help, and notes about attached files stay. Pages whose lists keep a minimum height (the model catalog's `layout.catalog_min_height`) scroll as a whole rather than letting rows run under the status bar. | [Apple HIG: Accessibility (200% text)](https://developer.apple.com/design/human-interface-guidelines/accessibility) |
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
  over the list tells it with `Covered::probe` how much it takes away. The floating conversation
  navigation controls (**Jump to latest** and the navigation pill) share that bottom overlay
  container and probe it so Tab-focused row controls stay clear.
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
