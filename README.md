<p align="center">
  <img src="crates/sovra-ui/assets/branding/sovra-logo.svg" alt="Sovra logo" width="150">
  <br>
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/assets/readme/headline-dark.svg">
    <img src="docs/assets/readme/headline-light.svg" alt="Sovra. Your AI. Your computer. Your rules." width="760">
  </picture>
</p>

<p align="center">
  Sovra is a desktop app for chatting with AI, sharing what you know,<br>
  adding plugins and training your own AI.<br>
  <b>Your chats, files and models stay on your computer.</b>
</p>

<p align="center">
  <a href="https://github.com/Sovra-AI/SovraHarness/releases/latest/download/SovraHarness-osx-Setup.pkg"><img src="docs/assets/readme/download-macos.svg" alt="Download Sovra for macOS" height="60"></a>
  &nbsp;
  <a href="https://github.com/Sovra-AI/SovraHarness/releases/latest/download/SovraHarness-win-Setup.exe"><img src="docs/assets/readme/download-windows.svg" alt="Download Sovra for Windows" height="60"></a>
  &nbsp;
  <a href="https://github.com/Sovra-AI/SovraHarness/releases/latest/download/SovraHarness.AppImage"><img src="docs/assets/readme/download-linux.svg" alt="Download Sovra for Linux" height="60"></a>
</p>

<p align="center">
  <a href="https://github.com/Sovra-AI/SovraHarness/releases/latest"><img src="https://img.shields.io/github/v/release/Sovra-AI/SovraHarness?label=latest%20version&amp;style=flat-square&amp;labelColor=1b1c22&amp;color=7c3aed" alt="Latest version of Sovra"></a>
  <br>
  <sub>Free to use · Mac with an Apple chip · Windows 64-bit · Linux 64-bit · <a href="https://github.com/Sovra-AI/SovraHarness/releases">all versions</a> · <a href="CHANGELOG.md">what changed</a></sub>
</p>

