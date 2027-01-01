//! The **Cockpit** page: the one session that needs the person, in front.
//!
//! `sovra_core::code::cockpit` decides which session that is, what every band
//! says and what a decision sends. This file keeps what belongs to the screen
//! (where the presence bar is scrolled to, who has the keyboard, the ticker of a
//! held decision), feeds the reducer what the person did and carries out what it
//! asks for. The bands are drawn by the files under `cockpit/`.
//!
//! The Cockpit has its own session in front and never changes the open one
//! (`CodeState.active`): stepping through what waits must not reorder the
//! sessions, start helpers or mark news as read.

mod banner;
mod calm;
mod card;
mod decide;
mod focus;
mod presence;
mod rail;
mod states;
mod talk;
mod title;

use std::collections::HashSet;
use std::time::Duration;

use super::*;
pub(super) use decide::Decision;
use gpui_kit::{FocusHandle, ScrollHandle, SharedString, Task};
use sovra_core::Timestamp;
use sovra_core::code::board::{AgentAsk, AgentCard, AgentState};
use sovra_core::code::cockpit::{
    self as rules, Busy, Card, Cockpit, Effect, Focus, Input, Item, Need, Origin, Seat, Waiting,
};

/// How often a held decision is looked at again: often enough that its count of
/// seconds never skips one.
const TICK: Duration = Duration::from_millis(250);

/// What the Cockpit keeps between frames.
pub(super) struct View {
    /// Which session is in front, what is held and what was just sent.
    pub(super) state: Cockpit,
    /// The project `state` belongs to: another project starts from nothing.
    project: Option<String>,
    /// The Cockpit was the page at the last frame, so leaving it is noticed.
    shown: bool,
    /// The page was asked for and has not been drawn since. What waits is looked
    /// up while drawing, not when asked: chat asks while it holds the app's
    /// state, which the answer reads.
    arriving: bool,
    /// Who takes the decision keys: the card of the session in front.
    pub(super) card_focus: FocusHandle,
    /// Feeds the time to the reducer while a decision is held.
    hold_ticker: Option<Task<()>>,
    /// Sessions whose saved conversation and changes were asked for in this run.
    peeked: HashSet<String>,
    /// The title of a session started from the Cockpit's own box: when it opens
    /// the page stays.
    pub(super) starting: Option<String>,
    /// The last line for a screen reader: what moved and what was sent.
    said: Option<String>,
    /// What leaving the project before sent, said with the first line of this one.
    left: Option<String>,
    /// How the project's sessions stood at the last frame, to tell the reducer
    /// only when something it decides by changed.
    marks: Vec<Mark>,
    /// How wide the page itself is: it folds by its own room, not the window's.
    width: design::WidthClass,
    /// Where the row of seats is scrolled to.
    presence: ScrollHandle,
    /// The seat the row last brought into view, so it moves only for a new one.
    revealed: Option<Item>,
    /// The page drew its bands at the last frame, not the first-use page: only
    /// then is the card there to take the keyboard.
    seated: bool,
    /// What the message box is for: a message, or the words of an answer the
    /// card asked to be typed.
    pub(super) mode: BoxMode,
    /// The session whose other ways on (**Open full conversation**, **Manage
    /// sessions**) stand open under its header.
    more: Option<String>,
    /// Where the request on the card is scrolled to, and whose request it is.
    request: Option<Reading>,
    /// The same for what a finished session said, by session.
    it_said: Option<Reading>,
    /// What went wrong with the changes of the session in front, as last said
    /// for a screen reader: it is said once, when it happens.
    troubled: Option<String>,
    /// The message **Save changes** would save under, for the session it was
    /// proposed for. Kept while that session is in front, so an edit is not lost.
    save_message: Option<SaveAs>,
    /// Sessions whose work went into the project since the last frame.
    pub(super) brought_in: Vec<String>,
    /// Draws the card again as its answers grow solid and the moment they
    /// count, and when that next frame is due.
    arming: Option<(Timestamp, Task<()>)>,
    /// Each session's conversation under the card: its rows, which runs of
    /// steps are open and where its reader is.
    talks: HashMap<String, talk::Talk>,
}

