# Company records

Open **Artifacts → Records**. It opens on [Decisions](decisions.md); the
row at the top of the page leads to four more kinds of record and one settings
page. Each works for any company: you bring the wording, and Sovra ships
no rules for a market, licence or industry.

| Page | What it keeps | Also opens with |
| --- | --- | --- |
| **Outside parties** | One page per vendor, partner, tool or service, with the same headings every time | `/outside-parties` |
| **Pieces of work** | What the company knows about one customer, deal, project or team, open only to the people on it, with a check before new work starts | `/pieces-of-work` |
| **Packs** | One saved pack for whoever asks, showing the working | `/packs` |
| **Plans** | A recovery plan, or a plan for stopping a product, tied to live decisions and outside parties | `/plans` |
| **Record settings** | The language of record, this computer's name and the pack headings | `/record-language` |

Each has a card on **Skills**. Dated answers are saved in **Knowledge → Folders** with
**Save this answer**; see [Skills and file knowledge](skills-and-file-knowledge.md).

Nothing on this page is sent, filed or shared. A record is kept when **Save
outside party**, **Save piece of work**, **Save pack** or **Save plan**
succeeds. A plan counts only after a second person accepts it.

## What every record has

- **Versions.** **Save a new version** keeps the earlier wording. **Earlier
  versions** shows them, marked historical. A record holds up to 128 versions.
- **No delete.** A record is ended with a reason instead: **Stop using this
  outside party**, **Close this piece of work**, **Withdraw this pack** or **End
  this plan**. Its wording and history stay readable.
- **Who and when.** Each version records the signed-in account that saved it and
  the time, on this computer's clock with its offset.
- **A copy.** **Copy record and history** puts a dated, readable copy of every
  version on the clipboard. A pack uses **Copy this pack** for the same copy.
- **The first heading.** Its wording is required on every kind. Later headings
  may stay empty and then read **Nothing written yet**.
- **Stale pages cannot overwrite.** If someone else saved the record after you
  opened it, your save is refused and your fields stay on the form.

A failed save keeps your fields. **Back** asks before discarding unsaved changes.

## Outside parties

Choose **New outside party**, name it, and say whether it is a vendor, partner,
tool or service. The headings are always the same:

1. What it is
2. Why we use it
3. Who owns it inside the company
4. What was checked
5. What is watched
6. What has gone wrong

Only the first is required; an empty heading reads **Nothing written yet**. Write
**When it expires** as `YYYY-MM-DD`, a real day from 1970 to 9999, or leave it
empty when there is no end date.
At the start of that day on your own clock the page reads **Expired — look at
this page again**. Sovra does not send a reminder or watch the outside party
itself; it shows what you wrote and the date you gave.

## Pieces of work

A piece of work holds the company's knowledge about one customer, deal, project
or team under three headings: **What this work is**, **What we know** and **What
we agreed**. It also keeps four lists, one entry on each line:

- **Who we act for**
- **The other side**
- **People on this work**
- **Promises that limit other work**

**What this work is** and at least one line under **Who we act for** are
required. Each list holds at most 64 lines, and at most 64 accounts can open
one piece of work.

### The wall

Under **Who can open this work?** tick the accounts on this computer that are on
it. You stay on any work you save. Everyone else sees only that a piece of work
exists, what kind it is and whom to ask. They cannot open it, edit it or close
it, and its name and lists are not sent to their screen.

The wall uses the app's local accounts. A guest visit cannot keep or open walled
work. A name-only account is not proof of identity: someone with access to this
computer can reopen it. Use your company's own account practices.

What is written inside a piece of work is not fed to chat, is not added to what
Sovra remembers, and is not sent through [Groups](groups.md). Sharing a sentence
with a group stays a separate choice you make on the Groups page. Smaller circles
in Groups work as before.

### The check before new work starts

Every save of a piece of work is checked first against every other open piece of
work on this computer, including work you are not on. **Check for a clash** runs
the same check without saving. It reports three things:

| It says | When |
| --- | --- |
| **The company already holds the other side** | A name under **Who we act for** is **The other side** in another piece of work, or the reverse |
| **A promise names this party** | A line under **Promises that limit other work** names a party to the other piece of work, in either direction |
| **The same person in two places** | A person is on both pieces of work, or is on one and a party to the other |

When anything is found, nothing is saved. The page lists each clash. For work you
are not on it says only that there is a clash and whom to ask; that work's name
and the wording of its promises stay inside it. Choose **Save this work anyway**
to go ahead, or **Go back to the form**. The saved version keeps what the check
said: how many other open pieces of work were read and each clash the person saw.

Sovra matches names as you wrote them, ignoring capital letters and punctuation.
`Acme, Ltd.` and `acme ltd` are one name. `Acme Limited` is a different one, so
write names the same way each time. A promise matches a name only as whole words.
Sovra does not judge whether a match is a problem; that is a person's call.
Closed work is not compared. More than 5,000 pieces of work on this computer,
closed ones included, refuses the check; it does not read past that.

## Packs

