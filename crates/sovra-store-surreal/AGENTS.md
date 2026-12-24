# sovra-store-surreal

SurrealDB adapter for `sovra_core::MemoryStore` and, in `src/workflows.rs`, for
`sovra_core::workflows::WorkflowStore` (the journal of workflow runs). Owns: connection
(`engine::any`), schema, SurrealQL, row types. The only crate that may name `surrealdb`.

- Callers hold `Arc<dyn MemoryStore>` and `Arc<dyn WorkflowStore>` from one open store;
  never leak SurrealDB types, errors or SurrealQL
  through a port. Map every native error into `MemoryError`, or `WorkflowError` for the
  workflow port.
- The desktop uses `surrealkv://dir?sync=every`, stated so that a change of the engine's
  default cannot stop commits being synced to disk; tests use `mem://`, and the workflow
  port's tests use a real folder on disk. Remote WebSocket access
  is not enabled by the workspace feature set. Deployment choices belong in the
  composition root and `StoreLocation`.
- Schema lives in `src/schema.rs`: every statement uses `DEFINE ... OVERWRITE` so re-applying
  converges. **Never `IF NOT EXISTS`** — it silently keeps a stale definition. `OVERWRITE`
  rebuilds an existing index over every row, so `open` runs the statements only when their
  text differs from the fingerprint saved in `meta:schema` (`schema::fingerprint`); anything
  defined outside `STATIC_SCHEMA` records its own fingerprint the same way. Data-shape
  changes bump `SCHEMA_VERSION` and get a migration arm in `open`.
- Facts are bi-temporal and never deleted: supersession sets `invalid_at`/`expired_at` and
  links `supersedes`. Don't add DELETE paths.
- `gpui-kit`-style version discipline applies: SurrealDB is BUSL-1.1 (excepted in
  `deny.toml`); new `surrealdb-*` crates appearing in the tree must be added there
  deliberately, after reviewing their license terms.
- Every `MemoryStore` method gets an integration test in `tests/store.rs` against `mem://`;
  every `WorkflowStore` method gets one in `src/workflows_tests.rs` on disk. Real
  engine, no mocks. Verify SurrealQL against the pinned source
  (`~/.cargo/registry/src/*/surrealdb-3.3.5`) or docs for that exact version, not memory.
