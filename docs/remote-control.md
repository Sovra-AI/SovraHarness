# Phone-control protocol and reference client

The desktop implements encrypted remote control, pairing, remembered phones,
inspection, screenshots, and native input. A command-line reference client is
included. The phone apps live in their own repositories,
[SovraiOSNative](https://github.com/Sovra-AI/SovraiOSNative) and
[SovraAndroid](https://github.com/Sovra-AI/SovraAndroid), and share one Rust
transport crate. There is no push-notification service: phones read the bell's
list with a `notifications` data request while connected
([Notifications and updates](notifications.md#phones)). This guide documents
the desktop protocol they implement.

## Install the phone app

In Sovra on Windows, macOS or Linux, open **Connections** (scroll to **Sovra on your
phone** at the bottom) and choose **Install on Android** or **Install on iPhone or iPad**. You can also open
the matching skill or use `/install-android` or `/install-iphone`. Chat checks the
latest stable public release and shows a code to scan with your phone's camera.
If you can't scan it, choose **Copy install link** and open the link on your phone.
This flow works without a cable or a GitHub account. Connections, Skills and Chat
mark installation as untested on a real phone.

Follow the install prompt on your phone. Android uses Google Play when the official
release links to it. A direct Android download may ask you to allow installation
from your browser. On iPhone or iPad, Apple handles the install through the App
Store or TestFlight. Once Sovra is installed, choose **Pair my phone after installing**
and scan the new pairing code inside the Sovra app. This is when the phone gains
access to your computer.

Chat says when an install is unavailable or the check fails. Choose **Check again**
to retry. If you already have Sovra on your phone, choose **Pair a phone with Sovra
installed**. **Back to chat** returns you to your open conversation and draft.

### Publish an installable release

- [Android releases](https://github.com/Sovra-AI/SovraAndroid/releases) can link to
  the live Play listing with the exact line
  `Sovra Android install: https://play.google.com/store/apps/details?id=ai.sovra.remote`.
  To distribute directly, publish a production-signed, standalone
  `sovra-android.apk` on the latest stable release. Use a distribution key that
  preserves updates and check that the APK works on a supported phone. A Play
  upload key and a Play app-signing key can be different.
- For iPhone and iPad, publish the native build through Apple, then publish the
  matching release record in the [public SovraiOS repository](https://github.com/Sovra-AI/SovraiOS/releases).
  In its release notes, put one line starting with `Sovra iOS install: `
  followed by the live App Store URL in the form `https://apps.apple.com/app/id123456789`
  or the public TestFlight invite in the form `https://testflight.apple.com/join/AbCd1234`.
  Verify the link on a phone without developer access. TestFlight links need an
  active build and available tester places. Use the App Store for general distribution.

Publish these records after the linked build is available. Drafts and prereleases
are excluded from the latest-release lookup. The desktop only hands off the link
and cannot confirm whether the phone completed the install.

A paired phone can submit messages in [project chats](projects.md#run-the-project-from-chat).
Confirm new file or folder paths on the computer. Start recordings and manage their local folder there too. Pairing
does not grant a phone permission to start desktop capture.

## Enable and stop access

Open **Skills → Use Sovra from your phone** or send `/remote-control` in Chat
and choose **Open phone pairing**. The action
works without a model and opens the pairing card. The computer must be running
Sovra. Pairing is explicit; remembered clients can reconnect while access
is enabled.

On each computer, open **Settings → This computer**. Enter a **Computer name**
like **Home** or **Work** and choose **Save name**. This changes the name in
Sovra only. Saving it works even with phone control off. If saving fails, your
previous name stays in use. Correct the name or retry the save.

Under **Use Sovra from your phone**, choose **Start phone control** if needed.
If another phone is already paired, choose **Pair another phone**.
If a code is showing when you save a name, scan the new code. Leave the name
blank and save to use the default or pair with an older app.

On Android or iPhone, tap the computer name and choose **Add a computer**.
Scan the code on the other computer. Tap the name again to switch between
computers, even if one is offline. Only the selected computer opens. Each
keeps its own chats and work. Unsent text stays separate while the app is
running. Computers with the same name get a number, like **Work (2)**.

To rename a computer, change **Computer name** and choose **Save name** there.
Updated phone apps pick up the name the next time they connect. Switch away
and back to reconnect without scanning another code.

If you leave **Chat** or **Code** on your computer, a connected phone may try
to reopen it automatically. For ten seconds, Sovra declines the first request
from that phone session to switch back through the sidebar. Your chosen page
stays open, including **Settings** after a failed reply. If you meant to switch
back, tap the page on your phone again. You can always switch back immediately
on the computer.

Choose **Disconnect** beside a phone on the computer or in **Settings** on
the phone. One tap removes that pairing. Disconnecting the last phone also
closes the pairing code and turns phone control off. Other phones stay paired.
**Cancel pairing** withdraws an unused code. To reconnect, pair again with a
fresh code. If the phone cannot confirm removal, it clears its local pairing
and asks you to check the list on the computer. If saving fails on the computer,
access stops and the card asks you to retry **Disconnect** before restarting.

Once a phone is paired, the computer stays reachable: access comes back on by
itself at every launch, with a fresh activation generation and no pairing code,
until the last phone disconnects. Access then stays off across restarts. A start
that fails (no network yet, a locked keychain) is retried after 5 s, then at
growing intervals up to a minute, and so is a listener that dies mid-run; the
status card says so. A computer with no phone paired starts with access off: there
is nobody to let in. To keep a direct connection working after a restart,
Sovra remembers its public device ID and local UDP ports in the private
`remote-control/listener-ports.json` file. This file cannot enable access or
add a phone. Missing or damaged port hints are ignored. If a port is taken,
the next retry can choose another. When the phone cannot reach a relay and
the direct route has changed, scan a fresh pairing code. The flag is a JSON `true` in the owner-private
`remote-control/keep-on.json`, beside the phone list; a missing or damaged file
means off.

Phone access counts as running work: while it is on, closing Sovra's window leaves
Sovra running, so the phone stays connected, also when no agent works
([what carries on](coding-agents.md#close-the-window-and-agents-carry-on)). It ends
when the last phone is disconnected or you quit Sovra. The list
of sessions, allowing a step, answers and messages keep working. Anything that needs the
computer's screen is answered "Sovra's window is closed on the computer", and the phone
cannot open the window. A phone cannot quit Sovra either.

That refusal keeps the `disabled` code and adds `"detail": {"window_closed": true}`
([fixture](../crates/sovra-core/src/remote_control/fixtures/error-window-closed-response.json)).
A phone app that reads `detail.window_closed` can say "Sovra's window is closed on your
computer. Your sessions are still running." and keep the Sessions list and the bell usable,
because `agents` reads and `agent` requests do not need the window. `disabled` without
that flag still means access was revoked or the request expired.

Sleep does not unpair a phone. While the computer is asleep a phone cannot reach
it. When it wakes, a gap of more than 30 seconds between the one-second checks
(the monotonic clock stops during sleep on macOS and Linux; both clocks jump on
Windows) makes phone access listen again, with the same device key and the same
relay and direct addresses the phone already saved, and schedules follow-up
interface probes at +5 s and +15 s if any relay is still offline. A phone that is open says
Hello on that address and continues. It does not need to be forgotten, and it
does not need **Pair another phone**. Hello also reports the address the computer
has now, so the next dial can follow a computer that has actually moved.
A disconnected phone stays disconnected across that gap. A pairing code that was
open is dropped with the old listener. Setting the clock backwards, or an
ordinary one-second check, does not restart access.

A change of network while awake can do the same without a sleep. On macOS, joining
or leaving a VPN left every endpoint off its relay for good: Iroh kept asking the
old network's name servers, its fallback to public ones was blocked by the VPN, and
nothing failed loudly. So the desktop watches both the active non-loopback network
interface fingerprint (every 3 seconds) and per-relay health
(`RemoteEndpoint::relay_health`). When local interfaces change, it immediately calls
`notify_network_change()` without dropping active connections and resets the
cut-off backoff. When any relay is down for 15 seconds, it first runs a
non-disruptive `notify_network_change()` probe. If every relay stays down for 45 s
(or the primary publisher stays offline for 90 s with no connection active in the
last 30 s), it closes the endpoints and opens new ones using the saved hints, which
read the network as it is now. A pairing code on screen is never dropped by this,
and connections silent for more than 30 s do not block recovery. With no Internet at
all, the wait doubles each time up to 2 minutes, and returns to 45 s once every
relay connects. Endpoints that are reachable on the same network only are not
watched. During an internal restart while access remains enabled (`keep-on`), a
stale activation generation returns `stale_session` instead of `disabled` so the
phone reconnects quietly instead of showing that phone control is off.

Phone control uses its own device key, endpoints, and authorization. It does not
grant access through group membership or Development MCP. While Sovra is locked
(with [opt-in local data encryption](login-and-server-alpha.md#opt-in-local-data-encryption)
enabled) or signed out, paired-phone remote control is paused (`"Sovra is locked
on this computer."` / requires unlocking and signing in locally first), and
startup does not accept phone control until Sovra is unlocked and signed in.
With local encryption on, the paired phones are read after unlocking, and Sovra
listens for them from then on without anything to press.
The ALPN is `sovra/remote-control/1`. `SOVRA_REMOTE_REACH=local` disables
Internet discovery and relay use; the default allows encrypted relay fallback.
See [Network access](network.md).

## More on your phone

After pairing, tap **More** in the phone app to open a desktop page.
Choose **Projects** to see your work, or **Artifacts → Records** to check
records. The active page is marked. Scroll the list for more choices, then
scroll inside the page to reach its controls. Both screens show the same
workspace, so changing pages on the phone changes the computer window too.

If you see a request to choose a file on the computer, open the picker there.
In **Training**, you can also choose **Use my text** and paste the text.
Use the computer to sign out of Sovra, change Development mode or copy its
connection command.
If a page is missing, check that both apps have the latest navigation updates.

## Sending a message from your phone

In **Chat** or **Code**, type your message and tap **Send**. If your
connection drops, let Sovra reconnect, then read the conversation before
sending again. Your computer may already have received the message.

If Sovra asks you to send or clear a draft, somebody typed something on the
computer and has not sent it. Finish it there first. An example that a button
on your phone put in the message box does not count, and neither does a message
from your phone that Sovra could not carry out: your next message takes its
place. Sovra tells you when something you sent was not carried out, and your
phone keeps the words.

If Sovra asks you to review attachments, open the original chat. Wait for
the files to finish preparing and check what is attached. Remove any files
you do not want to send. If you have files waiting in **Code**, review them
on the computer before sending a new message from your phone.

## Reaching the computer from any network

Nothing is hosted for this. The phone dials the desktop's LAN addresses from the pairing
code and, away from that network, through n0's public Iroh relays over TCP 443; Iroh then
punches a direct UDP path when the networks allow one. Relays forward packets that are
end-to-end encrypted between the two keys and see only which keys talk and how much.

On macOS the pairing code and subsequent Hello replies also include private IPv6
addresses on active point-to-point connections when the phone endpoint listens
there. This lets a phone use a direct connection such as a paired development
device's USB network, even when it cannot reach a public relay. A cable alone
does not create this route. The operating system must provide the connection.

Iroh keeps an endpoint on one home relay, and a phone makes first contact through *that*
relay. Some mobile networks filter some relays: on a UAE 4G network every TLS handshake to
the Singapore and Frankfurt relays was cut while the US relays worked, and the desktop had
picked Singapore, so the phone could never reach it. The desktop therefore binds one QUIC
endpoint per public relay, all under its one key, so it is connected to every relay at
once. The phone apps dial through every relay, not only the one in their pairing code, and
get in by whichever relay their network allows; the orphaned handshakes on the other
endpoints time out within the runtime's transport deadline. Only the first endpoint
publishes the key's address record, and unlike iroh's default it publishes the direct
addresses too, including the port the router mapped, so a phone whose network allows it
dials the computer with no relay in the way; each endpoint keeps its own router port
mapping for the direct path. The record is readable only with the key, which a phone
holds from its pairing code, and that code already carried the same addresses. The pairing code names the first relay the desktop has connected to, or the first
configured one before any connects. A relay the desktop's own network filters simply stays
unconnected and is retried; the code names a connected one.
`SOVRA_REMOTE_RELAY` lists relays you run instead of n0's, one endpoint each
([packaging/relay](../packaging/relay/README.md)); that is optional.

Implementation: [core rules and wire types](../crates/sovra-core/src/remote_control),
[mesh transport](../crates/sovra-mesh/src),
[runtime](../crates/sovra-runtime/src/remote_control.rs), and
[composition root](../crates/sovra-app/src/main.rs).

## Pairing and authorization

Use a fresh 256-bit invitation secret from OS randomness, expiring after five
minutes on the desktop's monotonic clock. The QR carries protocol version,
desktop public key, relay/address hints, optional computer name and the invitation secret. Never publish
it through discovery, logs, metrics or push payloads. Discovery hints are routing
information, not authorization. Pin the desktop key from the QR when connecting.

The phone generates a persistent key and sends the invitation over a completed,
encrypted handshake. The desktop binds the grant to that connection's public key,
consumes the invitation once, and durably saves the phone before acknowledging.
A second claimant, wrong secret, expired code, unsupported version or disabled
desktop receives a refusal. A new invitation replaces the old one. Limit the
allowlist to eight phones and names to 80 UTF-8 bytes without control characters.
Treat names as untrusted display text, never as identifiers.

The QR is a bearer invitation: anyone who captures it before use can attempt
pairing. Show it only on explicit first setup or **Pair another phone**, and show
the connected phone with an immediate **Disconnect** control. Do not add a guessable
six-digit fallback without a separately reviewed PAKE or throttled rendezvous
service. Pairing over the Internet works by sharing this invitation privately;
do not promise remote first-time pairing without an existing trusted channel.

Persist desktop and phone private keys in their platform secure stores. On the
desktop, use the existing release keychain policy and approved development-store
exception. Keep only paired public keys and phone names in the owner-private,
atomically replaced phone list. Save the optional computer name separately in
`remote-control/computer-name.json` with the same protections. A failed save must not grant a phone. A failed revoke
save must stop remote access and report the failure rather than silently restore
the phone on restart. Corrupt pairing storage fails closed; it is not silently
replaced with an empty success state.

Each activation has a fresh random generation. Bind pending requests to the
generation and authenticated phone. Recheck permission immediately before input
dispatch and before publishing a reply; stop/revoke invalidates queued work.
Transport encryption cannot replace these application-level checks.
While a pairing invitation is available, existing phones cannot inspect, capture
screenshots or send input: a screenshot must not reveal the new bearer invitation.
Control resumes once pairing consumes the invitation or it expires.

## Mobile wire contract

The version 1 JSON types live in
[`wire.rs`](../crates/sovra-core/src/remote_control/wire.rs), with checked
[Hello](../crates/sovra-core/src/remote_control/fixtures/hello-request.json),
[Pair](../crates/sovra-core/src/remote_control/fixtures/pair-request.json),
[Inspect](../crates/sovra-core/src/remote_control/fixtures/inspect-request.json),
[Ready](../crates/sovra-core/src/remote_control/fixtures/ready-response.json) and
[error](../crates/sovra-core/src/remote_control/fixtures/error-response.json)
fixtures. The keys and invitation secrets in these fixtures are synthetic test
values; production must generate fresh random values. Runtime handling is wired
to the native window. Validate the payloads against a real mobile binding before
freezing a mobile release.

One JSON request and reply per bidirectional QUIC stream, with EOF as the frame
boundary. Reject oversized frames before JSON allocation; reject unknown actions
and fields. Require version 1 in every request and return a typed unsupported
version response. Finish the handshake before accepting any mutations; no 0-RTT
input or pairing.

| Operation | Inputs | Result |
| --- | --- | --- |
| Pair | Invitation secret, phone display name; identity comes from TLS | Paired acknowledgment after durable save |
| Disconnect | Version and `{"op":"disconnect"}` only. The authenticated peer can remove only itself, even without a control session. | After durable removal the desktop closes this phone’s connections with QUIC application code `0x5356`. An already absent phone gets `not_paired`. Both signals clear the saved pairing. A timeout or ordinary close cannot confirm removal. |
| Hello | Version; identity comes from TLS | Current activation generation, fresh connection session, protocol limits and `address`: where the computer is now (its key, relay and direct addresses in pairing-code order). Save it after every Hello and dial it next time: that is how a phone follows the computer to a new network with no lookup service. The key is pinned, so only the computer itself can move. Optional `computer_name` updates the saved label for that key. An empty string restores the default and an absent field keeps the existing label. |
| Inspect | Generation, session and sequence; optionally the `view` already held | Bounded native control snapshot, observed target IDs, revision and view, or `unchanged` when the held view is still current |
| Screenshot | Generation, session and sequence | Bounded image of the current Sovra window |
| Click, type, key, scroll | Generation, session, sequence, observed revision and validated action arguments | Delivered acknowledgment or typed refusal |
| Attach photo | Generation, session, sequence, observed revision, chat ID and bounded JPEG | Queued for preparation in the open draft. Inspect for readiness or a reading error before sending. |
| Send chat | Generation, session, sequence, observed revision, optional chat ID (required when `expect_attachments` is true), text (up to 32 KiB) and `expect_attachments` | `{delivered: true, chat_session, told? or notice?}`, [never both](#what-became-of-a-message), after submitting through the real Chat composer in one round-trip |
| Send code | Generation, session, sequence, observed revision, optional code session ID and non-blank text (up to 32 KiB) | `{delivered: true, code_session, notice?}`, [by the same rule](#what-became-of-a-message), after submitting through the active Code session in one round-trip |
| Open project chat | Generation, session, sequence, observed revision, `project` ID and optional `chat` ID | Switches the computer into that project chat or starts a new one inside it |
| Data | Generation, session, sequence and a query: `chats`, `project_chats`, `library`, `library_item`, `library_link`, `media`, `messages`, `approval`, `meeting_projects`, `meetings`, `meeting`, `save_meeting`, `project_boards`, `project_board_mutate`, `schedules`, `skills`, `groups`, `connector_status`, `install_connector`, `notifications`, `agents`, `outputs`, `output` or one of the [workflow reads](#asking) | The records themselves, not the window. `media` streams bounded 512 KiB chunks for client-local playback/viewing, `approval` answers a waiting terminal or messaging card, `project_board_mutate` applies validated multi-board kanban updates, and `install_connector` only starts allowlisted built-in connectors or official plugins (see *Record reads*) |
| Agent | Generation, session, sequence and one action on a coding session | `{accepted: true}`, or a typed refusal (see *Coding sessions*) |
| Workflow | Generation, session, sequence, the name of one press and one act | What came of it, or why it was refused (see [Workflows by message](#workflows-by-message)) |

The outer request has `version` and `operation`; `operation.op` is `pair`, `hello`,
`control`, `data`, `agent`, `workflow` or `workspace`. Control embeds the validated native `request`, whose `action` is
`inspect`, `screenshot`, `click`, `type`, `key`, `scroll`, `attach_photo`, `send_chat`, `send_code` or `open_project_chat`. Fixed 32-byte values
are represented by 64 hexadecimal characters. Requests cannot supply a claimed
phone identity. Replies use the `status` tag: `paired`, `ready`, `result` or
`error`. Error codes are stable machine-readable values; clients display the
accompanying message but must not parse it to decide behavior. An error may carry an
optional `detail` object. Its only field so far is the boolean `window_closed`, sent
(as `true`) only with `disabled` when the request needed Sovra's window and the window
is closed. `detail` is left out when there is nothing to add, more fields may be added
to it, and a client ignores the ones it does not know.

QR links use `sovra://remote-control?ticket=<percent-encoded JSON>`. The ticket
contains `version`, `address` (desktop public key plus hints) and `secret`. An optional
`computer_name` contains a nonblank label of at most 80 UTF-8 bytes without
control characters. Omit it for older clients. Parsing
rejects extra URL parameters, fragments, credentials, unsupported versions,
non-HTTPS relay hints and invalid socket addresses. Encoded links are capped at
2048 bytes to fit the QR encoder's medium error-correction capacity. The URI is
an invitation credential and must never be logged, indexed or saved in chat.
The ticket keeps at most 16 direct addresses: home or office networks first, then
public addresses, then IPv6. Duplicates are removed, and container-bridge,
link-local and loopback addresses are dropped first. Hello reports that same list.

There is one shared Sovra window. Desktop and phone changes are visible to each
other. The phone uses screenshots and accessible control bounds to present the
current app and sends observed target IDs for clicks, not arbitrary coordinates
or internal commands. Phone controls must support composing chats, sending,
viewing replies and stopping ongoing work through real app controls. To reach a coding session
that is off screen, the phone sends one of the typed actions described under
[Coding sessions](#coding-sessions). Sensitive
entry retains desktop masking. This is not a general filesystem, shell, raw
`Command` or credential API; existing confirmations remain visible and required.

Use one active controlling phone at a time. Serialize mutations per connection.
`SessionGuard` uses constant memory: require the exact next sequence, starting
at 1, and consume it even when validation or execution fails. Reject duplicates
and gaps to avoid delivering input twice. Actions whose result was lost
are **outcome unknown**, never automatically replayed. After a timeout, reconnect
or stale revision, inspect again. Read operations may retry. An `approval` query
changes a decision, so never retry it automatically. A version mismatch
offers an update instruction, not silent downgrade.

Enforced protocol limits: 256 KiB request frames (keystroke `type` text retains its 4 KiB limit; atomic `send_chat` and `send_code` prompts accept up to 32 KiB), 8 MiB response
frames, 5 MiB PNGs, 1000 observed controls, 100 scroll lines,
32 connections and 8 pending UI calls. The desktop allows up to 15 seconds to bind
endpoints on startup and 5 seconds for a handshake,
pairing, Hello or disconnect. The worker waits 5 seconds for a 3-second UI operation,
12 seconds for a data query or agent action (including up to 10 seconds for a folder check)
and 67 seconds for a 65-second workspace operation. A successful agent reply
confirms submission. The agent keeps working on the computer if the phone loses its connection.
After reconnecting, read the session list to check what happened before sending anything again.

For a successful reply, the desktop allows 15 seconds plus 100 seconds per MiB,
up to 3 minutes in total, including the phone's acknowledgment. This gives a
100 KiB window snapshot about 25 seconds to cross a slow relay. Error replies get
5 seconds. The phone may give up earlier if it stops receiving data.

After 4096 requests on the shared sequence (control, record reads, agent actions, workflow acts and workspace),
require a fresh Hello session with a new
random nonce; never reuse previous session IDs. Rate-limit handshake
and pairing attempts globally so new keys cannot bypass limits: the runtime
admits at most 16 handshakes a second. Paired phones share 32 requests a second.
Phones that are not paired are counted apart, at most 8 a second, so they cannot
use up the paired budget. A connection that is not paired, or that keeps presenting
a wrong invitation, is closed after three such refusals. A silent connection that has
not yet completed a request closes after 10 seconds, clearing orphaned multi-relay
handshakes quickly. When a paired phone finishes Hello, any other open connections
from that same device are closed immediately. When all 32 places are
taken, the longest-connected phone that is not paired is hung up first, and if only
paired connections remain the oldest idle non-controller connection is closed, at most once a
second, so a paired phone can still get in. The transport allows one incoming stream at a time per connection, with 256 KiB QUIC receive windows.
Slow readers/writers must not occupy all slots indefinitely. An established idle connection
also closes after 90 seconds without a request; both ends send a QUIC keep-alive
every 10 seconds meanwhile, which holds the mapping in carrier and home NATs, and
the transport gives a connection up after 60 seconds without any packet at all.
A phone that pauses for under 90 seconds carries on with the same session; after
that, reconnect and issue Hello before the next interaction. Do not keep polling
while the phone app is suspended.

### Native result payloads

A `result.value` for Inspect contains `elements`, `total`, `truncated`,
`input_values`, `appearance`, `interface_scale_percent` and `revision`. It may
also include optional navigation metadata for phones: `active_tab` (canonical
tab ID such as `Chat`, `Models` or `Settings`), `active_tab_title` (localized
heading for the active tab), `nav_tabs` (ordered list of `{id, label, active,
badge}` entries for every sidebar page, including pages scrolled out of the
window), and `active_workspace_plugin` (only on the active Plugins page
when a workspace is open).
The sidebar exposes a `ScrollView` named `Sidebar navigation`. Page scroll
regions have their own labels. File and folder pickers show a notice on the
phone when the person must finish on the computer. Trying to sign out of
Sovra or copy the Development mode command from the phone returns
`invalid_request` with instructions to use the computer. Each
element has an opaque `target` (16 hexadecimal digits derived from the activation
generation and the control's place in the window; the long native path is not sent), optional `label` and `role`, `visible`, optional
`disabled`/`checked`/`selected`/`expanded`, and logical-coordinate `bounds`
(`x`, `y`, `width`, `height`). `input_values` is the fixed string `omitted for privacy`; typed secrets are not sent. Do not parse
or construct target IDs; discard them on reconnect.

A label is a control's name, cut at 1,024 characters, or something to read. What is
read (roles `Article`, `Comment`, `Code`, `Figure`, `Terminal`, `Note`, `Status`,
`Alert`, `Legend`, `Timer`) keeps up to 12,000 characters, within 128 KiB for one observation;
elements on screen are reported first, so they keep their text when that allowance
runs out, and the rest are cut like names. A label that was cut ends with `…`.

A revision covers the current chat, which elements exist, the names of the controls, whether each is
available, its state (checked, selected, expanded), and where the keyboard is. It does
not cover text that is read, where things are, whether something has scrolled out of
the window, or the order of the report: a reply still being written, a running clock
and the scrolling they cause leave it unchanged, so Stop, an answer or the message box
stay usable while a helper works. A press is resolved from its target when it is
delivered and lands on the control wherever that now is; a target that is hidden or
unavailable by then is refused. A revision says nothing about asynchronous task
completion. Inspect again after each input and wait for a relevant visible result with
a deadline.

Snapshots are kept small, because a phone away from home is served through a public
relay that throttles each connection. A `target` is 16 hexadecimal digits standing for
the control in that session, and a state the control does not expose is left out
rather than sent as `null`. Each snapshot also carries `view`, a name for everything
in it, words and positions included (`revision` only guards a press). A client that
already holds a snapshot should send its `view` as the `revision` of its next Inspect:
when nothing changed the whole reply is `{"unchanged":true,"view":"<the same view>"}`,
and the client keeps what it has. Any other value, or none, gets the full snapshot, so
a client that never sends one works as before, and so does a computer that predates
`view` (it ignores the value and sends the snapshot).

Screenshot results contain `png`, a standard-base64 PNG thumbnail fitting within
1600×1600 pixels. This is a snapshot, not a video stream; capture can be unavailable
on some platform renderers. Do not assume image pixels equal logical control
coordinates. Version 1 clients should offer accessible labeled controls from
Inspect rather than deriving click coordinates from the image.

Compatible phones can send multiline text in one request using `send_chat`
or `send_code`. Supply the revision from Inspect and the intended session ID
when available. The desktop checks the destination before switching pages.
For a chat with files, send the chat ID and `expect_attachments: true` from
that open chat. A text-only request refuses staged files in Chat or Code.
Both actions leave a different unsent draft untouched. Send or clear that
draft on the computer before sending a new message from the phone.
Words that nobody at the computer typed are no draft. When a press on a phone
puts an example or a shortcut's name into an empty message box, as **Try in
chat** does, the next `send_chat` or `send_code` takes their place, from
whichever phone it comes. So it is with what `send_chat` itself left in the
box: a message Sovra did not carry out, such as an unknown shortcut, or the
rest of one, such as `garden` after `/knowledge garden`.
Sovra compares the box with exactly what was left there, so one
letter typed on the computer makes the text a draft, and it stays one when the
letter is taken out again. Words that stood in the box before the press stay a
draft too, and so does what a button pressed on the computer puts there.
Files waiting beside the words are refused as before.
For either send action, `delivered: true` means the desktop handled the
request, not that the words went to a helper.

<a id="what-became-of-a-message"></a>

**What became of a message.** The answer to `send_chat` says it with one of two fields,
or with neither. They never come together. Show the words as they are.

| What became of it | Field | What the app does | Example |
| --- | --- | --- | --- |
| It went out, or a shortcut such as `/settings` opened its page | Neither | Nothing | |
| It was taken, and there is something to say about it: it waits, or Sovra has begun something for it | `told` | Shows `told`. The words stay out of the box | `chat-message-waits-for-the-reply.json`, `chat-message-waits-for-an-ai.json` |
| Nothing was sent, or nothing was started. The computer may hold the words in its own box, in Chat or on Code | `notice` | Shows `notice` and puts the words back into its box | `chat-message-not-sent.json` |

- `told` says one of these, or two of them joined:
  - "Your message is waiting, because Sovra is still answering in this chat. It is sent by
    itself after that. There is nothing you have to do."
  - "Your message is waiting, because Sovra has no AI to answer it yet. Set one up in Sovra
    on your computer, and your message is sent by itself." It stands in the chat already.
  - "Started a new chat for this, because a workflow is planned in a chat without files."
  - "Looking through what has already happened." for `/find-patterns` and its like.
  - "Adding the Claude plugin, then setting it up…" for `/coding-helper claude`, and the
    same for another helper that is added as a plugin.
- `notice` begins "Nothing was sent", or says why Sovra could not carry it out. No part of
  the message has gone out then, so the app puts back all of it. At most a shortcut was
  carried out without the words after it: `/knowledge garden` opens Knowledge, and
  `garden` was not sent.
- "Nothing was sent yet. “/review” is in the message box on Code. Open Code and send it
  there." is a `notice` too, although the computer holds the words. An app that got none
  would take the message for sent, and the person would wait for an answer that never
  comes. What a phone left in the computer's message box gives way to what it sends next.
- **A message that was taken is not sent again**, by the app or by the person: it would be
  answered twice. While it waits for the reply it is not in `messages`. A person who
  presses **Stop** on the computer gets it back into the message box there.
- **What was taken never goes into `notice`.** Every app puts the words back for a
  `notice`, also the ones that are older than `told`, and the person would send them twice.
  An app that does not know `told` passes over it, so nobody is told there that a message
  waits. That is accepted, and no reason to put it into `notice` again.
- Go by the field, and by the words only to show them.
- When no answer to `send_chat` came at all, look at the chat before sending again.

The examples are in
[`crates/sovra-ui/tests/fixtures/phone/`](../crates/sovra-ui/tests/fixtures/phone/),
written by the window's own `send_chat`. The answer to `send_code` has a `notice` by the
same rule, and today no `told`. An app reads both fields in both answers. Without a
`notice` a request to Code can still wait for an answer on the computer, such as the key of
its AI or which goal is meant. So inspect the conversation for the result before retrying.

Ordinary input results contain `input_delivered: true` and a human-readable `next` hint.
Delivery is not proof a chat finished or a save succeeded. Scroll `lines` is signed:
negative moves down, positive moves up. The native request schema is in
[`development.rs`](../crates/sovra-core/src/development.rs); sharing these data
types does not share Development MCP authorization. Key names follow the pinned
GPUI keystroke parser, including `enter`, `escape`, `backspace` and modifier
combinations. Clients must handle unsupported text/key errors without replaying
a possibly partially delivered mutation.

### Record reads (`data`)

A window snapshot can only carry what is drawn: the transcript builds the messages on
screen, the chat list is gone while the sidebar is folded, a page shows only while it is
open. A `data` request reads this computer's records instead, so a phone shows every
chat, a whole conversation and the schedules whatever the window is doing, and uses
the snapshot only to drive controls. It carries `generation`, `session` and `sequence`
like a control (one count for both), needs no window revision, and is answered from the
records on an owned task, within 10 seconds, at most 8 at once. Reads carry on while a
new phone is being paired. `query.kind` is one of:

| Query | Fields | `result.value` |
| --- | --- | --- |
| `chats` | `limit` (1–200, default 50) | `chats`: `[{id, title, kind: "chat"\|"scheduled", pinned, updated_at_ms, preview, messages}]` pinned first then newest first, without untouched drafts; `total` counts them all; `open`: the id of the conversation the window shows, where typed text goes, or null before there is one (it may be a new, empty chat not in the list) |
| `messages` | `chat` (its id), `before`, `limit` (1–200, default 50) | `chat`, `title`, `messages`: `[{id, from: "you"\|"sovra", author, text, timestamp, at_ms, media_items?}]` oldest first within the page, the newest page when `before` is absent; `total`; `before`: the position to ask for next for older ones, absent at the beginning; `approvals`: `[{id, command, reason, choices: [{id, label}]}]` for terminal and message cards that chat is still waiting on (empty when none are waiting; the same list on an older page). The choices are the ones the desktop card shows, so **Always allow** is absent when that card has no rule to save. `media_items` (omitted when empty) carries inline type-aware cards (`id`, `title`, `file_name`, `mime`, `media_kind`, optional `size_bytes`, `duration_ms`, `language`, `preview_text`, and opaque `source`: `recording`, `artifact`, `project_source` or `attachment`), including saved artifacts projected from `ArtifactSaved` widgets. An older computer omits `approvals` and `media_items`. |
| `approval` | `chat`, `id` (the card's id), `choice` (`allow_once`, `always_allow` or `deny`) | `{applied: true}` only when that card is still waiting in that chat and it offers `choice`. The decision is the same one the desktop card's buttons use. `{applied: false}` does not run a command and does not change another card. |
| `project_chats` | `project` | As for `chats`, scoped to the 200 most recently attached conversations. Both lists include a `project` ID on project rows. |
| `library` | Optional `project`, `filter`, `query` and `offset` | Active projects with IDs, names and revisions. Up to 40 items with ID, title, kind, detail, project IDs, origin and `updated_at_ms`. Recording rows also include `recording_name`, `recorded_at_ms`, `mime`, `media_kind` and `size_bytes`. Filter by `saved`, `meeting`, `file`, `folder`, `note` or `recording`. Search up to 128 characters across titles, project names and details. |
| `library_item` | `id`, `item_kind`, `updated_at_ms`, `project` (optional for saved work), `offset` | Up to 32 KiB of text. A saved workflow returns its steps in plain words. A folder returns indexed names. Still refuses `"recording"` as a text-reader query; use `media` to stream authorized recording bytes to the phone for local playback. Both library reads use opaque `next_offset` values. Start at zero and stop at null. |
| `media` | `source_kind` (`"recording"\|"artifact"\|"project_source"\|"attachment"`), `scope_id?` (required for `recording`, `project_source` and `attachment`; validated project ID for `recording` and `project_source`), `id`, `version_ms?`, `offset` (default `0`), `thumbnail?` (optional boolean) | `{source_kind, id, file_name, mime, media_kind, total_bytes, duration_ms?, offset, data, next}` where `data` is standard base64 of up to 512 KiB (`MEDIA_CHUNK_BYTES`) and `next` is the following byte offset or `null` when complete. Streams over the authenticated E2E-encrypted Iroh QUIC link for client-local playback/viewing only; never triggers desktop speakers, players or browsers. Enforces active-project checks before and after read, `SavedRecording::parse_name`, `O_NOFOLLOW`, regular non-executable `nlink == 1`, `RIFF..WAVE..data` or EBML header checks, optional `version_ms`, `offset <= len` and soft-delete exclusion. See [media-request.json](../crates/sovra-core/src/remote_control/fixtures/media-request.json), [media-response.json](../crates/sovra-core/src/remote_control/fixtures/media-response.json), [messages-media-response.json](../crates/sovra-core/src/remote_control/fixtures/messages-media-response.json) and [chat-media-inspect.json](../crates/sovra-core/src/remote_control/fixtures/chat-media-inspect.json). |
| `library_link` | `project`, `revision`, `id`, `updated_at_ms`, `linked` | Confirm access to the current document and future edits first. Returns project, saved ID, link state and new revision after saving. Refresh after a conflict. |
| `meeting_projects` | none | Active `projects` with `id`, `name` and `meeting_count` |
| `meetings` | `project` | Project ID and name, `boards` (`[{id, name, color_index}]`), then `meetings` ordered by most recent edit. Each has an ID, title, revision, creation and update times in milliseconds, and an action count. |
| `meeting` | `project`, `id` | `project`, `boards` (`[{id, name, color_index}]`), one meeting with its notes, linked cards (each with live status, `board_id`, `board_name`, and optional local `reminder` in `YYYY-MM-DDTHH:MM` form). |
| `save_meeting` | `project`, `id`, `revision`, `title`, `notes`, `add_actions`, optional `board_id` | The saved meeting and number of cards `added` (placed on `board_id` when supplied, otherwise the primary board). Use a stable new ID and revision zero on creation. |
| `project_boards` | `project` | Every board and card for one active project: `{project, name, max_boards, color_count, boards: [{id, name, color_index, revision, cards: [{id, title, details, column, archived, reminder?}]}]}`. See [project-boards-request.json](../crates/sovra-core/src/remote_control/fixtures/project-boards-request.json) and [project-boards-response.json](../crates/sovra-core/src/remote_control/fixtures/project-boards-response.json). |
| `project_board_mutate` | `project`, `action` (`PhoneBoardAction`) | Validated multi-board mutation (`create_board`, `rename_board`, `delete_board`, `add_card`, `edit_card`, `move_card`, `move_card_to_board`, `archive_card`) returning the updated `project_boards` snapshot. Revision mismatches return `stale_observation`. See [project-board-create-request.json](../crates/sovra-core/src/remote_control/fixtures/project-board-create-request.json) and sibling fixtures. |
| `knowledge` | none | The Knowledge page in short: the remembering switch, how many things wait for an answer, and the first few details, folders and people. See [Knowledge](#knowledge). |
| `knowledge_list` | `part` (`about_you`, `folders`, `people`, `links` or `waiting`), optional `query` (up to 200 characters), `after`, `past` (`about_you` only) | `{part, total, items, next}`, up to 40 items. |
| `knowledge_item` | `part` (`about_you`, `folders` or `people`), `id` | One detail with its original wording, its earlier versions and the one that stands now, one folder with its problems, or one person. |
| `knowledge_search` | `query` (1–200 characters) | `{query, items, note}`, up to 40 results, best first, in the order of the computer's own search box. |
| `knowledge_change` | `change` | `{ok: true, message, id}`. What a phone may change is listed under [Knowledge](#knowledge). |
| `connections` | none | The Connections page in short: summary counts, `needs_you`, `linked`, and `groups` (unlinked items + `upcoming` coming-soon items). See [Connections](#connections). |
| `connections_search` | `query` (0–200 characters) | `{query, matches, upcoming}` matching everyday words, linked names, and known apps (`because_of`, `app`). |
| `connection_detail` | `connection` (kind slug) | Secret-free detail view for one connection kind (`ai_providers`, `local_ai`, `whatsapp`, `telegram`, `google`, `microsoft`, `github`, `notebooklm`, `storage`, `mcp`), including `computer_only_note` and capability flags. |
| `connection_change` | `change` | `{ok: true, message}`. What a phone may change is listed under [Connections](#connections). |
| `schedules` | none | `schedules`: `[{id, name, cadence, next, status: "active"\|"paused", last}]` in the Schedules page's own words, so `next` is "Waiting: web search is off" for a task that waits for that switch; `time_zone` |
| `skills` | none | `skills`: `[{name, title, description, argument_hint, workspace, aliases, help, highlights, placeholder, examples, capabilities, connector, desktop_action}]`, enabled ones only. `workspace` is the plugin id or `null`. `highlights` lists concise plain-language capability bullets, and `placeholder` is an optional greyed-out example prompt without the leading shortcut (`null` for no-input actions). `capabilities` lists `{label, detail, draft}` sub-destinations when a skill has distinct pages (all nine pages for `groups`; `[]` for single-purpose skills). `connector` is `null` or a `ConnectorSetup` object showing live status and steps. New fields are optional for older computers. `examples` retains resolvable drafts including the shortcut for older clients. A desktop action runs on the computer when submitted. |
| `groups` | none | `summary` is plain text with up to 20 group names or guidance when empty, loading or unavailable. Request only for Groups help on computers that supply the skill’s `help` field. |
| `connector_status` | `connector`, `skill` | `connector`: a `ConnectorSetup` object (`id`, `skill`, `title`, `kind`, `phase`, `ready`, `can_install_in_chat`, `summary`, `action_label`, `fallback_tab`, `fallback_label`, `percent`, `error`, `steps`). Read-only. Rejects unknown connectors or invalid skill slugs. Voice reflects the computer’s built-in Voice readiness. The database and Raspberry Pi cards require the matching official GitHub source. If another plugin uses the same ID, the card shows `needs_setup` and directs the person to Plugins with `can_install_in_chat` set to false. |
| `install_connector` | `connector`, `skill` | Starts installing or connecting an allowlisted built-in connector (`chrome`, `google`, `microsoft`, `github`, `supabase`, `raspberry-pi`) and returns the updated `connector` object. A second request during setup returns progress for the requested skill. Never accepts URLs, commands, or credentials. If a reply is lost, read `connector_status` and never replay installation automatically. |
| `groups_overview` | none | Window-independent summary of all groups (`id`, `name`, `role`, `can_share`, `can_borrow_ai`, `online_peers`, `total_peers`, `unread`, `circles`, `others`), reachability, and pending pairing state. See [groups-overview.json](../crates/sovra-core/src/remote_control/fixtures/groups-overview.json). |
| `group_detail` | `group` (hex `GroupId`), optional `filter` (`all`\|`notes`\|`files`\|`projects`\|`helpers`), `limit`, `before` | Paginated unified `Shared` feed items, member roster with device presence, circles, pending invites, and AI/federated switches for one group, even when the desktop window is closed. See [group-detail.json](../crates/sovra-core/src/remote_control/fixtures/group-detail.json). |
| `group_mutate` | `action` (`PhoneGroupAction`) | Validated mutations against `GroupRuntime`: create, join by link or code, confirm SAS, create/cancel invite (returning `sovra://join/…` directly to the phone; without a `group` it is for the only group this computer is in, and is refused with more than one), share note/chat/file chunk, correct, agree, withdraw, erase, save item locally, change role, edit circle, remove member, toggle AI settings, ask group, and mark seen. See [group-mutate.json](../crates/sovra-core/src/remote_control/fixtures/group-mutate.json). |
| `group_file_chunk` | `group` (hex `GroupId`), `op` (hex `OpHash`), `offset` | Streams one decrypted chunk of a shared group file to the paired phone with bounds validation. |
| `notifications` | `limit` (1–200, default 50) | `notifications`: `[{key, kind: "update"\|"schedule"\|"general"\|"agent", priority: "low"\|"normal"\|"high", title, body, at_ms, read, count, action: {label, detail}\|null}]` newest first; `unread` (the bell's count: unread normal and high items); `total`; `update`: `{current, status, summary}` or null |
| `agents` | `limit` (1–200, default 50) | `agents`: one card per session started through Sovra, the ones that need the person first: `id`, `number` (the session's number on the Sessions page, or null), `title`, `project` (display name), `project_folder` (the matching project folder, including for shared names), `worktree` (Git worktree folder when known, also for manually opened worktrees. Only `own_copy` enables actions on a Sovra copy), `branch`, `helper`, `own_copy`, `state` (`needs_you`, `stuck`, `finished`, `working` or `quiet`), `label` (the word to show), `since_ms` (when it entered that state), `last_active_ms` (when the agent itself last did something, or null when the computer does not know), `doing`, `steps`, `plan` (`{done, total}` or null), `files_changed`, `changing_now` (how many files it is changing in the request that is running; 0 when none runs), `shared_files`, `waiting` (messages for it that go out by themselves: steered ones at its next step, queued ones when its turn ends), `held` (messages held for the person to pass on: from other agents, or kept from a turn that was stopped), `next` (the message `send_waiting` sends, or null: `{id, held, text}`, where `text` is its full words made safe to show; a very long one ends with a sentence saying how many characters are not shown), `last_words` (the start of its last reply, always a string, possibly empty; for a `stuck` agent these are its words from before it got stuck, and `doing` says what went wrong, such as the model sending nothing for a while, so show `doing` first), `model` (the id of the model it uses, or null when it follows the project's), `thinking` (how much it thinks, in words such as `Think hard`), `asks` and, only for an agent started under an overall goal it shares with others, `feature` (`{id, goal}`: agents with the same `id` belong together, and `goal` is the goal in the person's words). Only an agent in its own copy (`own_copy` true) also has `to_bring_in` (its copy may hold work the project does not have: offer `bring_in`), `behind` (the project has work its copy was made before: offer `fit_to_project` as **Update this copy from the project**), `blocked` and `copy_note`. `blocked` is null, or why its work was not brought in the last time: `{kind, words, files, agents, question}`, where `kind` is `clash` (the project changed the same lines; offer `fit_to_project` as **Ask it to fit its work to the project**), `unsaved` (the project folder has unsaved changes in files this work changes too) or `secret` (the work holds something that looks like a password or key in `files`; offer nothing but `bring_in` again, since bringing it in anyway is chosen at the computer; treat a kind you do not know like this one and show `words`), `words` is the sentence the window shows, `files` names up to 200 files, `agents` names up to 3 agents whose work caused a clash (empty otherwise), and `question`, only for `unsaved`, is what to ask before `save_project_changes`. `question` is left out when a file cannot be shown exactly as it would be saved, or holds something that looks like a password or key; then say the changes are saved at the computer. `copy_note` is null, or `{text, ok}`: how the last bring-in, save or request to update the copy went, in the window's words, with `ok` false when it did not work (such as a bring-in that stopped part way and was undone, so it can be tried again). Acts are answered before that work ends, so read the list again for it; a new try or other work clears it. An app that does not know `changing_now`, `waiting`, `held`, `next`, `model`, `thinking`, `feature` or the own-copy keys ignores them. Also `total`, `needs_you`, `working`, `projects` (`{folder, name, busy, can_copy}`; `can_copy` is optional: true when an agent can be given its own copy of that project now, false when the folder has no starting point saved yet, and left out while the computer does not know), `helpers` (`{id, name}`, where a null id is Sovra's own; only helpers an agent can be started with now), `helpers_to_set_up` (optional; `{id, name, state, label}` for each helper that is not ready, with `state` `needs_sign_in` or `not_installed` and `label` the words to show; never offer these as a choice) and `loading`, true while the computer still reads its sessions |
| `folders` | `path` (optional; the person's own folder when left out) | The folders inside `path`, to choose where a project is or goes: `path`, `name`, `parent` (null at the top), `repository`, `folders` (`{path, name, repository}`, at most 500, by name, hidden ones left out), `more` when the list was cut, and `places` (`{path, name}`): the person's folder, where their projects are, other disks. Never files. A folder that cannot be opened is `invalid_request` with words for the person, or `storage_unavailable` when `path` was left out |
| `outputs` | `chat` (chat or Code session id) | `outputs`, up to 200 saved results, newest first. Each has an id, title, kind, suggested file name and version timestamp. |
| `output` | `chat`, `id`, `updated_at_ms`, `offset` | Up to 64 KiB of exported UTF-8 text. The reply echoes id, version and byte offset. Use `next` as the following offset until it is null. A missing item, wrong session, changed version or invalid offset is refused. A `static_website` result carries a JSON object with text files keyed by relative path and an `index.html` entry point. |

Meeting saves use the authenticated session and sequence. They check the
meeting revision independently of the window. Repeating the same save after
a lost reply leaves cards alone. A conflicting edit returns `stale_observation`.
Read the latest meeting before retrying and keep the draft. See the
[save request](../crates/sovra-core/src/remote_control/fixtures/save-meeting-request.json)
and [meeting response](../crates/sovra-core/src/remote_control/fixtures/meeting-response.json).
Project reminders use the schedule icon and an `open_project_board` action.

An optional `previews` list contains up to 32 recent Code preview cards, newest first.
Code previews use the same session and version checks as other outputs. A
`preview_png` body contains standard-base64 PNG pixels. A `preview_html` body
contains static HTML and a `preview_website` body contains its bundled files.
A successful update replaces the current frame. A client fetching an older
version can refresh the list and read the latest one. Clients present the frame
at the matching preview notice in the Code transcript.

To start a project conversation, use the control request `open_project_chat` with
`project` and the observed revision. Include `chat` to resume an existing one.
Inspect again, verify `chat_project` and `chat_session` against the response and
use this session ID for `send_chat`. The composer remains in Projects and
`chat_project_name` identifies it. When a desktop lacks these actions, keep
the draft and ask the person to update. Never redirect it to a regular chat.

The current inspect reply can include `chat_session` and `code_session`, the opaque ids of the current chat and Code project conversation. An older computer can omit it. Treat it as a record id. The computer decides which saved files it can return.

Message cards carry the service, sender and recipient in `command` and the exact
body in `reason`. For a `send:` card, `allow_once` means **Send** and `deny`
means **Cancel**. The eight most recent expired drafts offer **Review again**
with `allow_once` on a separate `renew:` card. This only prepares a fresh card.
A successful Send decision starts sending. The desktop receipt reports the outcome.

A paired phone shows those `approvals` on the chat and sends `approval` for the
choice the person picks. It can answer a card that is already waiting, and only
with a choice that card offers. It does not start a command the desktop card
would not show. After the card is answered, or the wait ends, the next `messages`
read leaves it out.

A `messages` read for a chat this computer does not have returns `invalid_request`;
ask for the chats again. A store that cannot be read returns `storage_unavailable`.
The checked fixtures are [`data-request.json`](../crates/sovra-core/src/remote_control/fixtures/data-request.json),
[`notifications-request.json`](../crates/sovra-core/src/remote_control/fixtures/notifications-request.json)
and the reply [`notifications-response.json`](../crates/sovra-core/src/remote_control/fixtures/notifications-response.json).

### Knowledge

A paired phone sees and changes Knowledge, also while Sovra's window on the computer
is closed. The answers come from the saved details, the connected folders and the list
of people, never from what the window shows. While Sovra is locked or signed out on the
computer, they are refused like every other request.

- Times end in `_ms` and count milliseconds since 1970. A count nobody knows is `null`,
  never 0. Send `next` back as `after`; `null` is the end. Treat ids and `next` as
  opaque text.
- In `knowledge`, a part that cannot be read carries `problem`, a sentence for the
  person, and keeps its place. The other parts still come.
- A detail's `from` is a phrase that stands on its own, such as `From the chat
  “Birthday plans”`, or `null`.
- An opened detail that was corrected since keeps its own words, with `current: false`,
  and names the version that stands today in `now`. `now` is `null` when the opened one
  is current, or when none of its versions stands any more.
- The `chat` a detail came from names the `project` that lists it, or `null` for an
  ordinary chat. Open a project chat with `open_project_chat` and both ids. `chat` is
  `null` when the chat was deleted.
- The `sentence` of something that waits can have several lines: one yes saves them all.
- At most eight things wait at once. Older ones follow when these are answered.
- A search can find something you said that no saved detail stands for. It opens like a
  detail, with `can_change: false`.
- A search can find a task or a note inside a project. `title` is its own, and `open`
  names the project it opens: `{"project": "garden", "project_name": "Garden party"}`.

`knowledge_change` takes one of these in `change`:

| `do` | Fields | What it does |
| --- | --- | --- |
| `remember` | `text` (1–2048 bytes) | Saves your own words. `id` in the reply is the new detail. |
| `correct` | `id`, `text` | Saves a new version and keeps the earlier one. `id` in the reply is the new version. |
| `remove` | `id` | Sovra stops using this detail, its corrected versions and what it was learned from. The words stay on the computer, and so does the chat it came from. |
| `remembering` | `on` | The switch **Remember things from my chats**. |
| `decide` | `id`, `yes` | Answers one thing that waits. |
| `read_again` | `id` of a folder | Reads the folder again. |
| `stop_reading` | `id` of a folder | Stops reading the folder. It is not read again by itself until you turn that on at the computer. |

A detail that was corrected or removed in the meantime is refused with
`stale_observation`. Keep what the person typed and offer to read the detail again.
`remove`, `decide` and `remembering` do no harm when sent twice. After a lost reply to
`remember` or `correct`, ask the person; never send it again by yourself. An open window
on the computer hears of each change as if it was made there. A list of **About you** that
is already open follows it. On an older page of that list, or in a search, it offers **Show
the newest** instead, so that nothing moves while you read.

There is no request to add or remove a folder, choose a search helper or an AI service,
mark anything for training, join two people, or send somebody a message. Those are done
on the computer. An unknown change, or a known one with an extra field, is refused with
`invalid_request`. An older computer answers `knowledge` the same way, so show
"Update Sovra on your computer to see Knowledge here."

The checked examples are the `knowledge-*.json` files in
[`fixtures/`](../crates/sovra-core/src/remote_control/fixtures/), such as
[the home page](../crates/sovra-core/src/remote_control/fixtures/knowledge-home-response.json)
and [a detail that was corrected](../crates/sovra-core/src/remote_control/fixtures/knowledge-item-corrected-response.json).

### Connections

A paired phone sees Connections and toggles safe settings, also while Sovra's window on
the computer is closed. The answers come from runtime events observed before they reach
the window, never from what is drawn. While Sovra is locked or signed out on the
computer, requests are refused like every other request.

Replies carry no API keys, tokens, passwords, client IDs, OAuth URLs, pairing codes,
raw local commands, or `device_jid` values.

`connection_change` takes one of these in `change`:

| `do` | Fields | What it does |
| --- | --- | --- |
| `check_links` | none | Probes every linked service and reloads online storage checks. |
| `reconnect_channel` | `channel` (`whatsapp` or `telegram`) | Reconnects an already-linked messaging channel. |
| `set_whats_app_setting` | `setting` (`only_self_chat` or `auto_reply_enabled`), `on` | Updates a WhatsApp reply switch on a linked account. |
| `set_telegram_setting` | `setting` (`only_owner` or `auto_reply_enabled`), `on` | Updates a Telegram reply switch on a linked account. |
| `set_google_service` | `service`, `on` | Toggles an **already-granted** Google service. Refuses ungranted services so a phone never starts browser OAuth. |
| `set_microsoft_service` | `service`, `on` | Toggles an **already-granted** Microsoft 365 service. Refuses ungranted services so a phone never starts browser OAuth. |
| `set_notebook_lm_paused` | `paused` | Pauses or resumes a connected NotebookLM account without disconnecting. Mode, project ID, OAuth sign-in, secrets, deletes and sharing stay on the computer. |
| `check_storage_place` | `id` | Checks a saved online storage place that already has its sign-in saved. |
| `set_mcp_enabled` | `id`, `enabled` | Pauses or resumes an approved MCP server or already-installed local database. Refuses services waiting for command approval (`needs_approval`). |
| `reconnect_mcp` | `id` | Reconnects an enabled MCP server in `connected`, `failed`, or `saved` state. |
| `set_mcp_tool_enabled` | `id`, `tool`, `enabled` | Switches one known tool of an MCP server on or off. |

There is no request to enter secrets or URLs, scan or generate pairing codes, start
OAuth consent, approve or add local commands, download MySQL, or disconnect/unlink/remove
any connection. Those stay on the computer. An unknown change or extra field is refused
with `invalid_request`. An older computer refuses `connections` the same way, so phones
show an update prompt with a link to open Connections on the computer.

The checked examples are the `connections-*.json` files in
[`fixtures/`](../crates/sovra-core/src/remote_control/fixtures/), such as
[the home page](../crates/sovra-core/src/remote_control/fixtures/connections-home-response.json),
[Google details](../crates/sovra-core/src/remote_control/fixtures/connections-detail-google-response.json),
and [NotebookLM details](../crates/sovra-core/src/remote_control/fixtures/connections-detail-notebooklm-response.json).

<a id="coding-agents"></a>

### Coding sessions

The phone shows **Sessions** for coding conversations managed by Sovra.
The protocol keeps the names `agents` for the list and `agent` for actions.
[Helpers started in other terminals](coding-agents.md#agents-in-other-terminals)
can appear as desktop rows during window inspection. Their session views,
messages, connection settings and approval decisions are computer-only.
An external session alert uses generic status text. Open it on the computer. While private session
rows or terminal approval details are visible, window requests return
`invalid_request`. Switch away from the overview on the computer and retry, or
open one of Sovra's own sessions with `act: "open"`, which leaves the overview.
An open session of another app and its approvals stay until left on the computer.
This does not change approval cards in chat.

Both phone apps show helpers reported by the paired computer. In **New session**
or **Code → More → Who does the coding**, choose **Antigravity** when it is ready.
Installation and sign-in happen on the computer. The helper ID is `antigravity`.
[Google’s permission rules](code-tab.md#google-antigravity) also apply when starting from a phone.

When the `agents` response advertises `git_available`, use `act: "git"` with
`action: "list"` for branches and upstream, or `"preview"` with a local
`source` for a merge review. Match `git.project` and `git.request` on each
read. Acknowledgment only starts the operation. Show `steps` and `message`
until `phase` is `ready`, `done` or `blocked`. A replaced review requires
a fresh check. Only a ready list response can authorize a pull. Only a
ready merge preview can authorize a merge. Send a new request ID,
`confirmed: true`, `target` and `head` plus the reviewed `source` and `tip`
for `"merge"`, or the reviewed `upstream` for `"pull"`. Optional merge
`instructions` are limited to 2,000 UTF-8 bytes. Ask the person to confirm
the steps first. See [Git on a project](coding-agents.md#how-projects-and-git-fit-together).

`agent` acts on a coding session or project without it being open in the window. It carries
`generation`, `session` and `sequence` like a read. `request.act` is one of:

| `act` | Fields | What it does |
| --- | --- | --- |
| `open` | `agent` | Opens it in Code on the computer and brings its conversation in front there, over Git, the sessions, **New session** or the Start page; the phone then shows it as [Code](#code-on-a-phone). Four things stay in front until someone settles or leaves them: the terminal page, an open session of another app, a question about a session that is about to start, and a request from chat that still waits for its project. The session is open behind them. The window does not switch to **Code** from another tab. An older computer opens the session and leaves its page in front |
| `seen` | `agent` | Marks its news as read |
| `set_helper` | `agent`, `helper` | Switches the named idle session to a ready helper ID or `sovra` for the built-in helper. Leaves permissions unchanged. An older computer can refuse with `invalid_request`. Check the session again before showing the new helper. |
| `answer` | `agent`, `call`, `allow` | Allows one waiting step once, or declines it |
| `reply` | `agent`, `call`, `answers` (a list of answers per question) | Answers its question |
| `send` | `agent`, `text` | Sends it a message, as the person |
| `stop` | `agent` | Stops it |
| `send_waiting` | `agent`, `message` (the `id` of its `next`) | Sends that message now, as **Send now** beside it does on the computer. Show `next.text` in full (let it scroll) above the button first, and say when `next.held` is true that it was held for the person to pass on. A working agent reads it at its next step; one that is not working starts on it. Refused in plain words when nothing waits, or when `message` is no longer its `next` (then nothing is sent; read the list again). An older computer answers `invalid_request`; only offer it when the card has a `next` |
| `git` | `project`, `request` (new ID), `action` and review fields below | Reviews or updates a known project. Watch `agents.git` for progress and the outcome. |
| `bring_in` | `agent` | **Bring into project** for a session in its own copy whose row has `to_bring_in` true. Nothing in the project changes when the work does not fit: `blocked` and `copy_note` then say why. There is no confirmation, as on the computer. Refused in plain words while it works or waits for the person, when it works in the project itself, and when there is nothing new to bring in. An older computer answers `invalid_request`; only offer it when the row has `to_bring_in` |
| `fit_to_project` | `agent` | Sends the agent Sovra's own request to fit its work to the project (when `blocked.kind` is `clash`) or to update its copy from it (when `behind` is true), as the window's button does. Refused in plain words otherwise, and while it works. The conversation and `copy_note` show one plain line for the request |
| `save_project_changes` | `agent`, `files` (exactly `blocked.files`) | **Save these changes** for a row whose `blocked.kind` is `unsaved` and that has a `question`. Show `question` (every file it saves, let it scroll) and send only after the person confirms it. The computer refuses any list other than the one it showed, any file it could not show as it is or in which it saw a password or key, and any time an agent works in the project folder itself; files the project keeps only on this computer are never listed. `copy_note` then says the changes are saved, and `bring_in` can be pressed again |
| `start` | `project`, `new_folder` (optional), `text`, `helper` (optional), `own_copy` | Starts a new one in `project`, any folder of the computer, or in a new folder of that name made inside it (then `own_copy` is false). With `own_copy` in a project whose `can_copy` is false the request is refused in plain words: only the person at the computer can agree to save a starting point. A `helper` listed in `helpers_to_set_up` is refused too |
| `open_project` | `folder`, `new_folder` (optional) | Opens a folder, or a new one made inside it, as a project without a task |

What a phone cannot do this way is part of the contract, in
[`agents.rs`](../crates/sovra-core/src/remote_control/agents.rs): there is no "always
allow" and no change of permission mode, model, thinking or helper (a row only reports
them); an agent's own copy is not removed from a phone; project changes are saved only as
the exact list the computer showed and the person confirmed; a step or question is answered only while that
exact one is waiting; a session starts only with a helper installed there, and always
in **Ask first**. A new folder never takes one that is already there, and its name is one
plain name of 1 to 80 characters. Paths are the computer's own: a phone sends back what
it was given and never builds one. Unknown
actions and fields are refused. A `doing` that ends in `…` was shortened. The `summary` of a waiting step is
not: it is everything that would run or be sent, with its line breaks, so show all of it
(let it scroll) above **Allow**. One request is sent up to 64 KiB, less when very many wait
at once; a longer one begins with a sentence saying how many characters are missing. It does
not hold the file changes: when the step makes any, it ends by naming the files and saying
that the change is not shown, so offer to open the session for those. Show the time from
`last_active_ms` and say nothing when it is null; `since_ms` is then only when this
computer started. `last_words`, `next.text` and the words of a question may be drawn as
Markdown: a code block cut short is closed again, so the rest is never drawn as code, and
`last_words` already has bold, heading and code marks removed. `doing`, a step's `summary`,
`blocked.words` and `copy_note.text` are literal text.
Fixtures: [`agents-request.json`](../crates/sovra-core/src/remote_control/fixtures/agents-request.json),
[`agents-response.json`](../crates/sovra-core/src/remote_control/fixtures/agents-response.json) and
[`agent-answer-request.json`](../crates/sovra-core/src/remote_control/fixtures/agent-answer-request.json),
[`agent-send-waiting-request.json`](../crates/sovra-core/src/remote_control/fixtures/agent-send-waiting-request.json),
[`agent-bring-in-request.json`](../crates/sovra-core/src/remote_control/fixtures/agent-bring-in-request.json),
[`agent-fit-to-project-request.json`](../crates/sovra-core/src/remote_control/fixtures/agent-fit-to-project-request.json),
[`agent-save-project-changes-request.json`](../crates/sovra-core/src/remote_control/fixtures/agent-save-project-changes-request.json),
[`agent-start-request.json`](../crates/sovra-core/src/remote_control/fixtures/agent-start-request.json),
[`agent-open-project-request.json`](../crates/sovra-core/src/remote_control/fixtures/agent-open-project-request.json),
[`folders-request.json`](../crates/sovra-core/src/remote_control/fixtures/folders-request.json) and
[`folders-response.json`](../crates/sovra-core/src/remote_control/fixtures/folders-response.json).
An older computer answers `invalid_request`; hide the list, or the folder choice, then.

## Code on a phone

A phone shows Code as its own screen, rebuilt from the observation like every other
page. Everything of Code sits inside one element, and each part has a role and a name a
phone can rely on. The names are decided in
[`readout.rs`](../crates/sovra-core/src/code/readout.rs) and pinned by
[`code_phone.rs`](../crates/sovra-ui/tests/styling/code_phone.rs), which also keeps real
observations of each state in
[`tests/fixtures/phone`](../crates/sovra-ui/tests/fixtures/phone) for the phone apps to
test their readers against. Change a name there and the phone apps change with it.

| Part | Role | Name |
| --- | --- | --- |
| The Code page | `Group` | `Code workspace` |
| The Start page, which scrolls in a small window | `Group` | `Start a project` |
| Start page title | `Heading` | `What do you want to build?`, or `Where should this be saved?` while a request from chat waits for its new project's folder |
| A request waiting for its project | `Note` | `The helper starts on this as soon as you choose: “…”`, or `Open a project to continue: “…”`, with the whole request. When chat only asked to begin, the note is `Once it is saved, tell the helper what you want to make.` |
| The board that request is for | `Note` | `For your <board> at <address>. You can change this under More.`, or `For your <board>. You can change this under More.` when there is no address |
| Continue in the project already open | `Button` | `Keep working on <title>`, present while the page asks where to save and a project is open. The title is cut at 32 characters and then `…` |
| Folder box | text input | `Folder path, for example ~/Projects/my-app`, or `Folder for the new project` while the page asks where to save; Enter opens it |
| The folder in that box, while the page asks where to save | `Note` | `The new project will be saved in <folder>`, or `No folder chosen yet for the new project.` What a box holds is not reported, so the folder Sovra suggests (or someone typed) is said here |
| Start in the folder the box holds | `Button` | `Start here`, for a request from chat, or `Open folder` for a typed path. If the folder is missing the person chooses `Create the folder` or `Cancel`. For a request from chat the picker button is `Choose another folder…` instead of `Choose a folder…` |
| The projects list | `List` | `Projects`, `Find a session or project`, `Start something new` and `Close`. Each project is a `Button` named `Show project <name>` (`Project <name>, showing` for the one in front), followed by `, 1 needs you` (or `couldn't finish`, `finished`) while something waits there. Saved terminal conversations add a count such as `, 1 saved` or `, 2 sessions · 1 saved`. A team counts once. Pressing a project puts it in front. The list holds no sessions: a phone lists those from the agents it is told about, and a search here shows the projects that hold a matching session. An unselected project without live or recent sessions also has `Remove <name> from the projects list`. With more than six projects, `Show all projects (<n> more)` |
| The conversation | `Log` | `Code conversation` |
| A request | `Comment` | its text |
| A reply | `Article` | its text, as Markdown |
| The line over a request | `Caption` | `You to #<number> <folder>`, or `You to <folder>` for a session without a number. It comes before the request. It is not a `Note`: an app takes a `Note` in the conversation for a line of it, or for the note of the step before, and an app that does not know `Caption` passes over it |
| The line over the first reply of a request | `Caption` | `#<number> <helper> · <model> · <folder>`; the number is left out when the session has none, and the model on replies of earlier requests. No time is said: an entry carries none. Later replies of the same request have no line |
| The mark beside that line | `Image` | `Sovra logo` for Sovra's own helper, otherwise the program's name |
| One step of the helper's work | `ListItem` | `<what it is> · <state>`; the state is after the last ` · ` and is one of `Waiting for you`, `Running`, `Running in background`, `Done`, `Declined`, `Blocked`, `Didn't work`. `expanded` is present when the step has a change or output to show; pressing the step opens or closes it |
| What a finished step came back with | none | a few words, inside the step's bounds |
| All of a long step that waits for an answer | `Note` | everything it would run or send, with its line breaks, after the step; a short one has only its `ListItem`. Longer than one label carries, it begins by saying how many characters are missing |
| Why a step asks, was refused or failed | `Note` | its text, after the step |
| A change | `Figure` | `Changes to <path>`, then one line per row starting with `+`, `−`, a space or `⋯` and one space; `More lines changed than are shown here.` ends a change with more lines than are kept |
| Command output | `Terminal` | its text; the last lines while the command runs |
| The answers to a step that asks | `Button` | `Allow: <what it is>` and `Decline` (displayed as **Don't allow**). Opening `More choices` in the conversation reveals `Always allow: <what it is>` and, for a file change in Manual mode, `Allow all edits`. A step that has scrolled out of the window is still named and can still be pressed |
| A question | `Legend` | `<heading>: <question>`; each answer is a `Button` named `<heading>: <answer>`, then `Skip` |
| The plan | `List` | `Plan`; inside it each item is a `ListItem` named `<item> · <state>`, the state one of `To do`, `Doing now`, `Done`, `Dropped` |
| What the helper is doing now | `Status` | a sentence; inside its bounds the latest line of thought or output, what is done so far, and a `Timer` with how long the turn has run |
| How a turn ended, or what it changed | `Note` (`Alert` for a failure) | its text, such as `Changed 2 files · +10 −3` |
| The message box | multi-line text input | `Describe your next code change`; Enter sends |
| Its buttons | `Button` | `Send`, or `Stop` while the helper works; `Undo changes` after a turn that changed files; `Redo: bring back what Go back took away` after Go back; `Attach pictures or files` (it opens the computer's file picker, so a phone is told to attach from the computer) |
| What the next request carries | `Group` | `Attached to your next request`; each item has a `Button` named `Remove <name>` |
| Beside each request | `Button` | `Go back to before this request` and `Start a new session from before this request` |
| How much the helper asks | `Button` | `<choice>. Choose how much the helper asks before it acts`: it names the current choice, and pressing it opens or closes the list of choices |
| The list of those choices, while open | `RadioGroup` | `How much the helper may do`; inside it each choice is a `Button` named `<choice>: <what it means>`, the current one `checked`. Pressing one sets it and closes the list |
| The open project | `Button` | `Project <title>. Copy its folder path` |
| Git | `ScrollView` | `Git branches, worktrees and history`, with `Show Git for <name>` when choosing a project, or `Find a branch, folder, session or commit`, `Git filter: <label>` and `Refresh Git branches and worktrees`. Choose `Review merge of <source> into <target>` or `Review pull` to open `Review Git changes`. Inspect the status before approving. |
| Project preparation | `Status` | In Chat, folder lookup and web search progress with `Cancel project preparation`. The Code page then shows `Review your project` with the editable request and a separate Start action. |
| The top bar | `Button` | `Projects`, `Git`, `Sessions` (`Sessions: 1 needs you · 2 working` when something is going on), `New session`, `Files`, `Project <title>. Copy its folder path`, `Review changes: every file that differs from the last commit`, `More: name, model, thinking, language, instructions and git`, `<Run> this project` (its name ends in `this project`; for an app or website the command stands before that, as in `Run (npm run dev) this project`), `See it running` in its place while the project runs (with `: <address>` after it when a press has to allow that address), `Deploy to <board>`, and, when the project has a board, `Runs on <name or name · address>. Change where it runs`; `Projects`, `Files`, `Review changes…` and `More: …` are `checked` while what they open is showing. `Sessions` is in the bar at every width and leads to the `All sessions` group and `New session`. In a narrow window, find `Review changes: …` under More |
| The Cockpit | `Group` | `Cockpit`, opened by the `Cockpit` button of the top bar. It is a page for the computer's own screen and a phone does not rebuild it: a phone reads a session by opening it, as from the Sessions page. Its parts still have names: the `List` `Sessions of this project`, the `Group` `Answers` on the card, the text input `Message for <session>` and, with no session in front, `Say what you want done to start a session`. When a phone opens a session while the computer shows the Cockpit, the computer shows that conversation, unless an answer is held there or words are being typed; then the Cockpit stays |
| The session's name | `Heading` | the name, over the conversation, with a `Button` `Rename <name>`. Absent in a window too short for it; the name is then under More |
| The review | `Group` | `Review changes`; a text input `Compare with a branch or commit; empty for the last commit`, `Compare`, a `Status` saying how many files differ and how many are reviewed, and per file a `Figure` with its changes and a `Button` `Mark reviewed: <path>` (`Reviewed: <path>` once marked) |
| The files | `Group` | `Files`; a text input `Find a file by name`, `Folder <name>` and `Open <name>` buttons, indented by depth, `<n> changed by the helper`, `See the change to <name>`. On a board project, `Pins of the <board>` opens the pin drawing |
| The open file | `Group` | `File viewer`; a `Code` element named `<path>` then the file's text, or a `Figure` with what the helper changed in it; `Back to the conversation` where the viewer takes the whole pane |
| The project's settings | `Group` | `More for this project`. Its parts come in this order, each starting with a `Heading`: `How it works`, then `Saving your work`, then a `Button` `Advanced` (`checked` while open; while closed its contents are absent), and last a `Group` `Put this session away`. Under `How it works`, `Who does the coding: <name>` is always a `ComboBox`. For Sovra's own helper the other pickers are `Code session model: <choice>` (`Same as chat (<chat model>)`, or `Same as chat` before a chat model is chosen, when none is set) and `How much the helper thinks: <choice>`; another helper names its own choices `<choice>: <what it is set to>`. Then `How much it asks: <mode>`, a `ComboBox` with the same choices as the mode list (`Ask first · asks before every change`, …). While phone control is on, a button `Change the Code model` (`Cancel change` while its list is open) at the end of the model row opens the named model choices below. Under `Saving your work`: a `Status` `All saved`, or a `Button` `<n> files changed since the last save. Show which` (`… Hide which` while the list is open); `Save a checkpoint…` (a commit; its box is `What changed, in a few words`, then `Save checkpoint`) and `Try an idea on a new branch…` (a new branch; its box is `Name for this try`, then `Start this try`). Under `Advanced`: `Helper style: <name>` (`Project default` when none is set) and `Language for new code: <choice>` (`Let the helper decide` when none is set) as `ComboBox`es, `Instructions · <count>`, `Show thinking` (`checked` while on), `Copy draft`, a `Status` `Branch <name>`, `Change branch…`, `New worktree…`, `Remove its own copy…` for a session in its own copy, and `Check again: refresh what is saved and the branch`. In `Put this session away`: `Archive this session`. Also `Rename`, `Session name` while renaming (`Save name`, `Cancel`), `Close More`, and, only in a narrow window, `Terminal: your own shell in the project folder` and `Review changes: every file that differs from the last commit`. An older Sovra sends `Agent: <name>`, `Archive` and a `Note` `How much it asks: <mode>` instead, with no parts |
| The session terminal | `Group` | `Terminal: your own shell in the project folder` under More opens a panel named `Terminal` under the conversation. The full-page terminal of the **Terminal** button beside **Git** is local to the computer. While that page is visible, general phone window control is unavailable. With more than one open, a `Group` named `Terminals in this folder` holds a button for each (`Show terminal 2`; the one showing is `Terminal 1, showing`), and `Open another terminal` adds one. While earlier output shows, a `Status` reads `Showing earlier output. Typing returns to the newest.` beside a `Back to newest` button. It is typed into from the computer, not a phone |
| The project's page | `Group` | `Your project, running`, while its pane is open on the computer: a `Heading` with the address, a `Status` with how it goes, and its buttons. The page itself is not reported. Pressing Run from a phone asks the helper to start the project, with its usual questions. `See it running`, `Start`, `Open this page in your own browser` and `Open in my browser` answer only at the computer |
| Services the project's `opencode.json` lists | `Group` | `Services this project uses`; each has a `Button` named `Add <name> to Connections` |
| Where a board project runs | `Group` | `Where this project runs`; a `ComboBox` `Board or computer` and a text input `Address, such as pi@raspberrypi.local` |
| The goal | `Group` | `Goal`. A `Status` reads `Goal active: <objective>`, `Goal paused: <objective>` or `Goal met: <objective>`. Buttons are `<status>. Show goal details`, and `Pause goal`, `Resume goal` or `Clear goal` for what that state allows |
| Messages waiting while the helper works | `Status` | `Goes in at the helper's next step: <text>`, `Waits until the helper finishes: <text>`, or `Kept when the helper stopped; sent only if you say so: <text>`. `Send now` is present except on the next-step line. `Remove “<text>”` drops the line |

Requests, replies and steps that have scrolled out of the window are still reported, with
`visible` false, so a phone reads the whole conversation. On the computer the ones far out
of sight are not drawn; for a phone they report what they said when they last were
(`crates/sovra-ui/src/code_view/rows.rs`). A press needs a visible target; scroll the conversation to it first.

`Projects` shows the list of projects, which stands beside the conversation in a wide
window from the start when there is more than one. **New project** (accessible name
`Start something new`) opens the folder chooser page. **All projects** puts every folder's
sessions on the Sessions page.

In a window too narrow for them side by side, Code shows one of the projects list, the
files, the file viewer or the conversation. A phone reads whichever is there and uses
`Close`, `Back to the conversation`, `Files` and `Projects` to move between them.

The settings scroll on their own: beside the conversation in a wide window, above it in a
narrower one or while a file is open. Above it, both are reported as tall as their content,
so below the settings' window the two overlap on paper.

Letting a file in that looks like it holds a password or key takes the person at the
computer. A phone that presses **Bring in anyway…**, its yes, **Save these changes** when
the question names such a file, or an `Include <path> anyway` box gets `invalid_request`
with `Something in these files looks like a password or key. Look at them and finish this
on the computer.` **Save a starting point** is answered `Saving a starting point puts this
folder's files into the project's history. Answer this on the computer.` Nothing is sent
or saved, and a question that was open stays open on the computer.

The chat model and the Code project's model are named choices, the same way the
permission list is. On the chat message box, a button named `<name>. Change the chat model`
(`No chat model yet. Change the chat model` when none is in use) opens a `RadioGroup`
named `Chat models` inside a `ScrollView` named `Chat model choices`. While open,
the picker fills the chat pane. A `Status` named `Current model: <name>`, the
`Cancel change` button and the `Search chat models` text input stay above the list.
Search matches model and provider names across the whole catalog. Changing the
query resets the scroll position and page. An empty search result shows the
`Note` `No matching models. Try another name.` Clear the field to browse again.
Scroll the named view to reveal an offscreen choice before pressing it.
Selecting **Chat** again keeps the picker open so a phone can return to the
same search. **New chat** closes the picker and opens a fresh conversation.

Beside it, while the computer is in a group, stands the
[group this chat uses](groups.md#use-a-group-in-a-chat): a button whose name starts
with `Just me.`, or `This chat can use the notes and documents <group> shares.` A
phone that presses it, or a button of the offer under it, is told `Choose which group
this chat uses on the computer.` Nothing changes then. A message sent from a phone
does not use a group chosen on the computer. It uses the one group its project is
shared with, or none. When this computer borrows an AI, such a message still goes only
to the group the chat is set to, or to nobody.

On **What may <group> ask about?**, a phone that presses the tick of a detail is told
`Choose what this group may ask about on the computer.` Nothing changes then.

Under More, while phone control is on, `Change the Code model` opens a `RadioGroup` named
`Code session models`. Each choice is a `Button` named with the name a person would
recognize (`Same as chat (<chat model>)` is one of the Code choices; an older Sovra says
`Use the chat model`). When two models share a
name, the connection is added after ` · `. The one in use is `checked`. Pressing a
choice sets it and closes the list. `Cancel change` closes the list and leaves the
model as it was. When the computer has no other model, the list holds a `Note` saying
`No other models are listed yet.` The open list shows thirty names at a time;
`Show more models` brings the next thirty. The model in use is included when
it matches the search, even if it sorts past the current page.
After the list closes, `Code session model: <choice>` still says what the project uses.

**Who does the coding** uses `set_helper` with the session ID in `agent` and the helper ID in `helper`.
It never types a helper name into the desktop. If the computer does not support
the action, choose the helper on the computer.

An open picker for language, how much the helper thinks, how much it asks, the helper style,
or which board a project runs on reports its search box (`Search...`) but not its
choices: a phone chooses by typing the choice there and pressing Enter, and reads the
picker's name again to see what it is now set to.

**Choose a folder…** opens a window of the computer's own, which a phone can neither see
nor close. Pressed through phone control it does not open; the page says to type the
folder's path instead. A phone offers the folder box and the projects, not that button.

<a id="my-ais-on-a-phone"></a>

## Your chat AI on a phone

**Your chat AI** is the first part of **Models**: the chat AI, how long it thinks,
and an AI for each question difficulty. A phone opens it with **More → Models**.
The desktop sidebar has no **My AIs** entry, so a phone lists none: a phone's
**More** list is the sidebar's entries, read from the observation.

A phone rebuilds Models from the same observation, so every control of this part
has a name, and its headings and explanations are named too (`Heading` and plain text).
`crates/sovra-ui/tests/styling/chat_ai_phone.rs` presses each control through the
phone's own request path and keeps the observations in
`crates/sovra-ui/tests/fixtures/phone/my-ais*.json`, which the phone apps test
against. The files keep that name so the phone apps find them where they did.

| What | Role | Name |
| --- | --- | --- |
| The page, scrolled as one | `ScrollView` | `Models`. A page that names its scroller is read whole: what is under the window's edge is reported (`visible: false`) and a phone scrolls this before pressing it |
| The page's title | `active_tab_title` | `Models`, with `active_tab` `Models`. See [Native result payloads](#native-result-payloads) |
| The parts of the page | `Heading` | `Your chat AI` at the top and `Browse all models` at the end. The same words name a `Button` at the top, so go by the role as well as the name |
| The chat AI | text | `Ready to answer in Chat`, its name, its estimated cost and what it is good for |
| Go to the chat, change the AI | `Button` | `Go to chat` (opens the chat with the box ready; a phone follows to its Chat screen), `Change the selected AI` (`checked` while the other AIs are listed; each is a `Button` named `Use <name>. <cost>. <good for>`). Before a chat AI is ready the next setup step is here instead, such as `Add OpenRouter key` |
| The full catalog | `Button` | `Open the full list of models` at the end of the page, and `Browse all models` at its top |
| How long the chat AI thinks | `ComboBox` | `Chat AI thinking: <level>` |
| Sorting by difficulty | `Switch` | `Choose an AI by how hard the question is`, `checked` while on |
| Each difficulty's AI and thinking | `ComboBox` | `AI for simple questions: <name>` (`Use my chat AI` when none is set), `Thinking for simple questions: <level>`, and the same for `medium` and `complex` |
| How questions are sorted | `Button` | `Quick rules. …` and `Laya, on this computer. …`; the one in use is `checked` |
| Laya | `Button` | `Download Laya`, `Stop download` while it downloads, `Delete Laya` once it is there; its state is text named `Laya: …` |
| Try a question | `TextInput`, `Button` | `Type a question to see how it is sorted`, then `Sort it` (or Enter); the answer is text |

A picker names what it is set to after `: `, since what it shows is never reported.
While one of these pickers is open, each of its choices is a `ListBoxOption` named with
the choice, and the picker is `expanded`. Pressing a choice sets it and closes the
list; Escape closes it unchanged. Its search box (`Search...`) is reported too, for a
list too long to show at once.

## Workflows by message

A phone reads workflows, their runs and their open questions from the computer's
own records, and acts on them, without going through the window. This section is
the whole contract. A phone app is built from it and from
[the fixtures](#workflow-fixtures).

**Ask which computer this is first.** A computer that answers these messages lists
`workflows` in `features`. With one that does not, a phone uses the
[Workflows page as it is on screen](#workflows-on-a-phone).

**It works while Sovra's window is closed**, as long as Sovra is still running.
**Building a workflow by chat is the one exception and needs the window**: sending a
task or a change by message, and `approve_plan`.

A phone can read and do what is written here and nothing else. It cannot create,
rename, edit, undo or delete a workflow, bring back a version, or answer a change
that Sovra's helper suggests. Those are done on the computer.

### Whether the computer has it

`ready`, the answer to Hello, has an optional `features`: a list of short names. A
computer that answers this section lists `workflows`.

| `features` in `ready` | The phone |
| --- | --- |
| Holds `workflows` | Shows Workflows |
| Has no `workflows`, or `features` is missing | Shows "Update Sovra on your computer to use Workflows." and sends nothing from this section |

Look there first. An older computer cannot read these requests: it answers
`invalid_request` and ends the connection. `PROTOCOL_VERSION` stays 1. Ignore a name
in `features` you do not know.

**An older phone goes on working with a newer computer.** The fields it may not know
are `features` in `ready`, `workflow_plans` on a message, `question` on a
notification, and `chats` and `chat` beside the open questions. It passes over all of
them. A workflow's question is never put in
the `approvals` of a chat: a phone that meets a choice there it does not know cannot
read the page at all.

### Whose words

Text comes in two shapes. Never draw one as the other.

| In the message | Whose words | How to show it |
| --- | --- | --- |
| A string, `"Move \"a.pdf\" from \"Invoices\" into \"Paid\"."` | Sovra's. Every word that is not Sovra's own stands in it between double quotes, and nothing inside can end the quotes: the workflow's own words, the name of a person and the name of a phone | As Sovra's own text |
| An object, `{"quoted": "File my invoices"}` | Somebody else's: whoever wrote the workflow, an AI model, a file, a person | Set apart from Sovra's words, in a line or a block of its own. Never inside a sentence of the phone's, and never as the only words on a button that acts |

- Both are one line of plain text. Where a line ended there is a mark, and where a
  character does not show the text says so. Never draw either as Markdown, and never
  make a link of any part.
- `{"quoted": "…", "cut": true}` was too long and ends in `…`. `cut` is left out
  otherwise.
- Let long text wrap or scroll. Do not shorten it.

### Asking

These are values of `query.kind` in a [`data`](#record-reads-data) request, with the
same session, sequence and time limit. They change nothing, so a phone may ask again
at any time.

| `kind` | Fields | Gives |
| --- | --- | --- |
| `workflows` | `view` | Every workflow as a row, and how things stand overall |
| `workflow` | `id`, `view` | One workflow: what starts it, its steps, what it can do, and what may be pressed |
| `workflow_runs` | `id`, `after`, `limit` (1 to 50, 20 when left out), `view` | One page of its runs and tries, the newest first |
| `workflow_run` | `run`, `view` | One run or try, step by step |
| `workflow_questions` | `view` | The open questions of every workflow |
| `workflow_question` | `question`, `view` | One open question, whole |

`id`, `run` and `question` are needed where they are listed. `view`, `after` and
`limit` can be left out.

- **Names of things are opaque.** `id`, `run`, `question`, `step`, `stop`, `plan`,
  `after` and `next` are text of at most 256 bytes. Send back what you were given.
  Never build one or take one apart.
- **`view` saves sending the same thing twice.** Every answer has a `view`. Send it as
  `view` in the next request for the same thing. When nothing changed the whole
  answer is `{"unchanged": true, "view": "<the same>"}`; keep what you have.
- **Something that is gone is not an error.** `workflow`, `runs`, `run` or `question`
  is then null, and `gone` says why in a sentence.
- **`busy`** means Sovra is still starting up or is busy reading. Ask again shortly.
  `workflows` and `workflow` are answered while Sovra starts, with `runs.state` or the
  buttons' reasons saying so; the others are `busy` until it has.
- **`storage_unavailable`** means it could not be read, or that this computer cannot run
  workflows. Show the message. For a read, `outcome_unknown` means that it took too long.
- **How often to ask:** every 2 seconds while something in progress is open on
  screen, every 15 seconds for anything else on screen, and never in the background.
- Times are milliseconds since 1970 in fields that end in `_ms`.
- Every field shown below is always there unless the text says it can be left out.

**A later Sovra may send more.** Ignore a field you do not know. Where a field has a
list of values, the text says what to do with another one. A row that cannot be read
is left out and counted, "1 more on your computer". It never costs the rest of the
page.

#### `workflows`

```json
{
  "view": "5f1c0a9b7e3d2146",
  "workflows": [
    {
      "id": "art-1765350000000-4",
      "name": {"quoted": "File my invoices"},
      "on": true,
      "next": null,
      "changes_not_in_use": false,
      "suggestions": 0,
      "questions": 1,
      "running": 1,
      "last_run": {
        "run": "run-7c21",
        "words": "Waiting for an answer.",
        "started_at_ms": 1765350000000,
        "ended_at_ms": null,
        "in_progress": true,
        "simulated": false
      },
      "problem": null,
      "changed_at_ms": 1765340000000
    }
  ],
  "overall": {"running": 1, "questions": 1, "stopped": null},
  "runs": {"state": "ready", "words": null}
}
```

Workflows with an open question come first, then the one changed last. All of them
are in the one answer. Sovra keeps at most 500. When there are none, say "You have no
workflows yet. Make one on your computer, or describe a task in a chat."

| Field | Meaning, and what to show |
| --- | --- |
| `name` | What the list on the computer calls it. Two workflows with one name are told apart by a number after it, `Say Hello (2)`. Every answer with a `name` has the same one. It can change when another workflow is renamed or deleted, so tell workflows apart by `id` |
| `on` | It starts by itself at its set time. Show "On" or "Off", as a word, only where the workflow has a time. One that is run by hand is never on, and can be run |
| `next` | What is left to do, `{"kind": "turn_on", "words": "Ready to turn on"}`. `kind` is `finish` ("Not ready yet"), when something is to fill in or fix, or `turn_on`, when it starts by itself and waits for the switch, or is on and a change waits for a yes. Null when there is nothing to do: it is run by hand and ready, or it is on and what it is now is in use or will be by itself. Also null when all that is left is to answer a waiting suggestion, and then `suggestions` is above 0. Show `words`, for another kind too |
| `changes_not_in_use` | On, and changed since. "Changes not in use yet" |
| `suggestions` | 0, or 1 when any change Sovra's helper suggests waits for an answer: "A change is waiting for you on your computer". The answer about one workflow has their number |
| `questions` | Open questions, those of tries included. Above 0: "Needs you" |
| `running` | Runs and tries that have started and not ended. Above 0: "Running" |
| `next_start` | Only there when it is on, starts by itself and there is something to say: [when it starts next](#workflow-next-start). Show it as it is |
| `last_run` | The newest run or try, or null. `words` says how it ended or where it stands. When `simulated`, put "Test run" beside it |
| `problem` | Why it cannot be opened, or null. When there is one, show it, and offer only `turn_off` |
| `overall.stopped` | Null, or `{"stop": "…", "words": "Every workflow is stopped. You stopped them, from \"Sam's phone\"."}`. Keep `stop` for `let_run_again` |
| `runs.state` | `ready`. `starting` while Sovra reads back what it was doing. `unavailable` when this computer cannot run workflows. In the last two, `words` says so, `last_run` is null and the counts are 0. Treat another value as `unavailable` |

<a id="workflow-next-start"></a>

**When it starts next.** `next_start` is one sentence in Sovra's words, on a row of the
list and on the `workflow` itself:

| When | `next_start` |
| --- | --- |
| Its time is to come | "Next: Monday 28 December at 8:00." |
| Its time has come, or was missed and is made up for | "Due at 8:00. Starts in a moment." |
| It has no time left | Why, and what the person has to do: "Its last time has passed. To have it start again, choose another time." |

The field is **not there** when the workflow is off, when it starts only by hand, while
Sovra starts up and while every workflow is stopped. A time is the time on the
computer's clock, so never work it out on the phone.

#### `workflow`

```json
{
  "view": "…",
  "workflow": {
    "id": "art-1765350000000-4",
    "name": {"quoted": "File my invoices"},
    "description": {"quoted": "Files each invoice once it is paid"},
    "hash": "<64 hexadecimal digits>",
    "changed_at_ms": 1765340000000,
    "on": false,
    "in_use": {
      "hash": "<64 hexadecimal digits>",
      "words": "You said yes to it, from \"Sam's phone\".",
      "at_ms": 1765341000000,
      "lines": null,
      "not_read": null
    },
    "changes_not_in_use": false,
    "helper_built": false,
    "suggestions": 0,
    "when": {"text": "When: I press Run.", "at_a_time": false, "cut": false},
    "steps": [
      {
        "step": "s2",
        "number": "2",
        "depth": 0,
        "under": null,
        "text": "If [the text from step 1] contains \"paid\":",
        "cut": false,
        "marks": [],
        "notes": []
      },
      {
        "step": "s3",
        "number": "2.1",
        "depth": 1,
        "under": {"step": "s2", "part": "then", "words": "Then"},
        "text": "Do: move \"a.pdf\" from \"Invoices\" into \"Paid\".",
        "cut": false,
        "marks": [],
        "notes": []
      }
    ],
    "notes": [
      {
        "kind": "worth_knowing",
        "text": "The waits in this workflow can add up to 1 hour and 5 minutes, longer than the 1 hour one run may take. A run that waits that long is stopped by its time limit. Give the workflow more time, or its waits less."
      }
    ],
    "more_notes": 0,
    "can_do": {
      "reads": ["Files in a folder: \"/home/sam/Invoices\""],
      "changes": [
        "Files in a folder: \"/home/sam/Invoices\". There is a way back, but Sovra cannot do it for you yet",
        "Files in a folder: \"/home/sam/Paid\". There is a way back, but Sovra cannot do it for you yet"
      ],
      "sends": [],
      "asks": []
    },
    "can_now_do_more": [],
    "tried": {
      "worked": true, "kind": "worked", "words": null, "problem": null,
      "at_ms": 1765340900000
    },
    "try": {"can": true, "reason": null, "to_fix": []},
    "run": {"can": true, "reason": null, "to_fix": [], "ask": null},
    "turn_on": {
      "can": false,
      "reasons": [{"kind": "already_on", "text": "This workflow runs when you press Run. There is nothing to turn on."}],
      "ask": null
    },
    "questions": ["run-7c21:s2/ask/1"]
  },
  "gone": null
}
```

| Field | Meaning, and what to show |
| --- | --- |
| `description` | Null when it has none |
| `hash` | The workflow exactly as it is in this answer. It is what `seen` is filled with |
| `in_use` | The version a person last said yes to, by **Run**, by the switch or by **Make it live**, or null when there was none. It stays after turning off |
| `in_use.lines` | How that version reads, when it is another one than the answer shows, whether the workflow is on or off. Head it "What starts by itself now" while it is on, and "The version last used" while it is off. Each line is `{"number": "2.1", "depth": 1, "text": "…", "cut": false}`, in reading order: first what starts it, then its steps. `number` is null for a line that is no step, such as "Otherwise:". Null when what is shown is that version |
| `in_use.not_read` | Null, or why that version cannot be read. It stands in place of `lines`, under the same heading, and is there while the workflow is off too. Show it. Sovra does not run that version, `can_now_do_more` is empty because nobody knows, and the next yes is asked for everything |
| `when` | What starts it. Show it above the steps. `at_a_time` is true when it starts by itself |
| `next_start` | Only there when it is on, starts by itself and there is something to say: [when it starts next](#workflow-next-start). Show it under the name |
| `steps` | Every step in reading order, at most 200. Show `number` and `text`, moved in by `depth`. Sovra makes no workflow with more. A file that has more shows the first 200, and `notes` says how many it has |
| `under` | Null, or the **If** a step stands in and which of its two lists. `part` is `then` or `otherwise`. Write `words` once above the first step of each list, for another value too |
| `text` | The step as a sentence. One over 2,000 characters ends in `…` and `cut` is true |
| `marks` | `cannot_be_undone`, `leaves_this_computer`, `read_by_your_ai` or `asks_you_first`. Show `words` beside the step, for another value too. Never a colour alone |
| `notes` | What is to be known about that step. `kind` is `fill_in` ("To fill in"), `fix` ("To fix") or `worth_knowing` ("Worth knowing"); for another value show the text alone. The first two stop the workflow being tried, run and turned on. The outer `notes` are about no one step: the start, a limit, the workflow as a whole. All of them together are at most 50, so that every kind of thing is said before one is said again |
| `more_notes` | How many more there are. Above 0, write "4 more on your computer" under the steps |
| `can_do` | **What it is allowed to do.** Show all four lists under "It reads", "It can change", "It can send to" and "It will ask", and write "Nothing", "Nothing", "Nowhere" and "Never" for an empty one. `sends` holds everywhere its words go: the apps it sends to, those it looks things up in, and the AI. A line in a chat and a notification are in no list. It is never cut, because it is what the person allows. A step adds at most two lines to one list |
| `can_now_do_more` | What it can do now that the version in use could not. Empty when that is nothing, and when `in_use.not_read` says why nobody knows. It is never cut either. It is a few lines for each step at most |
| `helper_built` | It was never put to use, and Sovra's helper made or changed parts of it |
| `tried` | For the person to read. Nothing waits for a try. Null when no try of the workflow exactly as it is in this answer has ended. A try of an earlier version does not count and is only in its runs. `kind` and `words` are those of its [`try_result`](#workflow-try-result). `problem` is the first thing that went wrong, and null when there is nothing to fix |
| `try`, `run`, `turn_on` | Whether each may be pressed now. When not, show the button as unavailable with the reasons under it |
| `turn_on.reasons` | Everything that stops it. `kind` is one of [the kinds of refusal](#workflow-refusals). For another value show `text` alone. The switch is also unavailable, with its reason, when there is nothing to turn on (`already_on`: it is on as it is, or it is run by hand) and while a change the helper suggests waits for an answer (`suggestion_waiting`). None of these is a fault. Leave the switch out for a workflow without a time (`when.at_a_time` is false) |
| `run.ask`, `turn_on.ask` | Null, or a question to put to the person before sending: what is new to them, or whether to run now a workflow that also starts by itself. Send `confirmed: true` only after their yes. Show all of it: everything new is in it, and of a long text that changed it says how many letters are as before. When what is new does not fit in 2,000 letters, or part of it had to be left out, both are null and neither button can be pressed: the reason, of the kind `not_ready` in `turn_on.reasons`, is "What is new in it is too long for a phone. Read all of it on your computer first." Such a `run` or `turn_on` is refused with that also when it says `confirmed` |
| `questions` | Its open questions, by name |

**Which version this is.** `hash`, `when`, `steps`, `notes`, `can_do`, `tried` and the
three buttons are about the workflow as it is on the computer now, with every change
made. While it is on and `changes_not_in_use` is true, another
version is what starts by itself. Say "Changes not in use yet", and show `in_use.lines`
under "What starts by itself now".

**`run` runs what is on screen.** A yes to it is also a yes to that version: it is put
to use, and from then on it is the one that starts by itself when the workflow is on.
The first `run` of a workflow asks what it will do outside Sovra, and a later one asks
only when something in that is new ([What a person agrees
to](workflow-internals.md#what-a-person-agrees-to)). `turn_on` for a workflow that is on
and was changed puts the change to use without a run. While everything is stopped neither
`try` nor `run` can be pressed, and
`overall.stopped` in the list has the stop to end.

#### `workflow_runs`

```json
{
  "view": "…",
  "id": "art-1765350000000-4",
  "name": {"quoted": "File my invoices"},
  "runs": [
    {
      "run": "run-7c21",
      "words": "It finished. Every step that should run has run.",
      "started": "You started it, from \"Sam's phone\".",
      "started_at_ms": 1765350000000,
      "ended_at_ms": 1765350004000,
      "in_progress": false,
      "waiting_its_turn": false,
      "questions": 0,
      "simulated": false
    }
  ],
  "next": "<opaque>",
  "older": 240,
  "not_started": [
    {"at_ms": 1765330000000, "why": "The workflow had reached its limit on runs for that day."}
  ],
  "gone": null
}
```

Send `next` as `after` for the page that follows. Null means nothing is older.
`older` counts what comes after this page. `not_started` lists starts that did not
happen, the newest first, at most 50, and is empty on every page but the first. Its
`why` says what was so then. A run with `waiting_its_turn` has not begun:
`started_at_ms` is when it was asked for.

**A run that started by itself** says so in `started`, with the time on the computer's
clock. One that started late also says when it was due and most likely why. A set time
at which no run started is in `not_started`: `at_ms` is then when it was due.

#### `workflow_run`

```json
{
  "view": "…",
  "run": {
    "run": "run-7c21",
    "workflow": "art-1765350000000-4",
    "name": {"quoted": "File my invoices"},
    "same_as_now": true,
    "simulated": false,
    "words": "Needs you: a step did not work.",
    "started": "You started it, from \"Sam's phone\".",
    "started_at_ms": 1765350000000,
    "ended_at_ms": null,
    "in_progress": true,
    "waiting_its_turn": false,
    "trouble": null,
    "steps": [
      {
        "step": "s3",
        "number": "2.1",
        "depth": 1,
        "under": {"step": "s2", "part": "then", "words": "Then"},
        "text": "Do: move \"a.pdf\" from \"Invoices\" into \"Paid\".",
        "cut": false,
        "state": "needs_you",
        "words": "Needs you",
        "why": "There is no file called \"a.pdf\" in \"Invoices\".",
        "tries": 1,
        "started_at_ms": 1765350001000,
        "ended_at_ms": 1765350002000,
        "would": null
      }
    ],
    "questions": ["run-7c21:s3/trouble/1"],
    "try_result": null
  },
  "gone": null
}
```

**The steps are those of the version the run was made from.** An older run shows its
own steps, never today's. `same_as_now` says whether the workflow is still that
version. When Sovra no longer has the version, `steps` is empty, `trouble` says so, and
the text in `name` can be empty: show "A workflow". When the beginning of a run's history
can no longer be read, `workflow`, `started` and `started_at_ms` are null.

| `state` | `words` |
| --- | --- |
| `not_yet` | Not yet. The run is going, and has not come to it |
| `not_reached` | Not reached. The run is over, or was stopped here |
| `waiting` | Waiting |
| `running` | Running |
| `done` | Done |
| `failed` | Did not work |
| `needs_you` | Needs you |
| `put_back` | Put back |
| `cannot_tell` | Cannot tell |
| `refused` | Refused. The step was not allowed |
| `said_no` | Said no. A person answered its question with a no |
| `nobody_answered` | Nobody answered. Its question ran out of time |
| `skipped` | Skipped |
| `would_do` | Would do. Only in a try |

In the table, the word is what stands before the first full stop, and the rest explains
it. Show `words`, for a state that is not in the table too.
`why` says in a sentence why a step stands there. It can be there for `failed`,
`needs_you`, `cannot_tell`, `refused`, `said_no` and `nobody_answered`, for a `waiting`
step that is about to be tried again, and for a `not_reached` step the run was waiting
at when it stopped. It is there for a `done` step when a person said that it was done:
"You said that this was done. Sovra did not see it happen itself." It is there
too for a question nobody answered in time, which still counts as one of `tries`: it
says that the run carried on, or who else was asked. A try that ended because of an answer, or for want of one, says why
in `try_result`, and its step does not. Show it whenever it is there, for any state.
`trouble` says why Sovra does nothing more with the run, or is null.

`words` of a run is the same sentence here, in `workflow_runs` and as `last_run.words`
in the list. When the list cannot read a run at that moment, it has a shorter one:
`"Waiting for its time."`, `"Needs you."` or `"Stopping."`. The next read has the whole.

**A try is headed "Test run" everywhere**, from its first step to its end:
`simulated` is true and nothing outside Sovra was changed. A try does really look: it
reads files and connected apps, and a step that asks the AI gives the AI what was read.
In a try, a step with the state `would_do` has `would`:

```json
{
  "kind": "do",
  "text": "Would move \"a.pdf\" from \"Invoices\" into \"Paid\".",
  "because": "It would change something, so Sovra only shows it.",
  "assuming": ["If the answer to step 2 is yes."],
  "given": [
    {"name": "Folder to move into", "value": "\"/home/sam/Paid\"", "comes_from": null}
  ],
  "put_back": "The way back: move \"a.pdf\" back out of \"Paid\" into \"Invoices\".",
  "covers": null,
  "marks": [],
  "cut": false
}
```

`kind` is `do`, `ask`, `wait`, `stop`, `either_way` (an **If** whose answer the try
could not know) or `would_stop_here`. Show `text`, for another value too.
`value` is Sovra's text: a word that is somebody else's stands in quotes in it, a number
does not, and `"[the text step 1 would give back]"` stands for what is not known yet.
Show it as it is. `comes_from` says where the real value will come from when `value`
only stands in for it. `covers` is what a yes to the question would let through: `"A yes
would let Sovra move \"a.pdf\" from \"Invoices\" into \"Paid\"."`. `because`, `put_back` and `covers` can
be null. At most 16 values are given. `assuming` has at most 10 lines, the ones nearest
to the step. `cut` says that something was left out.

`put_back` says what would put the change back. **Sovra cannot do that in this
version**, after a real run either, so it is words to read and never a button.

<a id="workflow-try-result"></a>

`try_result` is null until a try has ended. Then:

```json
{
  "worked": false,
  "kind": "nobody_answered",
  "words": "The test run ended early, because nobody answered \"Is this invoice paid?\". Start it again and answer, to see the rest.",
  "problems": [],
  "not_checked": [
    {
      "kind": "not_done",
      "text": "Step 2 was not really done, because it would change something. Sovra could not check that it would work."
    }
  ]
}
```

| `kind` | How the try ended | Heading and sign |
| --- | --- | --- |
| `worked` | It showed the whole workflow, and nothing was wrong | "It worked", with the sign of something done |
| `did_not_work` | Something is wrong, and `problems` says what | "It did not work", with the sign of a failure |
| `nobody_answered` | Nobody answered its question, and the workflow ends there then | "It ended early", and **not** with the sign of a failure |
| `said_no` | A person said no to its question | The same |
| `stopped` | A person stopped the try | The same |

For another value show "It ended early" when `problems` is empty, and "It did not work"
when it is not. Never a sign alone. `worked` is true for the first of them only: after
a try that ended early, what comes after was not shown. None of them keeps a workflow
from being run or turned on.

**Only `did_not_work` is a failure.** `nobody_answered`, `said_no` and `stopped` are
calm: the workflow did what it says, and there is nothing to fix. Give them the sign
you use for something that was put off, and no colour of an error.

`words` is null, or says that the try ended early, why, and what to do. Show it once,
under the heading. It is only ever there for a try: after a real run that ended by a no,
`try_result` is null, and nobody is told to answer yes. The reason stands nowhere else
in the answer: `words` of the run is "Ended early. Nothing was changed.", or "Stopped.
Nothing was changed." for `stopped`.
The step where it ended has its state and no `why`. For `stopped` it is `not_reached`,
and its `why` says that the run was waiting there.

`problems` is a list of texts, one or two sentences for each thing that is wrong, in
Sovra's words: "A real run would stop at step 3.3, if the answer to step 3 is no. …". An
entry is never an object. There are at most 12, then one more that says how many are
left out: "And 3 more." It is empty for every `kind` but `did_not_work`. A try that a
person stopped after it had shown something wrong is `did_not_work` and has `words` as
well. Show both.

**Show `not_checked` under every ended try, one that worked too.** A try shows what
each step would be given. It does not show that a folder is there or that a message
arrives.

<a id="workflow-questions"></a>

#### `workflow_questions` and `workflow_question`

`workflow_questions` answers `{"view", "questions", "more", "chats"}`: at most 100, the
one that runs out of time first at the top, and how many are not in the list. Those
cannot be read by name either until others are answered: say "3 more on your computer".
`workflow_question` answers `{"view", "question", "gone", "chat"}`.

**Which chat a question stands in** is beside the questions and not in them, because a
phone leaves a question with a field it does not know to the computer. `chats` has the
name of a question and the chat its line is in, `{"run-7c21:s2/ask/1": "chat-…"}`. A
question that is in no chat, such as that of a try, is not in it. `chat` is that chat, or
null. The chat holds what was asked and, once it is given, the answer
([Where a run talks](workflow-internals.md#where-a-run-talks)). The answer itself is
given by name from here, never by a message in that chat.

One question:

```json
{
  "question": "run-7c21:s2/ask/1",
  "whole": true,
  "content": "<64 hexadecimal digits>",
  "run": "run-7c21",
  "workflow": "art-1765350000000-4",
  "name": {"quoted": "File my invoices"},
  "step": "s2",
  "simulated": false,
  "asks": {"quoted": "Is this invoice paid?"},
  "trouble": null,
  "about": {
    "text": "Move \"a.pdf\" from \"Invoices\" into \"Paid\".",
    "places": [
      "Folder to move from: it can change things in \"/home/sam/Invoices\".",
      "Folder to move into: it can change things in \"/home/sam/Paid\"."
    ],
    "cannot_be_undone": false,
    "leaves_this_computer": false
  },
  "answer": {"kind": "yes_or_no"},
  "you_may_answer": true,
  "who_may_answer": "You can answer.",
  "expires_at_ms": 1765436400000,
  "then": {"kind": "refuse", "words": "If nobody answers in time, the workflow stops."}
}
```

| Field | Meaning, and what to show |
| --- | --- |
| `step` | The step that asks, as in the run's `steps` |
| `asks` | The workflow's own question. Null when a step went wrong |
| `trouble` | What went wrong, why, and at its end what helps to decide, all in Sovra's words. Show all of it: it can be several sentences. Null for a question of the workflow's own. Exactly one of `asks` and `trouble` is there |
| `about` | Sovra's own description of the action the question is about, written from what is really there: the real file, the real words, the real person. With `asks`, it is what a yes lets Sovra do. With `trouble`, it is what the step was going to do, and what **Try again** does. Null when there is no such action |
| `about.text` | The exact content, all of it. **It is never cut**. A sentence can follow about a file that Sovra looked for as it asked: `There was no file of that name in the folder "Invoices" when this was asked.` With `trouble`, that look is later than the reason `trouble` gives, and the sentence says so: `Sovra looked again as it asked you this, and there was no file of that name in the folder "Invoices".` |
| `about.places` | Every folder or address the action can reach, in full, with the part it plays |
| `about.cannot_be_undone` | "Cannot be undone" |
| `about.leaves_this_computer` | "Leaves this computer" |
| `simulated` | A try asks it. Head it "Test run". The answer counts only for the try and changes nothing |
| `you_may_answer` | When false, show `who_may_answer` and no buttons |
| `expires_at_ms`, `then` | When it runs out of time, by the computer's clock, so show the day and time and do not count down. What happens then: `refuse`, `carry_on` or `ask_someone_else`. Show `then.words` whole and above the answers, also when `you_may_answer` is true, and for another value of `kind` too. It says who is asked next. When a choice or what is written in a box is given to an app, it begins with that: `Your answer goes to Notion. If nobody answers in time, the workflow stops.`, or `What you write in "Topic" goes to Notion.` when there are more boxes. In a try it names only the apps in which something is looked up. It does not say when only the AI or a file step gets the answer. Both are null for a step that went wrong, which waits as long as it takes |

**Show all of `about` above the buttons.** Head it "If you say yes" beside `asks`, and
"What this step does" beside `trouble`. The workflow's own question can say anything;
`about` is what is really done.

**`trouble` ends with what helps to decide.** When `carry_on` is one of the choices,
nobody knows whether the step was done, and it ends "If you can, check whether it was
done before you answer. If it was, choose “It did happen: carry on”." Otherwise, when
`try_again` is one and `about` is there, it ends "Trying again does exactly this once
more.", where "this" is what `about` says. It is part of the text and has no field of
its own. Do not take it out or write it again.

`answer.kind` says what to draw:

| `kind` | With it | Draw |
| --- | --- | --- |
| `yes_or_no` | | **Yes** and **No** |
| `choice` | `options`: `[{"option": 1, "label": {"quoted": "Paid"}}]` | Each option to pick from, a button to send it, and **No** |
| `form` | `fields`: `[{"field": 1, "label": {"quoted": "Invoice number"}, "type": "text"}]`. `type` is `text`, `number` or `yes_no` | A box for each, all needed, a button to send them, and **No** |
| `decision` | `choices`: `[{"choice": "try_again", "label": "Try again. If it did happen, it may happen twice"}]`. `choice` is `try_again`, `carry_on` or `leave_it` | A button for each, with its `label` exactly |
| Another kind, `type` or `choice` | | "Answer this on your computer.", and no buttons |

**A question with a way for yes and a way for no is a `choice`** with two options, "Yes"
and "No", in that order. Its option "No" lets the workflow go the way it has for a no,
and has to be sent as that option. `{"kind": "no"}` ends the run. So never put a second
**No** beside those two: for a `choice` of exactly these options, draw the two buttons and
nothing else. To end the run instead there is `stop_run`.

**One part that is not known leaves the whole question to the computer.** One field of
another `type`, or one `choice` of a `decision` that is not in this table, and there is
no button at all, **No** included: the person is not shown half of what they can decide.

**When each button can be pressed.** **No**, and a choice that only stops the run, can
be pressed as soon as the whole question has arrived. **Yes**, a choice, a form, and
every choice that lets the workflow go on wait until the question was read, by the rule
the computer has:

- What has to be read is everything that stands above the buttons, as one text: the
  question or `trouble`, `about`, and by when to answer.
- It is read when its **start** and its **end** have each been in sight. That need not be
  at the same moment, and nothing asks whether the middle was. A question that fits on
  the screen is read at once.
- An end that was in sight stays read. Scrolling back, turning the phone and opening the
  question again take nothing away.
- A question whose `content` is another one now is read again from nothing.
- Until then show "Read to the end first" beside the buttons, or "Read it from the start
  first" when only its end has been in sight.

Where `about` is null, the rest is what has to be read. Where `about` is there and a
part of it cannot be read, those buttons cannot be pressed at all. **No** and `leave_it`
can.

| Only stops the run | Lets the workflow go on |
| --- | --- |
| **No**, of every kind that has it | **Yes** |
| `leave_it` | Any option of a `choice`, and a `form` that is sent |
| | `try_again` and `carry_on` |

The option "No" of a question with two ways is an option like any other: it lets the
workflow go on, and waits until the question was read.

**A long question comes in two parts.** In the list, a question that holds more than
16 KiB, or that comes after 256 KiB of others, has `whole` false and no `content`,
`about` or `answer`. Show **Read it all**, which reads `workflow_question`. That
answer is always whole. Only a phone that was sent the whole question has the
`content` an answer needs.

A notification of kind `workflow` carries `question` when it is about an open one.
Pressing it reads that question. The notification's `title` can hold the workflow's
name, so show it as the title of the notification and not inside other words.

### Doing

`op` is `workflow`, with `generation`, `session` and `sequence` as in every other
request, a `press`, and one `request`:

```json
{
  "version": 1,
  "operation": {
    "op": "workflow",
    "generation": "<64 hexadecimal digits>",
    "session": "<64 hexadecimal digits>",
    "sequence": 7,
    "press": "4f0c6a1e9d2b47538c1a0e6f7b3d5a92",
    "request": {"act": "run", "id": "art-1765350000000-4", "seen": "<64 hexadecimal digits>"}
  }
}
```

| `act` | Fields | What it does |
| --- | --- | --- |
| `try` | `id`, `seen` | **Test run.** Goes through the workflow as it is, on or off. Nothing outside Sovra is changed. A person never has to do this first. It really reads files and folders, looks things up in apps and gives the AI what was read. While the person has not agreed to some of that, `try.can` is false and `reason` says what it is, such as `This test run will: List the files in "/home/sam/Invoices". Say yes to that on your computer first.` A `try` that is sent anyway is refused with `confirm`. That yes is given only on the computer, so there is no `confirmed` here |
| `run` | `id`, `seen`, `confirmed` | **Run.** Runs the workflow as it is on screen, and puts that version to use. Asks first when something in it is new, or when it also starts by itself; one `confirmed` answers both. The run talks in the chat the workflow last ran from or was built in, otherwise in its own |
| `stop_run` | `run` | Stops one run or try |
| `turn_on` | `id`, `seen`, `confirmed` | Switches on one that has a set time, as it is on screen. For one that is on and was changed, puts the change to use |
| `turn_off` | `id` | Switches it off, so it no longer starts by itself. Its runs in progress stop, so say that before |
| `stop_everything` | | Stops every run of every workflow. Nothing starts until workflows are let run again |
| `let_run_again` | `stop` | Lets workflows start again. What was stopped stays stopped. When Sovra can no longer read what it kept of a stop, a phone cannot end it: it is refused with the kind `stopped`, and `reason` says to do it at the computer |
| `answer` | `question`, `content`, `answer` | Answers an open question |
| `move_on` | `question`, `content` | Only in a try. Goes on now as if nobody had answered, so the person sees what silence does |
| `approve_plan` | `chat`, `plan`, `assumptions` | **Build it.** Needs the window. See [The plan](#the-plan-on-a-phone) |
| `decline_plan` | `chat`, `plan` | **Not now** |

Every field is needed except `confirmed`, which is false when left out.

`answer` is one of these. It has to fit the question's `answer.kind`. `no` fits every
kind but `decision`, and ends the run.

```json
[
  {"kind": "yes"},
  {"kind": "no"},
  {"kind": "choice", "option": 2},
  {"kind": "form", "values": [
    {"field": 1, "text": "INV-204"},
    {"field": 2, "number": "12.50"},
    {"field": 3, "yes": true}
  ]},
  {"kind": "decision", "choice": "try_again"}
]
```

Options and fields are named by their number and never by their words. A number is
text, with a point and no separators. A text is at most 4,000 characters.

**What the person was looking at goes with the press.** `seen` is the `hash` of the
workflow on screen, `content` the hash of the question, `stop` the stop, and `plan`
the plan. When that is no longer what is there, nothing is done and the refusal has
the kind `changed`, also when the press has `confirmed`. Read it again, show it, and let
the person decide anew. Never put the newer hash in and send it for them. Stopping and
turning off carry no hash: they are never refused because something changed.

**One press is done once.** `press` is 32 hexadecimal digits in lower case: 16 random
bytes, made when the person presses.

- Send it once. Never send it again by itself, whether after a timeout, after
  connecting again or from a queue.
- An answer whose `outcome` is missing or is not one of the two below counts as no
  answer. It may have been done.
- When no answer came, say "Sovra did not hear back" and read the workflow, the run or
  the question again. If the person then presses **Try again**, send the same `press`
  with the same `request`, under the new session and sequence. What was done already
  is not done twice. The answer is the first one, with `again` true.
- Beside **Try again** a phone may say "If it is still needed, press Try again. It is
  never done twice." That is true of **every** `act` in the table above, for as long as
  Sovra is open, and of `run`, `try`, `answer`, `move_on`, `stop_run` and `approve_plan`
  also after it was closed. It is not true of a message: `send_chat` has no `press`, and
  the same words sent again are a second message. Read the chat, `told` and `notice`
  instead.
- The same `press` with another `request` is refused.
- Sovra remembers the last 256 presses of each phone while it is open. The press of a
  `run` or a `try` is kept with its run, so it holds after Sovra was closed. Any other
  press sent again after that is judged by what is there then: a question that was
  answered is `gone`, so is a plan, and a run that ended is not stopped again. Turning
  off what is off changes nothing. Only when somebody has changed it back in between
  does `turn_on`, `turn_off` or `stop_everything` do it once more, and that is what the
  person pressed for.

**It is written down as done from this phone**, by the name the person gave it when
pairing. A request cannot say which phone it is.

The answer is a `result`. Its `value` is one of two:

```json
{"outcome": "done", "press": "<the same>", "again": false, "words": "It has started.", "run": "run-7c21", "not_stopped": [], "more_not_stopped": 0}
```

```json
{
  "outcome": "refused",
  "press": "<the same>",
  "again": false,
  "kind": "not_ready",
  "reason": "This workflow is not ready for a test run. Fix what is listed here first.",
  "to_fix": ["Step 2.3 still has a blank: \"What should it say?\" Fill it in first."]
}
```

`words` and `reason` are Sovra's and are shown as they are. `run` is null unless a run
or a try started. `not_stopped` lists `{"run", "why"}` for each run a stop could not
reach, at most 20, and `more_not_stopped` counts the rest. When a stop could not be
saved, `words` says that it holds only until Sovra is closed.

<a id="workflow-refusals"></a>

| `kind` | Why | What the phone does |
| --- | --- | --- |
| `changed` | What was on screen is not what is there now, or `move_on` for a real run. Also when a stop was pressed right after `run` or `try`: nothing goes on, and `reason` is "Stopped." | Reads it again |
| `not_ready` | Something is still to fill in or fix. For `run` and `turn_on` also when what is new in it is too long for a phone | Shows `reason` and `to_fix`, and says it is done on the computer |
| `not_tried` | Not sent. Nothing asks for a try first | Shows `reason` alone |
| `suggestion_waiting` | For `turn_on` only: a change Sovra's helper suggests waits for an answer | Says to answer it on the computer |
| `off` | It was turned off while the run was starting, so the run was stopped | Reads it again |
| `already_on` | There is nothing to switch on: it is on as it is, or it has no set time | Reads it again |
| `confirm` | `run` and `turn_on`: `confirmed` is needed, because something is new or it also starts by itself. `try`: the person has to say yes on the computer to what the test run would really do | Asks with `reason`, and sends `confirmed` with a new `press` after a yes. For a `try`, shows `reason` |
| `stopped` | Everything is stopped | Offers to let workflows run again. When `let_run_again` is what was refused, only shows `reason` |
| `limit` | Too many at once, or too many today. Also when a run is still going and the workflow skips another | |
| `gone` | The workflow, run, question or plan is not there any more, or was answered | Goes back to the list and reads it again |
| `not_yours` | Someone else has to answer it | |
| `not_fitting` | What was typed cannot be used, such as letters where a number is wanted | Keeps what was typed and lets the person correct it, with a new `press` |
| `press_used` | This `press` was used for another request | |
| `not_now` | Sovra is starting up, or could not read or save | Lets the person press again, with a new `press` |

Show `reason` in every case, and for another kind show it alone. `turn_on.reasons`
uses the same kinds.

An `error` instead of a `result` means what it means for every other request:

| `code` | Here |
| --- | --- |
| `invalid_request` | The request does not have the form written here. Nothing was done |
| `stale_session` | Nothing was done. Say Hello again, and let the person press again |
| `busy` | Nothing was done. Let the person press again shortly |
| `storage_unavailable` | Nothing was done. Show the message |
| `disabled` with `detail.window_closed` | Only for `approve_plan`. Nothing was approved, and the plan still waits |
| `disabled` without it | Phone control was switched off on the computer. Nothing was done |
| `outcome_unknown` | No answer in 12 seconds. It may have been done, so read before the person presses again |

After any of these but `outcome_unknown`, the `press` was not used up. The next press can
have the same name or a new one. After `outcome_unknown`, as after no answer at all, it
has to be the same.

### The plan on a phone

A workflow that a person asks for in a chat is built at once, and there is no plan to
approve. A plan comes first only when an app the task needs is not connected yet, when a
plan in that chat is still open, when the person asks to change a plan or to see it
again, or when Sovra's helper offers a workflow nobody asked for. In the
[`messages`](#record-reads-data) read, that message then has a field `workflow_plans`,
which is left out of every other message. Its value:

```json
{
  "reply": "Here is what I would build.",
  "plans": [
    {
      "plan": "plan-<opaque>",
      "lines": [
        {"quoted": "When an invoice arrives, read it"},
        {"quoted": "Ask you when it is over 500"},
        {"quoted": "File it"}
      ],
      "assumptions": [{"quoted": "Paid invoices go into the folder Paid"}],
      "standing": {"kind": "waiting", "words": "Nothing is built until you press Build it. What is built does nothing until you run it or turn it on."},
      "workflow": null,
      "can_answer": true
    }
  ]
}
```

- The message's `text` still has the plan written out in words, with where it stands
  now, for a phone that does not know this field. A phone that draws the card shows `reply` instead of `text`.
- Title the card "Here is the plan". Number the `lines`, 2 to 7 of them. Put the
  `assumptions`, at most 10, under "What I assumed", each with a way to change it and
  to take it out.
- When `can_answer` is true, show **Build it**, **Change the plan** and **Not now**.
  When it is false, show `standing.words` and none of them.
- An assumption that cannot be read blocks **Build it**, which would approve something
  the person did not see. **Change the plan** and **Not now** can be pressed.

| `standing.kind` | Meaning |
| --- | --- |
| `waiting` | It waits for the person |
| `approved` | **Build it** was pressed, and the workflow is not made yet or the helper is still building it. Read the chat every 2 seconds while it is written |
| `built` | The helper's reply is over, and `words` say whether it was finished. `workflow` is its `id`: offer **Open the workflow** |
| `declined` | **Not now** was pressed |
| `replaced` | A newer plan in this chat took its place |
| `forgotten` | It is from before Sovra was closed, or Sovra no longer keeps it |
| Another value | Show `words` |

**Build it** sends one entry for each assumption, in their order:

```json
{
  "act": "approve_plan",
  "chat": "chat-…",
  "plan": "plan-<opaque>",
  "assumptions": [
    {"as": "it_was"},
    {"as": "changed", "to": "Paid invoices go into the folder Done"},
    {"as": "taken_out"}
  ]
}
```

`chat` is the `chat` of the `messages` answer. `to` is one line of 1 to 500 characters.
One approval makes one workflow. Only this act, or the button on the computer, approves
a plan. Writing "yes" or "Build it" in the chat does not, and neither does sending it
with `send_chat`.

**While an app is not connected**, `approve_plan` is refused with the kind `not_now`, and
`reason` says which app and that this is done on the plan's card on the computer. The
plan still waits.

**Building needs the window**, because the window holds the conversation with the
helper. While it is closed, `approve_plan` is answered `disabled` with
`window_closed`, and a message cannot be sent. Say "Open Sovra on your computer to
build this." The plan can still be read, and `decline_plan` still works. **Change the
plan** begins a message with `Change the plan: ` for the person to finish and send.

**Asking for a workflow takes one request.** Send `/workflows` and the task with
`send_chat`, one of the [requests to the window](#native-result-payloads). A computer
with `workflows` in `features` has it. It is what the person would type on the computer:
the words appear in the chat, the helper builds the workflow there, and its reply says
what was built. The new workflow is in `workflows`, and does nothing until the person
runs it or switches it on. Then:

- Read the chat that `chat_session` names. It is a new one when the open chat had files
  in it, and `told` says so.
- Show `told` or `notice` when there is one: it says [what became of the
  message](#what-became-of-a-message). Only a `notice` gives the words back. Words that are
  not in the chat yet can still be on their way, so do not send them again.
- A refusal that speaks of a draft means that somebody typed other words into that box on
  the computer. What a button pressed on a phone left there is no draft.
- `/workflows` with nothing after it opens the page on the computer. A phone shows its
  own list instead.
- **A workflow that was ever put to use is run by its name**, on or off, with `send_chat`
  and `/<name>`, such as `/morning-summary`. It counts as a press of **Run** on that
  phone, is written down so, and Sovra's window opens the workflow beside the chat the
  name was sent in, where the run talks. When nothing was started, because the workflow
  was deleted or takes no words after its name, or because the press before it is still on
  its way, `notice` has the reason. Without a `notice` the press was taken, and a line in
  the chat says what came of it. When something in the workflow is new, that line says so
  and the question stands under **Run** on the computer. A name without a letter from a to z
  is `/my-workflow`, then `/my-workflow-2`. The phone's Skills page does not list
  workflows. `run` by message needs no window, puts the question on the phone, and is never
  done twice.
- `send_code` is not for this. `/workflows` sent with it leaves the coding session, goes
  to Chat on the computer, and the answer does not say to which chat.

Two more of the card's buttons, and **Change the plan**, send an ordinary message in that
chat, so they need the window too. Send it with `send_chat` and the `chat` of the
`messages` answer, so that it is refused when another chat is open and never ends up
there:

| When | Button | The message |
| --- | --- | --- |
| It is still `approved` and nothing is being written in the chat | **Carry on** | `Build it` |
| It is `forgotten` | **Ask for it again** | `Show me the plan for this again.` |

What is built does nothing until the person runs it or switches it on. While
`standing.kind` is `approved` the helper fills in its steps, and the workflow is already in
`workflows`. Sovra does not check whether the steps match the plan. `words` say so: show
them.

### Where something was done

What was done from a phone says so, in Sovra's sentences:

| What | From the computer | From a phone |
| --- | --- | --- |
| The person stopped a run | `You stopped it.` | `You stopped it, from "Sam's phone".` |
| Someone else did | `It was stopped by "Sam".` | `It was stopped by "Sam", from "Sam's phone".` |
| The person said no | `You said no, so it ended.` | `You said no from "Sam's phone", so it ended.` |
| Someone else did | `It ended because "Sam" said no.` | `It ended because "Sam" said no, from "Sam's phone".` |

`started`, `in_use.words` and `overall.stopped.words` say it in the same way. Of a try,
[`try_result.words`](#workflow-try-result) says it, and `words` of the run does not.

### Limits

| What | At most |
| --- | --- |
| Workflows in the list | 500 |
| `name` | 200 characters, then cut |
| `description` | 2,000 characters, then cut |
| Steps of a workflow or a run | 200 |
| `text` of a step or of one of `in_use.lines` | 2,000 characters, then cut |
| Runs on one page | 50 |
| Questions in the list | 100, and 256 KiB of them whole |
| A text in a form | 4,000 characters |
| `to` of an assumption | 500 characters |
| Tries of one workflow | 3 at once, 100 a day |

**Every list has an end.** The ones that are only read are cut. Where something is left
out, the answer says how much:

| List | At most | The rest |
| --- | --- | --- |
| `workflows` | 500 | Sovra keeps no more |
| `steps` | 200 | A workflow has no more |
| `in_use.lines` | The 200 steps, what starts it, and an "Otherwise:" for an **If** | |
| `marks` | 3, each of them once | |
| `notes`, of the steps and the whole together | 50 | `more_notes` |
| `turn_on.reasons`, `to_fix` | 5 things to fix, and one more for each other reason | The last one says how many more there are to fix |
| `runs` | 50 on a page | `older`, and `next` for the next page |
| `not_started` | 50, the newest | Not counted. They are starts that did not happen |
| `questions` of `workflow_questions` | 100 | `more` |
| `questions` of a workflow or a run | Those among the same 100 | |
| `options`, `fields` | 10 | A question has no more |
| `choices` | 3, each of them once | |
| `given`, `assuming` | 16 and 10 | `cut` |
| `problems` | 12 | One more that says how many |
| `not_checked` | 12, each `kind` once | |
| `not_stopped` | 20 | `more_not_stopped` |
| `plans` of one message | 5, the last ones | A plan before those was replaced by them |
| `lines` and `assumptions` of a plan | 7 and 10 | A plan has no more |

`can_do`, `can_now_do_more`, `about.places`, `options`, `fields` and `assumptions` are
**never cut** as lists, because the person allows something by them. They end with the
workflow, the question or the plan they are about. `ask` has everything that
is new, or is null. In a sentence of `can_now_do_more` a place is never cut. A text of more than 400
letters is, and a list of more than 11 things stops after 10. Each says how much is left
out, and the step on the computer has all of it. A sentence in `notes`, `reasons` or `to_fix`
has at most 2,000 characters.

### What a phone app has to get right

1. The question stands whole above the buttons, `about` with it, and its start and its
   end have been in sight before anything that lets the workflow go on can be pressed.
   What only stops the run is never held back for that.
2. `quoted` text is never drawn as Sovra's words.
3. Everything of a try is headed "Test run".
4. A press is sent once. **Try again** after a lost answer uses the same `press`.
5. Nothing is answered, approved, run or turned on without a press: not from the
   notification itself, not in the background, and not because of an earlier answer.
6. One row that cannot be read does not hide the others. A part that cannot be read of
   something a person is about to allow blocks the button that allows it, and never the
   one that stops.
7. On a computer without `workflows` in `features`, the page says to update Sovra.

<a id="workflow-fixtures"></a>

### Fixtures

They are written by the desktop's tests, from the code itself, into
[`crates/sovra-core/src/remote_control/fixtures/`](../crates/sovra-core/src/remote_control/fixtures/),
where the phone apps copy the others from. The names of the fields in a file are
sorted, and mean nothing by their order.

| File | Holds |
| --- | --- |
| `ready-features-response.json` | `ready` with `features` |
| `workflows-request.json`, `workflows-response.json` | The list: each mark a row can have, one that cannot be opened, everything stopped |
| `workflows-starting-response.json` | The list while Sovra starts up |
| `workflows-set-time-response.json` | The list with `next_start` on the one that is on and starts by itself |
| `workflow-request.json`, `workflow-response.json` | A workflow that is run by hand and was never put to use, with an **If**, a blank and a mark |
| `workflow-turn-on-response.json` | One with a set time that is ready, with what to ask before it is run or switched on |
| `workflow-on-response.json` | One with a set time that is on as it is: `turn_on` is unavailable, and says why |
| `workflow-set-time-response.json` | One that is on and starts by itself, with `at_a_time` and `next_start` |
| `workflow-suggestion-response.json` | One that would be ready, and a suggestion waits for an answer |
| `workflow-tried-early-response.json` | One that is run by hand and whose last try ended early. It can be run all the same |
| `workflow-changed-response.json` | One that is on and was changed since, with how the version in use reads |
| `workflow-not-read-response.json` | One that is off, and the version last put to use cannot be read |
| `workflow-many-notes-response.json` | One with 54 things to fill in, of which 50 are sent |
| `workflow-gone-response.json`, `workflow-unchanged-response.json` | One that is gone, and one that did not change |
| `workflow-runs-request.json`, `workflow-runs-response.json` | A page of runs, with a try, one in progress and a start that did not happen |
| `workflow-runs-set-time-response.json` | Runs that started by themselves, one at its time and one late, and two set times at which none started |
| `workflow-run-request.json`, `workflow-run-response.json` | A run that waits for a decision about a step, made from an older version |
| `workflow-run-said-done-response.json` | The same run after the person said that the step was done: the step says so, and so does `words` |
| `workflow-run-late-response.json` | A run that started by itself long after it was due: `started` says when that was and why |
| `workflow-run-states-response.json` | A run with one step in each state |
| `workflow-try-response.json` | A try that found a problem, with every kind of `would` |
| `workflow-try-worked-response.json` | A try that worked, and what it did not check |
| `workflow-try-nobody-answered-response.json`, `workflow-try-said-no-response.json`, `workflow-try-stopped-response.json` | A try that ended early, one of each `kind` |
| `workflow-questions-request.json`, `workflow-questions-response.json` | One question of each kind, one from a try, one that is not whole |
| `workflow-question-request.json`, `workflow-question-response.json` | One question, whole |
| `workflow-question-nobody-knows-response.json` | A step that was cut off: why nobody knows whether it was done, what helps to decide, and all three choices |
| `workflow-act-<act>-request.json` | One for each `act`, with `_` written as `-`. `answer` has one for each kind: `workflow-act-answer-yes-request.json` and so on |
| `workflow-done-response.json`, `workflow-refused-response.json` | The two outcomes |
| `messages-plan-response.json` | A chat with a plan in each standing |
| `notifications-workflow-response.json` | A notification about an open question |

## Workflows on a phone

**Workflows** is a sidebar page, so a phone lists it under **More**, after
**Schedules**: `nav_tabs` has 15 entries and the entry's `id` and `label` are
`Workflows`. A person says there what Sovra should do, and opens, runs, stops and
answers their workflows. See [Workflows](workflows.md). What a phone reads and does
without the window is under [Workflows by message](#workflows-by-message), and a phone
that can use that does not need the names below.

`crates/sovra-ui/tests/styling/more_pages_phone.rs` opens the page through the
phone's own request path and keeps the observation in
`crates/sovra-ui/tests/fixtures/phone/more-workflows.json`. The fixture is of
the page before the list has arrived.

| What | Role | Name |
| --- | --- | --- |
| The page, scrolled as one | `ScrollView` | `Workflows`. `active_tab` and `active_tab_title` are `Workflows` |
| What to do here | `Heading`, `TextInput` | `What should Sovra do for you?` names both |
| How to say it | `Note` | `Say it like you would to a friend. Sovra builds it, you press Run.` |
| Send it | `Button` | `Build it`. It sends the task in an ordinary chat, where Sovra's helper builds the workflow at once. A phone can ask in one request instead: `send_chat` with `/workflows` and the task |
| Something to begin with | `Group`, `Button` | `Examples`; each button is `<name>: <what it says>` and puts those words in the box |
| The list | `Group`, `Heading` | `Your workflows` names both |
| The list is on its way, or empty | `Status`, `Note` | `Looking for your workflows…`, then `What you make stands here, ready to run again.` when there are none |
| The list could not be read | `Alert`, `Button` | The reason, and `Look for your workflows again` |
| One workflow | `Button` | `<name>. <when it starts>. <how it stands> Open it`, such as `Morning pages. Every day at 9:00. Finished yesterday. Open it`. When it starts is `Runs when you press it`, its time, `<its time>, once you switch it on`, or `Paused`. Pressing it opens Chat with the workflow beside it |
| What can be done with it from the list | `Button`, `Switch` | One of: `Answer <name>` while it asks, `Run <name>` for one that is run by hand, and for one with a set time a switch, `<name> starts by itself. Switch that off` or `<name> does not start by itself now. Switch that on` |
| A workflow that cannot be opened | `Note`, `Button` | The reason, with `Turn off <name>` while it is on, and `Delete <name>`, which asks first: `Keep it`, or `Yes, delete it` |
| Begin without the helper | `Button` | `Build one yourself, step by step` |
| All workflows at once | `Button`, `Group`, `Status`, `Alert` | `Stop everything: every run, and no new ones until you say so`, only while something runs or could start. While everything is stopped, the group `All workflows` says who stopped them and from where, with `Let workflows run again`. What could not be stopped is an alert |
| The skill is switched off | `Note`, `Button` | `The “Automate a task” skill is switched off, …` and `Open Skills to turn on Automate a task`, in place of the box |

### The plan for a workflow

Most workflows are built at once. [Where a plan comes first](#the-plan-on-a-phone), it
is on a card in the chat. The chat's messages carry it as words after the reply:
`Here is the plan:` with its numbered lines, `What I assumed:`, and then
where it stands. While it waits that is `Press Build it on this plan in Sovra on
your computer. Nothing is built until you do.` Typing yes on a phone does not
build it: the helper answers that the button does.

Beside the words the messages have the plan as data, which a phone can draw as a
card and answer: [The plan on a phone](#the-plan-on-a-phone). These are the names the desktop
reports, with `<n>` counting the assumptions from 1. The command and
event behind them are in
[Workflow internals](workflow-internals.md#the-card).

| What | Role | Name |
| --- | --- | --- |
| The card | `Group`, `Heading` | `The plan for a workflow`; the heading is `Here is the plan` |
| Its lines | `List`, `ListItem` | `What it will do`; each line is `<number>. <text>` |
| What was assumed | `Group`, `Heading`, `Note` | `What I assumed` names both; each assumption is a note of its text alone, with a `Changed by you` or `Taken out` label beside it |
| Change an assumption | `Button`, `TextInput` | `Change assumption <n>` puts the box `Assumption <n>` in its place, with `Save assumption <n>` and `Leave assumption <n> as it was` |
| Take one out | `Button` | `Take out assumption <n>`, then `Put back assumption <n>` |
| The answers | `Button` | `Build it`, `Change the plan`, `Not now`, only while the plan can be answered. While an app has to be connected first, `Build it` is `disabled` and its name says why |
| Where it stands | `Note`, `Status` | `Nothing is built until you press Build it. …` while it waits, then what became of it, such as `Sovra's helper made "<name>". …`, `A newer plan has taken this one's place.` or `This plan is from before Sovra was closed. Ask for it again.` |
| The next step afterwards | `Button` | `Show it being built` while the helper is at it, `Open the workflow` once it is made, `Carry on building this workflow` when the reply ended first or broke off, `Ask for it again` for a plan that is no longer kept |
| Hidden characters | `Note` | `This plan has hidden characters, …`, only when it has |
| What could not be kept | `Alert` | The reason, such as `That is too long. Keep it under 500 letters.` |

### An open workflow

A workflow opens on the Chat page, with the picture beside the chat it was built in or
opened from. In a narrow window the picture covers the chat. A chat of its own, whose id
starts with `workflow-chat-` (`sovra_core::workflow_chat`), is there for a workflow that
has no other. This is what the desktop reports.

| What | Role | Name |
| --- | --- | --- |
| The pane | `Group` | `Workflow` |
| Its name | `Button`, `TextInput` | `<name>. Press to rename this workflow`, then the box `Name of this workflow. Enter saves it` |
| How it stands | `Status` | Under the name, in a few words: `Starting…`, `Running`, `Waiting for you in the chat` or `Waiting for you in another chat`, `Test run. Nothing changes`, `Finished <when>`, `Did not finish <when>` and the like |
| Starts by itself | `Switch` | Only with a set time: `It starts by itself. Switch that off` or `It does not start by itself now. Switch that on`; `checked` while on |
| Run and Stop | `Button` | `Run this workflow now`. While something of it runs, `Stop this run` or `Stop all <n> runs` is in its place |
| More | `Button`, `Menu`, `MenuItem` | `More you can do with this workflow`, then `Undo`, `Redo`, `Test run, nothing changes`, `Past runs`, `Earlier versions`, `What it is allowed to do`, `Make a copy` and `Delete` |
| Full size and close | `Button` | `Make it fill the window`, then `Show the chat beside it`; `Close this workflow`, or `Back to chat` where it covers the chat |
| While Sovra's helper builds it | `Button`, `List` | `Stop building. What was made is kept` is the chat's own Stop. `Your plan` lists the lines that were approved, until there is a step. `Carry on building this workflow` is there when the helper ended first |
| The question under Run | `Dialog`, `Heading`, `ListItem`, `Button` | What is new, such as `The first time it runs, this will:` with one item for each thing, or `This workflow starts by itself at its time. Do you want to run it now as well?`. `Not now`, and `Run it: it may do this from now on`, `Run it now, and at its time as well`, or for the switch `Switch it on: it may do this by itself from now on` |
| A test run that would really do something new | `Dialog`, `Heading`, `ListItem`, `Button` | Under Run as well: `This test run will:`, with one item for each thing it would really read, look up or give to the AI, and every folder in full. `Not now`, and `Yes, start the test run` |
| A sentence that is too long there | `Button` | Under it, in either of the two: `Read all of it in its step`. It closes the question and opens that card. Press Run or Test run again after reading |
| Words over a yes | `ScrollView`, `Button` | In the question under Run, in the changes that do not count yet and in a change Sovra's helper suggests: `What to know before you answer`. When they are longer than their space, the yes is `disabled` until their end has been in sight on the computer, and the `Button` `Read to the end first` leads down. `Not now` and `Undo this change` are never `disabled` for this |
| Changes that do not count yet | `Group`, `ListItem`, `Button` | `Your changes are not live yet`, what is new, and `Make it live: it does this from now on when it starts by itself` |
| A change Sovra's helper suggests | `Group`, `ListItem`, `Button` | `Sovra changed this. Keep it?` while the changed picture is shown, or `Sovra has a change for this. Close the card to see it`; each thing it can do more, with `Keep this change` and `Undo this change` |
| A change Sovra has made | `Status`, `Button` | `Sovra changed this.` with `Undo`, for a few seconds |
| The picture | `ListBox`, `ListBoxOption` | `The steps of this workflow`. The first option is what starts it, and each card is its title, what it does, `To fill in: <what>` and, in a run, how it went. Pressing a card opens it where it is |
| A way of a card | `Label` | Named for what comes next in it: `Yes: <the next card>`, `No: <the next card>`, or `No: nothing yet` for an empty one |
| Add a step | `Button`, `Dialog`, `Group` | `Add a step <where>` names the + and what it opens, with `What a step can do` in it |
| An open card | `ListBoxOption`, `Group`, `Button` | The card's first line stays an option of the list and is `expanded`. Its fields are a `Group`, with `Close`. `More` or `Limits` shows the rest of the fields. `Take this step out of the workflow` removes it |
| Leaving words that are not saved | `Alert`, `Button` | `Keep editing` and `Leave it. What you typed is not saved` |
| A folder | `Button`, `Alert`, `TextInput` | `Choose a folder…`. Pressed from a phone it opens no window on the computer: the alert `The folder window opens on the computer itself, where a phone cannot see it. Type where the folder is instead.` appears with a `TextInput` named `Where the folder is` |
| What a step gave | `List`, `Table`, `Button` | On its card after a run: `What came back`, or `What came back: <n> rows` for a table |
| A question | `Group`, `Heading`, `Blockquote`, `Note`, `Button` | `“<name>” asks you`, `“<name>” needs you` or `Trying “<name>”`. The name is the one in the list of workflows, so the second of the same name has `(2)` after it. It is the last line of the chat the run talks in, in the `Group` named `Questions from this workflow`, and scrolls with the chat. It is on the picture too. Where the answer goes is a `Note`, such as `Your answer goes to Notion.`. It is the last thing in what has to be read, right above the choices or the boxes. `In the workflow's words: <question>` is not Sovra's; the notes under it are. One button for each answer, or a form with `Send this as your answer`. `Show the run` or `Show the test run` opens the picture on it. A test run has `See what happens if nobody answers`. What has to be read is the `Group` named `What you are asked`. Until its start and its end have both been in sight on the computer, every answer that lets the run go on is `disabled` and the note under the buttons is `Read to the end first`, or `Read it from the start first` when only the end was. `No` and what only stops the run are never `disabled` for this. On the picture the words scroll in a `ScrollView` named `The question`, and a `Button` with the same words as that note, or `Read on`, leads down them. Of several questions the picture shows one, with a `Button` such as `2 questions wait. Show the next`. In a small pane the `Heading` and the `Note` that says until when it waits are left out: the `Group` keeps the name, and the line under the workflow's name says `Waiting for you until <time>` |
| An answer that was given | `Comment` | In the chat, under its question and at the right like the person's own messages: `You answered: <the answer>`, or `You answered from "<phone>": <the answer>`. No AI is sent it as something the person asks |
| A run that is shown | `Group`, `Button` | `This run` or `This test run`, and `Back to now: the workflow as it is, to work on` |
| Everything is stopped | `Note`, `Button` | Who stopped them, and `Let workflows run again` |
| Why a press did nothing | `Alert` | The reason and the fix, in the desk's words |
| Past runs | `Group`, `Button`, `Note` | `Runs of this workflow, newest first`. Each is one button that ends in `Show this run on the board`. `Show older runs`, and `Starts that did not happen` with the reason for each |
| What is opened from the menu | `Group`, `Heading`, `Button` | Named for what it is: `Past runs`, `Earlier versions`, `What it is allowed to do`, `Delete this workflow?`. Each has `Back to the workflow` |

## Runnable reference phone client

Build with `cargo build -p sovra-app`, then run the resulting `sovra` binary with
`--remote-control-client`. This starts a JSON-lines client, with no second GUI,
database or Development MCP connection. It uses the desktop's encrypted transport. Its separate `remote-control-reference-phone-key` uses the
normal OS credential store, or the approved `SOVRA_DEV=1` debug store. Public
routing hints are saved in `remote-control-reference/desktop.json`.

For an isolated development phone, set `SOVRA_DEV=1` and `SOVRA_DATA_DIR` to an
absolute temporary directory outside the checkout. Keep the same directory for
client restarts. `SOVRA_REMOTE_REACH=local` is useful on one network; omit it to
exercise Internet discovery and relay fallback, including changing desktop
addresses after stop/start. The desktop still uses its own data directory and
must be enabled through its real skill or local Settings controls.

Send one JSON object per line on stdin; each produces one `RemoteResponse` line
on stdout. Supply the pairing link directly from a scanner or clipboard through
stdin, never as a shell argument or log message. These examples use placeholders:

```json
{"op":"pair","link":"<link copied from the desktop pairing card>","name":"My reference phone"}
{"op":"control","request":{"action":"inspect"}}
{"op":"control","revision":"<revision returned by inspect>","request":{"action":"click","target":"<observed target>"}}
{"op":"control","revision":"<fresh revision>","request":{"action":"type","text":"/help"}}
{"op":"control","revision":"<fresh revision>","request":{"action":"key","key":"enter"}}
```

Inspect between each mutation to obtain a fresh revision and verify focus or
navigation. After the first Pair, restart the client and send Inspect: it loads
the remembered desktop, connects and sends Hello without another invitation.
Read operations reconnect once automatically after a connection loss. There is
no background polling. Mutations never reconnect or replay automatically. If a
reply is lost, inspect again and decide what happened before sending more input.
Pair retries first try Hello, so a lost successful pairing acknowledgment does
not require a new QR. EOF closes the client endpoint. Disconnect the test phone on
the desktop before removing its credential directory.

Run the production-adapter integration test with:

```sh
cargo nextest run -p sovra-app --test integration remote_control::
```

Three optional Internet tests disable all direct IP transports on the client. One checks
that a 100 KB reply crosses an actual relay path; one dials the desktop through each
public relay alone, as a phone whose network allows only that relay would; and one keeps
a phone silent for 20 seconds and shows it is still on the same connection afterwards,
held by the desktop's keep-alives alone:

```sh
cargo test -p sovra-mesh remote_protocol_crosses_a_public_relay -- --ignored
cargo test -p sovra-mesh through_each_public_relay -- --ignored
cargo test -p sovra-mesh a_silent_phone_stays_connected -- --ignored
```

These tests are intentionally excluded from ordinary CI because they require the
external public relays. They exercise relay transport, not mobile operating-system background execution
or cellular handover. The reference client API lives in
[`remote_reference.rs`](../crates/sovra-runtime/src/remote_reference.rs); its stdio
wrapper is in [`stdio.rs`](../crates/sovra-runtime/src/remote_reference/stdio.rs).

## Paired plugin workspaces

`workspace` shares the connection's `generation`, `session` and monotonic `sequence`
with `control` and `data`. `request.action` is `open` (`plugin_id`), `inspect`
(`workspace`), `message` (`workspace`, `revision`, `message`) or `close` (`workspace`).
Open returns an owned workspace number, plugin id, verified package, package hash and the host
bridge. A phone can inspect or message only its own lease. Every message consumes a
fresh inspection revision and a monotonic browser request ID. Writes never replay
after an unknown result. Plugin changes and connection revocation cancel the lease.
Opening fails while that plugin is changing or four workspaces are already open.
Workspace actions pause while a pairing code is showing.

Workspace messages retain the 64 KiB state limit; the outer frame allows JSON
escaping. Workspace operations have a 65-second runtime deadline. The connection
worker waits 67 seconds for that answer, then sends the reply on the same
size-based write deadline as other replies. They share the eight in-flight
record-read slots with `data`. Other controls keep their short
request deadlines. Assets remain bounded to 64 files, 512 KiB each and 2 MiB total.
The final encoded reply is also subject to the 8 MiB transport limit.

## Activity in phone chat

Paired Android and iOS apps show the team board, research progress, work steps,
and progress cards inline as the computer works. A team reply shows the
helper’s name and role. Each card fits the phone’s chat width with a row for
each visible step or helper.

Chat observations (`Inspect`) and saved message records (`DataQuery::Messages`)
can include `message_id`, `speaker`, `activity_cards`, `media_items`, and
`places` on message elements. `media_items` describes inline type-aware cards (`audio`,
`video`, `image`, `pdf`, `document`, `code`, `table`, `webpage`, `diagram`,
`screen`, `file`) for recordings, saved artifacts (including `ArtifactSaved`
widgets), project documents, and chat attachments. Each item carries an opaque
`source` instead of a filesystem path; see
[chat-media-inspect.json](../crates/sovra-core/src/remote_control/fixtures/chat-media-inspect.json)
and [messages-media-response.json](../crates/sovra-core/src/remote_control/fixtures/messages-media-response.json).
When the person taps a card or **Expand** on the phone, the phone opens a
full-screen viewer and streams bounded 512 KiB chunks via `DataQuery::Media`
over the authenticated E2E-encrypted Iroh QUIC link (never an unauthenticated
LAN HTTP server). Playback and viewing happen locally on the phone and never
trigger the computer's speakers, media players, or desktop browser.
`live_team` carries the running team or research card when its message scrolls out of the
desktop window. Cards contain a title, status and bounded rows of visible
labels. Each entry in `places` carries `name`, optional `area` and
`description`, and optional valid `latitude`/`longitude` degree pairs
(capped at 24 places and sharing the 64 KiB allowance). The AI chose the `name`, and a
phone sends it as the person's message when they ask about the place, so a name such as
`/pay-bills` arrives without its `/`. Such a message does not count as typed by the
person, and neither does one that starts a skill Sovra did not make and still holds
that skill's example from `examples` or `placeholder`. Paired Android apps
render these places with OpenStreetMap tiles (cached for 7 days) and `geo:`
intents; paired iOS apps render them with native MapKit maps and **Open in
Maps**. The phone treats places and other cards as read-only content with no URLs
or actions from the wire, while Deep research rows carry validated web source links.
Computers running an older version omit these
fields and the phone still displays the conversation.

In **Deep research**, tap a step for the question, its progress and sources.
Tap a source to open it on the phone. The computer keeps working if the
phone disconnects. Reopen the conversation to see the report.

Research cards include `kind` set to `research`, `phase`, and `finished`. Each
row can include `sources` with a title, web address and `read` flag. A page
read can be an excerpt. A search result can be just a listing. The phone
receives up to 4 KiB of source entries per step within the shared 64 KiB
card budget. The report in chat includes the full saved source list.

A long reply is drawn on the computer in parts, split at its code blocks, and
only the first part is the message element. When that part has scrolled out of
the desktop window, the first part still on screen is sent as the message
element instead, with the whole reply as its text and the same `message_id`.
The phone therefore keeps the full reply while the computer shows its end.

## Photos and voice in phone chat

Tap **+** in the phone chat box to take a picture or select one from the photo library. The phone sends a resized JPEG to the paired computer and shows the attachment in the open draft. Add a question or send the picture on its own. Use the attachment’s Remove button to change your mind. If your chat model accepts pictures, you can send the photo directly. A saved picture-model choice takes priority. If a compatible model is still needed, the phone opens the compatible model list. Use **Show more** below the list to reach further models, then tap a model's name to use it for pictures. Tap **Choose a picture model** in the draft to reopen it. The photo stays in the draft while you choose.

**Files, helpers and thinking** opens the computer’s chat options. The microphone on the phone dictates into the draft. Review or edit the words before pressing **Send**. Speech recognition follows the phone’s language and permission settings.

A compatible desktop advertises `photo_input` in a Chat inspection. The authenticated `attach_photo` control carries the observed chat ID and at most 224 KiB of base64 JPEG in the existing sequenced, revision-checked request. It stages a draft attachment through the normal file preparation worker.

Tap a filename or photo in a sent message to open it. The phone reads the file from its paired computer in chunks. iPhone previews supported formats and offers **Save or open in another app**. Android opens the installed app for the file type and offers **Save a copy** when a viewer is unavailable. Earlier attachments can open as their saved picture or extracted text when the original was not retained.
