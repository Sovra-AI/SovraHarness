# Configuration and local data

The composition root, [sovra-app](../crates/sovra-app/src/main.rs), selects paths,
credentials and startup settings. Most people configure connections in Settings
and Models. Environment changes require restarting the app.

## Startup variables

| Variable | Current use |
| --- | --- |
| `SOVRA_DEV=1` | Debug builds use separate development credentials, start Development mode on, and disable the OS-keychain auto-unlock option for local encryption so plaintext `dev-credentials/` is never used for vault keys. Release builds ignore this exception. `cargo xtask dev` sets it. |
| `SOVRA_DATA_DIR` | Overrides the app data root only in debug builds with `SOVRA_DEV=1`; ignored in release builds. Use a separate directory for isolated development data in the primary slot. The `--second` slot always uses the separate SovraHarnessSecondDevelopment profile. |
| `SOVRA_GITHUB_CLIENT_ID` | GitHub device-flow client ID, from startup environment or build-time values (including `github-client.env` in the repository root or, in linked Git worktrees, the primary checkout). Without it, use a pasted key. |
| `OPENROUTER_API_KEY`, `OLLAMA_API_KEY` | Fallback keys for the built-in connections at their default destinations. A saved key takes precedence. |
| `GEMINI_API_KEY`, `GOOGLE_API_KEY` | Agent configuration fallback; Gemini takes precedence. This does not replace the Models setup flow. |
| `SOVRA_GOOGLE_CLIENT_ID`, `SOVRA_GOOGLE_CLIENT_SECRET` | Desktop OAuth client fallback: saved Settings client, then startup environment, then build-time values (including `google-client.env` in the repository root or, in linked Git worktrees, the primary checkout). See [Google](google.md). |
| `SOVRA_DEV_GOOGLE_CLIENT_FILE` | Debug-only (`SOVRA_DEV=1`) fallback path to a `google-client.env` file used when no Google client was baked in at compile time. `cargo xtask dev` passes the primary checkout's file automatically without copying it into a linked worktree; release builds ignore it. |
| `SOVRA_SEARXNG_URL` | Optional additional web-search source. Omitting it does not disable other web search. |
| `SOVRA_SYSTEM_AUDIO_DEVICE` | macOS only. The BlackHole device receiving playback for [computer audio recording](projects.md#record-a-meeting). Accepts `BlackHole 2ch`, `BlackHole 16ch` or `BlackHole 64ch`. |
| `SOVRA_MEMORY_EXTRACTION_SLOTS` | Background memory-extraction capacity, read once at startup. Unset, unreadable, or `0` means 4; any other value is limited to 1–16. See [memory limits](memory-capture-and-recall.md#limits-in-force). |
| `SOVRA_GROUP_REACH=local` | Direct group networking without Internet discovery/relays. `relay` sends all group traffic through a relay and never connects directly, to check that a group still works on a network that blocks direct connections; it is slower. Other values, including unset, select Internet reach. |
| `SOVRA_REMOTE_REACH=local` | Direct phone-control networking without Internet discovery/relays. Other values select Internet reach. This does not enable phone control. |
| `SOVRA_REMOTE_RELAY=https://…[,https://…]` | Relays you run for phone control, one endpoint each ([packaging/relay](../packaging/relay/README.md)); the pairing code names the first. Unset: an endpoint on every one of n0's public relays, nothing to host. Ignored with `SOVRA_REMOTE_REACH=local`. |
| `RUST_LOG` | Tracing filter for app logs. Unset uses `info` in a release build, and `info` plus debug for Sovra crates in a debug build. |
| `RUST_BACKTRACE` | Rust backtraces; the dev launcher defaults it to `1` if unset. |
| `SOVRA_TARGET_BUDGET_GIB` | Advisory build-cache budget for the dev launcher, default 30 GiB. |
| `SOVRA_VPK` | Override the Velopack executable for local packaging; see [releasing](releasing.md). |
| `SOVRA_MPREMOTE_PROGRAM` | Program the Raspberry Pi helper runs. Unset uses `mpremote` on `PATH`. See [Raspberry Pi](raspberry-pi.md). |
| `CARGO_TARGET_DIR` | Cargo build output location; xtask cache reporting honours it. |
| `SHELL`, `PATH` | Inputs to terminal execution setup; see [Terminal](terminal.md). |

Do not put real keys into tracked configuration or examples. Clearing a saved
model key can reveal an environment fallback; remove both to remove access.

Ollama startup uses the executable on `PATH` or common desktop installation
locations. Sovra sets the child server's `OLLAMA_HOST` to the selected loopback
address and port, and `OLLAMA_CONTEXT_LENGTH` to 32,768 unless you have set it. It does not change an existing service or start servers for
remote URLs. See [local model setup](local-models.md) for startup limits,
connection wait settings and the other supported server presets.

## Data location

The app uses `directories::ProjectDirs::from("com", "Sovra", "SovraHarness")`
and its local-data directory. Typical defaults are:

| OS | App data root |
| --- | --- |
| Linux | `$XDG_DATA_HOME/sovraharness`, or `~/.local/share/sovraharness` |
| macOS | `~/Library/Application Support/com.Sovra.SovraHarness` |
| Windows | `%LOCALAPPDATA%\Sovra\SovraHarness\data` |

These are separate from Cargo's `target/`. Clearing build caches does not reset
accounts, memory or connections.

| Path within app data | Contents |
| --- | --- |
| `vault.json` | Present only when opt-in local data encryption (`SVE1`) is enabled. Owner-only (`0600` on Unix / owner-only DACL on Windows) manifest holding Argon2id parameters, salt, wrapped DEK slots (passphrase, recovery key, and optional OS keychain), and unlock/auto-lock settings. |
| `memory/` | Embedded memory database and persisted workspace records. Runs as a local SurrealKV directory by default; when opt-in local data encryption is enabled, runs in memory while unlocked and persists atomically as `memory/memory.sve1`, with what changed since in one `memory/memory.changes-….sve1` beside it, and zero plaintext SurrealKV files on disk. Workflows and their runs are in it. |
| `workflow-records/` | What a workflow's file steps did, one small file for each, so that none is done twice: names of files and folders, and a mark of their content (encrypted when local encryption is enabled) |
| `models/` | Connection metadata and preferences (`connections.json`, encrypted when local encryption is enabled) and cached catalogs (`catalogs/`) |
| `attachments/` | Managed chat attachments (encrypted when local encryption is enabled) |
| `skills/` | Imported skill packages |
| `file-index/` | Local folder-index data (outside `SVE1` local encryption) |
| `code/` | Code session state (`sessions.json`), conversation snapshots, `unfinished/` records, and `snapshots/` for file history (all encrypted when local encryption is enabled). Long tool text is under `tool-output/` and removed after seven days. |
| `plugins/` | Installed plugins (`plugins.json`) and their saved workspace data (encrypted when local encryption is enabled) |
| `notifications/` | Notification inbox records (encrypted when local encryption is enabled) |
| `voice/` | Voice on/off and speed (`settings.json`), plus downloaded speech files (`voice/installed/` stays outside `SVE1` local encryption). Scratch recordings are removed. |
| `recordings/project-<id>/` | [Project recordings](projects.md#record-a-meeting) you keep, separate from searchable sources and project sharing (outside `SVE1` local encryption). |
| `laya/` | Laya weights, downloaded only when you ask (public weights; outside `SVE1` local encryption) |
| `whatsapp/` | WhatsApp session database, including pairing credentials (`whatsapp/session.sqlite`; managed outside `SVE1` local encryption) |
| `connected-services/services.json` | Saved MCP service catalog (encrypted when local encryption is enabled) |
| `connected-services/services-offered.json` | What each service offered last (encrypted when local encryption is enabled) |
| `schedules.json` | Scheduled prompts, timed sends and run history (encrypted when local encryption is enabled) |
| `groups/` | Group records (`group*.json`, encrypted when local encryption is enabled) and shared state; `groups/network.json` holds this computer's own relay, if one was chosen |
| `training/` | Training runs (`run-<id>.train`, which include the chosen text, with chart notes beside them), a pointer to the latest run, `models/` holding every model trained here or received from the group, and `outlets.json` with the storage bucket and Ollama choices (never the bucket's secret key, which is in the credential store as `training-bucket-secret`). The `knowledge-set/` folder holds prepared marked text; `tune/` holds downloaded chat models, taught models and unfinished teaching text/checkpoints. Training files remain outside `SVE1` local encryption. Some temporary and explicitly removed files are deleted. See [Training: where files live](training.md#where-files-live). |
| `remote-control/computer-name.json` | The optional name saved under **Settings → This computer**. Paired phones see it on reconnect. Changing the name leaves access and pairing keys alone. |
| `remote-control/phones.json` | Remembered phone public keys and names (encrypted when local encryption is enabled). An owner lock prevents concurrent writers. Access resumes at launch after pairing while at least one phone remains paired and access is enabled (paused while Sovra is locked or signed out); see `keep-on.json` below. |
| `remote-control/keep-on.json` | Whether paired-phone access should return at launch. Disconnecting the last phone saves this as off. See [Phone access](remote-control.md#enable-and-stop-access). |
| `remote-control-reference/desktop.json` | Public desktop routing hints for the optional `--remote-control-client` developer client. Its separate phone identity is the credential `remote-control-reference-phone-key`. |
| `terminal/settings.json` | Terminal preferences (encrypted when local encryption is enabled) |
| `running/` | Which running Sovra has this folder: an OS lock, its process number (`owner.json`) and, while it runs, its private local connection (`endpoint.json`). See [One Sovra per folder](#one-sovra-per-folder). |
| `development-control/` | Local development-control state and endpoint descriptor |
| `local-databases/` | Records, temporary downloads and the installed MySQL/SQLite files for this profile (managed outside `SVE1` local encryption). See [Storage on this computer](local-storage.md). |
| `storage/places.json` | Linked online storage places, owner-only (encrypted when local encryption is enabled). Never holds a secret: each place's secret is in the credential store as `storage-secret-<place id>`. See [Online storage](online-storage.md). |
| `dev-credentials/` | Debug-only plaintext credential store (never used for local encryption vault keys) |
| `logs/` | Daily rolling application logs; 14 daily files are kept. Directory is tightened to `0700` on Unix; logs are not encrypted or passed through a universal secret-redaction filter. |

These paths are inside the app data root. New Code projects are created in the
home folder `Sovra Projects`. Standing instructions, when a file exists, come
from `~/.config/opencode/AGENTS.md` and otherwise from `~/.claude/CLAUDE.md`.
Coding settings and extra commands may also be read from `~/.config/opencode`.

Phone control uses the separate `remote-control-device-key` credential, independent
of Groups and Development MCP. Invitations are temporary and are not saved.
The Telegram bot token is the credential `telegram-bot-token`.

Installed/release credentials use the OS keychain service
`com.Sovra.SovraHarness.models`. Debug `SOVRA_DEV=1` credentials
are separate files with owner-only permissions on Unix. Development and normal
launches otherwise use the same app-data root: a dev launch is not an isolated
copy of your workspace.

## One Sovra per folder

One copy of Sovra uses a data folder at a time. Starting Sovra again brings the
window of the running copy forward and ends the new one with exit code 0. When the
running copy belongs to a different build, the new one says which copy is running.
If the running copy does not answer for a while, a small window offers **Try again**
and **Stop it and open Sovra**. That asks the copy to save and stop, and ends it by
force if it has not ended within about a minute. Then work it had not saved is lost, and
commands it had started may keep running. Where there is no
screen to show it on, the new Sovra prints the same and ends with exit code 3. The
`--second` development slot has its own folder, so it runs beside the first.
`sovra --code-headless` does not take this lock. It needs the Code store, is
refused while another Sovra has that open, and refuses to run against a profile
with opt-in local data encryption enabled (unlock Sovra in the desktop app
instead).

From a terminal, a script or a status bar:

| Command | What it does |
| --- | --- |
| `sovra --status` | One line about the running Sovra, such as `Sovra is open. 2 agents are working.` Add `--json` for one JSON object. |
| `sovra --show` | Shows the running Sovra's window. Starts nothing. |
| `sovra --stop-agents` | Lists what will stop, asks, then saves and quits Sovra. `--yes` does not ask. |

Exit codes: 0 done, 1 not running, 2 usage error or nobody to ask, 3 no answer,
4 you said no.

## Backup and troubleshooting

Quit the app (not only its window) before taking a filesystem copy of its data.
When opt-in local data encryption (`SVE1`) is enabled, include `vault.json` and
the whole `memory/` folder together with the rest of the app-data folder. The
two files in `memory/` belong together: `memory.sve1` does not open without the
`memory.changes-….sve1` of the same moment. Store your one-time recovery key separately from the backup; without `vault.json` and
either your passphrase or recovery key, encrypted files cannot be opened. Keep
backups private even when local encryption is on: external-process stores
(`chrome-profile`, `local-databases/`, `whatsapp/session.sqlite`,
`file-index/`), training runs (`training/`), project recordings
(`recordings/`), logs (`logs/`) and development credentials stay outside the
`SVE1` encryption boundary. Keychain entries (including any OS-keychain
auto-unlock key) are separate and do not come with a directory copy. There is
no supported one-click backup/restore or database migration command; verify
recovery separately before relying on a backup across versions, and keep the
original untouched.

For build failures, use the launching terminal and [development guide](development.md).
For connection failures, check the relevant model or service card and its saved
settings. For missing credentials, check whether this launch uses the keychain
or development files. Review logs locally and redact private data before sharing.
For MCP access, follow [Development MCP](development-mcp.md); do not copy endpoint
descriptors or machine-specific client configuration into the repository.
