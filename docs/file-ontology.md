# File understanding and live folder reading

How Sovra decides **what a file is**, **what it is about**, and **what a person sees while a
folder is being read**.

Code: `crates/sovra-core/src/file_index/ontology.rs` (taxonomy),
`crates/sovra-core/src/file_index/live.rs` (wording and estimates),
`crates/sovra-files/src/index/scan*` (parallel reader), and
`crates/sovra-ui/src/file_index_view/live.rs` (panel).

## Layered model

| Layer | Question | Stored as | Standard it maps to |
|---|---|---|---|
| Format | What bytes are these? | IANA media type per saved version (`index_versions.mime`) | [IANA media types](https://www.iana.org/assignments/media-types/media-types.xhtml) |
| Kind | What sort of thing is it for a person? | `FileKind` (15 concepts) | `skos:broader` → [DCMI Type Vocabulary](https://www.dublincore.org/specifications/dublin-core/dcmi-type-vocabulary/); `skos:closeMatch` → [schema.org](https://schema.org/CreativeWork) and [NEPOMUK NFO](https://www.semanticdesktop.org/ontologies/2007/03/22/nfo/) / NMO |
| Life area | What is it about? | `LifeArea` (11 concepts) | `skos:closeMatch` → [IPTC Media Topics](https://cv.iptc.org/newscodes/mediatopic?lang=en-GB) where a genuine match exists |
| Relationships | How do saved statements relate? | Knowledge graph (`file_index/graph.rs`): grounded in, part of, about, for project, depends on, related to, revises, is a, plus a domain property | Built-in names in `RelationKind`. Not PROV-O or NIE |

Each kind is shaped like [SKOS](https://www.w3.org/TR/skos-reference/): one `prefLabel`
(the only name shown), `altLabel`s (synonyms stored on the concept; search does not
match them), an optional `broader` link to a DCMI type, and `closeMatch` links to
schema.org and NEPOMUK. Life areas have a `prefLabel` and, where a genuine match
exists, one IPTC `closeMatch`. Nothing is stored as `exactMatch`. **Other files**
has no DCMI type. Kind follows Apple's Uniform Type Identifier idea of a conformance
chain: media type → kind → DCMI class, when a DCMI type is set.

### Classification rules

1. The detected media type decides. `image/*` is a photo, `text/csv` a spreadsheet, and so on.
2. The extension decides when the type is generic or missing (`application/octet-stream`),
   or when plain text is really code or data (`text/plain` + `.rs`, `.yaml`). Two names
   are exceptions: `.ts` is computer code even when the type looks like video, and `.key`
   is a slide show only when the type is a presentation or a zip package; otherwise it is data.
3. Whole words in the file name can turn a document, spreadsheet or picture into **Bills,
   receipts & statements**. Only a document can become **Forms & certificates**
   ("Invoice 2024.pdf", "passport-renewal-form.pdf"). A bill word wins if both match.
   Partial words never match ("billboard" is not a bill).
4. Life areas come from whole words and phrases in folder and file names ("Taxes 2024",
   "Holiday Spain"). The area with more matching cues wins; a tie uses the first area
   in the list. People already sort their lives this way, so it is an explainable first
   signal that needs no model. No cue means no guess.

All of this is pure, deterministic and unit-tested. Cue words cover English plus common
French, German, Spanish, Italian, Dutch and Portuguese terms, with and without accents.
Ambiguous words are left out on purpose (French *vol* is also "volume"; German *Rezept* is
both prescription and recipe), and compound words are not split ("Mietvertrag").
Wording in computer code, programs, zipped bundles and data files is not treated as
facts about the world. A relationship a table names outright still counts.

The taxonomy stores external identifiers and mappings in the source; it is not a
claim that external vocabularies have been copied wholesale. Review the actual
constants and dependency licenses when extending the taxonomy.

## Live progress (what a person sees)

On Files, the folder being read sits above the search controls. During a scan, the
current relative path and headline distinguish checking for changes, reading
contents, extracting searchable text, saving to the index, and checking for
removed files. While passages are saved, the path includes the passage number.
The most recently handled file is labelled "Last processed" when there is no
active path. The processed count includes reused files and files that could not
be read, not only newly saved text. After ten seconds without a change to the
counts or the active stage, the panel shows how long that has been and hides
the time estimate. A waiting folder with automatic updates on says "Waiting, … is
read first" while another folder is being read, and "Waiting to be read" when
nothing is. Automatic checks rotate among due folders after each scan.

| Rule | Why | Source |
|---|---|---|
| "Finding your files…" with an indeterminate bar while the walk counts, then "Reading, 1,204 of 5,000 files" with a determinate bar | Determinate when possible; never fake a percentage | [Apple HIG](https://developer.apple.com/design/human-interface-guidelines/progress-indicators), [NN/g](https://www.nngroup.com/articles/progress-indicators/) |
| Counts ("of 5,000 files") over bare percentages | Easier to understand | NN/g |
| Time left only after a warm-up, from a smoothed rate (EMA, α = 0.3), rounded generously ("About 4 minutes left", "Almost done") | Avoid Spotlight-style jumping estimates | [NN/g](https://www.nngroup.com/articles/progress-indicators/), [Eclectic Light on Spotlight](https://eclecticlight.co/2024/11/19/when-and-how-to-rebuild-spotlight-indexes/) |
| "What I've found so far" and "Your files seem to be about": icon, words and count, up to eight each | Waiting feels productive; mirrors Google/Apple Photos | [Google Photos](https://support.google.com/photos/answer/6193313), [Apple Photos](https://support.apple.com/en-gb/105081) |
| One calm line for problems plus **What could not be read** | No flashing alerts | [Dropbox forum complaints](https://www.dropboxforum.com/discussions/101001014/is-the-time-left-to-sync-view-removed-again/791495) |
| Headline is a polite status region; the bar carries an accessible name and value | Screen readers hear phase changes, not every count | [MDN progressbar](https://developer.mozilla.org/en-US/docs/Web/Accessibility/ARIA/Reference/Roles/progressbar_role), [MDN live regions](https://developer.mozilla.org/en-US/docs/Web/Accessibility/ARIA/Guides/Live_regions) |
| Cancel stays available; reduced motion uses a static bar (handled by the kit's `Progress`) | WCAG 2.2.2 pause/stop | [WCAG 2.2.2](https://www.w3.org/WAI/WCAG22/Understanding/pause-stop-hide.html) |
| A quiet stretch publishes about every 100 ms; a full batch does not wait for that timer | Not one event per file. Shared counters are sampled by the writer | [indicatif's 20 Hz cap](https://docs.rs/indicatif/latest/indicatif/struct.ProgressDrawTarget.html) as an upper reference, not a cap Sovra enforces |

## Parallel reader

```
walker (1 thread) ──bounded jobs (2×readers)──▶ readers (N threads) ──bounded outcomes──▶ writer (SQLite)
  finds files, opens changed ones               read, hash, extract                      batched transactions,
  counts "discovered"                           skip known versions                      bounded batches and live progress
       └────────────────── unchanged files and notices ──────────────────────────────────▶
```

- **An early count.** A folder that was walked to its end before starts with that total.
  Otherwise, or after its settings changed, a listing-only pass (no files opened) finds the
  total while reading is under way, so the determinate "1,204 of 5,000" bar appears almost at once instead of after
  the reading walk — which waits on the readers — reaches the end. The reading walk stays
  the authority for notices and completeness; both share one exclusion rule.
- **One walker.** Directory iteration is cheap next to extraction. Capability-relative,
  no-follow opens are kept; the bounded job channel caps open file handles.
- **One kind of place.** On Linux the walk, the early count and the change notifications
  compare the device of each folder with the one above it. Where it differs, the type of the
  file system decides: kernel views, images, networked and in-memory ones are left out, real
  disks are read ([the rule](../crates/sovra-files/src/index/mounts.rs)).
- **A size that is not true** ends the read after one extra byte, because the memory set aside
  for a file relies on that size. The file is reported as not read.
- **N readers** = available cores − 1, between 1 and 8. When the folder already has saved
  files, the walker and each reader open a read-only SQLite connection (WAL allows
  concurrent readers): the walker to recognise unchanged files, a reader to skip extraction
  when it finds contents that were saved before. A first scan does not open those
  connections. Without one, files are read and extracted, and the writer still checks.
- **Memory is bounded by bytes, not file count.** A reservation (the larger of source and
  extracted text) travels with each result until the writer has saved it, so readers, the
  channel and the batch share one budget: 512 MiB or the folder's document reading budget,
  whichever is larger. A single file larger than that cap may still be read alone. Output
  growth never waits (readers waiting on each other could deadlock); it may overdraw the
  budget briefly, which holds back new files.
- **One writer.** Until 512 files have been handled, batches hold up to 32 results; after
  that, up to 256. The writer also flushes when newly read source data in the batch reaches
  256 KiB, or when 100 ms has passed since the last progress update. Each file has a
  SQLite savepoint so a damaged file cannot roll back its neighbours. Notices are flushed
  before each progress event. In a first scan **What could not be read** therefore matches the counts on
  screen. In a later one a notice that is found again stays where it is, and those of the
  last scan that were not found again are removed when the scan ends.
- **Large text files** (at least one third of the 4 MiB chat document cap, sniffed from the
  first 8 KiB) go to the streaming reader on the writer thread, which writes as it reads.
  Plain text, unknown bytes and formatted text take that path. Large PDFs, office files,
  media and archives stay on the parallel readers.
- **The writer is authoritative.** If a reader skipped extraction because a version looked saved
  but the writer disagrees (a rename earlier in the same batch), the writer extracts the kept
  bytes itself. A file that still fails is saved as Failed in this generation, so a completed
  walk never retires a present file. If a batch rolls back, its counters and notices do too.
- **Only a walk that reached its end** (not cancelled, not stopped early) may retire unseen
  files, and only outside the folders and entries it could not read. It retires at most 256
  rows in one transaction. A disk inside the listed folder is remembered in `index_mounts`
  when the walk goes on to it. If the walk later does not find a disk there, its files are
  kept and **What could not be read** says that the disk is not connected. Disks are told apart on Linux
  only. Reader threads are joined explicitly; a reader crash is a normal,
  recoverable scan error.
- **Cancellation** is checked by every stage and every 64 KiB block; finished results are kept.
- **A decoder panic** on one damaged file is caught. That file is reported as not read
  safely, and the scan of the other files continues. The summary line still says files
  couldn't be read.
- **Progress** is shared atomics sampled by the writer, never one event per file.

- **Unchanged files are not read again.** A file with the same path, filesystem identity,
  size and modification second as its saved, non-failed reading is recognised by the walker
  when that reading still uses the current extractor. Ordinary extracts must also match the
  folder's document budget. Streamed text uses its own revision and does not depend on that
  budget. As in git's "racy timestamp" rule, this only applies when the file was last
  modified strictly before the second it was last read, so an edit made in the same second
  as a scan is always caught.
- **An unchanged file costs a listing and a lookup.** On macOS and Linux it is not opened
  when its listed permissions show that it can be read; otherwise it is opened to find out
  whether that right was taken away. Nothing is written about it: the scan keeps one bit for
  each row it met, and retires the rows without one. A file that could not be read is tried
  again each time and written about only when something about it changed. A file whose
  contents went over the reading limits is an exception, because finding that out costs the
  most: unless it or the folder's document budget changes, it is tried again after a day. The time a file
  was observed is therefore the time it was last read or changed, not the last scan.
- **A writer failure stops extraction too**: extractors watch a combined stop signal, so a
  failed scan does not keep decoding files nobody will save.

The reader does not reduce scanning based on OS idle or battery state. Use Pause
when you want to stop automatic work. Cooperative cancellation is not a hard
execution deadline for every third-party decoder; see [Files](files.md).