/// What the words in the Cockpit's message box are.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(super) enum BoxMode {
    /// A message for the session in front.
    #[default]
    Message,
    /// What it should do instead of the step `call_id`.
    Instead { call_id: String },
    /// The person's own answer to the question `call_id`.
    OwnAnswer { call_id: String },
}

/// The box under **Saves as** on a finished session's card.
struct SaveAs {
    session_id: String,
    /// What was proposed, for a box the person emptied.
    proposed: String,
    input: Entity<InputState>,
    /// Enter in the box saves.
    _enter: Subscription,
}

/// A room on the card in which something long is read: the request, or what a
/// finished session said.
struct Reading {
    /// What is read there: the request's call, or the session.
    key: String,
    scroll: ScrollHandle,
    focus: FocusHandle,
}

/// Which of the card's rooms.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Room {
    Request,
    ItSaid,
}

/// The session in front, as its header and its card draw it.
struct Front {
    id: String,
    /// `#1 Claude`, as lines about it name it.
    name: String,
    seat: Seat,
    focus: Focus,
    card: Card,
    /// The request the card shows, whole.
    ask: Option<AgentAsk>,
    row: SessionRow,
    /// Whether its changes are saved, in one line.
    changes: String,
    /// The card holds only the start of what it said last.
    said_cut: bool,
    /// Whether its changes can be saved now, and why not.
    save: rules::Save,
    /// What went wrong with its changes last, with the way on.
    trouble: Option<String>,
    /// The message **Save changes** proposes.
    save_as: String,
    /// The files it edited, what the request is about first, and how many more
    /// there are than the rail lists.
    files: Vec<rules::EditedFile>,
    more_files: usize,
    /// Where its work is, when it has a copy of its own.
    copy_line: Option<&'static str>,
}

/// What of a session the waiting order is decided by.
#[derive(PartialEq, Eq)]
struct Mark {
    id: String,
    state: AgentState,
    since: Timestamp,
    interrupted: bool,
    asks: Vec<String>,
}

/// Which sessions an input is judged against.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Among {
    /// The sessions of the project in front.
    Here,
    /// Every session. For leaving: a decision held for a session is still sent
    /// when the project in front is no longer its own.
    Everywhere,
}

/// Everything the page draws, read from the app's state in one go.
struct Shown {
    /// The project's name, or "All projects".
    project: String,
    /// The branch of the project's own folder, when a session works there.
    branch: Option<String>,
    seats: Vec<Seat>,
    queue: Vec<Waiting>,
    /// Sessions run outside Sovra that wait for input.
    outside: usize,
    /// Sessions of other projects that wait.
    elsewhere: usize,
    /// The session in front; `None` for all sessions and while nothing waits.
    front: Option<Front>,
    /// What stands in its place then.
    calm: Option<calm::CalmShown>,
    /// The answer that is held: "Allow once for #1 Claude · sends in 4 s. …".
    hold: Option<String>,
    /// The last thing done, and the words of the way back to its session.
    sent: Option<(String, Option<String>)>,
    /// Why something was not sent.
    note: Option<String>,
    /// A request that arrived while another session is in front, and why it
    /// waits.
    arrival: Option<(String, Option<Need>)>,
}

impl View {
    pub(super) fn new(cx: &mut Context<CodeView>) -> Self {
        Self {
            state: Cockpit::default(),
            project: None,
            shown: false,
            arriving: false,
            card_focus: cx.focus_handle(),
            hold_ticker: None,
            peeked: HashSet::new(),
            starting: None,
            said: None,
            left: None,
            marks: Vec::new(),
            width: design::WidthClass::Compact,
            presence: ScrollHandle::new(),
            revealed: None,
            seated: false,
            mode: BoxMode::default(),
            more: None,
            request: None,
            it_said: None,
            troubled: None,
            save_message: None,
            brought_in: Vec::new(),
            arming: None,
            talks: HashMap::new(),
        }
    }
}

