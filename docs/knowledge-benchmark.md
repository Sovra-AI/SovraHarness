# Retrieval benchmarks

The repository includes optional source-retrieval and file-index diagnostics.
They are separate from ordinary correctness tests and do not measure generated
answer accuracy. They are not the [Divan search benches](../crates/sovra-core/benches/search.rs)
(`cargo bench -p sovra-core --bench search`), which time in-memory catalog, chat,
and artifact filters. They also do not load the bundled search helper. Keep data
and reports outside the checkout. This page does not publish scores. Figures in
a report belong to that recorded run, on that machine and build, and are not a
guarantee for the current build.

## LongMemEval source retrieval

[prepare_longmemeval.py](../tests/evaluations/prepare_longmemeval.py) pins the
upstream revision in the download URL and accepts the corpus only when both its
byte size and SHA-256 match. It then keeps the first `--per-category` question
IDs in each category, sorted by ID. Questions whose IDs end in `_abs` are an
abstention category of their own, not part of their original type. The default
is 4. The flag is not a full-corpus mode: `--per-category 500` keeps at most
500 IDs per category. The script downloads the public corpus unless `--dataset`
supplies a local copy, which must still match the pinned size and hash.

[The store diagnostic](../crates/sovra-store-surreal/tests/store/retrieval_evaluation.rs)
opens the real SurrealDB adapter in memory (`mem://`), not a durable database.
Each question is one search string. Its terms are ranked separately and fused
to 12. The search clock is the maximum timestamp, so sessions dated after the
question stay searchable; no time cutoff is inferred from the question. A hit
may be followed by up to two other statements from that same conversation when
they share a question word of at least four bytes, and those extras count
toward the same 12. Recall at 1, 4, and 12 is scored on that list. [Context admission](../crates/sovra-core/src/memory/recall.rs)
then keeps at most eight of those statements when they fit the shared 16 KiB
cap; context-source recall uses only the statements that fit. The run excludes
model extraction, embeddings, runtime scheduling, disk durability, and
generation. It scores labeled user evidence. Imported assistant turns are
omitted because those transcripts have no certified provider input lineage.
Unscorable and abstention cases stay in the report and are not given recall
scores. Returning the right source ID does not prove that the stored excerpt
(from 256 bytes before the matched term, and at most 1536 bytes long) contains
the answer. The application can also run up to four reformulated lookups in
one turn; this single-query diagnostic does not evaluate that path.

From the repository root:

```sh
python3 -m unittest discover -s tests/evaluations -p 'test_*.py'
python3 tests/evaluations/prepare_longmemeval.py \
  --per-category 500 --output /tmp/sovra-longmemeval-s.json
SOVRA_RETRIEVAL_EVAL_INPUT=/tmp/sovra-longmemeval-s.json \
SOVRA_RETRIEVAL_EVAL_OUTPUT=/tmp/sovra-longmemeval-report.json \
  cargo nextest run -p sovra-store-surreal --run-ignored only \
  longmemeval_source_retrieval_measurements
python3 tests/evaluations/summarize_retrieval.py \
  /tmp/sovra-longmemeval-report.json
```

Use fresh output paths. The preparer and the diagnostic both refuse an output
path that already exists. `--dataset` still has to match the pinned size and
hash. `--per-category` only changes how many leading IDs are kept, and that
count is recorded on the fixture. Keep the fixture hash, revision, individual
misses, corpus size, machine, build profile, and raw timings with each report.
Do not compare this subset's source-ID recall with a vendor's full-corpus QA
percentage. Tune on a separate development sample before reporting held-out
improvement.

[The summary](../tests/evaluations/summarize_retrieval.py) refuses a report that
is not `complete` or is not suite `longmemeval-s-user-source-v1`. Macro recall
averages only non-abstention questions that have at least one labeled user
source. The same object shows abstention and no-user-evidence counts beside
`scored_questions`, which is the denominator. For recall at 1, at 4, at 12, and
context-source recall, it also counts how many of those scored questions
reached 1. None of these metrics is generated-answer accuracy.

## File-index measurement

The [file-index measurement](../crates/sovra-files/src/index/tests/performance.rs)
builds 100, then 1,000, then 10,000 synthetic short UTF-8 files. At each size
it times a full catalogue walk after those files already exist (reading, text
extraction, and index persistence). It then times a second walk that must reuse
every file and index nothing. Creating the files is outside both timers.
Lexical search and cosine scan are timed apart from that. The cosine scan reads
current vectors and ranks them by cosine; it is not an approximate index. The
scan fails if ranking exceeds five seconds, so a completed stage did read every
current vector. Twenty distinct lookups at each size must return the exact file
as the first lexical hit and the first vector hit. The vectors are
768-dimensional values derived from the fixture text. They are not the
[512-dimensional built-in helper](../crates/sovra-embed/src/lib.rs)
(`minishlab/potion-retrieval-32M`, written by
[`cargo xtask fetch-embedder`](../xtask/src/embedder.rs)), and the stand-in
service target does not apply that helper's similarity floor. Query timers
start after the query string and the query vector are built. The separate
vector-write timer includes building those fixture vectors and storing them.
Replacement, reopen, and root removal are checked after the 10,000-file stage.
These vectors isolate indexing cost. They cannot measure semantic quality.

```sh
SOVRA_FILE_BENCH_OUTPUT=/tmp/sovra-file-index-report.json \
  cargo nextest run -p sovra-files --run-ignored only \
  file_capture_and_search_measurements
```

The diagnostic refuses an output path that already exists. Run it from the
repository root.

## Interpret reports

Record the revision, corpus hash, machine, build profile, workload, timing
scope, and failures with every result. Compare equivalent workloads and budgets.
Do not publish an old report as the current version's score, or compare
source-ID recall with a vendor's generated-answer accuracy. Regenerated numbers
replace the previous observation; they do not become a standing product
guarantee.

For runtime and live selected-model evaluations, see [Memory evaluation](agent-memory.md).
