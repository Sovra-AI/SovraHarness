- **You can try a workflow before you turn it on.** **Try it** goes through the
  steps, reads what they read and asks what they ask, and changes nothing.
  **Simulated** stands over the workflow the whole time. Each step that would
  change something says **Would do**, with exactly what it would do, where each
  value would come from and what would put it back. At the end Sovra says
  whether the try worked, why not, and what it could not check. See
  [Workflows](docs/workflows.md#try-it).
- **You can run a workflow and watch it.** Once a workflow is on, **Run**
  starts it. The picture and the steps show each step as it goes, and **Stop**
  stays in reach while anything runs. A workflow with a set time has **Run
  now**.
- **A workflow asks you on a card that says what your answer does.** The card
  shows the question, exactly what a yes lets Sovra do with every folder in
  full, what cannot be undone, and by when to answer. **Yes** and **No** are
  one press each. When a question does not fit on screen, **Yes** waits until
  you have scrolled to its end, and **No** never waits. The card is in the
  workflow, in the workflow's chat and behind the bell. A step that did not
  work asks you there whether to try it again. After your answer one line says
  what you answered and what happens now.
- **Runs lists every run of a workflow.** The newest is first, tries are
  marked, and each says who started it, how long it took and how it ended.
  Press one to see it in the picture and the steps as it was. Starts that did
  not happen are listed with the reason as it was then, also one you pressed
  while a run was still going and one you stopped before it began.
- **The Workflows page says how each workflow is doing.** It shows when each
  last ran and how that ended, and which one is running or needs you. **Stop
  everything** stops every run at once. Sovra then says who stopped them and
  starts nothing until you press **Let workflows run again**. If Sovra can no
  longer read who stopped them, it says so, and **Let them run again anyway**
  lets them run all the same.
  In a small window with large text the words on those buttons go on to a
  second line instead of being cut off.
- **What keeps a workflow off is one press from being put right.** Each reason
  under the switch has a button to the step or the limit it is about, and the
  button that stands out is always what the workflow needs next. **Open its
  limits**, under a run that was not started, is as wide as its words.
- **Closing Sovra says what stops and what goes on later.** The question lists
  what quitting stops, and apart from it what goes on when Sovra is opened
  again, such as a workflow that waits for you. The button is **Quit Sovra**.
  `sovra --stop-agents` says the same.
- **A workflow on the Artifacts page reads as its steps.** It is shown in the
  sentences its own page uses, and **Open workflow** takes you there.
- **Before a workflow is deleted, Sovra says what goes with it.** The history of
  its runs is deleted too. The files, folders and notes they made stay, and so
  does its chat.
- **A long step can be closed from its end.** **Done** is beside **Remove this
  step**, and a question about unsaved text is brought into view.
- **A workflow can be built, tried, run and answered with the keyboard alone.**
  The workflow, its steps and its questions scroll to what the Tab key is on, in
  the smallest window and with the largest text. Pressing Enter twice on an
  answer never answers the next question.
- **When Sovra cannot tell whether a step was done, the question says to look
  first.** This can happen when Sovra or the computer stops in the middle of a
  step. The card says which answer is right if it was done.
