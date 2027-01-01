- **Sovra gives memory back on Linux.** After hours of use it held on to memory it no longer
  needed. It now returns freed memory to the computer after a second, and that includes the
  memory of the search index and other libraries. In a long test it held 194 instead of 431 MB,
  for 6% more processor time. macOS and Windows are unchanged. See [Performance](docs/performance.md#memory-on-linux).
