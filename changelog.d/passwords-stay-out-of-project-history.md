- **Passwords are kept out of a project's saved history.** Before Sovra saves a
  starting point of a folder it now also looks inside the files. One that holds
  something that looks like a password or key is named in the question and left out,
  like `.env` files are, unless you tick it. **Save these changes** and **Bring into
  project** make the same check, also of the steps a session saved on the way, and
  ask you before such a file goes in. The guide says
  [what the check does not see](docs/coding-agents.md#what-the-password-check-does-not-see).
- **Only you at the computer can let such a file in.** A phone that controls the window
  could press **Bring in anyway**, include the file in a starting point or save one. It
  is now told to finish on the computer, where the question stays open.
