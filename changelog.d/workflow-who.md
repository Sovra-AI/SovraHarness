- **A workflow's history can say which device you used.** When a workflow is
  started, stopped or answered from a paired phone, its history can keep that
  beside your name: "You stopped it, from Sam's phone." So does the history of a
  run that stopped because you turned its workflow off there. No phone can start,
  answer or stop a run yet. Histories kept before this read as they did.
- **Plainer words for how a workflow ended.** A workflow you stopped says "You
  stopped it." and one you refused says "You said no, so it ended." A test run
  that Sovra closed in the middle of says what happened and to try it again.
- **Sovra finds more passwords in a workflow.** A password written inside a
  sentence ("the password is …") now keeps a workflow from being turned on, and
  a change that writes one in is refused. Sovra cannot find every password, so
  never write one in.
- **File names that work on every computer.** A workflow can no longer give a
  file a name with `*`, `?`, `"`, `<`, `>` or `|` in it, and says why.
- **A workflow's words cannot pass for Sovra's.** A workflow that holds hidden
  characters, or a line break in words shown on one line, cannot be turned on.
  Whatever a file or a question says, **What this can do** shows each thing it
  says on one line, with a mark where a line break was.
- **A step that gets ahead of a question is pointed out.** When a change lets a
  step that changes something run before a question, a wait or a stop it used
  to come after, Sovra says so, as for any change that lets a workflow do more.
- **No promise to put things back.** The words for a workflow say "There is a
  way back, but Sovra cannot do it for you yet" where they said that a change
  can be put back.
- **A question about a step that went wrong says what the step was.** You see
  the action, the file and the folders before you choose **Try again**, each
  folder with the part it plays, and whether trying again may do it twice.
- **A file's name cannot pretend to be a folder.** A quotation mark inside a
  name is shown as a single one, so the name never seems to end early.
- **A stop holds even when Sovra cannot save it.** The run starts nothing more
  while Sovra is open, Sovra keeps trying to save the stop, and it says so. If
  Sovra closes before then, the run can go on at the next start.