/// The sessions of the project in front, in number order.
fn here(state: &CodeState) -> Vec<&AgentCard> {
    state
        .board
        .by_number()
        .into_iter()
        .filter(|card| state.is_here(&card.id))
        .collect()
}

fn marks(cards: &[&AgentCard]) -> Vec<Mark> {
    cards
        .iter()
        .map(|card| Mark {
            id: card.id.clone(),
            state: card.state,
            since: card.since,
            interrupted: card.unfinished.is_some(),
            asks: card
                .asks
                .iter()
                .map(|ask| AgentAsk::call_id(ask).to_owned())
                .collect(),
        })
        .collect()
}

impl CodeView {
    /// Puts the Cockpit in front. What waits is looked up on its next frame.
    pub(crate) fn show_cockpit(&mut self, cx: &mut Context<Self>) {
        self.close_terminal_agent(cx);
        self.removing = None;
        self.confirm_bring = None;
        // Looking at what waits is not choosing a project for a request from chat.
        if let Some(carried) = &mut self.carried {
            carried.send = false;
        }
        self.page = Page::Cockpit;
        self.cockpit.arriving = true;
        self.panels.strip = Strip::None;
        if !self.rail_fits() {
            self.rail_open = None;
        }
        cx.notify();
    }

    /// The session in front of the Cockpit.
    pub(super) fn cockpit_front(&self) -> Option<String> {
        match self.cockpit.state.front.as_ref()? {
            Item::Session(id) => Some(id.clone()),
        }
    }

    /// The same, as the session list has it.
    pub(super) fn cockpit_front_session(&self, cx: &App) -> Option<CodeSessionSummary> {
        self.session_summary(&self.cockpit_front()?, cx)
    }

    /// Whether the person has words in the box of the session in front. A phone
    /// and a new request leave the screen alone while so.
    pub(super) fn cockpit_typing(&self, cx: &App) -> bool {
        self.cockpit_front()
            .and_then(|id| self.drafts.get(&id))
            .is_some_and(|draft| !draft.input.read(cx).value().trim().is_empty())
    }

    /// Whether this session has a seat: it is one of the project in front.
    pub(super) fn cockpit_seats(&self, session_id: &str, cx: &App) -> bool {
        self.shell.upgrade().is_some_and(|shell| {
            let code = &shell.read(cx).state.code;
            here(code).iter().any(|card| card.id == session_id)
        })
    }

    /// How many sessions of the project in front wait, as the Cockpit counts
    /// them: without what was answered there a moment ago.
    pub(super) fn cockpit_waiting(&self, cx: &App) -> usize {
        self.shell.upgrade().map_or(0, |shell| {
            let code = &shell.read(cx).state.code;
            self.cockpit.state.queue(&here(code)).len()
        })
    }

    /// Puts a session in front, or **All sessions** with `None`.
    pub(super) fn cockpit_show(
        &mut self,
        session_id: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // The line about the last thing done was about the screen they left.
        self.cockpit.state.dismiss_sent();
        self.cockpit_feed(Input::Show(session_id.map(Item::Session)), window, cx);
    }

    /// Whether the rail stands beside the card: from a page wide enough to
    /// keep both readable. Narrower, it is a block under the card.
    fn cockpit_docks(&self) -> bool {
        self.cockpit.width >= design::WidthClass::Expanded
    }

    /// The next session that waits, or the one before. From nothing in front it
    /// is the first that waits. It answers nothing and marks nothing as read.
    pub(super) fn cockpit_step(
        &mut self,
        forward: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let input = if self.cockpit.state.front.is_some() {
            Input::Step { forward }
        } else {
            Input::Head
        };
        self.cockpit.state.dismiss_sent();
        self.cockpit_feed(input, window, cx);
    }

