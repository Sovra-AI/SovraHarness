# Interactive plugin workspaces

A plugin workspace is a packaged interactive page inside Sovra: a chart, planning
board, calculator or other focused tool. Ordinary skills and saved artifacts keep
their existing behavior. Saved HTML is still previewed as source or opened in an
external browser; saving an artifact never makes it an executable plugin.

Open **Skills → Add extra tools, charts and planning boards → Try the example**,
or send `/plugins` or `/workspaces` in Chat and choose **Open Plugins**.
**Try in chat** prepares the shortcut for you. In Plugins, try **Sample price
chart** or **Project board**.
These examples are included in Sovra and need no account, model or download.
Review the permission card, choose **Allow and turn on**, and the sample opens.
The price chart uses invented companies and prices; it has no trading or brokerage
connection. The project board demonstrates the same host with an unrelated task.

For another plugin, add its public GitHub repository, review what it brings, turn
it on, and choose **Open workspace**. The person installing it needs no compiler,
Node, package manager or local web server. Publishers bundle their page in advance.

Sovra owns the surrounding controls, permission review, saved data and recovery.
**Back to Plugins** (**Back** in a narrow window, where the toolbar keeps to one row
so the page keeps its room) returns to the library. **Reopen** creates a fresh view of the
currently approved package. Both happen at once when the page has saved everything;
otherwise Sovra asks first, so a draft is never lost by accident.
The page fills the pane below these controls and never covers them. In a small
window with large text the controls shorten to stay on one row, so the page keeps its
room. While a Sovra
dialog, the notification list or the menu drawer is open, the page steps aside and
comes back unchanged afterwards.
**Save a copy** appears once the page has saved something. It puts the workspace's last saved data in saved work as JSON. It
waits for the ordinary artifact-save result and does not execute that copy.

## What a workspace can reach

A workspace is someone else's code, so it runs in a sealed box. **Sealed box** in
its toolbar says so and opens this section.

- It cannot reach the internet, open other web pages, download files or use the clipboard.
- It cannot see your files, your accounts or other plugins.
- It can keep one small set of its own details on this computer, such as a draft.
- It can ask Sovra to run only the tools its plugin brings, which you approved with
  **Allow and turn on**. A tool that contacts a website can reach only the sites
  listed when you allowed it.
- Turning the plugin off or removing it stops the page straight away.

The rest of this page is for people who make workspaces.

## Install once, open from Skills

Install a plugin from **Plugins** and review its requested access. Its workspace
appears automatically on **Skills** with **Open workspace** and a stable
`/plugin-<identity-hash>-workspace` shortcut. The hash is the first 16 lowercase
hex characters of SHA-256 of the plugin ID. Both open the installed page directly;
no model, prompt or second installation is required. The plugin template includes
a market workspace with fictional sample prices, candlesticks, indicators and notes.

Paired native iOS and Android phones list the same skill and render the same verified
HTML, CSS and JavaScript locally. Saves and approved tool calls remain on the paired
computer, which must be running with phone access enabled. The phone never receives
credentials or arbitrary host commands. Read and save use the same state revision as
the desktop, so simultaneous views cannot silently overwrite each other.

Leaving or reopening asks before discarding unsaved fields. A disconnected phone
keeps its visible draft and does not replay writes. Reconnect and explicitly reopen
when ready to load the last saved copy. Updating, disabling or removing the plugin,
revoking phone access or closing its connection invalidates the phone's workspace.

## Publisher contract: API 3

