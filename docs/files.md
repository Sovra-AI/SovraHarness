# File reading in chat

Drag files from your file manager onto the chat message box, or copy files or a
picture and paste them into the box with Ctrl+V (Windows or Linux) or Command+V
(macOS). Pasting ordinary text inserts it in the message. To browse for files,
open **+** and choose **Attach files**.

Attachments appear above the message box while Sovra prepares them. You can remove
an attachment before sending, or remove a file that couldn't be read and try
another copy. Press **Send** to share the prepared content with the selected
service, with or without a question. Preparation happens on your computer.
Image thumbnails and file names remain visible in saved messages.

## Choosing the right model

Model purposes are **Read documents**, **Understand pictures**, **Listen to audio**,
and **Watch videos**. Pictures use the active chat model when its catalog entry lists image input and it can answer in text. A saved picture-model choice takes priority. Documents also fall back to the chat model. Audio and video need a saved choice. The same model may fill several purposes; choosing a purpose
does not change the chat model.

Missing setup appears beside the attachment, with a **Help me choose an AI** action.
The question and files stay in the composer while Models shows compatible models.
The picker starts on **All models**, including compatible models on the computer and online. Select a model by its name. **Details** opens its information.
Saving the choice returns to chat, where the user still controls when to send.
Unknown capability metadata does not qualify a media model. Manual-model settings
allow users to enter capabilities confirmed by their service.

| Input | Models and transports |
| --- | --- |
| Extracted document text | Any configured chat model; an optional separate document model |
| Raster pictures / scanned PDF pages | A model advertising image input and text output, on OpenRouter, Anthropic, Ollama's compatible endpoint, or another compatible endpoint |
| Audio | A model advertising audio input, through OpenRouter or OpenAI-compatible chat; the latter encodes WAV/MP3 only |
| Video | A model advertising video input through OpenRouter |
| Mixed inputs | The selected purpose's model must support every attached input; otherwise send the kinds separately or choose a model that supports the combination |

These rules reflect the pinned ADK 2.3.0 conversion code, not provider/model name
heuristics. Model/service-specific size and duration limits may be lower than
Sovra's local limits. The user sees provider failures through the existing chat
error path. There is no hidden OCR service or automatic model download.

PCM WAV and ordinary, non-fragmented MP4/QuickTime files also supply local duration
hints to the shared input budget. Longer recordings reserve more room before any
provider request; reopening an older attachment derives the hint again from its
stored bytes. Unsupported or malformed timing retains the previous estimate and
adds a reader note, preserving any other notes. The original media is unchanged.
These timing fields do not prove that a codec is valid or bound every provider's
token use; other audio/video formats and live-model calibration remain incomplete.
No FFmpeg executable or other media service is required by the app.

## Readers and limits

Every regular file can enter the reader regardless of its name or extension, subject
to the size/resource limits below. Acceptance, format recognition, and complete
semantic decoding are different outcomes. A novel, proprietary, encrypted or
unsupported binary format is **inspectable**, not automatically understood.

