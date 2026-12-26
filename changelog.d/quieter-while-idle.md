- **Sovra uses far less of the processor while you are not using it.** It no longer
  opens the graphics card each time it starts, only when you open **Training** or
  start teaching a model. Training looks for work every two seconds instead of four
  times a second while nothing is trained.
- **Looking for coding tools in your terminals costs much less.** Sovra still looks
  every few seconds, but reads a saved session again only when its file changed, and
  asks Git for a project's worktrees at most twice a minute unless you do something.
- **The database writes its sign of life every ten seconds instead of every three.**
