- **Watch every coding agent work, side by side.** Code's **Agents** page now shows
  a live pane for each agent instead of a status card: what it is writing and doing
  as it happens, the whole step or question it waits for with **Allow** and
  **Don't allow**, and its own message box, so you can answer or redirect any agent
  without opening it. Four panes fit across a wide monitor and two in a 1280-pixel
  window; a small window folds them into a list with one open. After a restart the
  panes fill from the saved conversations. See
  [Many coding agents at once](docs/coding-agents.md#the-agents-page).
- **Each agent keeps its own number.** Panes stay in number order, and the first
  nine never change places when an agent starts working or needs you; a later
  agent joins while something is happening to it. Ctrl+1 to 9 (⌘ on a Mac) goes to that agent,
  Ctrl+Shift+] and [ to the next and previous, Ctrl+Shift+U to the next one that
  needs you, Enter opens it and Esc comes back. Up, Down, Page Up and Page Down
  scroll a long waiting step in the pane that has the keyboard. The list at the left shows the
  numbers too, and names who is doing the work.
- **Changed:** on the list and the Agents page the button to refuse a step now reads
  **Don't allow** instead of Decline. Dev servers and logs still need a terminal
  outside Sovra, and agents still stop when Sovra closes;
  [the guide lists what the page does not replace](docs/coding-agents.md#what-still-needs-a-terminal).
- **Fixed:** a message you sent from Code no longer comes back in the message box
  after Sovra restarts. A hint such as "Open this agent to use that command" no
  longer shows a **Retry** button, and a pane shows a repeated Sovra notice once.
