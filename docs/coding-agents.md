# Many coding agents at once

Code is one place to run as many coding agents as you like. Each can be a
different program (Claude, Codex, Grok, OpenCode or Sovra's own helper), in the
same project or in different ones. This guide says how it works for the person
using it, then records the plan behind it: what was wrong, what was researched,
what was decided and what is still open. The rest of the Code tab is in
[Code tab](code-tab.md).

## Using it

1. **New agent** (⌘⇧N, or Ctrl+Shift+N). Say what it should do, pick who does the
   work, and press **Start**. The project and how much the agent asks first are filled
   in from the last agent in that project. **Start and add another** keeps the page
   open for the next one. `/new-agent fix the login page` does the same from chat.
   With no project yet, the same page asks for its folder.
2. **Its own copy.** When another agent is already busy in that project, the switch
   **Give it its own copy of the project** turns itself on. The agent then works in a
   separate folder on its own branch (a Git worktree), so two agents never write
   over each other. A project that is not in Git has no copies; the page says so if
   you try.
3. **Agents** (⌘⇧A, or Ctrl+Shift+A, or `/coding-agents`) shows a card for each one
   under **Needs you**, **Couldn't finish**, **Finished**, **Working** and
   **Earlier**. The list at the left has the same groups. **Allow**, **Decline** and
   the answers to a question are on the card, so you need not open the agent.
4. **Notifications.** The bell, the computer's own notification and a connected
   phone say when an agent needs your OK, has a question, finished or got stuck.
   Clicking one opens that agent. Looking at an agent clears its news.
5. **Bring into project.** Offered each time an agent in its own copy finishes, on
   its card and under its conversation, this adds its changes to the project. If it
   changed nothing, Sovra says there is nothing new to bring in and stops offering it. Uncommitted work is committed first. If the changes do not fit
   together, the project is left exactly as it was and Sovra says why. Sovra also
   refuses, and changes nothing, when the project has a merge of your own that isn't
   finished, or when the copy still has files in conflict. The reason is shown beside
   the button, on the card and under the conversation. Own copies need Git 2.38 or newer. A card warns
   early when two agents changed the same file.

The two shortcuts work anywhere in Code, including straight after Code opens and
after a panel such as **Terminal** is closed.

### Agents can talk to each other

An agent can list the other agents in its project and send one a short message,
for example "I renamed `login()` to `sign_in()`". It works between different
programs. The receiver sees who wrote, in words that say it is **not** you and
**not** permission. What keeps it safe:

- The sender is known from a secret each agent's own connection holds, never from
  what the message claims.
- Messages stay inside one project. An agent you stopped cannot be woken by another.
- When an agent that must ask first writes to one that may act freely, the message
  is held above that agent's message box until you press **Send now**. Otherwise a
  careful agent could get things done through a free one.
- Between two of your own requests an agent may send 12 messages and wake others 6
  times. Two agents cannot keep each other busy all night.

### The message box

Drag its top edge, or focus the edge and press the arrow keys. Double-click the
edge (or press Home) to let it follow its text again. The size is kept for every
agent and the next time Sovra opens.

### On a phone

A paired phone reads the same list and can answer, message, stop, open or start an
agent. It can choose any folder of the computer, like in a file explorer, to open a
project or to start a new one there. An agent started from a phone always begins in
**Ask first** mode, and there is no "always allow". What arrives while the app is
closed depends on the phone; see [Notifications](notifications.md#phones).

## The plan

### What was wrong

- One session at a time was on screen. With five running, finding the one waiting
  for you meant opening each.
- Nothing left the Code tab: a step waiting for approval did not reach the bell, the
  computer's notifications or a phone.
- Starting a parallel agent took six steps: open a session, More, Git, New worktree,
  name it, choose who does the coding.
- On a wide window an empty file editor held the middle and the conversation was
  squeezed into a side column.
- **More** was one long strip that pushed the conversation down.
- The message box could not be resized.

### What was researched

| Finding | Source | What Sovra does |
| --- | --- | --- |
| The Agent Client Protocol (ACP) connects an editor to **one** agent. Its documentation sends agent-to-agent traffic elsewhere, and its subagents live inside one program. | [Related protocols](https://agentclientprotocol.com/get-started/related-protocols), [subagents](https://agentclientprotocol.com/protocol/v1/subagents) | Sovra is the client of every agent and passes messages between them. |
| ACP lets the client hand each agent MCP servers when a session starts; HTTP ones only if the agent says it supports them. | [Session setup](https://agentclientprotocol.com/protocol/v1/session-setup) | Each agent gets a private local MCP server with `list_agents` and `message_agent`. |
| ACP v1 has no second prompt during a turn; v2 (preview) does. Zed queues by default. | [v2 prompt lifecycle](https://agentclientprotocol.com/protocol/v2/prompt-lifecycle), [Zed](https://zed.dev/docs/ai/agent-panel) | A message from another agent waits until the busy agent's turn ends, for every program. It is never slipped into the turn, where the model would read it as coming from you. |
| A2A is made for agents on different servers. | [A2A](https://a2a-protocol.org/) | Not used inside one computer. |
| A message between agents must not count as the person's word, and its sender must be proven. | [OWASP agentic threats](https://genai.owasp.org/) | Sender from the connection's secret, plain labelling, message limits, holding. |
| Tools for many agents sort by what the person must do, not by age. | Survey of Claude Code, Codex, Cursor, Conductor and similar tools | The five groups above, with "couldn't finish" apart from "finished". |

### What was decided

- **One card, read by everyone.** `sovra-core/src/code/board.rs` folds the events Code
  already sends into one card per agent. The page, the bell, phones and
  `list_agents` read it, so they cannot disagree.
- **Sorted by what you have to do.** Waiting agents come first, the longest wait on
  top. "Finished" stays until you have looked.
- **The conversation is the main pane.** A file opens beside it when you open one.
  The list of agents yields first when room is short. **More** stands beside the
  conversation on a wide window.
- **Copies by default only when they help.** One agent alone works in the project
  itself, so a beginner never meets a branch.
- **A copy comes back by a button, one at a time**, and never half-merged.

- **Phones read the same card and the same notifications.** They ask the computer
  every few seconds over the paired connection, then use Android's or iOS's own
  notifications. Nothing goes through another company's server.

### What has been checked

| Part | Checked (2026-12-17) | Still to check |
| --- | --- | --- |
| Computer | All automated tests. By hand with Claude, Codex and Grok running together: allowing from the list, an agent in its own copy, one agent messaging another, bringing a copy in, opening an agent from the bell. | OpenCode in this layout by hand |
| Android | Unit tests. By hand on an Android 15 emulator paired with a computer: turning notifications on, a notification with the app closed and with it open on another page, opening the agent from it, the "needs you" card, **Allow**, opening a project and making a new one in a chosen folder, starting an agent there, reconnecting after Sovra restarted. | A physical phone |
| iPhone | Shared code and its tests with a Swift compiler on Linux. Screens only against stand-ins for Apple's frameworks. | Everything below |

To finish the iPhone check, on a Mac with Xcode and a paired iPhone:

1. Build the app and run all its tests.
2. Open **Code → Agents**. Allow a step, answer a question and start an agent.
3. Turn notifications on. With the app open on another page, let an agent finish: a
   notification appears, and tapping it opens that agent.
4. Leave the app and note when, if at all, a waiting agent is announced.

### Where it lives

| Part | File |
| --- | --- |
| The board | `crates/sovra-core/src/code/board.rs` |
| Rules for agents talking | `crates/sovra-core/src/code/agent_talk.rs` |
| Starting, delivering, bringing in | `crates/sovra-runtime/src/code/agents.rs`, `code/git.rs` |
| The local MCP server | `crates/sovra-runtime/src/code/knowledge.rs` |
| Notifications | `crates/sovra-core/src/notifications.rs` |
| What a phone may read and do | `crates/sovra-core/src/remote_control/agents.rs` |
| The page, the list, New agent, the box edge | `crates/sovra-ui/src/code_view/{agents,new_agent,box_size}.rs` |

### Limits and open work

- A new copy has only what is in Git. Ignored files such as `.env` and installed
  packages are not copied, so an agent may have to install them again. Two copies
  that start the same server may want the same port.
- Copies use disk space until they are removed under **More → Git**.
- An iPhone hears nothing while Sovra's app is closed. That would need a push service
  with Apple and Google accounts and a server to run; Sovra has none by choice. What
  needs you is shown as soon as the phone app is opened.
