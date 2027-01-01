- **Sovra can count what each coding session changed, and read its last test run.**
  Groundwork for the Code Cockpit's evidence rail, with nothing new on screen yet. For
  every session Sovra now keeps each changed file with the lines added and removed and
  whether that work is saved: for a session in its own copy, counted from where the copy
  left the project's branch, so work the project saved later is not mistaken for the
  session's. In a folder two sessions share it keeps apart the files a session is known
  to have changed. The count is read again during a long request, at most once every
  three seconds after a step changed a file, so the numbers do not wait for the request
  to end. A folder with a great many new files (downloaded packages nothing tells git
  to leave out) is still counted, and when git cannot answer Sovra forgets the old
  numbers instead of showing them as current. A file that was saved as removed and then
  written again shows as there and unsaved. Sovra also recognises test, build and lint
  commands (cargo, npm, pnpm, yarn, bun, pytest, go, make, swift, gradle and more) and
  reads their results, such as `14 passed, 2 failed`, from the output already kept. A
  command that only asks a tool for its version or a list, or that writes a script
  naming a test command, is not taken for a run, and a run in which no test ran is not
  shown as passed. See [SECURITY.md](SECURITY.md) for what the count reads.
