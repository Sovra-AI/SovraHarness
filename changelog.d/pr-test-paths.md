- **Make Codex and Gemini session tests portable.** Tests resolve the temporary
  home directory before creating fixtures so a system symlink cannot hide
  the sessions from the readers.
