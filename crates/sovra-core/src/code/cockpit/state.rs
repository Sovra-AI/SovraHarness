//! Which item is in front, and what becomes of a decision.
//!
//! [`Cockpit::step`] is the whole of the Cockpit's behaviour: it takes what the
//! person did or what changed, the project's cards and the time, and says what to
//! send and where the keyboard goes. It never sends anything itself and reads no
//! clock, so every rule is a unit test.
//!
//! The rules that matter most:
//!
//! - A decision is held for [`HOLD_MS`] before it is sent, and can be cancelled.
//!   The screen already shows the next item that waits.
//! - The item in front changes only by the person's own act, or when nothing is
//!   in front and they are not in the middle of something. A new request is
//!   otherwise one line ([`Arrival`]).
//! - After the screen moved, decisions are ignored for a moment
//!   ([`Cockpit::armed`]), so a key meant for the item before answers nothing.
//! - Nothing is sent for a request that is gone, and nothing twice.
//! - Words typed for a decision are never lost: whenever it is not sent, they go
//!   back to the box ([`Effect::RestoreDraft`]) with a line that says why.

use std::collections::BTreeSet;

use super::bands::who;
use super::{ARM_MS, ARM_SHOWN_MS, HOLD_MS, Item, Need, SETTLE_MS, Skip, Waiting};
use crate::Timestamp;
use crate::code::CodeCommand;
use crate::code::board::{AgentAsk, AgentCard, AgentState};

const MS_PER_SECOND: i64 = 1_000;

/// Where the person acted: who keeps the keyboard afterwards.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    /// A button or key of the decision card.
    Card,
    /// The message box.
    Box,
}

/// A decision that waits to be sent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hold {
    pub session_id: String,
    /// Sent in order when the hold ends.
    pub commands: Vec<CodeCommand>,
    /// The request it answers, when it answers one.
    pub call_id: Option<String>,
    /// "Allow once for #1 Claude".
    pub label: String,
    pub due: Timestamp,
    /// Where **Cancel** returns to: the session that was decided.
    pub back: Item,
    /// Words to put back in the box on **Cancel**.
    pub draft: Option<String>,
    pub origin: Origin,
    /// The decision answers no request, so the session stays where it is
    /// (**Save changes**).
    pub stay: bool,
    /// How the session stood when this was decided. A decision that answers no
    /// one request (**Carry on**) answers this, and is not sent once it changed.
    pub was: AgentState,
    /// The session was interrupted when this was decided.
    pub interrupted: bool,
}

/// Something dealt with here that the board does not show yet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Answered {
    pub session_id: String,
    pub call_id: Option<String>,
    /// How the session stood when it was dealt with.
    pub was: AgentState,
    pub at: Timestamp,
}

/// A new item that waits while another is in front: one line, never the screen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Arrival {
    pub item: Item,
    /// "#3 Grok needs you."
    pub words: String,
}

/// What the person is in the middle of. Any of these keeps a new request from
/// taking a clear screen.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Busy {
    /// A message box has words or the keyboard.
    pub typing: bool,
    /// They scrolled away from the end of what they read.
    pub reading: bool,
    /// A menu, a confirmation or a sheet is open.
    pub sheet_open: bool,
}

impl Busy {
    fn any(self) -> bool {
        self.typing || self.reading || self.sheet_open
    }
}

/// The Cockpit's own state. Start from [`Cockpit::default`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Cockpit {
    /// The item in front; `None` is the calm view.
    pub front: Option<Item>,
    pub hold: Option<Hold>,
    /// The last thing done and where "Back to #n" goes.
    pub sent: Option<(String, Item)>,
    /// One line for the banner, e.g. why a held decision was not sent.
    pub note: Option<String>,
    pub arrival: Option<Arrival>,
    /// From when decisions count again ([`Self::armed`]).
    pub armed_at: Timestamp,
    /// Dealt with here, not yet shown by the board.
    answered: Vec<Answered>,
    /// The items that waited when the board was last looked at, to spot new ones.
    known: BTreeSet<Item>,
    /// `sent` was held first and then sent, and is not something done at once:
    /// the line about it says "Sent:", so a held answer is known to have gone.
    released: bool,
}

