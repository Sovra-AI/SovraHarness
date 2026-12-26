- **Your file index no longer reads the system's own folders.** On Linux, connecting the whole computer
  made Sovra read `/proc` and `/sys`: live views of running programs that hold no documents and can show
  passwords. They are left out now, and so are network drives, connected services, temporary storage and
  read-only images inside a connected folder. The scan report names each one; add a network drive or an
  image as its own folder to include it.
- **What was stored from the system's folders is deleted for good.** Sovra removes it in small steps while
  it runs, together with the search entries and findings made from it. If an online helper searched that
  folder, change the passwords and keys your programs use.
- **A file that states a false size is refused after one extra byte.** Before, such a file could use up to
  256 MB of memory for each reader at every scan.
