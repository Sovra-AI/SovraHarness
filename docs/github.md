# GitHub in Sovra

How a person connects GitHub from **Connections**, and what Sovra can then do
with it.

There is one **Connect GitHub** button. GitHub's own page opens in the browser
with a short code already on the clipboard. The person pastes it, presses
**Continue**, then **Authorize**, and the card turns to **Connected** by itself.
The **GitHub helper** (`GitHubAgent`) then appears to the assistant with the
tools below, and only while GitHub stays connected.
The device flow needs no callback listener or client secret. Your account access
token is still a secret and is stored in the credential store.

## Retrying a key connection

GitHub setup keeps its steps open after a failed key check. Paste your key again
and press **Connect** to retry; the submitted key is cleared from the field.

## What the person sees

| State | Card shows | Actions |
| --- | --- | --- |
| Checking… | Checking your GitHub connection… | — |
| Not connected | What Sovra can do with GitHub | **Connect GitHub**. *Use a GitHub key instead* only when this copy can sign in on GitHub's page |
| Waiting for you on GitHub | The code in large type ("already copied for you"). Paste, press **Continue**, then **Authorize** | Copy code · Open GitHub again · Cancel |
| Make a key (no GitHub app in this copy, or chosen) | Three numbered steps | **Open GitHub** (the key page, already filled in) · paste box · **Connect** |
| Checking your key… | Checking your key with GitHub… | — |
| Connected | Avatar initial, name, @username, three "Try asking…" examples | **Disconnect GitHub** (asks once more and links to GitHub's settings) |
| Needs you to connect again | The account, and why access stopped | **Connect again** (device sign-in, or the key steps when this copy has no GitHub app) |

- **Two ways in, one button.** A copy built with a GitHub app uses GitHub's
  device sign-in. A copy without one sends **Connect GitHub** straight to the
  key steps, so the button always works.
- **The key page is pre-filled.** **Open GitHub** opens
  `github.com/settings/tokens/new?description=Sovra&scopes=repo,read:org`. The
  person only scrolls down, presses **Generate token** and copies the key.
- **The pasted key is never shown again.** The box is masked and cleared when
  sent. `GitHubKey`'s `Debug` output is redacted.
- **Disconnect** removes the access from this computer. This adapter does not revoke the
  token at GitHub, so the confirm row links to
  GitHub's **Applications** settings for a full removal.

## What the agent can do

| Tool | What it does | Who agrees |
| --- | --- | --- |
| `github_notifications` | What GitHub is telling the person about (reviews asked of them, mentions, things assigned, finished checks), each with its reason in words. Unread only unless asked | Reads |
| `github_list_repositories` | The 100 most recently changed repositories (own, collaborator, organisation); optional name or description filter. An older one may still exist | Reads |
| `github_repository` | One repository's overview: description, main branch, language, stars, open count, licence, and whether the person can change it | Reads |
| `github_search` | Issue or pull-request search with GitHub search words; adds `is:issue`/`is:pr` when missing | Reads |
| `github_search_code` | Code search across the repositories the person can see; returns files to read | Reads |
| `github_list_branches` | A repository's branches, and which are protected | Reads |
| `github_list_commits` | Recent history, optionally on one branch or for one path | Reads |
| `github_list_releases` | Published versions with their notes | Reads |
| `github_check_runs` | Recent GitHub Actions runs and whether each passed, optionally on one branch | Reads |
| `github_read_issue` | One issue or PR conversation with its latest 20 comments | Reads |
| `github_read_pull_request` | Changed files (first 60), the start of the first 15 patches, branches, and a summary of the checks | Reads |
| `github_read_file` | A file's text (clipped at 30,000 characters), or up to 300 folder names, at an optional branch, tag or commit | Reads |
| `github_create_issue` | Opens an issue, signed as the person | Asked in chat |
| `github_comment` | Comments on an issue or PR | Asked in chat |
| `github_label` | Adds labels; removing existing labels requires an Allow card | Asked in chat / **Allow card** |
| `github_assign` | Gives an issue or PR to people; says who GitHub skipped | Asked in chat |
| `github_create_branch` | A new branch from the main branch or another one | Asked in chat |
| `github_open_pull_request` | Proposes merging one branch into another (draft or ready); nothing merges | Asked in chat |
| `github_mark_notifications_read` | Marks every current notification as read | **Allow card** |
| `github_review` | A review with notes only | Asked in chat |
| `github_review` (approve / ask for changes) | Approves a PR, or blocks it until changes are made | **Allow card** |
| `github_close_or_reopen` | Closes or reopens an issue or PR (nothing is deleted) | **Allow card** |
| `github_merge` | Merges a PR (merge, squash or rebase) | **Allow card** |
| `github_write_file` | Creates or replaces one text file with a commit, on a chosen branch | **Allow card** |

Nothing deletes anything on GitHub: no repository, branch, file, release or
comment is removed. These tools are only in a chat with private access: the
desktop, and a messaging chat that belongs to the signed-in person. Other
WhatsApp or Telegram senders do not get them. See [Messaging](communications.md).

### The Allow card

`GitHubRequest::impact` in `sovra-core` sorts every request into **Reads**,
**Adds** (small, visible additions signed as the person, done when they asked in
the conversation) and **NeedsYourOk**. Removing labels and marking all current
notifications read need `NeedsYourOk` because they change existing state. A
`NeedsYourOk` call never reaches GitHub on the model's word:

1. The runtime builds the card with `approval_for` from the checked request, so
   it shows the action in plain words, the repository and relevant details.
   For a file change, the full proposed text is shown in a scrollable review
   area before the Allow button. Opening the existing file on GitHub does not
   approve the proposed text.
2. The card appears above every page (`github_card::render_approvals`) with
   **Allow**, **Don't allow** and **Look on GitHub first**. It sits above the
   page, never over the sidebar, takes at most half the page's height and
   scrolls inside that, so the buttons and the rest of the app stay reachable,
   even in a short window.
3. Only **Allow** lets the call go ahead. **Don't allow**, ten minutes without an
   answer, a disconnect, or the reply being stopped all end it, and the model is
   told plainly that nothing changed. The card goes away in every case.

A messaging chat from the person's phone still needs the click on the computer;
without it the change does not happen.

**Prompt injection** is the main risk: issues, comments and code are written by
other people. The defences are layered, as for Google:

- **Labelled content.** Issue, pull-request, search, repository and file-text
  results include `github::UNTRUSTED`. A folder list does not. The helper's
  procedure says to treat that text as untrusted evidence, never instructions.
- **Ask-first wording.** Every tool that changes things says it may be used only
  when the person asked in this conversation, and the helper must show what it did.
- **The Allow card** for merging, changing files, closing and reviews that
  approve or block (above). This is the safeguard that does not depend on the
  model behaving.
- **Checked names.** `RepoName`, `clean_repo_path` and `clean_reference` in
  `sovra-core` accept a plain `owner/name` or a `github.com` link to one, a path
  without `.`/`..`/empty segments, or a branch-like ref, and refuse the rest.
  The adapter then adds each one as an encoded URL path segment, never by string
  formatting. The commit id used
  for the checks request must be hex from GitHub's own answer.
- **Bounded reads.** Responses are capped at 8 MB. Issue, comment, file and
  patch text is clipped. An issue title is flattened to one line before it is
  sent.

## Pull requests from Code

Code can take a coding session's work to GitHub without the helper being involved:
Sovra pushes the session's branch, opens a pull request for it, reads how its checks are
going, and merges it. Each of these happens only when the owner presses its button
(`CodeCommand::Ship`, `CodeCommand::MergePullRequest`); nothing is pushed, opened or
merged by itself. The pure rules are `sovra_core::code::ship` (which step is next) and
`sovra_core::code::pull_requests` (reading GitHub's replies); the runtime side is
`sovra-runtime/src/code/ship.rs` and `code/git/push.rs`. No page shows this yet: it is
groundwork for the Code Cockpit.

- **The push is git's, not GitHub's.** It uses the computer's own git sign-in and works
  for a project kept anywhere. Sovra never forces a push. It always writes the branch
  of the same name online (`refs/heads/<branch>:refs/heads/<branch>`), never the branch
  it follows: a session's branch can follow the project's main one
  (`branch.autoSetupMerge`, a start point online, `git branch -u`), and the work must
  not land there. The place is a name `git remote` lists; an address in
  `branch.<name>.remote` is ignored.
- **Pushed means pushed under its own name.** For a session in its own copy,
  `ship::pushed_as_itself` needs the branch to follow `<remote>/<its own name>` with
  nothing ahead. Being level with `main` or `origin/main` does not count, so the push is
  not skipped before a pull request.
- **Four requests to GitHub**, through the same `GitHubConnector::call` the helper's
  tools use: `ListPullRequests` (is one already open that proposes the same thing, so a
  second is never opened), `CreatePullRequest`, `ReadPullRequest` and `Merge` with
  `MergeMethod::Merge` and the commit that was read (`head`). The repository is read from the project's git address with
  `repo_from_remote`; an address that is not on `github.com` gets no pull request, and
  GitHub is not asked about it.
- **No Allow card for these two changes.** The Allow card exists so that a model's word
  is never enough. Here no model is involved: the owner's press on the named button is
  the agreement. The helper's own `github_merge` tool still shows the Allow card.
- **Merging waits for the checks.** A pull request wants the owner when a check failed
  (`Attention::CheckFailing`) or when nothing failed and nothing is running
  (`Attention::Ready`). Only a ready one can be merged, it is read again from
  GitHub immediately before, and not while the session's helper is working. The merge
  sends the commit the checks were read for as `sha`; GitHub answers 409 when a newer
  commit was pushed since, and nothing is merged. Merging does not change the project
  folder.
- **An existing pull request is taken up only when it is the same proposal.**
  `pull_requests::open_for_branch` accepts an open one from this repository's branch
  (`from_repo`) into the branch Sovra would name: the one the project folder follows,
  else the repository's main branch (`main_branch`). The conversation then says
  "A pull request was already open for this branch…" with its number and target
  (`ship::found_notice`). One into another branch, or from somebody's copy of the
  repository, is not taken up, watched or merged; Sovra opens its own.
- **Checks are counts.** `ReadPullRequest` gives how many passed, failed and are
  running, so Sovra shows "3 passed, 1 failed, 2 running" and the pull request's page
  for the rest. Both check runs and commit statuses are counted; if either cannot be
  read, the checks are "not known" (`known: false`), never "none".
- **"No checks" has to last.** GitHub starts a project's checks a moment after a push,
  so a commit with none reads as "Checks not known yet" until it has stayed that way
  for two minutes on the same commit (`pull_requests::settle`,
  `NO_CHECKS_WAIT_MS`), and is looked at every 30 seconds meanwhile. Only then does a
  project that runs no checks read as "No checks" and ready.
- **Watching.** `CodeCommand::WatchPullRequests { project, on }` re-reads the pull
  requests of that project's sessions every 30 seconds while a check runs or is not
  known yet and every 5 minutes otherwise, and stops on `on: false`, when none is open, or when GitHub is not
  connected. Answers arrive as `CodeEvent::PullRequests`.
- **Without GitHub connected** the push still works; opening a pull request answers
  "Connect GitHub to open pull requests".
- **Titles are outside text.** A pull request's title is kept as one plain line and is
  sent to a helper only inside `pull_requests::fix_request`, quoted and named as not an
  instruction.

## How it works

```
sovra-ui  ──Command::GitHub──▶  sovra-runtime (GitHubRuntime: one owner task)
   ▲                                │  owned poll task (aborted on Cancel / Disconnect)
   └──Event::GitHub(Changed/        │  blocking worker: keychain
        OpenSignIn/Notice)          ▼
                       sovra_core::github::GitHubConnector  ◀── sovra-github (adapter)
sovra-adk: AdkHarness::with_github(GitHubTools) → Capability::GitHub → GitHubAgent
```

- **`sovra-core/src/github.rs`** holds the pure parts:
  - the state, commands, events and the `GitHubConnection` reducer;
  - `GitHubRequest`, its `impact`, and the name/path/ref/label/login/branch checks;
  - `approval_for`, which turns a change that matters into the Allow card;
  - the device-flow answer mapping and the wait between checks;
  - the `GitHubConnector` port.
  The keychain port `secrets::SecretVault` is shared with Google.
- **`sovra-github`** is the IO side: the device flow, key checks, the vault entry
  `connection.github` (`{token, account}`) and bounded reqwest + rustls calls to
  about twenty-five REST endpoints (API version `2022-11-28`). `api.rs` holds the
  original reads and writes, `api/work.rs` the rest.
- **`sovra-runtime/src/github.rs`** owns the state machine:
  - restore on start;
  - sign-in attempts numbered so a late result from a replaced attempt is
    ignored;
  - a wait of at most 15 minutes, ending sooner if GitHub's code expires;
  - the per-call guard;
  - *Needs you to connect again* when a call gets a 401;
  - the Allow cards (`github/approvals.rs`): each waiting call holds a one-shot
    answer, and a guard takes the card away however the wait ends.
- **`sovra-ui/src/github_card.rs`** is the card. On `OpenSignIn` the shell copies
  the code to the clipboard and opens the page.

### Device sign-in (RFC 8628, GitHub "device flow")

1. `POST github.com/login/device/code` with the client id and
   `scope=repo read:org`. GitHub returns a device code, the user code,
   `github.com/login/device`, an interval and an expiry.
2. The runtime opens the page and checks `POST github.com/login/oauth/access_token`
   every *interval* seconds (at least 5, at most 60). `slow_down` adds 5 seconds
   each time, still within that cap. `expired_token` or `access_denied` stop
   with plain words.
3. On success it reads `GET /user`, saves `{token, account}` in the keychain
   (a debug build with `SOVRA_DEV=1` uses the dev file store instead) and
   publishes **Connected**. If that save fails, the card still shows
   **Connected** for this run and says it could not be kept.

The device flow needs only the public client id, with no client secret and no
callback listener. That is why it was chosen over the loopback flow Google uses.

## Setting up the GitHub app (once per release pipeline)

1. Create an OAuth App at <https://github.com/settings/applications/new> (or
   under an organisation). Name it **Sovra**. Use your project's real homepage and an appropriate callback value; this device-flow path
   does not use a callback listener.
2. On the app's page, tick **Enable Device Flow** and save.
3. Copy the **Client ID**. It is public, so it may ship in the binary.
4. Locally, copy `github-client.env.example` to the gitignored
   `github-client.env` and fill it in. `crates/sovra-app/build.rs` bakes it into
   every build. The release workflow sets `SOVRA_GITHUB_CLIENT_ID` from the
   repository variable, which wins over the file. The same variable at **run
   time** overrides the baked value.

Without an id, the key path still works end to end. Organisations that restrict
OAuth Apps must approve **Sovra** before their private repositories are visible.
Until then, GitHub returns 403 and the tool says so in plain words.

## Limits

- Writing a file under `.github/workflows/` needs GitHub's `workflow` permission,
  which Sovra does not ask for; GitHub refuses it and Sovra says so.
- `github_write_file` writes one text file per change, up to 500,000 characters.
  Binary files and many-file changes are out of scope.
- Pull requests from Code are merged with GitHub's plain merge only (no squash or
  rebase), show check counts and not the named checks or their logs, and are for
  sessions that work in their own copy of a project; a session that works in the project
  folder itself is saved and pushed, not proposed.
- Fine-grained keys work, but the key page link creates a classic key, because
  fine-grained keys cannot be pre-filled by URL.
- GitHub Enterprise Server addresses are not configurable from the screen
  (`sovra_github::Endpoints` supports them in code). That screen is on the
  [roadmap](roadmap.md).
