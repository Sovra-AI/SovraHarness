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

From the [workflows implementation plan](superpowers/plans/2026-12-24-workflows-implementation-plan.md)
of 2026-12-24, which sets the order of work in ten waves (0 to 9) and
records the owner's decisions. The longer reasoning is in the
[agentic workflows plan](superpowers/plans/2026-12-23-agentic-workflows-plan.md).
Its [research](superpowers/plans/2026-12-23-agentic-workflows-research.md)
marks what was checked and what was not, and an
[attack review](superpowers/plans/2026-12-24-workflow-attack-review.md) tests
its safety rules on paper. None of it is on `main`. Sovra has no workflow
engine: a [schedule](schedules.md) runs one action, nothing resumes by itself
after a restart, and a question to a person is lost when Sovra closes.

- **In progress.** On `feat/workflows`, the shared branch where pieces collect before each wave lands on `main`: the reviewed engine with its store and driver, the built-in actions carried out for real, saved workflows, both rounds of security fixes, the helper's chat tools, and the screens for building a workflow by hand, trying it, turning it on, running it, seeing its runs and answering its questions. A workflow that is on starts at its set time, and when its name is sent in chat. In progress on branches of their own: messages for the phones, with the plan card and its **Build it** (`feat/workflows-phone-wire`); and native Workflows screens in both phone apps, as draft pull requests. The Android ones were never checked against a real desktop, and the iPhone ones cannot be built or run on this computer. Open security findings are in the [security assessment](security-assessment.md#workflows) and are fixed before anything reaches `main`.
- **Owner decisions.** Twelve are made: the name Workflows; a tree of steps with room for joins later; no formulas; the journal in the current database; built-in rules first; workflows as separate signed files with a one-file export for Linux; strong answers from the paired phone, not a passkey; chat apps notify and never approve; a flow picture that is drawn automatically and can be dragged; everything built in waves; a shared branch, then `main`; and the iPhone side written now and checked on a Mac later. Six are still the owner's: the uncommitted regulations work, who holds the signing keys, a Mac session for the iPhone branch, whether to upgrade the database to its next major version, whether a workflow may ever act alone on a lock or alarm, and the first company the regulated work is shaped around.
- **Wave 0: done.** The move of My AIs into Models is on `main` as source version 0.65.0, and the core was reviewed and fixed.
- **Wave 1: the contract.** The pure core and every shared type, so the other pieces can be built against it.
- **Wave 2: a workflow that survives a restart.** A person builds by chatting: Sovra shows a short plan first, then builds through small checked edits. A large Workflow panel beside the chat shows **Flow** (a picture drawn automatically, which can be dragged), **Steps** and **Runs**. **Try it** is labelled "simulated", and only a person can **Turn on**. A typed, versioned tree of steps with a journal, started by hand or at a time, with questions that wait across restarts and reach the chat, the bell and paired phones. One event starts at most one run. Each workflow that is on is a skill. Android and iPhone get native screens; the iPhone side cannot be built or run on this computer.
- **Two things about a new workflow are answered only on the computer.** When Sovra's helper chose a folder that a try reads, the first try has to be started there: an `ask` on `try` in the [messages](remote-control.md#workflows-by-message) would let a phone name the folders and give the yes itself. And a phone is not told that **Carry on** is offered when the helper was cut off before a workflow was finished.
- **An AI that cannot use tools says nothing about plans.** With such an AI, `/workflows` says to choose another one, but a task described in an ordinary message gets an answer without a plan and without the reason. The ability is known before the message is sent: `ModelInfo::supports("tools")`, from which `can_build_workflows` in `sovra-adk/src/workflows.rs` follows.
- **A person is asked once about words they typed over the helper's.** The step editor saves a box when the person leaves it, so words typed in place of the helper's count as the helper's text with a change in it (`note_words_typed` in `workflow_desk/own_words.rs`). The window should mark that one edit with "the box was emptied first"; two edits would take two presses of **Undo**.
- **Wave 3: one gate for every effect, and helpers.** A class for each call (reads, repeat-safe, can be undone, final), per-step tools, labels for outside and private data that stay with saved work, a floor that no setting loosens, checked undo, and **Put it back**. **Ask a helper**, **Decide** and **Team** steps, tools from connected services, and starts from a message, a file or an email arrive with it. No step that lets a model cause an effect ships before this gate with the fifteen rules from the attack review, and the twenty attacks become a suite that is run. The same gate then covers chat, where tools from connected services run today with no approval card.
- **Approvals tied to the exact action.** The approval covers the arguments, file contents and recipients and is checked again at the action. A "how careful" dial on each step sets how strong the answer must be. The strongest answers are signed by the paired phone's hardware key after fingerprint or face, and can need a second person. A signature with a meaning comes in wave 8.
- **A record others can check.** Run, step, approval and refusal events in the signed history that Groups use, with export. The implementation plan does not name its wave.
- **Wave 4: try it, document it, fix it.** **Try it** with test cases, a document written from the workflow, a written procedure as the starting point, **Fix this** as a repair a person reviews, and **Run alongside** for a changed version.
- **Wave 5: an always-on computer.** Starting with the computer, a second build with no interface managed from the desktop and paired phones, and one owning device per workflow. Nine pieces that live in the interface today have to move first. The wave starts by measuring a hub build.
- **Wave 6: deploying to a server.** A runner built and signed once, a separate signed bundle per workflow, a secret store that works without a keychain, then a Linux service, a one-file export for Linux, a container image, cluster files and an offline package. It depends on signed releases resuming and on someone holding the signing keys.
- **Wave 7: home devices.** A local Home Assistant connection for device events and actions, four device classes, one rule for locks, doors and alarms, then MQTT.
- **Wave 8: company controls.** The signed rules file extended to workflows, a second person to turn a workflow on, retention, an evidence pack, privacy placeholders, an offline switch, store encryption, a component list and signed offline updates. Organisation rules with signing and a second signature exist as uncommitted work in another checkout and are not in `main`.
- **Wave 8: regulation documents as controls.** Clauses with anchors, obligations a model proposes and a named person ratifies, a test per control, coverage, and an out-of-date mark when the regulation changes.
- **Wave 9: extension.** Steps from plugins, code steps in the sealed box, workflows offered as local tools, and a start from a web request, which is off by default.
- **Checks still open.** A crash test killed the process 500 times in the middle of commits and found all 14,445 acknowledged commits afterwards; whether a committed journal entry survives a real power cut is not tested. Also open: whether people who do not program can build a workflow, the iPhone screens on a Mac, signing with the phone's hardware key, and what a hub build weighs and runs on.

