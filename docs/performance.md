# Performance

How to measure Sovra's speed, find what is slow, and keep it fast. Measure before
and after every change; an optimisation without a number is a guess. Figures
already written on this page belong to the run described beside them. They are
not a guarantee for the current tree; use the commands to measure it.

## Benchmarks

The search benchmarks use [Divan](https://docs.rs/divan); Code hot paths,
CPU timing, schedules, workflows and project IO use Criterion. They live in each crate's
`benches/` and build with the optimised `bench` profile (it inherits `release`).
Choose flags for that benchmark's harness: Criterion baseline flags do not
apply to Divan. On the shared development Mac, queue benchmark builds and
runs as described in [Native development](development.md#shared-development-mac).

```sh
cargo bench -p sovra-core --bench search          # Divan: all search benchmarks
cargo bench -p sovra-core --bench search -- models # Divan names containing "models"
cargo bench -p sovra-core --bench knowledge       # Divan: dot product, fusion, PPR, terms, secret scan
cargo bench -p sovra-embed --bench embed          # Divan: WordPiece init and bundled embedding latency
cargo bench -p sovra-core --bench code_hot_paths  # Criterion
cargo bench -p sovra-core --bench code_cpu_time   # Criterion
cargo bench -p sovra-files --bench project_io     # Criterion; not sovra-core
```

`crates/sovra-core/benches/search.rs` times the searches that run on every
keystroke or redraw, at realistic sizes: 2,000 catalog models, 120 chats of 40
messages, 300 artifacts of about 4 KB. Compare medians from runs on the same
machine with nothing else busy. Benchmarks do not run in CI: shared runners are
too noisy to gate on, but `cargo xtask ci` still compiles and lints them.

When adding a benchmark:

- Build inputs outside the timed closure and use the harness's black-box
  convention so the optimiser cannot skip the work.
- Use realistic data sizes and text (long descriptions, whole conversations), not
  tiny fixtures; the costs that matter grow with the data.
- Keep the pure logic in `sovra-core` so it can be benchmarked without a window or
  a runtime.

## Connected knowledge

On one Linux development machine, the existing synthetic folder benchmark produced
the following timings. The growth stage adds 9,000 short UTF-8 files to an index
of 1,000. The unchanged scan visits all 10,000. Identifier lookup used twenty
queries against the complete index. These are local observations subject to
filesystem cache and other work on the machine.

| Operation | Before | After tuning | Final repeat |
| --- | ---: | ---: | ---: |
| Grow the catalogue to 10,000 files | 5.615 s | 4.634 s | 5.208 s |
| Rescan all 10,000 unchanged files | 3.004 s | 1.845 s | 2.639 s |
| Identifier search, median | 0.955 ms | 0.976 ms | 1.005 ms |
| Identifier search, 95th percentile | 1.005 ms | 1.036 ms | 1.134 ms |

The first implementation took 6.325 s to grow the catalogue. Reusing prepared
statements in the indexing transaction brought this down to 4.634 s. English
word-form search shares stored source text with the literal-token index. An
additional language builds its postings on first use. Artifact search uses a
persistent BM25 index over current wording. [SQLite prepared statements](https://www.sqlite.org/c3ref/stmt.html) · [FTS5 storage and tokenizers](https://www.sqlite.org/fts5.html) · [SurrealDB full-text indexes](https://surrealdb.com/docs/learn/data-models/full-text-search/search-indexes)

A separate development-build test searched 100 local files, 100 personal notes
and 100 saved tables. Each query checked that all three sources returned the same
normalized measurement. After one warm-up, 20 different identifier queries took **2.25 ms
median and 2.77 ms at the 95th percentile**, from the client command to the
analyzed result event. On the same corpus, a common word-form query matching
all three collections took **32.9 ms median and 39.8 ms at the 95th percentile**
over 20 repetitions. Rendering, model inference and first-use language index
creation are outside that interval.

In the optimized core benchmark, a 64-point ring took 12.19 ms median after
incremental triangle enumeration, down from 30.47 ms for the first implementation.
A repeat during workspace verification measured 15.93 ms. The 16-point ring
measured 34.83–45.22 µs across those runs and the 64-row sensor table measured
154–183 µs. Larger clouds show the exact point window used. [GUDHI’s Rips filtration](https://gudhi.inria.fr/python/latest/rips_complex_user.html)

```sh
SOVRA_FILE_BENCH_OUTPUT=/tmp/sovra-file-run.json cargo test -p sovra-files --lib file_capture_and_search_measurements -- --ignored
cargo test -p sovra-app --test integration memory_lifecycle::performance::connected_source_query_latency -- --ignored --nocapture
cargo bench -p sovra-core --bench search -- knowledge
```

## Remembering recall

`recall_step_timings` times each storage read one chat turn makes, on SurrealKV
on disk with no model calls, at 200 and 2,000 saved details (15 samples each,
release build).

On an AMD Ryzen 7 3700X (8 cores / 16 threads, `rustc 1.99.1`, release profile,
concurrent host load average ~28–30 baseline / ~32–38 after), median / max
latencies at 2,000 details were:

| Read (2,000 details) | Before p50 / max | After p50 / max | Depends on the question |
| --- | ---: | ---: | --- |
| Related subject (`related_entity`) | 48.60 / 61.46 ms | **0.96 / 1.08 ms** | yes |
| Original messages (`sources`) | 19.76 / 27.04 ms | **13.88 / 16.16 ms** | yes |
| Every word of the question | 12.98 / 20.10 ms | **12.23 / 15.48 ms** | yes |
| One word (`one_word`) | 2.10 / 2.47 ms | **1.93 / 2.95 ms** | yes |
| Recent details (`recent_background`) | 49.47 / 64.52 ms | 50.03 / 55.66 ms | no |
| About you profile (`about_you`) | 34.93 / 45.12 ms | 35.81 / 38.52 ms | no |
| Policy | 0.22 / — ms | **0.13 / — ms** | — |
| Fact revision | 0.07 / — ms | **0.06 / — ms** | — |

The related-subject read now starts from `entity` via the `entity_name_lower`
index and follows `<-mentions<-fact` with an exact post-hop `$entity IN entities`
filter to preserve case sensitivity (scaling from 0.76 ms at 200 details to
0.96 ms at 2,000 details). `sources` hoists `meta:remembering.enabled` out of
the per-row `WHERE` clause into a single `LET $enabled`, avoiding a
`RecordIdScan` per candidate episode. Single-leg `recall()` queries dropped
their 4× overfetch (`fetch = query.limit`), and `facts.rs` entity lookup queries
`name_lower` via the index before falling back for legacy rows without
`name_lower`.

The runtime still avoids repeating reads: the same question later in one turn
(before each model step after a tool call) costs only the policy and revision
reads, and the profile and recent-detail reads are shared across turns until a
fact changes (see [memory capture and recall](memory-capture-and-recall.md#reusing-reads)).

**Tried and left out:** a composite `fact_active_created (stopped_at, invalid_at,
expired_at, created_at)` index lowered `about_you` (34.9 → 23.3 ms), but on
on-disk SurrealKV caused `recent_background` to regress 12.6× (49.5 → 622.7 ms,
max 715.1 ms) because backward index scans performed random point fetches when
`valid_at <= $valid` rejected newer rows, and caused `BitmapAnd(fact_text,
fact_active_created)` to slow `one_word` (2.10 → 3.85 ms) and
`every_word_in_turn` (12.98 → 21.87 ms). The index was reverted.

```sh
SOVRA_RECALL_TIMINGS_OUTPUT=/tmp/sovra-recall-timings cargo test -p sovra-store-surreal --release --test store recall_step_timings -- --ignored
```

## Knowledge-system optimisation snapshot

Measured sequentially on the same AMD Ryzen 7 3700X (`rustc 1.99.1`, Linux;
concurrent host load average ~17–32 from unrelated worktrees, so absolute times
reflect noisy-neighbor contention). `sovra-files` runs used `opt-level=3` on
`sovra-files` and `sovra-core`; Divan suites used the optimised `bench` profile.

`file_capture_and_search_measurements` (10,000 synthetic UTF-8 files, 768 dims;
end-to-end test wall time **69.32 s → 7.09 s**):

| Metric (10,000 files) | Before | After | Speedup |
| --- | ---: | ---: | ---: |
| `scan_us` | 3.88 s | **2.75 s** | 1.41× |
| `unchanged_scan_us` | 0.464 s | **0.339 s** | 1.37× |
| `synthetic_vector_write_us` | 53.61 s | **1.08 s** | 49.7× |
| `lexical_us` median | ~205 ms | **0.29 ms** | ~704× |
| `vector_scan_us` median | ~99.7 ms | **43.2 ms** | 2.31× |

`end_to_end_folder_indexing` (10,000 files; wall time **9.31 s → 5.46 s**):

| Stage | Before | After | Speedup |
| --- | ---: | ---: | ---: |
| `fresh_small` (10,000 files) | 4.85 s | **2.87 s** | 1.69× |
| `unchanged` (10,000 files) | 315 ms | **251 ms** | 1.26× |
| `one_percent_changed` (10,000 files) | 402 ms | **207 ms** | 1.94× |
| `line_rich_documents` (8 files) | 1.30 s | **0.67 s** | 1.93× |
| `streamed_text` (2 files) | 1.66 s | **0.97 s** | 1.71× |
| `unchanged_streamed_text` (2 files) | 9.65 ms | **6.86 ms** | 1.41× |
| `mixed_formats` (120 files) | 99.0 ms | **24.2 ms** | 4.09× |

What changed in `sovra-files`: a warm RAII SQLite connection pool (up to 4
connections, clearing `progress_handler` and restoring `busy_timeout(5 s)` and
`cache_size=-16384` on return), `search_language` driving explicitly from FTS5
via `CROSS JOIN` (skipping `json_each` for 0–1 roots and omitting `LIKE` when
no prefix is set), bounded top-K zero-allocation `nearest()`, `cleaned_change`
and `next_pending` cursor caching in `pending()` (removing the quadratic rescan
during vector population), reused serialization buffers and `prepare_cached` in
`commit()`, and `path_parts_borrowed` in `catalogue.rs`/`scan.rs`.

New Divan micro-benchmark baselines (post-optimisation, `bench` profile, load ~18.3–18.8):

| Suite / benchmark | Median | Notes |
| --- | ---: | --- |
| `knowledge::dot_le_blob_normalized_512d_10k` | 1.99 ms | 8-accumulator safe `f32` dot product |
| `knowledge::dot_le_blob_normalized_768d_10k` | 2.86 ms | ~30 MB scanned (~10.5 GB/s) |
| `knowledge::fuse_hybrid_nl` | 74.6 µs | consolidated fusion maps |
| `knowledge::fuse_hybrid_identifier` | 74.8 µs | zero `Vec<char>` allocation |
| `knowledge::memory_search_terms_long` | 9.56 µs | sorted `STOPWORDS` binary search + ASCII stack buffer |
| `knowledge::score_related_ppr_64` | 44.2 µs | interned `usize` hubs, zero alloc in iteration loop |
| `knowledge::secrets_scan_clean_4kb` | 26.6 µs | trigger-byte dispatch + stack-only sink |
| `knowledge::secrets_scan_clean_64kb` | 391.3 µs | ~164 MB/s |
| `knowledge::secrets_scan_with_secrets_4kb` | 26.0 µs | zero-alloc placeholder matcher |
| `embed::wordpiece_cold_init` | 4.16 ms | FNV-1a hasher + pre-sized vocab map |
| `embed::embed_short_query` | 4.50 µs | ASCII fast path + whole-word lookup |
| `embed::embed_fact` | 12.58 µs | zero-alloc `for_each_pretoken` |
| `embed::embed_chunk_512` | 254.7 µs | 8-lane `Table::pool_into` + 4-accum norm |
| `embed::embed_long_chunk_2048` | 1.02 ms | extended chunk window |
| `embed::embed_batch_8_chunks` | 1.38 ms | reused `WordPieceScratch` across batch |

## Folder indexing

The on-disk benchmark calls the same folder scan as the app. It times discovery,
file reads, text extraction, SQLite and full-text indexing, history, and completion.
It checks source citations, replacement, renaming, deletion and search after reopening.
File creation and verification are outside the timer. To select a disk, set
`TMPDIR` to an existing directory on that filesystem.

```sh
SOVRA_SCAN_BENCH_FILES=10000 cargo test -p sovra-files --lib \
  --config 'profile.test.package.sovra-files.opt-level=3' \
  --config 'profile.test.package.sovra-core.opt-level=3' \
  end_to_end_folder_indexing -- --ignored --nocapture
```

With 10,000 files on one Linux machine that was busy with other work, the scan of an
unchanged folder took 645 ms while it opened every file and wrote about each one, and takes
195 ms since it does neither (medians of three alternating runs, optimised builds). The scan
after a change to 1% of the files went from 719 to 295 ms. The first scan did not change
(5.1 and 5.0 s).

Set the count to 200000 for the larger run. For native file-change notifications,
run the same command with `native_watch_registration_measurements` as the test
name. Each invocation measures five registrations on 221 directories with
20,000 files.

Reading a changed file costs the whole file, however little of it changed. So a large one
that nobody asked for rests after a reading (`reading_rest_ms` in `file_index/refresh.rs`,
[what a person sees of it](files.md#folder-indexing-versus-attachments)). Processor time of
the runtime with a copy of this repository as its only folder (2,082 files read) and in it a
log of 8.2 MB that gained a line every 3 seconds, in a development build on one busy Linux
machine, one run each:

| | Length of the run | Looks at the folder | Log read | Processor time | Of one core |
| --- | --- | --- | --- | --- | --- |
| Read at every look | 300 s | 9 | 3 times | 122.7 s | 40.9% |
| With rests | 1,000 s | 33 | 2 times | 43.7 s | 4.4% |

Without the log, and with a build at work in `target`, `.git` and `node_modules`, two
minutes took 0.06 s and there was no look at all: changes in folders that are left out do
not count.

The built-in search helper is compiled with all optimisations in a development build too
(`profile.dev.package.sovra-embed` in the root `Cargo.toml`), because its work is
arithmetic over every passage. Reading that repository for the first time took 159 s of
processor time without it and 69 s with it, both measured side by side.

A search by meaning compares the question with every vector of a folder. It then looks up
file and version from the best passage down, until no other can get into the result
(`nearest` in `crates/sovra-files/src/index/semantic.rs`). They were looked up for every
passage before, which took most of the time. A search in a part of the folder goes through
the files of that part only. Median of 16 questions close to real passages, in a folder with
36,015 passages, optimised build, with the same results:

| Searched | Before | Now |
| --- | --- | --- |
| The whole folder | 241 ms | 61 ms |
| A part with 16,196 passages | 176 ms | 49 ms |
| A part with 426 passages | 119 ms | 0.7 ms |

`meaning_measurements` times one round of the worker that prepares meaning search,
in a folder where every passage already has its vector. With 240,001 passages
(`SOVRA_MEANING_FILES=60000`) a round took 2.6 seconds while each round counted and
searched the whole folder, and takes 3 milliseconds since the count is saved. The
first round after one file changed takes about a second, because the folder is then
counted again.

Five interleaved runs per build on a Ryzen 7 3700X with an ext4 NVMe disk gave
the following median wall times. The baseline was `f02d3a8`. Both builds used
the same Rust profiles and generated fresh synthetic folders. The OS could cache
their newly written files, and a separate development app was indexing in the
background.

| Workload | Before | After |
| --- | ---: | ---: |
| First scan of 10,000 short text files | 4.616 s | 3.195 s |
| All 10,000 files unchanged | 1.240 s | 0.434 s |
| 1% edited, one rename, one deletion and one addition | 1.270 s | 0.466 s |
| Eight 20,000-line documents | 1.616 s | 0.583 s |
| Two 95,000-line streamed documents | 0.755 s | 0.644 s |
| Recheck those two streamed documents | 26.2 ms | 6.4 ms |
| 40 three-page PDFs, 40 presentations and 40 CSVs | 44.8 ms | 35.0 ms |
| Register native watches across 20,000 files (15 registrations per build) | 58.3 ms | 24.9 ms |

At 200,000 files, absolute times varied across the two runs per build. Each
unchanged scan read zero source bytes. Each incremental scan replaced 2,000
files, recorded the removal, found the renamed file and returned the added file
after reopening.

| 200,000 short files | Before, observed range | After, observed range |
| --- | ---: | ---: |
| First scan into a new index | 150.9–151.8 s | 98.1–131.5 s |
| All files unchanged | 38.4–41.9 s | 9.3–10.5 s |
| 1% updated, plus the rename, deletion and addition | 37.9–40.8 s | 9.7–10.1 s |

The JSON fixture was a 13,510,583-byte array of 73,000 synthetic project records,
one record per line, with unique hexadecimal identifiers, two labels and a numeric
value. Three runs per build timed the complete single-file test process, including
opening and closing a new index. The optimized median fell from 10.18 s to 1.30 s.
The standard development profile, with those `opt-level` overrides omitted, went
from **69.13 s to 2.53 s** on the same JSON workload. Its 10,000-file medians across three more
runs per build were **6.05 s to 4.56 s** fresh, **2.34 s to 1.37 s** unchanged,
and **2.35 s to 1.41 s** with 1% edited. User-selected folders vary in file types,
size, permissions, cache state and existing index size.


To reproduce the JSON workload, generate it outside the timer and point the
existing real-folder benchmark at it. Use the two Cargo profile overrides above
for the optimized comparison, or omit both to match the development build.

```sh
export SOVRA_LIVE_SCAN_DIR="$(mktemp -d)"
python3 - <<'PYDATA'
import hashlib, json, os
from pathlib import Path
with (Path(os.environ["SOVRA_LIVE_SCAN_DIR"]) / "report.json").open("w") as file:
    file.write("[\n")
    for i in range(73000):
        if i:
            file.write(",\n")
        json.dump(dict(id=i, document=hashlib.sha256(str(i).encode()).hexdigest(),
                       title="Monthly project notes", group=i % 170,
                       labels=["measurements", "archive"], amount=i * 7 % 9001),
                  file, separators=(",", ":"))
    file.write("\n]\n")
PYDATA
cargo test -p sovra-files --lib live_panel_against_a_real_folder -- --ignored --nocapture
```

The retrieval benchmark found the expected file for all 60 identifier searches
and all 60 nearest-vector searches per build at 10,000 files. Across those
queries, median identifier latency was 1.10 ms before and 1.05 ms after.
Exhaustive vector search was 143.5 ms before and 148.8 ms after. Growing the
optional vector index from 1,000 to 10,000 files took 125.4 s before and 129.4 s
after (three-run medians). The benchmark generates deterministic vectors locally.
It makes zero model calls. All six runs verified that replacement, reopening
and removing a folder preserved access and citation behavior.

The optimized scanner was measured at `4e65696`. The development-profile
repeat includes the elapsed-time fix in `4336d09`. Durations in the CSV are
microseconds. JSON workload timings come from the test runner’s wall clock,
which reports hundredths of a second. [Raw benchmark samples](folder-index-benchmark.csv)

The writer now confirms unchanged versions against the live row, retains the
original change history and uses fewer statements for each new file. Both normal
and streamed passage extraction find headings in source order. The scan writer
can use up to 32 MiB of SQLite page cache on demand and groups small records into
larger transactions. FTS5 builds index segments per transaction, so batching small
writes reduces index merging work. Files whose modification second overlaps
their last observation still get a content check. [SQLite FTS5](https://www.sqlite.org/fts5.html#the_automerge_configuration_option) · [SQLite page cache](https://www.sqlite.org/pragma.html#pragma_cache_size) · [Git timestamp checks](https://git-scm.com/docs/racy-git)

## Profiling

`cargo build --profile profiling` builds a release binary with debug symbols and no
LTO, for perf, [samply](https://github.com/mstange/samply) or Instruments. On Linux,
perf needs `kernel.perf_event_paranoid` at 2 or lower for an ordinary user; that is
a machine-wide setting, so change it only on your own machine. Add
`RUSTFLAGS="-C force-frame-pointers=yes"` for cheaper, more reliable call stacks.

## Rules that keep it fast

These come from measured fixes (see the changelog entry "Searching is faster"):

- **Never copy text to compare it.** `text.to_lowercase().contains(query)` in a
  filter copies every chat, model description and document on every keystroke.
  Use `sovra_core::text_search::Needle` (the query lowercased once, texts read in
  place) and `cmp_ignore_case` for sorting.
- **Do not look up what you already have.** Filtering then calling a linear
  `model(&key)` for each result is quadratic; use `ModelsState::filtered_models`,
  which returns each match with its details.
- **Do not sort what a set will order.** Facets go into `BTreeSet`s, so they use
  the unsorted matches.
- **Render reads, it does not copy.** Views redraw on every event batch. Borrow
  shell state, or copy only what is drawn (`ArtifactsView::list_data`), never a
  whole library, contact book or catalog.
- **Return borrowed text when nothing changes.** `hide_memory_citation_tokens`
  returns a `Cow` and copies only replies that hold citation tokens.

- **Keep the front of a request to an AI the same.** An AI service, on this computer
  or online, goes on from the part it has already read, up to the first difference.
  Anything that changes from one message to the next goes through
  `admission::lead` as `now`, which places it in one note directly before the
  person's message. Instructions, tools and earlier messages stay byte for byte the
  same; the test `everything_before_the_new_message_reads_the_same_as_last_time`
  checks it.
  A small AI is different: with the note there it lost the thread of the chat. For one
  under 20 billion parameters the note stands after the instructions and tools and
  before the chat (`NotePlace` in `admission.rs`, with the measurements). Try a change to
  what an AI is sent on a small one, and compare the answers as well as the time.
  Most services keep what they have read by themselves. For Claude through OpenRouter,
  `prompt_cache.rs` asks for it once a message uses tools: [keeping costs 1.25 times
  the price and reading it again a tenth](https://openrouter.ai/docs/features/prompt-caching),
  so a message answered in one step is not charged more.
- **Search once a message, check on every step.** A message is several model calls.
  Folder passages and saved details are found once and only their right to be read is
  checked again (`file_index/evidence.rs`).
- **One clock for what moves by itself.** An animation redraws its view with
  everything around it for each of its steps. A busy sign uses `design::spinner` or
  `design::status_icon`, and anything else that repeats uses `design/moments.rs`: they
  all change at the same moments, and nothing runs once they are off the screen. Do not
  use `with_animation(..repeat())` or `Spinner` on a page; both redraw it on every
  frame of the screen.
- **Draw what is near.** Chat uses GPUI's `list`, which builds only the rows near what
  is on screen. A phone reads a coding conversation whole, so its far rows are put away
  instead (`code_view/rows.rs`): an empty box of the row's height, which says what the
  drawn row said in the frames a phone or a testing tool reads. A row that changes by
  itself or can be answered from anywhere is always drawn. Whatever changes a row's
  looks belongs in its `Looks`, or the old row stays. An ordinary long list on a page
  uses `near_rows.rs`: far rows are empty boxes there too, and all of them are drawn in
  the frames that somebody reads ([Other pages](#other-pages)).
- **What stands beside the chat keeps its looks.** The sidebar and the workflow pane are
  drawn through `drawn_when_told` in `shell.rs`: they are built again when they or the
  shell are told of a change, not for each letter typed or word that arrives beside them.
  A pane that shows something another view holds has to observe that view
  (`_workflow_pane_changes`). While a screen reader is connected they are built every
  time, because what GPUI takes over from the last frame is not in what it tells the
  screen reader.
- **Say what an event changes.** `redraw` in `shell.rs` lists the events that arrive
  many times a second and what they change. A new event of that kind belongs there. A
  terminal's output is drawn only where that terminal is on show
  (`CodeView::terminals_drawn`), a coding agent's words only while Code is in front, and a screen that looks the same is not sent again. A
  request of a phone or a testing tool draws nothing by itself: its answer draws the
  window, and so shows it as it is then. The tests are in `workflow_panel/redraws.rs`.
- **Nothing runs while nothing happens.** A timer that has nothing to do waits
  longer, and a scan reads again only the files that changed
  (`cli_activity/remembered.rs`). Hardware is opened by the page that needs it. Laya,
  about 1.3 GB, is in memory only while it sorts messages (`let_idle_laya_go` in
  `models.rs`).
- **Save a long chat seldom while a reply is made.** A save writes the whole chat. The
  person's message, the end of a reply, a failure and **Stop** are saved at once. Between
  the steps of a reply the runtime writes the newest copy at most every 5 seconds, or ten
  times as long as the last save took (`Steps` in `chat_history.rs`, the rule of
  `code/saving.rs`). It writes a waiting copy before the saved chats are loaded, before a
  workflow writes in that chat or the chat is deleted, and before Sovra closes or locks. A
  phone that reads a saved chat can be that far behind. The window never holds a copy back
  itself: when Sovra is told to stop, nothing asks the window first.
- **A copy of a chat shares its messages.** `ChatMessage` holds what is in it behind an `Arc`,
  so the chat on screen, the same chat in the list and the copy sent away at each step hold
  every message once. A message takes its parts for itself when it is written to while a copy
  of it is around. Look before you write where a whole chat is gone through: `iter_mut()` alone
  copies nothing, `&mut message.widgets` does (`stop_unfinished_boards` in `workspace.rs`).

| Benchmark (median, one laptop) | Before | After |
| --- | --- | --- |
| `models_facets` | 5.69 ms | 0.25 ms |
| `models_search` | 3.03 ms | 0.29 ms |
| `models_sort_by_name` | 2.96 ms | 0.12 ms |
| `history_search` | 3.60 ms | 0.28 ms |
| `artifacts_search` | 2.17 ms | 0.10 ms |

A frame at 60 Hz has 16.7 ms for everything, so each of these used to take a fifth
to a third of one on its own.

Redraws of the Code page with 500 rows in half a second, counted by the headless test
`words_in_a_long_coding_conversation_are_drawn_together`:

| While | Before | After |
| --- | --- | --- |
| The helper thinks | about 35 | 6 |
| Fifty words arrive | 132 | 15 |

One redraw of the Code page in a window of 1280 by 820, median of 30, with this
repository's crates built with `opt-level = 2`. Both columns come from the same build on
one Linux development machine, with far rows drawn and put away:

| The conversation | All drawn | Far rows put away |
| --- | --- | --- |
| Empty | 1.6 ms | 1.6 ms |
| 300 requests | 20.5 ms | 3.6 ms |
| 300 answers | 108.6 ms | 4.3 ms |
| 300 steps | 22.5 ms | 4.4 ms |

## Building a workflow by chat

`workflow_live::a_whole_building_is_timed` sends one chat through a real AI in Ollama: a
question, the wish for a workflow, **Build it** on its plan, three changes, and two more
questions in between. It prints what the person waits for in each turn, and for each request how many
tokens the AI still had and how many it read. `workflow_live::a_real_ai_plans_and_builds`
does 20 tasks and says how many workflows came out right. The first lines of
[`workflow_live.rs`](../crates/sovra-runtime/tests/workflow_live.rs) say how to run them.
The numbers below are of a workflow that is built from a plan on a card. One that is built
at once has no turn for the plan.

qwen2.5-coder 7B on one development machine, the middle of three runs. "Before" is the
same program with the changes below switched off:

| Turn | Before | Requests, tokens read | After | Requests, tokens read |
| --- | --- | --- | --- | --- |
| "Count the files …, ask me …, show me …" | 1.9 s | 2, 402 | 1.4 s | 1, 133 |
| **Build it** | 6.0 s | 2, 3,087 | 3.7 s | 1, 319 |
| "Start it every Monday at ten." | 2.1 s, not done | 1, 2,642 | 6.2 s, done | 3, 1,285 |
| "Save the number in a note as well." | 1.1 s, not done | 1, 26 | 8.7 s, done | 3, 1,346 |
| "Take the note out." | 1.6 s, not done | 1, 71 | 11.0 s, done | 5, 1,792 |
| A question between the changes | 6.3 s | 1, 9,341 | 1.6 s | 1, 633 |
| A question after them | 1.1 s | 1, 88 | 1.5 s | 1, 438 |

qwen3-coder 30B on the same machine, one run each. Other programs kept the processor busy,
so look at the tokens before the seconds:

| Turn | Before | Requests, tokens read | After | Requests, tokens read |
| --- | --- | --- | --- | --- |
| "Count the files …, ask me …, show me …" | 15.7 s | 3, 3,912 | 16.2 s | 2, 3,273 |
| **Build it** | 20.8 s | 2, 3,389 | 16.7 s | 1, 2,856 |
| "Start it every Monday at ten." | 15.5 s | 2, 3,450 | 24.7 s | 2, 3,526 |
| "Save the number in a note as well." | 21.6 s | 2, 3,470 | 29.7 s | 2, 1,120 |
| A question between the changes | 35.9 s | 1, 11,646 | 10.6 s | 1, 765 |
| "Take the note out." | 27.4 s | 2, 3,883 | 12.1 s, not done | 1, 538 |
| A question after them | 39.3 s | 1, 11,824 | 4.7 s | 1, 570 |

What was changed for it:

- **What changes stands in one note.** The plan and the workflow stood among the
  instructions, before the tools and the whole chat, so an AI read everything again after
  every change. Now the instructions of a kind of turn read the same in every chat
  (`TurnFacts::told`), and the rest travels in the note that already carries the time and
  saved details (`FactsNote`).
- **Sovra says that the plan is on its card,** and that the workflow is made. An AI on the
  person's computer needed another request to say so. This holds for replies in English,
  and after **Build it** only when one call put in a step for every line of the plan.
- **How a step is written is not sent while a plan is asked for.** It is most of what the
  workflow tools say, and a plan holds no steps.
- **A reply that goes round in circles is stopped** at its third time. One ran to 4,096
  tokens and took 150 s.

The note is read again with every message, about 400 tokens while a workflow is open. So a
question after another question takes no less than before. A change takes the 7B longer
than before, because now it is made. Before, the reply said so and nothing had changed,
three times of three
([a change that was only claimed](workflow-internals.md#a-turn-for-a-workflow-has-these-tools-and-no-others)).

Right workflows, of 20 tasks done three times each with the 7B, and once each with the 30B:

| | Before | After |
| --- | --- | --- |
| 7B, right of 60 | 39 | 43 |
| 7B, calls that were refused | 11 | 3 |
| 7B, tokens in | 386,339 | 293,399 |
| 30B, right of 20 | 16 (an earlier run) | 16 |

The replies of one AI to the same words hardly differ, so three right or wrong are often
one task. Four runs of nearly the same build gave 41 to 43, so take 39 and 43 for almost the
same. The 30B was not run again after the last changes to how a reply is read.

Tried and left out, each because fewer workflows came out right:

- The note right before the message for a small AI too: 29 of 60.
- The call shown in the instruction for a change, so that no step comes alone: "Ask me
  before the notification" came out right in 8 of 8 replies, and "also list this folder"
  in none of 8, where it was 8 of 8 without. Sovra asks again after a lone step in its place.
- One list of tools for every kind of turn: two of three presses of **Build it** made
  nothing.
- Fewer tools on the turn that fills a workflow: 21 and 23 of 48 replies right, with 25
  of 48 as it is.
- The change asked for without the conversation from the start, in place of only after a
  claim: a first draft came out right in 6 of 24 replies. An answer to the AI's own
  question brought a change in 6 of 12, and in 12 of 12 with that question kept, which is
  how it is done.

## At rest

What one Linux development machine used while Sovra stood open and nobody touched it.
Both columns are development builds with an empty data folder and the same clicks,
measured over a minute. "Before" is version 0.66.0. The numbers are a share of one
processor core.

| Page | Before | After |
| --- | --- | --- |
| Chat, first run with its tour | 11.9% | 3.4% |
| Chat | 10.1 to 12.1% | 2.2% |
| Code, no conversation | 4.9 to 5.1% | 1.3 to 1.4% |
| Models | 5.8% | 1.6% |

On the Chat page the memory in use went from about 780 to 590 MB, and what was written
to the disk from 2.2 to 0.2 MB a minute.

Two things remain. On X11 the window system wakes the program about every 8 ms, which is
in GPUI. After **Training** has been opened once, the graphics library keeps one thread
that wakes many thousands of times a second (6% on Training, 8% on Chat) until Sovra is
closed; it has no public way to stop it.

### Looking for other coding agents

Sovra looks every 5 seconds for Claude, Codex, Grok, Antigravity, Gemini and OpenCode in
the open projects, also while nobody looks: notifications and paired phones need it. One
look in a made-up home folder where nothing changed, with 100 projects of three worktrees
each, 256 Claude jobs and 300 saved sessions of each program, in a development build on one
busy Linux machine with 940 processes:

| One look | Before | Now |
| --- | --- | --- |
| Files and databases opened | 1,418 | 2 |
| Git started, in the measured minute | 100 times | 0 |
| Processor time, Git included | 200 to 240 ms | about 60 ms |

What keeps it that way, in `crates/sovra-runtime/src/code/terminal_agents/`:

- **A file is read again only when its size or times changed** (`cli_activity/remembered.rs`),
  and a folder is listed again only when a name came or went. One that changed in the last
  2 seconds is read every time.
- **A database is asked again only when somebody wrote to it** (`databases.rs`), or when
  that was less than 30 seconds ago. An answer that was refused or cut short is never kept.
- **Git is asked about worktrees only when `HEAD`, the list of worktrees or a worktree's
  folder changed** (`discovery/worktrees.rs`). That is looked at every 30 seconds, as often
  as Git was started before. Git also goes by settings Sovra does not look at, so it is
  asked every 10 minutes in any case, and at once when the person does something.
- **Labels are checked for secrets once**, until they change (`labels.rs`).

About 9 of the milliseconds are Linux saying which programs run. The tests in
`tick_tests.rs` hold the number of files, those in `worktrees.rs` how often Git starts and
that every kind of change is seen. To measure it again, which takes a minute:

```sh
cargo test -p sovra-runtime --lib tick_tests::what_a_look_costs -- --ignored --nocapture
```

## Memory on Linux

Sovra uses [jemalloc](https://github.com/tikv/jemallocator) on Linux
(`crates/sovra-app/src/allocator.rs`). The system's allocator keeps a pool for almost every
thread and hands little of it back. A Sovra that had been open for four hours with 134
threads held 2.2 GB in 126 such pools. Now all threads share four pools, and freed memory
goes back to the computer after a second. The settings are in
[.cargo/config.toml](../.cargo/config.toml). macOS and Windows keep the system's allocator;
they were not measured.

An optimised build of the engine without its window, on one Linux machine: read a folder of
4,990 files, then sixteen times save 250 chats of 40 messages, load the chat list, search 24
times, change a third of the files and read those again.

| | System's allocator | Now |
| --- | --- | --- |
| Memory held afterwards | 431 MB | 194 MB |
| Highest moment | 735 MB | 587 MB |
| Processor time | 176 s | 186 s |
| One search, on average | 75 ms | 81 ms |

The whole app shortly after it opened, in a development build: about 151 instead of 205 MB
of its own memory. The program grows by half a megabyte.

It answers `malloc` and `free` for the whole program: Sovra's Rust code, SQLite and every
library the program loads. With only Rust's memory on it, a window with one connected folder
and a growing 8 MB log went from 183 to 494 MB in nine minutes, because each of the engine's
threads that saves a file fills a pool of its own with SQLite's memory. With all of it, the
window held 158 MB after reading that log five times. Chrome
([its allocator](https://chromium.googlesource.com/chromium/src/base/+/refs/heads/main/allocator/README.md)),
Opera and Firefox do the same on Linux, in the same process as the graphics driver.

What still grows is the database's own write buffer, by as much as is saved, until Sovra is
closed. **Do not make it smaller** through `surrealkv_max_memtable_size` with SurrealDB 3:
each time the buffer is full, the save that filled it is lost if Sovra is killed before the
next one is written ([surrealkv #428](https://github.com/surrealdb/surrealkv/issues/428)),
and a smaller size on an existing folder lost 268 of 300 chats' newest version in a test.
[The database](roadmap.md#the-database) on the roadmap says what a newer engine changes.

## Workflow screens

The pane beside the chat and the **Workflows** page, in headless tests of a development
build on one Linux machine. The first four rows are how often something was built, which
does not depend on the machine. The times are processor time, one after the other on the
same machine. They were taken before the pane became one picture and were not taken again
since. How often something is built is held by the tests in `workflow_panel/redraws.rs`.

| While | Before | After |
| --- | --- | --- |
| A step runs in sight: windows built in a second | 44 | 13 |
| A letter is typed in the message box: panes built | 1 | 0 |
| A word of an answer arrives: panes built | 2 | 0 |
| Nothing happens, also after a run, or with 500 workflows on the page: windows built | 0 | 0 |
| A step runs in sight, for a second | 282 ms | 105 ms |
| A letter in the message box | 10 to 16 ms | 3 to 5 ms |
| A word of an answer | 16 to 20 ms | 8 to 10 ms |

Whatever moves on a running step moves with the turning icons, on their clock. While a run
waits for an answer nothing is built.

What was measured and left as it is:

- The picture builds only what is in sight: 5, 50 and 200 steps take about
  the same time for one frame of scrolling, zooming or dragging (9 to 14 ms). The layout
  is worked out once for each change of the workflow (7 ms for 200 steps), never for a
  frame.
- Opening a workflow takes about 20 ms with 5 steps and 50 ms with 200, in two frames.
- **Past runs**, the **Workflows** page and the menu under `/` build every row, also
  those out of sight, which a phone or a testing tool can read. One redraw of the runs
  takes 13 ms with 20 runs, 18 ms with 50 and 45 ms with 200, the most that are kept. The
  page takes 9 ms with 10 workflows, 27 ms with 100 and 113 ms with 500. The menu takes 15
  to 21 ms with Sovra's own skills and 30 to 45 ms with 100 workflows more. Should that ever
  be too slow, `near_rows.rs` shows the way.

## Other pages

Every page with a lot in it: 300 projects with 200 tasks each, 600 chats, 2,000 saved
documents, 256 skills (the most there may be), 100 schedules with 200 runs (the same), a
group with 2,000 notes, 2,000 models, 1,000 people and a knowledge map of 5,000 points.
Milliseconds of processor time for one of each, in headless tests on one Linux machine
with this repository's crates built with `opt-level = 2`. A frame has 16 ms. Take them
again with

```sh
CARGO_PROFILE_TEST_OPT_LEVEL=2 cargo nextest run -p sovra-ui --lib page_costs \
  --run-ignored all --no-capture
```

| Page | Open | Redraw | Letter typed | Word of an answer |
| --- | --- | --- | --- | --- |
| Skills | 89 → 14 | 92 → 11 | 21 → 7 | 0 |
| A board, beside its chat | 40 → 20 | 44 → 14 | 47 → 13 | 43 → 12 |
| List of projects | 35 → 9 | 37 → 7 | 39 → 6 | 36 → 0 |
| Schedules | 34 → 16 | 37 → 12 | | 0 |
| One project, beside its chat | 7 | 6 | 4 | 3 |
| Artifacts | 10 | 11 | 7 | 0 |
| Knowledge | 3 | 3 | 2 | 0 |
| Knowledge, 50 saved details | 34 | 17 | | 0 |
| Knowledge, people | 7 | 7 | | 0 |
| Knowledge map | 54 | 26 | | 0 |
| Group, what is shared | 55 | 9 | 7 | 0 |
| Models | 5 | 5 | | 0 |
| Every model | 34 | 4 | 6 | 0 |

The letter is typed in the page's search box or, beside a chat, in the message box. Two
numbers with an arrow are before and after; the other pages were not changed. To open a
group or every model takes one more click, which is in the number.

- **The four slow pages built every row for every redraw**, and everything redraws them: a
  letter, a word that arrives beside them and the blinking of the text cursor. They now
  build the rows on screen and one page above and below (`near_rows.rs`). The rest are
  empty boxes as tall as the rows are, or as rows usually are until they were on screen.
- **Whoever reads the whole page still gets it.** Everything is built in the frames that a
  phone or a testing tool reads, and always while a screen reader is connected. The Tab
  key goes on from row to row, because the rows beside the one it came to are built, and
  so are the first and the last two.
- **The list of projects copied every project**, with every task and note in it, and went
  through all chats for each. It now takes the name and the counts.
- **While a new, empty chat was open, each word of an answer in another chat redrew the
  whole window**, whatever page it showed. Now only a page with that empty chat on it.
- **What was measured and left as it is:** the knowledge map with 5,000 points takes 26 ms
  for a frame, and draws only while it is moved or touched. A page of 50 saved
  details takes 17 ms. **Artifacts** goes through everything it has for each redraw but
  builds only one page of cards. While nothing happens, none of these pages draws.

How many rows are built, and that a screen reader is told all of them, is held by the tests in
`page_costs.rs`.

## Long chats

What a chat costs the window by how many messages are in it. Half of them are questions, and
the answers have code, tables, lists and pictures. A piece is one or two words of a reply, and
a step is one line more in its record of steps. Both include drawing the window. Processor time
on one Linux development machine, the mean of 400 pieces, 100 steps, 60 letters and 10 changes
between this chat and a short one, with this repository's crates built with `opt-level = 2`.
Each number is the median of four such runs. "Before" is version 0.83.1.

| What happens | 20 messages, before | 2,000 messages, before | 20 messages, after | 2,000 messages, after |
| --- | --- | --- | --- | --- |
| A piece of a reply arrives | 2.6 ms | 6.8 ms | 2.7 ms | 2.7 ms |
| A step of a reply arrives | 3.4 ms | 7.7 ms | 3.6 ms | 3.7 ms |
| The chat is opened, or left for a short one | 17.8 ms | 29.0 ms | 17.9 ms | 17.7 ms |
| The first message after Sovra was started | 6.5 ms | 17.4 ms | 7.0 ms | 8.4 ms |
| A letter is typed | 1.0 ms | 1.1 ms | 1.0 ms | 1.0 ms |

Three things went through the whole chat:

- Each step made two copies of all messages, one for the list of chats and one to be saved.
  They share the messages now. A copy of 2,000 messages takes 0.02 ms and not 0.5 ms.
- Each piece asked whether a plan for a workflow was still to come, which reads every message
  of the person back to the first one: 1.8 ms each time. That is asked now only about a message that
  needs an app (`AppsInChat::now`).
- The first message after a start tried each number for its name against all messages. The
  names are now gone through once (`next_free` in `workspace.rs`).

What a piece costs now is drawing the rows near what is on screen. Two things still take
longer in a longer chat. Sending a message reads the chat back to see whether it is about a
workflow. While a workflow is open beside the chat, each drawing of the window asks the same:
0.8 ms each time in a chat of 2,000 messages without a word of a workflow (it was 1.8 ms).

Measure it again with

```sh
CARGO_PROFILE_DEV_OPT_LEVEL=2 cargo test -p sovra-ui --lib -- --ignored --nocapture what_a_long_chat_costs
```

The tests that count the work are `what_is_saved_at_each_step_holds_the_earlier_messages_once`
in `chat_view/long_chats.rs`, `a_reply_copies_no_message_but_itself` in `workspace.rs` and
`the_whole_chat_is_gone_through_only_for_a_message_that_needs_an_app` in `apps_in_chat.rs`.

## Chats with pictures

A chat is saved whole, over and over while a reply is written, and every picture in it has a
small preview that is saved with it. One chat of 100 messages in a database on disk, the
middle one of 15, in a development build on one Linux machine:

| | No pictures | 20 pictures before | 20 pictures now |
| --- | --- | --- | --- |
| Size of what is saved | 68 KB | 2,860 KB | 1,113 KB |
| Saving it | 4 ms | 138 ms | 87 ms |
| Reading it | 1 ms | 116 ms | 63 ms |

The preview of 40 KB was saved as a list of numbers, one for each byte. Now it is text
(`files/saved_picture.rs`), under another name, so that a Sovra from before the change still
opens the chat and only leaves the previews out. The old form is still read. Measured with
`what_whole_chats_cost` in `sovra-store-surreal`, which also reads the chats of a large
project: 200 chats of 100 messages take 0.08 to 0.1 seconds. That happens once when a project
is opened, so it stays as it is.

## Follow-up messages

The time to the first word of the same four short questions, asked in the app one after
another. The AI was qwen2.5-coder 7B in Ollama on one development machine, with about
10,000 tokens a message, nearly all of them Sovra's instructions and tools. "Before" is
version 0.66.0.

| Message | Before | After | Tokens it did not read again |
| --- | --- | --- | --- |
| First | 7.1 s | 6.0 s | none |
| Second | 7.0 s | 0.6 s | 9,401 of 9,903 |
| Third | 7.0 s | 0.6 s | 9,401 of 9,932 |
| Fourth | 6.9 s | 0.9 s | 9,401 of 10,195 |

After each message Sovra also asks once what to remember. It used to ask three times.

With two small folders connected, 0.66.0 refused every question to this AI: "This request
cannot fit the selected model's input budget". It guessed the size of a request too high.
Now it goes by the size the AI itself reports, and answers from the folders.

## Looks of a phone at the chats

A connected phone asks for the list of chats and for the open chat every 1 to 20 seconds. A
chat is saved whole, in one row, so reading its row is reading everything said in it. How many
chats are read and parsed, counted in the store with 200 saved chats:

| Look | Before | Now |
| --- | --- | --- |
| The list for the first time after Sovra opens or is unlocked | 200 | 200 |
| The list again, nothing written since | 200 | 0 |
| The list after something was written in one chat | 200 | 1 |
| The open chat again, nothing written since | 1 | 0 |
| The open chat after something was written in it | 1 | 1 |

- **What was read for the last look is kept in the store** (`shown_chats.rs`): the lines of the
  list, and the one chat that was opened last. It belongs to the opened database and goes with
  it when Sovra locks.
- **Whatever writes a chat goes through `writing_chat`**, which makes the next look read that
  chat again. A new statement that changes `chat_thread` has to go through it too. The time a
  chat was changed is no proof that it is the same: two changes can share one.
- **What was read while the chat was being written is not kept**, nor what a look read that
  began before a save and ended after it.
- When the chat that was written is now the newest and was listed before, only its row is read.
  Otherwise the store asks once more which chats are listed. The database then goes through
  all their rows, but the text in them is neither handed over nor parsed.
- `whatever_happens_to_the_chats_a_phone_is_told_the_same_as_before` compares the answers, to
  the byte, with those worked out from whole chats.

A look at the coding agents no longer copies the whole board first, nor the names of shared
files only to count them.

## Workflows between the window, the phone and the files

What a press on a workflow takes until its answer is there, on one Linux development
machine in the build `cargo xtask dev` makes, with other work going on beside it. Each
number is the middle one of eleven, but the first list after Sovra opens was timed once.
"Before" is the first version with workflows.

| Press | Before | After |
| --- | --- | --- |
| List, 20 workflows of 5 steps | 2.1 ms | 0.4 ms |
| List, 200 workflows of 5 steps | 10.8 ms | 1.4 ms |
| Open one of 200, 5 steps | 11.5 ms | 0.8 ms |
| Open one of 20, 200 steps | 44 ms | 22 ms |
| Change a field, one workflow of 5 steps | 6.2 ms | 3.0 ms |
| Change a field, one of 20 with 50 steps | 30 ms | 21 ms |
| Change a field, one of 20 with 200 steps | 116 ms | 49 ms |
| Turn off, one of 200 | 11.6 ms | 1.3 ms |
| `/its-name` until the run is there, one of 200 | 83 ms | 8 ms |
| First list after Sovra opens, 200 workflows of 5 steps | 0.41 s | 0.28 s |
| First list after Sovra opens, 200 workflows of 50 steps, 5 versions of each | 3.0 s | 1.2 s |

What made the difference:

- **The desk went through every workflow for every message**, also for one that only
  reads, to see whether a shortcut had changed. It now does so only when a shortcut may
  have (`names_in_doubt` in `workflow_desk.rs`). A phone asks every second or two and a
  start sends several messages, so they felt it most.
- **The checker looked at each text letter by letter**, and for sixteen names of a
  password in each. Most texts are plain and hold none. A workflow of 50 steps is checked
  in 2.1 ms instead of 6.0 and hashed in 0.33 instead of 1.04. `serde_json` writes the
  canonical form now. A test holds it, byte for byte, against the writer it replaced.
- **A list of a folder asked the disk about every file**, though it holds only the first
  500 names. For 50,000 files it takes 65 ms instead of 240.

How often each part runs for one change of a person: the workflow is read twice (from
where it is kept, and once more to see that what will be written reads back the same),
checked twice (before the change is accepted and for the screen), hashed three times and
written once, with one more write for the desk's record when who changed it is new. When
another version of it is in use, that one is read and hashed too. None of that grows with the
number of workflows. What is written does grow with the versions that are kept, because
they are saved together: 6 KB for one version of 5 steps and 2.4 MB for 100
versions of 50 steps. That takes 0.1 seconds for each change in a development build,
nearly all of it for writing the text of the versions as JSON.

A look of a phone with 100 workflows and 1,000 runs, the quickest of two rounds in which
both versions took turns:

| Asked for | Before | After | Answer | Answer when nothing changed |
| --- | --- | --- | --- | --- |
| The list | 12.2 ms | 8.9 ms | 41,420 bytes | 44 bytes |
| One workflow | 3.4 ms | 2.4 ms | 1,752 bytes | 44 bytes |
| One run | 5.7 ms | 2.8 ms | 1,693 bytes | 44 bytes |
| The questions | 0.8 ms | 0.7 ms | 724 bytes | 44 bytes |

The questions cost the same as before: that difference is within what two rounds differ.
The answer is worked out in full each time and compared with what the phone holds. For a
phone that looks at the list every second that is about one hundredth of a processor core.

Tried and left out, because nobody would notice:

- Judging a folder with fewer questions to the disk. Each file step asks about 800 times
  whether its folder is closed, which takes 1.2 ms and could take 0.5. A copy or a move
  takes 8 to 20 ms, nearly all of it for waiting until the disk has what was written.
- Letting the system copy a file (`copy_file_range`). A copy of 1 GB takes 3 to 7 seconds,
  after how busy the disk is. Copying it with `dd` takes 2.5 to 4.3 and with the system's
  own copy 5 to 11, because the disk is what takes the time. The file would also have to be
  read once more for its mark. A move of 1 GB on the same disk takes half a second.

Measure it again with:

```sh
cargo bench -p sovra-core --bench workflows --profile dev
cargo nextest run -p sovra-runtime --test integration --run-ignored only --no-capture workflow_desk_timings::
cargo nextest run -p sovra-runtime --test integration --run-ignored only --no-capture how_long_a_look
cargo nextest run -p sovra-files --run-ignored only --no-capture workflow_files::tests::timings
```

The second and the last write to the temporary folder. Where that is in memory, set
`TMPDIR` to a folder on a disk, or the files say nothing about one.

## Saving with local encryption on

The database is in memory then, and what is on the disk is encrypted. Up to 0.78.2 every save
wrote all of it again, so a save took longer the more Sovra remembered. Now a save adds only
the rows that changed to a second file, and the whole one is written again when those have
grown as large as it is, and when Sovra locks or closes. One saved entry of a workflow's run,
the middle one of eleven, in an optimised build on one busy Linux development machine, with
facts of about 1 KB that each have a vector of 768 numbers:

| Saved facts | Size of the encrypted file | Before | Now | Not encrypted |
| --- | --- | --- | --- | --- |
| 0 | 15 KB | 4 ms | 4 ms | 1 ms |
| 200 | 3.8 MB | 77 ms | 5 ms | 2 ms |
| 2,000 | 36 MB | 0.5 s | 7 ms | 2 ms |
| 10,000 | 179 MB | 2.9 s | 4 ms | 4 ms |

- **It stays that way.** After 1,000 more entries one took 4 to 6 ms.
- **Writing everything whole takes as long as a save did before:** 0.1 s with 200 facts and
  2.6 s with 10,000. It happens after the changes have grown by the size of the whole file (4 MB
  at least), so all of them together write about twice what they hold.
- **Opening fills the database again**, from the text it was written down as. The rows are
  read on four threads and handed over as values (`loading.rs`), and not as one text of up to
  hundreds of megabytes. The rest of the time goes to the indexes. The middle one of five, each
  in a program of its own:

  | Saved facts | Before | Now | Most memory in use before | Now |
  | --- | --- | --- | --- | --- |
  | 200 | 0.20 s | 0.14 s | 110 MB | 112 MB |
  | 2,000 | 1.8 s | 1.2 s | 320 MB | 240 MB |
  | 10,000 | 10 s | 6.4 s | 1.2 GB | 0.73 GB |

- The test `what_an_entry_costs_with_encryption_on` measures all of this. It leaves out the
  encryption itself, and it has to run on many threads, as the app does: the database goes on
  building its index of vectors beside what is measured. How it works:
  [Workflow internals](workflow-internals.md#with-local-encryption-on).

## Schedules

`cargo bench -p sovra-core --bench schedules` times a full schedule book: 100 tasks
and the 200-run history cap. On one Linux development machine (Criterion medians):

| Operation | Before | After |
| --- | --- | --- |
| Idle tick (runs at least once a minute) | 0.49 µs | 0.49 µs |
| Header figures (`compute_stats`) | 0.89 µs | 0.89 µs |
| 30-day timeline (`timeline_marks`) | 46.8 µs | 21.6 µs |
| Snapshot sent to the page | 24.8 µs | 24.8 µs |
| Saving the book as JSON | 85.3 µs | 85.3 µs |
| Reading five cadence phrases | 2.2 µs | 2.2 µs |

The timeline looked up each run's task by scanning every task; one lookup table
halves it. The rest is far below a frame, so the scheduler's real latency risk was
waiting: a scheduled web search used to hold up every other task while it ran.

## Running workflows

What one run costs beyond the work of its steps, on one Linux development machine
that was busy with other builds, in the profile `cargo xtask dev` uses. "Before" is
version 0.66.0 with workflows. The steps do nothing unless it says otherwise, so the
time is Sovra's own. Each figure is the middle of several rounds taken in turns.

| A run of 200 steps | Before | After |
| --- | --- | --- |
| By itself | 3.3 s | 2.6 s |
| Opened on the screen and on its list | 4.1 s | 2.9 s |
| Processor time for that | 3.7 s | 2.0 s |
| The same with 50 ms steps, processor time | 6.3 s | 3.3 s |
| Entries of its journal read to show it, 50 ms steps | about 26,600 | 402 |

- **A step is two saves**: that it begins, and what came of it. Each waits for the disk,
  4 to 8 ms, so they are most of a step's 11 to 13 ms. They stay two: a step is saved
  before it is done. A step costs the same at the start of a run and at its end.
- **What never changes is worked out once.** Every entry had the whole workflow written
  out and hashed again to see that it was still the same version. With 200 steps, working
  out what is next took 5 to 7 ms each time and takes less than 1 ms now (`KnownVersion`).
- **A run is read on, not read again.** Each time the window is told of a run, only the
  entries that are new are read, once for every part of the screen that shows it
  (`Reads`, `read_back.rs`).
- **Nothing polls between a person and a step.** From pressing **Run** to the first step
  is about 30 ms, and from **Yes** to the next step about 25 ms. The window hears of it
  some 150 ms later, because news is gathered that long and told together.
- **Opening Sovra does not wait for old runs.** No journal is read for them. A newly
  started program had the database open after 0.9 to 2.4 s, with 1,000 runs kept as with
  100. The rows of the list followed within 0.1 s for one workflow, and mostly within
  0.5 s for 100.
- **At rest** with 20 workflows, ten of them switched on, one question a minute goes
  to the database and nothing is written.

The tests `a_run_that_is_shown_as_it_grows_is_read_on_from_where_it_was` and
`a_run_on_several_parts_of_a_screen_is_read_once_each_time_they_are_told` count the
readings. How it works: [Carrying a run](workflow-internals.md#carrying-a-run) and
[What a screen is told](workflow-internals.md#what-a-screen-is-told).


- [The Rust Performance Book](https://nnethercote.github.io/perf-book/): benchmarking,
  profiling, heap allocations and build configuration.
- [RustTraining: benchmarking](https://microsoft.github.io/RustTraining/engineering-book/ch03-benchmarking-measuring-what-matters.html):
  why statistical harnesses beat `Instant::now()`, and CI noise.
- [Divan](https://nikolaivazquez.com/blog/divan/): the harness and its sample scaling.