/// What the person did, or what happened.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Input {
    /// A seat, a count, a calm row; `None` is **All sessions**.
    Show(Option<Item>),
    /// Next or previous among what waits, going round.
    Step {
        forward: bool,
    },
    /// The first that needs the person.
    Head,
    /// A decision to hold, then send.
    Decide {
        session_id: String,
        call_id: Option<String>,
        commands: Vec<CodeCommand>,
        label: String,
        draft: Option<String>,
        origin: Origin,
        stay: bool,
    },
    /// Something done at once, with nothing to hold. `commands` is what is still
    /// to send: empty when the page already sent it. The guard of
    /// [`Cockpit::armed`] covers only what is sent from here, so a page that
    /// sends by itself checks it before it does.
    Done {
        session_id: String,
        call_id: Option<String>,
        label: String,
        commands: Vec<CodeCommand>,
        origin: Origin,
    },
    /// End the hold now.
    SendNow,
    /// Cancel the hold, or go back to the item of the last thing done.
    Cancel,
    /// Time passed.
    Tick,
    /// The board changed.
    Changed,
    ShowArrival,
    DismissArrival,
    /// The Cockpit page or the project is going away.
    Leave,
}

/// What the page is to do. The reducer sends nothing itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Effect {
    Send(CodeCommand),
    FocusCard,
    FocusBox,
    RestoreDraft {
        session_id: String,
        text: String,
    },
    /// For the screen reader's live region.
    Say(String),
}

/// Where the screen went after something was dealt with.
enum Moved {
    /// The session has another request: the same session, a new card.
    Again(String),
    Next(String),
    Clear,
}

impl Moved {
    fn words(&self) -> String {
        match self {
            Self::Again(name) => format!("{name} has another request."),
            Self::Next(name) => format!("Now showing {name}."),
            Self::Clear => "Nothing else needs you.".to_owned(),
        }
    }
}

impl Cockpit {
    /// Takes one input. `cards` are the sessions of the project in front, `busy`
    /// what the person is in the middle of, `now` the time.
    pub fn step(
        &mut self,
        input: Input,
        cards: &[&AgentCard],
        busy: Busy,
        now: Timestamp,
    ) -> Vec<Effect> {
        let mut effects = Vec::new();
        // Whatever happens, what was dealt with long ago counts as waiting again
        // if the board still shows it so.
        self.answered
            .retain(|answered| now.millis().saturating_sub(answered.at.millis()) < SETTLE_MS);
        match input {
            Input::Show(item) => {
                let moved = self.show(item, cards, now);
                effects.extend(moved.map(Effect::Say));
            }
            Input::Step { forward } => {
                let moved = self.walk(forward, cards, now);
                effects.extend(moved.map(Effect::Say));
            }
            Input::Head => {
                let waits = self.queue(cards);
                // They asked for what waits: all of it is known to them now.
                self.known = waits.iter().map(|waiting| waiting.item.clone()).collect();
                let first = waits.into_iter().next().map(|first| first.item);
                let moved = self.show(first, cards, now);
                effects.extend(moved.map(Effect::Say));
            }
            Input::Decide {
                session_id,
                call_id,
                commands,
                label,
                draft,
                origin,
                stay,
            } => {
                let hold = Hold {
                    back: Item::Session(session_id.clone()),
                    due: Timestamp(now.millis().saturating_add(HOLD_MS)),
                    session_id,
                    commands,
                    call_id,
                    label,
                    draft,
                    origin,
                    stay,
                    // Set from the session's card once it is found.
                    was: AgentState::default(),
                    interrupted: false,
                };
                self.decide(hold, cards, now, &mut effects);
            }
            Input::Done {
                session_id,
                call_id,
                label,
                commands,
                origin,
            } => {
                let answered = Answered {
                    session_id,
                    call_id,
                    was: AgentState::default(),
                    at: now,
                };
                self.done(answered, &label, commands, origin, cards, &mut effects);
            }
            Input::SendNow | Input::Leave => self.release(cards, now, &mut effects),
            Input::Cancel => self.cancel(cards, now, &mut effects),
            Input::Tick => {
                if self.hold.as_ref().is_some_and(|hold| hold.due <= now) {
                    self.release(cards, now, &mut effects);
                }
                // Time alone brings back what was dealt with and never changed.
                self.notice(cards, busy, now, &mut effects);
            }
            Input::Changed => self.notice(cards, busy, now, &mut effects),
            Input::ShowArrival => {
                if let Some(arrival) = self.arrival.take() {
                    let moved = self.show(Some(arrival.item), cards, now);
                    // The line they pressed is gone: the keyboard goes to what
                    // it brought.
                    effects.push(Effect::FocusCard);
                    effects.extend(moved.map(Effect::Say));
                }
            }
            Input::DismissArrival => self.arrival = None,
        }
        // What was just held or dealt with does not wait any more. Should it wait
        // again later, it is new again.
        let waits = self.queue(cards);
        self.known
            .retain(|item| waits.iter().any(|waiting| waiting.item == *item));
        effects
    }

