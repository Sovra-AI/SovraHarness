# sovra-embed

The search helper built into Sovra, behind `sovra_core::file_index::semantic::TextEmbedder`:
Model2Vec static embeddings (`minishlab/potion-retrieval-32M`, MIT) compiled into the binary,
so saved details can be found by meaning with no network, no model download and nothing sent
to a service. The composition root hands it to the runtime as a `BuiltInSearchHelper`.

- The model lives in `assets/model/` (gitignored) and is produced only by
  `cargo xtask fetch-embedder`, which downloads a pinned revision, verifies SHA-256 and
  stores each row as int8. Never hand-edit or commit it; change the pins in
  `xtask/src/embedder.rs` deliberately, and change `MODEL_ID` with them so stores prepare a
  new index instead of mixing two models' vectors.
- `build.rs` sets `cfg(sovra_embed_bundled)` only when the model is there. Without it the
  crate still compiles and `BundledEmbedder::load` returns `None` (matching words still
  work). Shipped builds set `SOVRA_REQUIRE_EMBEDDER`, which turns a missing model into a
  build error: `cargo xtask dist` and the Release workflow both do.
- Word splitting must match Hugging Face `BertNormalizer` + `BertPreTokenizer` + `WordPiece`
  for this model. The `parity` tests compare token ids and vectors with golden values from
  the Python reference, and pin `sovra_core::BUILT_IN_SIMILARITY_FLOOR` to this model. They
  only compile when the model is present, so run `cargo xtask fetch-embedder` before
  touching `wordpiece.rs`, `table.rs` or that floor.
- The model knows English words. Text it has no words for gets a direction of its own
  (`own_direction`), so it is stored and only ever matches the same text again.
- Pure CPU: no IO at runtime, no async runtime, no `tokio`. Vectors are unit length.
