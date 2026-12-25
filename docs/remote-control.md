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

In Sovra on Windows, macOS or Linux, open **Connections → Sovra on your phone** and
choose **Install on Android** or **Install on iPhone or iPad**. You can also open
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
Start recordings and manage their local folder on the computer. Pairing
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
grant access through group membership or Development MCP. The ALPN is
`sovra/remote-control/1`. `SOVRA_REMOTE_REACH=local` disables Internet discovery
and relay use; the default allows encrypted relay fallback. See [Network access](network.md).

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
| Send chat | Generation, session, sequence, observed revision, optional chat ID (required when `expect_attachments` is true), text (up to 32 KiB) and `expect_attachments` | `{delivered: true, chat_session, notice?}` after submitting through the real Chat composer in one round-trip |
| Send code | Generation, session, sequence, observed revision, optional code session ID and non-blank text (up to 32 KiB) | `{delivered: true, code_session, notice?}` after submitting through the active Code session in one round-trip |
| Data | Generation, session, sequence and a query: `chats`, `messages`, `approval`, `meeting_projects`, `meetings`, `meeting`, `save_meeting`, `schedules`, `skills`, `groups`, `connector_status`, `install_connector`, `notifications`, `agents`, `outputs` or `output` | The records themselves, not the window. `approval` answers a waiting terminal or messaging card, and `install_connector` only starts allowlisted built-in connectors or official plugins (see *Record reads*) |
| Agent | Generation, session, sequence and one action on a coding session | `{accepted: true}`, or a typed refusal (see *Coding sessions*) |

The outer request has `version` and `operation`; `operation.op` is `pair`, `hello`,
`control`, `data`, `agent` or `workspace`. Control embeds the validated native `request`, whose `action` is
`inspect`, `screenshot`, `click`, `type`, `key`, `scroll`, `attach_photo`, `send_chat` or `send_code`. Fixed 32-byte values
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