    /// What waits, without what is held or was dealt with here.
    #[must_use]
    pub fn queue(&self, cards: &[&AgentCard]) -> Vec<Waiting> {
        let held = self
            .hold
            .iter()
            // A hold that stays answers nothing, so its session still waits.
            .filter(|hold| !hold.stay)
            .map(|hold| Skip {
                session_id: hold.session_id.clone(),
                call_id: hold.call_id.clone(),
            });
        let skip: Vec<Skip> = held.chain(self.dealt_with(cards)).collect();
        super::queue(cards, &skip)
    }

    /// What was dealt with here and sent, while the board does not show it yet.
    /// The decision card leaves these out as the queue does, so a request that
    /// was just answered is not offered again.
    #[must_use]
    pub fn dealt_with(&self, cards: &[&AgentCard]) -> Vec<Skip> {
        self.answered
            .iter()
            // Only while the board still shows what was dealt with: a session
            // that asks anew is never kept back.
            .filter(|answered| stands(answered, cards))
            .map(|answered| Skip {
                session_id: answered.session_id.clone(),
                call_id: answered.call_id.clone(),
            })
            .collect()
    }

    /// Whether decisions count: not in the moment after the screen moved.
    #[must_use]
    pub fn armed(&self, now: Timestamp) -> bool {
        now >= self.armed_at
    }

    /// How much of the moment in which decisions do not count is still to come,
    /// in hundredths of [`ARM_MS`]: 100 as the screen moves, `None` once they
    /// count. The card's answers grow solid by it.
    #[must_use]
    pub fn arming(&self, now: Timestamp) -> Option<u8> {
        let left = self.armed_at.millis().saturating_sub(now.millis());
        if left <= 0 {
            return None;
        }
        let share = left.min(ARM_MS).saturating_mul(100) / ARM_MS;
        Some(u8::try_from(share).unwrap_or(100))
    }

    /// Whole seconds until the hold is sent, rounded up: "sends in 5 s".
    #[must_use]
    pub fn seconds_left(&self, now: Timestamp) -> Option<u8> {
        let hold = self.hold.as_ref()?;
        let left = hold.due.millis().saturating_sub(now.millis()).max(0);
        let seconds = left.saturating_add(MS_PER_SECOND - 1) / MS_PER_SECOND;
        Some(u8::try_from(seconds).unwrap_or(u8::MAX))
    }

    /// The last thing done, as its line says it: "Sent: Allow once for #1
    /// Claude." for an answer that was held, "Left #1 Claude for now." for
    /// something done at once.
    #[must_use]
    pub fn sent_words(&self) -> Option<String> {
        let (label, _) = self.sent.as_ref()?;
        Some(if self.released {
            format!("Sent: {label}.")
        } else {
            format!("{label}.")
        })
    }

    /// Puts the line about the last thing done away, with its way back.
    pub fn dismiss_sent(&mut self) {
        self.sent = None;
    }

    /// Puts away the line that says why something was not sent.
    pub fn dismiss_note(&mut self) {
        self.note = None;
    }

    /// Whether time matters now: a hold waits to be sent, or something dealt
    /// with here waits for the board. The page feeds [`Input::Tick`] while so.
    #[must_use]
    pub fn ticking(&self) -> bool {
        self.hold.is_some() || !self.answered.is_empty()
    }