A pack is one saved record to hand to a customer, a board, an insurer, an
auditor or someone else. First open **Record settings** and name this computer;
a pack will not save without that.

Choose **New pack**, say what it is about and who it is for, and write under your
company's headings. Then tick what it shows:

- **Decisions and outside parties.** For each decision the pack records the
  answer, who drafted it, who accepted it and when, its review date, the
  documents it cited, and the model that wrote the chat reply it started from.
  A decision written by a person says so.
- **Saved answers.** Each keeps the file, the lines, the wording and the day that
  version was read. A later edit of the file does not change the pack.

Tick at least one decision, outside party or saved answer. The pack is saved
with what each of those said on that day, the name of the computer, and the
language of record. **Copy this pack** puts the whole pack on the clipboard as
text, ready to paste into a document or a message.

Every time a pack is opened, Sovra reads each decision and outside party again
and says whether it is unchanged, has changed, is no longer live, has lost
earlier versions, or could not be found on this computer. That is how a pack
shows that the history it relied on is still kept.

The model is recorded for decisions started with **Record a decision** under a
chat reply from this version on. Decisions started that way earlier say the
model was not recorded.

## Plans

A plan is a **Recovery plan** or a **Plan for stopping a product**. Its headings
are always the same: what it covers, what starts it, the steps in order, who
leads and who must be told, and how you will know it worked. It needs a date to
look at it again, and it must be tied to at least one decision or outside party.

Saving keeps a draft. A second person signs in with their own account and
chooses **Accept as the company's plan**, then **Confirm acceptance**. Anyone who
saved a version of the plan cannot accept it, and a guest cannot accept or end
one. See [Decision records](decisions.md#accept-a-company-position) for switching
accounts.

A plan cannot drift from what the company does:

- When a decision or outside party it is tied to is edited, ended, expired, no
  longer accepted, missing, or has lost earlier versions, the open plan reads
  **Needs another look** and names which.
- A plan in that state cannot be accepted. Open what changed, then choose **Save
  a new version** of the plan so it records what it sees now.
- On its date the plan reads **Review due — look at this plan again**. It cannot
  be accepted until a new version gives a later date. Its date is a real day
  from 1970 to 9999.

Sovra checks the ties and the date. It does not test whether the steps work or
start a plan when something happens.

## Record settings

| Setting | What it does |
| --- | --- |
| **Language of record** | The wording in this language is the record |
| **Second language** | Adds a second box under every heading. That wording sits beside the record and is marked as not the record |
| **This computer's name in your records** | The name a pack gives for the computer it was made on |
| **Pack headings** | The headings every new pack uses, one on each line, up to 12. Empty uses *What was asked*, *What we answered*, *What we relied on*, *Who to contact* |

Each version of a record keeps the languages and computer name that were in force
when it was saved, so a later change does not rewrite earlier records. A pack
form opened before the headings changed is refused; open the form again.

Sovra does not translate. A person writes both wordings. A second language needs
a language of record first, and the two must differ. Decision records and saved
answers keep the single wording they were written or read in.

Settings need your own account; a guest cannot change them.

## Limits

- Records live in the local database on this computer and are shared by its
  local accounts, apart from walled pieces of work. They are not sent to other
  computers or phones.
- The list of a kind shows the status from its own date and acceptance. **Needs
  another look** appears when a plan or pack is opened, which is when its ties
  are read again.
- A form offers the first 100 decisions and the first 100 outside parties to tie
  to, and the saved answers already loaded in **Knowledge → Folders**. A tie already saved
  stays on the form even when it is past those first 100.
- A record ties to at most 32 records and quotes at most 32 saved answers.
- Acceptance records the signed-in local account. It is not a digital signature.

## If something is refused

| What you see | What to do |
| --- | --- |
| You are not on this piece of work | Ask the person named on its card to add your account |
| Sign in with your own account | A guest visit cannot keep walled work, accept a plan, end a record or change settings |
| A second person must sign in | Someone who has not saved any version of the plan accepts it |
| A decision or outside party this plan is tied to has changed | Open the plan to see which, then save a new version |
| Name this computer under Record settings first | Open **Record settings**, write a name, save, then save the pack |
| Your company's pack headings changed | Go back and choose **New pack** or **Save a new version** again |
| This record changed. Reopen it | Someone saved it after you opened it. Go back and open it again |

## Storage and tests

All four kinds and the settings share one table in the local memory database,
keyed by kind and ID. Schema version 15 adds it without changing saved work.
Lists load 100 summaries at a time in name order.

Core owns the kinds (one row each in `records::KINDS`), validation, versions,
acceptance, the wall, the check for a clash and how ties stand. The auth actor
runs record commands in order with account changes, so the wall always reads the
person signed in when the command is reached. The store checks the revision
inside one transaction. Events acknowledge only committed writes.

Tests cover the pure rules, real store round-trips and stale writes, the
Client/account/disk lifecycle across a restart, and the native page at the
minimum and wide window sizes and 200% interface size in both themes. All gates
run through `cargo xtask ci`.