Put `sovra-workspace.json` at the repository root. The workspace can stand alone;
it needs no dummy skill or WebAssembly module. To offer tools as well, include
the existing [API 2 code manifest and module](plugins.md#publisher-contract-code-api-version-2).
The assembled package uses `api_version: 3` whenever it carries a workspace.

```text
sovra-workspace.json
workspace/
  index.html
  app.js
  styles.css
```

The manifest fields are:

| Field | Meaning |
| --- | --- |
| `api_version` | Exactly `3` |
| `title` | A short, plain-English name |
| `description` | What the page helps the person do |
| `entry` | An included HTML path, such as `workspace/index.html` |
| `state_version` | A positive integer naming this version's data format |
| `assets` | An object mapping each included path to its lowercase SHA-256 digest |

Use the [workspace manifest schema](../schemas/plugin-workspace-v3.schema.json)
while authoring. The core validator additionally checks byte limits, safe paths,
case collisions, an included entry point and exact checksums. Unknown fields are
rejected. The old catalog format remains API 1; it cannot download executable UI.

Only listed files are fetched, all at the same Git commit. There can be at most
64 files, 512 KB per file and 2 MB together. Supported files are UTF-8 HTML,
JavaScript (`.js` or `.mjs`), CSS, JSON, SVG and text. Paths start with
`workspace/` and use only ASCII letters, digits, and `/`, `_`, `-` or `.`;
absolute paths, dot segments, hidden components, encoded separators, queries,
fragments, Windows reserved names and symlinks are refused. A missing, oversized or changed file
fails the whole install. No scripts run while a package is being checked.

Use external scripts and local stylesheets, as the examples do. Inline scripts,
`eval`, workers, frames, form submissions and remote assets are blocked by the
host policy. Bundle libraries and their notices; do not load a CDN or remote font.
The two [example bundles](../examples/plugin-workspaces/) use no third-party chart
library. `python3 examples/plugin-workspaces/build.py` refreshes their shared CSS
and manifest hashes after editing. This is a publisher step, never an installer step.

## Small, versioned bridge

Sovra injects a frozen `window.sovra` object before the page's scripts:

```js
const saved = await sovra.readState();
let revision = saved.revision;
const updated = await sovra.saveState({ note: "Keep this" }, revision);
revision = updated.revision;
const answer = await sovra.callTool("declared_tool_name", { question: "Example" });
```

`readState` and `saveState` return `{ revision, value }`. `value` must be a JSON
object no larger than 64 KB. Save includes the revision read by that view. A
conflict leaves both the newer saved value and the current onscreen draft intact;
the page must explain it and preserve the draft. Writes are private and atomic.
Unreadable data is kept and reported, never replaced with an empty object.

`callTool` calls tools declared by the approved package's WebAssembly module or
explicitly allowed tools of its pinned, approved dependencies using `alias.tool`.
It does not route through a model or expose arbitrary Sovra commands, unrelated
plugins, an account credential store or filesystem paths. Arguments are a JSON
object no larger than 16 KB; the tool is responsible for its domain-specific
validation. A successful call returns that tool's text, at most 64 KB. The
module still answers with `{"text":"…"}` or `{"error":"…"}`; an error fails the
call. The [WebAssembly sandbox guide](wasm-plugin-sandbox.md) explains
how Sovra runs the tool and returns its result to the page.
Any network access uses the existing checked HTTPS
host broker, with cancellation tied to the workspace. This bridge does not add
authenticated stock feeds, broker orders or other account connectors.

### Say when something is unsaved

Sovra asks before leaving when the person has typed, clicked or pressed a key
since the last successful `saveState`. A page that saves by itself can be exact
instead: `sovra.setUnsaved?.(false)` after everything is saved, and
`sovra.setUnsaved?.(true)` while a draft is not. The last value wins. If the page
does not answer within 0.4 seconds, Sovra asks.

### Optional enterprise stats (Alpha)

`await sovra.prepareStats({ tasks_completed: 12 })` queues a native preview in
Settings. The person signs in to their chosen server and explicitly chooses
**Send stats**. No key is exposed to the plugin, and preparation performs no upload.
An optional `stats_server` root URL in the workspace manifest suggests a destination.
See the [alpha sign-in and stats contract](login-and-server-alpha.md) for limits,
the server API and recovery behavior. No enterprise server is bundled or exercised.

The wire envelope is version `1`, a positive `request_id`, and one `action`:
`read_state`, `save_state`, `call_tool` or the alpha `prepare_stats`. Identity and permission come from the
view that sent the request. A page cannot name another plugin or session in its
message. Unknown fields and actions are refused. At most four sessions are open,
one action runs per session, and at most two workspace tools execute concurrently.
The injected helper serializes calls. After an unanswered request times out, it
requires reopening before another change; it does not silently retry side effects.
The native callback independently limits each browser to one unanswered message
before it reaches Sovra's command queue. Sending another early, or exceeding the
message size limit, closes the session. Calling the raw browser IPC cannot bypass
that limit.

## Theme, layout and accessibility

The host supplies the current native colors as `--sovra-background`,
`--sovra-foreground`, `--sovra-muted`, `--sovra-muted-foreground`, `--sovra-border`,
`--sovra-primary`, `--sovra-primary-foreground`, `--sovra-chart-one`,
`--sovra-chart-two`, `--sovra-positive` and `--sovra-negative`. It also sets root text size, color scheme and
`data-reduce-motion`, and dispatches `sovra-theme` on changes. Theme values come
from the native design system, not an independent browser theme.

One CSS pixel is one Sovra pixel on every display, including monitors with a
fractional scale such as 142%. `devicePixelRatio` is the display's real scale, so a
canvas sized with it is sharp.

Use semantic HTML controls with visible labels, keyboard focus, status messages
and alternatives to graphics. Adapt to the containing pane and use rem-based
spacing. Keep advanced controls behind **More tools**. Check the minimum window,
a wide window, both themes and 200% text. A permission granted to execute an
interface does not establish that the publisher's HTML is accessible.

## Lifecycle and platform boundary

Turning a plugin off, removing it or accepting an update revokes existing
workspace sessions before waiting for the plugin worker. New requests stop and
in-flight network requests are cancelled. Code already executing without IO can
finish within its existing sandbox budget. Closing a view does not cancel an
external operation that a service already accepted.

Saved data is scoped to the plugin ID and `state_version`, outside the immutable
package cache. Removing a package keeps that data and saved artifacts. Changing
`state_version` starts a separate data namespace and requires renewed approval;
the old namespace stays intact. There is no automatic data migration. A publisher
must keep a data version backward compatible. Update review identifies interface
and data-version changes. A runtime crash offers **Reopen** and keeps saved data.

The native adapter uses [Wry 0.58.2](https://docs.rs/wry/0.58.2/wry/) directly
through GPUI's window handle, preserving the pinned GPUI version. Child views are
supported on macOS, Windows with WebView2, and Linux with WebKitGTK under X11.
Windows installers declare the WebView2 prerequisite and can install it when
missing; standalone executables rely on an existing runtime.
Wry's child-view API does not support a non-GTK Wayland parent; Sovra reports the
unsupported setup rather than pretending a browser opened. Linux build setup
installs `libwebkit2gtk-4.1-dev`; installed Linux systems need the corresponding
WebKitGTK 4.1 runtime, including when using the current AppImage. Missing shared
libraries can prevent Sovra from starting at all. Follow the
[Linux build steps](getting-started.md#build-from-source) before
launching the AppImage. Browser state is ephemeral;
durable workspace data belongs
to the checked host bridge.

The native view disables downloads, new windows, the clipboard, browser
permission grants and navigation after its initial entry page. Use the native **Reopen** control for a
fresh document and session; an in-page reload cannot reuse the old bridge.
Every served asset receives a restrictive
Content Security Policy, no-referrer and no-sniff headers. The host also removes worker and WebRTC constructors, and page storage
(`localStorage`, `sessionStorage`, `indexedDB` and `caches`), at document start. Browser security depends on the
installed system engine; header checks alone do not establish sandbox isolation.
Native overlays, focus, input methods, accessibility, network denial and process
recovery need real-platform verification in addition to headless tests. Outstanding
platform work is tracked only in the [roadmap](roadmap.md).

## Browser regression checks

With Python Playwright and Google Chrome already installed, run:

```sh
python3 examples/plugin-workspaces/test_browser.py
```

This uses isolated headless browser contexts, the shipped assets and injected
bridge, and the production Content Security Policy. All requests are intercepted;
the test creates no server and uses no accounts or live prices. It exercises
add/move/save/reopen, save failure and retry, delayed loading, accessible controls,
keyboard focus after moving a task or changing the watchlist,
compact, intermediate and wide panes, both themes, enlarged text, inert saved text, blocked
network access, and practice orders that cancel, buy, reject an oversell and sell. Its in-memory host replaces only the persistence boundary.

These checks complement `cargo xtask ci` and Development MCP verification. They
do not verify Rust persistence, permission enforcement, native browser embedding,
WebKit/WebView2 behavior, platform keyboard routing or native overlay ordering.

## Required plugins

A GitHub plugin can include `sovra-dependencies.json` with `schema_version: 1`, its
semantic `version`, and a `dependencies` array. Each dependency declares a unique
`name`, a `repository` object (`owner`, `name`), exact `version`, immutable 40-character
`commit`, complete `network` host budget (including descendants), and its `tools`.
The workspace calls a declared tool with `sovra.callTool("name.tool", arguments)`.

The host resolves at most 16 packages and 32 MB together, validates the complete
graph, pins each dependency to its commit, and saves the installed library once.
A download, cycle, missing tool, permissions mismatch or version conflict leaves
the installed library unchanged. Packages start off; one exact-package review
enables the complete closure. A parent update can advance a provider to a newer semantic version in the
same reviewed transaction. If another installed workspace still pins the older
provider, the host reports a conflict and keeps both unchanged. Direct provider
updates cannot bypass their dependents. Removing a workspace keeps reusable dependencies and saved data.

The [trading plugin](https://github.com/Sovra-AI/sovra-trading-plugin) demonstrates
this contract with separate currency and Yahoo import providers. Currency rates
are daily reference data; stock CSVs are historical imports. Neither is labelled
as live brokerage data, and practice orders never leave the workspace.