    /// Esc with nothing left to close: a held decision is cancelled, else the
    /// keyboard goes back to the card.
    pub(super) fn cockpit_step_back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.cockpit.state.hold.is_some() {
            self.cockpit_feed(Input::Cancel, window, cx);
        } else if !self.cockpit_keyboard().is_focused(window) {
            self.cockpit_keyboard().focus(window, cx);
        }
    }

    /// Who takes the keyboard on the Cockpit when nothing else has it: the card,
    /// or the workspace while the first-use page is drawn in its place. A handle
    /// that is in no drawn element would leave Code's shortcuts dead.
    pub(super) fn cockpit_keyboard(&self) -> FocusHandle {
        if self.cockpit.seated {
            self.cockpit.card_focus.clone()
        } else {
            self.focus.clone()
        }
    }

    /// Whether the Cockpit is what the person looks at: the page of Code, with
    /// Code the tab in front.
    fn cockpit_on_screen(&self, cx: &App) -> bool {
        self.page == Page::Cockpit
            && self
                .shell
                .upgrade()
                .is_some_and(|shell| shell.read(cx).state.active_tab == NavTab::Code)
    }

    /// The project the Cockpit would show now; `None` for all projects.
    fn cockpit_project_now(&self, cx: &App) -> Option<String> {
        let shell = self.shell.upgrade()?;
        let code = &shell.read(cx).state.code;
        code.current_project().filter(|_| !code.all_projects())
    }

    /// Gives the reducer what happened and carries out what it asks for.
    pub(super) fn cockpit_feed(
        &mut self,
        input: Input,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.cockpit_feed_among(input, Among::Here, window, cx);
    }

    fn cockpit_feed_among(
        &mut self,
        input: Input,
        among: Among,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(shell) = self.shell.upgrade() else {
            return;
        };
        let on_screen = self.cockpit_on_screen(cx);
        let busy = Busy {
            typing: self.cockpit_typing(cx),
            reading: self.cockpit_reading(window, cx),
            // The question before work goes into the project is not to be
            // covered by a request that arrives.
            sheet_open: self.confirm_bring.is_some(),
        };
        let effects = {
            let code = &shell.read(cx).state.code;
            let cards = match among {
                Among::Here => here(code),
                Among::Everywhere => code.board.by_number(),
            };
            self.cockpit
                .state
                .step(input, &cards, busy, crate::notifications_view::now())
        };
        for effect in effects {
            match effect {
                Effect::Send(command) => self.dispatch(command, cx),
                // The keyboard moves only on the page itself: a decision sent
                // by the ticker must not take it from another page's box.
                Effect::FocusCard if on_screen => self.cockpit_keyboard().focus(window, cx),
                Effect::FocusBox if on_screen => {
                    if let Some(draft) = self.cockpit_front().and_then(|id| self.drafts.get(&id)) {
                        draft.input.read(cx).focus_handle(cx).focus(window, cx);
                    }
                }
                Effect::FocusCard | Effect::FocusBox => {}
                Effect::RestoreDraft { session_id, text } => {
                    if let Some(session) = self.session_summary(&session_id, cx) {
                        let draft = self.draft(&session, window, cx);
                        draft.update(cx, |input, cx| input.set_value(text, window, cx));
                    }
                }
                Effect::Say(words) => {
                    // Off its page the Cockpit's own line is not drawn: what was
                    // sent by leaving is said above the page that took its place.
                    if self.page != Page::Cockpit {
                        self.say(words.clone(), cx);
                    }
                    self.cockpit.said = Some(words);
                }
            }
        }
        self.keep_cockpit_time(window, cx);
        cx.notify();
    }

    /// Runs the ticker while time matters to the reducer, and only then. It is
    /// not tied to the page being drawn: a held decision is sent when it is due
    /// even with another tab in front.
    fn keep_cockpit_time(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // With another page or tab in front only a hold still needs the time:
        // what was dealt with is looked at again when the Cockpit is back.
        let wanted = self.cockpit.state.ticking()
            && (self.cockpit.state.hold.is_some() || self.cockpit_on_screen(cx));
        if !wanted {
            self.cockpit.hold_ticker = None;
            return;
        }
        if self.cockpit.hold_ticker.is_some() {
            return;
        }
        self.cockpit.hold_ticker = Some(cx.spawn_in(window, async move |view, cx| {
            loop {
                cx.background_executor().timer(TICK).await;
                let going = view.update_in(cx, |view, window, cx| {
                    view.cockpit_tick(window, cx);
                    view.cockpit.hold_ticker.is_some()
                });
                if !matches!(going, Ok(true)) {
                    break;
                }
            }
        }));
    }

    /// One beat of the ticker. It can land before the next frame, or with another
    /// tab in front where Code is not drawn at all, so it checks for itself that
    /// the Cockpit still shows the project its state belongs to.
    fn cockpit_tick(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let project = self.cockpit_project_now(cx);
        if self.page != Page::Cockpit {
            // As leaving does, should this land before the frame that notices.
            self.cockpit_feed_among(Input::Leave, Among::Everywhere, window, cx);
        } else if project != self.cockpit.project {
            self.cockpit_change_project(project, window, cx);
        } else if self.cockpit_on_screen(cx) {
            self.cockpit_feed(Input::Tick, window, cx);
        } else {
            // Another tab is in front. The hold is still sent when it is due, and
            // that is all: the sessions are looked at again on the next frame of
            // the Cockpit, so nothing comes in front and takes the keyboard from
            // the page that is on screen.
            let now = crate::notifications_view::now();
            let due = self
                .cockpit
                .state
                .hold
                .as_ref()
                .is_some_and(|hold| hold.due <= now);
            if due {
                self.cockpit_feed(Input::SendNow, window, cx);
            } else {
                self.keep_cockpit_time(window, cx);
            }
        }
    }

    /// Keeps the Cockpit in step with the page and the project in front. Called
    /// on every frame of Code.
    pub(super) fn sync_cockpit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let on = self.page == Page::Cockpit;
        // Work that went in while another page was in front was seen there.
        let brought_in = std::mem::take(&mut self.cockpit.brought_in);
        if self.cockpit.shown && !on {
            // Leaving sends what is held: nobody is left to cancel it.
            self.cockpit_feed_among(Input::Leave, Among::Everywhere, window, cx);
        }
        self.cockpit.shown = on;
        if !on {
            return;
        }
        let Some(shell) = self.shell.upgrade() else {
            return;
        };
        let project = self.cockpit_project_now(cx);
        let now = marks(&here(&shell.read(cx).state.code));
        if project != self.cockpit.project {
            self.cockpit_change_project(project, window, cx);
        }
        if std::mem::take(&mut self.cockpit.arriving) {
            if self.cockpit.state.front.is_some() {
                // Nothing watched the sessions while another page was in front:
                // the one in front may be gone or answered there.
                self.cockpit_feed(Input::Changed, window, cx);
            } else {
                self.cockpit_feed(Input::Head, window, cx);
            }
        } else if now != self.cockpit.marks {
            self.cockpit_feed(Input::Changed, window, cx);
        }
        for session_id in brought_in {
            self.cockpit_brought_in(&session_id, window, cx);
        }
        if let Some(left) = self.cockpit.left.take() {
            self.cockpit.said = Some(match self.cockpit.said.take() {
                Some(said) => format!("{left} {said}"),
                None => left,
            });
        }
        self.cockpit.marks = now;
        // The ticker rests while another tab is in front and nothing is held.
        self.keep_cockpit_time(window, cx);
        self.cockpit_look_into_front(cx);
    }

    /// Another project is in front: what was held for the one before is sent,
    /// and the Cockpit starts from nothing on its next frame.
    fn cockpit_change_project(
        &mut self,
        project: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.cockpit.said = None;
        // Judged against every session: among the new project's own the hold's
        // session is not found, and it would be dropped as gone.
        self.cockpit_feed_among(Input::Leave, Among::Everywhere, window, cx);
        self.cockpit.left = self.cockpit.said.take().or(self.cockpit.left.take());
        self.cockpit.state = Cockpit::default();
        self.cockpit.project = project;
        self.cockpit.revealed = None;
        self.cockpit.arriving = true;
    }

    /// Asks once for the saved conversation and the changes of the session in
    /// front. Only that one: a seat is never opened just to be listed.
    fn cockpit_look_into_front(&mut self, cx: &mut Context<Self>) {
        let Some(session_id) = self.cockpit_front() else {
            return;
        };
        if !self.cockpit.peeked.insert(session_id.clone()) {
            return;
        }
        let wants_peek = self
            .shell
            .upgrade()
            .is_some_and(|shell| shell.read(cx).state.code.wants_peek(&session_id));
        if wants_peek {
            self.dispatch(
                CodeCommand::Peek {
                    session_id: session_id.clone(),
                },
                cx,
            );
        }
        self.dispatch(CodeCommand::GitRefresh { session_id }, cx);
    }

    /// What the page draws, or `None` while the app's state is gone.
    fn cockpit_shown(&self, snapshot: &Snapshot, cx: &App) -> Option<Shown> {
        let shell = self.shell.upgrade()?;
        let shell = shell.read(cx);
        let code = &shell.state.code;
        let models = shell.models_state(cx);
        let cards = here(code);
        let queue = self.cockpit.state.queue(&cards);
        // What a session runs on, only where that is known: another program says
        // so once it has run, Sovra's own helper by what it ran on or will use.
        let model = |card: &AgentCard| {
            if card.engine.is_some() {
                code.engine_options
                    .get(&card.id)
                    .and_then(|options| sovra_core::code::engine_model(options))
                    .map(str::to_owned)
            } else {
                card.runs_on()
                    .and_then(|on| sovra_core::code::ran_on_words(&on, models))
            }
        };
        let seats = rules::seats(&cards, &queue, &model, self.cockpit.state.front.as_ref());
        let front = self.cockpit_front().and_then(|id| {
            let card = cards.iter().find(|card| card.id == id)?;
            let seat = seats.iter().find(|seat| seat.id == id)?.clone();
            let shown = rules::card(
                card,
                code.questions.get(&id),
                self.cockpit.state.hold.as_ref(),
                &self.cockpit.state.dealt_with(&cards),
            );
            let ask = match &shown {
                Card::Approve { call_id, .. } | Card::Ask { call_id, .. } => card
                    .asks
                    .iter()
                    .find(|ask| ask.call_id() == call_id)
                    .cloned(),
                Card::Interrupted { .. }
                | Card::Stuck { .. }
                | Card::Ready { .. }
                | Card::Working { .. }
                | Card::Idle { .. }
                | Card::Sending { .. }
                | Card::Sent => None,
            };
            let focus = rules::focus(
                card,
                code.goals.get(&id),
                code.tails.get(&id),
                model(card).as_deref(),
                &queue,
                crate::notifications_view::now(),
            );
            let git = code.git.get(&id);
            let limit = if self.cockpit_docks() {
                rail::DOCKED_FILES
            } else {
                rail::INLINE_FILES
            };
            // The request the session waits on, whether or not its card shows
            // it now: the file it is about stays marked while an answer is held.
            let (files, more_files) =
                rules::edited(card, ask.as_ref().or(card.asks.first()), limit);
            Some(Front {
                name: rules::name(card),
                seat,
                card: shown,
                ask,
                row: self.session_row(&id, cx)?,
                changes: rules::changes_line(git),
                said_cut: card.said_is_cut(),
                save: rules::save(git),
                trouble: rules::trouble(git),
                save_as: rules::save_message(&focus.goal, card.number),
                files,
                more_files,
                copy_line: rules::copy_line(card),
                focus,
                id,
            })
        });
        let calm = front.is_none().then(|| calm::CalmShown {
            calm: rules::calm(&cards, &queue),
            rows: seats
                .iter()
                .zip(&cards)
                .map(|(seat, card)| {
                    let goal = rules::goal_line(card, code.goals.get(&card.id));
                    (seat.clone(), goal.text().map(str::to_owned))
                })
                .collect(),
        });
        let state = &self.cockpit.state;
        let now = crate::notifications_view::now();
        let arrival = rules::arrival_line(state, &cards).map(|words| {
            let need = state.arrival.as_ref().and_then(|arrival| {
                queue
                    .iter()
                    .find(|waiting| waiting.item == arrival.item)
                    .map(|waiting| waiting.need)
            });
            (words, need)
        });
        let others: Vec<&AgentCard> = code
            .board
            .by_number()
            .into_iter()
            .filter(|card| !code.is_here(&card.id))
            .collect();
        let (project, branch) = match &snapshot.here {
            Some(agents::Here::One(name)) => (
                name.clone(),
                cards
                    .iter()
                    .find(|card| !card.own_copy)
                    .and_then(|card| card.branch.clone()),
            ),
            Some(agents::Here::All) | None => ("All projects".to_owned(), None),
        };
        Some(Shown {
            project,
            branch,
            seats,
            elsewhere: rules::queue(&others, &[]).len(),
            outside: terminal_agents::waiting(&code.board.terminal),
            hold: rules::hold_line(state, &cards, now),
            sent: state
                .sent_words()
                .map(|words| (words, rules::back_label(state, &cards))),
            note: state.note.clone(),
            arrival,
            queue,
            front,
            calm,
        })
    }

    /// The Cockpit page.
    pub(super) fn cockpit_page(
        &mut self,
        snapshot: &Snapshot,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let shown = self.cockpit_shown(snapshot, cx);
        let Some(shown) = shown.filter(|shown| !shown.seats.is_empty() || snapshot.here.is_some())
        else {
            // No project yet: the first step is the same as everywhere in Code.
            self.cockpit.seated = false;
            return self.welcome(snapshot, cx);
        };
        self.cockpit.seated = true;
        let t = design::tokens(cx);
        // A save that did not work is said the moment its card shows it.
        let trouble = shown.front.as_ref().and_then(|front| front.trouble.clone());
        if trouble != self.cockpit.troubled {
            if let Some(words) = &trouble {
                self.cockpit.said = Some(words.clone());
            }
            self.cockpit.troubled = trouble;
        }
        let said = self.cockpit.said.clone().unwrap_or_default();
        // What belongs to a session that is no longer in front is put away.
        let front_id = shown.front.as_ref().map(|front| front.id.as_str());
        self.cockpit
            .more
            .take_if(|open| Some(open.as_str()) != front_id);
        self.cockpit
            .save_message
            .take_if(|saving| Some(saving.session_id.as_str()) != front_id);
        // The question before work goes into the project is asked on the card
        // of its session. Left open behind another, it would count as a sheet
        // that keeps every new request off a clear screen, and would stand
        // there already open, one press from going in, on the way back.
        self.confirm_bring
            .take_if(|asked| Some(asked.as_str()) != front_id);
        self.cockpit
            .it_said
            .take_if(|room| Some(room.key.as_str()) != front_id);
        if front_id.is_none() {
            self.cockpit.request = None;
        }
        // Words asked for by a card belong to the request that card showed:
        // once another is shown, the box is for a message again.
        let asked = shown.front.as_ref().and_then(|front| match &front.card {
            Card::Approve { call_id, .. } | Card::Ask { call_id, .. } => Some(call_id.as_str()),
            Card::Interrupted { .. }
            | Card::Stuck { .. }
            | Card::Ready { .. }
            | Card::Working { .. }
            | Card::Idle { .. }
            | Card::Sending { .. }
            | Card::Sent => None,
        });
        let stale = match &self.cockpit.mode {
            BoxMode::Message => false,
            BoxMode::Instead { call_id } | BoxMode::OwnAnswer { call_id } => {
                asked != Some(call_id.as_str())
            }
        };
        if stale {
            self.cockpit.mode = BoxMode::Message;
        }
        // Conversations are kept for the sessions that have a seat.
        self.cockpit
            .talks
            .retain(|id, _| shown.seats.iter().any(|seat| seat.id == *id));
        let docked = self.cockpit_docks();
        let banners = Self::cockpit_banners(&shown, cx);
        // What is read is capped and centred on a wide page.
        let column = |blocks: gpui_kit::Div| {
            div()
                .w_full()
                .min_w_0()
                .flex()
                .justify_center()
                .px(t.space.medium)
                .child(
                    blocks
                        .w_full()
                        .min_w_0()
                        .max_w(t.layout.page_width)
                        .gap(t.space.small),
                )
        };
        let mut left = v_flex().flex_1().min_w_0().pb(t.space.small);
        let mut beside = None;
        if let Some(front) = &shown.front {
            let band = self.cockpit_focus_band(front, &shown, cx);
            let card = self.cockpit_card(front, window, cx);
            let rail = self.cockpit_rail(front, docked, cx);
            let talk = self.cockpit_talk(front, window, cx);
            let mut top = v_flex().child(band).child(card);
            if docked {
                beside = Some(rail);
            } else {
                top = top.child(rail);
            }
            left = left
                .child(
                    column(top)
                        .flex_shrink_0()
                        .py(t.space.small)
                        .border_b_1()
                        .border_color(cx.theme().border),
                )
                .child(
                    column(v_flex().children(banners).child(talk))
                        .flex_1()
                        .pt(t.space.small),
                );
        } else if let Some(calm) = &shown.calm {
            let calm = Self::cockpit_calm(calm, cx);
            left = left.child(
                column(v_flex().children(banners).child(calm))
                    .flex_shrink_0()
                    .pt(t.space.small),
            );
        }
        let calm = shown.front.is_none();
        v_flex()
            .id("code-cockpit")
            .test_support()
            .role(Role::Group)
            .aria_label("Cockpit")
            .key_context("CodeCockpit")
            // With no session in front there is no card: the page itself takes
            // the keys it would.
            .when(calm, |page| page.track_focus(&self.cockpit.card_focus))
            .relative()
            .flex_1()
            .size_full()
            .min_w_0()
            .min_h_0()
            // A short window at a large text size has less room than the bands
            // take: the page scrolls as one.
            .overflow_y_scroll()
            .child(design::width_probe(cx, |view: &mut Self| {
                &mut view.cockpit.width
            }))
            .child(self.cockpit_title(&shown, cx))
            .children(Self::cockpit_outside(shown.outside, cx))
            .child(self.cockpit_presence(&shown.seats, cx))
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .flex_1()
                    .items_stretch()
                    .child(left)
                    .children(beside),
            )
            .child(
                // What moved and what was sent, for a screen reader. The lines
                // under the card show the same to the eye, so it takes no room.
                div()
                    .id("code-cockpit-said")
                    .test_support()
                    .role(Role::Status)
                    .aria_label(said)
                    .absolute()
                    .top_0()
                    .left_0()
                    .size(t.space.hair),
            )
            .into_any_element()
    }
}

