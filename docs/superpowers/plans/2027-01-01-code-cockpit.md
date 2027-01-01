# Code Cockpit: build plan

Branch `feat/code-cockpit`, fresh from `main`. Written 2027-01-01 and revised the same day
after three reviews (feasibility, owner, risk). Every claim about the code was checked by
reading this branch; nothing was built or run. Paths are relative to the repository root
unless absolute. Line numbers are those of this branch today and are there to find the place,
not to be trusted after an edit.

## Goal

One screen in the Code tab, the **Cockpit**, that always shows the one session that needs the
owner, with everything needed to decide: who it is, where it works, what it is for, what the
owner last said, the exact request, the files it edited, whether its changes are saved, and a
message box. After a decision the Cockpit moves to the next session that needs the owner.
Every program (Sovra, Claude, Codex, Grok, OpenCode, Antigravity) is a conversation in
Sovra's own interface.

## The design in brief

The owner chose the mockup
`/Users/shaunbarney/Developer/research/CodeWorkspace/command-centre-options/c-conductor-chat.html`
(its header says "Conductor chat"; the product name is **Cockpit**). Open it in a browser
before building: it is clickable and its script is the reference for behaviour. Top to bottom:

1. **Title row**: project, branch, counts (Needs you / Stuck / Check failing / Ready, or "All
   clear"), pull request chips, **All sessions**, **New session**.
2. **Presence bar**: one seat per session of the project: status ring, worktree name,
   `#n Program · Model`, two lines of "working on". A click shows that session.
3. **Focus band**: `#n Program · Model`, state pill with waiting time, worktree and branch,
   **Goal**, **You last said** (or **Last step** / **It said**), "Needs you 1 of N" with
   previous and next. Under it the **decision card**: an approval (exact command, reason,
   Allow once / Always allow / Tell it what to do instead / Deny), a question's choices,
   finished work (Save changes / Bring into project / Open pull request), or stuck (what
   failed, Give a hint).
4. **Right rail**, beside the focus band: Files edited (`+added −removed` and a one-line
   reason, the file the pending step touches marked), Checks, Changes (saved or not).
5. **Conversation**: "Everyone" (all sessions in time order, other sessions as one-line rows)
   or "Only #n". Steps are compact rows, never console output.
6. **Message box** addressed "To #n worktree", with `@worktree` / `@n` addressing.

Behaviour taken from the mockup's script: a decision is held for 5 seconds with **Cancel**
while the screen already shows the next item; a new request never takes the screen while the
owner is typing, reading or deciding (it shows a one-line notice with **Show it**); with
nothing waiting the screen says "Nothing needs you", lists what everyone is working on and
keeps the message box; a key pressed in the first 700 ms after the screen switched is ignored.

## Phases at a glance

| Phase | What the owner gets | Touches |
| --- | --- | --- |
| P1 | The Cockpit as a page of Code: seats, focus band, decision card, a first files rail, Save changes, conversation, message box, hold and advance, keys | core, ui |
| P1b | The Cockpit is what Code opens on and where every session click lands; one set of words | ui, tests, docs |
| P2 | Evidence rail with real counts, change peek, checks Sovra can read | core, runtime, ui |
| P3 | Git journey on the card: push, pull request, check counts, merge | core, runtime, github, ui |
| P4 | Phone Cockpit for decisions (iPhone Duo landscape first) | core, iOS |
| P5 | "Everyone" and `@` addressing | core, runtime, ui |
| P6 | New session sheet (program, model, how much it asks) | core, runtime, ui |
| P7 | Phone git steps, Live panes retired, final docs | core, iOS, ui |

P1 is built as an extra page so that no existing test and no paired phone changes behaviour.
P1b is its own pull request straight after, because making the Cockpit the first page moves
about 200 existing headless tests and the phone contract (see P1b).

## Architecture

- **`sovra-core` decides.** A new pure module `crates/sovra-core/src/code/cockpit.rs` (with
  `cockpit/` submodules) owns the waiting order (`queue`), the reducer `Cockpit::step` (which
  item is in front, advancing, the 5-second hold, Cancel, arrivals, the key guard), and the
  view models of each band (`seats`, `focus`, `card`, `edited`, `fold`). It takes the cards of
  the project in front, `CodeState` maps and a `Timestamp`. It reads no clock and does no IO.
- **The reducer emits effects, never sends.** `Cockpit::step` returns `Vec<Effect>`
  (`Send(CodeCommand)`, `FocusCard`, `FocusBox`, `RestoreDraft`, `Say`). The view sends them
  through the existing `CodeView::dispatch` (`code_view.rs:1848`). All decisions reuse real
  commands: `CodeCommand::Answer`, `AnswerQuestion`, `Send`, `CarryOn`, `LeaveIt`, `Stop`,
  `Seen`, `BringIn`, `GitCommit`, `GitRefresh`, `Peek`.
- **The Cockpit keeps its own "item in front".** It never uses `CodeCommand::Resume` to switch
  seats (Resume reorders and saves the session list, starts the helper and can change the
  project in front). It uses `CodeCommand::Peek` for a session not started in this run, which
  changes nothing. `CodeState.active` (the session the full conversation page shows) is left
  alone. Anything that sends words to "the session on screen" from outside the Cockpit (a
  request carried from chat, words from a phone) goes to the full conversation page as
  today, never to the Cockpit's front (T8).
- **The Cockpit reads one project.** Every core function takes `cards: &[&AgentCard]`: the
  cards of `state.board.by_number()` (`board.rs:784`) for which `state.is_here(&card.id)`
  (`code/mod.rs:2228`) is true. The view builds that list once per frame; nothing clones the
  board (`AgentBoard::in_project` clones, `board.rs:741`, and is not used).
- **`sovra-core` board gains three facts**: the last thing the owner said, a waiting time that
  is reported only when it was measured in this run, and the seat's place (folder name and
  branch).
- **`sovra-runtime` is not changed in P1 or P1b.** Later phases add: per-session change
  counts (P2), push / pull request / merge (P3), the phone record (P4), times on saved
  conversation entries (P5), start options (P6).
- **`sovra-ui` renders.** A new page `Page::Cockpit` in `crates/sovra-ui/src/code_view.rs`,
  drawn by `crates/sovra-ui/src/code_view/cockpit.rs` and small files under
  `crates/sovra-ui/src/code_view/cockpit/`, each under about 600 lines. The view holds only
  view state (scroll handles, focus handles, the hold ticker, the `Cockpit` value).
- **Existing pieces are reused, not copied**: `SessionRow`/`rows()` (`code_view/agents.rs`);
  the waiting request's own room with its scroll and keys (`code_view/waiting.rs`:
  `Rooms`, `waiting_step`, `waiting_details`) and `waiting_change` (`panes.rs:1639`) for the
  exact request and its change; `question_card` (`transcript.rs:945`) for questions with
  several parts; the per-session draft entity `draft()` (`code_view.rs:3122`) and `submit`
  (`code_view.rs:1858`) for sending, exactly as a Live pane's message box does
  (`pane_box`, `panes.rs:1761`); `bring_in_button`, `bring_confirmation`, `copy_note`
  (`agents.rs:1391-1487`) for Bring into project; `sign_in_strips` (`helpers.rs:459`).
- **The conversation is drawn from the session's `LiveTail`** (`code/tail.rs`: at most 200
  entries, 4 KiB a reply, what Live panes show), not from `transcript()`. `transcript()`
  draws from `self.rows`, `self.scroll` and `self.pin`, which belong to the one open session
  and are maintained inside `project()` (`code_view.rs:3254-3330`); sharing them with a
  second page would break the reading place of both. The tail has every session's lines
  without opening it, and P5's "Everyone" is a merge of the same tails.
- **Programs are already conversation sessions.** On this branch every `CodeEngine`
  (`crates/sovra-core/src/code/engine.rs`) runs over ACP into a `CodeTranscript`. There is no
  `Surface` type in core or runtime and none is added. One exception exists and is not
  changed by this plan: a tool that offers no sign-in of its own over the protocol has its
  sign-in command run in Code's terminal (`EngineSignIn::Terminal`, `engine.rs:211-214`).
  The Cockpit shows the existing sign-in strip for the session in front; see open question 5.

## Non-goals

- No grid of terminals, no terminal screen for running any program, nothing from draft
  PR #184.
- No change to how programs run or to approval rules.
- No model-written summaries: per-file reasons and proposed save messages are facts Sovra
  already has.
- No removal of the Git page, the project Terminal page or the full conversation page.
- No saved setting for "which page opens first".
- No "Allow all edits" on the Cockpit card. It stays under More choices in the full
  conversation (`transcript.rs:1378`), one click away through **Open full conversation**.

## Module split

Core (`crates/sovra-core/src/code/`):

| File | Owns | Phase |
| --- | --- | --- |
| `cockpit.rs` | `Item`, `Need`, `Waiting`, `Skip`, `queue`, `position`, `counts`, re-exports | P1 |
| `cockpit/state.rs` | `Cockpit`, `Input`, `Effect`, `Hold`, `Answered`, `Arrival`, `Busy`, `Origin`, `step` | P1 |
| `cockpit/bands.rs` | `Place`, `Seat`, `Focus`, `GoalLine`, `Context`, `seats`, `focus` | P1 |
| `cockpit/card.rs` | `Card`, `CopyState`, `card`, `instead_commands`, `save_message` | P1 |
| `cockpit/files.rs` | `EditedFile`, `edited`, `touches`, `changes_line` (P2 adds git counts, `last_check`) | P1, P2 |
| `cockpit/talk.rs` | `TalkRow`, `fold` (P5 adds `timeline`) | P1, P5 |
| `cockpit_tests.rs` | unit tests and proptests (wired like `board_tests.rs`) | P1 |
| `checks.rs` | `detect`, `summary` for test, build and lint commands | P2 |
| `ship.rs` | `Stage`, `Route`, `Step`, `Ship`, `stage`, `plan` | P3 |
| `pull_requests.rs` | `PullRequest`, `ChecksSummary`, parsers of the GitHub replies | P3 |
| `cockpit/address.rs` | `Target`, `target`, `suggestions` | P5 |
| `cockpit/start.rs` | `StartDraft`, `summary_line`, `start` | P6 |

UI (`crates/sovra-ui/src/code_view/`):

| File | Draws | Phase |
| --- | --- | --- |
| `cockpit.rs` | `View` state, `show_cockpit`, `sync_cockpit`, `cockpit_feed`, the hold ticker | P1 |
| `cockpit/shown.rs` | `Shown`, `Front`, `cockpit_shown`: what one frame draws, read in one go | P1 |
| `cockpit/page.rs` | `cockpit_page`: layout by width, the live region, bringing a held answer's line into view | P1 |
| `cockpit/title.rs` | title row | P1 |
| `cockpit/presence.rs` | presence bar and seats | P1 |
| `cockpit/focus.rs` | focus band header | P1 |
| `cockpit/card.rs` | decision card for every `Card` variant | P1 |
| `cockpit/rail.rs` | Files edited, Changes (P2: counts, Checks, peek) | P1, P2 |
| `cockpit/banner.rs` | hold line, sent line, arrival notice | P1 |
| `cockpit/calm.rs` | all-clear and All sessions view | P1 |
| `cockpit/talk.rs` | conversation header and "Only #n" rows | P1 |
| `cockpit/message.rs` | message box, target chip, drafts kept | P1 |
| `cockpit/keys.rs` | actions, bindings, key hints row | P1 |
| `cockpit/peek.rs` | change peek | P2 |
| `cockpit/ship.rs`, `cockpit/pull_request.rs` | git journey, PR item | P3 |
| `cockpit/everyone.rs` | merged conversation | P5 |
| `cockpit/start.rs` | New session sheet | P6 |

---

## P1. The Cockpit as a page of Code

**The owner sees:** a **Cockpit** tab in Code's top bar (and `/cockpit`). It shows the
presence bar with every session of the project, and in front the session that has waited
longest: its goal, what the owner last said, the exact request, the files it edited beside
it, and its conversation as compact rows underneath. Allow once, Deny or an answer is held
5 seconds with Cancel while the next waiting session comes in front. A finished session
offers Save changes and Bring into project. Typing is never interrupted. With nothing
waiting the screen says so and the box starts a new session. It works from the keyboard and
at 640×420, 2560 wide and 200% text.

**What P1 does not change:** the page Code opens on, what a click in the Projects rail, the
bell or the Sessions list opens, the Sessions / Git / Terminal tabs, and what a paired phone
sees when it opens a session. No existing test needs editing. P1b changes those.

### P1 core types (all `pub`, in `sovra_core::code::cockpit`)

```rust
pub const HOLD_MS: i64 = 5_000;       // how long a decision waits before it is sent
pub const ARM_MS: i64 = 700;          // decision keys and buttons ignored after an advance
pub const ARM_SHOWN_MS: i64 = 400;    // the same after the owner picked a seat
pub const SETTLE_MS: i64 = 10_000;    // how long an answered item is kept out of the queue

#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Item { Session(String) }     // P3 adds PullRequest(u64)

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Need { Request, Stuck, CheckFailing, Ready }   // declared in rank order

impl Need {
    pub fn count_label(self) -> &'static str; // "Needs you", "Stuck", "Check failing", "Ready"
    pub fn pill(self) -> &'static str;        // "Needs you", "Stuck", "Check failing", "Ready to review"
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Waiting { pub item: Item, pub need: Need, pub since: Timestamp, pub number: Option<u32> }

/// An ask, or a whole session, that the owner has already dealt with here.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Skip { pub session_id: String, pub call_id: Option<String> }

pub fn queue(cards: &[&AgentCard], skip: &[Skip]) -> Vec<Waiting>;
pub fn position(queue: &[Waiting], item: Option<&Item>) -> (Option<usize>, usize); // (index, total)
pub fn counts(queue: &[Waiting]) -> [(Need, usize); 4];
```

`queue` rules. For each card (archived cards are already absent from `by_number`):
`card.unfinished.is_some()` (an interruption not dismissed) or `AgentState::NeedsYou` is
`Need::Request`; `AgentState::Stuck` is `Need::Stuck`; `AgentState::Finished` is
`Need::Ready`; anything else is not waiting. A `Skip` with `call_id: Some(c)` makes the ask
`c` count as absent: a `NeedsYou` card with no other ask and no `unfinished` is left out. A
`Skip` with `call_id: None` leaves the whole session out. Sorted by need, then oldest
`card.since` (`board.rs:241`), then number. `Need::CheckFailing` never occurs before P3.

