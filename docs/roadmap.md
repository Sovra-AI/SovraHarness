# Roadmap

This is the only list of work that is still open. It has no delivery dates.
Guides describe what this checkout does today. When a guide finds a gap, it
states that limit and this page is the place that records the work.

Shipped behavior stays in the [changelog](../CHANGELOG.md) and the guide for
that feature. A **Limits** section is current behavior. It is copied here only
when a guide says the piece is not built, not on the screen, not measured, or
not emitted.

The [latest desktop release](https://github.com/Sovra-AI/SovraHarness/releases/latest) has the installers for macOS, Windows and Linux.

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

### Local Supabase and Advanced sign-in

The local Docker startup and sign-in control passed. Evidence and branch history
are in the [handoff](local-supabase-handoff.md); these are the remaining items.

- **Finish integration verification.** Check the full gate and installer run for
  PR #94 revision `f8b4332`, resolve any failures, then finish review and main
  integration. Earlier green runs do not prove this latest revision passed.
  Prepare publication through the normal release process after integration.
- **Verify local startup on Windows and Linux.** Repeat the actual plugin button
  journey from stopped Docker through a healthy local stack and connected MCP
  tools. Installer startup checks and Linux authentication against a manually
  provisioned local stack do not establish one-click Docker startup on these OSes.
- **Verify external accounts and signed distribution.** Complete Google consent
  with a test account and live Entra/Firebase journeys with applicable recovery
  and MFA. Developer ID signing and notarization still need real credentials.
  These are broader Advanced sign-in/distribution checks, separate from the
  passing local Supabase control. Phone MFA, CAPTCHA and passkeys need their
  provider-specific flows; unsupported verification must not grant a session.
- **Build the follow-on enterprise statistics plugin.** The local Supabase
  foundation is ready for development; an enterprise statistics plugin is not
  delivered by this work. Define its events, tenant/access model, retention and
  reports, then implement its schema, plugin controls and end-to-end tests.
  Use the local plugin-managed system as the default development control.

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

## Install and phones

- **Notifications on a closed phone.** Phones read the bell's list while connected; nothing wakes a closed phone app, since that would route news through Apple's or another push server. [Notifications and updates](notifications.md).
- **Store releases of the phone apps.** Pairing in this repository talks to the separate iOS and Android apps linked in [Phone access](remote-control.md), built from source. No store release is published. That work is in those repositories, not in this one.
