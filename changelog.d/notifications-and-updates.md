- **Sovra updates itself, with one click.** Sovra looks for a new version quietly
  every few hours. As soon as a newer version is known, the bell says so, including
  while it is still downloading. One click installs it: the package is checked,
  chats and settings are saved, and Sovra restarts into that version. Ignoring it
  is fine: the next time Sovra opens, an already downloaded newer version is
  applied. Settings has a **Sovra version** section with **Check for updates**, and
  `/update` does the same. A copy built from source does the same. On Linux that
  click installs the published AppImage beside your data, so chats and settings
  stay put.
  [Notifications and updates](docs/notifications.md)

- **A notification bell.** A small bell at the top right counts what is new and
  opens a short list: a new version as soon as it is released, and a scheduled task
  that did not finish (with a quiet note when one finishes). Repeats update one
  item instead of piling up, dismissed items stay gone, and closing the list marks
  them read. Only important news also shows as the computer's own notification, and
  only while Sovra is in the background. `/notifications` opens the list. Paired
  phones read the same list and count with a new `notifications` data request.
