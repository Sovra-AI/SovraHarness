- **Looking at an unchanged folder again takes a fraction of the time.** Sovra compares each file with what
  it saved before opening it, and writes nothing about files that are as they were. Before, it opened every
  file and wrote a line about each one at every check, also when nothing had changed.
- **A file over the reading limits isn't tried again at every check.** An archive that unpacks to more than
  the folder's document budget was unpacked up to that limit each time. If nothing changed, Sovra now tries it
  again after a day, or at once when you choose a larger budget.
- **Very large folders are checked less often.** A folder that takes long to look through rests longer
  between checks, so it no longer keeps the computer busy all day. Small folders are checked as before.
