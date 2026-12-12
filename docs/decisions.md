# Decision records

Keep a decision that should outlive the chat in **Artifacts → Records →
Decisions**.
The **Keep a company decision and its reasons** card on Skills opens the same
page, as does `/decisions`.

## Save a draft

1. Choose **New decision**, or **Record a decision** under a completed chat reply.
   Finish or discard a decision already open before starting another. That draft stays.
2. Write the **Question**, the **Decision** and **Our criteria**.
3. Add the source reference and exact wording of each cited passage. Include
   the file or source, page or lines, and the wording you relied on. At least
   one passage is required, and at most 16. The form will not remove the last
   passage. These are quotations entered by the person saving the record; Sovra
   does not certify their accuracy.
4. Set **Review on** as `YYYY-MM-DD`, a real day from 1970 to 9999 on this
   computer's clock. Write **What would end this decision**.
5. Add any company-written hard stops. They are optional, and at most 32. Check
   **This condition has been met** only when it has. A check applies to the
   exact wording reviewed; changing those words clears it. An unchecked
   condition blocks acceptance and the list shows **Blocked by your hard stops**.
6. Choose **Save decision draft**. The record is saved only after storage succeeds.
   A failed save keeps your fields. **Back to decisions** asks before discarding
   unsaved changes. Confirm with **Discard unsaved changes**, or choose **Go back**.

Until a second person accepts it, the list shows **Needs a second person's
acceptance**. Open a row with **Open decision**.

A chat-started record retains the original reply and its conversation reference,
separately from the decision wording you edit. The open page shows that reply.
**Copy record and history** names the model that wrote it when one was recorded. A
[pack](company-records.md#packs) names that model, or says the decision was
written by a person when no chat reply is attached. Quoted passages are saved
with the record; later changes to the source files do not change those quotations.

## Accept a company position

A second person signs in with their own Sovra account on this computer, opens
the record, reviews it, and chooses **Accept as company position**, then
**Confirm acceptance**. The runtime obtains their identity from its active
session; there is no field for typing an approver's name. Continuing as a guest
does not count as that person. A guest can draft a decision, and cannot accept
or end one.

Use **Sign out** at the bottom of the sidebar to switch people. If the reviewer
has no account here yet, choose **Create another account** on the sign-in page.
**Use an existing account** switches back without changing saved accounts.

Anyone who drafted a version of the record cannot accept it. Acceptance also
requires every written hard stop to be cleared and a review date that has not
arrived. Confirm with **Confirm acceptance**, or choose **Go back**.
The record keeps who drafted each version, who accepted it and when. The list
then shows **Accepted company position**.

These are the app's existing local accounts, including name-only accounts.
A different account is not independent identity verification: someone with
access to this computer can reopen a name-only account. Use the company's own
account practices. Records are shared by local accounts, not isolated per
account, and are not sent through Groups. This is not a digital-signature or
organisation-wide approval service.

## Review, revise or end a decision

**Save a new version** retains the previous wording, evidence and acceptance.
The new version is a draft and needs fresh acceptance. A person who edits the
record becomes one of its writers, so they cannot then accept it.

At midnight at the start of the review day, in this computer's time zone, an
accepted record is **Review due — needs a new decision** and
no longer counts as an accepted current position. If this computer will not
report a time zone, that midnight is read in UTC. Save a reviewed version
with a future date and have another person accept it.

When a written ending condition happens, enter the reason and choose **End this
decision**, then **Confirm end decision**. The record becomes **No longer valid**. The reason,
person and date remain alongside its acceptance and evidence. This also allows
withdrawal of an unaccepted draft without deleting its history. Earlier versions
remain readable through **Earlier versions**; **Copy record and history** copies
a dated, readable record of them all.

Sovra checks the explicit hard-stop checkboxes and review date. It does not infer
whether an ending condition has happened, watch external business events, send
reminders, or supply rules for any industry. The company writes its own criteria
and stops and records when those conditions have been met or broken.

## If acceptance is unavailable

| What you see | What to do |
| --- | --- |
| A second person must sign in | Sign out and let someone who has not drafted any version use their own account. Creating a new version yourself does not make you its reviewer. |
| Sign in with your own account before accepting or ending | A guest visit cannot accept or end a company decision. Sign out, then use your own account. |
| Blocked by your hard stops | Review each condition your company wrote. Save a new version with a condition checked only when it has been met, then ask the second person to accept it. |
| The review date has arrived | The list shows **Review due — needs a new decision**. Save a reviewed version with a future date, then obtain fresh acceptance. |
| Accepted company position | Acceptance is already recorded. You also see **Save a new version before accepting this decision again.** Use **Save a new version** when a new company position is needed. |
| No longer valid | The decision has ended and **End this decision** is gone. Keep the record as history. Use **Save a new version** when a new company position is needed. |

## Storage and tests

The decision table lives in the existing local memory database, independently
of memory extraction and automatic recall. Decision records are not fed to chat
or shared automatically. Records have no delete action. Each holds at most 128
versions, 1–16 cited passages per version and at most 32 hard stops. At the version limit,
start another decision and cite the earlier record. Lists load 100 summaries at
a time; **Previous page** and **Next page** move between them, and **Open decision**
loads one complete history. If the record changed before a save, you see
**This decision changed. Reopen it before trying again.**

Core owns validation, status, versioning and acceptance. The auth actor orders
decision commands with account changes; the UI supplies no author or approver
identity. The store atomically checks revisions before saving, so stale actions
cannot overwrite a newer decision. Events acknowledge only committed writes.
Schema version 13 adds the decision table without changing existing saved work.

Tests cover pure acceptance and review rules, real store round-trips and stale
writes, the Client/account/disk lifecycle, and native forms at the minimum and
wide window sizes and 200% interface size in both themes. Follow
[Development MCP](development-mcp.md) for live verification; all normal gates
still run through `cargo xtask ci`.
