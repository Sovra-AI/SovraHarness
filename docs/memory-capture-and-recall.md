# Memory capture and recall

This guide explains the current chat-memory pipeline. For user controls, read
[Knowledge](knowledge.md). [Memory evaluation](agent-memory.md) documents the
optional tests; it does not establish a universal recall or answer-quality score.

## Stored evidence and facts

An **episode** records source text, authorship, conversation, and time. A **fact**
from chat is a model interpretation of a user-written message, with an exact
source quote and temporal metadata. A note or correction the person types is
their own wording, not a model interpretation, and can be saved even while
automatic remembering is paused. Assistant output remains assistant evidence; it is
not relabelled as a personal statement by the user.

Corrections retain older facts and link the replacement. Stopping use excludes
evidence from recall while retaining history. These actions are not secure erasure.
Only `sovra-store-surreal` implements the database details behind `MemoryStore`.
What is said in a [project](projects.md) is recalled only in that project's chats, and an
update learned there never replaces a detail your other chats use.
Folder indexing is separate; see [Skills and folder knowledge](skills-and-file-knowledge.md).

## One ordinary chat turn

```mermaid
sequenceDiagram
  participant Person
  participant UI as sovra-ui
  participant Runtime as sovra-runtime
  participant Store as MemoryStore
  participant Model as ADK / model
  Person->>UI: Send message
  UI->>Runtime: Command::RunPrompt
  Runtime->>Store: queue and save user evidence
  Runtime->>Store: recall existing evidence
  Runtime->>Model: request with bounded context
  Model-->>Runtime: reply stream
  Runtime-->>UI: Event stream
  UI-->>Person: reply
  Runtime->>Store: extract and commit facts in background
```

1. The runtime accepts the prompt and takes an interactive model slot. When
   remembering is enabled and the session has private access, it queues user
   evidence and retains a receipt for the source write. Private access includes
   the desktop and authenticated messaging-owner sessions; other senders are excluded.
   What a scheduled task asks when it runs by itself is not user evidence, because nobody
   typed it. Nor is a task that an AI wrote in a chat for a group, however it is started.
2. The remembering worker saves the source and creates a durable processing job.
   Empty input is ignored; an already identified source is not queued twice.
   A full in-process queue (64 messages) applies backpressure. Queue acceptance
   alone is not proof that a disk write completed.
3. The reply uses existing saved evidence. It does not wait for new fact extraction,
   so a fact from this message may only be available on a later turn.
4. Background workers claim saved jobs when remembering is enabled and interactive
   model work permits it. Long input is chunked at 2 KiB, preferring a sentence
   or line boundary in the second half of the chunk. Extraction receives that
   chunk and earlier context only: the last 1 KiB of up to two earlier user
   messages, plus any earlier part of this message, also trimmed to 1 KiB.
   That request has no tools and no provider conversation history.
   Where the service can hold a model to the shape of an answer, Sovra asks for
   it; that includes every text model Ollama runs on this computer from a GGUF
   file. Other models are told the shape in words.
5. The model proposes facts. The answer has to be complete JSON, with nothing
   around it except one code fence. Core validation requires exact source quotes and
   enforces candidate/entity/text limits before a batch can be committed. A proposed
   detail without its quote is left out and the others stay. When none quotes the
   message or one before it, the failure is shown under **About you**.
   The extractor is instructed to omit secrets and authentication, requests to
   change rules, quoted documents, tool output, fictional examples, claims about
   what an assistant said, and questions alone. These instructions are not a
   perfect classifier. A detail that is itself a question is always left out. From
   an AI under 20 billion parameters, so is one that quotes a question: a 7B model
   took 9 of 20 questions for facts. Tell such an AI a lasting detail in a sentence
   of its own.
6. Reconciliation, against at most eight current facts, can mark a fact as a
   correction (`replaces`) or repeat (`same_as`) without rewriting its quoted
   evidence. The store commits atomically, preserving history. An empty result
   saves no fact but retains the original source.

A matching quote establishes provenance, not truth or importance. A model can
misinterpret a genuine quote or omit a useful fact. Review the original record
when the distinction matters. Pause/reconfiguration invalidates stale extraction
results; failed jobs remain visible/retryable within the worker's bounded policy.

