- **The first look through a folder is easier on the processor when you start Sovra with
  `cargo xtask dev`.** The helper that finds things by meaning was built without
  optimisations there. Reading 2,000 files for the first time took 159 seconds of processor
  time and now takes 69.
