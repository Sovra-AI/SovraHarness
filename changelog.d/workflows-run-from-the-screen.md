- **One button: Run.** It runs exactly what you see, and is **Stop** while it runs. You do not
  have to test a workflow first. The first time, Sovra asks once, in short sentences, about
  what is new: the files it reads or changes, the apps it uses, and what it gives to your AI.
  After that Run asks again only about what is new. Other words that leave Sovra are, and so is
  a step that is done in more cases than before. See
  [Press Run](docs/workflows.md#press-run).
- **You see each step as it goes.** The card at work is marked, and a finished card shows what
  it gave as a sentence or a table, never as raw data.
- **A question can go two ways, or be answered in words.** Say yes and the workflow goes one
  way, no and it goes another. Or write your answer. The question stands in the chat and
  behind the bell. Before something that cannot be undone, it says exactly what a yes lets
  Sovra do. When your answer is given to an app, it says which one. A yes can be pressed once
  all of the question was on the screen. No can always be pressed. See
  [Answer a question](docs/workflows.md#answer-a-question).
- **A test run changes nothing.** It shows what each step would do. It does read the files, ask
  your AI and look things up in the apps where you allow that, so it first asks you about what
  of that is new. See [Test run](docs/workflows.md#test-run).
- **Past runs lists every run**, with who started it, how long it took and how it ended. Press
  one to see it on the picture. Times when it did not run are listed with the reason.
- **Stop everything** on the Workflows page stops every run at once, and nothing starts until
  you press **Let workflows run again**.
- **When Sovra cannot tell whether a step was done, it asks you to look first.** This can
  happen when Sovra or the computer stops in the middle of a step. Sovra does not repeat a
  step that may already have happened without asking you.
- **Closing Sovra says what stops and what goes on later.** The question lists what quitting
  stops, and apart from it what goes on when Sovra is opened again, such as a workflow that
  waits for you. The button is **Quit Sovra**. `sovra --stop-agents` says the same.
