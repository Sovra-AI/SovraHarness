- **Local encryption can be turned on again.** In 0.76.0 it failed for everyone with "Could not
  encrypt your local memory database", also while the first account was made, and nothing could be
  saved afterwards until Sovra was opened again. When it cannot be turned on for another reason,
  Sovra now goes on with your data as it was.
- **A failed attempt no longer throws away a key that is still needed.** When turning encryption on
  failed and a file could not be made readable again, its key was deleted and the file was lost.
  Encryption now stays on then, with the passphrase you chose, and the next unlocking finishes it.
  What is saved while encryption is being turned off stays readable too.
- **Workflows run with local encryption on.** In 0.76.0 every run was refused in a Sovra that was
  opened with encryption on. A step is only done once it is written down in the encrypted file.
- **Workflows wait while Sovra is locked.** None starts, goes on or takes an answer. After you
  unlock Sovra each run goes on where it was, and a workflow whose time passed runs once.
