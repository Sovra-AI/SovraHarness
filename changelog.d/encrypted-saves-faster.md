- **Saving stays fast with local encryption on, however much Sovra remembers.** Every save, and
  every step of a workflow, wrote the whole encrypted memory file again. Now only what changed is
  added, still encrypted, to a second file beside it. With 2,000 remembered details a save took half
  a second and with 10,000 nearly three seconds. Now it takes a few thousandths of a second with any
  number. The whole file is written again only now and then, and when Sovra locks or closes.
- **Unlocking an encrypted Sovra takes about two thirds of the time**, and with much saved it needs
  far less memory: with 10,000 remembered details 6 seconds and not 10.
- **Back up the whole `memory/` folder when local encryption is on.** `memory.sve1` and the
  `memory.changes-….sve1` beside it belong together. A Sovra from before this version cannot open
  them. This version opens the file you have and needs nothing from you.
