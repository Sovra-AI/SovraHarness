- **A copy a workflow makes is no wider open than its original.** Nobody else
  can read a file while a workflow is writing it, and a copy in another folder
  cannot be run as a program. When Sovra cannot set who may use the copy, it
  does not make it.
- **A workflow's notification says which workflow it is from.** Its title is now
  Sovra's, such as: From your workflow "Morning note". What the workflow wrote
  stands under it. One workflow keeps at most five notifications, so it cannot
  push out others.
- **A stop of every workflow can always be lifted.** When Sovra can no longer
  read what it kept of the stop, everything still stays stopped. Sovra now says
  so and asks once more, and a second press at this computer lets workflows run
  again. Runs that were stopped stay stopped.
- **Stop and then Run does both.** When you press **Run** while a run you
  stopped is still finishing its last step, the new run waits for it and then
  starts by itself. Before, it was skipped. It never starts while that step is
  still going, and pressing **Stop** again takes it away.
- **What a workflow says is always in quotes.** The question of a blank, the
  words beside a box to fill in, the name of someone who may answer, the name
  of a phone and the message of a stop now stand in quotes in every sentence
  about a workflow, so they cannot read as Sovra's own. The name of a file, a
  folder or a note stands in the same quotes when a step says why it did not
  work.
- **A workflow cannot use the folders that hold your passwords.** Folders of
  passwords and keys, browser profiles, folders whose programs start by
  themselves, the computer's own settings and the data of Sovra's other copies
  are now refused, when you pick one and again each time a step runs. So is your
  home folder as a whole: pick a folder inside it, such as Documents. A step
  that already uses such a folder stops there and asks you what to do.
- **A yes is for the file you were asked about.** When a workflow asks before it
  copies or moves a file, Sovra now looks at what is in the file as it asks, and
  says so, with the name of the folder, when there is no such file. If
  the file has changed by the time you answer, it is left alone and Sovra asks
  you what to do. The same holds for a file that would be replaced, so newer work
  is never lost to an older yes.
- **Moving a file to another disk never loses what you just wrote.** If the
  original is changed while a workflow is moving it, Sovra keeps both files, says
  so and asks you what to do. Before, the changed original could be removed.
- **Deleting a workflow deletes the history of its runs.** Before, everything a
  workflow's runs had read, asked and been told stayed in Sovra's data folder
  for ever. It now goes with the workflow, and a run that is still going is
  stopped first. The history of workflows you deleted earlier goes the next time
  Sovra starts. Files, notes and the workflow's chat stay.
- **The history of runs no longer grows without end.** Sovra keeps the last
  1,000 runs of each workflow. Beyond that the ones that started first are
  deleted, never a run that has not ended and never one of today.
- **What a step gives back has a plain name.** A step that used what an earlier
  one found could read "the made from step 1" or "the count from step 1". It now
  reads "whether the folder from step 1 was new" and "the number of files from
  step 1", in the steps, the picture, the list you pick from and a try. What a
  question asked you to fill in goes by your own words: `the answer to "Who sent
  it?" from step 1`, where it read "the detail 1 from step 1".
- **A stopped run no longer looks as if it were waiting.** A step went on saying
  "Waiting" or "Needs you" after its run was stopped. It now says how it was
  left, and that the run stopped while it waited there. A step still ahead says
  "Not yet" while the run is going, and "Not reached" only once it is over.
- **A password, a hidden character or a line break is found in each field.** Sovra
  now says which field of a step holds it, and says so for each one. A change
  can no longer bring such text into a second field of a step that had some
  already. A short list of what to put right names every other fault before it
  repeats one.
- **One field, one name.** A try, a run that could not go on and "Needs fixing"
  now call a field what the editor calls it, such as "Folder to make it in".
- **A try says when there is no way back.** A step that changes something and
  cannot be put back, such as making a folder, now says so in a try. The way
  back of a saved note reads "remove the note from step 3".
- **A waiting run says until when.** Instead of "Waiting for its time." it says
  "Waiting until 25 December 2026 at 9:05.", in your own time zone.
- **Your own No is no longer called "Refused".** A step you said no to now says
  "Said no", with who said it and from which phone. When nobody answered in time
  it says "Nobody answered". "Refused" is only for what Sovra did not allow.
- **A try you did not answer is not a try that failed.** A try that ended because
  nobody answered its question, or because you said no or stopped it, said "The
  try did not work" and told you to fix something, with the same reason four
  times. It now says once that it ended early, why, and that you can try it again
  and answer to see the rest. It still does not make the workflow ready to be
  turned on. Something that is really wrong is still named.
- **Why a workflow cannot be opened is read out as it is shown.** A screen reader
  was given the line breaks and hidden characters of the workflow's file. It now
  says "[hidden character]", as the page does.
