### Added

- **Run many coding agents at once from one page.** Code now opens on **Agents**: every Claude, Codex, Grok, OpenCode and Sovra agent in one list, grouped by what needs you, what finished and what is still working. Allow a step or answer a question right in the list. `/code-agents` opens it.
- **New agent** asks one question, "What should it do?", and starts. When another agent is already busy in that project, the new one gets its own copy (a Git worktree and branch), so they never overwrite each other. **Bring into project** merges a finished copy back.
- Agents on the same project can see each other and send short messages, whichever program they run on. Messages are labelled as coming from another agent, never count as your approval, and are limited so agents cannot keep each other busy without you.
- Sovra notifies you when an agent needs your OK, has a question, finishes or gets stuck. Clicking the notification opens that agent.
- A paired phone can read the same list of agents and answer, message, stop or start them.

### Changed

- The message box in Code can be resized: drag its top edge, or focus the edge and use the arrow keys. Double-click it to go back to automatic.
- **More** opens beside the conversation instead of pushing it down, and is split into plain sections.
