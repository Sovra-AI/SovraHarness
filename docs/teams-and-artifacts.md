# Teams and artifacts

How a group of helpers answers in chat, and how anything worth keeping is saved
as an artifact.

Two features that work together:

- **Teams:** a group of AI helpers, each with a different speciality, who answer
  together in chat.
- **Artifacts** brings work saved from chats together with project files,
  folders, notes, meetings and local recordings.

Both run inside the single desktop binary, on whichever AI the user picked in Models,
and are designed for someone with no technical experience.

## Ask a team and save work

1. Open **Team**. Each card is a person: an emoji, a name, a job, and one line
   about how they sound. Open a card to switch them on or off, edit them,
   remove a helper you added, or add them to a group. **Put back** returns a
   removed helper until you quit. **Chat with** them opens a new chat for that
   helper alone. **Ask** them puts their `@handle` in the chat you already have. The
   opened card says what they focus on and where they step back. **Ask my team**
   and **Start a group chat** stay on the page. **Start a group chat** needs at
   least two helpers. **Ask my team** opens a new chat and leaves the one you
   were in alone. In the chat box, **New chat with helpers** does the same;
   when helpers are already in this chat that button is **Only Sovra in this
   chat** and stays here. Ask everyone stays off until you turn it on. A new
   team starts with Alex, Morgan, Priya, Jamie, Sam, Robin, Noor, Kai, Scout
   (looks things up on the web), Quinn (prices and trade-offs), and Mara (the
   right words on the right channel). **Add a helper** offers Theo (phones and
   computers), Rosa (habits), Ellis (stories), Dara (bills and forms),
   Engineer, Designer, Sales, Operations, Skeptic, Visionary, Diplomat, and
   Hustler, when that name is not already on the team, plus **Make your own**.
   A team you already saved keeps your edits and anyone you switched off, and
   gains any missing helper from the starting team above.
2. A question can ask one helper or several. The same helper can answer two
   parts at the same time. A stray word does not pull in an extra helper when
   someone else is the stronger match. Turn on **Ask everyone** when you want
   the whole group to answer. **Ask Sovra only** returns to a normal chat.
   Each chat keeps its own helpers. A later round only calls helpers who are
   already in that chat. History names each team chat from its first message
   and can refine the title after the team answers.
3. When several helpers speak, Alex joins. From the second round, Alex stops if
   the next round repeats the last one, adds little, or they are unsure. Watch
   the **Waiting / Working / Done** board. A helper with nothing to add is named
   on their card. If a helper couldn’t answer, their card says so and any
   replies already written stay in the chat. Use **Stop generating** (the square
   in the chat box) to interrupt a run.
4. Choose **Save** on a reply or code block to keep it in Artifacts.