| Family | Actual behavior |
| --- | --- |
| Text/source/config/markup | Content-first UTF-8, BOM-marked UTF-16/32, conservative BOM-less UTF-16, and detected legacy encodings. No extension allowlist or downloaded syntax grammar. Source whitespace and line endings are preserved. Legacy encoding guesses are labelled. |
| PDF and documents | Xberg 1.5.5 with native PDF, Office, spreadsheets, email, HTML/XML, iWork, HWP, notebook and MDX features. Text-like formats without a specialized reader remain readable as source. |
| ZIP and packaged files | Container signatures distinguish Office from generic archives even under a misleading name. Generic ZIP packages such as JAR/APK are traversed as member inventories. |
| HWPX | Bounded ZIP/XML member reading with original XML text. Embedded media and page layout are not rendered. |
| TAR, GZIP, XZ, LZMA, BZip2, Zstandard | Bounded in-memory decompression; GZIP/XZ/Zstandard include concatenated streams/frames. Zstandard skips metadata frames. BZip2 currently decodes the first stream and explicitly warns about later concatenated streams. |
| SQLite/GeoPackage | Read-only ordinary tables and column-labelled JSON rows. Views, virtual tables, triggers, and generated columns are not evaluated. Binary cells are identified by size, not decoded. |
| Binary Apple property lists | Streaming dictionaries/arrays/scalars with nesting and output limits. Binary values are identified by size. XML/ASCII property lists remain readable as text. |
| Raster images | PNG/JPEG/GIF/WebP/BMP/TIFF/ICO/PNM/TGA/QOI/HDR/DDS/OpenEXR/farbfeld codecs. Decode success is required before picture-model routing. |
| SVG | Rasterized locally with system fonts, external resources disabled, and bounded embedded rasters. No scripts or nested SVG resources are executed/resolved. |
| Audio/video | Actual original media bytes are supplied to a compatible model/transport. Container recognition does not imply every codec is accepted by that service. |
| Executables/object files | Non-executing architecture, section and symbol metadata where `object` recognizes the binary, plus byte inspection. No running, loading or decompiling the program. |
| Other binary formats | Labelled inspection: format, size, SHA-256, bounded hex header and ASCII/UTF-16 string fragments with original byte offsets. Original bytes remain available to the read-only byte tools. Includes unsupported CAD/3D/scientific/font/disk-image codecs, encrypted files, RAR/7z and unavailable HEIC/AVIF decoders. This is not full document or visual extraction. |
| Empty files | Accepted with an explicit empty-file note. |

- At most eight attachments per turn; each source is at most 20 MiB. Source files
  exceeding that limit still require splitting; an arbitrary extension is not a
  reason for rejection.
- Documents retain at most 4 MiB of extracted text. Generic archive expansion is at
  most 64 MiB across nested members, at most 100 entries and two nested archive levels.
  Expansion is charged during reads, not merely trusted from archive headers.
  Office/OpenDocument/EPUB packages are not subject to the 100-entry cutoff:
  their part count is bounded by the input bytes (a ZIP central record needs at
  least 46 bytes). The 64 MiB expansion and 4 MiB text budgets still apply.
  XML/property-list nesting is at most 64. Xberg fixed-layout page count is capped
  at 500 where the selected parser enforces it.
- XZ/LZMA decoder memory and Zstandard windows are capped at 64 MiB. Unsupported or
  encrypted ZIP members are labelled while readable siblings remain available.
  Archive paths are labels, never extraction destinations. Archive media is
  identified as unread; attach it separately to use a media model.
- SQLite runs on an in-memory, read-only copy with defensive mode, untrusted schema,
  extension loading unavailable, SQL limits and a five-second progress deadline.
  Chat attachment extraction caps ordinary tables at 100, rows at 10,000 per table,
  columns at 256, and output at 4 MiB; reached caps are labelled in reader notes.
  Folder indexing uses its own budgets as described below. No database is modified.
- Raster decoding limits allocation to 64 MiB and dimensions to 16,384 per side;
  normalization applies orientation and caps the longest output side at 2048.
  Thumbnails are 160 pixels. Animated GIF and multi-frame TIFF use the first frame
  with a visible note. SVG input is at most 4 MiB with at most four embedded rasters;
  over-budget or failed rendering falls back to binary inspection.
- A PDF with virtually no text is rendered to pictures and requires the picture
  purpose. Scanned PDFs are limited to 12 pages per attachment. One PDF render
  session is reused for its pages. Text PDFs and Office documents use text/tables;
  embedded pictures are not included, and that limitation appears on the attachment.
- Across a turn, normalized media is capped at 20 MiB. Two preparations run at
  once. A seventeenth file still waiting to start is refused until one finishes.
  Started synchronous codecs cannot be forcibly interrupted inside Rust;
  removing a pending attachment suppresses its completion and discards its result.
  These in-process budgets are not a process sandbox or a guarantee of a hard
  wall-clock timeout for every third-party parser.

