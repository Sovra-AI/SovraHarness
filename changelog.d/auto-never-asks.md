- **Auto now runs every step without asking you.** In Auto, no coding helper
  (Sovra's own, Claude, Codex, Grok or OpenCode) shows an approval card any more,
  including after Sovra stopped in the middle of a step. Only your own Never-allow
  rules and a short list of steps that could wipe your computer or expose passwords
  are refused: deleting your home folder, the disk root or a system folder, reading
  or sending where passwords and keys are kept, and erasing a disk. The helper is
  told why, and the step reads "Not allowed: …" in the conversation. Picking Auto
  while a card is open answers it, so the waiting step runs. This changes
  what runs without your confirmation; see [Auto](docs/code-tab.md#four-steps) and
  [SECURITY.md](SECURITY.md#auto-mode-for-coding-agents).
