# How Sovra runs WebAssembly plugin tools

Yes, an interactive plugin workspace uses **HTML** for its page structure and
**CSS** for styling. JavaScript handles interaction, and a system webview renders
the page inside Sovra. The surrounding controls, including the permission
review, use native GPUI. **WebAssembly (Wasm)** is the optional tool code. It
receives a tool name and arguments and returns a result as text or an error.
A plugin can ship a workspace, Wasm tools, or both.
[Interactive plugin workspaces](plugin-workspaces.md)

For example, a workspace can use HTML for a date field, CSS for the layout and
JavaScript for the **Find weekday** button. The button can send the date to a
Wasm tool through `sovra.callTool`. When the tool answers, JavaScript puts the
answer in the page. The same tool can also be offered to a helper in an eligible
chat. [Date tool source](../examples/code-plugin/src/lib.rs)

## Which part does what

| Component | Responsibility |
| --- | --- |
| Native Sovra UI | Shows package contents and access, asks for approval and hosts the workspace pane. |
| System webview | Displays the packaged HTML, CSS and JavaScript under the workspace's browser restrictions. |
| `sovra-core` | Defines the package format, validates declarations, checks approval and defines the `PluginCodeEngine`, `LoadedCode` and `CodeHost` interfaces. |
| `sovra-runtime` | Loads enabled packages, registers available tools, routes calls and applies host policy to network requests and activity queries. |
| `sovra-wasm` | Uses the Rust `wasmi` interpreter to validate and run Wasm, meter execution, limit memory and copy bytes across the guest boundary. |
| Guest module | Implements the tool and any logic needed to turn its inputs into an answer. |

The desktop app supplies `WasmCodeEngine` at startup. A **guest** is the
plugin module running inside the interpreter. The **host** is Sovra, which
creates the instance, supplies arguments and provides the small set of functions
the guest can call. The Wasm interpreter is embedded in Sovra's process. The
boundary rests on Wasm memory isolation, interpreter limits and the host
functions Sovra chooses to expose. The workspace webview has its own separate
browser restrictions and bridge. [App composition](../crates/sovra-app/src/main.rs) ·
[Core interfaces](../crates/sovra-core/src/plugins/code.rs) ·
[Interpreter](../crates/sovra-wasm/src/lib.rs)

## From repository to runnable tool

1. **Collect the package.** A code plugin publishes `sovra-plugin.json` and
   `plugin.wasm` at the repository root. The manifest describes 1–16 tools,
   their argument schemas and up to eight HTTPS host names. The module can be
   up to 2 MiB and the manifest up to 64 KiB. When installing from GitHub,
   Sovra reads the selected commit and fetches the files at that commit so
   the manifest and module come from the same revision. A manifest with a
   missing module fails the add. Code-only packages use package API 2,
   and packages that also carry a workspace use API 3. The API 1 catalog
   package format excludes Wasm tools.
2. **Check the declarations and bytes.** Core checks the manifest fields,
   declared tools and host names, the module size and header, and its
   import/export names and kinds. Sovra stores the module as base64 and
   records its SHA-256 inside the assembled package. The installed entry
   also records a SHA-256 of the entire package. The module checksum
   identifies the code bytes, while the package checksum binds those bytes
   together with the tool declarations, network list and other package
   content. These checks establish which bytes were read and stored. Trust
   in the publisher and what the tool will do is a separate judgment.
3. **Review and enable.** **Turn on** shows the tool names and what the
   plugin can reach. **Allow and turn on** sends the plugin ID and the
   reviewed package checksum to the runtime. If the installed checksum
   changed while the review was open, approval fails and the person must
   review the current package. The ordinary enable command refuses API 2
   and API 3 packages. An update requires fresh approval when it introduces
   code, adds a network host or triggers the workspace or dependency
   approval rules. A code change inside the already approved access can
   keep an enabled plugin on. The update review still shows the change.
4. **Prepare the interpreter.** The runtime reads the enabled package,
   checks its integrity and prepares a `LoadedCode` handle. When loading a
   module, `wasmi` validates the binary and Sovra checks that its imports
   are allowed functions and its required exports have the expected kinds.
   The interpreter then prepares a linker with the permitted host functions.
   Exact callable signatures are enforced during linking and typed export
   lookup when a call starts. A reusable loaded handle holds the module and
   linker. Each invocation creates its own store and instance.

