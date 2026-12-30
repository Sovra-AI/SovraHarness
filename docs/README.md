# Documentation

SovraHarness is a native desktop workspace for AI chat, files, memory, shared
work, coding, plugins and local model training. These guides describe the
current checkout. For a released version, read
the documentation at that release's tag. Start with the [project README](../README.md)
for installation and the [changelog](../CHANGELOG.md) for release history.

## Start here

- [Getting started](getting-started.md): launch Sovra, connect a model, and send a first message.
- [Training](training.md): choose between a small model from scratch, a taught chat model, and prepared text for a computer pool. Start with the sample, then choose what to share.
- [Models](models.md): choose a provider, check credentials, and change your chat model.
- [Local model servers](local-models.md): automatic Ollama startup, alternative-server presets, official API references and troubleshooting.
- [Configuration and local data](configuration.md): settings, environment variables, data paths, and troubleshooting.

## Use Sovra

| Task | Guide |
| --- | --- |
| Discover capabilities and create reusable instructions | [Skills and folder knowledge](skills-and-file-knowledge.md) |
| Keep the chats and files for one thing together | [Projects](projects.md) |
| Read documents, images, or recordings | [Files in chat](files.md) |
| Review and correct saved knowledge | [Knowledge](knowledge.md) |
| Find patterns in what you have already done | [What has happened](knowledge.md#what-has-happened) |
| Work with helpers and save their output | [Teams and artifacts](teams-and-artifacts.md) |
| Keep company decisions, evidence and acceptance | [Decision records](decisions.md) |
| Keep outside parties, separate pieces of work, packs and plans | [Company records](company-records.md) |
| Run prompts or send messages later | [Schedules](schedules.md) |
| Say what you want done, and have Sovra build a workflow that does it | [Workflows](workflows.md) |
| See what's new and keep Sovra up to date | [Notifications and updates](notifications.md) |
| Share selected work across computers | [Groups](groups.md) |
| Train a small model with your group or teach a chat model locally | [Training](training.md) |
| Connect WhatsApp or Telegram | [Messaging](communications.md) |
| Use Gmail drafts, Calendar, Drive, Contacts, or Tasks | [Google](google.md) |
| Connect Outlook, OneDrive and other Microsoft services | [Microsoft 365](microsoft-365.md) |
| Dictate a draft or listen to a message | [Voice](voice.md) |
| Install Sovra on a phone and pair it with this computer | [Phone access](remote-control.md#install-the-phone-app) |
| Let a helper change code in a project folder | [Code tab](code-tab.md) |
| Follow coding sessions across projects and check what each agent is doing | [Coding sessions and agents](coding-agents.md) |
| Report a crash or bug | [Bug reports](bug-reports.md) |
| Work with repositories and issues | [GitHub](github.md) |
| Set up SQLite or MySQL and save records from chat | [Storage on this computer](local-storage.md) |
| Link S3 buckets, Azure containers or WebDAV file servers | [Online storage](online-storage.md) |
| Download plugins or publish a catalog | [Plugin contract and GitHub Pages](plugins.md) |
| Describe a screen and have Sovra build it | [Screens](screens.md) |
| Use or build an interactive plugin page | [Plugin workspaces](plugin-workspaces.md) |
| Manage your local account, encrypt local data, lock Sovra, or connect an Alpha stats server | [Login, local encryption and server sharing](login-and-server-alpha.md) |
| Add external tools | [MCP servers](connected-services.md) |
| Set up or check a Raspberry Pi | [Raspberry Pi plugins](raspberry-pi.md) |
| Allow local commands | [Terminal](terminal.md) |

## Develop and test

- [Roadmap](roadmap.md): the only list of work that is still open. No dates.
- [Workflows implementation plan](superpowers/plans/2026-12-24-workflows-implementation-plan.md): the order of work in ten waves and the owner's decisions for Workflows, dated 2026-12-24. Not on `main`.
- [Agentic workflows plan](superpowers/plans/2026-12-23-agentic-workflows-plan.md): the longer reasoning behind it, dated 2026-12-23 and combined on 2026-12-24, for durable workflows, safety enforced by design, undo, approvals, deployment and regulated use, with its [research](superpowers/plans/2026-12-23-agentic-workflows-research.md) and an [attack review](superpowers/plans/2026-12-24-workflow-attack-review.md) of its safety rules. Not built.
- [Contributing](../CONTRIBUTING.md): issues, branches, pull requests, and required checks.
- [Native development](development.md): prerequisites, manual launch, and build caches.
- [Performance](performance.md): measure speed, find what is slow, and keep it fast. Local benchmarks and profiles, not a product speed guarantee.
- [Development MCP](development-mcp.md): inspect and operate the native app for testing.
- [Styling](styling.md): native tokens, accessibility, and responsive layout.
- [Releasing](releasing.md): packaging, signing, and release verification.
- [Memory evaluation](agent-memory.md) and [retrieval benchmarks](knowledge-benchmark.md): optional measurement tools and what their results mean.
- [Documentation maintenance](documentation.md): writing and checking these guides.

## Understand the implementation

- [Security assessment](security-assessment.md): historical source review of version 0.12.1 (12 December 2026, commit `2c7e026`). Findings belong to that baseline, not a new test, and are not the open-work list.

- [Architecture](architecture.md): crate boundaries and the Command/Event protocol.
- [Agent loop](agent-loop.md): delegation, limits, and streamed progress.
- [OpenCode feature parity](opencode-feature-parity.md): historical comparison with OpenCode 2.4.1 at the recorded baseline (Sovra `main` at `2cd60d4`, 2026-12-08), not a fresh check of later commits. Current use is [Code tab](code-tab.md).
- [OpenCode implementation audit](opencode-implementation-audit.md): historical source-backed findings and acceptance scenarios from the recorded audit baseline.
- [OpenCode implementation progress](opencode-implementation-progress.md): historical finding-by-finding ledger for the audit baseline, including that batch's benchmarks and checks. A failed check there is not the current `main` CI result. Current use is [Code tab](code-tab.md).
- [Memory capture and recall](memory-capture-and-recall.md): evidence, extraction, retrieval, and withdrawal.
- [Data mining](data-mining.md): how a recorded activity becomes a candidate pattern, the floors, and the plugin answer.
- [File understanding](file-ontology.md): classification and bounded folder scanning.
- [Phone control protocol](remote-control.md): desktop transport and reference client; phone app repositories and pairing steps are linked in the guide.
- [Audit and training internals](swarm.md): signed group history plus training internals (model shapes, work packets, merge rules, saved files, group messages, and tests). To train, use [Training](training.md).
- [Network access](network.md): configured destinations and local-operation limits.
- [Dependency license evidence](dependency-licenses.md): version-specific clarification.

See [Security](../SECURITY.md) for vulnerability reporting and
[Code of Conduct](../CODE_OF_CONDUCT.md) for participation expectations.