[Deep research](agent-loop.md#deep-research-in-chat) matches built-in helpers to
the questions in your plan. To include active helpers from **Team** other
than the team lead, choose **Edit plan → Research options → Choose helpers**.
Select the helpers you want to use and check their assignments on the plan.
Choose **Let Sovra choose** to return to automatic matching.

Helpers use the model selected in Models. Up to three helpers answer at a time,
then Alex decides whether another round is needed. If the connection drops before
a helper’s model call produces output, Sovra [retries that call](models.md#if-your-internet-drops-during-a-reply)
with the completed work included.
If it still can’t answer, try again or choose a different model in Models. From the second
round, a continue that repeats the previous round, adds little new wording, or
is unsure hands the chat back. A turn stays within three rounds and eight
replies. A helper can pass without showing protocol text. Team replies retain
their authorship; see [team memory](memory-capture-and-recall.md#one-team-turn).

**Artifacts** is a gallery. Each tile is a frame with the first page of the item
in it: the start of a letter, the first rows of a table, what is ticked on a list, or
the steps of a workflow. A web page, picture or diagram says that it opens in your
browser. Under it stand its name, when it was edited, and its project or folder. Press
a tile to open it. The speech bubble in its corner is **Show in chat**.

**Make something new** offers a document, checklist, table, web page, picture, diagram
or program. Pressing one opens Chat with the start of a sentence for you to finish;
nothing is sent until you send it. A message you had not sent stays, and Sovra asks. The
row stands over your things, or under them in a small window, and gives way to a search
or a filter.

Search, the tabs and **Sort and filter** stay on one bar while the gallery scrolls
under it. In a low window or with large text the bar scrolls away with the page.

An open item has one row of buttons on the same bar, over its name: what it is mainly for (such
as **Edit**, **Open in browser** or **Open workflow**), **Copy**, **Show in chat**
and **Save to my computer**. **…** holds **Delete**. Favorites, the folder,
projects, sharing and **OK to train on** are in the details beside the item, or
under it in a small window.

Editing keeps versions. **All artifacts** and **Cancel** ask before
discarding unsaved edits (**Keep editing** or **Discard changes**); a failed
save keeps the draft. Written kinds can be marked **OK to train on**.
Deletion is soft and asks for confirmation. Deleting a workflow is final, so it
first says what goes with it.
See the website section below for browser previews and build requirements.

**Artifacts → Records → Decisions** keeps a company decision as its own record, with
criteria, cited wording, a second person's acceptance and retained versions.
Chat replies also offer **Record a decision**. See [Decision records](decisions.md).

## Organize project work

Open **Artifacts → Library** in the main navigation. Use **All projects** to pick one,
or choose **Recordings**, **Files**, **Notes**, **Meetings** or **Saved work**
to narrow the list. Categories appear when they contain items. Search by name,
text or project. To look inside the files of a folder, use **Ask files** in its project.
Use **Sort and filter** for the order, favorites, folders and document types. It opens
over the page; **Done**, **Escape** or a press outside closes it. The last three apply to saved work. Play audio inline right on the computer (streaming WAV
playback), press **Expand** to open a full-screen viewer (**Escape** or
**Close** returns), or choose **Show in chat** on a recording, saved artifact,
or project document to display it as a type-aware card in chat. On a paired
phone, playing a recording or viewing a file fetches encrypted chunks over the
paired connection and plays or displays it locally on the phone. With tools
enabled, agents can use `list_viewable_items` (recording metadata only, never
raw audio bytes) and `show_in_chat` to present authorized items inline in chat
on both desktop and paired phones.

A reply saved in a project chat appears in that project automatically.
To use a saved document in another project, open it here, choose **Add to project**
or **Manage projects**, then **Add** by the project name. Review and confirm.
Its chats can now use this document, including future edits. There is one
original and one version history. The original chat stays where it was.
Linking does not send a copy to a group.

To disconnect it, choose **Manage projects → Remove link** and confirm.
The original and previous chat replies stay in place. Work saved in a
project chat stays associated with that chat. For attached files, notes
and folders, manage access from the project itself. Turning off a source
removes it from this list. A folder appears once, with its contents available
through the project.

## Places, pictures and charts in replies

A reply can show named places on an interactive OpenStreetMap map, a picture, or
a bar or line chart. Ask in ordinary words, such as “Show these places on a map”
or “Compare these three monthly totals.”

Located places appear as numbered pins inside a Web Mercator map. Drag to pan
around, scroll or pinch (or double-click) to zoom anchored to the pointer, or
use the `+` / `−` buttons. A **Fit** reset button appears whenever the map is
zoomed or panned and snaps back to framing all located places. Maps also include
**Open in Maps** links, automatic dark-mode styling, and visible
`© OpenStreetMap contributors` attribution. Clicking a pin selects it and opens
its detail bar. A place without valid coordinates stays in the list with its
name, area, and description (and when no place has coordinates, no empty map box
is drawn). Choosing a place name sends only that visible name as your next
message. A name written like a shortcut, such as `/pay-bills`, is sent without its `/`,
so it starts no skill. Map tiles are cached locally for 7 days inside Sovra’s data directory.
Paired Android and iOS apps show the same places with native interactive maps
(drag to pan and pinch to zoom); see
[Remote control](remote-control.md#activity-in-phone-chat).

A chart displays the numbers supplied to it, so check their source before
relying on the comparison.

Pictures use inline image data; `render_image` rejects arbitrary local
filesystem paths. This display tool does not fetch web image addresses or
generate new images. If a picture cannot be shown, its accessible name remains
visible. HTML, SVG, and Mermaid remain previewed as source on desktop (never
executed in-app), and `ArtifactKind::Screen` remains confined to the sealed
plugin browser. These native reply components are separate from executable
[plugin workspaces](plugin-workspaces.md). Ordinary explanations can remain
plain text.

The tool definitions are in [native_components.rs](../crates/sovra-adk/src/native_components.rs)
and rendering is in [native_surface.rs](../crates/sovra-ui/src/native_surface.rs).

## Everything streams as AG-UI

A team turn is a multi-agent run, so it uses the AG-UI protocol's own events
(<https://docs.ag-ui.com/concepts/events>). They are typed in
`sovra_core::AgUiEvent` and sent as `Event::AgUi { session_id, event }`:

| AG-UI event | Meaning in a team turn |
| --- | --- |
| `RUN_STARTED` / `RUN_FINISHED` / `RUN_ERROR` | The whole turn starts, finishes or fails; the composer unlocks. |
| `ACTIVITY_SNAPSHOT` (`activityType: "sovra.team"`) | The live team board: the round, a plain-words status, and each member's card in a **Waiting / Working / Done** lane, with its latest step ("Searching the web for …") and step count. |
| `SUBAGENT_STARTED` / `SUBAGENT_FINISHED` | One member's invocation. `outcome` is `success`, `passed` or `failed`; `speaker` carries the name, emoji and role shown in chat. |
| `TEXT_MESSAGE_START` / `CONTENT` / `END` | The member's reply, attributed through `subagent_run_id`. |

Members chosen for the same round answer in groups of up to three. Each sees the
conversation as it stood when the round began, active replies stream side by
side, and a member's card moves to Done as soon as it finishes. The Conductor
then reads all of them. Reply slots and ids are assigned before the round
starts, so the reply cap and the event ids do not depend on who finishes first.
Every member loop has the same guard rails as the rest of Sovra; see
[The agent loop](agent-loop.md).

Two kinds of text never reach the screen:

- **A member's pass.** `teams::VisibleStream` holds back anything that could still
  turn into `<pass/>`, so a pass never flashes up.
- **The Conductor's verdict tail.** The same filter holds back a possible `[[CONDUCTOR:`
  prefix. Once the tail starts, the stream is hidden, and the tail is parsed when the
  reply ends.

When an agent saves an artifact through the `save_artifact` tool, the chat shows an
AG-UI surface widget, `AgUiWidget::ArtifactSaved`, as a card with an **Open** button.

## Layers

The feature follows the repo's layering rules (`AGENTS.md` → Architecture):

| Crate | Teams | Artifacts |
| --- | --- | --- |
| `sovra-core` (pure) | `teams.rs`: members, presets, speaker selection, Conductor parsing, `VisibleStream`, `TeamActivity`, `TeamRoster` reducer | `artifacts.rs`: `ArtifactKind` + one `KINDS` row per kind, extraction (`find_pieces`, `draft_from_reply`), versions, CSV export, browser page, `ArtifactLibrary` reducer |
| `sovra-adk` | `team.rs`: `AdkHarness::run_team`; each member is a plain single agent in a throwaway session | `artifacts.rs`: the `save_artifact` and `deploy_artifact` tools and `ArtifactSaver` (injected, like `SearchClient`) |
| `sovra-runtime` | `teams.rs`: roster persistence, starting team turns | `artifacts.rs`: save, edit, delete, export, browser view |
| `sovra-store-surreal` | `team:roster` record | `artifact` table, soft delete |
| `sovra-ui` | `team_view.rs`, the team toggle in the composer, speaker avatars in chat | `artifacts_view.rs`, the **Save** buttons on replies and code blocks |

### Adding a new artifact kind

1. Add a variant to `ArtifactKind`.
2. Add a row to `KINDS` with its label, plain explanation, extension, MIME type, and
   whether it opens in the browser.
3. Map languages to it in `ArtifactKind::for_language`.
4. Pick an icon in `artifacts_view::kind_icon`.

The compiler lists every `match` that needs the new variant.

## UX rules (plain words for non-technical people)

- **Plain words, no jargon.**
  - "Your team", "Ask my team", "Taking a break" — never "persona", "agent" or "subagent".
  - "Save" and "Save to my computer" — never "export".
  - "Open in browser".
  - The live card says "Priya is answering…" and "Nothing to add".
- **One obvious action per place.**
  - The Team page leads with the helpers. **Ask my team** and **Start a group chat** stay on the page. Chat, on/off, edit, remove, and group pick are on the opened helper.
  - Each reply has **Save**.
  - Each saved chat artifact has **Copy**, **Save to my computer** and, for web pages, diagrams
    and pictures, **Open in browser**.
- **Never lose work.**
  - Editing an artifact keeps the old content as a version.
  - Deleting is soft in the store and needs a second click ("Click again to delete").
    For a workflow, which cannot come back, **Yes, delete it** is a button of its
    own beside **Keep it**.
  - Built-in helpers are switched off rather than deleted, and **Restore original**
    brings back their settings, including how they sound and where they step back.
  - A saved team gains any missing shipped helper. It does not overwrite an edit
    or switch someone back on.
- **Team mode is never a surprise.** While it is on, a note above the chat box says
  so and offers **Ask Sovra only**.
- **Nothing is executed inside the app.**
  - Code, data, website projects, HTML, SVG and Mermaid are previewed as source.
  - **Open in browser** serves that preview at the loopback address kept for
    that saved item.
  - Mermaid diagrams load `mermaid@11.4.1` from jsDelivr, so they need an internet
    connection to render.

## Tests

- **`sovra-core` unit tests:**
  - speaker selection;
  - Conductor parsing;
  - the stream filter (passes, the tail, Unicode);
  - instructions;
  - the reducers;
  - artifact extraction, title, CSV and browser-page rules.
- **`sovra-adk`:** a scripted model checks a moderated round. It covers the AG-UI event
  order, a hidden pass and hidden tail, member outcomes and the final team card, plus a
  single-member turn.
- **`sovra-store-surreal`:** the roster and artifacts round-trip, and soft delete works.
- **`sovra-runtime`:** through `Client`, the roster is seeded, edited, switched off and
  reset. A saved roster that already edited Alex and switched Morgan off loads again
  with those changes and with Scout, Quinn, and Mara. Artifacts are saved, edited,
  exported as CSV, opened and deleted. A team turn with no AI connected explains how
  to connect one.
- **`sovra-ui`:** headless tests cover:
  - the Team page at 640×420, at 2560×1440 and at 200% text size, in both themes;
  - "Ask my team" sending a team run;
  - routing by `@mention`;
  - AG-UI events rendering member replies and the team card;
  - **Save** on a reply;
  - library filters, open, open-in-browser and delete;
  - the Artifacts page fitting at every size.

## Writing and running websites locally

The coding helper is instructed to deliver complete source using semantic HTML,
labelled controls, keyboard focus, responsive layouts, reduced-motion support,
and working interactions. The parent saves substantial code and websites through
`save_artifact` before reporting completion. Completed fenced source is also saved after a successful chat turn when the model
did not call the save tool; unfinished fences are left as previews. Storage
failures are shown as errors, never as successful saves. These are generation instructions,
not a claim that generated code has passed automated browser tests.

Visible fenced code streams as `ACTIVITY_SNAPSHOT` with activity type `sovra.code`.
The native source panel displays up to 32,768 characters, and never executes the
source. Saved content is not truncated to that preview limit. It can offer
**Continue in Code**, **Open saved work**, **Open in browser** and **Run
website**. Wide windows dock the panel; narrow windows show it over chat.
**Back to chat** puts it away in either, and **Show code** on the reply opens
it again. A screen open beside the same chat takes the place first; the panel
returns when the screen is closed.

After saving, ask to run the website, use **Run website** in the panel or Artifacts,
or try the **Run your website on this computer** skill. `deploy_artifact` uses a
saved artifact ID, or the latest saved web page from the same chat. The runtime
serves that page on IPv4 loopback. The same saved item keeps one address: a
port chosen from its id, or another free port if that one is taken. Opening or
running it again replaces the files there and opens the address in the system
browser. At most eight sites run at once. **View website** reopens the address;
**Stop website** closes hosting. Editing saved source does not change what is
already being served until you open or run it again. Quitting Sovra stops hosting.

Self-contained HTML is served directly. `project` artifacts store JSON with
`files` (relative paths to complete text source) and `output_dir` (default `dist`).
Include `package.json` with dependencies and a static `build` script. React/Vite,
Vue, Svelte and other static frontend builds use **Build and open**. Sources stay
in one artifact, with file selection in its detail view; whole-project edits
retain versions. JSON copies preserve the project when saved to the computer.
Builds require installed Node.js/npm and enabled terminal access. `npm install`
(or `npm ci` with a supplied lockfile) and `npm run build` go through the existing
terminal approval flow, with lifecycle scripts disabled except the requested
build script. Commands and failures appear in chat. Source is written into a fresh
private temporary folder, and bounded static output is loaded into memory before
that folder is removed. Backends and server-side rendering are not hosted.

**Open in browser** also serves HTML/SVG/diagram previews over HTTP, avoiding
browser sandbox restrictions on temporary file URLs. Folders and favorites are
persisted as artifact metadata (older saves default to Unfiled); filters and sort
order are pure core rules, and the UI shows 24 results per page.

The browser server serves only its in-memory static snapshot. It exposes no shell, filesystem
routes, or development-control endpoints. Host headers must match the exact local
address. Requests, connections, page size, and simultaneous sites are bounded.
Websites can still make network requests from the browser if their source does so.
Local hosting is not public publishing.
