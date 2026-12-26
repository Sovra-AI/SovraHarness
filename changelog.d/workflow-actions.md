- **Groundwork for what a workflow step can do.** The first few actions a workflow will be able to use are described and tested as library code: show a notification, say something in the workflow's chat, save a note, and list, read, copy and move files in folders you chose. All of them stay on this computer. Nothing is on screen yet and nothing runs them yet. See [Workflow internals](docs/workflow-internals.md#the-first-actions-and-the-port-that-runs-them).
- When Sovra is ended while a workflow copies or moves a large file, the part it
  had written no longer stays in your folder. Sovra clears it away when it
  starts again, when you press **Try again** and when you press **Leave it**,
  and says that the step was stopped while it was writing. If it cannot, it
  names the file and the folder.
- Two computers that copy or move the same file into one shared folder at the
  same moment no longer get in each other's way: neither clears away what the
  other is writing, and an original is removed only when the whole file has
  arrived.
- **A question about a step that went wrong says why.** When nobody knows whether
  a step was done, the question now gives the reason, for example that the file in
  the folder is not the one Sovra was copying. On a phone it also says to look
  first, and which answer is right if the step was done. When the file was gone as
  Sovra asked, it says that it looked again.
- **A step you said was done says that it was you.** After **It did happen: carry
  on**, the step and the run say who said so and from where, and that Sovra did
  not see it happen itself.
- A sentence about a step that is no longer in a workflow says "a step that was
  removed", and never shows the name Sovra keeps it under.
