- **Sovra can count what each coding session changed, and read its last test run.**
  Groundwork for the Code Cockpit's evidence rail, with nothing new on screen yet. For
  every session Sovra now keeps each changed file with the lines added and removed and
  whether that work is saved: for a session in its own copy, counted from where the copy
  left the project's branch, so work the project saved later is not mistaken for the
  session's. In a folder two sessions share it keeps apart the files a session is known
  to have changed. It also recognises test, build and lint commands (cargo, npm, pnpm,
  yarn, bun, pytest, go, make, swift, gradle and more) and reads their results, such as
  `14 passed, 2 failed`, from the output already kept. See
  [SECURITY.md](SECURITY.md) for what the count reads.
