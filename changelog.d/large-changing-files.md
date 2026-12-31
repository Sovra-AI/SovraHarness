- **A large file that keeps changing no longer keeps the processor busy.** Sovra read a big
  log in a connected folder again from its first line each time a program added to it, as
  often as every 30 seconds, and worked out its meaning again. Now such a file rests after a
  reading: one minute for each MiB it holds, at most two hours. **Refresh** still reads it at
  once.
- **A file that changes while Sovra reads it stays in search.** Its saved text was thrown
  away and had to be made again. Now the last reading stays until a new one succeeds, and
  the scan report says that the file was changing.
- **A log that never stops growing can be searched.** A large text file was refused when a
  program added a line while Sovra read it, so a busy log was read by luck or never. It is
  now read up to where it ended when the reading began, and the rest at the next look.
- **A log that ends in half a letter keeps its words.** Programs that write in blocks leave one
  at the end, and Sovra took the whole log for text in an old encoding: “Größe” became
  “GrÃ¶ÃŸe”. Now it leaves out the half letter until the rest is written.
