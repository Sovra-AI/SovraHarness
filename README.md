<div align="center">

<img src="crates/sovra-ui/assets/branding/sovra-logo.svg" alt="Sovra logo" width="120">

<h1>SovraHarness</h1>

<p><strong>Your AI workspace, and a place to train your own small AI.</strong><br>
Private, on your own computers, in one native app for macOS, Windows and Linux.</p>

<p>
  <a href="https://github.com/Sovra-AI/SovraHarness/releases/latest"><img alt="Latest release" src="https://img.shields.io/github/v/release/Sovra-AI/SovraHarness?color=7c3aed"></a>
  <a href="https://github.com/Sovra-AI/SovraHarness/actions/workflows/ci.yml"><img alt="CI" src="https://github.com/Sovra-AI/SovraHarness/actions/workflows/ci.yml/badge.svg?branch=main"></a>
  <img alt="macOS, Windows and Linux" src="https://img.shields.io/badge/platform-macOS%20%7C%20Windows%20%7C%20Linux-555">
  <img alt="Built with Rust and GPUI" src="https://img.shields.io/badge/built%20with-Rust%20%2B%20GPUI-b7410e?logo=rust&logoColor=white">
  <a href="#license"><img alt="License: Sustainable Use (fair-code)" src="https://img.shields.io/badge/license-Sustainable%20Use%20(fair--code)-7c3aed"></a>
</p>

<p>
  <a href="https://github.com/Sovra-AI/SovraHarness/releases/latest"><b>Download</b></a> ·
  <a href="docs/getting-started.md">Getting started</a> ·
  <a href="docs/training.md">Train your own AI</a> ·
  <a href="docs/README.md">Documentation</a> ·
  <a href="CONTRIBUTING.md">Contributing</a> ·
  <a href="CHANGELOG.md">Changelog</a>
</p>

<img src="docs/images/readme/chat.png" alt="The Sovra app: a sidebar with Chat, Code, Skills, Plugins, Team, Artifacts, Schedules and Groups, and a chat box asking what is on your mind" width="900">

</div>

Connect a cloud AI service or a local model server such as Ollama, then use helpers to
work with your knowledge, write documents and code, and schedule tasks. Sovra also trains
small AI models from your own text, with the computers in your group helping.

