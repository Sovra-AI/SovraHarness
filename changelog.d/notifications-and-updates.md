- **Sovra updates itself, with one click.** Installed copies look for a new version
  quietly every few hours, download it in the background and check it, then say once
  that it is ready. A small **Update** button appears beside the bell; one click
  restarts Sovra into the new version, with chats and settings saved first. Ignoring
  it is fine: the next time Sovra opens, it starts on the new version. Settings has a
  **Sovra version** section with **Check for updates**, and `/update` does the same.
  A copy built from source says it cannot update itself instead of trying.
  [Notifications and updates](docs/notifications.md)

- **A notification bell.** A small bell at the top right counts what is new and
  opens a short list: a new version that is ready, and a scheduled task that did not
  finish (with a quiet note when one finishes). Repeats update one item instead of
  piling up, dismissed items stay gone, and closing the list marks them read. Only
  important news also shows as the computer's own notification, and only while
  Sovra is in the background. `/notifications` opens the list. Paired phones read
  the same list and count with a new `notifications` data request.
