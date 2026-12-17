- **Checking a source change is much quicker.** `cargo xtask ci` now only checks the
  code and builds no binaries. `cargo xtask ci --full` adds the plugin build and every
  automated test, and runs before a release.
- **Every change is tested in the app it built.** The contributor rules now have agents
  launch their own build with its own data and try every case through Development MCP.
