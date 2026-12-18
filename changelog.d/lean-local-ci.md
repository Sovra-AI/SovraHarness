- **The local check fits on a nearly full disk.** `cargo xtask ci` now builds
  without the incremental cache and without debug info for Sovra's own crates,
  aiming for under 10 GB of disk. Every lint and check still runs, and the run
  ends by saying how much disk it used. `cargo xtask ci --full` is the complete
  gate as before. See [Development](docs/development.md#lean-gate-and---full).
