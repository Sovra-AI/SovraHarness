# Session Goals

See the main goals your coding session has worked on, where each stands, and what
is left. The same skill works in **Claude Code**, **Codex**, and **Grok/Agent**.
It uses the conversation you invoke it in. It does not scan other sessions or
upload their transcripts, start a background monitor, or resume unfinished work.

For example, ask: **“What have we worked on in this session, and what is left?”**

| Goal | Status | Evidence / result | What is left |
| --- | --- | --- | --- |
| Merge the login change | Done | PR merged; required checks passed | Nothing within this goal |
| Verify native sign-in | Blocked | App could not be launched because disk space was low | Free space, then test the actual sign-in flow |

The report separates a completion claim from evidence. It preserves paused,
cancelled, blocked, and uncertain goals rather than guessing that every finished
reply means the work is done. Missing or compacted history is disclosed.

## Install

These commands use the published `main` branch. The plugin has no hooks, servers,
dependencies, API keys, or executable scripts.

### Claude Code

```sh
claude plugin marketplace add Sovra-AI/SovraHarness
claude plugin install session-goals@sovra-harness
```

Invoke **`/session-goals:session-goals`**, or select **Session Goals** from the
skills menu. Claude namespaces plugin commands by their plugin name.

### Codex

```sh
codex plugin marketplace add Sovra-AI/SovraHarness --ref main
codex plugin add session-goals@sovra-harness
```

Invoke **`$session-goals`**, or select **Session Goals** in the skill picker.

### Grok / Agent

```sh
grok plugin install 'Sovra-AI/SovraHarness@main#plugins/session-goals'
```

Review the instructions-only plugin and accept the installation. Invoke
**`/session-goals`** from the skills menu. Grok also supports Claude plugin
marketplaces. The Agents Window supports the same skill format through
`~/.agents/skills/session-goals/`; copy the bundled `skills/session-goals/` there
if that surface does not load your Terminal UI plugins.

After installing, reload skills or start a new session in a client that caches
its skill list. Resume the original conversation before asking for its goals;
a new empty conversation has no work history to summarize.

## Scope

This is a plugin for coding tools, not a new native Sovra screen or an automatic
cross-session dashboard. Its skill is the discoverable entry point; it does not
add a built-in Sovra catalogue action. An explicitly supplied transcript or an
available read-only history tool can provide another session, but the plugin
does not bundle a history connector. It never substitutes the newest file for
the current session.

## Validate

From the repository root:

```sh
claude plugin validate plugins/session-goals
grok plugin validate plugins/session-goals
```

The repository's normal `cargo xtask ci` checks still apply to changes landed here.
Manifest validation checks loading, not the accuracy of a model-generated report.

## Compatibility sources

Checked against the vendor documentation on 2026-12-13:

- [Claude plugin structure and namespaced skills](https://code.claude.com/docs/en/plugins/create)
- [Codex plugin packages and marketplace entries](https://developers.openai.com/plugins/build/plugins)
- [Grok Terminal UI skills and plugins](https://docs.grok.com/build/features/skills-plugins-marketplaces)
- [Grok Agents Window skill discovery](https://docs.grok.com/build/agents-window/skills)

The current-conversation workflow avoids depending on undocumented transcript
schemas. No private reasoning or raw tool logs belong in the report.
