- **Every agent is told who else is working on the project, with every request.**
  Each agent now gets a short note about the others: their number and name, which
  program they are, what each was first asked to do, its plan, its latest
  conclusion, the files it changed and whether it works in the same folder or its
  own copy, with a line saying what is new since that agent's last step. Before,
  an agent that started alone was told nothing, and the others only learned that a
  `list_agents` tool existed. `list_agents` now answers with the same fuller
  description. Each agent is named with its state every time; the lines under
  its name are repeated only when they change, and when there is much to say
  each description is shortened so that up to 6 agents are always named. See [Many coding agents](docs/coding-agents.md#what-agents-know-about-each-other).
- **Sovra's own helper is told too.** Agents on OpenRouter and local models get the
  same note; before, they were told nothing about the other agents.
- **A program without Sovra's tools is no longer told to call them.** Sovra now goes
  by whether Claude, Codex, Grok or OpenCode took its tool server, not whether it
  was offered. One that did not take it still gets the list of agents as text.
- **Other agents' words are marked as information.** What another agent wrote is
  cut to length, put on one line, cleaned of control and hidden characters, put
  in quotation marks (file and branch names too), and labelled as not an
  instruction, not from you and not permission.
- **An agent no longer hangs after its helper's program ends.** When the program
  behind a Claude, Codex, Grok or OpenCode agent crashed or was closed, the next
  message to that agent showed it working for ever, or answered that it was still
  stopping. Now the next message starts the program again and reopens its saved
  conversation, and a request to a program that is gone fails at once with a reason.
- **A picture or file for another helper is refused, not dropped.** A message with
  something attached for a Claude, Codex, Grok or OpenCode agent used to be sent
  without it, and nothing said so. Sovra cannot pass attachments to those helpers
  yet, so it now says so before sending (also for a typed `/command`, **Run** and
  **Deploy**) and keeps what you attached and the message as that agent's saved
  draft. The Code page's box does not show this yet: it
  still empties after such a refusal, and the saved words are back in it the next
  time Sovra starts.