## Screen readers

- **Messages that appear on their own are read out only in Projects.** A screen reader says what the keyboard lands on. A warning or confirmation that appears elsewhere on a page is spoken only when it is marked as one to announce. Projects marks its messages (`design::announced`). The messages on the other pages are shown but not spoken, and each needs the same mark, chosen so that text that changes often does not chatter.

## Keyboard

- **Tab does not bring what it reaches into view on every page.** Tab moves to every control, also to one that is scrolled out of sight. The Workflows page, its pane with the step editor, the list behind the bell and the conversation follow the Tab key. In a conversation, Tab goes through the messages that are on screen, so older ones need scrolling first, and some cards in a reply, such as the one for a saved artifact, do not ask to be shown yet. The other pages and panes that scroll still stay where they are, so the person cannot see what has the keyboard. Each needs the same helper ([Styling](styling.md)).
- **A second press can reach the next row.** In a list where a button removes its own row, the next row can take its place and its button. Questions and notifications have buttons of their own, so one press does one thing there. Lists on other pages have not been checked.

## Install and phones

- **Notifications on a closed phone.** Phones read the bell's list while connected; nothing wakes a closed phone app, since that would route news through Apple's or another push server. [Notifications and updates](notifications.md).
- **Store releases of the phone apps.** Publish the Android and iOS apps and their [public install records](remote-control.md#publish-an-installable-release). The Connections handoff becomes available when each record is published.
