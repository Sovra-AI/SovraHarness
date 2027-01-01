- **A fix for messages between programs on Linux.** The package Sovra uses for them (`zbus`) is
  now 5.19.3, which closes RUSTSEC-2026-0752: a program that offers services over D-Bus could
  stop answering until it was restarted.