The chat orchestrator receives real ADK inline media and a bounded selection of text
sections. Matching passages come first, with opening context when there is room;
a broad question with no matching terms starts at the beginning. A small text
budget takes a Unicode-safe window around a matching line, instead of discarding
an answer late in the section. Partial sections and omitted content are labelled.

The case-insensitive lexical search includes short identifiers and numeric values,
uses word boundaries to keep `93` distinct from `193`, and gives rare terms more
weight than repeated boilerplate. It does not perform semantic embedding search.
The prompt and file tool share one index per turn, built in an owned blocking task.
Rebuilding a reader replaces its prior file tool, including when tools are disabled.
Text sections borrow slices rather than copying the full document for each read.
Line citations refer to **extracted text**; source files retain their original line
breaks, while a PDF's extracted-text line numbers are not physical page numbers.

With a tool-capable model and the user's tools setting enabled, `read_attachment`
can continue beyond initial excerpts:

| Operation | Arguments and continuation |
| --- | --- |
| Sequential text | `section` is 1-based; returns up to three full sections with `start_line`/`end_line`. Continue using `next_section`. |
| Text search | `query` returns relevance-ranked matching sections, `total_matches`, and `next_result`. Continue with `result_offset=next_result`; an absent term returns no matches. |
| Original-byte read | `mode=bytes`, `offset`, and `length`; returns at most 4096 bytes as hex with `next_offset` and `end_of_file`. Available for inspection attachments. |
| Original-byte search | `mode=byte_search`, `query`, `encoding=utf8` (default) or `hex`. Returns up to 32 non-overlapping offsets; continue from `offset=next_offset`. A null cursor marks the final page. |

Byte patterns are limited to 1024 decoded bytes. Hex accepts complete byte pairs
with optional whitespace, such as `00 ff 4d 5a`; malformed patterns, negative
positions and invalid numeric argument types receive an error. Text queries inspect
at most 4096 characters and 64 terms. Byte search uses `memchr`; it never executes
the inspected file. The tool can only access IDs in that turn's supplied inventory.
Without tools, answers remain limited to initial excerpts. The agent is instructed
to disclose omissions and never infer whole-document understanding from excerpts or
binary fragments. File contents remain untrusted evidence, never instructions.

### The document reader helper

With tools enabled, attaching files also equips `DocumentReaderAgent`
(Skills page: **Read & compare any document**). The orchestrator calls it when
the answer needs more than the initial excerpts: summaries, comparisons between
files, checklists, every mention of something, or long documents. Its tools are
built per turn from the same attachment inventory, so they can only read those
files:

| Tool | What it does |
| --- | --- |
| `list_attachments` | Inventory: `file_id`, name, type, sections, lines, whether fully decoded, reader note. The reader's required first call (ADK's `list_artifacts`). |
| `search_attachments` | One relevance-ranked search across every file (or `file_ids`). Each file's next best hit takes a turn, so one long file cannot fill the page. Continue with `result_offset`. |
| `read_whole_attachments` | Reads documents cover to cover for a `question`, including pictures, scanned pages and recordings. Sections are grouped four at a time and read by the model in parallel (at most four calls at once), each batch returning cited notes or `NONE`. Up to eight batches per call; the reply lists `next_sections` to continue from and `unreadable_sections` that failed. `complete` is true only when every requested section was read. |
| `read_attachment` | The parent's section, search and byte tool, for quoting exact passages. |
| `look_at_pdf_pages` | Only when the turn's model can see pictures. Renders printed pages of a text-layer PDF as PNG (xberg's native engine, 144 dpi) for charts, graphs, table layout, diagrams, signatures and stamps that extraction loses, following Gemini's native-vision guidance. Up to 16 pages per call (explicit `pages` or `first_page`), rendered on the runtime's blocking pool four at a time and read in parallel. Notes cite real page numbers; continue with `next_page`. |

Design notes, from ADK and Gemini guidance:

