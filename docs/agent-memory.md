# Memory evaluation

Optional tests measure memory behavior outside the ordinary CI suite. For the
current implementation contract, read [Memory capture and recall](memory-capture-and-recall.md).
For file and source-retrieval diagnostics, see [Retrieval benchmarks](knowledge-benchmark.md).

## Synthetic runtime benchmark

[The runtime fixture](../crates/sovra-app/tests/memory_lifecycle/performance.rs)
uses synthetic source text, a deterministic loopback HTTP provider, and an
on-disk Surreal store. It measures retrieval through `Client` at 1,000, 10,000,
and 100,000 seeded sources, each at concurrency 1, 4, and 16 (64 requests per
concurrency). It makes no billable model requests. The loopback returns no
extracted memories. Before timing, remembering is turned off and back on, which
cancels pending extraction of those seeded sources. Each request checks that
the exact seeded sentence reached the model request. It does not score
natural-language recall, the search helper, or answer accuracy.

```sh
SOVRA_RUNTIME_BENCH_OUTPUT=/tmp/sovra-runtime-benchmark \
cargo nextest run -p sovra-app --test memory_lifecycle --run-ignored only \
  -E 'test(synthetic_runtime_retrieval_measurements)'
```

Choose a fresh output directory. The test refuses a path that already exists
and writes `report.json` as it runs. `SOVRA_RUNTIME_BENCH_SEED` is optional.
When it is the output directory of a completed `source-storage-v1` run (a
`report.json` next to a `database` folder), the 100,000-source stage copies
that database instead of enqueueing the rows again. The smaller stages always
enqueue. Record the revision, machine, build profile, corpus sizes, and raw
report when comparing runs.

## Live selected-model evaluation

[The live fixture](../crates/sovra-app/tests/memory_lifecycle/live.rs) is compiled
only into debug test builds. It uses the selected development connection and
the plaintext keys in that data directory's `dev-credentials` folder, with
synthetic data in a new directory. It does not open the existing chat or memory
database and it does not launch a GUI. It can send multiple requests and incur
provider charges. Web search stays off, standing instructions are not copied,
and the search helper is not enabled. One hundred distractor facts are seeded
first.

First configure and select a model through a debug development launch
(`SOVRA_DEV=1`). Then run:

```sh
SOVRA_MEMORY_EVAL_DEV_DATA=/path/to/development/app-data \
SOVRA_MEMORY_EVAL_OUTPUT=/tmp/sovra-memory-evaluation \
SOVRA_MEMORY_EVAL_SUITE=general \
cargo nextest run -p sovra-app --test memory_lifecycle --run-ignored only \
  -E 'test(synthetic_selected_model_evaluation)'
```

Replace the input path with your development app-data directory and use a new
output directory outside the checkout. The suite accepts `smoke` (the first two
general cases), `general` (default), `temporal`, and `old-recall` (its own
income correction and removal script, not the general cases). It reads
development credentials through a read-only adapter and keeps its test database
and report separate.

Inspect `report.json`, including partial reports and failed extraction. One
failed extraction is recorded and the run continues. Two failed extractions in
a row stop further model calls and fail the test; the partial report stays.
A passing test means that run finished. It is not a semantic-quality pass.
Review answers, interpreted facts, omissions, corrections, timings, and stopped
details against the synthetic expectations. On the general suite, when a jasmine fact was extracted it is stopped with
`StopUsing` (the `withdrawn` observation). Saved knowledge shows that state as
"Stopped · kept for review, excluded from recall". That is not **Remove from
memory**, which the old-recall suite uses instead. Do not publish credentials, personal connection metadata, or
unreviewed reports.

These ignored tests are not run by `cargo xtask ci`. This documentation does not
claim current benchmark scores; regenerate results for the revision being
assessed.