```rust
// cockpit/state.rs
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin { Card, Box }            // where the owner acted: decides who keeps the keyboard

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hold {
    pub session_id: String,
    pub commands: Vec<CodeCommand>,      // sent in order when the hold ends
    pub call_id: Option<String>,         // the ask it answers, when it answers one
    pub label: String,                   // "Allow once for #1 Claude"
    pub due: Timestamp,
    pub back: Item,                      // where Cancel returns to
    pub draft: Option<String>,           // words to put back in the box on Cancel
    pub origin: Origin,
    pub stay: bool,                      // true: the screen did not advance (Save changes)
    pub was: AgentState,                 // how the session stood when it was decided
    pub interrupted: bool,               // it was interrupted then (Carry on answers that)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Answered { pub session_id: String, pub call_id: Option<String>,
                      pub was: AgentState, pub at: Timestamp }

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Arrival { pub item: Item, pub words: String }

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Busy { pub typing: bool, pub reading: bool, pub sheet_open: bool }

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Cockpit {
    pub front: Option<Item>,             // None: the calm view
    pub hold: Option<Hold>,
    pub sent: Option<(String, Item)>,    // last thing done and where "Back to #n" goes
    pub note: Option<String>,            // one line for the banner, e.g. a dropped hold
    pub arrival: Option<Arrival>,
    pub armed_at: Timestamp,
    answered: Vec<Answered>,             // sent, not yet reflected by the board
    known: BTreeSet<Item>,               // items already in the queue, to spot new ones
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Input {
    Show(Option<Item>),                  // a seat, a count, a calm row, "All sessions"
    Step { forward: bool },              // next / previous in the queue, going round
    Head,                                // the first that needs the owner
    Decide { session_id: String, call_id: Option<String>, commands: Vec<CodeCommand>,
             label: String, draft: Option<String>, origin: Origin, stay: bool },
    Done { session_id: String, call_id: Option<String>, label: String,
           commands: Vec<CodeCommand>, origin: Origin }, // acted at once, nothing to hold
    SendNow,                             // end the hold at once
    Cancel,                              // cancel the hold, or go back to `sent`'s item
    Tick,                                // time passed
    Changed,                             // the board changed
    ShowArrival, DismissArrival,
    Leave,                               // the Cockpit page or the project is going away
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Effect {
    Send(CodeCommand),
    FocusCard, FocusBox,
    RestoreDraft { session_id: String, text: String },
    Say(String),                         // for the screen reader's live region
}

impl Cockpit {
    pub fn step(&mut self, input: Input, cards: &[&AgentCard], busy: Busy, now: Timestamp) -> Vec<Effect>;
    pub fn queue(&self, cards: &[&AgentCard]) -> Vec<Waiting>;   // `queue` with hold and answered skipped
    pub fn dealt_with(&self, cards: &[&AgentCard]) -> Vec<Skip>; // answered here, not yet shown by the board
    pub fn armed(&self, now: Timestamp) -> bool;                  // now >= armed_at
    pub fn seconds_left(&self, now: Timestamp) -> Option<u8>;
}
```

`Cockpit::queue` skips the hold (its `session_id` and `call_id`; a hold with `stay` skips
nothing) and every `Answered`. `step` rules (each has a unit test in T5):

- `Decide`: an older hold is sent first (its effects come first). The new hold is due at
  `now + HOLD_MS`. With `stay` the front does not move. Otherwise, when `session_id` is the
  session in front: the front stays when that session is still in `self.queue(cards)` (it
  has another ask), else becomes the first item of `self.queue(cards)`, else `None`. A
  `Decide` for a session that is not in front never moves the front. `armed_at = now +
  ARM_MS` when the front moved. Effects: `FocusCard` for `Origin::Card`, `FocusBox` for
  `Origin::Box`, then `Say("Allow once for #1 Claude, sends in 5 seconds. Now showing #2
  Codex.")` (or "Nothing else needs you.").
  A `Decide` that is not taken never loses typed words: with a `draft` it emits
  `RestoreDraft` and the origin's focus. It is said, with `note`, when the session is gone
  ("…: that session is gone. Nothing was sent.") or its `call_id` is no longer an ask ("#1
  Claude was already answered. Nothing was sent."). The same decision twice (the same
  `call_id`; with `call_id: None` the same `commands`, or a session dealt with whole that
  still stands so) is silent unless it carried a draft; so is a card decision while not
  armed. Two `stay` decisions of the same kind on one session (Save changes with another
  message): the new one replaces the held one, which is not sent.
- `Done`: with a `call_id` that is no longer an ask, or that is already held or answered,
  nothing is sent (the first is said when commands were still to send). The armed guard
  covers only what `Done` itself sends: a view that sends by itself (Stop) checks
  `armed` before it does. Otherwise it emits one `Effect::Send` per command (none when the view already sent), records
  an `Answered { was: the card's state }`, sets `sent = Some((label, Item::Session(id)))`,
  and advances exactly as `Decide` does when the session is in front and was in the queue;
  otherwise the front stays. Used for: a typed message that was sent, **Leave it for now**
  (`commands = [CodeCommand::Seen]`), **Stop** on a waiting session, **Leave it** on an
  interrupted one, Bring into project once confirmed.
- `Tick` with `hold.due <= now`, `SendNow` and `Leave`: emit one `Effect::Send` per command
  in order; record an `Answered` unless `stay`; `sent = Some((label, back))`; `hold = None`.
  `Tick` also drops every `Answered` older than `SETTLE_MS`.
- `Cancel` with a hold: nothing is sent, `front = back`, `RestoreDraft` when a draft was
  taken, `FocusBox` for `Origin::Box` else `FocusCard`, `Say("Cancelled. Nothing was
  sent.")`. Without a hold and with `sent`: `front` goes back to that item and `sent` is
  cleared.
- `Changed`, in this order:
  1. A hold whose session is no longer among `cards`, or whose `call_id` is no longer one of
     that card's `asks`, or (with `call_id: None` and `!stay`) whose session no longer
     stands as it did when decided (`interrupted` and no longer so, else `state != was`),
     is dropped without sending; `note = Some("#1 Claude was already
     answered. Nothing was sent.")` (or "… is gone. Nothing was sent."), with the same `Say`.
     Its `draft` is given back with `RestoreDraft`. The same happens when it would be
     released by `Tick`, `SendNow`, `Leave` or a newer `Decide`. `sent` is cleared when its
     session is gone.
  2. An `Answered` is dropped when its card is gone, its `call_id` is no longer an ask of
     the card, or (with `call_id: None`) the card's state differs from `was`.
  3. `front` becomes `None` when its session is no longer among `cards`.
  4. `new` = items of `self.queue(cards)` not in `known`; then `known` = the queue's items.
  5. With `front == None`, a non-empty queue, and `new` non-empty or step 3 just cleared the
     front: when `!busy.typing && !busy.sheet_open`, `front = queue[0]`, `armed_at = now +
     ARM_MS`, effects `FocusCard` and `Say("#3 Grok needs you. Now showing it.")`. Otherwise
     the first new item becomes `arrival`.
  6. With `front == Some(_)` and `new` non-empty: the first new item becomes `arrival`
     (with `Say` of its words). `front` is never replaced while it is `Some`.
- Every move of the front is said: `Show`, `Step`, `Head`, `ShowArrival` and going back
  emit `Say("Now showing #2 Codex.")` (or "Showing all sessions.") when the front changed.
  `ShowArrival` and going back also emit `FocusCard`, because the line that was pressed
  goes away; a seat keeps the keyboard it has. Going back to a session that is gone sets
  `note` and says "…: that session is gone."
- `Show(item)`: `front = item`, `armed_at = now + ARM_SHOWN_MS`, a matching `arrival` is
  cleared. `Show(None)` is the **All sessions** view; rule 5 still applies to it, so a new
  request takes that screen unless the owner is typing, as in the mockup (html:764-765).
- `Step`: moves through `self.queue(cards)`, going round; from an item not in the queue it
  goes to the first; with an empty queue nothing changes. `armed_at = now + ARM_SHOWN_MS`.
  It never emits a `Send`: stepping past a finished or stuck session leaves it waiting.
- `Head`: `front` = first of the queue, or `None`. `ShowArrival`: as `Show` of the arrival's
  item. `DismissArrival`: clears it.

```rust
// cockpit/bands.rs
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Place { pub name: String, pub branch: Option<String>, pub own_copy: bool }
// name: last path part of `card.folder`; "project folder" when `!card.own_copy` and the
// folder is the project's own.

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Seat {
    pub id: String, pub number: Option<u32>,
    pub place: String,                   // Place::name
    pub who: String,                     // "#3 Grok · Grok 4", "#7 Sovra", "#2 Codex"
    pub doing: String,                   // the first ask's summary, else `card.doing`
    pub need: Option<Need>, pub state: AgentState,
    pub front: bool,
}
pub fn seats(cards: &[&AgentCard], queue: &[Waiting],
             model: &dyn Fn(&AgentCard) -> Option<String>, front: Option<&Item>) -> Vec<Seat>;
// number order as given, never re-sorted

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GoalLine { Goal(String), FirstRequest(String), None }
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Context { YouLastSaid(String), LastStep(String), ItSaid(String), Nothing }

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Focus {
    pub who: String, pub place: Place,
    pub pill: (&'static str, Option<u32>), // ("Needs you", Some(4)) -> "Needs you · waiting 4 min"
    pub goal: GoalLine, pub context: Context,
    pub position: (Option<usize>, usize),
}
pub fn focus(card: &AgentCard, goal: Option<&GoalState>, tail: Option<&LiveTail>,
             model: Option<&str>, queue: &[Waiting], now: Timestamp) -> Focus;
```

`who` is `#n`, then the program (`card.helper()`, `board.rs:465`), then ` · model` only when
the `model` closure returns one. The view's closure returns, for another program, the
current value of its model option in `CodeState.engine_options` (`code/mod.rs:1390`, reported
only by a running engine) and for Sovra's helper the session's model name; it returns `None`
for a session whose engine has not run in this run of Sovra, and the seat then shows
`#3 Grok` alone.

```rust
// cockpit/card.rs
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Card {
    Approve { call_id: String, headline: String, why: Option<String>, more_after: usize },
    Ask { call_id: String, questions: Vec<QuestionPrompt>, simple: bool, more_after: usize },
    Interrupted { line: String },                       // Carry on / Leave it
    Stuck { line: String },                             // Give a hint / Leave it for now
    Ready { said: String, files: usize, copy: CopyState },
    Working { doing: String },                          // Stop
    Idle { doing: String },
    Sending { label: String },                          // its answer is in the hold
    Sent,                                               // sent from here, the board does not show it yet
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CopyState { ProjectFolder, ToBringIn, BroughtIn }

pub fn card(card: &AgentCard, questions: Option<&(String, Vec<QuestionPrompt>)>,
            hold: Option<&Hold>, dealt_with: &[Skip]) -> Card;   // Cockpit::dealt_with(cards)
pub fn instead_commands(card: &AgentCard, call_id: &str, words: &str) -> Vec<CodeCommand>;
pub fn save_message(goal: &GoalLine, number: Option<u32>) -> String;
```

`card` order: a hold for this session with `!stay` and no other ask → `Sending`; a session
that waits and was dealt with whole from here (`dealt_with` has it with `call_id: None`) →
`Sent`; `card.unfinished` → `Interrupted`; the first ask not in the hold and not in
`dealt_with` → `Approve` for
`AgentAsk::Step`, `Ask` for `AgentAsk::Question` (its prompts from `CodeState.questions`,
`code/mod.rs:1376`); every ask in `dealt_with` → `Sent`; then by state: `Stuck`, `Finished` → `Ready`, a running turn →
`Working`, else `Idle`. `Approve` carries only what core must decide; the view draws the
exact request and its change from the `AgentAsk` itself. **Always allow is always offered**,
as it is today under More choices (`transcript.rs:1369`); the board has no fact about
whether the runtime would propose a rule (`AgentAsk::Step`, `board.rs:128-140`), so nothing
is hidden on a guess. `Ask.simple` is true for one question that is not multiple-choice and
has at most 9 options. `Ready.files` is `card.files.len()`. `CopyState`: `!card.own_copy` →
`ProjectFolder`; otherwise from the same fact `bring_in_button` reads (`agents.rs:1460`).
`instead_commands`: for Sovra's own helper (`card.engine.is_none()`) one
`Answer { answer: CodeAnswer::Instead(words) }`; for another program
`Answer { answer: CodeAnswer::Decline }` then `Send { prompt: words }`, because the runtime
keeps the words only as the row's note and the program receives a plain reject
(`crates/sovra-runtime/src/code/engine.rs:1301-1316`, `crates/sovra-core/src/code/acp.rs:487`).
`save_message`: the goal text on one line, first letter as written, cut to 72 characters at
a word; for `GoalLine::None`, "Changes from session #n".

```rust
// cockpit/files.rs (P1 part)
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EditedFile { pub path: String, pub added: Option<usize>, pub removed: Option<usize>,
                        pub pending: bool, pub why: Option<&'static str> }
pub fn edited(card: &AgentCard, ask: Option<&AgentAsk>, limit: usize) -> (Vec<EditedFile>, usize /* more */);
pub fn touches(request: &str, path: &str) -> bool;
pub fn changes_line(git: Option<&SessionGit>) -> String;
```

