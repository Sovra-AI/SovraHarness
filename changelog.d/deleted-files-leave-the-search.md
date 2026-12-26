- **Deleted files leave the search even when some folders can't be read.** One folder without access was
  enough to keep every deleted file of the whole listed folder in the search forever. Now only what is
  inside such a folder is kept as it was last read.
- **Unplugging a disk doesn't throw away what was read from it.** On Linux, files of a disk inside a listed
  folder stay in the search while it is not connected, and the scan report says so.