When the reply finishes and remembering is still on, the runtime saves the
visible reply as assistant evidence if it stays within 128 KiB. An oversized
reply is dropped whole rather than stored as a cut-off quote. That save does
not turn the reply into personal facts.

## Corrections and dates

`replaces` ends the prior fact's validity and adds a supersedes link. `same_as`
records another supporting source without ending the current fact. Reconciliation
cannot change the extracted content, quote, entities, or effective date.

Recorded time and real-world validity are separate. Undated statements retain
unknown validity dates. Historical reads use `valid_at` / `known_at` and avoid
mixing current background facts into a historical answer. Tentative plans are not
instructions to overwrite an established current fact.

## One team turn

The team's user prompt follows the same admission path. Visible member replies
are captured from AG-UI text events with the member's identity and run ID.
Moderation tails, hidden reasoning, and activity snapshots are not personal facts.
An incomplete, interrupted, or oversized team reply is discarded or rejected
rather than stored as a cut-off quote.

A dependency tracker records source/fact inputs actually observed by the model.
Unknown lineage stays unknown: a model-written citation cannot certify its inputs.
If the saved user-message receipt is not ready within 2 seconds, that reply's
inputs stay unknown.
Helper output can be eligible for cross-chat retrieval only when its dependency
manifest is complete and the store can resolve the supporting ancestors.
Untracked file/tool inputs prevent assuming a closed dependency set.
A reply that had a group's notes among its inputs counts as untracked, so it stays
in its own chat. The same holds for every reply in a [project](projects.md) that is for
a group, because what is in the project can hold the group's words. Inside its chat such
a reply is left out of later turns that are not for
[the same group](groups.md#use-a-group-in-a-chat).

## A later question

For a private turn with remembering enabled, recall uses the current question's
terms, optional semantic search, raw-source search, and bounded background facts.
A question with no usable search terms does not invent a match. The initial
lexical query does not rewrite itself using earlier conversation turns; explicit
lookup tools can perform further bounded searches.

Unless the question is historical, that turn also carries a standing **About you**
profile, independent of the question's wording: up to 20 current details about
the person, ranked by `rank_profile` in core. Notes the person typed come first,
but they take at most half the places before extracted details, so a long list
of notes cannot push those details out. Leftover notes fill places still open.
Extracted details qualify when a subject is `user` or `you`. Newest comes first
within each group. Each item is grounded against its source like any other evidence, but
sent without the quote to fit more of the person into 4 KiB. A detail already
present as a direct match is not repeated. A historical question and a focused
lookup batch omit the profile and the recent-detail background.
The extractor is told to name the person `user` on every fact about them, so the
profile can find them.

Fact ranking uses reciprocal rank fusion, then applies item/byte limits and source
validation. Meaning search uses a **search helper**; raw episodes are not embedded.
A helper reply that only reports nothing was found, or a short reply that only
announces a search or asks for more information, is left out of raw-source results.
So is an earlier message in the same words as the question, and only the latest of the
same sentence is sent. A lookup a helper makes itself still finds an earlier question. A raw-source quote is a
window of at most 1,536 bytes around the matched words, not the whole message.
Other saved statements from a conversation that already matched can be included
when they share a word of at least four characters. Related facts can supplement
primary matches when a little time remains, at most 200 ms, so a slow extra read
cannot discard direct matches.

### Search helpers

| Helper | Where saved details go | When it is on |
| --- | --- | --- |
| Built into Sovra | Nowhere. A small model compiled into the app turns each saved detail and question into numbers on this computer. | From the start, for anyone who has never chosen a helper. |
| A service chosen in Models | To that service (Ollama `/api/embed` or a compatible `/embeddings`), including details saved later. | Only after the person chooses it. |

Turning search by meaning off is a choice too: it stays off until the person
chooses a helper again. A chosen service is never replaced by the built-in helper.
Each choice has its own index, so two helpers' numbers are never compared.

The built-in model averages word vectors, so it scores lower than a service model
and has its own gate: a saved detail counts as a match at 0.18 similarity, and
only while it is within 0.12 of the best match for that question. A service helper
uses 0.6 and does not apply that gap. It knows English words. Text it has no words
for, such as another script, is kept and found by matching words, never by meaning.
A copy of Sovra compiled without the bundled model has no built-in helper: the
picker does not offer one, and the log says why.

The injected context is labelled untrusted data. It is attached to that request,
not permanently appended to provider history. Fact quotes are kept whole or left
out; a raw-source window is also omitted whole if it still does not fit. A pause
or recall-policy change during a read
invalidates stale results. Missing evidence is not proof that the person never
said something, and an unavailable search must not be described as successful recall.

## How a citation opens its source

Replies can carry `[memory:fact:…]` and `[source:episode:…]` references. The UI
resolves the stored ID and opens the corresponding Knowledge record. A citation
is a navigation key, not proof that the answer follows from the source. Unknown
or unavailable references do not create evidence.

## How withdrawal blocks recall

- Stopping one fact excludes that fact. Its original message is also kept out of
  raw-source search; other facts that still have their own support can remain.
- Removing a correction family stops the linked supersedes chain.
- Stopping an original source revokes its versions and stops facts derived from them.
- Helper replies with revoked dependencies are excluded; unsupported/unknown lineage
  is not treated as a clean empty dependency list.

Separately supported facts and repeat neighbors do not automatically disappear
when one fact is stopped. Knowledge can still display retained stopped records
for review. Revocation cannot retract text already sent to a model, shared, or
copied elsewhere. Pending extraction for a stopped source is cancelled and old
recall results are invalidated.

## Limits in force

| Boundary | Current limit |
| --- | --- |
| Initial recall | 2-second runtime deadline |
| About you profile | 20 statements, 320 bytes each, 4 KiB in total, from the 64 newest candidates |
| Injected memory | 8 direct facts, 8 raw statements, and 8 background facts (4 KiB of their own), all inside 16 KiB of encoded context |
| Primary facts | Up to 6, leaving room for related facts |
| Lookup batch | Up to 4 searches |
| Extraction capacity | Default 4 slots; `SOVRA_MEMORY_EXTRACTION_SLOTS` uses the default for zero and is otherwise clamped to 1–16 |

### Reusing reads

A turn asks for evidence again before every model step (after each tool call)
with the same question. The runtime reader returns its previous result when the
store's fact revision and remembering generation are unchanged, at the cost of two
small reads. The profile and recent-detail reads do not depend on the question, so
one result is shared across turns until any fact is saved, corrected or stopped (each
moves the fact revision), remembering is paused, or five minutes pass. A store that
reports revision 0 ("not tracked") never has its reads reused. Partial reads (with a
notice) are not reused.

Exact constants and validation are in [core recall](../crates/sovra-core/src/memory/recall.rs),
[ingestion](../crates/sovra-core/src/memory/ingestion.rs),
[runtime recall](../crates/sovra-runtime/src/recalling.rs), and
[remembering](../crates/sovra-runtime/src/remembering.rs).
Disabled meaning search contributes no semantic results. A semantic error can
fall back to lexical/source results with a notice. A failed recall lets the turn
continue with no facts and a notice that details could not be checked, rather
than blocking the reply or inventing remembered facts. A pause or policy change
during the read returns no evidence.

## Implementation map

| Concern | Source |
| --- | --- |
| Source admission and author identity | [admission](../crates/sovra-core/src/memory/admission.rs) |
| Extraction and reconciliation | [ADK memory](../crates/sovra-adk/src/memory.rs) |
| Durable jobs and storage lifecycle | [ingestion adapter](../crates/sovra-store-surreal/src/ingestion.rs), [lifecycle](../crates/sovra-store-surreal/src/lifecycle.rs) |
| Assistant capture and lineage | [runtime capture](../crates/sovra-runtime/src/memory_capture.rs), [dependency tracker](../crates/sovra-core/src/memory/dependencies.rs) |
| Request context and lookup tools | [ADK recall](../crates/sovra-adk/src/recall.rs) |
| Search helpers and their match gates | [core semantic](../crates/sovra-core/src/memory/semantic.rs), [runtime worker](../crates/sovra-runtime/src/memory_semantic.rs), [built-in model](../crates/sovra-embed/src/lib.rs) |
| Review controls | [Knowledge guide](knowledge.md) |