`edited`: first the files of the waiting step's `changes` (`ChangedFile { path, added,
removed }`, `board.rs:118`) with their counts, `pending: true`, why "This step changes it";
then each path of `card.files` (`board.rs:258`) not already listed, `pending: true` and why
"The command names it" when `touches(request text, path)` (the path, or its file name, as a
whole word), otherwise no counts and no reason. `changes_line` reads `SessionGit`
(`code/mod.rs:1341`): not `checked` → "Checking whether its changes are saved…"; checked
with no status → "This folder doesn't keep checkpoints, so there is nothing to save here."
(the Sessions list's own words, `code_view/git.rs`; never the name of a tool); `status.dirty()` → "Not saved yet: 6 files changed" (with "or
more" when `status.truncated`); otherwise "All changes saved" and `last_commit` when known.

```rust
// cockpit/talk.rs (P1 part)
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TalkRow<'a> {
    Entry(&'a TailEntry),                               // a message, reply, note, or a lone step
    Steps { first: usize, count: usize, last: String, failed: usize }, // "Took 11 steps · last: Ran npm test"
    WaitingAbove(&'a TailEntry),                        // the step or question the card is showing
}
pub fn fold(tail: &LiveTail) -> Vec<TalkRow<'_>>;
```

`fold`: two or more consecutive `TailKind::Step` entries whose state is settled
(`StepState::settled`, `tail.rs:55`) become one `Steps` row (`last` is the last entry's
`words()`, `failed` counts `StepState::Failed`); a waiting step or `TailKind::Question {
waiting: true }` becomes `WaitingAbove`; everything else is `Entry`.

Board additions (`crates/sovra-core/src/code/board.rs`):

```rust
pub struct AgentCard { /* … */ pub last_said: Option<String>, /* private */ entered_here: bool }
impl AgentCard {
    /// When it entered its state, only when that happened in this run of Sovra.
    pub fn waiting_since(&self) -> Option<Timestamp>;
    /// The folder it works in, by name, and its branch.
    pub fn seat_place(&self) -> cockpit::Place;
}
```

The existing `AgentCard::place() -> String` (`board.rs:472`) and the private field
`place: i64` (`board.rs:315`) keep their names; the new method is `seat_place`. `last_said`
is set by `TurnStarted { prompt }`, `Steered { prompt }`, `ConversationRestored` and
`Peeked` (the last non-empty `CodeEntry::Prompt`), skipping any text that starts with
`From ` and a known session name followed by `:` (a message from another agent,
`agent_talk.rs`), cut to 280 characters. `entered_here` is set in `enter()` and false for a
card built at start-up.

Words (`crates/sovra-core/src/code/plain.rs`): add `ALLOW_ONCE` ("Allow once"), `DENY`
("Deny"), `LEAVE_FOR_NOW` ("Leave it for now"), `GIVE_A_HINT` ("Give a hint"),
`SAVE_CHANGES` ("Save changes"), each a `Choice` with its `explains` line; `ALWAYS_ALLOW`
exists. Other pages keep their labels until P1b.

Skills (`crates/sovra-core/src/skills.rs`, `skills/builtin.rs`): `SkillAction::CodeCockpit`;
entry name `cockpit`, no aliases; title "See which coding session needs you"; example "Show
me which of my coding sessions is waiting for me on my garden club website." with shortcut
`/cockpit`.

### P1 tasks

Each task is 1 to 4 hours, in order. T1 to T7 are core and can be reviewed without the app.
Read `AGENTS.md`, `crates/sovra-core/AGENTS.md` and `crates/sovra-ui/AGENTS.md` first.

**T1. Waiting order.** Create `cockpit.rs` with `Item`, `Need`, `Waiting`, `Skip`, `queue`,
`position`, `counts`; add `pub mod cockpit;` in `code/mod.rs`; create `cockpit_tests.rs`
wired the way `board_tests.rs` is. Tests build a real `AgentBoard` from `CodeEvent`s (as
`board_tests.rs` does) and pass `board.by_number()`.
Tests: `queue_puts_requests_before_stuck_before_ready`,
`queue_orders_requests_by_longest_wait_then_number`,
`queue_counts_an_interrupted_session_as_a_request`, `queue_leaves_out_working_and_quiet`,
`queue_leaves_out_the_session_whose_only_ask_is_skipped`,
`queue_keeps_a_session_with_a_second_ask`, `queue_leaves_out_a_session_skipped_whole`,
`position_is_none_for_an_item_not_waiting`, `counts_are_zero_when_all_clear`.
Accept: tests pass; `cargo xtask check-deps` passes.

**T2. Board facts.** Add `last_said`, `entered_here`, `waiting_since`, `seat_place` as
above. Tests in `board_tests.rs`: `last_said_follows_the_latest_request_and_steered_message`,
`last_said_skips_a_message_from_another_agent`, `last_said_is_restored_by_a_peek`,
`waiting_since_is_none_for_a_card_built_at_start_up`,
`waiting_since_keeps_the_first_ask_time_while_needing_you`,
`seat_place_names_the_copy_folder_and_branch`,
`seat_place_of_a_project_folder_session_is_project_folder`.
Accept: every existing board test passes unchanged.

**T3. Bands.** `cockpit/bands.rs`. Goal precedence: an active or paused
`GoalState.objective`, else `card.feature`'s goal, else `card.asked` (`board.rs:302`) with
its quotes removed as `FirstRequest`, else `None`. Context: `YouLastSaid` when `last_said`
exists and differs from the goal text; else `LastStep` from the last `TailKind::Step`
entry's `words()`; else `ItSaid` from `card.said_last()` (`board.rs:339`) when not empty;
else `Nothing`. Pill minutes come from `waiting_since` only: `None` gives no minutes.
Tests: `goal_prefers_the_session_goal_over_the_shared_goal`,
`goal_falls_back_to_the_first_request`, `goal_is_none_for_a_session_with_nothing_asked`,
`context_is_you_last_said_when_it_differs_from_the_goal`,
`context_is_last_step_when_the_owner_said_only_the_goal`, `context_is_it_said_without_steps`,
`pill_has_no_minutes_after_a_restart`, `pill_says_ready_to_review_for_a_finished_session`,
`seats_keep_number_order_when_one_starts_needing_you`, `seat_who_has_no_model_when_none_is_known`.

**T4. Card, files and words.** `cockpit/card.rs`, `cockpit/files.rs`, the `plain.rs`
constants. Tests: `card_is_approve_with_headline_and_reason`,
`card_counts_the_asks_after_this_one`, `card_skips_the_ask_that_is_held`,
`card_is_sending_when_the_only_ask_is_held`, `card_is_not_sending_for_a_hold_that_stays`,
`ask_is_simple_for_one_question_with_up_to_nine_options`,
`ask_is_not_simple_for_two_questions_or_multiple_choice`,
`card_is_interrupted_before_anything_else`, `card_is_ready_with_copy_state`,
`instead_is_one_answer_for_sovra`, `instead_is_decline_then_send_for_another_program`,
`save_message_is_the_goal_cut_to_72_characters`, `save_message_without_a_goal_names_the_session`,
`edited_lists_the_pending_step_first_with_its_counts`,
`edited_marks_a_file_the_command_names`, `edited_caps_the_list_and_counts_the_rest`,
`touches_matches_a_path_or_file_name_as_a_whole_word`,
`changes_line_says_not_looked_not_saved_or_saved`.

**T5. Reducer.** `cockpit/state.rs`. Unit tests:
`decide_holds_and_shows_the_next_waiting`, `decide_stays_when_the_same_session_asks_again`,
`decide_for_a_session_not_in_front_does_not_move_the_front`,
`decide_that_stays_keeps_the_front` (Save changes), `decide_sends_an_older_hold_first`,
`decide_from_the_box_keeps_the_keyboard_in_the_box`,
`tick_sends_when_the_hold_is_due_and_not_before`, `cancel_sends_nothing_and_goes_back`,
`cancel_restores_the_draft`, `leave_sends_the_hold`,
`an_answered_ask_does_not_come_back_before_the_board_catches_up`,
`an_answered_item_returns_after_the_settle_time_if_nothing_changed`,
`a_hint_to_a_stuck_session_advances_past_it` (`Done`),
`a_message_to_a_working_session_stays_put` (`Done` for a session not in the queue),
`leave_it_for_now_sends_seen_and_advances`, `stop_on_a_stuck_session_shows_the_next`,
`stepping_past_a_ready_session_keeps_it_waiting`, `step_goes_round_the_queue`,
`step_from_a_session_not_waiting_goes_to_the_first`,
`a_new_request_takes_a_clear_screen_and_arms_the_guard`,
`a_new_request_waits_as_an_arrival_while_typing`,
`a_new_request_waits_while_another_is_in_front`,
`a_new_request_takes_the_all_sessions_view`,
`archiving_the_front_shows_the_next_waiting`,
`a_hold_is_dropped_when_its_ask_was_answered_elsewhere`,
`a_hold_is_dropped_when_its_session_is_archived`,
`keys_are_not_armed_straight_after_an_advance`.
Proptests (random sequences of inputs and board events): `never_two_sends_for_one_decision`,
`front_changes_only_on_an_owner_input_or_from_clear`, `cancel_after_decide_restores_front`,
`nothing_is_sent_for_an_ask_that_is_gone`.
Accept: tests pass; the module reads no clock.

**T6. Conversation rows.** `cockpit/talk.rs` with `fold`. Tests:
`consecutive_finished_steps_fold_into_one_row`, `a_single_step_is_not_folded`,
`a_failed_step_is_counted_in_the_fold`, `the_waiting_step_is_marked_as_shown_above`,
`messages_and_replies_keep_their_order`.

**T7. Skill.** `SkillAction::CodeCockpit`, the built-in entry and its card copy
(`Skill::friendly_card_copy`); update `skills/tests.rs`
(`cockpit_shortcut_resolves_to_the_cockpit_action`). Accept:
`every_specialist_and_builtin_skill_has_grandma_friendly_skills_page_copy` and the alias
collision checks pass. The UI half is in T8.

**T8. The page shell.** In `code_view.rs`: `mod cockpit;` and a new variant `Page::Cockpit`
placed **last** in `enum Page` (`code_view.rs:395`); `CodeView::new` keeps
`page: Page::Session` (line 961) and the fallback in `render()` (line 5553) is unchanged.
Add to `CodeView` a field `cockpit: cockpit::View`:

```rust
pub(super) struct View {
    pub state: sovra_core::code::cockpit::Cockpit,
    pub project: Option<String>,          // the project `state` belongs to
    pub shown: bool,                      // the Cockpit was the page at the last render
    pub card_focus: FocusHandle,
    pub talks: HashMap<String, Talk>,     // per session: scroll, follow, last_offset, open folds
    pub hold_ticker: Option<Task<()>>,
    pub peeked: HashSet<String>,          // sessions already asked for with Peek + GitRefresh
    pub mode: BoxMode,                    // Message | Instead { call_id } | OwnAnswer { call_id }
    pub save_message: Option<(String, Entity<InputState>)>, // session id, "Saves as" field
    pub starting: Option<String>,         // title of a session started from the calm box
    pub said: Option<String>,             // last line for the live region
}
```

Functions in `code_view/cockpit.rs`:

- `pub(crate) fn show_cockpit(&mut self, window, cx)`: sets `self.page = Page::Cockpit`,
  closes `self.panels.strip`, feeds `Input::Head` when `state.front` is `None`.
- `fn here<'a>(state: &'a CodeState) -> Vec<&'a AgentCard>`: the project's cards as defined
  under Architecture.
- `fn cockpit_feed(&mut self, input: Input, window, cx)`: reads the shell's `CodeState`,
  builds `here`, computes `Busy` (T14 to T16), calls `state.step` with
  `crate::notifications_view::now()`, then applies the effects: `Send` → `self.dispatch`;
  `FocusCard` → `card_focus.focus`; `FocusBox` → focus the front session's draft;
  `RestoreDraft` → set the draft's value; `Say` → `self.cockpit.said` and `self.say`
  (the live region `panes.rs:302` uses). Starts the hold ticker when a hold exists.
- `fn sync_cockpit(&mut self, snapshot, window, cx)`, called from `render()` next to
  `sync_controls`: (1) when `self.cockpit.shown && self.page != Page::Cockpit`, feed
  `Input::Leave`; set `shown = self.page == Page::Cockpit`; (2) when the page is the Cockpit
  and `state.shown_project()` differs from `self.cockpit.project`, feed `Input::Leave`,
  replace `self.cockpit.state` with `Cockpit::default()`, store the project, feed
  `Input::Head`; (3) when the page is the Cockpit, feed `Input::Changed` if the board's
  cards changed since the last frame (compare a cheap signature: for each card its id,
  state, `since` and ask ids); (4) for the front session, once per session id
  (`self.cockpit.peeked`), dispatch `CodeCommand::Peek` when `state.wants_peek(id)`
  (`code/mod.rs:2193`) and `CodeCommand::GitRefresh { session_id }`.
- `fn cockpit_page(&mut self, snapshot, window, cx) -> AnyElement`: with no project and no
  session (`here` empty and `snapshot` has no project in front) it returns
  `self.welcome(snapshot, cx)` (`code_view.rs:4941`), the page Code shows today, which
  also covers the time before `CodeEvent::Loaded`; a `CodeEvent::Error` shows in
  `self.notice` under the title row as on the other pages; otherwise the layout of
  T18 with the bands of T9 to T16. In T8 it draws only the title row and an empty body.
- `project()` (`code_view.rs:3246`) gains the arm `Page::Cockpit => return
  self.cockpit_page(snapshot, window, cx)`.

Every `match self.page` and comparison with `Page` gets a Cockpit arm:

| Place | On the Cockpit |
| --- | --- |
| `gives_way_to_phone` (`code_view.rs:1413`) | true when `cockpit.state.hold.is_none()` and the owner is not typing (T16's `busy.typing`) |
| `current_agent` (`panes.rs:204`) | the session in front |
| `go_to_needing` (`panes.rs:307`), `step_agent`, `go_to_agent` | `Input::Head` when nothing is in front, else `Input::Step` / `Input::Show`; sessions run outside Sovra (`board.terminal`) are not visited from the Cockpit |
| `step_back` (`panes.rs:416`) | cancels a hold, else returns the keyboard to the card |
| `keyboard_lost` (`panes.rs:458`), `keep_keyboard` (`agents.rs:369`) | the card; never takes the keyboard from the box |
| `draft_lines` (`box_size.rs:112`), `rail_shown` (`code_view.rs:5486`) | as `Page::Agents` |
| `sign_in_strips` (`helpers.rs:469`) | allowed: the guard becomes `Page::Session | Page::Cockpit`, and the Cockpit passes the session in front (T12) |
| `note_seen` (`agents.rs:400`) | does nothing (it already returns unless `Page::Session`) |
| `submit_as` (`code_view.rs:1975`) | `from_pane` is true for `Page::Agents` and `Page::Cockpit`; where it restores `self.page = Page::Agents` it restores the page it started on |
| `CodeEvent::Opened` (`code_view.rs:1517`) | a chosen session still goes to `Page::Session`, except when `cockpit.starting` equals `session.title`: then the page stays and `starting` is cleared |

**The open session's other users.** The Cockpit does not change `CodeState.active`, so code
that acts on the open session keeps acting on it. Run
`grep -n 'active_session()\|snapshot.active\|\.active(cx)' crates/sovra-ui/src -r` and check
each hit against this rule: *anything that puts words into, or sends words to, the session
on screen must not run while the page is the Cockpit; it first leaves the Cockpit for the
full conversation.* The known ones: a request carried from chat (`carried`,
`code_view.rs:1247` and `1274`) already chooses its own page, and `sync_cockpit` step 1
then sends a pending hold; words from a phone (`shell.rs:4041-4062`) go to the open
session's draft, so `would_replace_draft` keeps its meaning. No other change. Tests:
`a_request_from_chat_leaves_the_cockpit_and_sends_the_hold`,
`phone_words_go_to_the_open_session_not_the_cockpit_front`.

`submit_as` gains a return value and nothing else changes in it:

```rust
pub(super) enum Submitted { Sent, Handled, Refused }   // Sent: a Send, Queue or RunSlash was dispatched
```

`Refused` for an empty prompt, an attachment refusal, a missing model key and "still
working"; `Handled` for a choice it made itself (helper slash input, `/goal`, built-ins,
`!command`). The missing-model-key check (`code_view.rs:2096-2101`) reads the session it is
given instead of `self.active(cx)`. Existing callers ignore the value.

