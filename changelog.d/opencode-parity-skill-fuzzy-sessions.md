- **Code tab OpenCode parity: `skill://` reads, fuzzy file finder, and `/sessions`.**
  The Code helper's `read_file` tool now reads `skill://<id>` and
  `skill://<id>/<path>` under the `skill` permission rule (blocking path
  traversal), **Find a file…** (`⌘P`) now ranks fuzzy path matches (exact,
  prefix, substring, boundary, and shorter path first), and `/sessions`
  (`/resume`, `/continue`) opens the **Sessions** view.