    /// Puts `item` in front. Gives the words for the screen reader when that
    /// changed what is in front.
    fn show(&mut self, item: Option<Item>, cards: &[&AgentCard], now: Timestamp) -> Option<String> {
        let name = match &item {
            Some(Item::Session(id)) => Some(who(find(cards, id)?, None)),
            None => None,
        };
        let moved = self.front != item;
        self.front = item;
        self.note = None;
        self.arm(now, ARM_SHOWN_MS);
        self.forget_arrival_in_front();
        moved.then(|| {
            name.map_or_else(
                || "Showing all sessions.".to_owned(),
                |name| format!("Now showing {name}."),
            )
        })
    }

    fn walk(&mut self, forward: bool, cards: &[&AgentCard], now: Timestamp) -> Option<String> {
        let waits = self.queue(cards);
        if waits.is_empty() {
            return None;
        }
        let at = self
            .front
            .as_ref()
            .and_then(|front| waits.iter().position(|waiting| waiting.item == *front));
        let next = match at {
            None => 0,
            Some(at) if forward => (at + 1) % waits.len(),
            Some(at) => (at + waits.len() - 1) % waits.len(),
        };
        self.show(
            waits.get(next).map(|waiting| waiting.item.clone()),
            cards,
            now,
        )
    }

    fn decide(
        &mut self,
        mut hold: Hold,
        cards: &[&AgentCard],
        now: Timestamp,
        effects: &mut Vec<Effect>,
    ) {
        // A key pressed for the item before must not answer this one.
        if hold.origin == Origin::Card && !self.armed(now) {
            self.unsent(hold, None, effects);
            return;
        }
        let Some(card) = find(cards, &hold.session_id) else {
            let words = gone_words(&hold.label);
            self.unsent(hold, Some(words), effects);
            return;
        };
        // They decided on something that was answered while they did: it is
        // said, and what they typed goes back to them.
        if hold
            .call_id
            .as_deref()
            .is_some_and(|call_id| !asks(card, call_id))
        {
            self.unsent(hold, Some(answered_words(card)), effects);
            return;
        }
        // The same thing decided twice is decided once. What answers no one
        // request is the same thing only when it would send the same.
        let held_already = self.hold.as_ref().is_some_and(|held| {
            held.session_id == hold.session_id
                && held.call_id == hold.call_id
                && (hold.call_id.is_some() || held.commands == hold.commands)
        });
        let sent_already = self.answered.iter().any(|answered| {
            answered.session_id == hold.session_id
                && answered.call_id == hold.call_id
                // A session dealt with whole is not dealt with again while the
                // board still shows it so. Saving answers nothing, so it may.
                && (hold.call_id.is_some() || (!hold.stay && stands(answered, cards)))
        });
        if held_already || sent_already {
            // A second press says nothing. Words typed for it are not lost.
            let why = hold.draft.is_some().then(|| {
                if held_already {
                    format!(
                        "{} already has an answer waiting to be sent.",
                        who(card, None)
                    )
                } else {
                    answered_words(card)
                }
            });
            self.unsent(hold, why, effects);
            return;
        }
        hold.was = card.state;
        hold.interrupted = card.unfinished.is_some();
        self.note = None;
        // The same step decided again before it went out (**Save changes** with
        // another message) takes the place of the one before: sending both
        // would do the first against their wish.
        let replaces = self.hold.as_ref().is_some_and(|held| {
            held.stay
                && hold.stay
                && held.session_id == hold.session_id
                && same_kind(&held.commands, &hold.commands)
        });
        if replaces {
            self.hold = None;
        }
        // One decision is held at a time: the one before is as good as sent.
        self.release(cards, now, effects);
        let in_front = self.front.as_ref() == Some(&hold.back);
        let (label, origin, stay) = (hold.label.clone(), hold.origin, hold.stay);
        let session_id = hold.session_id.clone();
        self.hold = Some(hold);
        effects.push(focus(origin));
        let moved = (in_front && !stay).then(|| self.advance(&session_id, cards, now));
        let seconds = HOLD_MS / MS_PER_SECOND;
        effects.push(Effect::Say(said(
            &format!("{label}, sends in {seconds} seconds."),
            moved.as_ref(),
        )));
    }

