# Downloadable plugins

Sovra's plugins bundle reusable instructions and suggested service connections,
and a plugin from GitHub can also bring tools whose code runs in a sealed box
([Plugins with code](#plugins-with-code)). There are two ways to get one: paste a public GitHub repository
address, or load a catalog that a publisher hosts as static JSON files (for
example on GitHub Pages). Either way, Sovra stores the plugin on this computer
and checks it before use. Neither needs a running registry server.

A plugin can also bring a packaged interactive page, such as a chart or project
board. See [Plugin workspaces](plugin-workspaces.md) for the API 3 contract, the
offline examples, saved-data rules and supported desktop backends. These pages
need explicit execution approval; saved HTML artifacts keep their ordinary
source preview and external-browser behavior.

## The Plugins page

Open **Plugins** in the menu on the left. The page is a catalogue, like Skills:
a centred column, then a welcome band with the title, one plain sentence about
what a plugin is, and a search box. The search stays on the page even when only
a few plugins are installed. Under the band are two tabs, each with how many it
holds for the current search:

- **Made by Sovra** (open first): Chrome on its own card, then Voice once, the
  ready-made plugins from the Sovra team, and **Try a sample**.
- **Your plugins**: only the plugins you added yourself, and a loaded catalog's
  plugins. **Add a plugin** opens the three ways to add one: **From GitHub**,
  **From a folder on this computer** and **From a catalog**, with **Open the
  plugin template** under them; **Done** closes them. With nothing added yet,
  they are already open.

Sovra's own plugins stay under **Made by Sovra** once installed. **Manage** on an
installed one swaps its card for its full controls (**Turn off**, **What's
included**, **Check for update**, **Remove**); **Back** returns to the card.

While a plugin of your own is being added, the page says what is happening
("Adding owner/name… Sovra is reading its skills and checking what its code can
reach"). When it is added, a pop-up says so wherever you are in Sovra, the add
forms close, and the new plugin is listed first: one click on **Turn on** (or
**Allow and turn on** for a plugin with code, whose access is already shown)
starts it. [Say](voice.md#read-pasted-text-with-say) switches on as soon as it
is added because it supplies only two built-in Voice controls. If adding fails, the page explains why and a pop-up says so too; it
stays until you close it.

### Chrome

Choose **Install Chrome** on the Chrome card or send `/install-chrome-plugin` in
Chat and choose **Install Chrome helper**. Sovra adds Google Chrome when it is missing, opens a separate Chrome
window with its own helper, and waits until that window has connected. **Ready**
means the connection was made, not only that files were written. On Linux, adding
Chrome itself uses Google's package and needs the computer password; the desktop
asks for it, and Sovra does not see it. An installed Chrome is never replaced.

Then ask for a web task in chat, or send `/browse-the-web`, choose **Use skill**
and type your request. A plain site name such
as `en.wikipedia.org` is enough. Sovra opens the page, reads it from what is on
screen downwards, types in ordinary boxes, follows links and scrolls while you
watch. When the request names the steps, as in "open books.toscrape.com, click
Travel, and tell me the first price", Sovra takes them itself. A later message
such as "now click the first one" or "scroll down" goes on with the page that is open.

**Web search** under **Settings → Memory & tools** decides who may start this:

- **On:** Sovra uses the window when you ask for it, and for a question that needs a
  live page. Tasks in [Schedules](schedules.md) can use it too.
- **Off:** in a chat, Sovra uses the window only when your own words ask for it. Say
  "Chrome" or "the browser", give an address to open, such as "open bbc.co.uk", or
  send `/browse-the-web`. It may then go on with that page in your next messages. A
  new question, such as "what is the weather?", does not open the window. A task that
  runs by itself never uses it.

Sovra opens the window again if you closed it, and an open window reconnects by
itself after Sovra restarts. If the internet connection drops for a moment while
a page opens, Sovra tries again.

- The window uses its own profile, so it does not have the sign-ins from your
  everyday Chrome. You can sign in to a site there yourself.
- To stop it, choose the Sovra button in that window's toolbar, then **Stop**.
  Sovra cannot use the window until you choose **Continue** there.
- Sovra will not type a password or a card number.
- Only one open Sovra can use Chrome at a time.
- As Sovra browses, it posts a screenshot of each step into the chat so you can
  follow along on your computer or a paired phone. Select a screenshot (or
  **Expand**) to view it full-screen. Screenshots are skipped on pages with
  visible payment fields or filled password fields.

Chrome forgets a helper added this way when it quits, so Sovra adds it at every
launch through Chrome's local debugging connection
([Extensions.loadUnpacked](https://chromedevtools.github.io/devtools-protocol/tot/Extensions/)).
The helper's background worker keeps a
[native messaging](https://developer.chrome.com/docs/extensions/develop/concepts/native-messaging)
connection to Sovra; it needs no other program.

### Add a plugin from chat or Skills

Type `/install-plugin` and paste what you have:

- a GitHub address: `https://github.com/owner/plugin`, the SSH address
  `git@github.com:owner/plugin.git`, or just `owner/plugin`;
- or a folder on this computer: its full path, like `/home/me/plugins/dice`,
  `~/plugins/dice` or `C:\plugins\dice`.

Sovra opens **Your plugins** and adds it, with the same progress, pop-ups and
checks as the buttons. A path that is not complete, like `./dice`, is explained
instead of sent. The **Skills** page lists it as **Add a plugin from GitHub or
your computer**; **Try in chat** puts the shortcut in the message box.

Each tab opens with one line saying what it holds. The cards are equal width,
sit side by side when the column is wide and stack when it is narrow. More than
20 installed plugins use **Previous plugins** and **More plugins**.

Each plugin card shows an icon, an everyday name, one sentence, a status (**Not
added**, **On**, or **Off**), and one main button. An official card also keeps
what the plugin does, what the person needs, and what it is not. Choosing a
board, connecting a service, **What's included**, an update's changes, what
code can reach, and the remove warning all open inside that card. The buttons
are **Install** or the board choice on an official card, **Turn on** /
**Turn off**, **What's included**, **Open workspace** when the plugin has an
interactive page, **Check for update** for a GitHub plugin or an included
sample, and **Remove** (the button then says **Click again to remove**).

With no plugins yet, **Your plugins** says **No plugins yet** and offers **Add
the example plugin**, which adds the
[plugin template](https://github.com/Sovra-AI/sovra-plugin-template) from GitHub
(switched off, like any other). A search with no matches says so and hides the
cards that do not match. Messages about the last action stay on the page;
problems are shown as warnings.

## Official plugins

Official plugins are made and kept working by the Sovra team. The list lives in
[`sovra-core/src/plugins/official.rs`](../crates/sovra-core/src/plugins/official.rs):
each entry names a public `Sovra-AI` repository and the plain-language copy its
card shows (an everyday title, a summary, what it does, what it needs, and what
it is not) and its **next steps**: up to four buttons, each starting one of its
skills in chat with a ready request. A core test keeps that copy short and free
of jargon.

| Plugin | Page | What you can do |
| --- | --- | --- |
| Voice | [Voice](voice.md) | Speak instead of typing, hear messages aloud, or add the Say shortcut for pasted text. |
| Raspberry Pi | [Sovra-AI/sovra-raspberry-pi](https://github.com/Sovra-AI/sovra-raspberry-pi) | Build things for a Raspberry Pi or Pico, put them on the board, and keep the board healthy. |
| BeagleBone | [Sovra-AI/sovra-beaglebone](https://github.com/Sovra-AI/sovra-beaglebone) | Build things for a BeagleBone, put them on the board, and keep the board healthy. |
| Small boards | [Sovra-AI/sovra-microcontrollers](https://github.com/Sovra-AI/sovra-microcontrollers) | Program a small board plugged into this computer, and send your project to it. |
| Computer pool | [Sovra-AI/sovra-compute-pool](https://github.com/Sovra-AI/sovra-compute-pool) | Join your computers so one large job can run across all of them. Those computers use Linux, and this is not a normal Windows or Mac. |
| Supabase | [Sovra-AI/sovra-supabase](https://github.com/Sovra-AI/sovra-supabase) | Run Supabase on this computer so your app can sign people in, keep files, and do work in the background. |
| Claude | [Sovra-AI/sovra-claude](https://github.com/Sovra-AI/sovra-claude) | Let Claude, Anthropic's coding helper, do the coding in your projects. |
| Codex | [Sovra-AI/sovra-codex](https://github.com/Sovra-AI/sovra-codex) | Let Codex, OpenAI's coding helper, do the coding in your projects. |
| Grok | [Sovra-AI/sovra-grok](https://github.com/Sovra-AI/sovra-grok) | Let Grok, xAI's coding helper, do the coding in your projects. |
| OpenCode | [Sovra-AI/sovra-opencode](https://github.com/Sovra-AI/sovra-opencode) | Let OpenCode, an open coding helper that works with many AI services, do the coding in your projects. |
| Markets and practice trading | [Sovra-AI/sovra-trading-plugin](https://github.com/Sovra-AI/sovra-trading-plugin) | Explore daily currency charts, bring in stock history you are allowed to use, and practise with sample money. |

**Install** sends `PluginCommand::InstallOfficial`. The runtime refuses any ID
that is not on the list, so this path can never be pointed at another address.
If the plugin is not here yet, it is added exactly as **Add from GitHub** would add
it (same checks, same limits, pinned to the newest commit). An instructions-only
package (API version 1) is saved switched on in the same step, so its skills are
ready at once. A package with code or an interactive page is saved switched off.
If it is already here, nothing is downloaded. An instructions-only package is
turned on. One with code or a page is not: that button is refused until **Allow
and turn on** on the installed card. When it is on, the card says **On** and
lists **What you can do next**. For Computer pool these are **Set up the pool**,
**Add another computer**, **Run a job** and **Check on the pool**. Each one opens
chat with that skill and a request ready to send, so there is always an obvious
next step after setup. While that work is going, the reply shows a card: the
setup steps, each computer and what it is busy with, or the job and the files
it brought back. A computer that has stopped responding is shown as lost. The
plugin card also says that the pool is separate from the **Training** page:
Training teaches Sovra's own small models with your group; the pool runs
programs you choose, such as your own training scripts, on your computers. Official
plugins stay in **Made by Sovra** once installed, with **Turn off**,
**Check for update** and **Remove** on their cards.

Sovra checks the saved GitHub owner, repository and pinned revision before
treating an installed plugin as official. If a different plugin uses the
same identifier, the official card says **Check Your plugins**. Open **Your
plugins** to review the existing item and its source. Sovra leaves it in
place and disables installation from the official card while the conflict
remains.

For Supabase, press **Start on this computer** on its plugin card, or use
`/start-supabase` from Skills. Sovra installs/enables the official plugin, starts
an installed Docker, downloads a pinned and checksum-verified Supabase tool,
starts a local project, and connects its tools automatically. No hosted Supabase
account, terminal command, or separate connection form is needed. If Docker is
missing, the card offers its setup skill; operating-system installation prompts
still apply.

The first download can take a few minutes. The card shows startup progress and
only says **Connected Supabase** after Docker, the local service and its tool
connection answer. Failures explain the next step and offer **Retry Supabase**.
At least 6 GB of free space is required before setup. Tool output containing keys
is never shown as progress or error text.

The project lives under Sovra's data folder at
`connected-services/local-services/supabase`; its database volumes remain in
Docker. Repeating startup preserves its settings and data. The Docker network
binds published ports to `127.0.0.1`. The dashboard is at
`http://127.0.0.1:54323`, and Sovra connects at `http://127.0.0.1:54321/mcp`.
A service already answering at that address is connected without resetting or
replacing it. Removing a connection does not delete the database.

Other official web services still open Connections with their details filled in.
Local readiness follows the shared host/service checks. The Supabase adapter owns
only its fixed local startup recipe; plugin files cannot supply arbitrary startup
commands. Its existing skills cover tables, files, sign-in, backups and other
work against the local service once connected.

Turning on at install is the only difference from other GitHub plugins, and
`turns_on_at_install` is true only for API version 1. An official plugin that
brings [code](#plugins-with-code) or an interactive page is added switched off
like any other. **Turn on** on its card under **Your plugins** shows what it
can reach, and **Allow and turn on** is the only switch-on
(`PluginCommand::AllowCode` with that package's checksum). Official
plugins get no extra tools or permissions before that approval, and
when one asks Sovra to run something on the computer (Computer pool installs
and starts its program, for example), the normal
[terminal approval card](terminal.md) asks first.

To add an official plugin, publish it under `Sovra-AI` so that
`check_repository` passes with nothing left out, add an entry to
`OFFICIAL_PLUGINS` (with its `connection` when it works through an online
service, and its icon in `plugin_browser::official_icon`), and add it
to the table above.

## Start from the template

The quickest way to make a plugin is the open-source (MIT)
[plugin template](https://github.com/Sovra-AI/sovra-plugin-template). Choose
**Use this template**, make the copy public, change the example skill, and paste
the copy's address into **Add from GitHub**. Its source lives in this repository
at [`examples/plugin-template`](../examples/plugin-template), where a test checks
that it is added with every skill and file.

The template's **Check plugin** workflow runs the read-only repository check on
each push. Run it yourself on a local checkout with:

```sh
cargo run -p sovra-skills --example check_repository -- \
  /path/to/repository OWNER/REPOSITORY
```

It applies the same rules and the same code as **Add from GitHub** to the folder
(everything except `.git`, as it would be once pushed). It fails when nothing
can be added, or when anything would be left out, and names each item.
It lists the skills and suggested connections that would be added.

## This repository as a plugin

SovraHarness is itself a plugin, laid out like the template. Adding
`Sovra-AI/SovraHarness` from GitHub gives its
[date tools](#this-repository-is-a-code-plugin) and six skills, switched off:

| Skill | What it helps with |
| --- | --- |
| `add-a-sovra-feature` | A new command, helper, tool or connection, from `sovra-core` to the screen, including its Skills page entry |
| `change-sovra-screens` | Screen changes that follow the styling and responsive-layout rules |
| `fix-a-sovra-bug` | Reproduce, find the layer, write the failing test first, then fix |
| `finish-a-sovra-change` | Local tests through the built-in Development MCP server, the changelog and a gitmoji commit |
| `make-a-sovra-plugin` | Making a plugin from the template, with the import rules as a file it can read |
| `thank-you-note` | The template's example skill, which comes from `examples/plugin-template` |

The first five live in [`skills/`](../skills) and point to `AGENTS.md` and these
guides instead of copying them, so they are meant for a SovraHarness checkout.
`.claude-plugin/plugin.json` gives the description; `.claude-plugin/marketplace.json`
lets Claude Code install the same skills with
`/plugin install sovra-harness --marketplace Sovra-AI/SovraHarness` (Claude Code reads
only `skills/`, so it has five). A `sovra-skills` test runs the repository check on
this checkout without its `target` and worktree folders, and fails if any skill
would be left out.

## Plugins with code

A plugin can bring **tools**: small programs a helper calls to get an exact
answer, like counting the days between two dates. Their code is one WebAssembly
module that Sovra runs in a **sealed box**:

- It cannot see your files, your other programs, the clock, or anything else on
  this computer. Sovra gives it the tool's request. It can also ask for the
  pattern measures in the next paragraph, and nothing else.
- It can use the internet only if its plugin lists addresses, and then only those
  addresses, over HTTPS. A listed name that points at this computer or your local
  network is refused.
- Every tool call starts from a fresh copy and has a fixed budget of work
  (about a few seconds of instructions), a 45-second limit, 64 MB of memory,
  and at most eight internet requests. A tool that runs over is stopped and
  the helper is told why. Sovra also stops waiting after 60 seconds.

A switched-on plugin can ask about its own past steps. Sovra answers with
measures for steps that happen together, steps that follow, groups, a step that
fails more than the rest, a step that keeps happening or has changed or is out
of date, and the usual flow, plus whether similar steps succeeded or failed.
The answer is still only those measures and a status. It does not include the
original records, another plugin's activity, or anything excluded from this
use. The plugin cannot grant itself a wider look.
Asking does not teach a model or send the history off this computer. Plugin code
asks with the `sovra.mining` import. Sovra answers with the measures and a
status, or a short refusal. That import does not open files, start a program,
or use the network. The measures and the refusal are specified in
[Data mining](data-mining.md).

The top of the **Plugins** page sums this up in one line, with **How the sealed
box works** linking back to this section. In a narrow window or at large text
sizes the line is shorter and the button, **How it works**, sits under it.

**Turn on** for a plugin with code first shows what it adds and what it can
reach, in its card. Nothing runs until you choose **Allow and turn on**. The
card shows a **Tools** label, and **What's included** lists each tool. An update
that lets code run for the first time, or reach an address it could not reach
before, says so in its list of changes and comes back switched off, so you
approve the new access yourself. The same happens when the update adds an
interactive page, starts a new set of saved page data, or changes the plugins
it requires. An update that only changes the code or its
tools, with nothing new to reach, stays on: like browser extension permissions,
the question is asked again when access widens, because the code can still
reach only addresses its publisher already controlled and you already allowed.
Its list of changes still says the code changed. The runtime holds the same rule, not just the
page: a plugin with code is only switched on by an approval naming the exact
package you were shown (`PluginCommand::AllowCode` with its checksum), so a
plain switch-on from anywhere else, or an approval for an older version, is
refused.

Tools from switched-on plugins are offered to helpers in chats that may use your
connected services, the same way as tools from **Connections**.

The [WebAssembly sandbox guide](wasm-plugin-sandbox.md) follows a tool from
package approval through execution, including how a workspace calls it
and which limits Sovra applies.

### This repository is a code plugin

SovraHarness itself is the first one: paste `Sovra-AI/SovraHarness` into **Add
from GitHub** to get its date tools (count the days between two dates, find the
weekday of a date, and find the date some days before or after another). They
need no internet. The same plugin brings its skills too; see
[This repository as a plugin](#this-repository-as-a-plugin).

Its source is [`examples/code-plugin`](../examples/code-plugin), a small Rust
crate. `cargo xtask plugin-wasm` rebuilds the root `plugin.wasm` from it, and
`cargo xtask ci` checks that the committed file is exactly what the source builds
to. The build rewrites every absolute path, so the module names no one's computer.
It also normalizes Cargo’s host-dependent crate metadata for the WebAssembly
compilation, using the locked dependencies and each package’s name and version,
so macOS and Linux produce the same module. Native build scripts keep their
normal compiler arguments.

### Publisher contract: code (API version 2)

Put two files at the top of the repository:

```text
sovra-plugin.json   the tools, and any internet addresses the code may contact
plugin.wasm         the code: a WebAssembly module, at most 2 MB
```

```json
{
  "description": "Exact date sums.",
  "tools": [{
    "name": "weekday",
    "title": "Find the day of the week for a date",
    "description": "Use to find which day of the week a calendar date falls on.",
    "input_schema": {
      "type": "object",
      "properties": { "date": { "type": "string" } },
      "required": ["date"]
    }
  }],
  "network": []
}
```

| Field | Contract |
| --- | --- |
| `description` | Optional; used when `.claude-plugin/plugin.json` gives none |
| `tools` | 1 to 16 tools |
| Tool `name` | What the module receives: lowercase letters, digits and `_`, starting with a letter, at most 48 bytes, unique |
| Tool `title`, `description` | Plain words for people (at most 120 bytes) and for the helper deciding when to call it (at most 1000 bytes) |
| Tool `input_schema` | A JSON Schema object (`"type": "object"`), at most 16 KB |
| `network` | Up to eight host names, like `api.example.com`: lowercase, no scheme, port, path, wildcard or IP address, and not a local name such as `localhost` or `*.local` |

Unknown fields are refused. A repository with `sovra-plugin.json` but no root
`plugin.wasm`, or a manifest or module that breaks these rules, is not added at
all: code is never quietly dropped. A `plugin.wasm` without `sovra-plugin.json`
is never downloaded. The package Sovra stores has `api_version` 2 when it has code and no interactive
page, and carries the module in base64 with its SHA-256; older Sovra versions
refuse it. A package that also has an interactive page is API version 3. Catalog
packages cannot carry code.

The module's side, checked when the plugin is added and again before it runs:

- **Exports:** `memory`; `sovra_alloc(len: i32) -> i32`, which returns room for
  `len` bytes; and `sovra_call(name_ptr, name_len, args_ptr, args_len: i32) -> i64`.
  Sovra writes the tool name and its JSON arguments into memory from
  `sovra_alloc`, and `sovra_call` returns `(pointer << 32) | length` of a UTF-8
  JSON reply: `{"text": "…"}` for the answer, or `{"error": "…"}` for a sentence
  the helper can pass on. Replies are at most 256 KB.
- **Imports:** only from the module `sovra`. `log(ptr, len: i32)` writes a line
  to Sovra's log (32 lines per call, each at most 300 bytes).
  `mining(ptr, len: i32) -> i32` reads a JSON question (`text`, and optionally
  `experience`) of at most 8 KB. Sovra decides which plugin is asking. The
  question cannot name another plugin or a wider consent. The call returns the
  length of a JSON reply: `{"text"}` whose text is the measures and status, or
  `{"error"}` when the question is refused. `take_reply(ptr: i32)` copies that
  reply into memory from `sovra_alloc`. Mining does not need listed addresses,
  and the reply stays on this computer. With `network` addresses listed, also
  `fetch(ptr, len: i32) -> i32`, which takes a JSON request (`url`, and
  optionally `method` GET/POST/PUT/PATCH/DELETE, `headers` and a text `body` up
  to 256 KB) and returns the length of the JSON reply, `{"status", "body"}` or
  `{"error"}`. `take_reply` copies a fetch reply the same way. Redirects are
  not followed, replies are cut off at 1 MB, and
  headers such as `Host` and `Cookie` cannot be set (at most 32 headers).
  Requests ignore system proxy settings, use HTTPS on the default port only,
  and an address that leads to this computer or the local network,
  including IPv6 forms that carry such an IPv4 address (NAT64, 6to4), is refused.
  Each request stops after 15 seconds, or sooner if the call has less time left.
  Any other import, WASI included, is refused.
- **Limits per call:** 64 MB of memory, one memory, at most four tables,
  10,000 function-table entries, one instance, and a fixed instruction budget.
  A module that declares more cannot start.

[`examples/code-plugin/src/lib.rs`](../examples/code-plugin/src/lib.rs) is a
complete module in Rust, built for `wasm32-unknown-unknown`. The read-only
`check_repository` example also lists a repository's tools and what its code can
reach, and refuses a module Sovra would not run.

## Add from GitHub

Open **Plugins** (in the menu on the left), then **Your plugins** → **Add a plugin**.
Paste a repository address under **From GitHub** and choose **Add from GitHub**.
These forms all work: `https://github.com/owner/repo`, `github.com/owner/repo.git`,
`owner/repo` and GitHub's SSH address `git@github.com:owner/repo.git`.
Paste the repository's main address. A link to a folder or file inside it
(`/tree/…`, `/blob/…`) is refused.

Sovra reads the newest commit on the repository's default branch and takes:

- **Skills:** every `SKILL.md` in the
  [Agent Skills format](skills-and-file-knowledge.md#add-reusable-instructions),
  in any folder. Folders that start with a dot are skipped, except `.claude`.
  So are `node_modules`, `target`, `vendor` and `__pycache__`. Each skill's
  `name` must match its folder, apart from a `SKILL.md` at the repository root.
  When one skill name appears in two places, the first usable path in sorted
  order is used. A skill that can't be used (a file over 64 KB, a name that
  doesn't match its folder, unreadable frontmatter, or a name longer than 32
  characters) is left out and named in the message. The rest are still added.
  An optional `sovra-example` in a skill's `metadata` is the everyday request
  its **Skills** page card shows (one line, at most 200 bytes); without it, the
  card names the skill instead of showing its command.
- **Suggested connections:** servers in `.mcp.json` at the root and in the
  `mcpServers` object of `.claude-plugin/plugin.json` that have an HTTPS `url`.
  At most eight are kept. Servers that start a program (`command`) and plain
  HTTP addresses are left out, except this computer's own addresses
  (`localhost`, `127.0.0.1` and `::1`). **Set up connection** works as it does for
  catalog plugins.

Each skill also keeps the **text files in its folder**: reference documents,
templates, and scripts (kept as text only). Files inside a nested skill's
folder belong to that skill. Hidden files, `node_modules` and the like,
pictures and other non-text files, and files over 128 KB are left out. A skill
keeps at most 64 files, and a repository at most 1.5 MB of them; when there are
more, the smallest files are kept first, so every skill gets its short guides.
The rest are left out. The message gives the number left out for each skill. The skill's
instructions end with a list of its files, so the helper can read one when the
instructions mention it (`load_skill` with the skill name and the file's path
as `resource`). Files can only be read while the plugin is switched on.

`allowed-tools` does not grant tools, and nothing from the repository is run,
scripts included, except a `plugin.wasm` described by `sovra-plugin.json`, which
runs only in the sealed box (see [Plugins with code](#plugins-with-code)). The
title is `owner/repo`. The description comes from `plugin.json`, otherwise from
`sovra-plugin.json`, otherwise from `sovra-workspace.json`, otherwise from the
repository's GitHub description.

A repository is added **switched off**, like a catalog download, and is fixed
to the commit it was read at. The card says **From GitHub**, or **Made by
Sovra** for an official plugin. It does not show the commit. **Check for update** reads the newest commit again.
If the commit is the same, Sovra says it is up to date and downloads nothing
else. Otherwise it lists each skill and connection that the newer commit adds,
changes or removes, and any it would leave out. **Update** installs exactly what was listed and keeps the
on/off choice, unless the newer commit needs a fresh approval (new code or
addresses, a new interactive page or page-data version, or a changed set of
required plugins), in which case it comes back switched off. **Not now** keeps the installed copy. A repository that is
already added cannot be added a second time; Sovra says so before asking GitHub
for anything. Use **Check for update** instead.

### Your own private repositories

A private repository works once GitHub is connected on **Connections** (see
[GitHub](github.md)); nothing else changes. Sovra first reads every repository
without your GitHub connection. Only when GitHub answers "not found" does it ask
once more with your connection, and only a repository GitHub itself calls private
is then read with it, through GitHub's API. A public repository is never read
with your connection, and the plugin that is saved keeps no key. Signed out, a
private repository says to connect GitHub first. When your account can't see
it either, Sovra says so and suggests asking its owner for access. **Check for
update** and required plugins work the same way.

## Add from a folder on this computer

Making a plugin? Open **Plugins**, then **Your plugins** → **Add a plugin**, and choose **Choose folder…** under **From a
folder on this computer**, and pick the plugin's own folder (a checkout of its
repository works). Sovra reads it with exactly the same rules as **Add from
GitHub**, so what you see is what people get once you push it. `.git` is
ignored. The plugin is added **switched off** as `local/<folder name>`, and its
card says **On this computer**. Its code still needs **Allow** before it runs.
After you change the folder, **Check for update** reads it again and lists what
changed; **Update** takes exactly that. A plugin from a folder never points at
GitHub, so it can sit beside the same plugin added from its repository.

Files are downloaded six at a time from one shared queue, so one slow file
does not hold up the rest. Adding `anthropics/skills` (18 skills, about 240
files) takes one to two seconds on a typical connection. A skill file is read
from the package of the one plugin its skill belongs to, never by opening every
switched-on plugin.

Limits:

- Public repositories only. Requests are not signed in, so GitHub allows about
  60 an hour from one computer. Adding a repository makes three of those
  requests (the repository, its newest commit, then the file list). An
  up-to-date check makes the first two; a newer commit adds the file list as
  a third. File contents are downloaded from the commit's raw file addresses.
- Up to 32 skills per repository (catalog packages stay at 16), 64 KB per
  `SKILL.md`, and 8 MB for the whole plugin with its files and code (catalog packages
  stay at 512 KB and cannot include files). Every skill also counts toward
  Sovra's 256-skill total.
- Redirects are refused. A renamed or moved repository asks for its new
  address. A plugin stays tied to the repository address it was added from.
- A repository is identified as `io.github.<owner>.<repo>` (lowercased). That
  is a name, not proof of ownership. Trust comes from the repository you choose.

## Remove a plugin

Choose **Remove** to review cleanup while the plugin is still installed.
This works offline and with the plugin switched off. The review shows the
installed version's cleanup instructions, if supplied, and the connections
it suggested. Open **Connections** to remove a service you actually configured.
**Copy guide** keeps the instructions available after removal or on another
computer. **Guide me in chat** prepares an editable request for you to send.

If you used the plugin to set something up, check each computer involved.
For example, stopping a Computer Pool worker on one machine leaves the other
workers running. Save any job results first. If the publisher did not provide
a guide, Sovra shows general steps you can use with your setup history.

Choose **Click again to remove** to delete the local package, withdraw its
skills from future turns and discard its pending update. A turn already in
progress can finish with its original skill snapshot. Removing the package
does not execute the guide. You choose which external changes to undo.
If Sovra cannot delete unused package files it reports the problem and retries
when you reopen the app. You can add the plugin again later.

**For publishers.** To include a guide, add a normal skill named
`uninstall-plugin` to a catalog package or a GitHub plugin. Put the complete
teardown steps in its instructions. Name the affected machines, services,
credentials and data, how to undo each setup option, and how to verify the
result. The uninstall review displays that text without running commands.

## Use a catalog

Open **Plugins** (in the menu on the left), then **Your plugins** → **Add a plugin**, paste the full HTTPS address of `catalog.json`, and
choose **Load catalog**. No default publisher is configured. The last successfully
loaded catalog address is saved; leaving the address box empty loads that address.
Its plugins appear under **Available from this catalog**; use **Previous page**
and **Next page** to browse. The search box searches the current remote page
and all installed metadata; it is not a global remote search.

**Add** downloads a plugin switched off (**Update** when a newer version of
one you have is listed). **What's included** shows its skills
and suggested connections. **Turn on** makes its skills available in chat and
under **From plugins** on the Skills page, including automatic selection when the
description matches a request. **Turn off** removes those skills from future
turns; it does not interrupt a turn already using a snapshot of the skill library.

**Set up connection** opens the existing Connections form with the name and
address filled in. The person still chooses to connect and completes that
service's authentication. Connections have their own lifecycle: turning a plugin
off does not disconnect an independently configured service. Stop it in
**Connections**. A catalog package cannot contain credentials, shell commands,
binaries, installation scripts, or permission grants. Code comes only from a
GitHub repository, as described in [Plugins with code](#plugins-with-code).

Installed packages and their on/off choices work offline after restart. Failed
downloads, invalid packages and incompatible updates leave the installed version
and its choice intact. Updates preserve the on/off choice, except that an update
which gives code a new address, adds code or an interactive page, starts a new
set of page data, or changes required plugins comes back switched off. There
are no automatic updates. These API 1 catalog packages do not declare
dependencies; GitHub plugins can install a pinned dependency set, as described
in [Plugin dependencies](plugin-workspaces.md#required-plugins). To uninstall one, see
[Remove a plugin](#remove-a-plugin).

## Publisher contract: version 1

The authoritative parser and types are
[`sovra-core/src/plugins.rs`](../crates/sovra-core/src/plugins.rs).
The [example package](../examples/plugins/packages/weekly-planning-1.0.0.json)
and [example catalog](../examples/plugins/catalog.json) are checked in tests.
Unknown fields, repeated JSON fields, unsupported format versions and invalid
contents are rejected. All strings are UTF-8.

### Validate while authoring

The [version 1 JSON Schema](../schemas/plugins-v1.schema.json) describes both
packages and catalog pages, with reusable definitions for their entries, skills
and services. Associate it with those JSON files in your editor's settings for
field completion and structural validation. Keep the association in editor
settings: `$schema` is not an accepted field inside a plugin package or catalog.

Before publishing a collection, run the read-only check:

```sh
cargo run -p sovra-skills --example check_catalog -- \
  https://YOUR-ACCOUNT.github.io/YOUR-REPOSITORY \
  examples/plugins/packages
```

Exit status zero means the source packages and proposed catalog pages passed
the same preparation used by the catalog builder. A failed package identifies
its source path. The check leaves the source folder unchanged and creates no
publication folder, so it can run in a publisher's CI before deployment.

The schema catches field names, types, required contributions and array bounds.
The shared Rust parser also checks UTF-8 byte budgets, URL policy, unique plugin
IDs and skill names, and numeric version bounds. JSON Schema string lengths
count characters; they cannot replace the byte limits. Exact downloaded bytes,
checksums and catalog/package agreement are checked during publication and
installation. Contract tests validate the schema against its declared standard
and exercise both validators against the examples and invalid packages. The schema uses
[JSON Schema Draft 2020-12](https://json-schema.org/draft/2020-12/json-schema-validation).

### Version and extension rules

| Version | What it identifies | When to change it |
| --- | --- | --- |
| Package `version` | One immutable release of a plugin ID | Any change to the published package bytes, including descriptions and instructions |
| `schema_version` | The fields and structure of a package or catalog | A new field, contribution shape, or incompatible format change |
| `api_version` | What Sovra must understand to use a package | A new host capability or changed interpretation of existing contributions |

Version 1 accepts the `skills` and `services` contributions described below.
A new contribution needs its schema, core validation, runtime behavior and
contract tests implemented together before a publisher emits it. Bump the
relevant versions and preserve fixtures for supported older versions; do not
extend version 1 by putting executable behavior in instruction text or adding
unknown fields. A catalog can display an entry for a newer API, but the current
host will leave its download unavailable. Publishers targeting older hosts
should retain a compatible catalog URL while introducing a newer contract.

### Package

A package is one self-contained JSON document:

```json
{
  "schema_version": 1,
  "api_version": 1,
  "id": "io.github.your-account.weekly-planning",
  "version": "1.0.0",
  "title": "Weekly planning",
  "description": "Help choosing priorities and planning your week.",
  "skills": [{
    "name": "plan",
    "title": "Plan a calmer week",
    "description": "Turn your tasks into a manageable plan.",
    "instructions": "Ask what needs doing this week. Suggest three priorities and leave room for rest."
  }],
  "services": [{
    "name": "My planning service",
    "address": "https://service.example/mcp"
  }]
}
```

| Field | Contract |
| --- | --- |
| `schema_version` | File format version, currently exactly `1` |
| `api_version` | Host capability contract, currently exactly `1`; catalog entries for other APIs can be displayed but cannot be installed |
| `id` | Stable reverse-domain identifier, at least three dot-separated lowercase name segments, at most 128 bytes; use a namespace you control |
| `version` | Immutable `major.minor.patch`, each an unsigned 32-bit integer without leading zeroes; prerelease and range syntax are not accepted. That gap is on the [roadmap](roadmap.md) |
| `title`, `description` | Plain descriptions, required, at most 120 and 1000 bytes respectively; must match the catalog |
| `skills` | Up to 16 procedures; no aliases, actions, tool grants or filesystem resources |
| Skill `name` | Unique within the package; lowercase letters/digits joined with single hyphens, at most 32 bytes |
| Skill `instructions` | Nonempty text, at most 64 KiB, subject to the total package limit |
| `services` | Up to eight named HTTPS MCP addresses, configured separately through Connections |

At least one skill or service is required. Package size is at most 512 KiB.
Names and descriptions also pass Sovra's existing skill validation. Instruction
text remains lower-priority procedure guidance; it does not create capabilities
or bypass a tool's existing approval and access rules.

Skill command names are `plugin-<identity-hash>-<skill-name>`, where the hash is
the first 16 lowercase hex characters of SHA-256 of the plugin ID. Human titles
stay readable. The combined skill catalog checks every command for collisions,
including built-ins and personal skills. Plugin-owned skills are managed through
their package, not overwritten through the personal skill editor.

### Catalog pages

Each page has `schema_version: 1`, a `plugins` array, and optional `next` and
`previous` absolute page addresses (or `null`). An entry contains `id`, `version`,
`api_version`, `title`, `description`, `package_url`, and the lowercase hex
`sha256` of the **exact downloaded package bytes**. Whitespace changes require a
new checksum. Catalog pages contain no instruction bodies.

Each page is bounded to 128 entries and 256 KiB; there is no fixed page count in
the client. Only the current page is kept. Navigation retains the original
catalog address as publisher identity. Multiple catalogs can be used in sequence;
installed plugins remember their own originating catalog.

Addresses must be HTTPS without embedded credentials, queries or fragments.
HTTP loopback addresses are accepted for local development. Downloads reject
redirects. Connecting gives up after 10 seconds, a download that sends nothing
gives up after 20 seconds, and any one download gives up after 10 minutes.
Byte limits apply even when the server omits its content length. Publish direct JSON addresses.

An update must retain the plugin ID and originating catalog URL. Downgrades and
different bytes under an already-installed version are rejected. A checksum
detects mismatched downloads; it is **not** a publisher signature. Reverse-domain
IDs are names, not proof of domain ownership. Trust comes from the catalog the
person chooses and its HTTPS delivery. Keep catalog URLs stable.

## Build and host a catalog

Put the latest package for each plugin into a source folder, then run:

```sh
cargo run -p sovra-skills --example publish_catalog -- \
  https://YOUR-ACCOUNT.github.io/YOUR-REPOSITORY \
  examples/plugins/packages /tmp/sovra-plugin-site
```

The output directory must be new. The builder uses the app's actual validation,
rejects duplicate identities, sorts entries by title, writes immutable
`packages/<sha256>.json` files, and generates linked pages of 48 entries. A build
accepts up to 10,000 input files. It reads one package at a time rather than
holding all instruction bodies in memory. Copy the generated output into the
catalog repository's publishing folder, preserving the `packages/` directory.
The example's placeholder addresses are replaced by the supplied base URL.

Configure that repository's **Settings → Pages** to publish its chosen branch
folder or a GitHub Actions artifact. GitHub supports branch publication from the
root or `/docs`; Actions can publish the generated artifact directly. See
[GitHub's publishing-source instructions](https://docs.github.com/en/pages/getting-started-with-github-pages/configuring-a-publishing-source-for-your-github-pages-site).
The app needs the final `<base-url>/catalog.json` address, not the repository URL.
No repository is created or published by the builder.

Publish packages before the catalog that references them, and keep old package
URLs available while clients may still have earlier catalog pages. Publish a new
version for every package change. A catalog deployment should replace its pages
together so page navigation does not mix releases.

## Scaling and boundaries

| Layer | What grows, and how it is bounded |
| --- | --- |
| Discovery | Paged metadata, no startup network crawl and no eager package downloads |
| Installed inventory | Up to 4096 entries and an 8 MiB private JSON index; the UI renders 20 installed entries at a time |
| Package storage | Separate immutable files named by checksum; updates replace the index atomically, not every installed package |
| Activation | Only enabled package contents enter the skill catalog; Sovra's existing 256-skill limit includes built-in and personal skills, and activation fails clearly if that budget is exceeded |
| Failure isolation | A damaged active package is reported and omitted at startup while installed controls remain available to turn it off |
| Updates | Explicit, serialized, checksum-verified and identity-bound; there is no rollback UI |
| Cache collection | After install, update or removal, Sovra deletes unreferenced regular `<sha256>.json` files. The index and unrelated files stay in place. Incomplete uninstall cleanup is reported and collection runs again on startup or skill refresh. |

Core owns validation, identity rules, commands/events and the UI reducer.
`sovra-skills` owns private storage and publisher filesystem IO behind the core
`PluginStore` port. It reuses the existing bounded file helpers rather than
adding another archive extractor. `sovra-runtime` owns bounded HTTP downloads and
one serialized library worker; shutdown cancels its task. `sovra-app` supplies the
plugin storage path once. The UI sends commands and renders events.

Version 1 established that boundary; API version 2 adds sealed-box code from
GitHub repositories on top of it. Code `sovra-wasm` runs behind the core
`PluginCodeEngine` port, which `sovra-app` supplies; the runtime keeps the set of
switched-on code plugins current and owns their network gate. Dependency
solving, signed catalogs, code in catalog packages, global remote search and
multi-catalog discovery need explicit contracts and tests before being
supported. Follow the version and extension rules above when adding them.
