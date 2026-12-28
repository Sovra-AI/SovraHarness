- **Building a workflow works with an AI on your own computer.** A smaller AI writes the steps
  in a short form that reads like plain words, and Sovra checks every one. Small slips, such as
  a bracket in the wrong place, are read as what they mean where only one reading is possible.
  With such an AI, say what you want and do not ask for it: "Start at ten", not "Can it start
  at ten?" See [By writing](docs/workflows.md#by-writing) and
  [the easy form](docs/workflow-internals.md#the-easy-form).
- **A step the helper forgets is not lost.** When it leaves out one of your steps, Sovra changes
  nothing at first and asks it once whether you want that. It has to ask you before it adds a
  step your workflow has already.
- **A change is made, and not only said to be made.** When a reply says that something was
  changed and nothing was, Sovra asks the AI once more.
