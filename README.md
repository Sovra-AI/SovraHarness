<p align="center">
  <img src="crates/sovra-ui/assets/branding/sovra-logo.svg" alt="Sovra logo" width="160">
</p>

<h1 align="center">SovraHarness</h1>

<p align="center">
  Your AI workspace. Your knowledge. Computers that can train together.<br>
  Built in Rust with GPUI for macOS, Windows, and Linux.
</p>

<p align="center">
  <a href="docs/getting-started.md">Getting started</a>
  ·
  <a href="docs/training.md">Train together</a>
  ·
  <a href="docs/README.md">Documentation</a>
  ·
  <a href="https://github.com/Sovra-AI/SovraHarness/releases">Releases</a>
  ·
  <a href="CONTRIBUTING.md">Contributing</a>
  ·
  <a href="CHANGELOG.md">Changelog</a>
</p>

Connect a cloud AI service or a local model server such as Ollama, then use
helpers to work with your knowledge, create documents and websites, and
schedule tasks. Sovra also brings model training into the same native app:
start on one computer, then invite computers in your group to contribute.

> **License:** Source on `main` is available under Sovra's Sustainable Use License.
> This is fair-code: source-available, and not an OSI open-source license.
> Enterprise files have separate terms. See [License](#license).

## Train together on computers you already own

**Sovra's scavenger grid lets a group contribute short training steps to a shared
model.** One computer starts a run; other members choose to help over the group's
encrypted connection. Each helper works independently, so an absent computer
does not hold up the group. Training runs inside the Rust desktop executable,
with no Python environment or separate training service to install.

- **Choose what it learns:** use the garden sample or paste your own text.
  Chat history, memories and files are not automatically added.
- **Choose who helps:** **Start training** keeps the run local;
  **Start with my group** permits group members to receive the selected text and
  model. They join with **Help this computer**. Membership alone is not consent.
- **Keep control:** progress saves after each short step. Pause and resume,
  stop sharing, or stop helping. Training gives chat priority between steps;
  sharing and helping stay off after restarting.

**Available in 0.5.0 as a preview:** a tiny next-byte practice model on CPU.
Pretrained small language model (SLM) fine-tuning is still being built; this
practice model does not replace your chat AI. Group training shares the chosen
text and model with participating computers, so use text you intend to share.
There is no automatic idle-computer detection or demonstrated fleet speedup yet.

Start with the [Training guide](docs/training.md), or read the
[training architecture and implementation status](docs/swarm.md).

## What you can do

- **Chat with helpers:** choose a model, discover capabilities on the Skills
  page, and follow the live work log as helpers work together.
- **Work with your knowledge:** attach files, index local folders, recall saved
  details, and explore their sources and connections.
- **Save your work:** organize versioned documents, code, and other artifacts
  into folders and favorites. Preview saved websites in your browser.
- **Build a page or a small program:** say what you want in everyday words.
  Sovra shows the source as it is written and saves it. A simple website is
  one page with its styles and script inside the file. A framework site is one
  project with its source and a build script. Other work is saved as source.
  If nothing was written, Sovra says so and does not claim a save. Asking what
  code means stays a normal answer. `/coding` still works and is not required.
- **Connect services:** use Google, GitHub, WhatsApp, Telegram, and MCP tools.
  Connection setup and permissions depend on the service.
- **Use your Raspberry Pi:** choose from 39 board profiles, pick a nearby computer
  with **Find my Pi**, enter its account and password once, then **Connect and chat**.
  Sovra remembers the confirmed Pi identity and sign-in on this computer.
  Expand **GPIO pins** in the Pi's chat, or choose **Build a project** to write,
  save and automatically deploy a project to that Pi. Setup lessons and connection
  settings stay under **Details**. See [Raspberry Pi plugins](docs/raspberry-pi.md)
  for SSH/MicroPython prerequisites and supported project types.
- **Schedule tasks:** run repeating prompts, confirm timed messages, or send a
  scheduled search note to a WhatsApp group.
- **Share with a group:** share selected knowledge, artifacts, helpers, and
  schedules across computers, with a signed history of sharing activity.

The interface includes a guided tour, a language picker, Arabic right-to-left
layout, and adjustable text size. See the [getting started guide](docs/getting-started.md)
for a tour of the features.

The native developer **Code** workspace is in development on `feat/code-tab`.
Its permission rules, checkpoints and persistent project-session service are
implemented; the dedicated interface and project-editing tools are not available
yet. See the [Code workspace roadmap](docs/superpowers/plans/2026-11-27-code-tab-roadmap.md)
for the full release scope. The existing chat-based builder described above remains
available.

## Quick start

### Install a release

Open [GitHub Releases](https://github.com/Sovra-AI/SovraHarness/releases), choose
an asset for your operating system and architecture, and follow the release's
installation notes. Signing depends on the credentials available for that build;
check its release notes. In-app update checks are not implemented yet.

After launching:

1. Create or open a local account.
2. Follow the guided tour or open **Models** to connect a service and choose a
   chat model. Cloud services may require a key and charge for usage. For Ollama,
   install and start the local model server separately.
3. Send a message in **Chat**, or open **Skills** to try an example.

To try training, open **Training → Try the garden sample → Start training**.
This preview needs no chat provider or API key. Follow the
[group training steps](docs/training.md#train-with-your-group) to connect helpers.

For connection problems, see [Models](docs/models.md) and
[Configuration and local data](docs/configuration.md).

### Build from source

Install Git and Rust through rustup. The repository pins Rust **1.99.1** in
[rust-toolchain.toml](rust-toolchain.toml). You also need your platform's build tools:

| Platform | Prerequisites |
| --- | --- |
| macOS | Xcode command-line tools |
| Windows | Visual Studio C++ build tools, Windows SDK, and the MSVC Rust target |
| Linux | System packages installed by `./scripts/install-linux-deps.sh` |

```sh
git clone https://github.com/Sovra-AI/SovraHarness.git
cd SovraHarness
# Linux only: ./scripts/install-linux-deps.sh
cargo xtask setup
cargo xtask dev
```

`cargo xtask dev` builds and launches once with `SOVRA_DEV=1`. Close the running
session and run it again after edits; there is no file watcher or hot reload.
Development mode enables local authenticated app control and stores development
keys in separate plaintext files outside the checkout (owner-only on Unix).
Ordinary launches and release builds start development control off; release keys
use the OS keychain. See [Native development](docs/development.md).

The native app does not require Node.js or Python. Building generated frontend
projects requires Node.js/npm and approved terminal access. Packaging has
additional prerequisites in the [release guide](docs/releasing.md).

## Status and data boundaries

Sovra is under active development. Read the [changelog](CHANGELOG.md) for changes
and the [documentation](docs/README.md) for current behavior.

- Local storage does not make every operation offline. Cloud models and connected
  tools receive the content needed for their requests; group networking can use
  discovery and encrypted relays. Review the [network inventory](docs/network.md).
- Local accounts do not provide separate encrypted data stores. Terminal commands
  and local MCP programs run with your OS permissions, without a sandbox.
- **My AIs** offers routing previews; these do not change the model answering chat
  or verify connection availability. Preview settings last for the session.
- Website hosting supports static output; server backends and server-side
  rendering are not hosted. Hosting stops when Sovra closes.
- Phone control pairs with the [SovraiOS](https://github.com/Sovra-AI/SovraiOS) and
  [SovraAndroid](https://github.com/Sovra-AI/SovraAndroid) apps, built from source;
  no store release is published yet. Away from your Wi-Fi the phone reaches the
  computer through public encrypted relays, with nothing for you to host. Groups support borrowing another computer's AI for chat; embedding and indexing work are not handed off.

See [Security](SECURITY.md) for credential storage and execution boundaries.

## Development

| Command | Purpose |
| --- | --- |
| `cargo xtask dev` | One-shot development build and launch |
| `cargo xtask run` | Debug launch without `SOVRA_DEV` |
| `cargo xtask ci` | All required formatting, lint, architecture, docs, dependency, and test gates |
| `cargo xtask fix` | Apply formatting and Clippy fixes |
| `cargo xtask check-docs` | Check documentation links and required diagrams |
| `cargo xtask dist` | Build and verify a native installer |

See [CONTRIBUTING.md](CONTRIBUTING.md) for the pull request workflow and
[AGENTS.md](AGENTS.md) for engineering rules. To test the running app through an
MCP client, follow [Development MCP](docs/development-mcp.md).

### Architecture

Domain decisions live in `sovra-core`, IO lives in adapters, and views live in
`sovra-ui`. The UI sends commands and receives events through
`sovra_runtime::Client`.

```mermaid
flowchart TB
  app["sovra-app: composition root"] --> ui["sovra-ui: native views"]
  app --> runtime["sovra-runtime: async IO"]
  ui -->|"Command, e.g. RunPrompt"| runtime
  runtime -->|"Event"| ui
  ui --> core["sovra-core: types, reducers, ports"]
  runtime --> core
  runtime --> adapters["Adapters: models, files, storage, services"]
  adapters --> core
```

The enforced dependency rules live in [xtask/src/deps.rs](xtask/src/deps.rs).
Read [Architecture](docs/architecture.md) and
[Memory capture and recall](docs/memory-capture-and-recall.md) for the full design.

## Documentation

| Guide | Covers |
| --- | --- |
| [Getting started](docs/getting-started.md) | First launch, first chat, and finding features |
| [Configuration](docs/configuration.md) | Startup variables, data paths, and troubleshooting |
| [Models](docs/models.md) | Providers, keys, model selection, and routing previews |
| [Files](docs/files.md) and [Knowledge](docs/knowledge.md) | Attachments, saved details, and sources |
| [Teams and artifacts](docs/teams-and-artifacts.md) | Helpers and saved work |
| [Schedules](docs/schedules.md) and [Groups](docs/groups.md) | Recurring work and sharing |
| [Connections](docs/connected-services.md) | MCP tools and service setup |
| [Documentation index](docs/README.md) | All guides and technical references |

## Contributing and support

Bug reports, feature requests, documentation improvements, and code contributions
are welcome. Search [existing issues](https://github.com/Sovra-AI/SovraHarness/issues)
before opening a new one, and follow [CONTRIBUTING.md](CONTRIBUTING.md) when
submitting a pull request. Include your app version, OS, and reproduction steps;
remove credentials and personal data from logs and screenshots.

Follow the [Code of Conduct](CODE_OF_CONDUCT.md) in project spaces. Report
vulnerabilities using [SECURITY.md](SECURITY.md), without posting exploit details
in public issues.

## Shipping

[cargo xtask dist](docs/releasing.md) builds installers under `target/dist/`.
The release workflow publishes executables and the Velopack feed when a push to
`main` bumps the package version; a matching `vX.Y.Z` tag can run the same workflow.
See the [release guide](docs/releasing.md) for versioning, signing, and verification.

## License

[LICENSE](LICENSE) is Sovra's Sustainable Use License, Version 1.0, with Sovra
as the licensor. This is a fair-code license with use and distribution
restrictions, not an OSI open-source license. It applies to source on `main`;
the license excludes other branches. Files with `.ee.` in their name or `.ee` in their directory name
are covered separately by [LICENSE_EE.md](LICENSE_EE.md). Third-party components
retain their own licenses.
