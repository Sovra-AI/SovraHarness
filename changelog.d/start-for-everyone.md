- **A brand-new project can give each agent its own copy.** In a folder with no
  saved history, Sovra asks once, with the number of files, before it saves a
  starting point; after that every agent can work in its own copy. It refuses in
  plain words, and says what to do, for a folder inside another project, a folder
  that holds other projects, a home, Desktop, Documents or settings folder, or more
  than 20,000 files or 1 GB. Files that look private (`.env`, keys) are left out
  and counted in the question, your own signing and hooks cannot stop the save, and
  a save that fails is undone. See
  [A starting point for a new project](docs/coding-agents.md#a-starting-point-for-a-new-project).
- **Sign in to Claude, Codex, Grok or OpenCode without a chat model.** Sovra uses the
  helper's own sign-in, or runs the tool's own login command in Code's terminal, and
  never sees your password. Each helper is known as ready, needing sign-in or not on
  this computer on New agent, with one Install, Set up or Sign in button each. The
  same Sign in button stands above an agent whose request failed for sign-in, which
  no longer sends you to Plugins. `/coding-helper sign in Claude` opens it too.
  A sign-in that waits can be stopped with **Stop signing in**, waits five minutes
  at most, says so when the tool's login ended without signing you in, and is not
  undone by the routine check of the helpers. A helper you just installed reads
  *Needs sign-in*, not *Ready*, until somebody is signed in.
  See [Signing in to a helper](docs/coding-agents.md#signing-in-to-a-helper).
- **Phones can tell a closed window from revoked access.** The refusal for a request
  that needs Sovra's window now carries `detail.window_closed`; project rows gain
  `can_copy`, and helpers that are not ready are listed in `helpers_to_set_up` instead
  of `helpers`. See [Remote control](docs/remote-control.md).
- **Plainer words when a copy cannot be made.** The messages no longer quote Git, and
  the limit on saved agents says to archive one first.
- **New agent says why Start is not available.** One line under Start names what is
  missing once you have typed or pressed Enter. A second agent in a busy folder that
  cannot be copied is asked about ("Another agent is working here. Start anyway, or
  wait?") instead of remarked on, and "Another folder…" opens the folder chooser at
  the first press. A question about a start comes to you on New agent when you
  have gone to another page of Code, and a second question waits for the first
  instead of replacing it.
