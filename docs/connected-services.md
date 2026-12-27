# MCP servers (connected services)

How extra tools are added from a web address, a program on this computer, or
pasted setup, including the built-in sample server.

In the app this is the **MCP servers** card in **Connections** (the button is **Add MCP
server**). The code calls them "services".

## Finding a connection

The Connections page opens with a search box. People type what they want, not the
card's title: *gmail*, *Outlook*, *photos*, *phone*, *ollama*, *pull request*. Every
word must match the card's own words, its everyday keywords
(`CatalogueKind::keywords`), or the name the person gave one of their own links under
it, such as a bucket called "Family photos" or a server called "Shop stock". A match
found only through such a name says so on the card ("Matches your link …").
Sections with no match are hidden. When nothing matches, the page suggests everyday
words and offers **Add MCP server**, since most other apps reach Sovra that way.
A planned link, such as **Microsoft Foundry (Azure)**, is found the same way. Its card is
greyed out, says **Coming soon** and cannot be opened.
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
**Connections → Extra tools → MCP servers**.

Google, Microsoft 365 and GitHub are separate cards under **Your accounts**.
They are not MCP servers. See [Account connections](#account-connections).

## Kinds of service

| Kind | Transport | How it signs in | Where its secrets live |
| ---- | --------- | --------------- | ---------------------- |
| Web address | Streamable HTTP (hand-written client in `sovra-runtime/src/mcp.rs`) | OAuth authorization code with PKCE: discovery, a saved client, a hosted client-metadata document, or dynamic registration. If none of those fit, the card asks for **Sign-in name** and an optional **Password**. Or a static secret, or saved headers. This listener is in the MCP actor, not `sovra-oauth`. | Keychain (`SecretKind::Access`, `Client`, `Metadata`, `Static`, `Settings`) |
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

Every card has this question, for [workflows](workflows.md#a-step-in-another-app)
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
  - On start-up they reconnect with the saved sign-in or secret.
  - An expired sign-in shows **Sign in** instead of failing.
  - Saved headers and tokens go only to the exact address they were saved for.
- **Tools**:
  - Switched-off tools (`disabled_tools`) never reach the model, and calls to them are
    refused.
  - Tool names are `connected_<service>_<tool>`, shortened with a stable hash past 64
    characters, so OpenAI and Gemini accept them.
- **The saved list** lives at `<app data>/connected-services/services.json`, written by
  write-then-rename. Older builds kept it as one keychain entry, which can't grow on
  Windows (about 2.5 KB per credential). It is moved to the file on first load.
- **The screen**:
  - a summary line ("3 working · 1 need you · 1 paused");
  - search across names, addresses and tool names once the list has more than four
    services;
  - services that need the person sorted first;
  - tool lists folded behind "N of M tools on";
  - Remove asks once more in place, and names the workflows that are on and use the
    service.

## Where the code is

| Concern | File |
| ------- | ---- |
| Address rules, sign-in rules, protocol messages, state, copy | `crates/sovra-core/src/mcp.rs` |
| Programs, pasted settings, review notes, fingerprint, search, summary | `crates/sovra-core/src/mcp/servers.rs` |
| Actor: web client, sign-in, list file, commands | `crates/sovra-runtime/src/mcp.rs` |
| Program tasks | `crates/sovra-runtime/src/mcp/programs.rs` |
| Tool exposure to the model | `crates/sovra-adk/src/remote_tools.rs` |
| Screen | `crates/sovra-ui/src/service_connect_view.rs` |
| What workflows may do, on the card and in a step | `crates/sovra-ui/src/workflow_panel/access.rs` |
| Apps to connect, workflows that use a service, warnings | `crates/sovra-ui/src/service_workflows_view.rs`, `crates/sovra-ui/src/workflow_panel/used_by.rs` |

## Account connections

These are the signed-in accounts on **Connections → Your accounts**. Each has
its own card. None of them is an MCP server, and none of them is added with
**Add MCP server**.

| Card | Button | Sign-in | What you can switch on |
| ---- | ------ | ------- | ---------------------- |
| Google | **Connect Google** | Browser sign-in through `sovra-oauth` (PKCE, listener on `127.0.0.1`) | Email, Calendar, Files, Contacts, To-dos. [Google](google.md) |
| Microsoft 365 | **Connect Microsoft 365** | Same `sovra-oauth` listener; the return address you save is `http://localhost` | Outlook email, Outlook calendar, OneDrive files, Outlook contacts, Microsoft To Do, OneNote, SharePoint, Teams chats, Teams channels, Planner. [Microsoft 365](microsoft-365.md) |
| GitHub | **Connect GitHub** | GitHub's device code, or a key you paste. It does not use `sovra-oauth`. | One connection for repositories, issues and pull requests. [GitHub](github.md) |

## Limits

- No approval card per tool call. The person controls which tools are on instead.
- In chat, tool annotations (read-only/destructive hints) are not used. Workflows use
  them to tell looking from changing: see
  [What may workflows do here?](#what-may-workflows-do-here).
- Resources, prompts, sampling and elicitation are not supported.
- The legacy HTTP+SSE transport is not supported.
- In chat, an answer longer than 32,000 characters reaches the AI in parts, because every
  answer is sent again with each later step of the message. With `read_more_of_answer`
  (`sovra-adk/src/remote_tools.rs`) the AI looks for a word in the whole answer or reads
  the next part, which asks the service nothing. The rest of the last eight long answers, up to 8 MB, is kept until the
  message is answered. In Code, long output is cut and kept in a file instead.
- Programs are not sandboxed beyond the person's own rights. The review card says so.