/// The colour of a state, for its mark. The mark's shape says the same.
fn tone(need: Option<Need>, state: AgentState, cx: &App) -> gpui_kit::Hsla {
    let t = design::tokens(cx);
    match (need, state) {
        (Some(Need::Request), _) => cx.theme().warning,
        (Some(Need::Stuck | Need::CheckFailing), _) => cx.theme().danger,
        (Some(Need::Ready), _) => cx.theme().success,
        (None, AgentState::Working) => cx.theme().link,
        (
            None,
            AgentState::NeedsYou | AgentState::Stuck | AgentState::Finished | AgentState::Quiet,
        ) => t.text_secondary,
    }
}

/// The mark of a state: a bell, a warning, a tick, a spinner or a plain dot.
fn mark(need: Option<Need>, state: AgentState, cx: &App) -> AnyElement {
    let shown = match need {
        Some(Need::Request) => AgentState::NeedsYou,
        Some(Need::Stuck | Need::CheckFailing) => AgentState::Stuck,
        Some(Need::Ready) => AgentState::Finished,
        // Answered here a moment ago: it does not wait, whatever the board says.
        None => match state {
            AgentState::Working => AgentState::Working,
            AgentState::NeedsYou | AgentState::Stuck | AgentState::Finished | AgentState::Quiet => {
                AgentState::Quiet
            }
        },
    };
    agents::state_icon(shown, cx)
}

#[cfg(test)]
mod below_tests;
#[cfg(test)]
mod card_tests;
#[cfg(test)]
mod ready_tests;
#[cfg(test)]
mod tests;