[Package format and approval](plugins.md#publisher-contract-code-api-version-2) ·
[GitHub loading](../crates/sovra-runtime/src/plugins/github.rs) ·
[Package verification](../crates/sovra-core/src/plugins.rs) ·
[Runtime loading](../crates/sovra-runtime/src/plugins/code.rs)

## How one invocation moves through the sandbox

**From chat.** Sovra offers enabled plugin tools to chats with access to
connected tools. Their service IDs have a `plugin:` prefix, which the
runtime's tool router uses to select the Wasm path. The router looks up the
currently available plugin before starting the call. The guest receives the
selected tool name and the arguments for that call. The runtime keeps the chat
session and plugin routing information on the host. [Chat tool registration](../crates/sovra-runtime/src/lib.rs) ·
[Tool router](../crates/sovra-runtime/src/plugins/code.rs)

**From a workspace.** The page calls `window.sovra.callTool(name, arguments)`.
Sovra binds the message to the open view's grant and checks that its package
is still enabled and matches the approved checksum. It checks the requested
tool against the package's declarations. An `alias.tool` call additionally
has to match a tool the parent explicitly lists for an enabled, pinned
dependency. The view provides a tool name and arguments. The host selects the
target package. The workspace path can invoke a tool directly without a model.
[Workspace action handler](../crates/sovra-runtime/src/plugins/workspace.rs) ·
[Workspace bridge contract](plugin-workspaces.md#small-versioned-bridge)

The ABI, or binary calling convention, has three required exports.

| Export | Role during a call |
| --- | --- |
| `memory` | The guest's linear memory, a contiguous byte region addressed by Wasm offsets. |
| `sovra_alloc(len: i32) -> i32` | Reserves space inside that memory and returns its byte offset. |
| `sovra_call(name_ptr, name_len, args_ptr, args_len: i32) -> i64` | Dispatches to the named tool and returns the byte offset and length of its reply packed into a single value. |

For a call such as `weekday` with arguments `{"date":"2026-12-17"}`,
Sovra serializes the arguments to JSON. On a blocking worker, it creates a
store with limits and a per-call host object, then instantiates the module.
Module initialization, including a Wasm start function if present, runs at
this point. Sovra calls `sovra_alloc` twice and copies the UTF-8 bytes of the
name and JSON into the resulting regions. The lengths are byte counts and
the strings need no trailing zero. The input schema describes the arguments
to callers, and the tool validates the values its computation requires.

After `sovra_call` completes, Sovra treats the returned 64 bits as an unsigned
bit pattern. The high 32 bits are the offset and the low 32 bits are the
length. It checks the length before allocating its reply buffer and asks
`wasmi` to copy the given range from guest memory. Out-of-range offsets fail.
The result is decoded as UTF-8 JSON. The date tool returns
`{"text":"17 December 2026 is a Thursday."}`.
`{"error":"…"}` reports a tool failure, with the message limited to 1,000
characters. Invalid JSON, two string outcomes, or the absence of a string
outcome produces a plugin-contract error. A workspace receives the successful
text as a string for its own UI to display. At the end of the call the instance,
memory and host reply buffer go away. Initialization runs again on the next call.
[Call and memory handling](../crates/sovra-wasm/src/lib.rs) ·
[Working Rust example](../examples/code-plugin/src/lib.rs)

## What the guest can ask Sovra to do

Sovra links functions only in the `sovra` import namespace. The guest gets no
WASI interface, so it has no direct API for filesystem access, environment
variables, clocks, operating-system randomness, subprocesses or sockets.
Additional capabilities require explicit host implementations. As a result,
a date tool that needs a date must receive it as input.

| Import | What crosses the boundary |
| --- | --- |
| `sovra.log(ptr, len)` | Guest-supplied bytes go to the app's debug log. Sovra limits the call to 32 logged lines and at most 300 bytes per line. |
| `sovra.mining(ptr, len) -> i32` | Sovra reads an activity-pattern question of up to 8 KiB and returns the byte count of a buffered JSON answer. |
| `sovra.fetch(ptr, len) -> i32` | With hosts declared, Sovra accepts a JSON HTTPS request and returns the byte count of a buffered JSON response. |
| `sovra.take_reply(ptr)` | Sovra copies the pending mining or fetch response into guest memory at the supplied offset and consumes it. |

For mining or fetch, the guest receives a length, allocates that many bytes
and calls `take_reply`. There is one pending response slot per invocation.
The next mining or fetch request replaces any unread response. The host
checks the bounds on each copy. A malformed request and many broker
refusals return a JSON error the guest can handle. Invalid memory accesses
and exceeding the fetch count can stop execution directly.

For mining, the runtime supplies the plugin identity. The guest submits text
and an optional experience question. The host applies consent and scope and
returns measures and status derived from eligible activity, such as repeated
steps or which steps tend to follow each other. It excludes raw records,
another plugin's private activity and excluded data. The mining import is
local. A module that also has network access can choose to send information
it already has to an allowed destination.
[Interpreter host functions](../crates/sovra-wasm/src/lib.rs) ·
[Activity scope and consent](data-mining.md)

## How the HTTPS broker applies consent

The module cannot create a socket. `sovra.fetch` passes a request to a
host-owned HTTPS client, which applies the current package's host list on
each request. The request must use an exact listed host over HTTPS on the
default port, with no credentials embedded in the URL. The broker accepts
GET, POST, PUT, PATCH and DELETE, up to 32 headers and a text body up to
256 KiB. Header names and values are bounded, and the guest cannot set
reserved headers such as `Host`, `Cookie` or `Proxy-Authorization`.

The client disables redirects and system proxies. Its DNS resolver filters
out disallowed network addresses before returning candidates to the client,
including loopback, private and link-local addresses and the embedded
address forms covered by the filter. If no usable address remains, the
request fails. Each call can invoke the fetch import at most eight times.
Each request gets at most 15 seconds, reduced when the runtime's overall
deadline is nearer. The JSON response carries the HTTP status and text body.
A response body over 1 MiB fails, and invalid UTF-8 in a within-limit body is
replaced during text decoding. A valid HTTP response can carry an
error status, which the tool can interpret.

Approving a host allows the plugin to choose the path, request contents and
allowed method for that host. An approved service can receive data passed
to the tool and can act on a request it accepts. External requests, app logs
and data the workspace saved through its state bridge have lifetimes
independent of guest memory.
[Request and address validation](../crates/sovra-core/src/plugins/code.rs) ·
[HTTPS client and DNS resolver](../crates/sovra-runtime/src/plugins/code.rs)

## Limits, timeouts and recovery

| Limit | How Sovra applies it |
| --- | --- |
| 64 MiB of linear memory | The store allows one memory. An oversized initial allocation fails to start. A `memory.grow` above the cap returns the Wasm failure value so the guest can handle it. |
| One instance, four tables, 10,000 entries per table | The store checks declared resources and bounds table growth. The memory cap concerns guest linear memory. Sovra also allocates host-side structures and buffers. |
| 256 KiB input and 256 KiB output | The tool name and serialized arguments share the input cap. The serialized final reply has its own cap. Workspace tool calls additionally cap arguments at 16 KiB and returned text at 64 KiB. The fetch-response buffer has its own separate limits. |
| 2 billion wasmi fuel units | Initialization, argument allocation and tool execution draw from the same budget. Fuel is interpreter accounting for work. The time it represents depends on what the module does and on the machine. |
| 45-second interpreter time budget | The clock starts before instantiation. Sovra checks it after startup and argument allocation, then when replenishing fuel during the tool body. The usual refill is 50 million fuel units, with larger grants possible when needed for the pending operation and the budget allows them. |
| 60-second runtime wait | The caller receives a timeout if the blocking worker has not answered. The runtime attempts to abort the task and discards late results. Tokio cannot preempt a blocking worker that has already started. |
| Two concurrent workspace tool calls | The workspace path holds a worker slot through the blocking call, even if the workspace closes while it runs. |

Elapsed-time enforcement is cooperative. A check runs at the specified
boundaries, so the 45-second budget is an execution policy enforced at those
checkpoints. Network waits
have their own bounds. When a workspace closes or its grant is revoked,
the runtime rejects further workspace actions, cancels brokered network
waits and discards results for the closed session. Compute already under
way uses the interpreter's existing limits to finish or stop. A request
already accepted by a remote service can still take effect.

Sovra reports a malformed module, a failed startup, spent fuel, an
oversized reply, or a tool-reported error through the calling surface.
A fresh invocation gets a clean instance, so a trapped call leaves no
half-updated guest memory for a retry. Persistent effects still depend on
what the prior call did through the host. If a workspace reports after an
update that its tools are no longer available, **Reopen** obtains a new
view of the approved package. [Execution limits and error mapping](../crates/sovra-wasm/src/lib.rs) ·
[Workspace lifecycle](plugin-workspaces.md#lifecycle-and-platform-boundary) ·
[Security assessment](security-assessment.md)

## Where to verify the behavior

- The interpreter tests exercise rejected imports, fresh instances, fuel and
  elapsed-time limits, memory and table limits, malformed or oversized
  answers, and the real date-tool module. [Interpreter tests](../crates/sovra-wasm/src/tests.rs)
- The runtime tests cover package activation, tool availability and broker
  policy. Workspace integration tests exercise permissions, tool calls and
  saved state through the runtime. [Runtime tool tests](../crates/sovra-runtime/src/plugins/code.rs) ·
  [Workspace integration tests](../crates/sovra-runtime/tests/plugins/workspaces.rs)
- For the authoring contract and example package, start with the publisher
  docs. The repository's date tools provide a small example with an empty
  network allowlist. [Publisher contract](plugins.md#publisher-contract-code-api-version-2) ·
  [Example manifest](../sovra-plugin.json)
