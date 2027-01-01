# Data mining

This page is how this checkout turns activity that already happened into
candidate patterns. It is the implementation reference. To look at those
patterns, use [Knowledge](knowledge.md),
[Find patterns in what you have done](skills-and-file-knowledge.md#find-patterns-in-what-you-have-done),
or `/find-patterns`. A plugin asks through the sealed-box import described in
[Plugins with code](plugins.md#plugins-with-code).

**What has happened** is this history. It is separate from **Found in your
files** and from saved facts under **About you**. A pattern is not a saved
fact and not a skill. Nothing on this path changes model weights, starts
training, or sends observations off the computer.

The decision is pure. `MiningLog` in
[`crates/sovra-core/src/mining/mod.rs`](../crates/sovra-core/src/mining/mod.rs)
takes the observations already stored and the limits passed in. It does not
read a clock, draw random numbers, or open a network connection. The runtime
in [`crates/sovra-runtime/src/plugins/code.rs`](../crates/sovra-runtime/src/plugins/code.rs)
records what happened and calls that log. The Knowledge place only shows the
report.

## What this checkout does not run

These are not implemented, and a pattern Sovra shows is not one of them:

- Leiden, PageRank, betweenness, or frequent subgraphs.
- HDBSCAN, Isolation Forest, or Local Outlier Factor.
- ADWIN, or OCEL conformance and bottleneck suites.
- A second database, Arrow, DataFusion, DuckDB, Parquet, or OpenTelemetry.
- Mining history that survives a restart.
- Federated mining, differential privacy, or shipping raw records or
  aggregates off the computer.
- A second WebAssembly import beside `sovra.mining`.
- Bandits, Bayesian optimisation, preference optimisation, or reinforcement
  learning. Confirming a helper does not teach a model.

Association is unordered pairs with support, confidence, and lift (Apriori,
itemsets of size two only). Sequences allow gaps and stop at four steps
(PrefixSpan-style). Groups, unusual activity, rhythm, and flow are the small
rules in the sections below, not those papers.

## Where a look starts

| Piece | Role |
| --- | --- |
| `sovra-core` `mining` | Observation, discovery, measures, lifecycle, suggestions |
| `sovra-runtime` `CodeTools` | One in-memory log for this process. Records turns, plugin calls, and saved work. Answers a plugin |
| `sovra-runtime` skills loop | `Discover`, `RecommendHelper`, `LabelTeaching`, and `ConfirmHelper` |
| `sovra-ui` Knowledge place | **What has happened**. Sends the same commands. Does not mine |
| `sovra-wasm` | Links `sovra.mining`. The host supplies the plugin identity |

The log is a `MiningLog` behind a mutex on `CodeTools`. It is created empty
when the runtime starts. It is not written to SurrealDB, the artifact
library, or a file. Quitting Sovra drops it. The next launch, before anything
new happens, has no observations, so the place says `Nothing has been found yet.`

`facts_written` is never increased. `store_as_fact` always returns
`A discovered pattern is not a saved fact.` `approve_as_skill` always returns
`A discovered pattern is not a skill. It stays a candidate until you approve a skill yourself.`

## What an observation holds

`record` stores one `Observation`. There is no field for private reasoning.

| Field | What is stored |
| --- | --- |
| `id` | Its own identity. The runtime assigns `m1`, `m2`, and so on. A caller that uses `record` directly supplies the id. Empty, longer than 128 bytes, or already used is refused |
| `run_id` | Which piece of work this step belonged to. Empty or longer than 128 bytes is refused. The runtime shortens a saved-work run id to 128 bytes |
| `at_ms` | Time in milliseconds supplied by the recorder. Discovery does not read the clock. The runtime sets this to the time of recording, so a caller cannot backdate a runtime observation |
| `activity` | An activity name is at most 64 bytes. It may contain only ASCII lowercase letters, digits, and `-_.:`. Anything else is refused by `record`. The runtime substitutes `plugin-action` when a live activity does not fit, so the call is still noted |
| `actor` | `Agent`, or `Plugin` of kind `Instruction`, `Code`, or `Workspace` |
| `plugin_id` | Set when a plugin did it. A plugin actor with no plugin id is refused. The id must be a valid plugin id: at most 128 bytes, at least three dot-separated segments, each a lowercase helper name. Other plugins cannot read this observation |
| `model_id`, `tool_id` | Optional. Blank or longer than 128 bytes is dropped, not stored as an error |
| `duration_ms` | Optional. Plugin tool calls and workspace tool calls store the elapsed time. Agent turns, helper finishes, instruction selection, and saved work do not |
| `token_usage` | Optional `input` and `output` counts. Stored when the recorder supplies them. The runtime recorders in this checkout pass none |
| `outcome` | `Success`, `Failure`, `Unknown`, or `Verified`. `Verified` counts as a success wherever successes are counted |
| `consent` | `Local` (mining may use it) or `Excluded` (stored and ignored) |
| `source_refs` | Zero or more `{ id, revision }`. The id is required and at most 128 bytes. Saved work stores the title at revision 1 |
| `sources_withdrawn`, `sources_superseded` | Internal. Start false. Set by withdrawal or supersede. Not part of the draft |

A plugin observation and an agent observation share this shape. The actor and
`plugin_id` are what separate them.

### Refused, and never stored

| Call | Result |
| --- | --- |
| `record` with non-empty `reasoning` | `Private reasoning is not stored.` The observation is not written. The runtime clears `reasoning` before `record`, so a live path cannot store it |
| `import_activity_snapshot` | Always `Activity snapshots are not the mining history.` On-screen activity snapshots are not this log |
| History already holds 4096 observations | `The pattern history is full. Nothing new was stored.` The log keeps at most 4096 observations |
| Activity that fails the name rules, when calling `record` directly | `That activity cannot be stored.` |

Excluded observations stay in the log and are skipped by every miner.
`usable` is local consent, not withdrawn, and not superseded.

### How the runtime records a step

`record_happened` assigns the next `m` id, sets `at_ms` to now, clears
reasoning, bounds the activity, and ignores a `record` error. One shared log
is used for every path below.

| What happened | Activity | Actor | Outcome | Sources |
| --- | --- | --- | --- | --- |
| A chat turn started (`note_agent_turn`) | `agent-turn` | Agent | `Unknown` | None. The person's words are not copied. Recorded after the turn is accepted: a normal message, or a procedure. An action shortcut such as `/find-patterns` is rejected before this note |
| A procedure helper finished (`watch_helper_turn` on the same runtime that owns the turn) | The helper's name, and only when that name is a valid skill name | Agent | `Success` on `AgentCompleted` for that session. `Failure` on `AgentError` or an AG-UI `RunError` for that session. If both a failure and a completion were seen, the failure is what is stored. If the turn ends with neither, nothing is added | None |
| An instruction plugin was selected for the turn | The skill name | Plugin `Instruction` | `Unknown` | None. Recorded only when the skill metadata carries the plugin id |
| A sealed-box tool call returned | The tool name | Plugin `Code` | `Success` or `Failure` from the call | None. `tool_id` is the tool name. `duration_ms` is the elapsed time. `plugin_id` comes from the service id |
| A workspace tool or a workspace mining question | The tool name, or `query-mining` | Plugin `Workspace` | `Success` or `Failure` | None. Run id is `ws-` plus the plugin id. A workspace tool call also stores `duration_ms` |
| Work saved on this computer (`note_saved_material` from artifact save) | `saved-work` | Agent | `Success` after the write is stored, including a repeat of the same content. `Failure` when a website project does not parse or the write fails | One source: the title, revision 1. An empty title or a title longer than 128 bytes is skipped. An empty session becomes run id `saved-work` |

A bare `agent-turn` stays `Unknown`. Recommendations ignore `Unknown`, so a
turn that never finishes as a named helper does not count as a success or a
failure. The helper watch runs only for a resolved procedure whose name is
valid. Action skills such as `/find-patterns` do not go through that watch.

Saved work is the path that gives teaching a source id. A helper observation
does not cite the artifact, so one save plus one helper finish is not two
citations of the same title.

## From observations to candidate insights

`discover(now_ms, floor, expires_at)` drops previous candidates and replaces
them. Insights that are already expired, invalid, or withdrawn stay, and a
new insight with the same id is not added back over them. `present_with`
calls `discover` with no expiry time, so a person's look does not set a
clock expiry. The status can still become expired when `discover` was given
an `expires_at` and `now_ms` has reached it.

A plugin `answer` does not call `discover` and does not replace stored
candidates. It runs `expire`, mines the caller's baskets with `insights_from`
at the product floor and with no expiry time, and skips a pattern whose id
is already stored as anything other than a candidate.

Usable observations are grouped into baskets by `run_id`. Steps in a basket
are ordered by `at_ms`, then by `id`. Each basket keeps:

- an unordered set of activity names (a repeated name in one run counts once
  for association and groups);
- the ordered list of activity names, repeats included, for sequences and flow;
- the observation ids;
- each step's outcome, actor word, and source ids.

Actor words used later in sentences are `you`, `an instruction`, `a tool`,
and `a workspace tool`.

### Product floor

The product floor is support 1/5 and at least 2 supporting runs. `present_with`
and `answer` both pass `Floor { ratio: 1/5, min_count: 2 }`. A count meets
the floor only when the total is greater than zero, the count is at least
`min_count`, and `count / total >= numerator / denominator` compared in
cross-multiplication so the fraction is not rounded. A result below that
floor is absent. Unit tests pass their own floor into `discover`. That does
not change the floor the Knowledge place, Skills, and `/find-patterns` use.

Ratios are reduced by their greatest common divisor. `3/3` is stored as
`1/1`. The label is `numerator/denominator`.

### One report, then a cap

`present_with` discovers, keeps applicable insights whose activities match
the query, then diversifies. Sort is by strength, then by insight id.
Strength is `numerator * 1_000_000 / denominator`, plus the number of steps
for a sequence or a flow. Insights are bucketed in this order: association,
sequence, group, unusual, recurs, changed, out of date, flow. Up to 3 of
each kind are taken, and then the list is cut. A report keeps at most 32 patterns.

An empty query, or a query with no word of three or more ASCII letters or
digits, matches every insight. Otherwise a pattern matches when any such
word equals one activity token in the pattern. `research` matches a pattern
that contains the activity `research`. A shorter word does not filter.
`/find-patterns research` is that query.

The person-facing lines come from `describe`. They are everyday sentences with no
ratio, status word or algorithm name: how often is said as `every time` or `about 8
times out of 10`, and Sovra's own activities by what they are, such as `chatting with
Sovra` for `agent-turn`. The plugin measure uses a shorter description and the algorithm label
(`apriori`, `prefixspan`, `group`, `unusual`, `rhythm`, `flow`).

An empty matched list produces exactly `Nothing has been found yet.`

## Association

[`association.rs`](../crates/sovra-core/src/mining/association.rs) mines
unordered pairs. A single activity is counted once per run. An activity must
itself meet the floor before it can join a pair, and the pair must meet the
floor again. For every frequent pair `{left, right}` both rules are kept:
`left => right` and `right => left`.

| Measure | Definition |
| --- | --- |
| Support | Runs that contain both activities, over the number of usable runs |
| Confidence | Runs that contain both, over runs that contain the antecedent |
| Lift | `pair count * run count / (antecedent count * consequent count)`, reduced |

The insight id is `apriori:` plus the antecedent, `=>`, and the consequent.
It cites every observation in a run that contains both activities.

### Five in-scope runs

This is the history the association test records. Runs `r1`, `r2`, and `r3`
each contain `research` then `report`. Run `r4` contains only `research`.
Run `r5` contains only `note`. That is five usable runs. Run `r6` repeats
`research` and `report` with excluded consent, and `r1` also has an excluded
`secret`. Those two are stored and not counted.

For `research => report`:

| Measure | Count | Ratio |
| --- | --- | --- |
| Support | 3 runs with both, out of 5 usable runs | 3/5 |
| Confidence | 3 runs with both, out of 4 runs with `research` | 3/4 |
| Lift | `3 * 5 / (4 * 3)` | 5/4 |

`report => research` has the same support and lift, and confidence 3/3,
which reduces to 1/1. No insight id contains `note` or `secret`: `note`
occurs once, and `secret` is excluded. Under the product floor, `note` is
still absent because one run is below the minimum of 2. The same 3/5, 3/4,
and 5/4 ratios are what the test asserts for `research => report`.

## Sequences

[`sequence.rs`](../crates/sovra-core/src/mining/sequence.rs) grows ordered
patterns. A later step may have other steps between it and the earlier one.
The search looks at the suffix after the first match, so gaps are allowed.
Each activity counts at most once inside one projected sequence. A pattern of
one step is not emitted. Growth stops at the cap: a sequence is at most 4 steps. Longer traces still contribute their shorter subsequences. The reverse
order is a different pattern. Support is the number of usable runs that
contain the subsequence, over the number of usable runs.

The insight id is `prefixspan:` plus the steps joined by `>`.

### Gap-allowing example

Three runs, mined in the test with floor 2/3 and a minimum of 2:

1. `research`, `validate`, `generate`, `review`
2. the same four steps again
3. `research`, `generate`, `review`

`research`, then `generate`, then `review` is present. It occurs in all
three runs, including the run that has `validate` between `research` and
`generate`. Support is 3/3, which reduces to 1/1. The reverse,
`review` then `generate` then `research`, is absent. Calling the miner twice
on the same runs returns the same patterns. The 2/3 floor is only the test's
floor. Support 3/3 also meets the product floor, and the reverse stays absent
there because no run contains it.

## Groups

[`groups.rs`](../crates/sovra-core/src/mining/groups.rs) joins activities
whose runs overlap enough. For two activities, similarity is the Jaccard
ratio: runs that contain both, over runs that contain either. An edge exists
only when that ratio meets the floor. Connected activities (union-find)
become one group when the group has at least two members. The reported
similarity is the weakest edge inside the group, not a new score. A pair
below the floor is left out, and a component of one activity is absent.

Members are sorted. The id is `group:` plus the names joined by `+`. Cited
observations are those in a run that contains at least two members, and only
the steps whose activity is a member.

On the five-run sample above, `research` and `report` share 3 runs and their
union is 4 runs, so Jaccard is 3/4. That meets the product floor. `note`
shares no run with them.

## Unusual

[`unusual.rs`](../crates/sovra-core/src/mining/unusual.rs) is a failure
share above the rest, not rarity. `Unknown` is ignored. `Success` and
`Verified` are non-failures. `Failure` is a failure.

For one activity, let `failed / decided` be its failure share, and
`rest_failed / rest_decided` the same share for every other activity. Both
`decided` and `rest_decided` must be at least `min_count`. The activity is
kept only when its share is strictly higher, and the gap meets the floor
ratio. The contrast is the reduced form of

`(failed * rest_decided - rest_failed * decided) / (decided * rest_decided)`.

A single miss is absent. An activity that fails no more often than the rest
is absent. The five-run sample is all successes, so it produces no unusual
insight. The id is `unusual:` plus the activity. The sentence says the
activity stands out because it fails more often.

## Rhythm

[`rhythm.rs`](../crates/sovra-core/src/mining/rhythm.rs) reports three
bodies. All three use algorithm label `rhythm`. Time comes from the
observations. The miner does not read a clock.

| Body | Id prefix | Measure | Kept when |
| --- | --- | --- | --- |
| Recurs | `recurs:` | Distinct runs that contain the activity, over all usable runs | That ratio meets the floor |
| Changed | `changed:` | Outcome flips, over consecutive decided steps of that activity in time order | That ratio meets the floor. `Unknown` is skipped and does not break the chain. `Success` and `Verified` are the same direction |
| Out of date | `stale:` | How far the activity's last run end sits before the newest run end, over the span from the earliest run end to the newest | The activity appears in at least `min_count` runs, its last run end is strictly before the newest, the span is not zero, and the age meets the floor ratio |

Out of date uses each run's end (the latest `at_ms` in that run), not the
raw timestamp of an earlier step. A later step in the same run does not make
the earlier step stale. An activity that still appears in the newest run is
not out of date.

The sentences are: keeps happening; has changed (it used to go one way and
later another); looks out of date beside newer work.

## Flow

[`flow.rs`](../crates/sovra-core/src/mining/flow.rs) starts from the
sequences the sequence miner already kept, and then keeps only maximal ones:
a pattern is dropped when a longer kept pattern contains it as a subsequence.
Support is that sequence's support.

For each maximal pattern the flow also records:

- who did each step, gathered from the runs that contain the subsequence, in
  order, gaps allowed. Several actors on one step are joined with ` and `.
  The sentence says `You did each step.` when every actor is `you`;
- connections as the consecutive pairs in the pattern (`research` connects
  to `generate` when those steps are neighbours in the pattern);
- the middle step, only when one step's undirected degree is strictly the
  highest and that degree is at least 2. A tie, or a two-step pattern whose
  ends both have degree 1, has no middle.

The id is `flow:` plus the steps joined by `>`. The sentence starts `The usual flow is`.

A both-orders co-occurrence is not a flow. If one run is `report` then
`finance` and another is `finance` then `report`, association still reports
the unordered pair when the pair meets the floor. Neither ordered pair occurs
in both runs, so with a minimum of 2 the sequence miner returns nothing, and
flow, which only wraps those sequences, returns nothing. The test records
that case with floor 1/1 and minimum 2: an association is present, and no
sequence and no flow are present.

## Lifecycle

Every new insight starts as `Candidate`. It cites the observation ids it came
from. It is not inserted into memory and not inserted into the skill
catalogue.

`is_applicable` is true only for a candidate whose `expires_at` is absent or
still strictly after `now_ms`. `applicable` runs expiry first.

| Event | Effect |
| --- | --- |
| `now_ms` reaches `expires_at` | Candidate becomes `Expired` |
| `withdraw_source(id)` | Observations that cite that source id are marked withdrawn. Candidates that cite any of those observations become `Invalid` |
| `supersede_source(id, revision)` | Observations that cite that source at a lower revision are marked superseded. Candidates that cite them become `Invalid` |
| `withdraw_consent(observation id)` | That observation's consent becomes `Excluded`. Candidates that cite it become `Withdrawn` |

A later `discover` does not turn those statuses back into candidates.
Withdrawing one observation does not delete the others. An insight that does
not cite the withdrawn observation can stay applicable. Plugin `answer`
skips a pattern whose id is already stored as anything other than a
candidate, so a withdrawn or invalid pattern is not handed back as a live
measure.

## The same report on three surfaces

Knowledge **Look at what happened**, the Skills card **Find patterns in what
you have done**, and `/find-patterns` (including an optional word such as
`research`) all send `SkillCommand::Discover`. **Look at what happened** and
`/find-patterns` with no extra words send an empty query. On that Skills card,
**Try in chat** and **Try the example** send the example argument `research`.
The runtime calls `discover_for_person`, which calls `present_with` with the
enabled skill names currently in the catalogue. The three surfaces show that
report's `message`. `starts_training` and `leaves_computer` on the report are
false.

While the command is in flight the place says exactly
`Looking through what has already happened.`
If the command cannot be sent, it says exactly
`Sovra could not look for patterns just now. Nothing was sent off this computer.`
Those three sentences are the empty, looking, and could-not-look states.
They are different elements. The place also shows: `These are suggestions, not saved facts and not new skills. Nothing is taught to a model, and nothing leaves this computer.`

`MiningLog::present` is the same report with the built-in skill names. The
running app does not use that list for a person's look. It uses the enabled
names from the live catalogue, which includes built-ins after the startup
refresh and any helper the person has already added.

An empty query also appends suggestion lines when they exist. A query that
names a word, such as `research`, returns only the matching patterns. It
does not append the helper offer, the try-first line, or the teaching lines.

## Plugin question

A code plugin asks only through the existing import `sovra.mining`
(`mining(ptr, len) -> i32` on module `sovra`). `sovra.fetch` is unrelated
and is linked only when the plugin lists addresses. Mining does not grant
the network. There is no second mining import.

The host parses the JSON as `HostQuery`:

| Field | Meaning |
| --- | --- |
| `text` | Optional words, same matching rule as a person's query. Longer than 200 bytes is refused |
| `include_excluded` | Asking to count excluded observations |
| `other_plugin` | Asking for a plugin id other than the caller |
| `experience` | Optional activity name. Longer than the activity bound (64 bytes) is refused |

The module does not get to choose its identity. The host passes the plugin
id of the package that is running. `clamp_plugin_consent` and `answer`
refuse when `include_excluded` is true, or when `other_plugin` is set and is
not the caller's id. The error text is exactly `A plugin cannot widen its consent or read another plugin's observations.`
The wasm envelope returns that sentence as `{"error": "…"}`. A request that
is not JSON of this shape returns `The pattern question was not in the form Sovra expects.`
The guest read is capped at 8 KB (8192 bytes).

On success `answer` mines baskets whose `plugin_id` equals the caller. It
does not call `discover` and does not replace the stored insights. Agent
turns and other plugins' observations are not in those baskets. The JSON `HostAnswer` is wrapped as `{"text": "<answer json>"}`.
Each pattern has `description`, `support` (`n/d`), `confidence` and `lift`
only for an association, `status`, and `algorithm`. When `experience` is
set, the answer also counts that activity's successes (`Success` or
`Verified`) and failures on the caller's own usable observations. `Unknown`
is not counted.

The answer does not include observation bodies, source ids, secrets, private
reasoning, or another plugin's observations. Descriptions avoid the words
that would leak those fields: unusual says `stands out`, recurs says
`keeps happening`, changed says `changed`, out of date says `is out of date`,
and flow steps are joined with ` → `.

Workspace code asks with `WorkspaceAction::QueryMining` and the same
`HostQuery`. A wider consent is the same refusal. The workspace observation
for that question uses activity `query-mining`.

## Suggestions from the same history

Suggestions are computed from the observations, not by a second miner.
[`suggest.rs`](../crates/sovra-core/src/mining/suggest.rs) is that code.
`SuggestionEffects::LOCAL` is `starts_training: false` and
`leaves_computer: false`. Recommending, labeling, and looking do not change
weights, start training, or send the history anywhere.

### A helper to approve

On an empty query, `present_with` may set `pending` from the diversified
matches. It prefers a flow over a sequence when both have at least two
steps. Otherwise the stronger pattern wins. The proposal starts with
`confirmed: false`.

| Field | How it is built |
| --- | --- |
| `name` | `helper-` plus the steps joined by `-`, cut to 64 bytes and stripped of a trailing hyphen. Dropped when that is not a valid skill name |
| `title` | `Help with ` plus the steps joined by `, then ` |
| `description` | `When {first} happens, continue with {the rest}. You choose when to use it.` |
| `example` | `/{name} Continue from my {first}` |

The report line is `A helper is ready for you to add: {title}. {description} It is not added until you choose Add this helper.`
The offer name is returned on the report. The proposal is not in the skill
catalogue and writes no fact.

`confirm_named` is the only function that sets `confirmed`. It confirms the
pending proposal when the name matches, and returns `NotASkill` when there
is no pending proposal or the name differs. A second confirm of the same
name returns the already confirmed proposal. `skill_from_confirmed` refuses
an unconfirmed proposal. `insert_confirmed` refuses an unconfirmed proposal
and a name that is already in the catalogue (`That helper is already available.`).
The skill it inserts is a procedure, not built-in, with no tools.

The Knowledge button **Add this helper** sends `ConfirmHelper` with that
offer name. `/confirm-helper` with no extra words, and **Try in chat** on
**Add the helper you were offered**, send the same command with an empty
argument. The Knowledge place
then uses the offer it is already showing, so the name that is confirmed is
the same one. A typed name is used when the person supplies one. If there is
no offer and no name, nothing is sent and the place says `There is no helper to add yet. Look at what happened first. Nothing was added.`
The runtime confirms, builds the skill, and reuses the existing save path.
Until that confirm, the proposal is not a skill and not a fact.

### Which helper to try first

`/try-first` and **Which helper should I try?** send `RecommendHelper`.
The runtime scores enabled catalogue names against observation activities.
A usable observation counts only when its activity equals one of those
names. `Success` and `Verified` increment successes. `Failure` increments
failures. `Unknown` is ignored, which is why `agent-turn` does not vote.
The winner must have at least one success and strictly more successes than
the next helper. If two helpers share the highest success count, there is no recommendation.
Fewer failures and name order do not choose a winner.
The sentence is `Try {name} first. It succeeded N times and failed M times.`, with
`once` for one and `never failed` for none.

### What is ready to teach

`/what-to-teach` and **What is ready to teach?** send `LabelTeaching`.
Labels group usable observations by source id. They do not read files and
do not start training.

The span is the earliest and latest run end among usable observations. For
each source:

| Mark | When | Sentence |
| --- | --- | --- |
| Out of date | The source's last run end is before the latest, the span is not zero, and the age is at least half the span (`1/2`, which is stricter than the pattern floor) | `{id} is out of date for teaching: you have done newer work since.` |
| Needs more care | Not out of date, and failures are greater than successes, with at least one failure | `{id} needs more care before teaching: it failed more often than it worked.` |
| Ready | Not out of date, successes are at least 2, and successes exceed failures | `{id} is ready to teach. Nothing starts until you teach it yourself.` |
| Omitted | One success, or no decided outcomes | No line |

Two successful saves of the same title are ready. Two failed saves of the
same title need more care. One save is omitted. Nothing is taught until the
person teaches it themselves, on the Training page, with that page's own
switch.
