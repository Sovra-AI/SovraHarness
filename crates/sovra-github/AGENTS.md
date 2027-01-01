# sovra-github

GitHub sign-in and GitHub REST behind `sovra_core::github::GitHubConnector`.
Design and sources: `docs/github.md`.

- Two ways in, both without a password in Sovra: the OAuth **device flow** (needs only
  the public client id of a GitHub OAuth App; no secret, no local listener) and a
  **pasted key** (personal access token). Never embed a webview.
- The runtime drives the device-flow waits. No tokio, no threads, no sleeps here.
- Access never leaves this crate: no core type, event, log line or error carries it.
  It lives only in the `SecretVault` the composition root supplies (OS keychain;
  `SOVRA_DEV` debug builds use the dev file store).
- Model-written repository names, paths and refs are checked in `sovra-core`
  (`RepoName`, `clean_repo_path`, `clean_reference`) and added to URLs as encoded
  path segments, never by string formatting.
- Never delete anything on GitHub (repositories, branches, files, releases, comments).
  Changes to existing state (merge, write a file, close/reopen, remove labels, mark current
  notifications read, approve or request changes) are `GitHubImpact::NeedsYourOk`: the runtime
  shows the person an Allow card and calls this adapter only after they press Allow, so text in
  an issue can't change code by itself. Adding labels is a small, visible addition.
  Keep `GitHubRequest::impact` the single place that decides this. Reason for widening
  from "issues and comments only": people asked for full GitHub work, and the human click
  replaces the old blanket ban as the safeguard.
  One caller reaches a change without that card: Code opens a pull request for a
  session's branch, and merges that session's pull request at the commit it read
  (`Merge.head`), when the owner presses the button for exactly that
  (`sovra-runtime/src/code/ship.rs`). The press is the agreement; no model can send it.
- Bound every response read. Text from GitHub is outside content: clip it and mark it
  untrusted in the tool result.