Top bar: add the tab `code-cockpit-open` "Cockpit" before `code-agents-open`
(`code_view.rs:5247`), selected on `Page::Cockpit`, with a badge of the Cockpit's queue
length; the Sessions tab keeps its own badge. Re-measure `EIGHT_BUTTONS` (`code_view.rs:80`)
and the sibling width constants for nine buttons and rename the constant. Wire
`SkillAction::CodeCockpit` in `skill_menu.rs`, `skill_help.rs` ("Open the Cockpit") and
`skill_library.rs` (Try an example / Try in chat) to `show_cockpit` after switching to the
Code tab.
Accept: app builds; every existing styling test passes **with no edit**;
`top_bar_keeps_one_row_with_the_cockpit_tab` passes at the four sizes;
`the_skills_page_opens_the_cockpit` and `slash_cockpit_opens_the_cockpit` pass;
`switching_project_sends_the_hold_and_clears_the_front` and
`a_request_in_another_project_is_not_an_arrival` pass.

**T9. Title row and presence bar.** `cockpit/title.rs`: project name, branch of the project
folder, one chip per non-zero count (`code-cockpit-count-{need}`, click = `Input::Show` of
the first item with that need) or "All clear", **All sessions** (`Input::Show(None)`),
**New session** (`show_new_agent`, `new_agent.rs:52`). When `board.terminal.agents` has a
session that needs input (`terminal_agents::needs_input`), a line "1 session run outside
Sovra needs you" with **Manage sessions** (`show_agents`). When another project has waiting
sessions (cards not `is_here` that `queue` would list), a chip "2 need you in other
projects" that opens the Sessions page, where projects are listed. `cockpit/presence.rs`:
one button per `Seat` with ring, place, who and doing; a horizontal scroll that keeps the
front seat in view and otherwise keeps its place; click = `Input::Show`. No seat is peeked
here: only the front session is (T8).
Accept: tests `presence_lists_every_session_of_the_project_in_number_order`,
`a_seat_click_shows_that_session`, `a_terminal_session_that_needs_input_is_named_in_the_title`.

**T10. Focus band.** `cockpit/focus.rs`: who, pill ("Needs you · waiting 4 min", or without
minutes), place chip (name and branch), Goal, context line ("You last said", "Last step",
"It said"), "Needs you 1 of N" with previous and next (`Input::Step`), and an overflow
(`code-cockpit-more`) with **Open full conversation** (`open_agent`, `agents.rs:329`) and
**Manage sessions** (`show_agents`, `agents.rs:342`). With `GoalLine::None` the line reads
"No goal yet. Give it something to do." When the item in front stopped needing the owner
without the owner acting (answered from a phone), the band stays and the card (T12) says
what it is doing now.
Accept: test `focus_band_names_the_session_place_goal_and_last_words`.

**T11. Decision card: approvals.** `cockpit/card.rs` for `Card::Approve`. Layout: label
"Wants to run" (no `changes`) or "Wants to change"; the headline; the exact request drawn
by the existing waiting room (`waiting_step` / `waiting_details` in `code_view/waiting.rs`,
made `pub(super)` where needed; it has its own `ScrollHandle`, focus and arrow / page keys
and is capped by the pane, not by `self.scroll`); the reason (`why`); the file change
through `waiting_change` (`panes.rs:1639`, made `pub(super)`); then an actions row
`code-cockpit-actions` with Allow once (primary), Always allow, Tell it what to do instead,
Deny; and "1 more request from this session after this one" when `more_after > 0`.
All four go through one function:

```rust
fn cockpit_decide(&mut self, session_id: &str, call_id: Option<&str>, commands: Vec<CodeCommand>,
                  label: String, draft: Option<String>, origin: Origin, stay: bool, window, cx);
```

which returns without doing anything while `!self.cockpit.state.armed(now)` and otherwise
feeds `Input::Decide`. Allow once → `Answer { answer: CodeAnswer::Allow }`; Always allow →
`CodeAnswer::AllowAlways`; Deny → `CodeAnswer::Decline`. **Tell it what to do instead**
sets `mode = BoxMode::Instead { call_id }` and focuses the box (T16); nothing is sent until
the owner sends words. While not armed the actions row is drawn at the disabled opacity
token and, unless `cx.reduce_motion()`, fades to full over `ARM_MS`; the buttons keep their
focus order. Also fix the existing key mismatch: `instead_from_card`
(`transcript.rs:1176`) inserts `more:{call_id}` while the row reads
`more:{session_id}:{call_id}` (`transcript.rs:1321`); make the former use the latter's key.
Accept: tests `allow_once_is_held_then_sent`, `deny_is_held_then_sent`,
`always_allow_is_offered_and_held`, `a_click_straight_after_an_advance_does_nothing`,
`a_long_request_scrolls_inside_the_card`.

**T12. Decision card: the other states.**
- `Card::Ask`, simple: the question, lettered choices as buttons `code-cockpit-choice-{n}`
  (each → `cockpit_decide` with `AnswerQuestion` carrying `vec![vec![label]]`, the shape
  `answer_question` sends, `transcript.rs:994`), **Type your own answer** (`mode =
  OwnAnswer { call_id }`, focus the box), **Skip for now** (`Input::Step`).
- `Card::Ask`, not simple: the existing `question_card` (`transcript.rs:945`, made
  `pub(super)`). `answer_question` (`transcript.rs:1136`) gets one branch at its top: when
  `self.page == Page::Cockpit` it builds the same command and calls `cockpit_decide`
  instead of dispatching. The `CodeCockpitCard` key context (T17) is **not** put on this
  variant, because `question_card` contains a text box.
- `Interrupted`: **Carry on** (held `CarryOn`), **Leave it** (`Input::Done` with
  `LeaveIt`).
- `Stuck`: the failure line (`card.doing`), **Give a hint** (focuses the box; the message
  goes as an ordinary `Send`), **Leave it for now** (`Input::Done` with `Seen`). There is
  no "Try once more": `carry_on` refuses unless the session has an interrupted record
  (`crates/sovra-runtime/src/code.rs:1605-1610`), which a stuck session never has.
- `Ready`: label "Finished"; what it said (`card.said_last()`); one line built from what
  is known: "6 files changed" (from `files`; omitted when 0) and `changes_line`; then
  **Save changes** (enabled when `SessionGit.status` is dirty and not conflicted; shows the
  "Saves as" field `code-cockpit-save-message` prefilled with `save_message`, placed above
  the actions row; sends a held `GitCommit { session_id, message }` with `stay: true`),
  **Bring into project** for `CopyState::ToBringIn` through the existing
  `bring_in_button` / `bring_confirmation` and `copy_note` (their confirmation and blocked
  wording unchanged; after `CodeEvent::BroughtIn` for this session feed `Input::Done` with
  no commands), and **Leave it for now** (`Input::Done` with `Seen`). For a program whose
  question arrived as plain text, this is the card it gets: its words on top, the box
  ready.
- `Working`: the doing line, **Stop** (dispatched at once, then `Input::Done` with no
  commands), and "It does not need you. A message you send is read at its next step."
- `Idle`: the doing line and "Send it a message to give it something to do."
- `Sending`: "Allow once is on its way. Cancel above." with the hold's label.
- Above any card, the existing sign-in strip for the session in front
  (`sign_in_strips(Some(&session), window, cx)`): a program that turned a request away
  because nobody is signed in shows "Sign in to Claude" there. Where the tool has no
  sign-in over the protocol, the strip's existing button runs the tool's own sign-in in
  Code's terminal; the Cockpit adds nothing of its own here.
Accept: tests `a_choice_is_answered_and_held`, `a_question_with_two_parts_uses_the_full_card`,
`stuck_offers_a_hint_and_no_retry`, `ready_offers_save_changes_with_a_proposed_message`,
`save_changes_is_held_and_the_session_stays_in_front`,
`ready_offers_bring_into_project_for_a_copy`, `leave_it_for_now_shows_the_next`,
`a_session_that_needs_sign_in_shows_the_sign_in_strip`.

**T13. The rail.** `cockpit/rail.rs`, id `code-cockpit-rail`: **Files edited** from
`edited(card, first ask, 50)` (path with the folder part dimmed, `+a −r` only where the
row has counts, the reason under it, pending rows marked and first; "and 12 more" when
capped; "No files changed yet" when empty); **Checks**: "Sovra does not read test results
yet" (P2 fills it); **Changes**: `changes_line`, and for an own copy the `copy_note` line.
No row is clickable in P1.
Accept: tests `the_rail_lists_the_files_and_marks_the_pending_one`,
`the_rail_says_whether_changes_are_saved`.

**T14. Hold, arrivals, all clear.** `cockpit/banner.rs`: the hold line ("Allow once for #1
Claude · sends in 4 s. Now showing #2 Codex." with **Cancel** and **Send now**), the sent
line ("Sent to #1 Claude" with **Back to #1**), `note`, and the arrival notice ("#3 Grok
finished search-perf. Nothing here moves. It is 2 of 3 in line." with **Show it** and
dismiss). `hold_ticker`, written like `ensure_turn_ticker` (`code_view.rs:2556`): while a
hold exists it wakes once a second, calls `cockpit_feed(Input::Tick)` and `cx.notify()`,
and ends itself when no hold and no `Answered` remains. It runs whether or not Code is the
tab in front, so a hold is always sent when due. `cockpit/calm.rs` (front is `None`):
"Nothing needs you" with "3 working, 2 idle. This screen changes the moment one of them
asks." and one row per session (`code-cockpit-calm-row-{id}`: ring, place, who, goal,
doing; click = `Input::Show`); when the queue is not empty the heading is "All sessions"
with "2 waiting on you" and **Back to what needs you** (`Input::Head`); with no session at
all, "No sessions yet. Say what you want done below." (until T16 draws the calm box the
line is "Press New session to start one." and the block has its own **New session**
button; T16 changes the line back). `busy.sheet_open` is true while the bring-in
confirmation is open (**More** and **Saves as** do not count: see "Settled in review of
T13 to T15"). A live region
(`Role::Status`, `code-cockpit-said`) holds the last `Say`.
Accept: tests `cancel_within_the_hold_sends_nothing`, `send_now_sends_at_once`,
`the_hold_is_sent_when_due_and_the_ticker_stops`,
`a_request_never_replaces_the_session_in_front` (the page cannot show "typing on a clear
screen" before T16's calm box exists; core's `a_new_request_waits_as_an_arrival_while_typing`
holds the rule, and T16 adds the page test `a_request_does_not_take_the_screen_while_typing`:
words in the calm box, a request arrives, `code-cockpit-calm` stays and
`code-cockpit-arrival` shows), `show_it_brings_the_arrival_in_front`,
`all_clear_lists_what_everyone_is_working_on`, `a_new_request_takes_the_clear_screen`.

**T15. Conversation.** `cockpit/talk.rs`: header "Conversation · only #n Claude"
(`code-cockpit-talk`); rows from `fold(tail)` for the front session's
`CodeState.tails[id]` in a scroll container with id `code-cockpit-conversation`,
`Role::Log`. An `Entry` is drawn as Live panes draw a tail line (markdown from
`tail::pane_markdown(kind, &entry.words())`, `tail.rs:194`; the owner's messages marked
"You"); a clipped entry ends with "Open the full conversation to read all of it". A `Steps`
row is one button ("Took 11 steps · last: Ran npm test", and "· 2 failed") that opens to
one line per step (`entry.words()` and `entry.detail`) and closes again; the open folds
are kept per session in `Talk`. `WaitingAbove` is one dim line "Waiting for your answer
above". Command output is never drawn. When `tail.dropped() > 0` (`tail.rs:308`) the first
row is "Earlier messages are in the full conversation" with **Open full conversation**.
Each session has its own `Talk { scroll, follow, last_offset }`; take the follow rule out of
`sync_pane` (`panes.rs:530-545`: at the end → follow; scrolled up → stop; back near the end
→ follow again) into a small function both use, so a reader who scrolled up is left there
and a reader at the end sees new lines. `busy.reading` is true when the front session's
`Talk.follow` is false or the waiting request's room has more below (`waiting::more_below`,
`waiting.rs:47`).
Accept: tests `the_conversation_shows_compact_rows_and_no_console_output`,
`steps_fold_and_open`, `the_waiting_step_is_answered_in_the_card_only`,
`a_reader_scrolled_up_is_not_moved_by_new_lines`.

**T16. Message box.** `cockpit/message.rs`. With a session in front: the per-session
`draft()` entity (the same one the conversation page and Live panes use, so nothing typed
is lost between them), a target chip "To #n place" (`code-cockpit-target`), and **Send**.
The box's placeholder is the entity's own. Enter and Send:

- `BoxMode::Message`: `let sent = self.submit_as(id, text, queue, window, cx)`; on
  `Submitted::Sent` feed `Input::Done { commands: vec![], origin: Origin::Box, label:
  "Sent to #1 Claude" }`. The message is sent at once, with every rule `submit_as` already
  has (slash commands, `/goal`, `!command`, attachments, the model-key check, Cmd-Enter to
  queue). The keyboard stays in the box. The goal-choice panel (`goal_choice_panel`, as
  `pane_box` shows it) and `self.notice` are drawn under the box; attachment chips and the
  `@file` mention menu are not drawn on the Cockpit in P1: a line "Attach files in the
  full conversation" links there.
- `BoxMode::Instead { call_id }`: chip "Instead of this step, for #n"; Enter calls
  `cockpit_decide` with `instead_commands(card, call_id, words)`, `draft: Some(words)`,
  `Origin::Box`, then clears the box and returns to `Message`. Cancel puts the words back.
- `BoxMode::OwnAnswer { call_id }`: chip "Your answer to #n"; Enter calls `cockpit_decide`
  with `AnswerQuestion` carrying the typed words, the same way.
- `escape` in the box returns the mode to `Message` and the keyboard to the card.

The draft entity's Enter handler (`code_view.rs:3146-3154`) calls `view.submit_as`
directly; change it to call a new `view.enter_in_draft(&send_id, prompt, secondary, window,
cx)` which, on `Page::Cockpit`, runs the branch above and otherwise calls `submit_as` as
today. Under the box: "Draft kept for #n place" chips (`code-cockpit-kept-{id}`, click =
`Input::Show`) for other sessions of the project whose draft has words, and the waiting
line `pane_box` shows from `CodeState.inbox` ("2 messages are waiting for it.").

With nothing in front (calm view): one box (`code-cockpit-start-line`, an `InputState` of
the view) with the placeholder "Say what you want done to start a session". Enter copies
the words into the New session form's request (`self.new_agent.prompt`), resets that form
the way `show_new_agent` does without changing the page, sets
`self.cockpit.starting = None`, and calls `self.start_agent(true, window, cx)`
(`new_agent.rs:294`; `true` keeps the page, `follow: false`). If `self.new_agent.started`
is then set, the Cockpit stays, `starting` takes its title, and the calm view shows
"Starting: <title>". If it is not set (something is missing, a folder question, a copy
question), `self.page = Page::New`: the existing form shows its own reason with the words
in place. The session uses the form's defaults (program, how much it asks, own copy).

