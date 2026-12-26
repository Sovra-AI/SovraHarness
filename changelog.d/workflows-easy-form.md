- **Building a workflow works with an AI on your own computer.** After **Build it**, Sovra
  makes the draft itself and hands Sovra's helper the plan, the draft and a short guide, so
  the helper can fill it in one go. It writes steps in a short form that reads like the
  plan. Before, a smaller AI had to write the form Sovra saves, was refused again and again,
  and gave up. Sovra checks every step as before, and only you turn a workflow on. See
  [Workflow internals](docs/workflow-internals.md#the-easy-form).
- **See what your message is about.** With a workflow open beside the chat, **About** and its
  name stand over the message box. What you write changes that workflow and does nothing
  else. Take the mark off to ask about anything else.
- **The helper checks its work against the plan.** When a workflow has less in it than the
  plan you approved, Sovra's helper is asked to look again before it ends its reply.
- **A time you did not name is an assumption.** It stands under **What I assumed** on the
  plan, where you can take it out.
- **A typed yes is answered at once.** When a plan waits and you write "yes, build it",
  Sovra tells you to press **Build it** and shows you the card. It no longer sends that to
  the AI, and it still starts nothing.
- **A step the helper puts right is not shown as a mistake.** While Sovra's helper is still
  at work, a change that Sovra turned down is not in red. It is only when nothing put it
  right by the end of the reply.
- **No step twice without asking you.** When Sovra's helper wants to add a step that your workflow has already, with the same words and settings, it has to ask you in the chat first. When it writes the steps of a workflow again, Sovra sees which of them you have already, whatever it calls them.
- **A step the helper forgets is not lost.** When Sovra's helper changes something in your steps and leaves one out, Sovra changes nothing at first and tells it which one is missing. It is only taken out when the helper leaves it out again, and then the helper is told to say so.
- **A yes is asked for once.** After a yes-or-no question a smaller AI often asked again whether you said yes, and was refused. Sovra now understands that and puts the steps right after your yes. A no still ends the workflow.
- **A workflow is not lost over a bracket.** When a smaller AI writes every step right and only mixes up the brackets at the end, Sovra now reads what it wrote where there is one way to read it.
