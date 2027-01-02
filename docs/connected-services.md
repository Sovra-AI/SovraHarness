# MCP servers (connected services)

How extra tools are added from a web address, a program on this computer, or
pasted setup, including the built-in sample server.

In the app this is the **Apps and MCP servers** card in **Connections** (the button is
**Connect an app**). The code calls them "services".

## Finding a connection

The Connections page opens with a floating glass search box (which scrolls with the
page on short windows and at 200% text). Links that need attention appear first under
**Needs you**, linked and working items sit under **Your connections**, available links
are grouped under **Add a connection**, and **Sovra on your phone** sits quietly at
the bottom. People type what they want, not the row's title: *gmail*, *Outlook*,
*photos*, *phone*, *ollama*, *pull request*. Every word must match the row's own words,
its everyday keywords (`CatalogueKind::keywords`), or the name the person gave one of
their own links under it, such as a bucket called "Family photos" or a server called
"Shop stock". A match found only through such a name says so on the row ("Matches your
link …"). The apps in `KNOWN_APPS` are found by name too: *Notion* shows this row with
"You can connect Notion here".
Sections with no match are hidden. When nothing matches, the page suggests everyday
words and offers **Add another app**, since most other apps reach Sovra by an address.
A planned link, such as **Microsoft Foundry (Azure)**, is found the same way. Its row is
quiet and disabled, says **Coming soon** and cannot be opened.
`/connections email` opens the page with the search already filled in. The matching is
pure and tested in `sovra-core/src/connection_catalogue/search.rs`.

## Local database tools

Set up SQLite or MySQL from **Connections → Storage**. Sovra starts its built-in
MCP server and enables the database's chat tools when the database can answer.
The connection then appears here with the same tool switches as other servers.
See [Storage on this computer](local-storage.md).

## Raspberry Pi plugins

The **Raspberry Pi** choice adds a bundled model-specific plugin through this
same service lifecycle. Its setup and project tools work immediately; hardware
checks are separate. See [Raspberry Pi plugins](raspberry-pi.md) for all 39
profiles, connection prerequisites and read-only boundaries.

## The built-in sample

`sovra --sample-mcp-server` (`sovra-runtime/src/mcp/sample.rs`) is a small stdio MCP
server inside Sovra's own binary. Its tools are harmless and use no files and no
network:

- `roll_dice` — returns the number as text and as a native AG-UI card (`structuredContent`
  with `protocol: "ag_ui"`)
- `tell_the_time`
- `make_a_checklist`
- `count_words`

**Try the sample MCP server** (`McpCommand::AddSample`) adds it as a program pointing
at the running executable. It is approved automatically: it is Sovra itself, so there
is nothing to review. Developers can also point any MCP client at it as a test server.


Connected services give the assistant tools from outside Sovra through the
[Model Context Protocol](https://modelcontextprotocol.io). A person can add as many
as they like (up to `MAX_SERVICES`, 100) and manage each one from its own card in
**Connections → Other apps and extra tools → Apps and MCP servers**.

Google, Microsoft 365, GitHub and NotebookLM are separate cards under **Your accounts**.
They are not MCP servers. See [Account connections](#account-connections).

## Kinds of service

| Kind | Transport | How it signs in | Where its secrets live |
| ---- | --------- | --------------- | ---------------------- |
| Web address | Streamable HTTP (hand-written client in `sovra-runtime/src/mcp.rs`) | OAuth authorization code with PKCE: discovery, a saved client, a hosted client-metadata document, or dynamic registration. If none of those fit, the card asks for **Sign-in name** and an optional **Password**. Or a static secret, or saved headers. This listener is in the MCP actor, not `sovra-oauth`. [The sign-in renews itself](#a-sign-in-that-lasts) where the service allows it. | Keychain (`SecretKind::Access`, `Renewal`, `Client`, `Metadata`, `Static`, `Settings`) |
| Program on this computer | stdio, via the `rmcp` client (`sovra-runtime/src/mcp/programs.rs`) | Environment variables, per the MCP spec | Keychain (`SecretKind::Settings`) |

The table describes installed/release storage. Debug `SOVRA_DEV=1` uses the
same separate development credential files as model connections; see
[Configuration](configuration.md). Only names (environment variable names, header
names) appear in the saved list, events and logs. Secret values are loaded from
the credential store for the program or exact web address they were saved for.

## Adding

**Apps you can connect** comes first: the apps in `KNOWN_APPS`
(`crates/sovra-core/src/mcp/directory.rs`), whose makers give the address
themselves. Press **Connect** and sign in in the browser. One that is connected
is a card, and is not offered again.

For any other server, open **Skills → Add an MCP server**, or type
`/connect-service` in chat.
Paste the server's web address, command or configuration and press **Add server**.
Sovra detects the connection type. For a separate name or key, choose **From a web
address**; for private settings or a starting folder, choose **Local command**.
Complete any sign-in or command approval shown on the server's card. Invalid
addresses stay in the paste box so you can correct them before anything is added.

Once connected, ask for what you need in chat. Open **Skills → See your MCP
servers and tools**, or type `/list-mcp`, to see saved servers, their status and
currently enabled chat tools. `/list-mcp notes` filters by a server or tool name.
Paused and disconnected servers do not offer tools. This list needs no AI
connection and excludes private connection settings.


- **Web address**: name, address and optional secret. `https`, or `http` only
  for this computer (`localhost`, `127.0.0.1` or `::1`).
- **Program**: the command line exactly as instructions give it. `sovra-core` parses
  it with the terminal tool's shell reader (`terminal::analyse`), so quotes work. It
  refuses chains, pipes, redirects and `$(…)`, because programs are started directly,
  never through a shell. `NAME=value` prefixes and the **Private settings** box become
  environment variables.
- **Paste settings** (`parse_server_settings`) reads:
  - `{"mcpServers": {…}}` from Claude Desktop and Cursor;
  - `{"servers": {…}}` from VS Code;
  - `{"context_servers": {…}}` from Zed, including its nested `command.path`;
  - `{"mcp": {"servers": …}}`;
  - a single server object;
  - a bare name → server map;
  - a web address;
  - a command line.

  Entries marked `"disabled": true` arrive paused. Reserved headers are dropped:
  `Content-Type`, `Mcp-*` and `Origin`, so saved headers can't override what Sovra
  sets.

## What may workflows do here?

Every card has this question, for [workflows](workflows.md#use-your-apps)
that use the service:

- **Look things up** lets a step read. It runs by itself.
- **Change things (Sovra asks you every time)** lets a step change something
  there, after your yes each time it runs.

For an app of Sovra's own list, **Look things up** is on once it is connected.
Everything else is off until you switch it on.

A switch says nothing about chats, which use the tool switches above it. A tool
that is switched off there is off for workflows too.

Your answer is about the tools as they were when you gave it. When the service
changes or adds one, workflows leave it alone, and the card shows what it says
now beside **Allow again**. A switch pressed meanwhile does not count as having
looked.

A tool counts as looking only when the service marks it read-only. Everything
else counts as changing something. What a service says about itself is shown in
quotes.

**Workflows that use Notion** lists them, read from the workflows as they are
saved. Press one to open it. When one of them is on, **Remove** says which, and
the switch that pauses the service asks first.

## Before a program runs

The MCP security best practices require local-server consent: show the exact
command without truncation, say that it executes code, and require explicit
approval. So a new program arrives as `McpPhase::NeedsApproval`. Its card shows:

- the full quoted command (`program_display`);
- the private-setting names and the folder it starts in;
- plain notes from `program_notes`, warnings first:
  - "Downloads a program from the internet and runs it" (`npx`, `uvx`, `docker run`, …);
  - "Starts a container on this computer" (`docker`, `podman`);
  - "Runs a shell command…";
  - "Asks for administrator rights";
  - "Runs on this computer with the same access to your files as you".

**Run it** records an `approval_fingerprint`: a SHA-256 of the command, arguments,
setting names and folder. Programs whose fingerprint still matches start
automatically on later launches. Any change to those asks again.

## Running many services well

- **Nothing blocks the actor.**
  - Tool calls run in their own tasks, for web addresses and programs alike.
  - Each sign-in has its own waiter task, so several sign-ins can be open at once.
  - Each program has its own task and request queue.
  - Reconnects at start-up and after an import are queued one per message, so screen
    commands and tool calls interleave between them.
- **Programs**:
  - Each starts in its own process group with the login shell's environment (shared
    with the terminal tool), so `npx`/`uvx` installed through shell profiles are found.
  - On Windows, `npx` resolves to `npx.cmd` through `PATHEXT`.
  - The last 12 error-output lines are kept. When a program quits or fails to start,
    its card says what it said.
  - Pausing, removing or quitting stops the whole group.
  - First start allows two minutes (package downloads); each tool call allows two
    minutes.
- **Web addresses**:
  - On start-up they reconnect with the saved sign-in or secret. The runtime does this
    itself (`McpRuntime::begin`), because a workflow may start before a window opens.
  - Access that ended is renewed without the person. Only a sign-in that is over shows
    **Sign in**.
  - Saved headers and tokens go only to the exact address they were saved for.
- **Tools**:
  - Switched-off tools (`disabled_tools`) never reach the model, and calls to them are
    refused.
  - Tool names are `connected_<service>_<tool>`, shortened with a stable hash past 64
    characters, so OpenAI and Gemini accept them.
- **The saved list** lives at `<app data>/connected-services/services.json`, written by
  write-then-rename. Older builds kept it as one keychain entry, which can't grow on
  Windows (about 2.5 KB per credential). It is moved to the file on first load.
- **What each service offered last** is kept beside it in `services-offered.json`
  (`sovra-runtime/src/mcp/offered.rs`). A paused or unreachable service still shows its
  tools, and a workflow that uses one still reads as a sentence. Nobody can call them
  until the service answers again. Local encryption covers it as it does the list.
- **The screen**:
  - a summary line ("3 working · 1 need you · 1 paused");
  - search across names, addresses and tool names once the list has more than four
    services;
  - services that need the person sorted first;
  - tool lists folded behind "N of M tools on";
  - Remove asks once more in place, and names the workflows that are on and use the
    service.

## A sign-in that lasts

Many services give access for an hour or less, and with it a second secret that gets the
next access. Notion's may be used **once**: each answer brings a new one, and a spent one
that comes back ends the whole sign-in. Sovra handles all of them the same way.

- **Asking for it.** Sovra asks to be let renew access only when the sign-in service says
  it can (`grant_types_supported` names `refresh_token`), and says so when it introduces
  itself. A service that knows Sovra from before that is introduced to it again, unless the
  person typed its details.
- **When.** Five minutes before the access ends, or a quarter of its life when that is
  shorter, at the next use. And once after the service refuses access (a `401`), however
  long it was to last. Access that was only just renewed and is refused again is not
  renewed in a circle: the person is asked to sign in.
- **One at a time.** Whoever needs the service while it is being renewed waits for the one
  renewal (`Actor::renew`). A renewal is finished and never cancelled, also when Sovra
  closes, because the old secret is spent the moment it is sent.
- **Saved before it is used.** The new secret goes to the credential store first, then the
  access. When the store does not take it, the new access is not used and the card asks for
  a sign-in: working on would end in one later, without a reason a person could see.
- **How it can end.** The service says the sign-in is over (`invalid_grant`): the secrets
  are deleted and the card says **Sign in**. It does not know this Sovra any more: Sovra
  introduces itself again at the next sign-in. It cannot be reached, or is in trouble: the
  secret is kept, and it is asked again half a minute later or when somebody presses
  **Try again**.
- **What is checked.** The renewal goes only to the address the sign-in was made with, for
  the same `resource`. Nothing about it is in an event, a log or the saved list.

**The way back.** Sovra tells the service the address on this computer that its page comes
back to, and uses the same one at every sign-in, because many services accept no other.
Pressing **Sign in** again ends the wait for the page that was opened before, and Sovra
introduces itself anew: a service that has forgotten Sovra says so only on its page. It
does not do that with a sign-in name the person typed, and where the service refuses, the
introduction it had is used. When another program took the address in the meantime, Sovra
also introduces itself again with a new one. While a page waits in the browser, the card
says so. **Remove** also deletes how the
service knows Sovra, unless another connected service signs in at the same place.

Before Sovra opens a sign-in page it checks what the service says about itself: the
`resource` must be the address the person typed, the `issuer` the one that was asked for,
and the sign-in service must support PKCE with `S256`. Otherwise the card says why and no
page opens. The rules are in `sovra-core/src/mcp/renewal.rs` and
`sovra-core/src/mcp.rs`, the work in `sovra-runtime/src/mcp/renewal.rs`.

## How a workflow's call is made

What the person allowed (`McpCommand::LetWorkflows`, kept in the saved list as
`workflows`) is remembered with a mark of each tool as it was then. A tool that says
something else about itself later is refused until the person has seen it.

- The choice survives a restart, a pause and connecting the same address again. It belongs
  to the address or the command: another address is another service, and an entry whose
  address was changed in the file loses its choice and its tools.
- A workflow's call goes through `ServiceCaller::call_app`
  (`sovra-runtime/src/mcp/calls.rs`). It waits for a service that is not connected, reads
  what the service offers **once more**, and only then asks whether the call may be made.
- The service may ask something back while it works. A workflow has nobody to answer, so the
  question is declined at once and the call goes on. A chat's call does the same.

How a step ends is in [Workflow internals](workflow-internals.md#a-step-that-uses-a-connected-app).

## A stand-in to test with

`tests/support/stand_in_app.rs` is an app like Notion on this computer: it lets Sovra
introduce itself, checks the sign-in, gives access that ends and renewal secrets that work
once. It has one tool that looks and one that changes something. The tests start it
themselves. To try Sovra with it by hand:

```sh
cargo run -p sovra-runtime --example stand_in_app -- 8791 --access-lasts 60
```

Add `http://127.0.0.1:8791/mcp` under **Connections**. Pages under
`http://127.0.0.1:8791/switch/` change how it behaves (`change-tool`, `end-access`,
`end-sign-in`, `away`, `back`, `slow`, `go-on`, `orders`), and `/switch/seen` shows what
it was asked. Stop it with Ctrl+C.

## Where the code is

| Concern | File |
| ------- | ---- |
| Address rules, sign-in rules, protocol messages, state, copy | `crates/sovra-core/src/mcp.rs` |
| What a renewal answer means, when access is renewed | `crates/sovra-core/src/mcp/renewal.rs` |
| What the end of a call means, a service's own questions | `crates/sovra-core/src/mcp/answers.rs` |
| What workflows may use | `crates/sovra-core/src/mcp/workflow_access.rs` |
| Programs, pasted settings, review notes, fingerprint, search, summary | `crates/sovra-core/src/mcp/servers.rs` |
| Actor: web client, sign-in, list file, commands | `crates/sovra-runtime/src/mcp.rs` |
| Renewing a sign-in | `crates/sovra-runtime/src/mcp/renewal.rs` |
| One call, for a chat and for a workflow | `crates/sovra-runtime/src/mcp/calls.rs` |
| Program tasks | `crates/sovra-runtime/src/mcp/programs.rs` |
| Tool exposure to the model | `crates/sovra-adk/src/remote_tools.rs` |
| Screen | `crates/sovra-ui/src/service_connect_view.rs` |
| What workflows may do, on the card and in a step | `crates/sovra-ui/src/workflow_panel/access.rs` |
| Apps to connect, workflows that use a service, warnings | `crates/sovra-ui/src/service_workflows_view.rs`, `crates/sovra-ui/src/workflow_panel/used_by.rs` |

## Account connections

These are the signed-in accounts on **Connections → Your accounts**. Each has
its own card. None of them is an MCP server, and none of them is added with
**Connect an app**.

| Card | Button | Sign-in | What you can switch on |
| ---- | ------ | ------- | ---------------------- |
| Google | **Connect Google** | Browser sign-in through `sovra-oauth` (PKCE, listener on `127.0.0.1`) | Email, Calendar, Files, Contacts, To-dos. [Google](google.md) |
| Microsoft 365 | **Connect Microsoft 365** | Same `sovra-oauth` listener; the return address you save is `http://localhost` | Outlook email, Outlook calendar, OneDrive files, Outlook contacts, Microsoft To Do, OneNote, SharePoint, Teams chats, Teams channels, Planner. [Microsoft 365](microsoft-365.md) |
| GitHub | **Connect GitHub** | GitHub's device code, or a key you paste. It does not use `sovra-oauth`. | One connection for repositories, issues and pull requests. [GitHub](github.md) |
| NotebookLM | **Connect NotebookLM** | Browser sign-in through `sovra-oauth` (PKCE, listener on `127.0.0.1`), stored separately from consumer Google | Personal Gemini Notebook API (`v1`, Public Preview) or Enterprise NotebookLM (`v1alpha`, Global / `us` / `eu`). See [NotebookLM](#notebooklm) |

## NotebookLM

NotebookLM connects under **Connections → Your accounts → NotebookLM**. For **Personal
(Preview)** accounts, connecting **Google** once (with the **NotebookLM** permission ticked)
automatically links Personal NotebookLM and fills in the Google Cloud project number from
your OAuth client ID — no second sign-in required. Switching **NotebookLM** off on the Google
card pauses that shared link without disconnecting Gmail, Calendar or Drive. Dedicated or
**Enterprise (Business)** sign-ins keep separate OAuth tokens, settings and any custom desktop
client under dedicated vault keys. Optional **Read-only mode** blocks writes, uploads,
deletes and sharing. Use **Check connection** on the card to verify live API access immediately.

| Mode | Official API surface | Scopes | What works |
| ---- | -------------------- | ------ | ---------- |
| **Personal (Preview)** | Gemini Notebook API (`notebook.googleapis.com/v1`, upload `/upload/v1`, Public Preview) | `notebook` (or `notebook.readonly` in read-only mode) | List, create, inspect and rename notebooks; add web, text and file sources (up to 200 MiB); inspect source processing status. Personal Google accounts only. |
| **Enterprise (Business)** | Discovery Engine (`discoveryengine.googleapis.com/v1alpha`, plus `.us.rep.` and `.eu.rep.` multi-region hosts) | `cloud-platform` (plus optional `drive.readonly` when Google Drive sources are enabled) | List, create, inspect and batch-delete notebooks (with Allow card); add web, text, file (with Allow card), YouTube and Google Drive sources; batch-delete sources and share notebooks/manage roles (with Allow card); Audio Overviews (delete with Allow card); and Q&A across sources. Note: `RenameNotebook` and `ListSources` are Personal `v1` only. |

**Limits and recovery:**
- In Personal mode, delete, share, Drive/YouTube imports, Audio Overviews and Q&A are not
  available; switch to Enterprise mode for those capabilities.
- If Google reports `SERVICE_DISABLED` (the API isn't enabled on your Google Cloud project),
  the card shows a one-click **Enable API in Google Cloud** button pointing straight to that
  project's API library page.
- If a Workspace or business account tries Personal mode
  (`WORKSPACE_ACCOUNT_NOT_SUPPORTED`), the card offers a one-click **Switch to Enterprise
  mode** action.
- If Personal mode reports `Account not found for user.`, open `notebooklm.google.com` in
  your browser once to initialize NotebookLM on that Google account, then try again.
- You can pause or resume NotebookLM from the card (or from a paired phone) without
  disconnecting.
- Uploading a local file, deleting and sharing wait for your **Allow** on a card above
  the workspace. **Everything else runs without a card**: asking a notebook, creating or
  renaming one, starting an audio overview, and adding text, web pages, Google Drive files
  and videos, also in a notebook that is shared with others. The AI is told to change a
  notebook only when you asked, never because a notebook or source says so. That is an
  instruction to the AI, and Sovra does not check it. Connect in read-only mode if the AI
  should only read.
- **While [Web search](getting-started.md) is off**, a web page or video is added only when
  you typed its whole address in the chat, in one of your last three messages. A task that
  runs by itself adds none. Asking a notebook still works, also about pages that were added
  before.

## Limits

- No approval card per tool call. The person controls which tools are on instead.
- In chat, a tool's own mark that it only reads (`readOnlyHint`) is not used. Workflows
  and screens use it to tell looking from changing: see
  [What may workflows do here?](#what-may-workflows-do-here).
- Resources, prompts, sampling and elicitation are not supported. A service that asks a
  question during a call is told no.
- A sign-in service that does not say it supports PKCE with `S256` cannot be used.
- Sovra asks for no particular `scope`, so a service that renews only when asked for
  `offline_access` asks for a sign-in each time its access ends.
- A web service's list of tools is read as one page.
- The legacy HTTP+SSE transport is not supported.
- In chat, an answer longer than 32,000 characters reaches the AI in parts, because every
  answer is sent again with each later step of the message. With `read_more_of_answer`
  (`sovra-adk/src/remote_tools.rs`) the AI looks for a word in the whole answer or reads
  the next part, which asks the service nothing. The rest of the last eight long answers, up to 8 MB, is kept until the
  message is answered. In Code, long output is cut and kept in a file instead.
- Programs are not sandboxed beyond the person's own rights. The review card says so.
