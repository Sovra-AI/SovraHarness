- **The local check runs faster and needs far less disk.** `sovra-core`,
  `sovra-runtime`, `sovra-ui` and `sovra-app` now build one integration-test
  program each instead of one per test file (46 programs of 80–220 MB, each
  linking the whole app). `cargo xtask ci` and CI no longer link the example
  programs either; Clippy still checks they compile. A new
  `cargo xtask check-tests` gate fails when a test file is left out of its
  crate's `tests/integration.rs`. See [Development](docs/development.md#one-test-binary-per-crate).
