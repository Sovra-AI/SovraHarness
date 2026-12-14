# Maintaining documentation

Documentation describes behavior present in this checkout. Update the relevant
guide in the same pull request as a behavior change, and keep the README concise.
Record release history in [CHANGELOG.md](../CHANGELOG.md), not in dated appendices
to user guides. Open work has one list, the [roadmap](roadmap.md). A GitHub
issue is the detail for one item on that list, not a second list. A guide
states the current limit and links to the roadmap. It does not promise a
feature or a delivery date.

## Choose the right guide

Use the [documentation index](README.md) to find an existing home before adding a
page. Keep first-use instructions, task guides, technical reference, and design
explanations distinct. A task guide should state prerequisites, concrete steps,
what success looks like, and relevant failure cases. Link to implementation
explanations instead of putting them between the steps.

This structure follows [Diátaxis](https://diataxis.fr/start-here/). Contributor
entry points follow [GitHub's contribution-guideline guidance](https://docs.github.com/en/communities/setting-up-your-project-for-healthy-contributions/setting-guidelines-for-repository-contributors).

## Write from evidence

- Verify commands against xtask, manifests, scripts, or workflow files.
- Verify visible labels against the UI and behavior against runtime handlers and tests.
- Give exact environment names, defaults, storage locations, and restart requirements.
- Distinguish a library API from a feature wired into the desktop app.
- State relevant limitations without promising future features or delivery dates.
- Use plain language, descriptive headings, short paragraphs, and relative links.
- Keep examples synthetic. Never commit keys, personal logs, machine paths, or
  local MCP descriptors.
- Avoid copying version tables and limits across guides. Link to the owning
  reference or source where duplication would drift.
- Keep measured results with their test conditions; a synthetic test is not a
  product accuracy, performance, or security guarantee.

## Refresh the documentation set

Start with the user's task guide, then follow its links to setup, data,
network behavior and implementation reference. Check the documentation index
and Getting started so the same feature can be found from either entry point.
A training change, for example, may affect Training, Groups, Swarm internals,
Configuration and Network access as well as the opening README.

Audit all tracked Markdown for relative targets and heading links, including
examples and shipped skills. Correct demonstrated drift; do not rewrite a
correct guide merely to give every file a new modification date. Dated audits,
benchmarks and plans retain their original baseline and verification results.
Mark them as historical and link to current guides when their wording could
otherwise be read as current behavior. Never turn an old measurement into a
claim that the current build was tested.

## Verify a change

`cargo xtask check-docs` checks relative Markdown file targets in root documents
and recursively under `docs`, `.github`, `crates`, `tests`, `packaging`,
`examples`, `skills` and `xtask` (excluding build output and `node_modules`).
It also checks required architecture diagrams, the README logo and the
screenshot-led README word limits. It does not validate heading anchors or
external URLs. Check those when moving sections or changing links.

Run `cargo xtask check-docs` and `git diff --check` while editing. Before
submitting, all tests run locally through the harness built-in MCP server
(Development mode, `sovra --development-mcp`,
[Development MCP](development-mcp.md)). GitHub is not a fallback test path.
Review Markdown and Mermaid rendering: passing a source check does not prove a
diagram renders or an external service is reachable. Run documented commands
when feasible and report checks that require unavailable platforms, credentials,
or optional services.

For changes to app behavior, follow the native verification rules in
[AGENTS.md](../AGENTS.md). A documentation-only correction does not require
launching another app instance.
