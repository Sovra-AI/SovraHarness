- **Coding agents are saved while they work.** If Sovra or the computer stops in the
  middle of a request, the request, the steps that can change something, the messages
  you had queued and the reply up to the last save are there when you open Sovra again.
  Each step says what is known: one that had begun may or may not have finished, and one
  still waiting for your OK did not run. Nothing starts by itself.
- **Nothing repeats unasked after Sovra stops in the middle of a request.** The agent's
  next request, however it is sent, is told what it was doing and which steps may
  already have happened. When a step may already have happened, every change in it asks
  first, even ones saved with **Always allow**. Claude, Codex, Grok and OpenCode are put
  in their asking mode, or the request is not sent; Claude and OpenCode are not sent it
  either while their own settings allow a step without asking. Sovra says when one of
  them could not reopen its conversation.
- **Programs left going are named (Linux).** Sovra marks what it starts for an agent,
  finds what a run that ended suddenly left going, and tells the agent. It never stops
  them by itself.
