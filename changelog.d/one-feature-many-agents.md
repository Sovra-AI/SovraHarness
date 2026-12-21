- **Several coding agents can share one overall goal.** New agent has an optional
  **Overall goal** box that stays filled while you press **Start and add another**.
  An agent started under a goal is told it, with who else is working toward it,
  and keeps it after Sovra restarts. The Agents page and the list put each goal's
  agents under the goal as a heading; the agents that need you stay at the top of
  the list. See
  [One goal for several agents](docs/coding-agents.md#one-goal-for-several-agents).
- **One message can go to several agents at once.** **Message several agents…** on
  the Agents page, Ctrl+Shift+B (Cmd+Shift+B on a Mac), or `/tell-agents` and its
  Skills card opens a list of the project's agents with a tick box each, under
  their goals. Nobody is ticked for you: **Everyone on this goal** and **Everyone
  working in this project** tick a group in one press, and **Send to 3 agents**
  says how many get it. Every row says what happens to that agent: it reads the
  message now, reads it when its step ends, gets it as its next request once it
  has finished what it is doing (Claude, Codex, Grok and OpenCode), or is started
  again. A ticked agent that does not ask before changing files says so beside it.
  A line above **Send** says how many agents that are not working would start,
  that this uses their AI service and may cost money, and how many read it only
  later. Only plain words are sent: a `/` or `!` command is refused with the
  reason. What is typed in each agent's own box stays there. Afterwards the panel
  says who got it. Each agent's own asking mode still decides what it may do.
- **An agent's pane says which files it is changing right now**, and names the
  other agent when one is changing the same file in the same folder.
- **Sovra's own helper no longer overwrites a file another agent is changing.**
  In a shared folder the change is refused and the helper is told who has the
  file. A command the helper runs is not checked. Claude, Codex, Grok and OpenCode can only be warned, because they write
  their files themselves.
- **Agents remember each other after a restart.** Work in an agent's own copy that
  is not in the project yet is looked up when Sovra starts, so the other agents are
  still told about it and the "also changed" warning stays.
- **Sovra's own helper is told during a long request when another agent starts**
  on its project. Other helpers learn of it with their next request.
- **Phones get each agent's overall goal and how many files it is changing now**
  in the agents answer (`feature`, `changing_now`). Older apps ignore both.