On Linux, complete the [Ubuntu 24.04 setup](docs/getting-started.md#linux-ubuntu-2404-setup)
before opening the AppImage. Plugin workspaces currently require X11.

<p align="center">
  <img src="docs/assets/readme/app-chat.png" alt="Sovra's chat page answering a question about a weekend in Lisbon, with Chat, Code, Skills, Plugins, Groups and Training in the menu on the left" width="100%">
</p>

<p align="center">
  <sub>A real chat, answered by a free AI running on the same computer.</sub>
</p>

<br>

<table>
  <tr>
    <td width="25%" align="center" valign="top">
      <a href="#its-yours"><img src="docs/assets/readme/icon-yours.svg" alt="" width="48"></a><br>
      <b>It's yours</b><br>
      <sub>Runs on your computer. No account, no sign-up.</sub>
    </td>
    <td width="25%" align="center" valign="top">
      <a href="#share-what-you-know"><img src="docs/assets/readme/icon-share.svg" alt="" width="48"></a><br>
      <b>Share what you know</b><br>
      <sub>Link your family's or team's computers, privately.</sub>
    </td>
    <td width="25%" align="center" valign="top">
      <a href="#add-plugins"><img src="docs/assets/readme/icon-plugins.svg" alt="" width="48"></a><br>
      <b>Add plugins</b><br>
      <sub>One click to teach Sovra something new.</sub>
    </td>
    <td width="25%" align="center" valign="top">
      <a href="#train-your-own-ai"><img src="docs/assets/readme/icon-train.svg" alt="" width="48"></a><br>
      <b>Train your own AI</b><br>
      <sub>Press one button and watch it learn.</sub>
    </td>
  </tr>
</table>

<br>

## <img src="docs/assets/readme/icon-yours.svg" alt="" width="30" align="absmiddle">&nbsp; It's yours

Most AI lives on somebody else's computers. **Sovra lives on yours.**

Your chats, your files and everything Sovra remembers are saved on your own
computer. There is no account to create and nothing to sign up for.

Use a free AI that runs on your own computer, and your questions are answered
right there. Or connect an AI service you already use. You choose, every time.

| No account | A free AI of your own | Your keys stay locked |
| :--- | :--- | :--- |
| Type your name and start. That is the whole sign-up. | Run an AI on your own computer. No subscription, no usage bill. | Keys for AI services are kept in your computer's own keychain. |

**Code** is a native coding workspace, Sovra's own take on OpenCode and the Claude
Code desktop app, with no extra program to install. Press **Choose a folder**;
if the system picker does not appear, enter the folder's path in the fallback
form. The workspace opens with file previews, the OpenCode assistant and command
output. Choose the coding model and permissions under **More**. Type what you want
in the OpenCode panel and press Enter. The helper reads the project, edits files, runs your
build and tests, and streams every step: each change appears as a `+N −M` diff. In
**Manual** mode every edit and command waits for **Allow** or **Decline** on its card;
**Always allow** stops that kind of step asking in this project, and **Tell it what to
do instead** declines with your own instruction. **Allow all edits** switches the
session to **Accept edits**; **Plan** only explores and proposes. Files you open can be
edited and saved (⌘S); a save never overwrites a change the helper made meanwhile. **Undo changes** puts back every file the last request changed, and **Stop**
ends a request at once. Each session keeps its own model, mode and unsent draft, and
follows `AGENTS.md` / `CLAUDE.md` from the project. With web search on, the helper
looks up current documentation, and it can fetch a page you name (a library's docs, an
issue) as markdown; your rules can block a site or make it ask, and pages on your own
computer or network are never fetched. Skills in `.opencode/skills`, `.claude/skills` or
`.agents/skills` (in the project or your home folder) are offered to the helper by name
and description and loaded when a task matches; write `@skill-name` to use one directly. Board setup remains available through **Plugins → Made by Sovra**. Roadmap:
[Code workspace roadmap](docs/superpowers/plans/2026-11-27-code-tab-roadmap.md).
You can keep typing while the Code helper works: Enter sends your message at its next step, while ⌘Enter queues it until the current turn ends. Multi-file changes use OpenCode's `patch` tool: one approval, all files or none. Type `/` in Code for OpenCode's built-in commands (`/init`, `/review`, `/undo`, `/compact`, `/copy`, `/export`, `/help` and more). Type `/goal <objective>` in Code to keep working across turns. A separate reviewer
checks the evidence before the goal is marked met. Use `/goal pause`, `/goal resume`
(also `/goal continue`) or `/goal clear`, or the buttons beside the composer.
Continuing an active goal keeps its objective and progress intact. The Skills page offers
**Keep working toward a coding goal** with an example. Goals pause after a restart,
a failure, repeated stalls or 50 continuation rounds; your permission mode still applies.
The chat-based builder described above remains available.

Make a group for your family or your team, and invite people with a link.

Tell the group something once, like *"Grandad's birthday is 4 June"*, and
everyone's Sovra knows it. Share notes, documents, helpers and even an AI.
Everything is locked on its way from your computer to theirs, and there is no
Sovra server in the middle.

<p align="center">
  <img src="docs/assets/readme/app-groups.png" alt="Sovra's Groups page: start a new group or join one, then share notes, letters and lists, ask each other, or borrow an AI" width="100%">
</p>

| Invite with a link | You decide who does what | Borrow an AI |
| :--- | :--- | :--- |
| It works from anywhere, in any country, for seven days. | Let people only look, add things, or help run the group. | An old laptop can use the AI on another computer in the group. |

[How groups work →](docs/groups.md)

## <img src="docs/assets/readme/icon-plugins.svg" alt="" width="30" align="absmiddle">&nbsp; Add plugins

Plugins teach Sovra new things. Install one with a single click, add any from
GitHub, or make your own.

Plugins can also open interactive workspaces inside Sovra. **Markets and practice trading** installs its currency-data and Yahoo-import plugins automatically, with one combined permissions review. It provides daily currency reference charts, historical stock imports and a practice account—no broker connection. Try the included
TradingView-style sample chart or project board from **Plugins**, or type `/workspaces`.
An installed workspace adds an **Open workspace** skill automatically. Use the same
skill on paired native iOS and Android phones, with the same saved data and no second
install. The chart includes candlesticks, volume, a moving average and notes; all
prices are fictional sample data.
Review access before opening, keep your own saved data, and save a copy to your
saved work. [Workspace guide and supported desktops →](docs/plugin-workspaces.md)

Four of them bring another coding helper: **Claude**, **Codex**, **Grok** and
**OpenCode**. Type `/coding-helper Claude` and Sovra sets it up and switches to it.

A plugin's code runs in a sealed box, and Sovra asks before it does anything on
your computer.

<p align="center">
  <img src="docs/assets/readme/app-plugins.png" alt="Sovra's Plugins page listing plugins made by Sovra, starting with Raspberry Pi and BeagleBone" width="100%">
</p>

| Made by Sovra | What it does |
| :--- | :--- |
| [**Raspberry Pi**](https://github.com/Sovra-AI/sovra-raspberry-pi) | Build things for your Pi or Pico and put them on the board with one click. |
| [**BeagleBone**](https://github.com/Sovra-AI/sovra-beaglebone) | The same for a BeagleBone Black or other BeagleBoard. |
| [**Small boards**](https://github.com/Sovra-AI/sovra-microcontrollers) | Program an ESP32, Arduino or similar board plugged into your computer. |
| [**Computer pool**](https://github.com/Sovra-AI/sovra-compute-pool) | Join your Linux computers together to run big jobs, such as AI training. |
| [**Voice**](docs/voice.md) | Use the microphone icon to dictate or the play icon to listen. Voice controls open when needed; speech models download only when you add Voice. |
| [**Supabase**](https://github.com/Sovra-AI/sovra-supabase) | Run a database with sign-in and file storage on your own computer. Checks Docker and the database before calling the connection ready; you can pause it while it checks. |

[How plugins work →](docs/plugins.md) · [Make your own →](https://github.com/Sovra-AI/sovra-plugin-template)

## <img src="docs/assets/readme/icon-train.svg" alt="" width="30" align="absmiddle">&nbsp; Train your own AI

Pick some text. Press **Start training**. Watch an AI learn to write like it.

It happens on your own computer. No cloud, no extra programs to install. Your
group's computers can join in to help, and everyone gets the finished model.

<p align="center">
  <img src="docs/assets/readme/app-training.png" alt="Sovra's Training page part-way through a run, with a chart of the model learning, the round, speed and time left" width="100%">
</p>

| One button | Your group helps | Take it with you |
| :--- | :--- | :--- |
| A sample text and sensible settings are already chosen. | Computers that agreed to help share the work. | Send finished models to Ollama, or back them up to your own storage. |

<sub>Good to know: these are small models that pick up the style of your text. You can also teach one of three open chat models from your own text. Neither replaces the AI you chat with.</sub>

[Training guide →](docs/training.md)

## And a lot more

<table>
  <tr>
    <td width="33%" valign="top"><b>Skills</b><br>Dozens of ready-made things to ask for. Pick one and it fills in the chat for you.</td>
    <td width="33%" valign="top"><b>Code</b><br>Say what you want built. Sovra edits files, runs tests and asks before changes. You can edit and save files yourself, answer the helper's questions, or type `/` for built-in commands.</td>
    <td width="33%" valign="top"><b>Knowledge</b><br>Add folders and find information by meaning with built-in local search. A simple search page shows excerpts; maps and analysis open when you need them.</td>
  </tr>
  <tr>
    <td width="33%" valign="top"><b>Helpers</b><br>A team of AI helpers that work together on bigger jobs.</td>
    <td width="33%" valign="top"><b>Schedules</b><br><i>"Every Monday at 9, send me the headlines."</i> Done.</td>
    <td width="33%" valign="top"><b>Connections</b><br>Google, Microsoft 365, GitHub, WhatsApp, Telegram and your own online storage.</td>
  </tr>
  <tr>
    <td width="33%" valign="top"><b>Decisions</b><br>Keep a company decision with its reasons and quotes. A second person accepts it.</td>
    <td width="33%" valign="top"><b>Separate work</b><br>Keep each customer's or project's knowledge apart, and check for a clash before new work starts.</td>
    <td width="33%" valign="top"><b>Company records</b><br>One page per supplier or tool, packs that show your working, and plans tied to your decisions.</td>
  </tr>
</table>

<p align="center">
  <img src="docs/assets/readme/app-skills.png" alt="Sovra's Skills page: a search box, 76 skills ready to use, grouped into web search, files and folders, your computer, AI helpers and more" width="100%">
</p>

<p align="center">
  <sub>Not sure what to ask? Open <b>Skills</b>, pick one, and press <b>Try in chat</b>.</sub>
</p>

## Start in three steps

1. **Download Sovra** with one of the buttons at the top, and open it.
   Your computer may ask you to confirm that you want to open it.
   On Windows, setup installs Microsoft's Visual C++ runtime if it is missing;
   that step needs an internet connection and may ask for administrator approval.
2. **Type your name.** No email or password needed.
3. **Choose an AI.** Press **Use a free AI on this computer** (this uses
   [Ollama](https://ollama.com), a free program you install once), or connect a
   service you already have.

Then say hello. To try training you do not even need an AI: open **Training**
and press **Start training**.

[Getting started guide →](docs/getting-started.md)

## Good to know

- **An online service sees what you send it.** If you connect an online AI,
  web search or another service, it receives the messages and files you give
  it. An AI on your own computer answers without sending them to one.
  [What goes over the network →](docs/network.md)
- **Sovra does not update itself yet.** Come back here for new versions.
- **It is still growing.** See the [changelog](CHANGELOG.md) for what is new
  and the [roadmap](docs/roadmap.md) for what is coming.

## Guides

| Start here | Everyday use | Going further |
| :--- | :--- | :--- |
| [Getting started](docs/getting-started.md) | [Files](docs/files.md) and [Knowledge](docs/knowledge.md) | [Training](docs/training.md) |
| [Choosing an AI](docs/models.md) | [Helpers and saved work](docs/teams-and-artifacts.md) | [Plugins](docs/plugins.md) |
| [AI on your own computer](docs/local-models.md) | [Schedules](docs/schedules.md) and [Groups](docs/groups.md) | [Code workspace](docs/code-tab.md) |
| [Settings and your data](docs/configuration.md) | [Connections](docs/connected-services.md) and [Online storage](docs/online-storage.md) | [Every guide](docs/README.md) |
| | [Decisions](docs/decisions.md) and [Company records](docs/company-records.md) | |

<details>
<summary><b>For developers</b>: build it, change it, see how it fits together</summary>

<br>

Sovra is a native desktop app written in Rust, with GPUI for the interface. It
needs no Node.js or Python. This repository is named SovraHarness.

**Build from source.** Install Git and Rust through rustup (the toolchain is
pinned in [rust-toolchain.toml](rust-toolchain.toml)), plus your platform's
build tools: Xcode command-line tools on macOS, the Visual Studio C++ build
tools on Windows, or `./scripts/install-linux-deps.sh` on Linux.

```sh
git clone https://github.com/Sovra-AI/SovraHarness.git
cd SovraHarness
cargo xtask setup
cargo xtask dev
```

| Command | Purpose |
| --- | --- |
| `cargo xtask dev` | Build and launch once in development mode |
| `cargo xtask run` | Debug launch without development mode |
| `cargo xtask ci` | Every required check: format, lint, architecture, docs, dependencies, tests |
| `cargo xtask fix` | Apply formatting and Clippy fixes |
| `cargo xtask check-docs` | Check documentation links and required diagrams |
| `cargo xtask dist` | Build and verify a native installer |
| `cargo xtask release-status` | Say whether a release is due and what the next version is |

**How it fits together.** Decisions live in `sovra-core`, input and output live
in adapters, and views live in `sovra-ui`. The interface sends commands and
receives events through `sovra_runtime::Client`.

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

The enforced dependency rules are in [xtask/src/deps.rs](xtask/src/deps.rs).

- [Native development](docs/development.md) and [Architecture](docs/architecture.md)
- [Contributing](CONTRIBUTING.md) and the [engineering rules](AGENTS.md)
- [Product philosophy](AGENTS.md#product-philosophy-effortless-for-people-with-no-technical-knowledge):
  ease of use for people with no technical knowledge guides every feature and interaction.
- [Coding agent setup](docs/development.md#agent-worktrees): a separate worktree
  for each task, with `AGENTS.md` as the shared rules across coding environments.
- [Test the running app through MCP](docs/development-mcp.md)
- [Releasing](docs/releasing.md): a push to `main` that bumps the package
  version publishes the installers. `cargo xtask release-status` says when a
  release is due, and `cargo xtask release` prepares it. The daily release watcher
  verifies publication and CI before preparing a release PR; setup is in the guide.
- This repository is also a plugin with skills for working on Sovra. In Sovra,
  paste `Sovra-AI/SovraHarness` into **Plugins → Add from GitHub**. See
  [This repository as a plugin](docs/plugins.md#this-repository-as-a-plugin).

</details>

## Help and contributing

Found a bug or have an idea? [Open an issue](https://github.com/Sovra-AI/SovraHarness/issues).
Want to help build Sovra? Read [CONTRIBUTING.md](CONTRIBUTING.md). Please follow the
[Code of Conduct](CODE_OF_CONDUCT.md), and report security problems privately
using [SECURITY.md](SECURITY.md).

## License

Sovra is free to use, with limits on commercial use.
[LICENSE](LICENSE) is Sovra's Sustainable Use License, Version 1.0, with Sovra
as the licensor. This is a fair-code license with use and distribution
restrictions, not an OSI open-source license. It applies to source on `main`;
the license excludes other branches. Files with `.ee.` in their name or `.ee`
in their directory name are covered separately by [LICENSE_EE.md](LICENSE_EE.md).
Third-party components retain their own licenses.

<br>

<p align="center">
  <img src="crates/sovra-ui/assets/branding/sovra-logo.svg" alt="" width="56"><br>
  <sub>Your AI. Your computer. Your rules.</sub>
</p>
