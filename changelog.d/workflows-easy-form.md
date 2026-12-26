- **Building a workflow works with an AI on your own computer.** After **Build it**, Sovra
  makes the draft itself and hands Sovra's helper the plan, the draft and a short guide, so
  the helper can fill it in one go. It writes steps in a short form that reads like the
  plan. Before, a smaller AI had to write the form Sovra saves, was refused again and again,
  and gave up. Sovra checks every step as before, and only you turn a workflow on. See
  [Workflow internals](docs/workflow-internals.md#the-easy-form).
- **"This workflow" is the one you have open.** Write in the chat beside a workflow, and
  Sovra's helper knows which one you mean and what is in it.
- **A typed yes is answered at once.** When a plan waits and you write "yes, build it",
  Sovra tells you to press **Build it** and shows you the card. It no longer sends that to
  the AI, and it still starts nothing.
- **A step the helper puts right is not shown as a mistake.** While Sovra's helper is still
  at work, a change that Sovra turned down is not in red. It is only when nothing put it
  right by the end of the reply.
