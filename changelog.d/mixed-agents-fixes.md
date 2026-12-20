- **A coding step an open model writes as text now runs.** Some models, such as
  Qwen 3 Coder on Ollama, sometimes write out a step instead of making it. Nothing
  ran, and the agent said it had finished. Sovra's own coding helper now reads that
  as the step it is, with the same permission rules and the same question to you
  first. A step that was cut off part-way, or that is only quoted in an answer, stays
  text.
- **Sovra keeps all of what an agent asks to do.** A long command from Claude, Codex,
  Grok or OpenCode was cut after 240 characters, even in the question that asks you
  to allow it. The question now carries every line, on the Agents page, in the open
  conversation and on your phone, and for a connected service what would be sent. If
  something is longer than 64 KiB it begins by saying how much is missing. In the open
  conversation a long one can be read to its end with the keyboard, and Sovra says
  when there is more below.
- **Nothing hides in what you are asked to allow.** Invisible characters, and ones that
  make text read in another order, are written out so you can see them. Sovra says when a
  change has longer lines than it shows, and a phone says when a step changes files it
  does not show.
- **See a file change before you allow it.** On the Agents page a step such as "Write
  test_shop.py" now shows the change itself above **Allow**. The list at the left
  answers only what it can show in full; for the rest, **See what it asks** takes you
  to it.
- **An agent that waits says so once.** Its pane no longer repeats the same command
  above the question.
- **Agents no longer say "just now" after a restart.** The Agents page shows when an
  agent really last did something, kept across restarts, and says nothing when Sovra
  does not know.
- **The note about unused project settings appears once.** It was added to the
  conversation again with every message, on the computer and on phones.
- **Phones are told each agent's number,** so a phone can show the same numbers as the
  Agents page.
- **Bring into project leaves throwaway files behind.** Two agents that had each run
  Python could not both be brought in: their `__pycache__` files always conflicted, and
  the first one's ended up in the project. Such leftovers now stay in the agent's copy,
  and no longer stop you removing it.
