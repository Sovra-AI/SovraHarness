- **Shared group notes take less memory.** Sovra kept a second copy of your group and
  its shared notes that nothing used. It is gone.
- **The Laya sorter gives its memory back.** Laya takes about 1.3 GB. Sovra now loads it
  only while Laya sorts your messages, and lets it go when you switch sorting off or
  choose the quick rules.
- **Long chats are saved with less work.** While a reply goes through many steps, Sovra
  saves the chat at most every 5 seconds instead of at every step. Your message, the end
  of a reply and **Stop** are still saved at once, and nothing that waits is lost when you
  close or lock Sovra.
- **A busy terminal or coding agent no longer slows the rest of Sovra.** What it writes
  while you are looking at something else redraws nothing, and a phone or testing tool that asks about the window
  no longer makes Sovra draw it once more than the answer needs.
- **A phone never sees a private view that has just opened.** Your own terminal, a private
  session or an approval in Code is now kept from a paired phone from the moment it opens
  on the computer. Before, one answer could still show it.