After 4096 requests on the shared sequence (control, record reads, agent actions and workspace),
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
request, not that the words went to a helper. Check `notice`: when words of a
`send_chat` message still wait on the computer, it says so, or says why.
Keep the person's text then, and show the notice. Inspect the conversation for
the result before retrying.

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
| `messages` | `chat` (its id), `before`, `limit` (1–200, default 50) | `chat`, `title`, `messages`: `[{id, from: "you"\|"sovra", author, text, timestamp, at_ms}]` oldest first within the page, the newest page when `before` is absent; `total`; `before`: the position to ask for next for older ones, absent at the beginning; `approvals`: `[{id, command, reason, choices: [{id, label}]}]` for terminal and message cards that chat is still waiting on (empty when none are waiting; the same list on an older page). The choices are the ones the desktop card shows, so **Always allow** is absent when that card has no rule to save. An older computer omits `approvals`; treat that as no cards. |
| `approval` | `chat`, `id` (the card's id), `choice` (`allow_once`, `always_allow` or `deny`) | `{applied: true}` only when that card is still waiting in that chat and it offers `choice`. The decision is the same one the desktop card's buttons use. `{applied: false}` does not run a command and does not change another card. |
| `meeting_projects` | none | Active `projects` with `id`, `name` and `meeting_count` |
| `meetings` | `project` | Project ID and name, then `meetings` ordered by most recent edit. Each has an ID, title, revision, creation and update times in milliseconds, and an action count. |
| `meeting` | `project`, `id` | One meeting with its notes, linked cards, live status and optional local `reminder` in `YYYY-MM-DDTHH:MM` form |
| `save_meeting` | `project`, `id`, `revision`, `title`, `notes`, `add_actions` | The saved meeting and number of cards `added`. Use a stable new ID and revision zero on creation. |
| `schedules` | none | `schedules`: `[{id, name, cadence, next, status: "active"\|"paused", last}]` in the Schedules page's own words; `time_zone` |
| `skills` | none | `skills`: `[{name, title, description, argument_hint, workspace, aliases, help, highlights, placeholder, examples, capabilities, connector, desktop_action}]`, enabled ones only. `workspace` is the plugin id or `null`. `highlights` lists concise plain-language capability bullets, and `placeholder` is an optional greyed-out example prompt without the leading shortcut (`null` for no-input actions). `capabilities` lists `{label, detail, draft}` sub-destinations when a skill has distinct pages (all eight pages for `groups`; `[]` for single-purpose skills). `connector` is `null` or a `ConnectorSetup` object showing live status and steps. New fields are optional for older computers. `examples` retains resolvable drafts including the shortcut for older clients. A desktop action runs on the computer when submitted. |
| `groups` | none | `summary` is plain text with up to 20 group names or guidance when empty, loading or unavailable. Request only for Groups help on computers that supply the skill’s `help` field. |
| `connector_status` | `connector`, `skill` | `connector`: a `ConnectorSetup` object (`id`, `skill`, `title`, `kind`, `phase`, `ready`, `can_install_in_chat`, `summary`, `action_label`, `fallback_tab`, `fallback_label`, `percent`, `error`, `steps`). Read-only. Rejects unknown connectors or invalid skill slugs. Voice reflects the computer’s built-in Voice readiness. The database and Raspberry Pi cards require the matching official GitHub source. If another plugin uses the same ID, the card shows `needs_setup` and directs the person to Plugins with `can_install_in_chat` set to false. |
| `install_connector` | `connector`, `skill` | Starts installing or connecting an allowlisted built-in connector (`chrome`, `google`, `microsoft`, `github`, `supabase`, `raspberry-pi`) and returns the updated `connector` object. A second request during setup returns progress for the requested skill. Never accepts URLs, commands, or credentials. If a reply is lost, read `connector_status` and never replay installation automatically. |
| `notifications` | `limit` (1–200, default 50) | `notifications`: `[{key, kind: "update"\|"schedule"\|"general"\|"agent", priority: "low"\|"normal"\|"high", title, body, at_ms, read, count, action: {label, detail}\|null}]` newest first; `unread` (the bell's count: unread normal and high items); `total`; `update`: `{current, status, summary}` or null |
| `agents` | `limit` (1–200, default 50) | `agents`: one card per session started through Sovra, the ones that need the person first: `id`, `number` (the session's number on the Sessions page, or null), `title`, `project` (display name), `project_folder` (the matching project folder, including for shared names), `worktree` (Git worktree folder when known, also for manually opened worktrees. Only `own_copy` enables actions on a Sovra copy), `branch`, `helper`, `own_copy`, `state` (`needs_you`, `stuck`, `finished`, `working` or `quiet`), `label` (the word to show), `since_ms` (when it entered that state), `last_active_ms` (when the agent itself last did something, or null when the computer does not know), `doing`, `steps`, `plan` (`{done, total}` or null), `files_changed`, `changing_now` (how many files it is changing in the request that is running; 0 when none runs), `shared_files`, `waiting` (messages for it that go out by themselves: steered ones at its next step, queued ones when its turn ends), `held` (messages held for the person to pass on: from other agents, or kept from a turn that was stopped), `next` (the message `send_waiting` sends, or null: `{id, held, text}`, where `text` is its full words made safe to show; a very long one ends with a sentence saying how many characters are not shown), `last_words` (the start of its last reply, always a string, possibly empty; for a `stuck` agent these are its words from before it got stuck, and `doing` says what went wrong, such as the model sending nothing for a while, so show `doing` first), `model` (the id of the model it uses, or null when it follows the project's), `thinking` (how much it thinks, in words such as `Think hard`), `asks` and, only for an agent started under an overall goal it shares with others, `feature` (`{id, goal}`: agents with the same `id` belong together, and `goal` is the goal in the person's words). Only an agent in its own copy (`own_copy` true) also has `to_bring_in` (its copy may hold work the project does not have: offer `bring_in`), `behind` (the project has work its copy was made before: offer `fit_to_project` as **Update this copy from the project**), `blocked` and `copy_note`. `blocked` is null, or why its work was not brought in the last time: `{kind, words, files, agents, question}`, where `kind` is `clash` (the project changed the same lines; offer `fit_to_project` as **Ask it to fit its work to the project**) or `unsaved` (the project folder has unsaved changes in files this work changes too), `words` is the sentence the window shows, `files` names up to 200 files, `agents` names up to 3 agents whose work caused a clash (empty for `unsaved`), and `question`, only for `unsaved`, is what to ask before `save_project_changes`. `question` is left out when a file cannot be shown exactly as it would be saved; then say the changes are saved at the computer. `copy_note` is null, or `{text, ok}`: how the last bring-in, save or request to update the copy went, in the window's words, with `ok` false when it did not work (such as a bring-in that stopped part way and was undone, so it can be tried again). Acts are answered before that work ends, so read the list again for it; a new try or other work clears it. An app that does not know `changing_now`, `waiting`, `held`, `next`, `model`, `thinking`, `feature` or the own-copy keys ignores them. Also `total`, `needs_you`, `working`, `projects` (`{folder, name, busy, can_copy}`; `can_copy` is optional: true when an agent can be given its own copy of that project now, false when the folder has no starting point saved yet, and left out while the computer does not know), `helpers` (`{id, name}`, where a null id is Sovra's own; only helpers an agent can be started with now), `helpers_to_set_up` (optional; `{id, name, state, label}` for each helper that is not ready, with `state` `needs_sign_in` or `not_installed` and `label` the words to show; never offer these as a choice) and `loading`, true while the computer still reads its sessions |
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

<a id="coding-agents"></a>

### Coding sessions

The phone shows **Sessions** for coding conversations managed by Sovra.
The protocol keeps the names `agents` for the list and `agent` for actions.
[Helpers started in other terminals](coding-agents.md#agents-in-other-terminals)
can appear as desktop rows during window inspection. Their session views,
messages, connection settings and approval decisions are computer-only.
An external session alert uses generic status text. Open it on the computer. While private session
rows or terminal approval details are visible, window requests return
`invalid_request`. Switch away from the overview on the computer and retry.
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
a fresh check. To approve a ready review, send a new request ID,
`confirmed: true`, `target` and `head` plus the reviewed `source` and `tip`
for `"merge"`, or the reviewed `upstream` for `"pull"`. Optional merge
`instructions` are limited to 2,000 UTF-8 bytes. Ask the person to confirm
the steps first. See [Git on a project](coding-agents.md#how-projects-and-git-fit-together).

`agent` acts on a coding session or project without it being open in the window. It carries
`generation`, `session` and `sequence` like a read. `request.act` is one of:

| `act` | Fields | What it does |
| --- | --- | --- |
| `open` | `agent` | Opens it in the window; the phone then shows it as [Code](#code-on-a-phone) |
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
| `save_project_changes` | `agent`, `files` (exactly `blocked.files`) | **Save these changes** for a row whose `blocked.kind` is `unsaved` and that has a `question`. Show `question` (every file it saves, let it scroll) and send only after the person confirms it. The computer refuses any list other than the one it showed, any file it could not show as it is, and any time an agent works in the project folder itself; files the project keeps only on this computer are never listed. `copy_note` then says the changes are saved, and `bring_in` can be pressed again |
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
| The projects list | `List` | `Projects`; each session started in Sovra in the selected project is a `Button` named `Resume <title>` (`, working` while its helper works) or `Restore <title>`. Also `Find a session or project`, `Recent`, `Archived`, `Start something new`, `Close`, and `Remove <title> from the list` (that archives the session; the folder stays). Above the sessions, each project is a `Button` named `Show project <name>` (`Project <name>, showing` for the one in front), followed by `, 1 needs you` (or `couldn't finish`, `finished`) while something waits there. Saved terminal conversations add a count such as `, 1 saved` or `, 2 sessions · 1 saved`. A team counts once. Pressing a project shows its sessions. An unselected project without live or recent sessions also has `Remove <name> from the projects list`. With more than six projects, `Show all projects (<n> more)` |
| The conversation | `Log` | `Code conversation` |
| A request | `Comment` | its text |
| A reply | `Article` | its text, as Markdown |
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
| Git | `Group` | `Git branches and worktrees`, with `Show Git for <name>` when choosing a project, or `Find a branch or worktree`, `Git filter: <label>` and `Refresh Git branches and worktrees`. Choose `Review merge of <source> into <target>` or `Pull updates…` to open `Review Git changes`. Inspect the status before approving. |
| Project preparation | `Status` | In Chat, folder lookup and web search progress with `Cancel project preparation`. The Code page then shows `Review your project` with the editable request and a separate Start action. |
| The top bar | `Button` | `Projects`, `Git`, `Sessions` (`Sessions: 1 needs you · 2 working` when something is going on), `New session`, `Files`, `Project <title>. Copy its folder path`, `Review changes: every file that differs from the last commit`, `More: name, model, thinking, language, instructions and git`, `<Run> this project`, `Deploy to <board>`, and, when the project has a board, `Runs on <name or name · address>. Change where it runs`; `Projects`, `Files`, `Review changes…` and `More: …` are `checked` while what they open is showing. In a narrow window, open `Projects` and choose `Sessions` to reach the `All sessions` group and `New session`. Find `Review changes: …` under More |
| The review | `Group` | `Review changes`; a text input `Compare with a branch or commit; empty for the last commit`, `Compare`, a `Status` saying how many files differ and how many are reviewed, and per file a `Figure` with its changes and a `Button` `Mark reviewed: <path>` (`Reviewed: <path>` once marked) |
| The files | `Group` | `Files`; a text input `Find a file by name`, `Folder <name>` and `Open <name>` buttons, indented by depth, `<n> changed by the helper`, `See the change to <name>`. On a board project, `Pins of the <board>` opens the pin drawing |
| The open file | `Group` | `File viewer`; a `Code` element named `<path>` then the file's text, or a `Figure` with what the helper changed in it; `Back to the conversation` where the viewer takes the whole pane |
| The project's settings | `Group` | `More for this project`. Its parts come in this order, each starting with a `Heading`: `How it works`, then `Saving your work`, then a `Button` `Advanced` (`checked` while open; while closed its contents are absent), and last a `Group` `Put this session away`. Under `How it works`, `Who does the coding: <name>` is always a `ComboBox`. For Sovra's own helper the other pickers are `Code session model: <choice>` (`Same as chat (<chat model>)`, or `Same as chat` before a chat model is chosen, when none is set) and `How much the helper thinks: <choice>`; another helper names its own choices `<choice>: <what it is set to>`. Then `How much it asks: <mode>`, a `ComboBox` with the same choices as the mode list (`Ask first · asks before every change`, …). While phone control is on, a button `Change the Code model` (`Cancel change` while its list is open) at the end of the model row opens the named model choices below. Under `Saving your work`: a `Status` `All saved`, or a `Button` `<n> files changed since the last save. Show which` (`… Hide which` while the list is open); `Save a checkpoint…` (a commit; its box is `What changed, in a few words`, then `Save checkpoint`) and `Try an idea on a new branch…` (a new branch; its box is `Name for this try`, then `Start this try`). Under `Advanced`: `Helper style: <name>` (`Project default` when none is set) and `Language for new code: <choice>` (`Let the helper decide` when none is set) as `ComboBox`es, `Instructions · <count>`, `Show thinking` (`checked` while on), `Copy draft`, a `Status` `Branch <name>`, `Change branch…`, `New worktree…`, `Remove its own copy…` for a session in its own copy, and `Check again: refresh what is saved and the branch`. In `Put this session away`: `Archive this session`. Also `Rename`, `Session name` while renaming (`Save name`, `Cancel`), `Close More`, and, only in a narrow window, `Terminal: your own shell in the project folder` and `Review changes: every file that differs from the last commit`. An older Sovra sends `Agent: <name>`, `Archive` and a `Note` `How much it asks: <mode>` instead, with no parts |
| The terminal | `Group` | `Terminal`, holding a `Terminal` element whose name is the screen's text; the top bar's `Terminal: your own shell in the project folder` opens it. With more than one open, a `Group` named `This session's terminals` holds a button for each (`Show terminal 2`; the one showing is `Terminal 1, showing`), and `Open another terminal` adds one. While earlier output shows, a `Status` reads `Showing earlier output. Typing returns to the newest.` beside a `Back to newest` button. It is typed into from the computer, not a phone |
| Services the project's `opencode.json` lists | `Group` | `Services this project uses`; each has a `Button` named `Add <name> to Connections` |
| Where a board project runs | `Group` | `Where this project runs`; a `ComboBox` `Board or computer` and a text input `Address, such as pi@raspberrypi.local` |
| The goal | `Group` | `Goal`. A `Status` reads `Goal active: <objective>`, `Goal paused: <objective>` or `Goal met: <objective>`. Buttons are `<status>. Show goal details`, and `Pause goal`, `Resume goal` or `Clear goal` for what that state allows |
| Messages waiting while the helper works | `Status` | `Goes in at the helper's next step: <text>`, `Waits until the helper finishes: <text>`, or `Kept when the helper stopped; sent only if you say so: <text>`. `Send now` is present except on the next-step line. `Remove “<text>”` drops the line |

The conversation is not virtualised: requests, replies and steps that have scrolled out
of the window are still reported, with `visible` false, so a phone reads the whole
conversation. A press needs a visible target; scroll the conversation to it first.

`Projects` shows the list of sessions and projects, which stands beside the conversation
in a wide window from the start. **New project** (accessible name `Start something new`) opens the folder chooser page. **All projects** shows sessions grouped by folder.
Once something has been archived, `Recent` and `Archived` in it choose which ones show.

In a window too narrow for them side by side, Code shows one of the projects list, the
files, the file viewer or the conversation. A phone reads whichever is there and uses
`Close`, `Back to the conversation`, `Files` and `Projects` to move between them.

The settings scroll on their own: beside the conversation in a wide window, above it in a
narrower one or while a file is open. Above it, both are reported as tall as their content,
so below the settings' window the two overlap on paper.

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

## Workflows on a phone

**Workflows** is a sidebar page, so a phone lists it under **More**, after
**Schedules**: `nav_tabs` has 15 entries and the entry's `id` and `label` are
`Workflows`. The page says what a workflow is, lists the person's workflows,
starts an empty one and offers a way to describe a task. A workflow can be
built, tried, turned on, run, stopped and answered from a phone. See
[Workflows](workflows.md).

`crates/sovra-ui/tests/styling/more_pages_phone.rs` opens the page through the
phone's own request path and keeps the observation in
`crates/sovra-ui/tests/fixtures/phone/more-workflows.json`. The fixture is of
the page before the list has arrived. The names of everything else are
checked on the desktop by `crates/sovra-ui/tests/styling/workflow_building.rs`.

| What | Role | Name |
| --- | --- | --- |
| The page, scrolled as one | `ScrollView` | `Workflows` |
| The page's title | `Heading` | `Workflows`, with `active_tab` and `active_tab_title` `Workflows` |
| What a workflow is | `Note` | `A workflow is a task Sovra does the same way every time. …` |
| The everyday example | `Note` | `For example: “When an invoice arrives, read it, ask me if it is over 500, then file it.”` |
| Start describing a task | `Button` | `Describe a task in chat`. It opens Chat with `/workflows ` in the message box; a phone follows to its Chat screen. Pressed on a phone, that text is no draft: `send_chat` with other words takes its place, until somebody types in it on the computer. Pressed on the computer, it is a draft like any other. A phone can ask in one request instead: `send_chat` with `/workflows` and the task |
| Start an empty workflow | `Button` | `Start an empty workflow`. It opens a `Group` named `A new workflow` in place: a `TextInput` named `Name for the new workflow`, and the buttons `Create the workflow and open it` and `Cancel`. A refusal is an `Alert` under the box |
| What this version cannot do | `Note` | `You can build a whole workflow by hand here: its steps, what each one says and when it starts. … One with a set time does not start by itself yet. …`, always on the page |
| All workflows at once | `Group`, `Button`, `Status`, `Alert` | `All workflows`, holding `Stop everything: every run, and no new ones until you say so`. While everything is stopped it holds who stopped them and from where, and `Let workflows run again`. What could not be stopped is an alert |
| The list | `Group`, `Heading` | `Your workflows` names both |
| The list is on its way, or empty | `Status`, `Note` | `Looking for your workflows…`, then `You have no workflows yet. …` when there are none |
| The list could not be read | `Alert`, `Button` | The reason, and `Look for your workflows again` |
| One workflow | `Button` | `<name>. On.` or `<name>. Off.`, then any of `Changes not in use yet.`, `A change is waiting for you.`, `Not ready yet.`, `Ready to try.` and `Ready to turn on.`, then `Running.`, `Being tried.` or `Needs you.` while something of it is going, or `Last run <when>. <how it ended>` (`Last try …`), then `Open this workflow`. Pressing it opens Chat with the workflow beside it |
| A workflow that cannot be opened | `Group`, `Note`, `Button` | The group is named `<name>. On.` or `<name>. Off.` and the reason. The note is `This workflow cannot be opened. <reason>`. `Turn off <name>` is there while it is on, and `Delete <name>` becomes `Click again to delete <name>` after the first press |
| Something happened to a workflow | `Status` | `“<name>” was deleted.`, or the reason a row's own button was refused |
| What the person asked for | `Group`, `Heading`, `Note`, `Button` | `You asked for` names the group and its heading, the note is the person's own words, and `Change what you asked for in chat` puts them back in the message box. Present only after `/workflows` was sent with words |
| The skill is switched off | `Note`, `Button` | `The “Automate a task” skill is switched off, …` and `Open Skills to turn on Automate a task`, in place of `Describe a task in chat` and `Change what you asked for in chat` |

### An open workflow

A workflow opens on the Chat page, in its own chat, with the pane beside it. The
chat is an ordinary one whose id starts with `workflow-chat-`
(`sovra_core::workflow_chat`). The phone apps have no screen of their own for
a workflow yet; this is what the desktop reports.


| What | Role | Name |
| --- | --- | --- |
| The pane, scrolled as one | `ScrollView` | `Workflow` |
| Its name | `Button` | `<name>. Press to rename this workflow`. Pressing it puts a `TextInput` named `Name of this workflow` in its place, with `Save the new name` |
| Full size and close | `Button` | `Make the workflow fill the window` or `Make the workflow smaller and show the chat beside it`, only where the pane sits beside the chat; `Close this workflow` there, and `Back to chat` where it covers the chat |
| Its state | `Status` | One of `Draft: <n> things to fill in`, `Ready to try`, `Ready to turn on`, `On`, `On. Changes not in use yet`, `Off`, `Off: <n> things to fill in`, `A change is waiting for your answer` |
| What just happened | `Status` | `Saved.`, `Undone. Saved.`, `Kept as version <n>.` and the like |
| On and off | `Switch` | `This workflow is off. Turn it on`, `This workflow is off. It cannot be turned on yet` (disabled), `This workflow is on. Turn it off`; `checked` while on |
| Why it cannot be turned on | `Group`, `Note`, `Button` | `Before it can be turned on` names the group; each reason is a note named `To fix: <reason>`, with buttons to where it is put right, such as `Open step 2` or `Open its limits` |
| Trying, turning on and running | `Button` | `Try it. Nothing is changed or sent`, `Turn on this workflow`, `Run this workflow` (`Run this workflow now` when it has a set time), `See the change Sovra's helper suggests`. Each is there only when it can be meant, and `disabled` while it waits for an answer |
| Why a press did nothing | `Alert`, `Note` | The reason, then `To fix: <what>` for each thing to put right |
| Something is running, or a run is shown | `Group`, `Status`, `Button` | `What is running`, over the pane and never scrolled away. The status is `Simulated`, `Running`, `Waiting its turn`, `Needs you`, `A run that has ended`, `A try is going` or `<n> runs are going`. The buttons are `Stop this run`, `Stop this try`, `Stop the run that is going` or `Stop all <n> runs`, `Show it: the run that is going`, and `Back to editing` |
| How a run stands or ended | `Group`, `Status`, `Heading`, `Note` | `This run` or `Simulated`; its sentence; who started it, when and how long it took; for a try, `The try worked` or `The try did not work`, and `What the try did and did not check` |
| A step of a run | in the step's description, `Label` | Its state first: `Would do`, `Not reached`, `Waiting`, `Running`, `Done`, `Did not work`, `Needs you`, `Put back`, `Cannot tell`, `Refused` or `Skipped`, then what it would do or why it did not work |
| A question | `Group`, `Heading`, `Blockquote`, `Note`, `Button` | `“<name>” asks you`, `“<name>” needs you` or `Trying “<name>”`. `In the workflow's words: <question>` is not Sovra's; the notes under it are. `Yes` and `No`, or one button for each choice and `None of these: stop`, or a form with `Send this as your answer` and `Do not answer: stop`, or what a step that did not work offers. A try has `See what happens if nobody answers`. In the workflow's chat it stands over the message box, with `Show the run`. What has to be read is the `Group` named `What you are asked`. Until its start and its end have both been in sight on the computer, every answer that lets the run go on is `disabled` and the note under the buttons is `Read to the end first`, or `Read it from the start first` when only the end was: scroll `Workflow`, or `Questions from this workflow` in the chat. `No` and what only stops the run are never `disabled` for this |
| Everything is stopped | `Note`, `Button` | `Worth knowing: <who stopped them>`, `Let workflows run again` |
| Sovra's helper built parts of it | `Note`, `Group`, `Button` | `Worth knowing: Sovra's helper built parts of this. Read what it can do before you turn it on.`, until the first turn-on. Pressing the switch then opens the sheet `Read what this can do before you turn it on`, with `Turn it on` and `Not now` |
| Undo and Redo | `Button` | `Undo`, `Redo`; `disabled` when there is nothing to undo or redo |
| The card and the versions | `Button` | `What this can do`, `Versions`; `selected` while their sheet is open |
| More | `Button`, `Group` | `More things you can do with this workflow`, then a group `More` with `Keep this version` and `Delete this workflow` |
| A refusal | `Alert` | The reason and the fix, in the desk's words: under the picture or the list for a change made there, and under its field for a change made in the step editor |
| The three tabs | `TabList`, `Button` | `Ways to look at this workflow`, with `Flow: the workflow as a picture`, `Steps: the workflow as a list` and `Runs: every time it ran or was tried`. The one that is showing ends in `. Showing`. A phone's narrow pane opens on Steps |
| The picture | `ListBox` | `Workflow picture`, under Flow. A phone reads and changes the workflow from Steps |
| The step list | `ListBox`, `ListBoxOption`, `Status` | `Workflow steps`, under Steps. The first option is when the workflow starts; each other is `Step <number>. <sentence>`, with its marks, `Still to fill in: <question>` and `Needs fixing: …` or `Worth knowing: …` in its description. Pressing a step opens it and shows the buttons `Open step <number>`, `Move up. It will go here: <place>`, `Move down. …`, `Move step <number> to another place. …` and `Remove step <number>`. A gap is a button `Add a step: <place>`. The status under the list says what to do next |
| Its runs | `Group`, `Button`, `Note`, `Status` | `Runs of this workflow, newest first`, under Runs. Each is one button: `Simulated.` for a try, where it is while it is going, how it ended, who started it, when, how long it took, and `Open this run`. `and <n> older runs`, with `Show older runs`. `Starts that did not happen`, each `Worth knowing: <when>. <why>` |
| The step editor | `Group`, `ScrollView`, `Label`, `Heading`, `Button` | `Step editor`, in place of the picture or the list in a narrow pane, under a button `Back to the steps` or `Back to the picture`. Its fields scroll in `This step, top to bottom`. The label is `Step <number>`, `What starts this workflow` or `New step. <place>`, the heading is the step's sentence, and `Close this step` closes it |
| A field of a step | `Group`, `RadioGroup`, `TextInput`, `Switch`, `Note`, `Alert` | Each thing a step needs is a group named `<label> (needed)` or `<label> (optional)`, with `How to give it` (`Type it`, `Use something from an earlier step`, `Write text with earlier results in it`, `Leave it for later`). A box that is typed in and not saved has the note `Not saved yet. Press Enter or leave this box to save it.` Why text cannot be used, and `Not changed. <reason>` when a change is refused, are alerts under the field |
| A folder | `Note`, `Button`, `Alert`, `TextInput` | `Not chosen yet.` or `Chosen: <location>`, with `Choose a folder…` and `Leave it for later`. Pressed from a phone, `Choose a folder…` opens no window on the computer: the alert `The folder window opens on the computer itself, where a phone cannot see it. Type where the folder is instead.` appears with a `TextInput` named `Where the folder is` |
| A new step | `Group`, `ListBox`, `Button` | `Choose what the new step does`, holding `What the step can do`: one button for each action, named `<title>. <what it does>`, then `Ask me first. …`, `If. …`, `Wait. …` and `Stop. …` |
| Leaving text that is not saved | `Alert`, `Button` | `You have not saved what you typed in “<box>” (step <number>).`, with `Keep editing` and `Leave it. What you typed is not saved` |
| Changes not in use | `Group`, `Heading`, `Note`, `Button` | `Changes not in use yet`; each thing the version can now do is `Lets it do more: <sentence>`; `Use this version` |
| A suggestion | `Group`, `Heading`, `Note`, `ListItem`, `Button` | `A change Sovra's helper suggests`; `Lets it do more: <sentence>` for what it widens; the groups `Now` and `With this change` list the steps, a changed line starting `New: `, `Changed: ` or `Taken out: `; `Accept` and `Decline` |
| A sheet | `Group`, `Heading`, `Button` | Named for what it is: `What this can do`, `Versions`, `Delete this workflow?`, `This version can do more than the one in use`. Each has `Close` |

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

Chat observations can include `message_id`, `speaker` and `activity_cards`
on message elements. `live_team` carries the running team card when its
message scrolls out of the desktop window. Saved message records carry the same optional speaker
and card fields. Cards contain a title, status and bounded rows of visible
labels. The phone treats them as read-only content. Computers running an
older version omit the fields and the phone still displays the conversation.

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
