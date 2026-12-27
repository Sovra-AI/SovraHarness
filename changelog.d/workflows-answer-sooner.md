- **Workflows answer sooner, above all when you have many.** Every press and every look
  of a paired phone went through the shortcut names of all your workflows. Sovra now does
  that only when a name may have changed. With 200 workflows the list takes about 1 ms
  instead of 11, opening one 1 ms instead of 11, and `/its-name` in a chat starts the
  workflow in 8 ms instead of 83.
- **A long workflow is checked in a third of the time.** Changing one field of a workflow
  with 200 steps takes about 50 ms instead of 115, and with 50 steps 20 instead of 30.
  With 200 workflows of 50 steps and five kept versions of each, the list is there 1.2
  seconds after Sovra opens instead of 3.
- **A step that lists a very large folder is quicker.** For a folder of 50,000 files it
  takes 0.07 seconds instead of 0.24.