    fn done(
        &mut self,
        mut answered: Answered,
        label: &str,
        commands: Vec<CodeCommand>,
        origin: Origin,
        cards: &[&AgentCard],
        effects: &mut Vec<Effect>,
    ) {
        let now = answered.at;
        // The same guard as a decision, for what is still to be sent from here.
        if origin == Origin::Card && !commands.is_empty() && !self.armed(now) {
            return;
        }
        let Some(card) = find(cards, &answered.session_id) else {
            return;
        };
        if let Some(call_id) = answered.call_id.as_deref() {
            if !asks(card, call_id) {
                // Nothing is sent for a request that is gone. Where the page
                // already sent it, there is nothing to take back or to say.
                if !commands.is_empty() {
                    let words = answered_words(card);
                    self.note = Some(words.clone());
                    effects.push(Effect::Say(words));
                }
                return;
            }
            let same = |session_id: &str, other: Option<&str>| {
                session_id == answered.session_id && other == Some(call_id)
            };
            let twice = self
                .hold
                .as_ref()
                .is_some_and(|held| same(&held.session_id, held.call_id.as_deref()))
                || self
                    .answered
                    .iter()
                    .any(|other| same(&other.session_id, other.call_id.as_deref()));
            if twice {
                return;
            }
        }
        answered.was = card.state;
        let item = Item::Session(answered.session_id.clone());
        let waited = self.queue(cards).iter().any(|waiting| waiting.item == item);
        effects.extend(commands.into_iter().map(Effect::Send));
        self.note = None;
        self.sent = Some((label.to_owned(), item.clone()));
        self.released = false;
        effects.push(focus(origin));
        // A message beside a request that still waits answers nothing: the
        // request stays in front until it is answered itself.
        let beside_a_request =
            origin == Origin::Box && answered.call_id.is_none() && !card.asks.is_empty();
        let mut moved = None;
        if !beside_a_request {
            self.answered.retain(|other| {
                other.session_id != answered.session_id || other.call_id != answered.call_id
            });
            let session_id = answered.session_id.clone();
            self.answered.push(answered);
            if waited && self.front.as_ref() == Some(&item) {
                moved = Some(self.advance(&session_id, cards, now));
            }
        }
        effects.push(Effect::Say(said(&format!("{label}."), moved.as_ref())));
    }

    /// After the session in front was dealt with: it stays when it has another
    /// request, else the first that waits comes in front, else nothing.
    fn advance(&mut self, session_id: &str, cards: &[&AgentCard], now: Timestamp) -> Moved {
        let waits = self.queue(cards);
        let name = |item: &Item| {
            let Item::Session(id) = item;
            find(cards, id).map_or_else(String::new, |card| who(card, None))
        };
        // Also when the session stays: its card now shows another request.
        self.arm(now, ARM_MS);
        let item = Item::Session(session_id.to_owned());
        if waits.iter().any(|waiting| waiting.item == item) {
            return Moved::Again(name(&item));
        }
        self.front = waits.first().map(|waiting| waiting.item.clone());
        self.forget_arrival_in_front();
        self.front
            .as_ref()
            .map_or(Moved::Clear, |front| Moved::Next(name(front)))
    }

    /// Ends the hold: sends it, unless what it answers is gone.
    fn release(&mut self, cards: &[&AgentCard], now: Timestamp, effects: &mut Vec<Effect>) {
        if self.drop_stale_hold(cards, effects) {
            return;
        }
        let Some(hold) = self.hold.take() else {
            return;
        };
        if !hold.stay {
            let was = find(cards, &hold.session_id).map_or_else(AgentState::default, |c| c.state);
            self.answered.push(Answered {
                session_id: hold.session_id.clone(),
                call_id: hold.call_id.clone(),
                was,
                at: now,
            });
        }
        effects.extend(hold.commands.into_iter().map(Effect::Send));
        effects.push(Effect::Say(format!("Sent: {}.", hold.label)));
        self.sent = Some((hold.label, hold.back));
        self.released = true;
    }

    /// Drops a hold whose session is gone, or that answers what no longer
    /// waits, without sending it, and says so. Sending it would answer something
    /// the person never saw.
    fn drop_stale_hold(&mut self, cards: &[&AgentCard], effects: &mut Vec<Effect>) -> bool {
        let Some(words) = self.hold.as_ref().and_then(|hold| stale(hold, cards)) else {
            return false;
        };
        if let Some(hold) = self.hold.take() {
            self.unsent(hold, Some(words), effects);
        }
        true
    }

