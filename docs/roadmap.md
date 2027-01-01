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

## The database

- **Move to SurrealDB 4.** Two reasons. SurrealDB 3.3.5 can lose one confirmed save: when its
  write buffer is full (1 GB on a computer with 16 to 64 GB of memory, 256 MB on one with 4 to
  16 GB) and Sovra is killed before that buffer reached the disk, the save that filled it is
  gone ([surrealkv #428](https://github.com/surrealdb/surrealkv/issues/428)). With an 8 MB
  buffer 40 kills lost 34 of 100,053 saves; 4.1.6 lost none in 240 kills. And 3.3.5 needs half
  a second at every start to read which programs run on the computer; 4.1.6 opens in 0.1 to
  0.2 seconds. The trial is on the branch `trial/surrealdb-4`: existing data came through
  unchanged, also when the first opening was killed.
  - **Not before** [surrealkv #547](https://github.com/surrealdb/surrealkv/issues/547) is
    fixed: closing can hang after two writes collide.
  - **There is no way back.** The files are converted at the first opening, and an older Sovra
    refuses them. Sovra has to copy the folder first and only then allow it with
    `Config::datastore_option("experimental_upgrade_from_3x", true)`.
  - **Still to do:** set the sizes of the write buffer, the block cache and the vector cache
    (562 MB held at the defaults, about 190 MB with limits); decide on the value log, which
    made saves about a third slower; rebuild the indexes once, about 30 seconds for 52,000
    records; show what is happening meanwhile; put a time limit on closing; remove the
    engine's own `_surrealkv_v0_backup` folder; and look at
    `runs_that_write_side_by_side_share_the_writing_of_the_file`, which fails there.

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

- **Say what to do for each kind of failure.** When a reply ends early, the chat says the same plain
  sentence for almost every failure, with the message of the AI’s service after it. A refused key, too
  little credit and a lost OpenRouter connection have words of their own. The kind of failure is known
  where the call is made and lost on the way: it has to go through `Event::AgentError` into the saved
  message, so that the chat can offer the right next step and fold the technical message away.
  [Models](models.md#if-your-internet-drops-during-a-reply).
- **Try again on a reply that was stopped or failed.** The chat says what happened and keeps
  the message, and the person has to write or copy it again. A button on that reply would
  send the same message once more. It has to say first when steps of the reply were already
  done, because they would be done twice.

## Workflows

Workflows are shipped on `main` (see [Workflows](workflows.md),
[Workflow internals](workflow-internals.md), and the
[security assessment](security-assessment.md#workflows)): the pure engine,
journal store and driver, built-in actions (including AI answer and yes/no
steps), connected-app steps, chat building tools, the Workflows page and pane,
trial runs, set-time starts, `/<workflow>` shortcuts, local encryption support,
and desktop-side phone messages. What follows is what remains open.

- **Three things about a new workflow are answered only on the computer.** The yes to what a test run would really do is given there: an `ask` on `try` in the [messages](remote-control.md#workflows-by-message) would let a phone show that and give the yes itself. So is the yes to what is new when it is too long for one question on a phone. And a phone is not told that **Carry on** is offered when the helper was cut off before a workflow was finished.
- **An AI that cannot use tools does not say that it cannot build a workflow.** With such an AI, `/workflows` says to choose another one, but a task described in an ordinary message gets an answer without a workflow and without the reason. The ability is known before the message is sent: `ModelInfo::supports("tools")`, from which `can_build_workflows` in `sovra-adk/src/workflows.rs` follows.
- **A person is asked once about words they typed over the helper's.** The step editor saves a box when the person leaves it, so words typed in place of the helper's count as the helper's text with a change in it (`note_words_typed` in `workflow_desk/own_words.rs`). The window should mark that one edit with "the box was emptied first"; two edits would take two presses of **Undo**.
- **More triggers and step kinds.** Today `When` supports only manual (**By hand**) and clock (**At a time**) starts, and `Step` supports `Do`, `AskMeFirst`, `If`, `Wait`, and `Stop`. Still to come: event triggers (message, file, email), `Ask a helper`, `Decide`, `Team`, `Code`, `For each`, parallel steps, and running another workflow. Any step that lets a model cause an effect waits for the shared effect gate and automated attack suite.
- **Approvals tied to the exact action, and stronger phone answers.** A "how careful" dial on each step setting how strong the approval must be, hardware-key signatures from the paired phone after fingerprint or face, and an optional second-person approval.
- **A record others can check.** Run, step, approval and refusal events in the signed history that Groups use, with export.
- **Test cases, documentation, repair, and side-by-side runs.** **Test run** with saved test cases, a document written from the workflow, a written procedure as the starting point, **Fix this** as a repair a person reviews, and **Run alongside** for a changed version.
- **An always-on computer (hub mode).** Starting with the computer, a headless build managed from the desktop and paired phones, and one owning device per workflow.
- **Deploying to a server.** A runner built and signed once, a separate signed bundle per workflow, a secret store that works without a keychain, then a Linux service, a one-file export for Linux, a container image, cluster files and an offline package. Depends on signed releases resuming and someone holding the signing keys.
- **Home devices.** A local Home Assistant connection for device events and actions, four device classes, one rule for locks, doors and alarms, then MQTT.
- **Company and regulation controls.** Extending signed organisation rules to workflows, a second person to turn a workflow on, retention, an evidence pack, privacy placeholders, an offline switch, a component list, signed offline updates, and regulation documents mapped to controls and tests.
- **Extension.** Steps from plugins, code steps in the sealed box, workflows offered as local tools, and a start from a web request (off by default).
- **Phone apps and open checks.** Native Workflows screens in the Android and iPhone apps still need end-to-end verification (iOS cannot be built or run on Linux). Also open: real power-cut durability testing (beyond process-kill crash tests), usability testing with people who do not program, signing with the phone's hardware key, and measuring a hub build.

## Screen readers

- **Messages that appear on their own are not announced on every page.** A screen reader says what the keyboard lands on. A warning or confirmation that appears elsewhere on a page is spoken only when it is marked as one to announce (`design::announced`). Projects, Security settings, Workflows, Code, Unlock, Training, System notices, Unsent messages, Login, and Shell mark theirs; the remaining pages still need the same mark, chosen so that text that changes often does not chatter.

## Keyboard

- **Tab does not bring what it reaches into view on every page.** Tab moves to every control, also to one that is scrolled out of sight. The Workflows page, its pane with the step editor, the list behind the bell and the conversation follow the Tab key. In a conversation, Tab goes through the messages that are on screen, so older ones need scrolling first, and some cards in a reply, such as the one for a saved artifact, do not ask to be shown yet. The other pages and panes that scroll still stay where they are, so the person cannot see what has the keyboard. Each needs the same helper ([Styling](styling.md)).
- **A second press can reach the next row.** In a list where a button removes its own row, the next row can take its place and its button. Questions and notifications have buttons of their own, so one press does one thing there. Lists on other pages have not been checked.

## Install and phones

- **Notifications on a closed phone.** Phones read the bell's list while connected; nothing wakes a closed phone app, since that would route news through Apple's or another push server. [Notifications and updates](notifications.md).
- **Store releases of the phone apps.** Publish the Android and iOS apps and their [public install records](remote-control.md#publish-an-installable-release). The Connections handoff becomes available when each record is published.