`busy.typing` is true when any of these boxes has words or the keyboard.
Accept: tests `a_message_goes_to_the_session_in_front_at_once`,
`a_reply_to_the_waiting_session_shows_the_next_and_keeps_the_keyboard_in_the_box`,
`typing_on_after_send_decides_nothing`, `a_message_to_a_working_session_stays_put`,
`a_draft_stays_with_its_session`, `instead_words_reach_another_program_as_a_message`,
`instead_words_come_back_on_cancel`, `a_slash_command_runs_as_it_does_in_the_conversation`,
`the_calm_box_starts_a_session_and_stays_on_the_cockpit`,
`the_calm_box_hands_over_to_the_form_when_something_is_missing`.

**T17. Keyboard.** `cockpit/keys.rs`. New actions in `actions!`: `CockpitAllow`,
`CockpitAlwaysAllow`, `CockpitDeny`, `CockpitInstead`, `CockpitChoice1`..`CockpitChoice9`,
`CockpitNext`, `CockpitPrevious`, `CockpitWrite`, `CockpitBack`, `CockpitAll`,
`CockpitNew`, `CockpitSave`, `CockpitBringIn`. Bound in a key context `CodeCockpitCard`:
`a`, `shift-a`, `d`, `i`, `1`..`9`, `j`, `k`, `r`, `z`, `e`, `n`, `s`, `b`. **Enter is not
bound**: Enter on a focused button presses that button, as everywhere else.

Rules that keep a letter from ever deciding something while the owner types:

1. The `CodeCockpitCard` context is set on one element: the card's own focusable group
   (`track_focus(&self.cockpit.card_focus)`), which contains the request, the reason and
   the actions row. **No text box is inside it**: the message box, the calm box and the
   "Saves as" field are siblings outside it, and the not-simple question card does not get
   the context at all.
2. Every handler acts only when the card's own handle has the keyboard and otherwise
   passes the key on, the pattern of the Live pane (`panes.rs:1298-1305`):
   `if view.cockpit.card_focus.is_focused(window) { … } else { cx.propagate(); }`. A key
   pressed while a button inside the card has the keyboard therefore does nothing.
3. Every handler ends in `cockpit_decide` or `cockpit_feed`, so the 700 ms guard applies.
4. The card is given the keyboard only by `Effect::FocusCard`, which the reducer emits for
   `Origin::Card` and for a request that takes a clear screen while nobody is typing.

Before writing the handlers, read how a key binding whose handler calls `cx.propagate()`
is treated in the pinned `gpui-pre` source (`~/.cargo/registry/src/*/gpui-pre-*`, the
keystroke dispatch in `window.rs`): rule 1 means the design does not depend on the answer,
and the tests below prove it either way.

From anywhere in Code, including the box, the existing chords keep working and are routed
by T8's table (`go_to_needing`, `step_agent`, `go_to_agent`, the new-session chord
`cmd-shift-n`, `code_view.rs:186`). A key hints row (`code-cockpit-keys`) shows at Large
and up: A allow, D deny, 1-9 pick an answer, J K next and previous, R reply, N new session,
Z cancel or go back.
Accept: tests `a_key_allows_the_step_in_front`, `letters_typed_in_the_box_decide_nothing`,
`letters_typed_in_the_question_reply_box_decide_nothing`,
`letters_typed_in_saves_as_decide_nothing`, `enter_on_a_focused_deny_button_denies`,
`a_key_pressed_straight_after_an_advance_is_ignored`,
`escape_returns_from_the_box_to_the_card`, `n_opens_new_session`.

**T18. Responsive rules.** The Cockpit measures its own pane with `design::width_probe` and
its room with `room_points_probe`. No `px`/`rems` literals in the view; new sizes are tokens
in `design/` (`cockpit.seat_width`, `cockpit.rail_width`, `cockpit.rail_width_narrow`,
`cockpit.ring`). Structure: title row; presence bar; a body row with a left column (focus
band, card, conversation, message box) `flex_1().min_w_0()` and the rail `flex_shrink_0()`.

| Pane (`WidthClass`) | Layout |
| --- | --- |
| Compact (<600) | title row folds into one "n need you" chip; seats are rings with numbers; focus header stacks; the context line folds under "More"; the rail is a collapsed line under the card ("Files edited 6 · not saved yet") that opens in place; card buttons full width and wrapped; no key hints |
| Medium (600-839) | seats show ring and place on one line; header on two rows; rail as in Compact |
| Expanded (840-1199) | full seats with two lines of "working on"; header on one row; **the rail docks** at `cockpit.rail_width_narrow` |
| Large and up (1200+) | rail at `cockpit.rail_width`; key hints |
| Room under 420 points tall | the page is one scroll: card, rail line, message box, conversation; nothing is pinned |
| Very wide | left column capped at `layout.page_width` and centred with the rail beside it; prose at `chat.column_width`; the presence bar spans the pane, seats capped at `cockpit.seat_width` |

A 1280-wide window with the Projects sidebar open (`sidebar_width` is 256 rem-pixels,
`design/tokens.rs:617`) leaves a pane of about 1024: Expanded, so the rail is docked there.
Accept: the size tests below pass.