    /// A decision that is not sent and not held. Words typed for it go back to
    /// the box, and `why` is said and kept as the banner's line.
    fn unsent(&mut self, hold: Hold, why: Option<String>, effects: &mut Vec<Effect>) {
        if let Some(text) = hold.draft {
            effects.push(Effect::RestoreDraft {
                session_id: hold.session_id,
                text,
            });
            effects.push(focus(hold.origin));
        }
        if let Some(words) = why {
            self.note = Some(words.clone());
            effects.push(Effect::Say(words));
        }
    }

    fn cancel(&mut self, cards: &[&AgentCard], now: Timestamp, effects: &mut Vec<Effect>) {
        if let Some(hold) = self.hold.take() {
            let Item::Session(id) = &hold.back;
            let mut moved = None;
            if find(cards, id).is_some() {
                // It waits again, and the person knows: it is no arrival.
                self.known.insert(hold.back.clone());
                moved = self.show(Some(hold.back), cards, now);
            }
            if let Some(text) = hold.draft {
                effects.push(Effect::RestoreDraft {
                    session_id: hold.session_id,
                    text,
                });
            }
            effects.push(focus(hold.origin));
            let cancelled = "Cancelled. Nothing was sent.";
            effects.push(Effect::Say(moved.map_or_else(
                || cancelled.to_owned(),
                |moved| format!("{cancelled} {moved}"),
            )));
        } else if let Some((label, item)) = self.sent.take() {
            let Item::Session(id) = &item;
            if find(cards, id).is_none() {
                // "Back to #n" for a session that was archived meanwhile.
                let words = format!("{label}: that session is gone.");
                self.note = Some(words.clone());
                effects.push(Effect::Say(words));
                return;
            }
            let moved = self.show(Some(item), cards, now);
            // The line they pressed is gone: the keyboard goes to the card.
            effects.push(Effect::FocusCard);
            effects.extend(moved.map(Effect::Say));
        }
    }

    /// Looks at the board: what was held or dealt with and is gone, whether the
    /// item in front still exists, and what is new among what waits.
    fn notice(
        &mut self,
        cards: &[&AgentCard],
        busy: Busy,
        now: Timestamp,
        effects: &mut Vec<Effect>,
    ) {
        self.drop_stale_hold(cards, effects);
        self.answered.retain(|answered| stands(answered, cards));
        let cleared = matches!(&self.front, Some(Item::Session(id)) if find(cards, id).is_none());
        if cleared {
            self.front = None;
        }
        // "Back to #n" has nowhere to go once its session is gone.
        if matches!(&self.sent, Some((_, Item::Session(id))) if find(cards, id).is_none()) {
            self.sent = None;
        }
        let waits = self.queue(cards);
        let new: Vec<&Waiting> = waits
            .iter()
            .filter(|waiting| !self.known.contains(&waiting.item))
            .collect();
        self.known = waits.iter().map(|waiting| waiting.item.clone()).collect();
        if self
            .arrival
            .as_ref()
            .is_some_and(|arrival| !self.known.contains(&arrival.item))
        {
            self.arrival = None;
        }
        let Some(front) = &self.front else {
            let Some(first) = waits.first() else {
                return;
            };
            if new.is_empty() && !cleared {
                // All sessions, by their own choice: it is theirs until something new.
                return;
            }
            if busy.any() {
                self.arrive(
                    new.first().copied().unwrap_or(first),
                    &waits,
                    cards,
                    effects,
                );
                return;
            }
            self.front = Some(first.item.clone());
            self.arm(now, ARM_MS);
            self.forget_arrival_in_front();
            effects.push(Effect::FocusCard);
            effects.push(Effect::Say(format!(
                "{} Now showing it.",
                arrival_words(first, cards)
            )));
            // The longest wait took the screen; what else is new is one line.
            if let Some(other) = new.iter().find(|waiting| waiting.item != first.item) {
                self.arrive(other, &waits, cards, effects);
            }
            return;
        };
        // Something is in front: it is never replaced, whatever arrives.
        if let Some(arrived) = new.iter().find(|waiting| waiting.item != *front) {
            self.arrive(arrived, &waits, cards, effects);
        }
    }

