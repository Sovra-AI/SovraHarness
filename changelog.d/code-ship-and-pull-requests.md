- **Sovra can take a coding session's work all the way to a merged pull request.**
  Groundwork for the Code Cockpit's decision card, with nothing new on screen yet. For
  every session Sovra now knows where its work stands (not yet saved, saved, in the
  project, pushed, pull request open, merged) and which step comes next. One request
  runs the steps up to the one asked for: save, bring into the project, push, open a
  pull request. It stops at the first step that fails and says why in plain words, for
  example that the online copy has work this computer lacks, or that the sign-in was
  not accepted. Pushing uses the computer's own git sign-in and is never forced. A push
  always goes to the branch of the same name online, so a session's work can never land
  straight on the project's main branch there, even when its branch follows that one.
  Pull
  requests need a connected GitHub account and a project kept on GitHub; without one,
  pushing still works. Sovra remembers the pull request it opened for a session, reads
  how many of its checks passed, failed or are still running, and counts it as needing
  you when a check fails or when everything passed and it can be merged. A pull request
  that was only just opened or pushed reads as "Checks not known yet" until its checks
  have had time to start, and the merge is refused by GitHub if more work was pushed
  after Sovra last read the checks. If a pull request was already open for the same
  branch into the same place, Sovra follows that one and says so; any other is left
  alone. Merging is
  offered only then, and changes nothing in the project folder. Nothing is pushed,
  proposed or merged unless you press the button for it, each time. See
  [SECURITY.md](SECURITY.md) and [docs/github.md](docs/github.md).