**T19. Phone safety, docs, changelog, checks.**
- `tests/styling/code_phone.rs`: `a_phone_open_leaves_the_cockpit_for_the_conversation`
  (desktop on the Cockpit, no hold, not typing: a phone's Open shows `Code conversation`)
  and `a_phone_open_waits_while_a_hold_is_pending`. Add the Cockpit's labelled parts to
  `crates/sovra-core/src/code/readout.rs` (the page is a `Group` named `Cockpit` inside
  `Code workspace`) and one row for it in the table of `docs/remote-control.md` ("Code on a
  phone"), saying a phone reads a session by opening it, as it does from the Sessions page.
- `changelog.d/code-cockpit.md`.
- `docs/code-tab.md`: a section "The Cockpit" under "Working in the Code workspace": how
  to open it, what each band shows, the 5-second hold and Cancel, that messages are sent
  at once, that it never moves while you type, the keys, and that a hold not yet sent when
  Sovra quits is not sent (the request is still waiting next time). `README.md` if its Code
  paragraph lists the pages.
- `~/.agents/bin/heavy status`, then
  `~/.agents/bin/heavy run --who claude:cockpit-p1 -- cargo xtask ci`, then the live check.

### P1 ids (all with `.test_support()` and an accessible label)

`code-cockpit` (page), `code-cockpit-open` (tab), `code-cockpit-title`,
`code-cockpit-count-{request|stuck|failing|ready}`, `code-cockpit-all-clear`,
`code-cockpit-all`, `code-cockpit-new`, `code-cockpit-outside`, `code-cockpit-elsewhere`,
`code-cockpit-presence`, `code-cockpit-seat-{id}`, `code-cockpit-focus`, `code-cockpit-who`,
`code-cockpit-pill`, `code-cockpit-place`, `code-cockpit-goal`, `code-cockpit-context`,
`code-cockpit-position`, `code-cockpit-previous`, `code-cockpit-next`, `code-cockpit-more`,
`code-cockpit-open-session`, `code-cockpit-manage`, `code-cockpit-card`,
`code-cockpit-actions`, `code-cockpit-why`, `code-cockpit-allow`, `code-cockpit-always`,
`code-cockpit-instead`, `code-cockpit-deny`, `code-cockpit-choice-{n}`,
`code-cockpit-own-answer`, `code-cockpit-skip`, `code-cockpit-hint`, `code-cockpit-stop`,
`code-cockpit-save`, `code-cockpit-save-message`, `code-cockpit-leave`,
`code-cockpit-carry-on`, `code-cockpit-leave-it`, `code-cockpit-rail`, `code-cockpit-files`,
`code-cockpit-file-{index}`, `code-cockpit-checks`, `code-cockpit-changes`,
`code-cockpit-hold`, `code-cockpit-cancel`, `code-cockpit-send-now`, `code-cockpit-sent`,
`code-cockpit-back`, `code-cockpit-note`, `code-cockpit-arrival`,
`code-cockpit-show-arrival`, `code-cockpit-dismiss-arrival`, `code-cockpit-calm`,
`code-cockpit-calm-row-{id}`, `code-cockpit-head`, `code-cockpit-talk`,
`code-cockpit-conversation`, `code-cockpit-steps-{index}`, `code-cockpit-target`,
`code-cockpit-send`, `code-cockpit-kept-{id}`, `code-cockpit-start-line`,
`code-cockpit-said`, `code-cockpit-keys`. The message box keeps the draft's existing
wrapper id scheme with a Cockpit prefix: `code-cockpit-draft`. Bring into project keeps the
ids `bring_in_button` already gives it.

### P1 headless tests

New file `crates/sovra-ui/tests/styling/code_cockpit.rs`, with
`#[path = "styling/code_cockpit.rs"] mod code_cockpit;` in `crates/sovra-ui/tests/styling.rs`.
It uses `SIZES = [(640, 420, 100), (1280, 820, 100), (2560, 1440, 100), (640, 420, 200)]` as
`code_agents.rs` does, and one fixture function building six sessions in one project (two
need the owner, one stuck, one finished in its own copy, two working) from `CodeEvent`s,
then clicking `code-cockpit-open`.

- `cockpit_opens_from_its_tab_and_shows_the_longest_waiting`.
- `code_still_opens_on_the_conversation`: after `Loaded` and `Opened`, `code-cockpit` is
  absent (guards P1's promise that nothing else changed).
- `cockpit_has_the_three_parts_of_the_mockup`: at 1280×820 with the sidebar open,
  `code-cockpit-focus`, `code-cockpit-rail` and `code-cockpit-conversation` are on screen
  and the rail's left edge is to the right of the card's right edge.
- `cockpit_fits_the_smallest_window`: at 640×420 every id of the card, `code-cockpit-send`
  and the front seat lie inside the window or inside a scroll container that reaches them;
  no element is wider than the pane.
- `cockpit_caps_what_is_read_on_a_wide_window`: at 2560 the card and conversation are no
  wider than `layout.page_width`; the presence bar spans the pane.
- `cockpit_works_at_double_text_size`: at 200% Allow once and Deny are fully visible after
  scrolling the page, the seats show rings only, the top bar is one row.
- The behaviour tests named in T8 to T17, each asserting the `CodeCommand`s the runtime
  received (none before the hold ends, exactly one after) and the ids on screen.
- `another_program_is_a_conversation_in_the_cockpit`: a session with `engine:
  Some("claude")` in front shows `code-cockpit-conversation`, and no `ConsoleOpen` command
  is sent.

### P1 live check (Development MCP)

Check `~/.agents/bin/heavy status` first; do not start the programs while memory pressure
is WARN or CRITICAL. Then
`~/.agents/bin/heavy run --who claude:cockpit-dev -- cargo xtask dev` with the
`SOVRA_DEV_*` variables `AGENTS.md` requires, and attach the copied MCP command. Use a
throwaway project with a first commit for everything that writes. The owner's real, busy
repository may be opened only to look at the presence bar with many worktrees; nothing is
answered, sent, saved or brought in there.

1. `sovra_inspect` after clicking `code-cockpit-open`: `code-cockpit` is present and the
   seats match the sessions.
2. Start two sessions with Sovra's own helper and, for each of Claude, Codex, Grok,
   OpenCode and Antigravity that is already signed in on this computer, one session, each
   with a request that must ask (a shell command). A program that is not signed in shows
   its sign-in strip: record that and carry on without it. Wait, with a deadline, for two
   `code-cockpit-count-request`.
3. `sovra_key a`: `code-cockpit-hold` counts down and the next session is in front;
   `sovra_key z`: the first session is back and its program did not run the command.
4. `sovra_key a` again and wait 6 seconds: the step runs; the Cockpit shows the next.
5. Click `code-cockpit-draft`, type half a sentence, let another session ask:
   `code-cockpit-arrival` shows and the session in front did not change.
6. Let one session finish in its own copy: **Save changes** with the proposed message,
   then `git log -1` in that copy by hand; **Bring into project**, then `git log -1` in the
   project.
7. Answer everything: `code-cockpit-all-clear` and `code-cockpit-calm` show; type a line
   in `code-cockpit-start-line` and confirm a session starts and the Cockpit stays.
8. `sovra_screenshot` at the default window, at 640×420 and at 200% text size, and compare
   the default one with the mockup side by side.

Stop the dev copy and the sessions started, and delete the throwaway project, before
reporting.

### P1 deliberately leaves out

Being the page Code opens on, and taking the clicks of the Projects rail, the bell and the
Sessions list (P1b); `+/−` counts for files that no waiting step carries, per-file reasons
beyond the pending step, the change peek and Checks (P2); push, pull requests, pull request
chips and the "Check failing" count (P3); the phone's own Cockpit (P4); "Everyone" and
`@worktree` addressing (P5); choosing program or model when starting from the Cockpit (P6);
attachments and `@file` mentions in the Cockpit's box; "Allow all edits"; holding a typed
message for 5 seconds (open question 1).

---

## P1b. The Cockpit becomes the way in

**The owner sees:** opening Code on a project shows the Cockpit. A session clicked in the
Projects rail, the bell or the Sessions list shows in the Cockpit. The top bar has no
Sessions tab: **All sessions** and **Manage sessions** are in the Cockpit. Every page uses
the same words.

This is one pull request, opened as soon as P1 is merged. It is separate because it moves
existing tests and the phone contract, and P1 must be reviewable without that noise.

**Tasks**

1. **Inventory.** List every test that reaches the conversation page without a chosen
   `Opened`: `grep -rn 'CodeEvent::Opened' crates/sovra-ui/tests crates/sovra-ui/src`
   (97 hits today: `code_workspace.rs` has 46; also `code_agents.rs`, `remote_control.rs`,
   `window_host.rs`, `window_life.rs`, `voice.rs`, and in-crate `src/review_tests.rs`,
   `src/skill_menu.rs`, `src/keyboard/tests.rs`) and the 13 tests that click
   `code-agents-open`. Record, per file, how many rely on the first page being the
   conversation. Budget a day for this task and the next; there are 203 Code styling tests.
2. **A test route that does not depend on layout.** Add
   `#[doc(hidden)] pub fn show_conversation(&mut self, session_id: &str, cx)` on `CodeView`
   (sets `Page::Session` for an already open session; sends no command, so tests that
   assert on `take(&commands)` are not disturbed) and use it in the tests from task 1,
   mechanically, one file per commit.
3. **The flip.** `page: Page::Cockpit` in `CodeView::new`; the `render()` fallback for a
   session of another project goes to the Cockpit; `CodeEvent::Opened` with `chosen` shows
   the session in the Cockpit (`Input::Show`) instead of `Page::Session`, except when the
   open was asked for by **Open full conversation**, by a phone, or by a request carried
   from chat, which still show the conversation page. The open session's other users keep
   the P1 rule.
4. **Top bar.** Remove `code-agents-open`; the bar is back to eight buttons (restore the
   constants). **Manage sessions** opens the Sessions overview. The waiting badge is on the
   Cockpit tab only and now counts what the old badge counted, including sessions run
   outside Sovra, so the bell, the badge and the title row agree.
5. **Words once.** The Sessions overview and the full conversation show "Allow once",
   "Deny", "Stuck", "Ready to review" (`plain.rs:35-43`, `AgentState::label`,
   `board.rs:97-105`). Accessible names that paired phones read (`Allow: <what>`,
   `Decline`, `docs/remote-control.md` "Code on a phone") do **not** change.
6. **Phone contract.** `code_phone.rs` gains a Cockpit observation fixture in
   `tests/fixtures/phone/cockpit.json`. Before merging, run the iOS app's reader test
   against that fixture in `/Users/shaunbarney/Developer/SovraiOSNative` (and the Android
   app's in its repository): a phone that lands on Code while the computer shows the
   Cockpit must still list sessions and open one. If either reader fails, the linked mobile
   pull request that teaches it the `Cockpit` group merges first and is recorded as this
   PR's dependency.
7. **Docs.** `docs/code-tab.md` "Getting there" and every sentence naming the first page;
   `docs/remote-control.md`; `README.md`; `cargo xtask check-docs`; changelog entry.

**Tests:** `cockpit_is_the_first_page_of_code`, `a_session_clicked_in_the_rail_shows_in_the_cockpit`,
`the_bell_shows_the_session_in_the_cockpit`, `open_full_conversation_still_opens_it`,
`manage_sessions_opens_the_overview`, `the_top_bar_has_no_sessions_tab` (four sizes),
`a_phone_open_still_gets_the_conversation`, `the_badge_counts_what_the_title_row_counts`.
**Live check:** P1's, starting from a fresh launch instead of the tab; then pair the "Sovra
Goal iPhone Duo" simulator and open a session from the phone while the Cockpit shows.
**Left out:** removing Live panes (P7).

---

## P2. Evidence rail

**The owner sees:** every file the session in front changed with `+added −removed`, a click
that opens the change in place, whether the changes are saved, and the last test, build or
lint run Sovra can recognise. Seats and calm rows show file totals.

**Hard parts and how they are solved**

- *Counts for every session, cheaply.* Today counts exist only on a waiting step or after
  `CodeCommand::Review` (full lines, capped, never refreshed). Add a numbers-only read:

  ```rust
  CodeCommand::Changes { session_id: String }
  CodeEvent::Changes { session_id: String, against: Against, files: Vec<FileStat>, more: usize,
                       unsaved: usize }
  pub enum Against { LastSave, Project { branch: String } }
  pub struct FileStat { pub path: String, pub added: usize, pub removed: usize,
                        pub created: bool, pub deleted: bool, pub saved: bool }
  ```

  Runtime (`crates/sovra-runtime/src/code/git.rs`, new `changes()`): for an own copy,
  compute the merge base with the project's branch explicitly (`git merge-base HEAD
  <branch>`, as the code near `git.rs:1605` does; `project_base`, `git.rs:1776-1785`,
  returns the branch to merge, not a merge base), then `git diff --numstat <base>` to the
  working tree plus untracked files; for the project folder, against `HEAD`. Asked for when
  a session comes in front, when its turn ends, after `Committed` / `BroughtIn`, and at
  most once every 3 seconds while a step that changed a file settles. State:
  `CodeState.changes: BTreeMap<String, SessionChanges>`.
- *A shared project folder.* Git cannot say which session changed a file. The rail keeps
  only paths also in `AgentCard.files` when another session works in the same folder, and
  says "Some changes here may be another session's" when git lists more.
- *The one-line reason is a fact, said plainly.* Sovra has no record of why a helper
  changed a file: `CodeCall::change_notes` says what the diff view leaves out
  (`turns.rs:190-200`) and `CodeCall.note` is why a step asks or failed (`turns.rs:100`).
  So `why` is, in order: the pending step ("This step changes it", "The command names
  it"); else a fact: "New file", "Deleted", "Edited in 3 steps" (counted from the
  session's finished change steps). The owner asked for a reason per file; a true "why"
  needs the helper to say it, which is open question 6.
- *Change peek.* A click sends the existing `CodeCommand::Review { session_id, base }` and
  reads `CodeState.reviews` (`code/mod.rs:1409`); the rail widens to show the file with
  `diff_view`, Previous / Next file and Back. It sets `busy.reading`.
- *Checks.* New pure `crates/sovra-core/src/code/checks.rs`:

  ```rust
  pub enum CheckKind { Test, Build, Lint }
  pub fn detect(command: &str) -> Option<CheckKind>;       // cargo test|nextest|clippy|build|check,
      // npm|pnpm|yarn|bun test|run test|run build|run lint, pytest, go test|build|vet,
      // make test|check, swift test|build, gradle test|build, ruff, eslint, tsc, mypy
  pub fn summary(kind: CheckKind, output: &str) -> Option<String>; // "14 passed, 2 failed"
  pub struct CheckLine { pub words: String, pub passed: Option<bool>, pub stale: bool }
  pub fn last_check(transcript: &CodeTranscript) -> Option<CheckLine>;
  ```

  `terminal::classify` classifies risk, not test runs, and `result_hint()` never yields
  counts (`turns.rs:382-386`), so neither is used. `summary` reads the step's kept output
  (`CodeCall.output`, a bounded tail) with one small parser per tool family, each with
  tests from real output; when it finds nothing the line is "Ran cargo test · exit 0" from
  the step's state. `stale` when a file-changing step came after it ("Not run since the
  last edit"). The transcript is available for the session in front only after its Peek.

**Files:** core `cockpit/files.rs` (git counts, `why` facts, totals), `checks.rs`,
`code/mod.rs` (command, event, state, fold); runtime `code/git.rs`, `code.rs` (dispatch,
triggers), `code/tests`; UI `cockpit/rail.rs`, `cockpit/peek.rs`, `cockpit/presence.rs` and
`calm.rs` (totals).

**Unit tests:** `files_come_from_git_counts_for_a_copy`,
`files_in_a_shared_folder_are_only_its_own`,
`the_pending_file_is_marked_and_listed_first_when_missing`,
`why_prefers_the_pending_step_then_a_fact`, `totals_add_every_file`,
`not_looked_yet_is_not_none_changed`, `detect_knows_the_common_test_build_and_lint_commands`,
`detect_ignores_a_command_that_only_mentions_test`, `summary_reads_cargo_npm_pytest_and_go_output`,
`summary_is_none_for_output_it_does_not_know`, `last_check_reads_the_latest_run`,
`last_check_is_stale_after_a_later_edit`. Runtime (through `Client`):
`changes_counts_saved_and_unsaved_work_in_a_copy`, `changes_counts_untracked_files`,
`changes_in_a_folder_without_git_says_so`.

**Ids:** `code-cockpit-peek`, `code-cockpit-peek-back`, `code-cockpit-peek-previous`,
`code-cockpit-peek-next`; the P1 rail ids stay.

**Headless tests:** `the_rail_lists_files_with_counts`, `a_file_opens_its_change_and_back_returns`,
`the_rail_line_opens_in_a_narrow_pane` (640×420 and 200%), `the_peek_is_capped_on_a_wide_window`
(2560), `seats_show_file_totals`.

**Live check:** in the throwaway project, let a session edit two files, run its tests and
ask to run a command that names one file: compare `code-cockpit-file-*` with
`git diff --numstat` run by hand, the marked row, the peek, and the Checks line.

**Left out:** reasons written by a model; checks from GitHub (P3); editing from the peek.

---

## P3. Git journey on the decision card

**The owner sees:** a finished session's card shows "Finished · 6 files changed +212 −8 ·
tests pass · not yet saved", the path (Save changes, then straight in: Bring into project,
Push; or by pull request: Push, Open pull request, Checks, Merge) and one primary button
for the next step. Pull requests appear as chips in the title row and, when a check fails
or all pass, as items in "needs you".

**Tasks, in order**

1. **Plan in core** (`ship.rs`):

   ```rust
   pub enum Stage { Unsaved, Saved, InProject, ProjectPushed, Pushed, PullRequest(u64), Merged }
   pub enum Route { Direct, PullRequest }
   pub enum Step { Save, BringIn, PushProject, Push, OpenPullRequest, Merge }
   pub enum Target { Save, BringIn, PushProject, PullRequest }
   pub struct Ship { pub stage: Stage, pub route: Option<Route>, pub running: Option<Step>,
       pub failed: Option<(Step, String)>, pub message: String }
   pub fn stage(card: &AgentCard, changes: Option<&SessionChanges>, git: Option<&SessionGit>,
       pull_request: Option<&PullRequest>) -> Stage;
   pub fn plan(stage: &Stage, target: Target) -> Vec<Step>;
   pub fn actions(ship: &Ship) -> Vec<(Target, bool /* primary */)>;

   CodeCommand::Ship { session_id: String, target: ship::Target, message: String }
   CodeEvent::Shipping { session_id: String, step: ship::Step, state: ShipState }
   pub enum ShipState { Started, Done, Failed(String) }
   ```

   P1's Save changes (`GitCommit`) is replaced by `Ship { target: Save }`.
2. **Push in the runtime** (`crates/sovra-runtime/src/code/git/push.rs`): `git push
   --set-upstream <remote> <branch>` with `GIT_TERMINAL_PROMPT=0`, a time limit, and the
   person's own git credentials. `code/ship.rs` runs `plan`'s steps one after another with
   the existing `commit` and `bring_in`, stops at the first failure and says why in plain
   words; nothing is retried silently. Each finished step adds a notice to the session's
   conversation.
3. **A GitHub handle for Code.** `CodeServices` has no GitHub member today
   (`crates/sovra-runtime/src/lib.rs:1016-1040`); the connector lives in `GitHubRuntime`
   (`runtime/src/github.rs:45`), whose tool path shows its own approval card for
   `GitHubImpact::NeedsYourOk` (`github.rs:113-123`). Add
   `github: Option<Arc<dyn GitHubConnector>>` to `CodeServices`, filled in `lib.rs` from
   the same connector. Code calls `GitHubConnector::call` directly for exactly three
   requests: `CreatePullRequest`, `ReadPullRequest`, `Merge`. The owner's click on the
   named Cockpit button (held 5 seconds with Cancel) is the OK for the two that change
   something; no second card is shown. `SECURITY.md` and `docs/security-assessment.md` are
   updated in this same task: Sovra pushes with the computer's git credentials and opens
   or merges a pull request with the connected GitHub account, each only on the owner's
   click in the Cockpit.
4. **Typed replies.** `GitHubConnector::call` returns compact JSON written for a model,
   with outside text marked as untrusted (`core/src/github/port.rs:71-73`). Add pure
   parsers in `pull_requests.rs`, tested against recorded replies:

   ```rust
   pub struct ChecksSummary { pub passed: u32, pub failed: u32, pub running: u32 }
   pub struct PullRequest { pub number: u64, pub title: String, pub branch: String,
       pub session_id: Option<String>, pub checks: Option<ChecksSummary>, pub merged: bool,
       pub url: String }
   pub fn read_pull_request(reply: &str) -> Result<PullRequest, ParseProblem>;
   pub fn created_pull_request(reply: &str) -> Result<(u64, String), ParseProblem>;
   pub fn repo_from_remote(url: &str) -> Option<RepoName>;
   ```

   `ReadPullRequest` gives check **counts** (`checks_summary`,
   `crates/sovra-github/src/api.rs:393-455`), not named checks, so the Cockpit shows
   "3 passed, 1 failed, 2 running" and a link to the pull request's page. Titles from
   GitHub are outside text: shown as plain text, never as markdown, never sent to a
   helper except inside the fix request below, quoted.
5. **Watching.** `CodeCommand::WatchPullRequests { project, on }`,
   `CodeCommand::MergePullRequest { project, number }`,
   `CodeEvent::PullRequests { project, list, problem }`. Only pull requests Sovra opened
   are watched (`CodeSessionSummary.pull_request: Option<u64>`, `#[serde(default)]`), by
   `ReadPullRequest` every 30 seconds while any check runs and every 5 minutes otherwise,
   only while the Cockpit of that project is showing; the task has an owner and stops on
   `on: false`. Merging sends `GitHubRequest::Merge` with `method: MergeMethod::Merge`
   (`request.rs:127-130`, GitHub's default: every commit plus a merge commit), then
   `integration::Action::Pull` brings the project up to date.
6. **Joining "needs you".** `Item::PullRequest(u64)`; `queue` gains a `&[PullRequest]`
   argument: `failed > 0` is `Need::CheckFailing` (since the poll that first saw it);
   nothing failed, nothing running and not merged is `Need::Ready`. Its card: failing →
   **Ask #n to fix it** (a `Send` to the session that opened it with the counts and the
   link) and **Leave it for now**; all pass → **Merge pull request**.
7. **No GitHub account connected, or a remote that is not GitHub.** Push still works.
   **Open pull request** reads "Connect GitHub to open pull requests" and opens
   Connections; chips and checks do not show.
8. **UI**: `cockpit/ship.rs` (the path and primary button on `Card::Ready`),
   `cockpit/pull_request.rs`, chips in `cockpit/title.rs`, pull request seats after the
   session seats. Keys on the card: `s` save, `b` bring in, `p` push or open pull request,
   `m` merge, `f` ask to fix. `docs/github.md`, `docs/code-tab.md`, changelog.

**Unit tests:** `stage_is_unsaved_with_unsaved_files`, `stage_is_saved_when_only_commits_are_ahead`,
`stage_is_in_project_after_bring_in`, `plan_for_a_pull_request_saves_pushes_then_opens`,
`plan_skips_steps_already_done`, `primary_action_is_the_next_step`,
`repo_from_remote_reads_https_and_ssh_addresses`, `repo_from_remote_refuses_other_hosts`,
`read_pull_request_parses_a_recorded_reply`, `read_pull_request_refuses_a_reply_without_a_number`,
`a_failing_check_joins_the_queue_after_requests_and_stuck`, `all_passing_is_ready_to_merge`,
`a_merged_pull_request_leaves_the_queue`. Runtime (temporary repositories with a bare
"remote", a fake `GitHubConnector`): `ship_saves_then_pushes`,
`ship_stops_at_a_failed_push_and_says_why`, `ship_to_project_brings_in_after_saving`,
`open_pull_request_without_github_says_connect`, `merge_uses_the_merge_method`,
`watching_stops_when_asked`.

**Ids:** `code-cockpit-ship`, `code-cockpit-ship-step-{step}`, `code-cockpit-push-project`,
`code-cockpit-open-pr`, `code-cockpit-merge`, `code-cockpit-fix-checks`,
`code-cockpit-pr-chip-{number}`, `code-cockpit-pr-seat-{number}`, `code-cockpit-pr-checks`,
`code-cockpit-connect-github`.

**Headless tests:** `save_changes_sends_one_ship_command_with_the_proposed_message`,
`the_path_marks_done_running_and_failed_steps`, `a_failing_check_comes_in_front_after_requests`,
`merge_is_offered_only_when_every_check_passed`, `without_github_the_button_says_connect`,
`the_path_stacks_in_a_narrow_pane` (640×420, 200%), `chips_fold_to_a_count_in_a_narrow_title`,
`the_path_is_one_row_on_a_wide_window`.

**Live check:** only in a throwaway repository with a throwaway GitHub remote: Save, Bring
into project, Push; in a second copy Save, Open pull request, watch the counts, Merge.
Confirm with `git log` and the GitHub page. Never in the real project.

**Left out:** named checks and their logs; squash or rebase; resolving clashes (the existing
"Fit to project" request stays the way); other hosts than GitHub for pull requests.

---

## P4. Phone Cockpit for decisions

**The owner sees:** on the iPhone Duo in landscape, the same Cockpit: seats down the left;
the session in front in the middle with two tabs, **Now** (goal, you last said, the
request, Files edited) and **Conversation**; on the right a fixed action column with "Needs
you 1 of N", previous / next and the decision buttons under the thumb. This matches the
mockup's phone (html:1062-1088).

It comes before "Everyone" because it needs nothing new from the computer's runtime: the
existing phone operations already cover decisions (`Answer`, `Reply`, `Send`, `Stop`,
`Seen`, `crates/sovra-core/src/remote_control/agents.rs:42-62`).

**Order of work**

1. **Freeze the rules.** After P1b has been used for a week, or sooner on the owner's
   word, tag the reducer's behaviour: export the T5 test cases as data,
   `crates/sovra-core/src/remote_control/fixtures/cockpit-steps.json` (a list of: cards,
   inputs, expected front / hold / effects), generated by a core test that fails when the
   file is stale (`cargo nextest run -p sovra-core cockpit_fixture_is_current`).
2. **Desktop record** (linked desktop PR, recorded as the mobile PR's desktop dependency):
   `crates/sovra-core/src/remote_control/cockpit.rs`,
   `pub fn cockpit(state: &CodeState, project: &str, now: Timestamp, room: usize) ->
   serde_json::Value`: a bounded record from the same core functions: `queue`, `seats`,
   and for the item asked for `focus`, `card`, `edited` (at most 50 rows),
   `changes_line`. Old apps ignore the new key.
3. **iOS** (`/Users/shaunbarney/Developer/SovraiOSNative`):
   `Sovra/UI/Cockpit/CockpitModel.swift` (state and `step`, a port of `Cockpit::step` with
   the same test names), `CockpitView.swift` (three columns in landscape; one column with a
   bottom action bar in portrait), `CockpitSeats.swift`, `CockpitCard.swift`,
   `CockpitActions.swift`, `CockpitNow.swift`; tests `SovraTests/CockpitModelTest.swift`
   (runs every case of `cockpit-steps.json`), `CockpitLayoutTest.swift` (Duo landscape, Duo
   portrait, largest Dynamic Type), `SovraUITests/RealDesktopCockpitUITest.swift`. The
   fixture is **copied** into `SovraTests/Fixtures/cockpit-steps.json` with its SHA-256 in
   a test constant; the desktop PR description carries the checksum, and the iOS test
   fails when the copy's checksum differs from the constant, so a changed rule cannot
   reach one side only. The 5-second hold lives on the phone (it sends when the hold
   ends), so a Cancel never reaches the computer. With the keyboard up the seats and the
   action column give way to the message box.
4. **Android** follows as its own mobile pull request in the Android repository once the
   iOS one is merged: the same record, the same copied fixture and checksum test, the same
   test names. Both native apps ship the Cockpit; this plan does not list Android's files
   because that repository was not read for it.

Approvals from a phone stay `Answer { allow }` (allow this once, or don't) until the owner
answers open question 3.

**Live check:** the "Sovra Goal iPhone Duo" simulator in landscape first, paired with the
dev build, with sessions waiting in the throwaway project: answer from the phone and watch
the desktop Cockpit advance; Cancel on the phone and confirm nothing ran; answer on the
desktop inside the phone's hold and confirm the phone drops its hold.

**Left out:** Save / push / merge from the phone (P7); an iPad layout; starting sessions
with the full form on the phone.

---

## P5. "Everyone" and addressing

**The owner sees:** the conversation defaults to "Everyone": all sessions of the project in
time order, the session in front in full rows, the others as one-line rows that open them.
A message starting `@search-perf` or `@3` goes to that session without leaving the screen
(P1's rule already holds: a message to a session that is not the waiting one in front
never moves the front).

**Hard parts and how they are solved**

- *No entry has a time.* Add `at: Option<Timestamp>` and `seq: u64` to `TailEntry`
  (`crates/sovra-core/src/code/tail.rs:95`), stamped from `CodeState.clock` and a new
  `CodeState.sequence: u64` when the reducer pushes the entry; a step or question keeps
  the time it first appeared.
- *Saved conversations.* A saved conversation is one `Conversation` struct holding the
  whole `CodeTranscript` (`crates/sovra-runtime/src/code/store/conversation.rs:12-35`);
  entries are the bare `CodeEntry` enum with no envelope. The times therefore live
  **inside `CodeTranscript`** as `#[serde(default)] pub times: Vec<Option<Timestamp>>`,
  one per entry, changed only by the methods that change `entries`. First task of this
  phase: make `entries` private to `turns.rs` behind those methods, or list and cover
  every site that changes it: push of a prompt, reply, call and notice; `keep_last`
  (`turns.rs:599`); `followed_by` (`turns.rs:609`); expiry counted in `removed_entries`;
  compaction; undo / revert; fork. A debug assertion and a proptest hold
  `times.len() == entries.len()`. `Conversation` is `#[serde(deny_unknown_fields)]`
  (line 13) and `CodeTranscript` is not, so the new field is added to `CodeTranscript`
  only and `Conversation.version` is raised; `docs/code-tab.md` states that a
  conversation saved by this version opens in an older build without its times, and the
  runtime test `an_older_build_shape_still_loads` proves the reverse.
  `ConversationRestored` / `Peeked` already carry the transcript, so restored tails are
  stamped from it. Entries saved before this have no time: their rows appear, grouped by
  session, under "Earlier, time not recorded", before every timed row.
- *Cost per frame.* `timeline` is a k-way merge over the project's tails, cached on the
  view by `(front, only, sum of tail revisions)`; rows are drawn in a virtual list.
- *`@` already means a file.* Only a leading `@word` followed by a space or the end is an
  address, and only when `word` is a seat's number, a seat's place name, or a unique
  prefix of one. Anything else, and any `@` later in the text, stays a file mention. When
  a leading word names both a session and a file, the session wins and the chip says so.
  An ambiguous leading `@word` that matches no file shows "2 sessions start with @ch: keep
  typing" and Send is off. Nothing is guessed.

```rust
// cockpit/talk.rs
pub enum Row<'a> { Own(TalkRow<'a>),
    Other { session_id: &'a str, who: String, from_you: bool, line: String, at: Option<Timestamp> },
    Divider(&'static str) }
pub fn timeline<'a>(tails: &'a BTreeMap<String, LiveTail>, seats: &[Seat], front: Option<&str>,
    limit: usize) -> Vec<Row<'a>>;
// cockpit/address.rs
pub enum Target { Front, Session { id: String, body: String }, Unknown(String),
    Ambiguous { prefix: String, count: usize }, Empty }
pub fn target(text: &str, seats: &[Seat], file_match: bool) -> Target;
pub fn suggestions(prefix: &str, seats: &[Seat]) -> Vec<&Seat>;   // at most 7
```

**Files:** core `tail.rs`, `turns.rs`, `code/mod.rs`, `cockpit/talk.rs`,
`cockpit/address.rs`; runtime `code/store`, `code.rs` (stamping in its own transcript
fold); UI `cockpit/everyone.rs`, `cockpit/talk.rs` (segment "Everyone | Only #n"),
`cockpit/message.rs` (chip, session suggestions; the body after the address goes through
`submit_as` for the addressed session).

**Unit tests:** `entries_are_stamped_with_the_fold_time_and_a_rising_sequence`,
`a_step_keeps_the_time_it_started`, `times_stay_aligned_through_keep_last`,
`times_stay_aligned_through_followed_by`, `times_stay_aligned_through_revert_and_fork`,
`timeline_orders_by_time_then_sequence`, `timeline_shows_other_sessions_as_one_line`,
`untimed_rows_come_first_under_a_divider`, `timeline_of_one_session_equals_its_fold`,
`target_is_the_front_without_an_address`, `target_by_number_and_by_place_and_by_unique_prefix`,
`target_is_ambiguous_for_a_shared_prefix`, `a_later_at_word_is_not_an_address`,
`a_leading_file_name_that_is_no_session_stays_a_mention`; proptests
`timeline_is_sorted_and_loses_no_entry`, `times_and_entries_have_one_length`. Runtime:
`saved_entries_come_back_with_their_times`, `a_conversation_saved_before_times_still_loads`,
`an_older_build_shape_still_loads`.

**Ids:** `code-cockpit-everyone`, `code-cockpit-only`, `code-cockpit-row-{session}-{seq}`,
`code-cockpit-earlier`, `code-cockpit-address-menu`, `code-cockpit-address-{id}`.

**Headless tests:** `everyone_merges_sessions_in_time_order`, `a_row_of_another_session_opens_it`,
`at_worktree_sends_to_that_session_and_stays`, `an_ambiguous_address_cannot_be_sent`,
`everyone_reads_at_the_smallest_window_and_double_text`, `everyone_is_capped_on_a_wide_window`.

**Live check:** several programs working at once in the throwaway project; watch rows
arrive in order; send `@2 also add a test` while #1 is in front and inspect the chip and
the row "You to #2".

**Left out:** search in the conversation; times for entries saved before this phase.

---

## P6. New session sheet

**The owner sees:** `n` or **New session** opens a sheet over the Cockpit: a quick line and
a sentence of defaults ("Starts with Claude · Sonnet, in its own copy. It asks before it
changes anything."), and **Change** for the full form: program, model, how much it asks,
own copy or project folder, and a longer brief. P1's calm-view line keeps working and uses
the choices remembered here.

There is no "starting branch" and no "copy name" control: `AgentStart` carries neither
(`code/mod.rs:340-362`: create_folder, folder, prompt, name, engine, mode, own_copy,
starting_point, feature) and the runtime picks both today. The session name field is the
existing `name`.

**Hard parts and how they are solved**

- *A program's models before it has started.* Options are reported only by a running
  engine. Keep the last list each program reported:
  `CodeState.engine_menus: BTreeMap<String, Vec<EngineOption>>`, saved by the runtime with
  the project and re-sent at start-up. With none known, only "Default" is offered, with
  "More models show after its first start".
- *Applying the choice.* `AgentStart` gains `model: Option<ModelKey>` (Sovra's helper) and
  `options: Vec<(String, String)>` (another program's option id and value), applied by the
  runtime after the engine starts and before the first request, by the path
  `SetEngineOption` uses.
- *The unusual answers.* `StartingPointNeeded`, `CopyNotPossible`, `AgentFolderMissing`, a
  busy folder and a helper that needs sign-in hand over to the existing New session page
  (`code_view/new_agent.rs`) with the words kept, as P1's calm line does.

```rust
pub struct StartDraft { pub text: String, pub name: Option<String>, pub engine: Option<String>,
    pub model: Option<String>, pub mode: PermissionMode, pub own_copy: bool }
pub fn summary_line(draft: &StartDraft, menus: &BTreeMap<String, Vec<EngineOption>>) -> String;
pub fn start(draft: &StartDraft, folder: &str) -> Result<AgentStart, &'static str>;
```

Last choices are kept in preferences as `code_start: Option<StartDefaults>`.

**Files:** core `cockpit/start.rs`, `code/mod.rs` (`AgentStart`, `engine_menus`),
`models.rs` (preference); runtime `code/agents.rs` (apply options), `code/store` (menus);
UI `cockpit/start.rs`, `cockpit/message.rs`, `cockpit.rs` (`busy.sheet_open`).

**Unit tests:** `summary_line_names_program_model_copy_and_mode`, `start_refuses_empty_words`,
`start_carries_the_model_choice_for_another_program`. Runtime:
`a_started_program_gets_its_model_before_the_first_request`, `menus_are_kept_across_a_restart`.

**Ids:** `code-cockpit-start`, `code-cockpit-start-go`, `code-cockpit-start-change`,
`code-cockpit-start-program-{id}`, `code-cockpit-start-model-{value}`,
`code-cockpit-start-mode-{mode}`, `code-cockpit-start-copy`, `code-cockpit-start-name`,
`code-cockpit-start-brief`, `code-cockpit-start-close`.

**Headless tests:** `one_line_starts_a_session_with_the_remembered_choices`,
`the_full_form_sends_program_model_and_mode`,
`a_started_session_does_not_take_the_screen_from_a_waiting_one`,
`the_sheet_scrolls_in_the_smallest_window_and_at_double_text`, `the_sheet_is_capped_on_a_wide_window`.

**Live check:** start one session of each signed-in program from the quick line with a
different model each; inspect the seat's `#n Program · Model`.

**Left out:** attaching context in the sheet; starting in another project than the one in
front; choosing the starting branch or the copy's name.

---

## P7. Phone git steps, Live panes retired, final docs

- **Phone git steps** (only if the owner says yes to open question 4): new
  `AgentOperation` variants, each refused by older computers and never sent by older
  phones: `Ship { agent, target, message }`, `MergePullRequest { project, number }`,
  `Leave { agent }`; the record of P4 gains `ship` and open pull requests with check
  counts; iOS then Android.
- **Live panes retired as a view:** the Live panes toggle (`code-show-panes`) and its
  layout code in `code_view/panes.rs` are removed only after every test that covers
  answering from a pane has a Cockpit twin; shared helpers (`waiting_change`, the follow
  rule, the waiting room) stay. The Sessions overview stays for renaming, archiving and
  sessions other programs run outside Sovra.
- **Skills:** `/cockpit` card copy revised for the whole feature; `/coding-sessions`,
  `/new-session` and `/tell-sessions` keep working and land on the Cockpit.
- **Docs:** `docs/code-tab.md` restructured so "Working in the Code workspace" starts with
  the Cockpit and every sentence about Live panes as the place to answer is removed;
  `docs/remote-control.md`, `docs/github.md`, `README.md`, `docs/roadmap.md`;
  `cargo xtask check-docs`. One `changelog.d/` file per phase PR.

**Tests:** the pane tests' Cockpit twins; `skills_that_opened_sessions_open_the_cockpit`.
**Live check:** the whole journey once with every signed-in program: start, approve,
answer, hint, save, pull request, merge, all clear; then the same decisions from the phone.
**Left out:** deleting the Sessions overview or the Git page.

---

## Decisions taken and why

- **Name.** "Cockpit" in the product, the code (`cockpit`), the ids (`code-cockpit-*`) and
  the shortcut (`/cockpit`). "Conductor" is not used.
- **Two steps to the front door.** P1 adds the Cockpit as a page; P1b, the next pull
  request, makes it what Code opens on and where every session click lands. Checked in the
  code: the first page is a field default (`code_view.rs:961`) that 97 deliveries of
  `CodeEvent::Opened` across the tests rely on, and paired phones read the conversation
  page by name. Doing both at once would hide the Cockpit's own review inside a
  two-hundred-test migration. Until P1b merges the Cockpit is one more tab; that is the
  cost, and it lasts one pull request.
- **Own front, not the open session.** Switching with `Resume` would reorder and save the
  list, start helpers and mark news read on every advance. Words that arrive from outside
  the Cockpit go to the full conversation page, so two "fronts" never compete.
- **One project.** Queue, seats and arrivals are of the project in front. Waiting sessions
  of other projects show as one chip; sessions run outside Sovra as one line.
- **Waiting order.** Requests, then stuck, then failing checks, then finished work; inside
  each, the longest wait first, then the session number (the mockup's `queue()`). Seats
  never move: they stay in number order.
- **Waiting time** is shown only when the state was entered in this run. It is the
  session's wait: after one of two requests is answered the pill keeps the earlier time.
- **The hold is 5 seconds and covers decisions**: Allow once, Always allow, Deny, an
  answer, "instead" words, Carry on, Save changes. A second decision or **Send now** sends
  the held one; leaving the Cockpit or switching project sends it; it is sent when due
  even if another tab is in front. **Typed messages are sent at once** through the
  existing `submit_as`, because that one function also runs slash commands, `/goal`,
  `!command`, attachment and model-key checks and clears the draft; holding a message
  means splitting it in two, which is open question 1. Stop, Leave it for now and Bring
  into project (which has its own confirmation) are not held.
- **A hold whose request disappears is dropped, not sent** (answered from a phone, turn
  ended, session archived), and the banner says so.
- **Quitting inside a hold sends nothing.** The request is still waiting at the next
  start. Sending on quit would run a command the owner can no longer cancel; not sending
  costs one more press.
- **Advancing.** Only an act on the waiting session in front advances. A message to a
  working, idle or other session never moves the screen. Previous, Next, Skip and seat
  clicks never mark anything read; only **Leave it for now** does.
- **Never stealing the screen.** The front changes only by the owner's own act, or when
  nothing is in front (all clear, or All sessions) and the owner is not typing and no menu
  or sheet is open; then the 700 ms guard is armed. Otherwise a one-line arrival notice.
  If the item in front stops needing the owner by itself, it stays and its card says what
  it is doing.
- **After a typed send the keyboard stays in the box**, as in the mockup (html:1178). The
  card takes the keyboard only after a decision made on the card.
- **Key guard.** Decision keys and buttons do nothing for 700 ms after an advance and
  400 ms after a pick; the actions row is visibly dim for that time.
- **Letters as shortcuts.** The repository's rule is "a chord, not a letter" because a
  letter must never be taken out of a message. Letters are bound only on the decision
  card's own group, no text box is inside that group, and each handler checks that the
  group itself has the keyboard. Enter is not a Cockpit shortcut.
- **Labels.** Count "Ready", pill "Ready to review", card label "Finished", as the mockup.
  "Allow once", "Always allow", "Tell it what to do instead", "Deny" on the Cockpit in P1
  and everywhere in P1b.
- **Always allow is always offered**, as today. "Allow all edits" is not on the card.
- **No "Try once more".** The runtime has nothing to retry for a turn that ended in an
  error; the owner gives a hint instead.
- **A program that cannot ask structured questions** ends its turn with the question as
  text; the Cockpit shows it as "Ready to review" with its words on the card and the box
  ready. Nothing is parsed out of prose into buttons.
- **"Tell it what to do instead" for another program** is Decline, then the words as a
  message, because the program only receives a plain reject today.
- **Goal when there is none.** The session's own goal, else the goal it shares, else its
  first request, else "No goal yet. Give it something to do."
- **"You last said"** is a new board field, because tails drop old entries. Messages from
  other agents are skipped. When the owner has only said the goal, the line shows the
  last step, as the mockup does.
- **Files edited in P1** come from what the board already knows (the session's changed
  files and the waiting step's counts); P2 adds git counts. Reasons are facts.
- **The rail docks from Expanded (840)**, so it is beside the card in a 1280 window with
  the sidebar open.
- **The conversation is the session's live tail**, folded: one row per message, one row
  per run of steps, never console output. The full conversation is one click away.
- **Sessions other programs run outside Sovra** (the board's `terminal` list) are not
  seats; the title row names them when one needs input.
- **Merging** uses `MergeMethod::Merge` and needs the owner's click each time.
- **Phase order** differs from the first brief: the front door straight after P1; git
  before "Everyone", because the owner asked for seamless git and "Everyone" is the
  heaviest plumbing for the least visible gain; the phone's decisions before "Everyone"
  too, because they need nothing new from the computer.

## Settled in review of T10 to T12

These fill gaps the tasks above left open. Later tasks build on them.

- **Which controls the moment after the screen moved covers.** Every control of the
  card: the actions row, the lettered choices, the not-simple question card, Stop, Skip
  for now and the three buttons that ask for words. All ask `cockpit_too_soon`, which
  drops the press and says so through `code-cockpit-said`; all are dimmed from the one
  value `cockpit_arming` returns. The dim grows solid in steps over the moment
  (`Cockpit::arming`), and changes once for reduced motion. It is stepped by a timer,
  not a GPUI animation, as `design/moments.rs` asks.
- **Until T16 draws the message box**, `cockpit_to_box` opens the session's full
  conversation (`instead_from_card` for Instead, `open_agent` for an own answer and a
  hint) instead of focusing a box that is on no page. T16 changes that one function
  back to setting `BoxMode` and focusing its box, and tightens
  `tell_it_what_to_do_instead_sends_nothing_until_words_are_sent` and
  `stuck_offers_a_hint_and_no_retry`. **Until T14 draws the hold line**, the Sending
  card says "Press Esc to cancel"; T14 may return it to "Cancel above".
- **Bring into project** sends `Seen` itself and then feeds `Input::Done` with no
  commands: the board leaves the session Finished, which would bring it back after
  `SETTLE_MS`. The bring-in question is closed whenever its session is not in front.
- **Save changes** reads `cockpit::save` (`Save::Ready`, `Nothing`, `Clashing`,
  `Checking`, `NoCheckpoints`); the button says `why_not`, the card shows `caption`
  for clashing changes, and `cockpit::trouble` is the line for `SessionGit.error`
  (`code-cockpit-save-failed`), said once when it appears.
- **What it said** is read in the same room as the request (`cockpit_room`). The board
  keeps only the start of a reply (`AgentCard::said_is_cut`); the card then says so.
- **The request room** is the Cockpit's own, not `waiting_step`: that one draws a
  `CodeCall` of the open conversation's transcript and sizes itself by that page, and
  the Cockpit's front is known by its board card alone. They share `scroll_by`,
  `more_below`, `MORE` and `waiting_change`.
- **A goal longer than one line** is whole under the pointer and with **More** open.
- **More** is an inline row under the band, not a menu; nothing is in front when
  `busy.sheet_open` matters, so it does not count as a sheet.

## Settled in review of T13 to T15

- **The view is split further.** `cockpit.rs` keeps the state, the feed and the
  ticker; `cockpit/shown.rs` reads what one frame draws (`Shown`, `Front`,
  `cockpit_shown`); `cockpit/page.rs` places the bands (`cockpit_page`) and brings a
  new held answer's line into view.
- **Where the lines stand.** Docked: card, then the lines, then the conversation.
  Not docked: card, the lines, the rail, the conversation, so **Cancel** is never
  under a list of files. When an answer begins to be held the page scrolls once so
  its line is on screen (its end, where the buttons are, if it is taller than the
  room); after that the page is the reader's.
- **The hold line is said from what waits now.** "has another request" only while
  the decided session is still in `Cockpit::queue`; "Nothing else needs you" only
  when that queue is empty; above All sessions with something waiting it says
  "Showing all sessions."
- **`busy.sheet_open` is the bring-in confirmation alone.** **More** is an inline
  row and **Saves as** a field on the card; both are put away the frame their
  session leaves the front, and `sheet_open` is read only when nothing is in front.
  Counting them would turn a session that disappears while **More** is open into an
  arrival line over an empty screen.
- **The sent line stays** until it is dismissed or the person moves to another
  session. The mockup puts it away after 9 seconds; a line that carries the only way
  back (**Back to #1**) must not vanish under a slow reader, and a line that leaves by
  itself would move the page under the pointer.
- **Sent words.** "Sent: Allow once for #1 Claude." for a held answer and the bare
  label for something done at once ("Left #2 Codex for now."), not the plan's "Sent to
  #1 Claude": the line says what was sent, not only to whom.
- **One sentence for an own copy.** `cockpit::files::COPY_WAITS` is the Sessions
  page's sentence and is used by both; it is said when
  `AgentCard::waits_to_be_brought_in()`. A copy still at work says `COPY_AT_WORK`, one
  with nothing to bring in `COPY_IN`. `copy_note` itself is not reused on the rail:
  it carries buttons, and nothing on the rail is pressed.
- **A saved conversation that cannot be read** shows "Sovra could not load this
  conversation.", the reason, **Try again** (`CodeCommand::Peek` again; the reducer
  takes the answer to a re-ask after a failure and counts answers in
  `LiveTail::peeks`, so the page knows the answer is in even when it is the same
  failure) and **Open full conversation**.
- **A clipped entry's line is a button** that opens the full conversation.
- **Drift from the mockup kept for P2:** the rail's heading shows the count of files
  only (the mockup adds `+a −d` totals) and **Changes** is always shown (the mockup
  hides it with no files). P1 has counts only on the pending rows.
- **Pending for T18:** in Compact and Medium the rail is an always-open block capped
  at six files (`rail::INLINE_FILES`), not yet the one line that opens in place.
- **Pending for T16:** the no-sessions line goes back to "Say what you want done
  below."; the page test for typing on a clear screen (above); `cockpit_typing`
  counts the calm box.

## Settled in review of T16 to T19

- **The calm line starts a session without touching the New session form.**
  `start_from_words` sets the form's request, name, goal and choices aside, starts
  with fresh defaults (empty name, no goal) and puts the form back
  (`new_agent::Outside`, `StartedAgent::outside`). It hands over to the form only
  when the form holds no request; otherwise the words stay in the line and the
  reason is said under it (`code-cockpit-start-problem`). The plan's "copies the
  words into `self.new_agent.prompt`" would overwrite a request left in the form.
- **Cancel gives the words back as the answer they were** (`View::held_mode`): the
  box is "Instead of this step" or "Your answer" again, with the cursor after them.
- **Who put the keyboard in the calm line** (`LineKeyboard`): when the Cockpit did
  (`Effect::FocusBox` with nothing in front) and nothing was typed, the line does
  not count as typing, so the next request still takes the clear screen. The line
  counts as typing only while it is on screen; behind a session its words are the
  chip **Draft kept for a new session** (`code-cockpit-kept-new-session`).
- **Send and Start are disabled while their box is empty**, with the reason as
  tooltip and in the accessible name, as **Save changes** does.
- **`self.notice` is drawn under the Cockpit's box** (`code-cockpit-notice`); Code's
  strip above the page leaves it out on the Cockpit and still shows load errors.
- **Key hints are built from what is in front** (`keys::hints`): none for a question
  with several parts.
- **A low room** draws the conversation as tall as its rows, with no scroll of its
  own. **Prose** rows are capped at `chat.column_width`.
- **Phone tests.** `a_phone_open_leaves_the_cockpit_for_the_conversation` is also an
  integration test at every size (`tests/styling/code_cockpit_phone.rs`, with
  `a_phone_open_waits_while_words_are_typed`). The held-answer twin stays in the
  crate (`cockpit/start_tests.rs`): holding an answer needs the reducer's clock.
- **One changelog file**, `changelog.d/code-cockpit.md`.

## Open questions for the owner

1. **Should a typed message also wait 5 seconds?** The mockup holds every message with
   Cancel. This plan sends typed messages at once and holds only decisions. Holding
   messages too costs one extra task (splitting `submit_as` into "work out what this is"
   and "send it") and means every note you type sits for 5 seconds before the program
   sees it.
2. **The project Terminal tab.** It stays in Code's top bar (it is your own terminal in
   the project, not how programs run). Say if it should move under Manage sessions once
   the Cockpit is the way in.
3. **Always allow from the phone.** The mockup's phone shows it; today a phone may only
   allow once or refuse. Keeping today's limit is the plan unless you say otherwise.
4. **Saving, pushing and merging from the phone** (P7). If those should stay at the
   computer, the phone shows them as "Do this on your computer".
5. **Signing a program in.** A tool with no sign-in of its own over the protocol is
   signed in by running its own sign-in command in Code's terminal. That is the one
   terminal screen left. The alternative is to open that command in the system's Terminal
   app from a Sovra button, so nothing terminal-like appears inside Sovra.
6. **A real reason per file.** Sovra can say facts ("New file", "Edited in 3 steps", "The
   command names it"). A sentence of why needs the helper to write it, which the plan
   rules out (no model-written summaries). Say if you want that rule relaxed for the rail.
7. **Pull requests without a connected GitHub account.** The plan uses Sovra's GitHub
   connection for pull requests and merging, and the computer's git credentials for
   pushing. If you would rather Sovra use the `gh` program already signed in on the
   computer, P3's task 3 changes and the Connections step disappears.

## Owner defaults and live testing (added 1 January 2027)

Open questions are settled by these defaults until the owner says otherwise:
typed messages are sent at once (only decisions are held); the Terminal tab stays;
phone limits stay as today until the phone phase; per-file reasons are facts only;
pull requests use Sovra's GitHub connection.

Live checks use two projects:

- **The SovraHarness repository itself** (`/Users/shaunbarney/Developer/SovraHarnessRust`),
  because it has dozens of worktrees, branches and sessions. It is a live repository:
  look only. Check that the presence bar, places, states, files and counts match what
  is really open. Start no session that edits there; no save, bring-in, merge, push,
  or removal of a branch or worktree; never touch another agent's worktree.
- **A throwaway repository** for everything that changes state: approvals that run
  commands, Save changes, Bring into project, and later push and pull requests.
