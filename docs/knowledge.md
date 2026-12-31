# Reviewing what Sovra knows

Open **Knowledge** and use **Search your knowledge** to find information across
files, projects, saved personal details and saved work. Folder search combines matching
words with meaning search. Meaning search returns the best matching passage per
document so one long file does not crowd out other matches. By default that uses
the helper built into Sovra, on this computer, so no service setup is needed. Word
matches still work while meaning search is preparing, and if you turn it off on a
folder under **Files**. **Add folders** is beside search, with a short
folder-status summary. Results show the source and a short excerpt. **Show
connections and analysis** opens the optional evidence map and measurements.
In the top header bar beside **Overview**, **Knowledge map** opens the global
map in one click. Below
search, **Files** shows folder activity. Secondary tools sit behind **More in
Knowledge** (closed by default): **What has happened**, **Relationships &
categories** (how things in your files connect and what kind each file is, plus
the optional knowledge map), **About you** (saved personal details), **People**
(contacts), and **Guide** (how Sovra remembers). Expand the sections you need
together. **Overview** folds **More in Knowledge** and every open section back up
and returns to search. You can reopen the last search results there.

To find a decision in a [project](projects.md), try a phrase from the meeting
notes or a task on the board. Search includes up to six matching project
descriptions, meetings and active cards. **Read source wording** shows the
record, and **Open project** takes you back to that project. Files and notes
are searchable after scanning. A folder connected separately in **Knowledge**
stays available under that separate permission.

This is your own view. Looking across projects here keeps their chat permissions
in place. Opening the map or reading a project result does not copy the project
into personal memory, training data or a group. If sources change, search again
to see the latest wording.

## What has happened

**What has happened** is under **More in Knowledge** on this page, apart from
**Files** and **About you**. It looks at steps you and your plugins have already taken
during this run of Sovra. The note on the section reads: **These are
suggestions, not saved facts and not new skills. Nothing is taught to a model,
and nothing leaves this computer.** Quitting Sovra clears this history. The next
time you open it, before anything new happens, the status is **Nothing has
been found yet.**

Choose **Look at what happened**. Sovra says **Looking through what has
already happened.** It then lists, in plain words, steps that often happen
together, steps that follow, groups of similar steps, a step that fails more
than the rest, a step that keeps happening or has changed or looks out of
date, and the usual flow of a piece of work. If nothing qualifies, the status
returns to **Nothing has been found yet.** If Sovra cannot look, the status is
**Sovra could not look for patterns just now. Nothing was sent off this
computer.**

