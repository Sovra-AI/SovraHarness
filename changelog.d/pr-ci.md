- **Faster local pull request checks.** Developers can reuse compiled dependencies
  across trusted checkouts and see how long each check took.
  Desktop PRs tested by the owner skip duplicate tests at merge time.
  The shared Mac command limits concurrent tests to reduce timeouts.
  The merge check compares Git trees before requesting a build slot.
  PR notes identify linked desktop work so independent mobile changes skip the desktop queue.
