- **Work that can't go into the project yet says why, and what to do.** When two
  agents in their own copies changed the same lines, the agent's card names the files
  and the other agent, and **Ask agent 2 to fit its work to the project** sends it a
  request written by Sovra; once it is done, **Bring into project** is offered again.
  Unsaved changes in the project folder that are in the way are named, and **Save
  these changes…** saves exactly those files after asking. A bring-in that stops part
  way is undone at once, and one Sovra was closed during is undone next time, and the
  card says so. Files the project keeps only on this computer are never replaced by an
  agent's work, files you staged are named when they are in the way, only the agent
  that made a clashing change is named, and Git's own messages stay in the log. See
  [When work can't go in yet](docs/coding-agents.md#when-work-cant-go-in-yet).
- **Update an agent's copy from the project.** Once other work is in the project, the
  agents still in their own copies offer **Update this copy from the project**, so one
  agent sees what another finished. Both are skills: `/bring-in 2` and `/update-copy 2`.
- **A phone can send a waiting message now.** Each agent on a phone says how many
  messages wait for it and how many are held, shows the next one in full, and can send
  exactly that message at once ([Remote control](docs/remote-control.md#coding-agents)).
- **Plainer words.** The Code list's search box is **Find an agent or project**;
  **Remove its own copy…** replaces **Remove worktree…** and says what it keeps; and
  the message when Sovra holds as many agents as it can says that nothing was lost.

### Fixed

- Code: a command an agent runs in a folder that does not exist now says so, and tells the agent to leave the folder empty to run in its own working folder, instead of failing with "Could not start zsh: No such file or directory".
