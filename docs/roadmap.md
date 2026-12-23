# Roadmap

This is the only list of work that is still open. It has no delivery dates.
Guides describe what this checkout does today. When a guide finds a gap, it
states that limit and this page is the place that records the work.

Shipped behavior stays in the [changelog](../CHANGELOG.md) and the guide for
that feature. A **Limits** section is current behavior. It is copied here only
when a guide says the piece is not built, not on the screen, not measured, or
not emitted.

Sovra is currently built from source. The README shows the current source
version and build steps; binary installers are paused.

## Groups

From [Groups](groups.md).

- **Relays Sovra runs.** By default groups across the internet use n0's public relays and lookup service; a person can point a computer at a relay they run (**Relay settings…**), but Sovra itself operates none. A relay-only check and a two-program check exist, and both stay ignored unless asked for (`two_computers_far_apart…`, `far_network_inviter`, `far_network_joiner`). The published relay timing used two network namespaces on one machine, not two separate networks.
- **Correcting a note's date.** **Correct** replaces the words; it does not set `valid_at`.
- **Joining when no admin computer is on.** Another admin's computer can let someone in while the inviter's is off, but if every admin computer is off the joining computer still waits. Two admin computers that each could not reach the inviter could, in the seconds before they hear from each other, both accept the same link.

## Training

From [Training](training.md) and [Swarm internals](swarm.md).

- **Bring a Large run to the group.** Chunked work transfer is not built, so Large trains on one computer. The group can still receive the finished model with **Share with my group**.
- **Measure whether extra computers make a run faster.** No speed-up from adding group computers has been measured, and there is no test across separate machines on different networks. Tests run several runtimes in one process.
- **More real AI models, and using them elsewhere.** **Teach a real AI model** teaches a helper on one of three listed open models (owner decision 2026-11-11: the person picks the model, and Sovra does not choose a default). Still not built for that path: bringing any other model, teaching it on a graphics card, teaching it with the group, and using a taught real model as the chat AI, in Ollama, or in a bucket backup. Built-in small models already train on a graphics card and, except Large, with the group; those finished models can go to Ollama or a bucket. Which items may train a shared department model is still to be decided. The app does not train one.
- **Review the unused privacy protocols before any use.** Noise-based privacy and secure aggregation exist as library code and are not applied to desktop training. Swarm internals say that review is required before deployment.

## Files, plugins, and connections

- **Plugin workspace platform verification and Wayland embedding.** The native
  child-view adapter supports macOS, Windows and Linux X11. Verify focus, input
  methods, accessibility, overlay ordering, network denial and process recovery on
  each platform; add an embedding backend for GPUI's non-GTK Wayland window.
  Package WebKitGTK and its helper processes for Linux distribution, then test
  the AppImage on a clean machine; current packages require the system runtime.
  Automatic workspace data migrations and package rollback are not implemented.
  [Plugin workspaces](plugin-workspaces.md).

- **A hard deadline for the document decoder.** The configured decoder timeout is not enforced without Xberg's tokio-runtime feature. Cancellation is cooperative. [Files in chat](files.md).
- **Plugin versions beyond `major.minor.patch`.** Prerelease and range syntax are not accepted. [Plugins](plugins.md).
- **Microsoft work this connection does not do.** Live spreadsheet editing, Office automation, Power BI, Dynamics, Azure administration, and Purview. [Microsoft 365](microsoft-365.md).
- **More online storage.** SFTP, Dropbox and Box sign-in, Azure storage account keys, and saving binary files or files over 5 MB from chat. [Online storage](online-storage.md).
- **A GitHub Enterprise Server address on the screen.** `sovra_github::Endpoints` supports one in code. The screen does not offer it. [GitHub](github.md).

## Model connections

From [Models](models.md).