> **License:** Source on `main` is available under Sovra's Sustainable Use License.
> This is fair-code: source-available, and not an OSI open-source license.
> Enterprise files have separate terms. See [License](#license).

## What you can do

<table>
  <tr>
    <td width="33%" valign="top"><b>💬 Chat with helpers</b><br>Pick any AI, cloud or local. Follow a live work log while helpers work together. <a href="docs/models.md">Models</a> · <a href="docs/teams-and-artifacts.md">Teams</a></td>
    <td width="33%" valign="top"><b>📚 Work with your knowledge</b><br>Attach files, index folders, and explore everything on a knowledge map. <a href="docs/knowledge.md">Knowledge</a> · <a href="docs/files.md">Files</a></td>
    <td width="33%" valign="top"><b>🧠 Train your own small AI</b><br>Teach a model from your own text, alone or with your group's computers. <a href="docs/training.md">Training</a></td>
  </tr>
  <tr>
    <td valign="top"><b>⌨️ Code</b><br>A native coding workspace: the helper reads the project, edits files and runs your tests, and asks before each change. <a href="docs/code-tab.md">Code</a></td>
    <td valign="top"><b>🧩 Plugins in one click</b><br>Raspberry Pi, BeagleBone, ESP32 and Arduino, Supabase, a computer pool, or your own. <a href="docs/plugins.md">Plugins</a></td>
    <td valign="top"><b>🔌 Connect your services</b><br>Google, Microsoft 365, GitHub, WhatsApp, Telegram, MCP tools and online storage. <a href="docs/connected-services.md">Connections</a></td>
  </tr>
  <tr>
    <td valign="top"><b>💾 Save your work</b><br>Versioned documents, code and websites in folders, plus signed-off company decisions. <a href="docs/teams-and-artifacts.md">Artifacts</a> · <a href="docs/decisions.md">Decisions</a></td>
    <td valign="top"><b>⏰ Schedule tasks</b><br>Repeating prompts, timed messages, and search notes sent to a WhatsApp group. <a href="docs/schedules.md">Schedules</a></td>
    <td valign="top"><b>👥 Share with a group</b><br>Share knowledge, helpers and schedules across computers anywhere, and use Sovra from your phone. <a href="docs/groups.md">Groups</a> · <a href="docs/remote-control.md">Phone</a></td>
  </tr>
</table>

<table>
  <tr>
    <td width="50%" valign="top"><a href="docs/images/readme/skills.png"><img src="docs/images/readme/skills.png" alt="The Skills page: a searchable list of everything Sovra can help with, each with an example to try"></a><br><sub><b>Skills.</b> Everything Sovra can do, each with an example to try.</sub></td>
    <td width="50%" valign="top"><a href="docs/images/readme/code.png"><img src="docs/images/readme/code.png" alt="The Code workspace: a project's files, an open Python file, and a box to ask for a change with Ask first, Edits allowed, Plan only and Auto modes"></a><br><sub><b>Code.</b> Open a folder, ask for a change, approve each edit.</sub></td>
  </tr>
  <tr>
    <td valign="top"><a href="docs/images/readme/training.png"><img src="docs/images/readme/training.png" alt="A finished training run: a loss chart, rounds, speed, and a sample of what the model writes"></a><br><sub><b>Training.</b> A live chart and a sample of what your model writes.</sub></td>
    <td valign="top"><a href="docs/images/readme/plugins.png"><img src="docs/images/readme/plugins.png" alt="The Plugins page with the Raspberry Pi and BeagleBone plugins made by Sovra"></a><br><sub><b>Plugins.</b> One click installs a plugin made by Sovra.</sub></td>
  </tr>
</table>

The interface has a guided tour, a language picker, Arabic right-to-left layout and
adjustable text size.

### Train your own small AI, privately, with your group

Pick some text, press **Start training**, and watch a model learn to write like it. The
training engine is inside the app: no cloud account, no Python, no model download.

<p align="center">
  <img src="docs/images/readme/training.png" alt="A finished training run: a loss chart, rounds, speed, and a sample of what the model writes" width="860">
</p>

- **Your group's computers help**, and everyone receives the finished model.
- **Watch it learn** with a live chart, time left and a sample of what it writes.
- **Uses your graphics card** when that is faster, with nothing to switch on.
- **Private by default.** Only the text you choose is used.

These are small models that continue text in the style you taught them. They do not
replace the AI that answers chat, and pretrained models cannot be imported. Computers that
help can read the pieces of text they work on.

<details>
<summary><b>How group training works</b></summary>

```mermaid
sequenceDiagram
  participant Owner as Your computer
  participant Group as Your group's computers
  Owner->>Owner: Start training with Train with my group on
  Group->>Owner: Computers that chose to help ask for work
  Owner-->>Group: Short pieces of the chosen text and the current model
  Group->>Owner: Updates made of numbers, checked before they are kept
  Owner->>Owner: Finish and save the model
  Group->>Owner: Every group computer fetches the finished model
```

</details>

### Plugins made by Sovra

**Plugins → Made by Sovra** lists the plugins the Sovra team publishes. One click installs
a plugin and turns it on, then offers its first steps as buttons.

<table>
  <tr>
    <td align="center" width="20%"><a href="https://github.com/Sovra-AI/sovra-raspberry-pi"><b>Raspberry Pi</b></a><br><sub>Pi and Pico</sub></td>
    <td align="center" width="20%"><a href="https://github.com/Sovra-AI/sovra-beaglebone"><b>BeagleBone</b></a><br><sub>Black and other BeagleBoards</sub></td>
    <td align="center" width="20%"><a href="https://github.com/Sovra-AI/sovra-microcontrollers"><b>Small boards</b></a><br><sub>ESP32, ESP8266, Arduino</sub></td>
    <td align="center" width="20%"><a href="https://github.com/Sovra-AI/sovra-supabase"><b>Supabase</b></a><br><sub>On your own computer</sub></td>
    <td align="center" width="20%"><a href="https://github.com/Sovra-AI/sovra-compute-pool"><b>Computer pool</b></a><br><sub>Big jobs on all your computers</sub></td>
  </tr>
</table>

Or paste any GitHub repository's address to add its skills. To make your own, start from
the [plugin template](https://github.com/Sovra-AI/sovra-plugin-template). A plugin's own code runs in a sealed box that sees nothing on your computer, and Sovra
asks before it does anything.

### Also from Sovra

<table>
  <tr><th align="left">Project</th><th align="left">What it is</th></tr>
  <tr><td><a href="https://github.com/Sovra-AI/SovraiOS">SovraiOS</a> · <a href="https://github.com/Sovra-AI/SovraAndroid">SovraAndroid</a></td><td>Use Sovra on your computer from your phone.</td></tr>
  <tr><td><a href="https://github.com/Sovra-AI/SovraChrome">Sovra for Chrome</a></td><td>Let Sovra read and work on a web page you share, with each action reviewed.</td></tr>
</table>

## Quick start

### Install a release

1. Download the installer for your system from
   [GitHub Releases](https://github.com/Sovra-AI/SovraHarness/releases/latest) and follow
   the release's installation notes.
2. Create a local account, or choose **Continue as guest**.
3. Follow the guided tour, or open **Models** to connect a service and choose a chat
   model. Cloud services may need a key and charge for usage. For a free local AI,
   install [Ollama](https://ollama.com) once; Sovra starts its server when you use it.
4. Send a message in **Chat**, or open **Skills** and try an example.

Training needs no AI service or key: open **Training** and press **Start training**.

Signing depends on the credentials available for each build, and in-app update checks are
not implemented yet. See [local model setup](docs/local-models.md) for LM Studio,
llama.cpp and other local servers, and [Models](docs/models.md) and
[Configuration](docs/configuration.md) for connection problems.

### Build from source

Install Git and Rust through rustup. The repository pins Rust **1.99.1** in
[rust-toolchain.toml](rust-toolchain.toml).

<table>
  <tr><th align="left">Platform</th><th align="left">You also need</th></tr>
  <tr><td>macOS</td><td>Xcode command-line tools</td></tr>
  <tr><td>Windows</td><td>Visual Studio C++ build tools, Windows SDK, and the MSVC Rust target</td></tr>
  <tr><td>Linux</td><td>System packages installed by <code>./scripts/install-linux-deps.sh</code></td></tr>
</table>

```sh
git clone https://github.com/Sovra-AI/SovraHarness.git
cd SovraHarness
# Linux only: ./scripts/install-linux-deps.sh
cargo xtask setup
cargo xtask dev
```

`cargo xtask dev` builds and launches once; run it again after edits. It starts
Development mode and keeps development keys in separate plaintext files outside the
checkout. Release builds keep keys in the OS keychain. See
[Native development](docs/development.md).

The app itself needs no Node.js or Python. Packaging has more prerequisites in the
[release guide](docs/releasing.md).

## Status and data boundaries

Sovra is under active development. The [changelog](CHANGELOG.md) lists changes, the
[documentation](docs/README.md) describes current behavior, and the
[roadmap](docs/roadmap.md) is the only list of work that is still open.

<details>
<summary><b>What stays on your computer, and what does not</b></summary>

- Local storage does not make every operation offline. Cloud models and connected tools
  receive the content needed for their requests; group networking can use discovery and
  encrypted relays. Review the [network inventory](docs/network.md).
- Local accounts do not provide separate encrypted data stores. Terminal commands and
  local MCP programs run with your OS permissions, without a sandbox.
- Messages can be sorted between AIs by built-in quick rules or by Laya, a small sorting
  AI compiled into the app whose files are downloaded once; no routing service is used.
  See [Models](docs/models.md#choose-an-ai-by-how-hard-the-question-is).
- Website hosting supports static output; server backends and server-side rendering are
  not hosted. Hosting stops when Sovra closes.
- Phone control pairs with the [SovraiOS](https://github.com/Sovra-AI/SovraiOS) and
  [SovraAndroid](https://github.com/Sovra-AI/SovraAndroid) apps, built from source; no
  store release is published. Groups support borrowing another computer's AI for chat;
  embedding and indexing work are not handed off.
- Training teaches small built-in models from text you choose; it does not import or
  fine-tune pretrained models. A run started with your group sends pieces of that text to
  group computers that help. See
  [Training: privacy and consent](docs/training.md#privacy-and-consent).

</details>

See [Security](SECURITY.md) for credential storage and execution boundaries.

## Development

<table>
  <tr><th align="left">Command</th><th align="left">Purpose</th></tr>
  <tr><td><code>cargo xtask dev</code></td><td>One-shot development build and launch</td></tr>
  <tr><td><code>cargo xtask run</code></td><td>Debug launch without <code>SOVRA_DEV</code></td></tr>
  <tr><td><code>cargo xtask ci</code></td><td>Every required gate: formatting, lint, architecture, docs, dependencies and tests</td></tr>
  <tr><td><code>cargo xtask fix</code></td><td>Apply formatting and Clippy fixes</td></tr>
  <tr><td><code>cargo xtask check-docs</code></td><td>Check documentation links and required diagrams</td></tr>
  <tr><td><code>cargo xtask dist</code></td><td>Build and verify a native installer</td></tr>
</table>

See [CONTRIBUTING.md](CONTRIBUTING.md) for the pull request workflow and
[AGENTS.md](AGENTS.md) for engineering rules. To test the running app through an MCP
client, follow [Development MCP](docs/development-mcp.md).

### Architecture

Domain decisions live in `sovra-core`, IO lives in adapters, and views live in
`sovra-ui`. The UI sends commands and receives events through `sovra_runtime::Client`.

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

The enforced dependency rules live in [xtask/src/deps.rs](xtask/src/deps.rs). Read
[Architecture](docs/architecture.md) and
[Memory capture and recall](docs/memory-capture-and-recall.md) for the full design.

<details>
<summary><b>This repository is also a plugin</b></summary>

It carries skills for working on Sovra: adding a feature, changing a screen, fixing a bug,
finishing a change, and making your own plugin. In Sovra, paste `Sovra-AI/SovraHarness`
into **Plugins → Add from GitHub**. In Claude Code, run:

```text
/plugin install sovra-harness --marketplace Sovra-AI/SovraHarness
```

The skills live in [`skills/`](skills); see
[This repository as a plugin](docs/plugins.md#this-repository-as-a-plugin).

</details>

<details>
<summary><b>Run the coding helper from scripts and CI</b></summary>

```sh
sovra --code-headless --folder <dir> --prompt <text> [--mode manual|accept-edits|plan|auto] [--auto] [--continue] [--file <path>]
```

This runs one request without a window and prints one JSON object per line. See
[Code tab](docs/code-tab.md) for the output format, approval rules and exit codes.

</details>

## Documentation

<table>
  <tr><th align="left">Guide</th><th align="left">Covers</th></tr>
  <tr><td><a href="docs/getting-started.md">Getting started</a></td><td>First launch, first chat, and finding features</td></tr>
  <tr><td><a href="docs/training.md">Training</a></td><td>First run, group training and delivery, settings, privacy and limits</td></tr>
  <tr><td><a href="docs/models.md">Models</a> · <a href="docs/local-models.md">Local models</a></td><td>Providers, keys, and choosing your chat AI</td></tr>
  <tr><td><a href="docs/files.md">Files</a> · <a href="docs/knowledge.md">Knowledge</a></td><td>Attachments, indexed folders, saved details and the knowledge map</td></tr>
  <tr><td><a href="docs/teams-and-artifacts.md">Teams and artifacts</a> · <a href="docs/decisions.md">Decisions</a></td><td>Helpers, saved work and decision records</td></tr>
  <tr><td><a href="docs/code-tab.md">Code tab</a></td><td>The coding workspace: permissions, goals, skills, commands and boards</td></tr>
  <tr><td><a href="docs/plugins.md">Plugins</a> · <a href="docs/raspberry-pi.md">Raspberry Pi</a></td><td>Adding, making and checking plugins; board setup</td></tr>
  <tr><td><a href="docs/schedules.md">Schedules</a> · <a href="docs/groups.md">Groups</a></td><td>Recurring work and sharing</td></tr>
  <tr><td><a href="docs/connected-services.md">Connections</a> · <a href="docs/microsoft-365.md">Microsoft 365</a> · <a href="docs/online-storage.md">Online storage</a></td><td>MCP tools, service setup, buckets and file servers</td></tr>
  <tr><td><a href="docs/configuration.md">Configuration</a></td><td>Startup variables, data paths, and troubleshooting</td></tr>
  <tr><td><a href="docs/README.md"><b>Documentation index</b></a></td><td>All guides and technical references</td></tr>
</table>

## Contributing and support

Bug reports, feature requests, documentation improvements, and code contributions are
welcome. Search [existing issues](https://github.com/Sovra-AI/SovraHarness/issues) before
opening a new one, and follow [CONTRIBUTING.md](CONTRIBUTING.md) when submitting a pull
request. Include your app version, OS, and reproduction steps; remove credentials and
personal data from logs and screenshots.

Follow the [Code of Conduct](CODE_OF_CONDUCT.md) in project spaces. Report
vulnerabilities using [SECURITY.md](SECURITY.md), without posting exploit details in
public issues.

## Shipping

[cargo xtask dist](docs/releasing.md) builds installers under `target/dist/`. The release
workflow publishes executables and the Velopack feed when a push to `main` bumps the
package version; a matching `vX.Y.Z` tag can run the same workflow. See the
[release guide](docs/releasing.md) for versioning, signing, and verification.

## License

[LICENSE](LICENSE) is Sovra's Sustainable Use License, Version 1.0, with Sovra as the
licensor. This is a fair-code license with use and distribution restrictions, not an OSI
open-source license. It applies to source on `main`; the license excludes other branches.
Files with `.ee.` in their name or `.ee` in their directory name are covered separately by
[LICENSE_EE.md](LICENSE_EE.md). Third-party components retain their own licenses.