The same look is on Skills. Open **Find patterns in what you have done**.
**Try in chat** and **Try the example** use the example on that card, so they
look for steps that include research. Type `/find-patterns` to look at every
recorded step, or `/find-patterns research` for that narrower look. You can
replace research with another step name. Those shortcuts switch to **Skills**,
clear the message box, and show the result there. They do not send a chat.
See [Find patterns in what you have done](skills-and-file-knowledge.md#find-patterns-in-what-you-have-done).

Choose **Which helper should I try?** or type `/try-first`. The Skills card is
**Choose which helper to try first**. Sovra names the helper that has succeeded
more often than every other helper, and says how many times it succeeded and
how many times it failed. If no helper has succeeded, or two helpers share the
highest success count, the status is **Nothing has been found yet.** The
helper stays as it is. Teaching stays off.

Choose **What is ready to teach?** or type `/what-to-teach`. The Skills card is
**See what is ready to teach**. Sovra looks at work already saved on this
computer. A line says that work is ready to teach, needs more care before
teaching, or is out of date for teaching. A ready line ends with **Nothing
starts until you teach it yourself.** If nothing qualifies, the status is
**Nothing has been found yet.** Teaching starts only when you start it on
**Training**.

When a look offers a helper, **Add this helper** appears. The status says **A
helper is ready for you to add:** the helper's title. **It is not added until
you choose Add this helper.** **Add the helper you were offered** on Skills,
or `/confirm-helper` with no extra words, is that same choice and opens
Knowledge. After it is added, Sovra says **You added** the helper's title.
**It is a helper now. Nothing was taught to a model, and nothing left this
computer.** If there is no offer, the status is **Choose Add this helper in
Knowledge. Nothing was added.**

How a step becomes one of those lines is in [Data mining](data-mining.md).

## About you

The section opens with **What I know about you**. **Remember across conversations**
controls automatic learning and recall. Turn it off to pause both; your saved
history stays available. Messages used for learning may be sent to your selected
AI service, even though the resulting details are stored on this computer.

**OK to train on** is beside that switch. It lets [Training](training.md#train-from-what-you-marked)
learn from your current saved details. It starts off. Folders under **Files** and
written saved work each have their own switch, which also starts off.

**Your saved knowledge** shows how many details are saved, still being learned, or
need attention. **Add a detail** opens **Tell me something to remember**. **Save
detail** keeps that note on this computer exactly as you write it. **Explore by
subject**, **Browse all subjects**, and **Browse original records** open that
information from different starting points. If some messages could not be learned
from, **Try failed messages again** retries them after you choose a working AI in
Models. **Recent activity**, when checks have run, lists the latest eight, newest
first.

Your helpers keep the lasting details about you in mind in every private chat,
whatever you ask: your name, what you like, where you live, the people in your life.
Notes you typed come first, but only up to half of the list, so a long set of
notes cannot push out details from chats about you. Further notes fill any places
those details leave empty. Together that is up to 20, newest first within each
group. They shape the reply without being read back to you. A detail
about someone else is used only when a question mentions it. Correct or remove a
detail here and the next reply uses the change.

Search saved details by a name, topic or project, then choose **Search / refresh**.
**Include history** shows earlier and stopped details. **Older memories** continues
the list when more details exist. **Back to newest** returns after you page. Open a detail to inspect its wording,
dates and supporting record. **Back to memories** returns to the list. An original
record can be saved even when no useful detail was extracted from it. Extraction
runs in the background, so a detail from a new message may appear only later.

Use **Read full original message** when the excerpt is shortened (**Show shorter
excerpt** folds it again), **Read original record**, **Read original message**,
**Browse supporting records**, or **View linked details** where offered to move
between an interpretation and its evidence.
**What Sovra checked** citation cards in chat open the same Knowledge records
and show how many sources were used.
A citation is a navigation aid, not proof that a reply is correct.

**Find related memories in chat**, at the bottom of **About you**, finds a saved
detail by what it means, not only by the words in it: asking for "a snack" can
bring up a peanut allergy. It works from the start with the helper **Built into
Sovra**, which runs on this computer: nothing is sent anywhere, nothing is
downloaded and it costs nothing. It knows English best. Details in other languages
are still found by matching words, and text the helper has no words for is not
matched by meaning. **Choose a search helper** offers a model on a service you set
up in Models instead. That sends your saved details, including earlier versions and
later questions, to that service, which may charge. **Turn off search by meaning**
leaves matching words only, and it stays off until you choose again.

## Open the knowledge map

Choose **Knowledge map** in the Knowledge top header bar (or **Knowledge → Relationships & categories → Open knowledge map**). The map opens without a search. Each connected folder shows how many files the last scan found, with counts for its file kinds and life areas. Finding totals sit on their own points. Beside **Knowledge map**, a line reads how many **points drawn** and **connections drawn** are in the current view. In a narrow window that line is inside **Filters**. The graph fills the workspace. Open **Search and filters** (**Filters** in a
narrow window) for the coloured collection buttons — **Files**, **Findings**, **Relationships**, **About you**, **Saved work**, **People**, **Group knowledge** and **Projects** — and the other display controls. Each collection can be shown or hidden on its own. **Back to Knowledge** restores
the regular workspace. In a narrow window the visible label is **Back**; its name is still **Back to Knowledge**.

**Projects** starts on. Select a project to see its chats, enabled notes and
files, linked folders, linked artifacts, meetings and active tasks. Follow the links from a meeting
to the cards it created or from a conversation to its saved work and personal
details. **Open project** returns to the workspace. When you put a project away,
its points disappear from this collection. Restore it to bring them back.

Select a point and choose **Draw connected records** to add its next page to the
same drawing. **Draw more across collections** adds a page from each enabled collection
and folder. **Stop adding pages** halts that while it is still running.
**Group by connections** brings related points closer together.
**Find on map** steps through drawn points matching your words. Pressing Enter in that box adds matching sources instead, the same as **Add search results**. Select a saved relationship to follow its subject, object and
cited passage. A **mentions topic** link means two records use the same label.
**Add search results** can bring matching excerpts and equivalent readings from
files, projects, saved details and artifacts onto the map. Each source keeps its own identity.

Scroll up over the graph to zoom in at the pointer, or scroll down to zoom out.
**Ctrl+wheel** changes the size of the whole interface. In the memory graph,
use **Alt+wheel** or the **+** and **−** buttons to zoom just the graph.
Hover over a point or its label to highlight its direct neighbours and the links between them.
Unrelated points and links turn grey. Moving away restores the map and keeps your selected record open.
Drag to pan. Pinch and the zoom buttons also work. **Fit map** restores the overview. Use **Neighbours only** to inspect one point and its direct links.
**Read as a list** gives keyboard access to the points and their connections.
**Include history** reopens the map with earlier records, file observations and
replaced relationships available. **Refresh** reads the local sources again.

The layout uses collection aggregates, indexed continuation pages, batched line
drawing and a limited number of non-overlapping labels. The design draws on
[research on large graph hierarchies](https://www.cs.ubc.ca/labs/imager/tr/2009/Archambault_TugGraph_PacificVis/)
and [Cytoscape’s rendering guidance](https://js.cytoscape.org/#performance).

## Explore your sources

After searching, **Show connections and analysis → Evidence map** shows how many excerpts and shared connections the search
returned. Choose an equivalent measurement or a linked identifier path, then
select a source to see its original line, date and findings. **All matching
sources** includes excerpts without a shared connection. **Source list** opens
the full set of result cards. Equal quantities can come from separate events.

Open **Knowledge** or use `/explore-knowledge`. Describe what you want to find and choose **Search**. For example, if a file says “Juniper weighs
0.5 kg”, your note says “My Juniper weighed 500 g”, and an artifact contains the
same reading, search for **Juniper**. The result names the sources that agree.
**Read source wording** shows the text used for each calculation. **Open saved work**,
**Open original record**, or **Browse source folder** opens that source.

Explore queries current folder grants, available private recall, and the current
versions of saved artifacts on this computer. Calculations run locally when you
search. A source that cannot answer reports its own status. The Files history
reader and About you record views remain the places to check earlier readings,
world-validity dates, corrections, and withdrawn evidence.

| Question | What the result uses |
| --- | --- |
| What kind of thing is this and how does it relate? | A table with `subject,predicate,object` gives ordered, named statements. Add `subject_type,object_type` to check a declared property. A shared namespaced ID can connect two sources. Simple English statements are labelled **possible connection from wording**. Sovra saves compatible source relationships during indexing. Wording in code, programs, archives and data files is not read as a fact; a relationship a table names outright still counts. |
| What shape do the samples form? | Two to sixteen numeric coordinate columns named `x`, `y`, `z`, or `dim1` through `dimN`, in a common scale. The first 64 points give connected-component and loop counts at stated Euclidean distances, including the longest loop’s birth and death when present. |
| What type of dataset fits? | Column names, finite numeric values, dates, units and missing cells provide the evidence. Optional named profiles keep ties visible. An unrecognized table is reported as unknown. |
| Do the measurements agree? | Decimal readings keep their original units and use compatible base units for comparison. Supply `value,unit,instrument,calibration_date,reference,uncertainty` for context. Add `reference_value,reference_unit,tolerance` for an accuracy check. Tolerance and uncertainty use the reading’s unit. Supported dimensions are mass, length, time, volume, temperature, pressure and ratio. |
| Which forms match? | Under **Search options**, **Language of your files** lists English, French, German, Spanish, Italian, Portuguese, Dutch or Arabic. English is selected at the start. Word stems and observed changes explain matches. Folder identifiers such as `SITE-778` retain literal-token retrieval. Black-and-white image masks and plain `P1` bitmap text report foreground, erosion, dilation and inner-boundary pixel counts for a stated square and zero border. |
| What happened over time? | Under **Search options**, **Group dated readings by** offers **Minute**, **Hour** or **Day**. Day is selected at the start. Dated table rows use event time, including out-of-order readings. Those windows follow your own clock and time zone, and give counts and means per instrument and compatible unit. A day runs from your midnight to your next midnight, so a day the clocks change is 23 or 25 hours long and says so. Hour and minute windows start on the hour by your clock (in India an hour starts at 15:00 there, not 15:30), and name your zone and its offset, so the hour that happens twice when the clocks go back shows as two hours. A time with an offset or `Z` keeps its exact moment. A date without a time (`2026-12-07`), or a time without an offset (`2026-12-07T09:30`), is read on your clock, so a dated row lands on its own day. |
| What does each result mean? | Source type, provenance, line numbers, measurement units, and wording are readable in text. Possible interpretations retain their label. A shared numeric value establishes agreement on the quantity alone. |

CSV, TSV and Markdown pipe tables can carry observations. Each analysis takes up
to 64 KiB and 1,024 rows. Connected CSV and TSV files that fit this budget use the
whole extracted table, even when a later row matched. Larger files expose the
matching passage and its line range. Mask image inputs are limited to one million
pixels (1,048,576), with opaque black as foreground and white or transparent as
background. SVG uses rendered pixels.

Under **Search options**, **Advanced rules (optional)** also accepts JSON. This example defines a table profile,
an hourly window, and a property whose object must be a grower.

```json
{
  "language": "english",
  "window_seconds": 3600,
  "mask_radius": 1,
  "profiles": [
    {"name": "Scale readings", "required_columns": ["unit", "value"], "numeric_columns": ["value"]}
  ],
  "properties": [
    {"id": "food:grown_by", "subject": {"domain": "product"}, "object": {"domain": "grower"}}
  ]
}
```

The graph uses stable identifiers, declared relationship ends, and a directed
category hierarchy. Topology uses a Vietoris–Rips filtration. Unit normalization
covers a subset of UCUM, and word matching uses language-specific stemmers.
[W3C RDF Schema](https://www.w3.org/TR/rdf-schema/) · [GUDHI Rips complexes](https://gudhi.inria.fr/python/latest/rips_complex_user.html) · [UCUM](https://ucum.org/ucum) · [Snowball algorithms](https://snowballstem.org/algorithms/) · [OpenCV morphology](https://docs.opencv.org/4.x/d9/d61/tutorial_py_morphological_ops.html)

## Explore the connections

**Found in your files** sits inside **Relationships & categories** and shows the live file and finding counts as Sovra analyzes
granted folders locally.
Previously indexed folders catch up from their saved passages.

**Relationships & categories** reads from top to bottom:

| Part | What it shows |
| --- | --- |
| Files sorted, connections, kinds of things, other findings | Those counts from the latest local read, then **Your files are**, **Parts of life they cover**, and **Things they mention**. |
| Suggestions waiting for you | Relationships a helper proposed. Read the file's wording, then **Save these** or **Don't save**. Only shown when there are some. |
| Relationships | Each saved relationship as a short sentence, such as *Basil grown by Anna*, with the kinds of things it joins and how Sovra knows it. Search by a word, or choose **All** or a relationship type found in your files. Open one to see its facts, **Everything about** either side, and **Where it came from**, where **Read** opens the saved passage. Tick **Show changed files** or **Show replaced ones** to see older relationships. |
| More that Sovra noticed | Measurements, dates and times, tables, shapes in pictures and other findings, one kind at a time. A search matches other forms of a word by itself, so word forms are not listed. **Source** shows the passage beside a finding (**Hide source** closes it) and **Show more** pages through the rest. |
| What Sovra can recognise | Folded by default: every relationship type (choose one to filter), kinds of things, kinds of files and parts of life. A type a file defined for itself shows the kinds it joins, such as *grown by (Product → Grower)*. |

Under **About you**, **Your knowledge map** shows the saved details on this page and how they connect. Choose a detail, then **Explore this detail**, to read its story. The coloured filters are **Same subject**, **Same message**, **Earlier version**, and **From a chat**. **Focus on these
connections** narrows the view to the selected detail and its direct connections;
**Show all** restores the overview. **Read as a list** provides a text alternative.
If the picture cannot hold every link, it says more links exist than it shows.
When details are on the page, **Check for repeats** looks through them. Exact repeats stay,
with the older wording kept as an earlier version. Close wording stays separate
until you press **Treat as the same detail**. Nothing is deleted.
The map is a way to explore saved evidence, not a claim that every possible
relationship has been found.

## Correct or stop using information

Corrections keep the earlier version in history rather than overwriting it.
Open a current detail, choose **Edit detail**, then **Save correction**.
**Previous version** opens the earlier wording. **Remove from memory**, then
**Confirm removal**, takes that detail and its corrected versions out of later
recall. Supporting records for that chain stop appearing in memory searches.
A detail with its own support can remain, and the original chats stay.
To stop an entire original record and its linked details, open it and choose
**Stop using this record**, then **Confirm stop using**. Pending checks for that
source are cancelled.

These actions retain records for review; they are not permanent deletion or
secure erasure. Stopped records can still be inspected with **Include history**.
They cannot retract content already sent to a provider or copied
elsewhere. For the exact scope of fact, correction-family and source withdrawal,
see [the memory contract](memory-capture-and-recall.md#how-withdrawal-blocks-recall).

## People and files

**People** lists everyone you can message. The same person can be on a phone
number, WhatsApp, Telegram, and email. WhatsApp groups are listed separately and
are never answered automatically. Nothing is sent until you press Send.
**Message on WhatsApp** or **Message this group** opens a review first. Check the
selected recipient there;
see [Messaging](communications.md). A shared first name does not make two people
the same. **Same person as …** joins two cards only when you know they are one
person. **Add email** and **Add Telegram chat** add another way to reach someone.
Telegram only knows chats that have already written to your bot,
or a chat you add here.

**Files** provides access to folder knowledge. It is separate from private chat
memory and from files attached to one message. See [Files in chat](files.md) and
[Skills and file knowledge](skills-and-file-knowledge.md) for reading, indexing,
source access and model choices.

Under **Your folders**, press **Search files**, then **Save this answer** under a passage. The card
under **Answers you saved** names the file, the lines, the wording, and the day
that version was read. That day is the day Sovra read the version, on your own
clock (this computer's time zone). It is
not a date written in the file, and it is not the file's modified time. A later edit
of the file does not replace the saved wording. A new search shows the updated
text. Saved cards survive an app restart. Removing the folder also deletes its saved quotations. See
[Save the wording you read](skills-and-file-knowledge.md#save-the-wording-you-read).

## Guide

**Guide** is a worked example, not your saved facts. A notice says so and points
you to **About you**. The example follows one memory from the moment it happens
until a newer belief replaces it. The old belief stays as history. Sovra does not
erase it.

The steps are **Something happens**, **A record is kept**, **A current belief**,
**A replacement**, and **History kept**. In the example, Maya says she lives in
Lisbon. Sovra keeps those words, writes a separate current belief, and later
replaces it when she says she moved to Porto. Lisbon remains **Kept as history**.
**Who or what this is about** shows the current belief (Maya and Porto) and the
kept history (Maya and Lisbon), each labelled **Current belief** or **Kept as
history**.

**How Sovra finds a memory** explains that Sovra searches the words in saved
details and uses built-in offline meaning search by default in **About you** and
**Files**, and that searches can still miss things, so open a saved detail and
check its source. Open **About you** and use **Find related memories in chat**
to switch meaning search providers or turn it off.

Before file passages, personal memories, or outbound group answers are stored
or shared, Sovra's deterministic secret scanner checks for recognizable API
keys, private keys, JWTs, and high-entropy credential assignments.

**Show the times Sovra keeps** opens four moments: **When Sovra wrote it down**,
**When it became true**, **When it stopped being true**, and **When a newer
belief took its place**. **Hide the times Sovra keeps** closes them.

Shared knowledge between computers is managed separately in
[Groups](groups.md). Local storage and backup limitations are covered
in [Configuration and local data](configuration.md).
