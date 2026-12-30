- **Local encryption can be turned on again.** In 0.76.0 it failed for everyone with "Could not
  encrypt your local memory database", also while the first account was made, and nothing could be
  saved afterwards until Sovra was opened again. When it cannot be turned on for another reason,
  Sovra now goes on with your data as it was.
- **Workflows run with local encryption on.** In 0.76.0 every run was refused in a Sovra that was
  opened with encryption on. A step is only done once it is written down in the encrypted file.
- **Workflows wait while Sovra is locked.** None starts, goes on or takes an answer. After you
  unlock Sovra each run goes on where it was, and a workflow whose time passed runs once.