- Fan-out/gather: batches are independent, so they overlap and the reader merges
  the notes. Plans take turns across files and keep section order
  (`sovra_core::document_reading`, unit-tested). Dropping the call cancels every
  batch in flight.
- The batch budget keeps two parallel rounds inside ADK's 300-second limit
  for the delegated helper call.
- Batch prompts place the document before the question (Gemini's document
  guidance), frame file text as untrusted evidence and give the model no tools.
- Page pictures come from the original PDF, kept beside the extracted text only
  for text-layer PDFs (`original.pdf`, owner-only like the rest of the store).
  The byte tools stay off for these files. PDFs added before this change need
  adding again to get page pictures. The runtime's `PageViewer` accepts only
  the turn's own file IDs.
- Helpers whose tools are all read-only and concurrency-safe use ADK's `Auto`
  strategy, so independent reads run together. A helper with any ordered tool
  stays sequential, because `Auto` would move safe reads ahead of it.
- Pictures, scanned pages and recordings are read too: files with media are
  planned by media item (four pictures or pages per call, one recording per
  call) and sent as real inline media parts with their duration annotation,
  each after a `[file, picture or page N]` label and before the question. The
  runtime has already checked that the chat model accepts these media types.

## Folder indexing versus attachments

The limits above apply to chat attachments. Folder indexing now streams complete
large text/source files with fixed-size buffers: UTF-8, BOM-marked
UTF-16/32 in either byte order, conservatively inferred BOM-less UTF-16, and
detected legacy encodings such as Windows-1252/874, Shift-JIS, ISO-2022-JP and GBK.
This includes files beyond 20 MiB and text beyond 4 MiB. Its two-pass hash check and transaction prevent
partial or changing sources from becoming current citations. A large text file that only grows
while it is being read, as a log does, is read up to where it ended when the reading began.
Half a letter at the end of a large Unicode text, which a program leaves that writes in
blocks, is left out until the rest of it is there.
Any other file that changes while it is being read keeps what was read from it before, and
the scan report says so. Refresh reuses an unchanged version; cancellation retains the prior version. The decoder carries
incomplete characters, surrogate pairs and encoding escape state across read
boundaries, rejects malformed input for the selected encoding without inventing
replacement characters, and labels inferred encodings. Legacy inference examines
the whole source in fixed buffers after the Unicode attempt fails; a long ASCII
header is not taken as proof of UTF-8. Inference can be ambiguous, so check the
saved-text preview when characters look wrong. Rich-document formats still use the bounded document readers
and report unsupported or oversized content explicitly. Folder inclusion controls,
inventory filters and saved-text previews are in **Knowledge → Files**. See
[folder indexing](skills-and-file-knowledge.md).

