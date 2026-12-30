# Skills and folder knowledge

Use **Skills** to discover what Sovra can do and keep reusable instructions.
Use **Knowledge → Files** to grant access to folders and search their saved text.
Neither an imported skill nor a model's request grants access to new files or tools.

## Find and use a skill

Choose **Help & examples** on a skill to see what it does in Chat. You can
also type a bare shortcut such as `/groups` or `/browse-the-web` and press
Enter, or type its name (`table`), `/help table`, or `/table help`.
The guide explains what the skill does with short capability highlights.
For skills that take a request, choose **Use skill** to place the skill pill in
the message box with a greyed-out example hint that disappears as soon as you
start typing. Skills that open a page or run directly offer their open action
in the header, and `/groups` lists all eight group pages with **Open**.
Commands with arguments (such as `/groups invite` or `/web-search Paris weather`)
run directly as usual. **Close** returns to the conversation and keeps an
existing draft.

If a skill requires a connector or official plugin that is not ready yet (such
as Chrome helper, Google, Microsoft 365, GitHub, local database plugin,
Raspberry Pi plugin, WhatsApp/Telegram, online storage, or Voice), Chat shows
an inline setup card asking whether to connect or install it right there, with
live step-by-step progress, retry on error, and a fallback button to open
**Connections** or **Plugins**. While setup runs, pressing Enter again or
tapping setup on a paired phone shows progress without restarting the task.
For Voice, choose **Open Plugins** to reach **Download Voice** or **Turn on
Voice**. Voice is ready when the computer supports it, its download has finished
and Voice is installed and turned on. The Say shortcuts use the same Voice setup.

The local database and Raspberry Pi cards check which repository supplied
the installed plugin. If another plugin uses the same identifier, choose
**Open Plugins** and check **Your plugins**. Sovra leaves that plugin alone.

Try `group`, `/groups`, or “Can you see the group I created?” to see the
[Groups](groups.md) on this computer. The guide stays out of conversation history
and works without connecting an AI. If you want to search a WhatsApp group, say
WhatsApp.

1. Open **Skills** and search or browse the capability cards.
2. Choose **Try in chat** to put most skills in your draft as a pill with the skill's
   title and icon. **Try the example** also fills a sample request when the card shows
   one. Edit the request, then press **Send**. **Open workspace** and **Open now** open
   that place immediately. Coding-page skills, such as a goal or a code review, open
   Code instead of filling a shortcut. **Build a website or get help with code** fills
   an ordinary sentence.

   A message you typed and did not send is never written over. **Try in chat** puts
   the shortcut in front of it. An example cannot be combined with it, so Sovra
   keeps your message, names the example in a line over the box and lets you choose
   **Keep my message** or **Replace it**. Escape keeps it, and so does writing on.
   The box in Code asks the same way. In a small window, something open that covers
   the chat, such as a workflow, is put away so that you see the box. Buttons
   that only open a page leave the box alone. From a paired phone the button changes
   nothing and says that a draft waits on the computer.
3. You can also type `/` in the message box. Use Tab to complete a shortcut,
   then type your request. Press Enter on the full shortcut alone to see help.