    /// Notes `arrived` as the one line that says something new waits, unless the
    /// line already names something that is further ahead in the queue.
    fn arrive(
        &mut self,
        arrived: &Waiting,
        waits: &[Waiting],
        cards: &[&AgentCard],
        effects: &mut Vec<Effect>,
    ) {
        let place = |item: &Item| waits.iter().position(|waiting| waiting.item == *item);
        let ahead = self
            .arrival
            .as_ref()
            .and_then(|arrival| place(&arrival.item))
            .zip(place(&arrived.item))
            .is_some_and(|(named, new)| named <= new);
        if ahead {
            return;
        }
        let words = arrival_words(arrived, cards);
        effects.push(Effect::Say(words.clone()));
        self.arrival = Some(Arrival {
            item: arrived.item.clone(),
            words,
        });
    }

    fn arm(&mut self, now: Timestamp, for_ms: i64) {
        self.armed_at = Timestamp(now.millis().saturating_add(for_ms));
    }

    fn forget_arrival_in_front(&mut self) {
        if self
            .arrival
            .as_ref()
            .is_some_and(|arrival| Some(&arrival.item) == self.front.as_ref())
        {
            self.arrival = None;
        }
    }
}

fn find<'c>(cards: &[&'c AgentCard], id: &str) -> Option<&'c AgentCard> {
    cards
        .iter()
        .copied()
        .find(|card| card.id == id && !card.archived)
}

/// Whether `call_id` is a request `card` waits on.
fn asks(card: &AgentCard, call_id: &str) -> bool {
    card.asks
        .iter()
        .map(AgentAsk::call_id)
        .any(|ask| ask == call_id)
}

/// Whether the board still shows what was dealt with: the request is still
/// there, or the session still stands as it did.
fn stands(answered: &Answered, cards: &[&AgentCard]) -> bool {
    find(cards, &answered.session_id).is_some_and(|card| match answered.call_id.as_deref() {
        Some(call_id) => asks(card, call_id),
        None => card.state == answered.was,
    })
}

/// Why `hold` must not be sent any more, when it must not: its session is gone,
/// or what it answers was dealt with somewhere else.
fn stale(hold: &Hold, cards: &[&AgentCard]) -> Option<String> {
    let Some(card) = find(cards, &hold.session_id) else {
        return Some(gone_words(&hold.label));
    };
    match hold.call_id.as_deref() {
        Some(call_id) => (!asks(card, call_id)).then(|| answered_words(card)),
        // Saving answers nothing, so nothing can have answered it first.
        None if hold.stay => None,
        None => {
            let waits = if hold.interrupted {
                card.unfinished.is_some()
            } else {
                card.state == hold.was
            };
            (!waits).then(|| {
                format!(
                    "{} was already dealt with. Nothing was sent.",
                    who(card, None)
                )
            })
        }
    }
}

/// "#1 Claude was already answered. Nothing was sent."
fn answered_words(card: &AgentCard) -> String {
    format!(
        "{} was already answered. Nothing was sent.",
        who(card, None)
    )
}

fn gone_words(label: &str) -> String {
    format!("{label}: that session is gone. Nothing was sent.")
}

/// Whether two decisions do the same kind of thing, step for step, whatever
/// their words are.
fn same_kind(one: &[CodeCommand], other: &[CodeCommand]) -> bool {
    one.len() == other.len()
        && one
            .iter()
            .zip(other)
            .all(|(one, other)| std::mem::discriminant(one) == std::mem::discriminant(other))
}

fn focus(origin: Origin) -> Effect {
    match origin {
        Origin::Card => Effect::FocusCard,
        Origin::Box => Effect::FocusBox,
    }
}

fn said(what: &str, moved: Option<&Moved>) -> String {
    moved.map_or_else(
        || what.to_owned(),
        |moved| format!("{what} {}", moved.words()),
    )
}

/// "#3 Grok needs you."
fn arrival_words(waiting: &Waiting, cards: &[&AgentCard]) -> String {
    let Item::Session(id) = &waiting.item;
    let name = find(cards, id).map_or_else(|| "A session".to_owned(), |card| who(card, None));
    match waiting.need {
        Need::Request => format!("{name} needs you."),
        Need::Stuck => format!("{name} is stuck."),
        Need::CheckFailing => format!("{name} has a failing check."),
        Need::Ready => format!("{name} finished."),
    }
}

#[cfg(test)]
#[path = "state_tests.rs"]
mod tests;