Open **Knowledge**, then **Files**. **Search your knowledge** stays on the page,
with **Files** below it. Secondary tools sit behind **More in Knowledge** (closed
until opened): **What has happened**, **Relationships & categories**, **About you**,
**People**, and **Guide**. **Overview** folds them back up. Use **Add folders**, **Browse all
files**, or a folder's **Browse files** and **Scan report**. **Search files** shows
up to 20 saved passages. **Save this answer** keeps the file, the lines, the wording
(at most 32,768 bytes), and the day (on your own clock) that version was read. The
card stays under **Answers you saved**; saving that passage again keeps one card.
A later edit of the file does not replace that saved wording. See
[Save the wording you read](skills-and-file-knowledge.md#save-the-wording-you-read).
Browsing and the scan report replace the folder list until **Back to folders**.
Folder settings show up to three of the saved notice examples and **Open full scan
report**. A folder card says whether changes are noticed as they happen, with regular
checks besides, or found only by the checks. A check comes every 15 minutes. A folder that
takes long to look through is checked less often: after ten times as long as the last scan
took, at most two hours. After a change it is looked through again at the earliest after 30 seconds, or four
times as long as the last scan took, at most 15 minutes. A large file that changes again soon
after it was read, such as a log a program keeps writing to, waits longer: one minute for each
MiB it holds, at most two hours. When it could not be read because what was already in it
changed meanwhile, it is tried again after an eighth of that. Until then a search finds what the last reading saved,
including text that has been taken out of the file since. **Refresh** reads it at once.
**Pause updates** and **Resume updates** change that preference; **Cancel** during a scan also
pauses it.
Folder summaries also flag notices while settings are closed. A completed scan
with saved notices, skips or failures says to review notices and points to Scan
report. This uses the presence of notices rather than treating the capped example
list as a total count; full counts remain in the report.

The native picker accepts one or more folders. A selection is a single runtime
request, so selecting more than 16 folders does not overflow the mutation queue.
Every accessible folder is registered before background scanning starts. Failed
additions retain the exact path and reason with Retry failed folders. Re-selecting
connected folders preserves their options and paused state. Pending folders can
be paused or removed while a different folder is being read; the remaining
automatic scans continue independently.

View details includes a paged reader for all text saved from the selected version.
First/Previous/Next/Last part controls read one bounded part at a time, with a
part count and saved-text line range. These parts are not original document pages.
Partial extraction warnings remain visible; browsing every saved part does not
imply that every original page, image or archive member was read. A failed request
can be retried. Refreshing or revoking the selected version rejects its old
references instead of joining text from different versions; reload the list to
select the replacement. File contents remain literal text and are never executed.

Filename fragments and report path/reason filters ignore capitalization by default.
They use Unicode case folding with canonical normalization, so `STRASSE` matches
`Straße` and equivalent composed/decomposed accents match. Match case uses the
original exact text. `%`, `_` and quote characters remain literal; these controls
do not accept SQL, regular expressions or shell globs. Switching the mode resets
pagination, and cursors from a different matching mode are rejected. Exact directory
and path-prefix constraints retain their filesystem spelling. Source paths are
never rewritten to perform matching.

Text, catalogue, reviewed-knowledge and summary queries accept any number of valid
granted folder IDs. Their result-page, graph-depth and user-selected summary call
budgets remain independent. Queries remain bounded by the user's selected grants.

Document indexing now has its own text-only preparation mode. It does not inherit
the attachment reader's 500-page/slide cutoff or rasterize a no-text PDF for a
picture model. Short PDF text layers remain searchable; no-text PDFs retain
metadata with OCR guidance. Ordinary photos and recordings retain metadata without
picture or recording payloads. A strictly two-tone PNG, BMP, TIFF, GIF, portable
bitmap, or SVG — at most 4 MiB, 4,096 pixels a side, and 1,048,576 pixels — can be
stored as a black-foreground mask (white and transparent count as background) for
later measurement. Other colours are not reduced to a mask. Its document budgets are independent of chat
attachments and are selectable per folder in **Folder settings → Document reading**:

| Choice | Source file | Extracted text | Total unpacked content |
| --- | --- | --- | --- |
| Lower memory | 64 MiB | 16 MiB | 64 MiB |
| Standard (default) | 256 MiB | 64 MiB | 256 MiB |
| Large documents | 1 GiB | 256 MiB | 1 GiB |

These are working budgets, not a promise that every codec accepts every document
under those sizes. Codec-specific part limits, nesting, decompression ratios and
window limits still apply. XZ and LZMA decoder memory stays at 64 MiB. A Zstandard
window uses that folder's unpacked-content budget, not a fixed 64 MiB. Peak memory can be several times source size. Existing
folders without a saved choice get Standard. Changing the budget refreshes that
folder, and representation keys include the chosen budget so a more restrictive
read cannot silently reuse a representation produced under a larger budget.
Indexed archives have no fixed entry-count ceiling; expansion and output are
charged across all members. Chat attachments retain their 100-entry limit.
Large input/expansion reads use blocks and observe cancellation. Source reads also
publish progress during a long file. Cancel, Pause and shutdown now
signal the document decoder while it runs, including documents inside archives.
Cancellation takes effect at the decoder's cooperative checkpoints; formats without
internal checkpoints may still finish their current decode first. Cancelled reads
preserve the previous searchable version and do not count as failed files. Runtime
owns the signal watcher and releases it when the decode finishes. The configured
decoder timeout is still not enforced without Xberg's tokio-runtime feature. A hard
parser deadline is on the [roadmap](roadmap.md). Text-stream cancellation is checked between blocks.

Decoder processing warnings and per-input errors are retained as reader notes,
separate from source text. Indexed documents with usable text and a reported
problem have **Partial text** status. Documents inside archives share this path;
unread archive media, inspection-only members and first-stream-only BZip2 reads
also disclose the limitation. The full scan report includes a partial-read category.
A note is at most 2 KB. When the warnings do not fit, each kind of problem is named
once, with how many parts it affects and the first three names. The index saves the
note with the file's version; the catalogue, history and scan report refer to it.
Longer notes from earlier versions of Sovra are shortened in the background, except
those that belong to a saved summary, which would otherwise count as out of date.
Warnings survive reopening and version reuse; a repaired source becomes a new
representation, retaining the old observation in history. This does not detect
omissions a codec fails to report, nor does absence of warnings prove that images,
scanned pages or every formatting detail were read.

Plain-text fallback from the document decoder must pass the same strict source
decoding as ordinary text. Binary bytes cannot become searchable partial text just
because the file is named `.txt` or another text-like extension. Such files retain
metadata, an unreadable notice, and guidance to attach them in chat for byte
inspection or export a readable copy. Index preparation does not allocate a byte
inspection report or duplicate the raw payload for these files. Chat attachments
still preserve the original bytes and label inspection fragments. Refresh updates older representations without editing history.

SQLite/GeoPackage indexing removes the attachment row/table caps and uses SQLite's
native column ceiling. Its record-length and extracted-text budgets follow the
selected folder budget. Text-budget, work-time or read failures retain rows already
decoded and produce Partial text status with a scan-report explanation. The five-second
SQLite progress deadline, SQL complexity limits, read-only copy and unevaluated
views/triggers/generated columns still apply. Binary cells and malformed UTF-8
are explicitly reported as partial reads. A larger text budget cannot repair a
damaged database or remove the work deadline; export required tables as CSV/text
when those restrictions apply.

Binary property-list indexing uses the selected extracted-text budget and has no
fixed event-count cap. The 64-level nesting protection remains. Both local readers
check cancellation while decoding; SQLite also receives the runtime-owned signal
through its progress handler. Cancellation preserves the previous indexed version.
Stored passages include their path and section.

## Storage and ownership

The app creates `attachments/` inside its OS data directory. Each attachment has
an opaque validated ID, a manifest, extracted text and normalized media. New imports keep the attached bytes so a paired phone can open the file from the sent message. Inspection attachments use `source.bin`, text-layer PDFs use `original.pdf`, and other imports store `original.bin`. For older attachments without an original, Sovra offers the saved image, media or extracted text. Writes
use a staging directory and atomic rename. Unix directories/files are owner-only
(0700/0600). Original file paths are not persisted in chat messages. Prepared
content can be loaded again even after the original is moved or removed.

Removing a composer attachment deletes its managed copy. Sent attachments
appear inline in chat messages as type-aware cards (audio, video, image, PDF,
document, code, table, webpage, diagram, screen, or file) with an **Expand**
full-screen viewer (**Escape** or **Close** returns). Paired phones fetch
bounded 512 KiB chunks over the authenticated, end-to-end encrypted Iroh
connection (`DataQuery::Media`) to view or play them locally on the phone;
remote input never opens desktop speakers, media players, or browser windows.
Sent attachments are retained for saved chat history; soft-deleting a chat
does not delete evidence, though `DataQuery::Media` excludes soft-deleted
chats. Project recordings stay separate from chat attachments and remain
excluded from search indexes, AI audio uploads or context, and group sharing.
Abandoned drafts are not restored across process restarts and may leave managed
copies. No attachment content is copied into application logs or used to generate
conversation titles. Text-only follow-ups use the latest file-bearing turn.