Workflows that you have run or switched on stand in a group of their own, **Your
workflows**, each marked **Workflow** with its name in quotes. **Run** starts it, and so
does its shortcut. See [Run it by its name](workflows.md#run-it-by-its-name).

Press **New Chat** or send `/new` and choose **Start fresh chat**.
The cursor goes to the empty message box. Send `/help` and choose
**Browse all skills**. Every new chat also shows an animated reminder
to try `/help`, even before you connect an AI. That
shortcut is drawn as a book icon in a pill.
The reminder types `/help` three times and then stands still. It also goes when you
start a draft; reduced-motion settings show the complete reminder without animation.

An explicit shortcut selects a procedure before model execution. Some actions,
such as opening a page, do not need a model call. Model procedures keep your
request separate from their instruction text.

## Find patterns in what you have done

Four Skills cards cover this. Each one has **Try in chat**. That button runs
the card immediately, clears the message box, and does not wait for **Send**.

| Card | Shortcut | Where the result opens |
| --- | --- | --- |
| Find patterns in what you have done | `/find-patterns` | Skills |
| Choose which helper to try first | `/try-first` | Knowledge |
| See what is ready to teach | `/what-to-teach` | Knowledge |
| Add the helper you were offered | `/confirm-helper` | Knowledge |

**Find patterns in what you have done** looks through what you and your plugins
have already done on this computer during this run. It shows steps that often
happen together, steps that follow, groups of similar steps, a step that fails
more than the rest, a step that keeps happening or has changed or looks out of
date, and the usual flow of a piece of work.

**Look at what happened** on Knowledge, and `/find-patterns` with no extra
words, look at every recorded step. On this card, **Try in chat** and **Try
the example** use the example printed on the card, so they look for steps that
include research. `/find-patterns research` is that same narrower look. You
can replace research with another step name. `/find-patterns` switches to
**Skills** and shows the result there. It does not put a draft in the message
box.

While Sovra is looking, it says **Looking through what has already happened.**
If nothing qualifies, it says **Nothing has been found yet.** If it cannot
look, it says **Sovra could not look for patterns just now. Nothing was sent
off this computer.** Quitting Sovra clears this history. The next time you open
it, before anything new happens, the empty sentence is back.

The same section is [What has happened](knowledge.md#what-has-happened). Each
line is a suggestion. The note there says these are suggestions, not saved
facts and not new skills. Nothing is taught to a model, and nothing leaves
this computer. A pattern drops out when a source it relied on is withdrawn or
replaced, or when that use is no longer allowed.

**Choose which helper to try first** (`/try-first`) names the helper that has
succeeded more often than every other helper, and says how many times it
succeeded and how many times it failed. If no helper has succeeded, or two
helpers share the highest success count, it says **Nothing has been found
yet.** The helper stays as it is. Teaching stays off.

**See what is ready to teach** (`/what-to-teach`) says whether work already
saved on this computer is ready to teach, needs more care before teaching, or
is out of date for teaching. A ready line ends with **Nothing starts until you
teach it yourself.** If nothing qualifies, it says **Nothing has been found
yet.** Teaching starts only when you start it on **Training**.

When a look offers a helper, Knowledge shows **Add this helper**. The status
says **A helper is ready for you to add:** the helper's title. **It is not
added until you choose Add this helper.** **Add the helper you were offered**
(`/confirm-helper` with no extra words) is that same choice. After you add it,
Sovra says **You added** the helper's title. **It is a helper now. Nothing was
taught to a model, and nothing left this computer.** If there is no offer, it
says **Choose Add this helper in Knowledge. Nothing was added.**

A plugin can ask the same kind of question about its own allowed activity. The
answer is the measures and whether similar steps succeeded or failed. It does
not include the original records, another plugin's activity, or anything
excluded from this use. The plugin cannot grant itself a wider look.
The record, the floors, and that answer are in [Data mining](data-mining.md).

## Build or change something

In an ordinary chat, say what you want in everyday words, for example “Build a
website for our garden club with meeting times and upcoming events”. While
**Build a website or get help with code** is switched on, Code opens and asks
where to save a new project. Nothing is written until you start it there. See
[Code](code-tab.md). A question about what code means stays in chat. Choosing
this skill from a team chat switches back to an ordinary chat before you send.
A build request you type while still talking with a group stays in that chat
and is saved the same way as `/coding`.

`/coding` also stays in chat. It writes the files, shows the source, and saves
them in your library. A simple website is one page with its styles and script
inside the file. A framework website, with `package.json` and a build script,
is one website project you can run on this computer when you ask. Other source
is saved as code. If nothing was written, Sovra says so and does not claim the
work was saved. The shortcut is not required for the Code path above.

## Use knowledge for training

Reading or searching a folder does not authorize training on it. Turn on
**OK to train on** for the folders, written saved work or About you details you
want to use, then open **Training → Use what I marked**. The
`/train-on-marked` skill opens that flow. The marks are read again when a run
starts. Both small-model training and local chat-model teaching can use this
text; sharing a small-model run with the group also shares pieces of it.
See [Training from marked knowledge](training.md#train-from-what-you-marked).

## Add reusable instructions

1. Choose **Add your own** on Skills.
2. Enter a title, description, and instructions. The title can use your language.
   Leave **Shortcut** blank to generate an unused one.
3. Choose whether to enable **Use it on its own when a request fits**.
4. Save and wait for confirmation. Use **Edit** on the saved skill for later changes.
On a skill you made, the card also offers **Turn off** and **Remove**. When you
can add things to your group, **Share with my group** sends the title,
description, and instructions only; any tools it names stay on this computer.

The editor retains your draft if saving fails. Back asks before discarding
unsaved changes. Typing during a save preserves the newer draft and reminds you
to save again. Further saves update the same skill after its first confirmed save.

**Import** accepts a local skill folder with `SKILL.md`. The package is copied to
managed storage and validated; importing does not run scripts. Instructions and
bounded resources are loaded on demand. Packages have limits on files, bytes,
resource size, and paths. See [the package adapter](../crates/sovra-skills/src/lib.rs)
for the exact validation. Keep credentials out of skill files.

When automatic use is enabled, the model receives a bounded list of applicable
skill descriptions and may call `load_skill`. Installed procedures have priority;
tool availability constrains the list. A model-selected skill is not treated as
an explicit user selection. Untrusted messaging senders do not receive private
skills or their resources. Package metadata can disable automatic use with
`sovra-auto-apply: false` or `disable-model-invocation: true`.
`sovra-example` in a skill's metadata is the everyday request its **Skills** page
card shows and **Try the example** puts in the chat.

## Work in a project

In **Skills**, try the project examples. In chat, type `@`, choose the project
and try `/note Budget: Allow 500`, `/todo call Malik tomorrow at 9am` or
`/project-meeting Weekly`. In a project chat, `/project-help` shows the
available commands immediately. For a shortcut such as `/note`, choose
**Use skill** and type your own words over the hint. If you start outside a
project, choose one and review your words before sending.

Send `/record` and choose **Review recording options**, or send `/record screen`
to select the screen for [review](projects.md#record-a-meeting). Only
**Start recording** on the computer begins recording.

## Add and read folders

1. Open **Knowledge → Files** and add folders, or send `/index-folder` in chat
   and choose **Connect folder**.
2. Select one or more folders in the native picker. Cancelling keeps your chat draft.
3. Wait for scan progress and review the **Scan report** for unreadable, skipped,
   or partially read files. Registration alone does not mean a folder is fully read.
4. Search the indexed text or ask a question in chat. Open citations to check the
   saved passage against its source.

Type `@` in regular chat and choose a project, then try
`add todo to check the quote tomorrow at 9am`. The [Meetings skill](projects.md#take-meeting-notes)
opens with `/meetings` in a project chat or `/meetings Kitchen refit` elsewhere.

In a [project chat](projects.md), use `Ask files: What is the rent?` or
`/search-files What is the rent?` to restrict the answer to currently enabled
project documents. Put the full question in the message. Sovra checks the
indexed passages again before showing the answer. If no current source can be
identified, check the source switch and reading status, then retry. Numbered
**Document references** identify the document and extracted lines. When an
answer omits citation numbers, the list may include matching passages with
a reminder to verify them. A saved reply keeps its references on paired phones.

The index stores snapshots of extracted text and file metadata, not a backup of
all original bytes. Ordinary chat and eligible helpers can retrieve relevant
passages without a filename in the question. The query's folder grants still
bound access. External models may receive retrieved passages when answering.

Use **Refresh** to reconcile changes, or **Retry scan** after a failed,
interrupted, or cancelled scan. **Pause updates** stops automatic updates;
cancelling a scan also pauses them. **Remove**, then **Remove index**, revokes
indexed retrieval and deletes that folder's index and saved quotations without
changing the original files. Sovra says the folder is being removed until it
leaves the list. The relationships Sovra read from the folder by itself are out of
sight at once and deleted while it runs. Relationships you accepted keep their
quotation in the index but are no longer shown, because their source is gone.
Re-adding a folder does not restore old revoked access references.

A file that is gone leaves the search at the next scan, and its history stays. This also
works when some folders could not be read: what Sovra read from those before is kept, and
everything else is brought up to date. A cancelled scan takes nothing out. On Linux, files of
a disk that is not connected are kept until it is back, and the **Scan report** names the disk.

On Linux, a folder can contain other drives and parts of the system. Sovra reads
ordinary disks inside it, and leaves these out:

- network drives, connected services such as a mounted cloud drive, and temporary storage
- read-only app and disc images
- the system's own view of running programs and devices (`/proc`, `/sys`), which holds no
  saved files and can show passwords

The **Scan report** names each one. Add a network drive or an image as its own folder to
include it. The system's own view can't be added. If an earlier version of Sovra stored
files from it, they are deleted while Sovra runs, and the scan report says so. On macOS
and Windows no drive is left out for this reason.

Folder settings control document-reading budgets and optional meaning search.
For supported formats, partial-reading warnings, saved-text navigation, and
resource limits, see [Files](files.md#folder-indexing-versus-attachments).
For progress and classification, see [File understanding](file-ontology.md).

## Search, history, and reviewed relationships

- `/search-files` finds relevant saved passages; `/file-catalog` lists observed
  metadata with filters. Filename and report filters use literal text, not SQL,
  regular expressions, or shell globs.
- `/file-history` inspects retained observations and extracted-text versions.
  Filesystem timestamps are not dates of events described inside a document.
  Historical reads require the original folder grant to remain valid.
  History is not a byte-for-byte backup of the original file, and it is not
  where a saved answer keeps its wording.
- `/map-files` proposes relationships grounded in source passages. Review and
  explicitly save a proposal in **Knowledge → Relationships & categories** before it becomes reviewed knowledge. Model
  confidence is not a calibrated truth score. Source access, provenance, and
  revocation remain separate from accepting an interpretation.
- `/file-findings` (**See what's in your folders**) lets a helper use what Sovra
  already worked out on its own. `overview_file_knowledge` gives the counts:
  file kinds, parts of life, kinds of things mentioned, relationship types, and
  how many findings of each kind there are. `list_file_findings` lists one kind
  at a time — `measurement`, `dated_series`, `table`, `relationship`,
  `word_form`, `number_pattern` or `reading_limit` — and can keep only findings
  whose wording or file path contains some text. Each finding carries the path,
  line and a passage reference, and the helper reads that passage before giving
  an exact value. Every chat turn with connected folders tells the model these
  tools exist. With no folder connected to the chat, no folder is searched and only
  `list_indexed_folders` is offered, so the helper can say that one can be connected. Delegated helpers get them with the other read-only file tools;
  they never get `propose_file_knowledge`. When no passage matches a
  question's wording, the turn instead carries up to six findings whose
  wording or file path contains one of its first three distinctive words.
- File search requires every word of a short search. A search of three or
  more distinctive words that matches nothing is retried with any of them,
  ranked so passages with more of the words come first. Every timestamp in a
  file tool result also has a `<name>_utc` copy in plain UTC.
- Matching passages are inserted just before the latest question. An AI under 20 billion
  parameters gets them before the conversation instead, which it follows better. One that
  cannot use tools gets the passages alone and is told it cannot search further. For Ollama,
  OpenAI-compatible servers and OpenRouter, Sovra then sends one leading system
  message and turns any later system entry into a user-role note. Some servers
  keep only the first system message or reject later ones.
- A question that sounds current ("latest", "today") is forced to web search
  only when the connected folders have no matching passage, unless the person
  explicitly asks to search the web.
- `query_file_knowledge` looks up saved relationships. It does not return the
  whole graph at once. Filter by text, one thing, or a relationship type from
  the overview, and narrow the question if the answer is cut short. Each one's
  `basis.tier` says where it came from: `deterministic_extraction` (a table),
  `heuristic_extraction` (sentence wording, so check the cited passage), or
  `model_inference` (a helper's proposal that you approved).

Reviewed proposals can introduce a stable domain class or property identifier.
A property declares the subject and object classes it accepts. Follow a named
relationship in either direction or use **is a** to follow the category hierarchy.
The review retains the cited version and rejects incompatible endpoints and
category cycles. For local analysis across private notes, files, and saved work,
see [Explore your sources](knowledge.md#explore-your-sources).

Readers use opaque, version-bound references. Refreshing or revoking a source
invalidates stale current references instead of combining passages from different
versions. Partial text remains labelled even when every saved part has been read.

## Save the wording you read

On **Your folders**, search first, then press **Save this answer** under the
passage you want to keep. You do not need a shortcut to do this.

The saved card names three things:

- **File** — the file the passage came from.
- **Passage** — the lines and the wording Sovra read.
- **Read on** — the day that version was read, on your own clock. This is not a date written
  in the file, and it is not the time the file was last modified.

The folder index keeps the quotation and its citation across restarts. Repeated saves of the same passage keep one card. Search again to
see the updated text. The card under **Answers you saved** still shows the
wording, file, lines, and read date from the version you saved.

Saving does not change the file. If you remove the folder, that saved answer
is deleted with its grant. `/file-history` still only inspects retained
observations.

## Meaning search

Connected folders prepare meaning search automatically with the helper built into
Sovra, entirely on this computer. It works alongside matching words in chat,
`/search-files`, and Knowledge search. It knows English best. Preparation runs in
small background batches; progress and unread-file notices describe actual coverage.
Repeated copies of the same file contribute each passage once. Separate documents
remain distinct even when they share wording. The built-in helper excludes
low-similarity results using its own match gate. Local preparation is not limited
by the service index's 20,000-passage cap.

A chosen service remains selected. **Turn off search by meaning** is remembered
across restarts. Older indexes did not record an off choice separately from an
unconfigured folder; folders without a saved service adopt the local helper when
upgrading. The local model's contract ID is stored with its vectors, and changing
the bundled model rebuilds them. Folder removal revokes access and deletes its
search data.

**Change search helper** offers the built-in helper and configured services.
Choosing a service explicitly authorizes sending this folder's extracted passages
and future questions to that destination. The supported transports are Ollama
`/api/embed` and compatible `/embeddings`; requests may incur costs. Editing the
service destination requires choosing again. Adding a folder never authorizes
sending its bulk contents to an external search service.

When every passage is prepared, Sovra rests until a scan or a settings change says
there may be more; it also looks once a minute, which costs a few milliseconds. A
folder is counted once after its files changed, in parts of about 0.2 seconds. If
counting it takes longer than a second, the next count waits 20 times as long, so
the number shown for a very large, busy folder can be some minutes old.

Lexical search remains available independently. Vector search checks current
versions and grants, scans eligible vectors within its bounded deadline, and does
not establish large-corpus semantic quality. See [Retrieval benchmarks](knowledge-benchmark.md).

## Developer reference

| Boundary | Source |
| --- | --- |
| Skill catalog, shortcuts, validation, automatic-use guide | [core skills](../crates/sovra-core/src/skills.rs) |
| Built-in capability registration | [catalog](../crates/sovra-core/src/skills/builtin.rs) |
| Package IO and resources | [sovra-skills](../crates/sovra-skills/src/lib.rs) |
| Skill tools and dispatch | [ADK](../crates/sovra-adk/src/skills.rs), [runtime](../crates/sovra-runtime/src/skills.rs) |
| File versions, grants, queries, and reviewed knowledge | [core file index](../crates/sovra-core/src/file_index) |
| SQLite storage and readers | [file index adapter](../crates/sovra-files/src/index) |

The code also contains summary storage, clustering, and provider adapters.
These are library foundations: there is no integrated automatic summary scheduler
or desktop summary-generation workflow. They must not be presented as a working
user feature. File changes through terminal tools use the separate
[terminal approval flow](terminal.md); indexing itself does not edit source files.