- **Microsoft Foundry (Azure AI Foundry) as a native connection.** Foundry
  serves Azure OpenAI and other models at an OpenAI-compatible
  `https://<resource>.openai.azure.com/openai/v1` address (no `api-version`
  query), and Claude models in Anthropic's Messages format at
  `https://<resource>.services.ai.azure.com/anthropic`. Sovra has no Foundry
  connection type. The classic deployment address is refused because it has a
  query string, and Microsoft sign-in only requests Graph scopes. This belongs
  in `sovra-providers`, not a plugin: a plugin cannot act as the chat model,
  hold keys, sign in, or reach a different host for each customer. Connections
  shows it as a greyed-out **Coming soon** card (`UPCOMING` in
  `sovra-core/src/connection_catalogue.rs`); when it ships, that row moves to
  `KINDS`. Planned stages:
  1. Test the v1 address with an **OpenAI compatible** connection (key in an
     `api-key` header, models added by deployment name) and the Claude address
     with an **Anthropic** connection. If they work, document the steps in
     the Models guide.
  2. A **Microsoft Foundry** connection type: enter the resource name and key
     once. It sends OpenAI-family deployments to `/openai/v1` and Claude to
     `/anthropic`.
  3. **Sign in with Microsoft** instead of a key: request a
     `https://ai.azure.com/.default` token and an Azure Resource Manager token
     from the existing Microsoft sign-in, refresh them as they expire, and list
     the person's resources and deployments to pick from. First check that a
     person's own app registration can get an `ai.azure.com` token; Microsoft
     documents only its own clients doing so.
  4. **Foundry tools:** connect a project's toolbox MCP endpoint (web search,
     code interpreter, Foundry IQ) through the MCP client with Entra sign-in,
     optionally offered as a plugin's suggested connection. Hosted Foundry
     agents speak the Responses API, which Sovra does not support yet.

## Workflows

From the [agentic workflows plan](superpowers/plans/2026-12-23-agentic-workflows-plan.md),
a design dated 2026-12-23 and combined on 2026-12-24 with three outside
reports, the owner's Claude Doc and an
[attack review](superpowers/plans/2026-12-24-workflow-attack-review.md) of its
safety rules. Its [research](superpowers/plans/2026-12-23-agentic-workflows-research.md)
marks what was checked and what was not. None of it is built. Sovra has no
workflow engine: a [schedule](schedules.md) runs one action, nothing resumes
by itself after a restart, and a question to a person is lost when Sovra
closes.

- **Owner decisions.** Twenty-one choices in the plan wait for the owner. Five are needed now: the name on screen, a list or a free diagram, formulas or none, where the run history is stored, and how many new crates.
- **Move My AIs into Models.** The saved chat AI, thinking level and per-difficulty AIs become the top of Models, and the freed sidebar place becomes Workflows. The paired-phone entry and the guides move with it.
- **Workflows that survive a restart.** A typed, versioned list of steps with a journal, started by hand or at a time, with questions that wait across restarts and reach the bell and paired phones. One event starts at most one run.
- **One gate for every effect.** A class for each call (reads, repeat-safe, can be undone, final), per-step tools, labels for outside and private data that stay with saved work, a floor that no setting loosens, checked undo, and **Put it back**. No step that lets a model cause an effect ships before this gate with the fifteen rules from the attack review. The same gate then covers chat, where tools from connected services run today with no approval card.
- **Approvals tied to the exact action.** The approval covers the arguments, file contents and recipients, is checked again at the action, and can require a passkey, a second person, or a signature with a meaning.
- **A record others can check.** Run, step, approval and refusal events in the signed history that Groups use, with export.
- **Describe it, try it, document it.** Building from a description through checked operations, a try run that changes nothing, a document written from the workflow, a written procedure as the starting point, proposed repairs a person reviews, and running a changed version alongside the current one.
- **An always-on computer.** Starting with the computer, a second build with no interface managed from the desktop and paired phones, and one owning device per workflow. Nine pieces that live in the interface today have to move first.
- **Deploying to a server.** A runner built and signed once, a signed bundle per workflow, a secret store that works without a keychain, and a Linux service before a container image. It depends on signed releases resuming.
- **Home devices.** A local Home Assistant connection for device events and actions, four device classes, and one rule for locks, doors and alarms.
- **Company controls.** The signed rules file extended to workflows, a second person to turn a workflow on, retention, an offline switch, store encryption, a component list and signed offline updates. Organisation rules with signing and a second signature exist as uncommitted work in another checkout and are not in `main`.
- **Regulation documents as controls.** Clauses with anchors, obligations a model proposes and a named person ratifies, a test per control, coverage, and an out-of-date mark when the regulation changes.
- **Checks before building.** Whether a committed journal entry survives a power cut (in progress), whether people who do not program can build with the step list, whether a passkey can sign an action from a native app, and what a hub build weighs and runs on.

## Screen readers

- **Messages that appear on their own are read out only in Projects.** A screen reader says what the keyboard lands on. A warning or confirmation that appears elsewhere on a page is spoken only when it is marked as one to announce. Projects marks its messages (`design::announced`). The messages on the other pages are shown but not spoken, and each needs the same mark, chosen so that text that changes often does not chatter.

## Install and phones

- **Notifications on a closed phone.** Phones read the bell's list while connected; nothing wakes a closed phone app, since that would route news through Apple's or another push server. [Notifications and updates](notifications.md).
- **Store releases of the phone apps.** Publish the Android and iOS apps and their [public install records](remote-control.md#publish-an-installable-release). The Connections handoff becomes available when each record is published.
