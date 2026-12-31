# Notifications and updates

Binary release publishing is paused while Sovra is distributed from source.
Existing installs can still check the last published feed; source builds get
new changes by pulling the repository and rebuilding, not through the Update
button.

Sovra tells people about a few things while they are doing something else: a new
version as soon as it is released, a project to-do that is due, a scheduled task that did not finish, and a coding
agent that needs an answer, finished or got stuck. They
appear behind a small bell at the top right of the window, on paired phones, and,
for important news while Sovra is in the background, as the computer's own
notification. One click installs the new version. If it is still downloading, that
click waits for the check to finish, then restarts Sovra into it. Chats and
settings live outside the folder the installer replaces.

## What a person sees

- **The bell.** A Lucide bell at the far right of the top bar. A red count shows new
  items (`9+` above nine). Click it for the list; closing the list marks what was
  shown as read. Each item has an icon, a title, one sentence, how long ago it
  happened ("5 min ago · 3 times"), at most one button and **Dismiss**. A newer
  version is one item, "A new version of Sovra is released", naming that version,
  from the moment it is known and while it downloads. The same finding updates that
  item; it does not add another. **Restart to update** is its one control. An empty
  list says "You're all caught up". On Linux windows that the system frames (no
  title bar of Sovra's own), the bell sits at the bottom right of the status bar
  instead. A failed check is said in plain words under the list and does not leave
  that install control behind.
- **From your workflow "Morning note".** What a workflow's own step says stands
  under that title, which Sovra writes. One workflow keeps at most five of these.
  A question a workflow asks is `Your workflow "Morning note" needs you`.
- **Project reminders.** Give a [board card](projects.md#track-tasks-and-link-code)
  a reminder, or write `Todo: Call Malik tomorrow at 9am` in meeting notes
  and save it as a card. The computer checks its local clock every five
  seconds while Sovra runs and catches up when it starts again. **Open board**
  takes you to that project. A completed or archived card does not alert.
  A paired phone gets the same bell item when it refreshes. The notification
  shows the project name, task and reminder time.
- **The Update pill.** Only while a downloaded version waits: a small **Update**
  button beside the bell. One click restarts Sovra into the new version. If a helper
  is still answering, the click opens the list first, which says so.
- **Settings → About → Sovra version.** The version, what the updater is doing, **Check for
  updates**, and **Restart to update** when a version is ready.
- **Skills.** `/notifications` (**See what's new**) opens the list; `/update`
  (**Update Sovra**) opens it and looks for a new version now.
- **The computer's notification.** Only for high-priority items (a scheduled task
  that failed), a new version and coding sessions, only once per item, and only while
  Sovra's window is not the one in front. Clicking it brings Sovra forward with the
  list open, or opens the relevant session.
- **Coding sessions.** Each session has one item that updates as its news changes.
  It names the session and project, then what happened: "Cakes section in ux-bakery-site: needs
  your OK", "…: has a question", "…: couldn't finish", "…: finished". A session still
  named after its project goes by its number ("Session 5 in ux-notes-app"). A finished
  item shows the first sentence of the reply; the whole reply is one click away in
  **Open**. News that replaces an item you have not read yet adds one to the bell's
  number, so the number always goes up when something new arrives. Opening the
  session marks it read, and answering it anywhere takes the request away. The **Code**
  page in the sidebar shows how many are waiting. For external sessions
  the bell uses the helper name and status. Open the alert on the computer
  to go to the matching session. A resolved request disappears.
  See [Coding sessions and agents](coding-agents.md).

## Rules, and why

These follow published guidance and how widely used apps behave:

| Rule | Where it comes from |
| --- | --- |
| Never interrupt: no dialog, no stolen focus; a small persistent indicator instead | Rogue Amoeba replaced its update dialog with a subtle "Update Available" indicator ([2026](https://weblog.rogueamoeba.com/2026/04/28/unobtrusive-update-notifications/)); a Joplin user's complaint about a focus-stealing update window ([forum](https://discourse.joplinapp.org/t/update-notifications-on-windows-desktop/45828)) |
| The OS notification is a supplement, not the main signal | Sparkle's [gentle reminders](https://sparkle-project.org/documentation/gentle-reminders/) |
| Download in the background, then offer a restart; a person who ignores it still updates on next launch | Velopack applies a downloaded update at the next start by default (`VelopackApp` `auto_apply`); browsers and chat apps do the same |
| Remember what was already said; never nag about the same version | [Capgo](https://capgo.app/blog/app-update-notification/): keep the last prompted version so update logic is "idempotent instead of naggy" |
| One item per thing; repeats update it and count | [Courier](https://www.courier.com/blog/how-to-reduce-notification-fatigue-7-proven-product-strategies-for-saas): batching is the biggest lever against fatigue; Apple HIG on not flooding Notification Center |
| Priority tiers; only what matters is badged or shown by the system | Courier's [notification center practices](https://www.courier.com/guides/how-to-build-a-notification-center/chapter-3-best-practices-for-notification-centers); [Windows notification UX](https://learn.microsoft.com/en-us/windows/apps/develop/notifications/app-notifications/app-notifications-ux-guidance) ("notifications should not be noisy") |
| Mark read, dismiss, mark all; read items age out | Visa's [notification tray pattern](https://design.visa.com/patterns/notification-tray); Courier (archive read items after ~30 days) |
| Same read state everywhere | Courier: sync read state across surfaces — phones read the same inbox |

## Notices from your computer

The same news can appear as a notice from your computer: when Sovra's window is not
in front, and when it is closed while work carries on. Clicking one opens Sovra at
that session, or at the list. Notices have no buttons, so nothing can be allowed from
one. Whether they appear is up to your computer's own notification settings, and a
notice may show a session's name and the agent's question.

## How it works

```mermaid
flowchart LR
  subgraph runtime[sovra-runtime]
    U[UpdatesRuntime] -->|Event::Updates| N
    S[SchedulesRuntime] -->|Event::Schedule| N
    N[NotificationsRuntime<br/>Deriver + Inbox] -->|every event, then Inbox / Alert| UI
  end
  App[sovra-app<br/>VelopackUpdater] -. AppUpdater port .-> U
  UI[sovra-ui<br/>bell, pill, Settings] -->|Command::Notifications / Updates| runtime
  N -->|watch| R[RemoteData]
  R -->|data: notifications| Phone
```

- **Core** (`sovra-core/src/notifications.rs`, `updates.rs`) is pure and tested:
  `Inbox` (keys, repeats, dismissals, at most 100 items, read ones kept 30 days),
  `Deriver` (turns ordinary events into items), `CheckPolicy` (when to look), the
  `AppUpdater` port and the plain-words `UpdateState::summary`.
- **A feature notifies by emitting its usual events.** `NotificationsRuntime` sits in
  front of the event stream: each event passes through unchanged, `Deriver` decides
  whether it is news, and the inbox is saved (owner-only file
  `notifications/inbox.json`), published to the window and to phones. To add a new
  kind of notification, add a case to `Deriver::observe` and a test; do not send
  notifications from features directly. A workflow run that waits for an answer
  is one such case: each open question is one item, taken away when it is
  answered or runs out of time, and **Open the question** on it shows the
  question in the chat beside its workflow
  ([Workflow internals](workflow-internals.md#the-bell-and-staying-when-the-window-closes)).
  The one exception has a notification and no event to stand for it: a
  workflow's own **Notify me** step posts through
  `NotificationPoster`, which hands the item to the same inbox and hears
  whether it was taken in.
- **Updates** (`sovra-runtime/src/updates.rs`) run on one worker, so checks,
  downloads and installs never overlap. The first check waits 20 seconds after
  start (skipped if one ran in the last hour), then every 6 hours plus a random
  spread of up to 36 minutes, on a wall-clock tick so a laptop that slept still
  checks when it wakes. Failures retry after 5 minutes, doubling up to 6 hours,
  and say so in plain words without technical detail. A newer `X.Y.Z` is the only
  thing ever offered; anything else counts as up to date.
- **The installer** (`sovra-app/src/updater.rs`) is Velopack reading the GitHub
  Release feed the [release workflow](releasing.md) publishes. Velopack checks each
  package's hash. **Restart to update** starts Velopack's updater, which waits for
  Sovra to quit. When agents or other work would stop, Sovra lists it and asks before
  that. It then saves and quits the normal way (chats and settings saved)
  and the updater installs and reopens Sovra. `apply_updates_and_restart` is not
  used because it ends the process at once.
- **A source or dev build** is not a Velopack install, but it can still read the feed.
  A newer `X.Y.Z` is one item in the bell as soon as it is known, including while
  it downloads, with one **Restart to update** button. That click installs into
  Sovra's own app folder (`~/.local/lib/sovra` on Linux), not into the data folder,
  then reopens Sovra on the same chats and settings. The published Linux package
  is `lib/app/SovraHarness.AppImage` and does not contain `UpdateNix`. That click
  extracts the AppImage into the app folder, starts it after this Sovra has quit,
  and leaves the data folder alone. A package that does carry Velopack's updater
  still hands off to that updater. A package whose hash does not match is not
  installed, and the button goes away.

### How it is tested

| What | Where |
| --- | --- |
| Inbox rules: one item per key, repeats counted, dismissals remembered, limits, ages | `sovra-core/src/notifications/tests.rs` |
| When to check: 6 h + spread, retries, clock set back, startup grace; only newer `X.Y.Z` | `sovra-core/src/updates.rs` |
| Updater worker: check → download → ready → install, earlier download adopted, failures in plain words, a dead button never left | `sovra-runtime/src/updates/tests.rs` |
| Inbox saved privately, read back after a restart, one alert per news | `sovra-runtime/src/notifications.rs` |
| **Velopack itself** against a throwaway install and a local feed of real packages: finds the new version, downloads and checks the hash, offers it again after a restart, hands it to the updater (`apply --waitPid <Sovra> --root <install>`, restart on), refuses a tampered package | `sovra-app/src/updater/tests.rs` |
| **The whole path without the window**: the runtime with that updater turns a published version into one "a new version of Sovra is released" item, naming that version, with **Restart to update**, while the download is still in progress and again when it is ready, and one alert; one Install command checks the package, asks the updater to wait for this process and apply with restart, and leaves the data folder untouched. A tampered hash is refused with no install handoff and no install control. The same path with no install root still posts that one item. A package laid out like the published Linux feed (`SovraHarness.nuspec` plus `lib/app/SovraHarness.AppImage`, no `UpdateNix`, larger than the updater-binary cap) is extracted beside the data folder and launched after this process quits, and the data folder is unchanged | same file |
| Data lives in the per-user data folder, never inside the app folder an update replaces | `sovra-app/src/main.rs` |
| Bell, count, pill and list fit at 640×420, 2560×1440 and 200% in both themes; one click on **Update** sends Install; closing asks the runtime to save and stop first | `sovra-ui/tests/styling/notifications.rs` |
| Phones: the `notifications` reply matches the published fixture | `sovra-core/src/remote_control/data.rs` |

| **A real update on a throwaway Mac**: `vpk` packages of Sovra (installed A, published A+1 to a local feed); the bell's ready item and the Update pill appear; one click through Development mode closes Sovra, Velopack's own updater swaps the app to A+1 and opens it again; the person's file and memory store are intact and the ready item is gone | [`update-rehearsal.yml`](../.github/workflows/update-rehearsal.yml) running [`update_rehearsal.py`](../.github/scripts/update_rehearsal.py) |

The rehearsal runs only on CI machines: Velopack reopens the app through
`open`, which uses the account's real home, so on a person's own Mac it would
open their real data. On your own Mac, try a release with `SOVRA_UPDATE_FEED`
below and an installed copy you can spare.

### Trying an update before publishing

`SOVRA_UPDATE_FEED` points an installed copy at another feed: a folder of
`vpk pack` output or a URL. Install the older package, set the variable to the
folder with the newer one, open Sovra, and use **Check for updates**. Sovra logs
a warning whenever it uses a feed other than the published one.

## Phones

Phones read the same inbox with a `data` request of kind `notifications`
([remote control](remote-control.md#record-reads-data)): the newest items, the
unread count for the badge and the updater's state in the same words the window
uses. The request and reply are pinned by
[`notifications-request.json`](../crates/sovra-core/src/remote_control/fixtures/notifications-request.json)
and
[`notifications-response.json`](../crates/sovra-core/src/remote_control/fixtures/notifications-response.json).

A connected phone asks for the list every few seconds. The phone apps can show what is new as the phone's
**own notifications**, once each; reading an item on the computer takes it off
the phone. This is off until the person presses the
button that turns it on, which is also when the phone asks for permission. Tapping
one opens the relevant session.

There is no push service, so what a phone can say after you leave the app depends on
the phone:

- **Android** can stay connected with **Keep connected for notifications** in its
  settings. It is off by default, shows a quiet notification with **Stop** while it
  is on, and uses some battery.
- **iPhone** keeps the connection for a few seconds after you leave the app, and iOS
  allows an occasional look after that, at times it chooses. With the app closed, an
  iPhone may say nothing until you open it.

iOS can only wake a closed app through Apple's push servers, and Android without
Google needs a UnifiedPush distributor ([UnifiedPush in Nextcloud Talk](https://nextcloud.com/blog/unifiedpush-android-nextcloud-talk/));
both would send what Sovra has to say through someone else's server. A phone never installs an update: installing
closes the window it is watching, so it asks the person to restart Sovra on the
computer.

## Platform notes

- **macOS** shows the computer's notification only for the installed app (the
  `.pkg` in `/Applications`); `cargo xtask dev` builds post nothing. The first
  one asks for permission.
- **Windows** needs the app's identity to match its Start menu shortcut; Sovra
  sets `velopack.SovraHarness`, the identity Velopack's installer gives it.
- **Linux** needs a notification service (most desktops have one).
