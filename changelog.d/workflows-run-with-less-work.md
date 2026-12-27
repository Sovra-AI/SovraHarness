- **Long workflows run faster.** Sovra worked out again after every step that the workflow
  was still the same one. It now does that once. A run of 200 small steps takes 2.6
  seconds of Sovra's own time where it took 3.3.
- **Watching a workflow run no longer slows it down.** Each time a run got further, Sovra
  read all of it again, several times over. It now reads only what is new. With a run of
  200 steps open on the screen it reads 402 entries where it read about 26,000, and your
  computer works about half as hard.
