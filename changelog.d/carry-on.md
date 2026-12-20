- **Carry on after Sovra stopped.** An agent that was working when Sovra quit, crashed
  or was ended shows a note when you open Sovra again: what it was asked, which steps
  may or may not have finished and which did not run. **Carry on** sends it back to
  work, checking its last steps first and, when a step may already have happened,
  asking before every change; **Leave it**
  keeps the conversation and stops the offer. **Carry on all** on the Agents page
  carries on the agents that stopped between steps, and `/carry-on` (or **Carry on
  interrupted work** on the Skills page) does the same from chat. On Linux, a program
  the earlier run left going is named, with **Stop it and carry on** and **Stop it**. See
  [Carry on after Sovra stopped](docs/coding-agents.md#carry-on-after-sovra-stopped).
- **The mark beside Code also counts interrupted agents.** After Sovra stopped
  unexpectedly, you see from any page that an agent is waiting for Carry on or Leave it.
