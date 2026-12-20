- **Opening Sovra twice shows the window you already have.** A second launch on the
  same saved work brings the running window forward instead of starting a second copy
  that could not open your chats or coding work.
- **Ask or stop Sovra from a terminal.** `sovra --status` prints one line about what is
  running, and `sovra --stop-agents` lists what will stop, asks, saves and quits.
- **Sovra saves before it ends when the computer asks it to stop.** On Linux and macOS,
  ending Sovra with Ctrl-C or from a service manager now saves first, and closing the
  terminal that started it no longer ends it.
- **`cargo xtask dev` says when the earlier build is still running.** It shows that window;
  `cargo xtask dev --replace` stops it in order and starts the new build.
- **Quitting no longer waits a minute for a computer that has gone.** Sovra used to finish
  asking a group member for training work before it closed, even when that computer was off.
