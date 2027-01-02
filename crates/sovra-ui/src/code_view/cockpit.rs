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
mod keys;
mod message;
mod page;
mod presence;
mod rail;
mod shown;
mod states;
mod talk;
mod title;

use std::collections::HashSet;
use std::time::Duration;

use super::*;
pub(super) use decide::Decision;
use gpui_kit::{FocusHandle, ScrollHandle, SharedString, Task};
pub(super) use keys::bind as bind_keys;
use shown::{Front, Shown};
use sovra_core::Timestamp;
use sovra_core::code::board::{AgentAsk, AgentCard, AgentState};
use sovra_core::code::cockpit::{
    self as rules, Busy, Card, Cockpit, Effect, Focus, Input, Item, Need, Origin, Seat, Waiting,
};

/// How often a held decision is looked at again: often enough that its count of
/// seconds never skips one.
const TICK: Duration = Duration::from_millis(250);

/// A page with less room than this down, in points, is read as one scroll.
const LOW_ROOM: u16 = 420;

/// A page with less room than this down, in points, is snug: an ordinary
/// laptop window. Everything is still pinned and the conversation still
/// scrolls in a room of its own, so what is said twice gives its room to it:
/// the bar that names the keys (each key is on its button) and the line under
/// the goal (the same words are the newest rows of the conversation, and the
/// line is still read under More). With these the card, a conversation of
/// several rows and the message box fit without the page scrolling as a whole.
const SNUG_ROOM: u16 = 800;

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
    /// Whether the conversation shows every session or the one in front alone.
    chosen: talk::Chosen,
    /// Where the page as a whole is scrolled to: in a short window it is one
    /// scroll.
    page: ScrollHandle,
    /// The line that starts a session while none is in front. Made when it is
    /// first drawn or first given the keyboard.
    start_line: Option<message::StartLine>,
    /// The Cockpit itself put the keyboard in that line (the last session that
    /// waited was dealt with from the box) and the person has typed nothing
    /// there since. Such a line is not someone typing: the next request still
    /// takes the clear screen, as the screen says it will.
    line_keyboard: LineKeyboard,
    /// Why the line could not start a session, said under it. The words stay
    /// in the line.
    start_problem: Option<String>,
    /// Words of a session that did not start, to go back in the line.
    start_back: Option<String>,
    /// What the box was for when its words were taken out to be held, and for
    /// which session: put back with the words when that is cancelled, so the
    /// next Enter is still the answer and not a message beside the request.
    held_mode: Option<(String, BoxMode)>,
    /// The files and changes are open in a page too narrow to keep them beside
    /// the card, where they are one line until asked for.
    rail: Fold,
    /// The room the page has, across and down, in points: a low one is read as
    /// one scroll, with the message box before the conversation.
    room: Option<(u16, u16)>,
    /// Where the line of a held answer stands on the page.
    hold_place: ScrollHandle,
    /// That line has just appeared and is still to be brought onto the screen.
    hold_reveal: Reveal,
}

/// Who put the keyboard in the line that starts a session.
#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum LineKeyboard {
    /// The person, by a press or a key: they are about to type.
    #[default]
    Theirs,
    /// The Cockpit, when the last session that waited was dealt with from the
    /// box. Nothing has been typed there since.
    Given,
}

/// How the files and changes stand in a page that has no room for them beside
/// the card.
#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum Fold {
    /// One line that says how many files and whether they are saved.
    #[default]
    Line,
    /// Opened in place, under that line.
    Open,
}

/// Whether the line of a held answer is still being brought onto the screen.
#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum Reveal {
    /// Nothing to do: no answer is held, or its line was shown already.
    #[default]
    No,
    /// An answer began to be held: its line is looked for on this many more
    /// frames.
    Frames(u8),
}

/// The frames on which a new held answer's line is brought into view: one to
/// draw it, then as many as the page under it takes to settle.
const REVEAL_FRAMES: u8 = 4;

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
            chosen: talk::Chosen::default(),
            page: ScrollHandle::new(),
            start_line: None,
            line_keyboard: LineKeyboard::default(),
            start_problem: None,
            start_back: None,
            held_mode: None,
            rail: Fold::default(),
            room: None,
            hold_place: ScrollHandle::new(),
            hold_reveal: Reveal::default(),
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

    /// Whether the Cockpit is the page. The window's status line then reports
    /// [`Self::cockpit_reports`] and never the open session, which is often
    /// another: its numbers do not belong under this page.
    pub(crate) fn showing_cockpit(&self) -> bool {
        self.page == Page::Cockpit
    }

    /// The session the window's status line may report while the Cockpit is the
    /// page: the one in front, and none on the screen of all sessions.
    pub(crate) fn cockpit_reports(&self) -> Option<String> {
        self.cockpit_front().filter(|_| self.showing_cockpit())
    }

    /// Whether the Cockpit says for itself why typed words did not go: it
    /// does under its box, which every one of its screens with a project has.
    pub(super) fn cockpit_says_notices(&self) -> bool {
        self.page == Page::Cockpit && self.cockpit.seated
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

    /// Whether the page's room is so low that pinning anything would leave
    /// nothing to read: then it is one scroll, and the message box comes
    /// before the conversation so it is never a long way down.
    fn cockpit_low(&self) -> bool {
        self.cockpit.room.is_some_and(|(_, down)| down < LOW_ROOM)
    }

    /// Whether the page's room is snug ([`SNUG_ROOM`]): what is said twice
    /// leaves, so the conversation keeps room to be read and scrolled in.
    fn cockpit_snug(&self) -> bool {
        self.cockpit.room.is_some_and(|(_, down)| down < SNUG_ROOM)
    }

    /// Whether the rail stands beside the card: from a page wide enough to
    /// keep both readable. Narrower, it is one line under the card that opens.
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
            return;
        }
        // Out of the box: it is for a message again, and what was typed stays.
        if self.cockpit.mode != BoxMode::Message {
            self.cockpit.mode = BoxMode::Message;
            cx.notify();
        }
        if !self.cockpit_keyboard().is_focused(window) {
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
            typing: self.cockpit_typing(cx) || self.cockpit_in_box(window, cx),
            reading: self.cockpit_reading(window, cx),
            // The question before work goes into the project is not to be
            // covered by a request that arrives.
            sheet_open: self.confirm_bring.is_some(),
        };
        let held = self.cockpit.state.hold.as_ref().map(|hold| hold.due);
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
                    self.cockpit_focus_box(window, cx);
                    // With nothing in front that is the line that starts a
                    // session, and nobody asked for the keyboard to be there.
                    if self.cockpit.state.front.is_none() {
                        self.cockpit.line_keyboard = LineKeyboard::Given;
                    }
                }
                Effect::FocusCard | Effect::FocusBox => {}
                Effect::RestoreDraft { session_id, text } => {
                    // The words are what the card asked for again, not a message.
                    if let Some((_, mode)) = self
                        .cockpit
                        .held_mode
                        .take_if(|(held, _)| *held == session_id)
                    {
                        self.cockpit.mode = mode;
                    }
                    if let Some(session) = self.session_summary(&session_id, cx) {
                        let draft = self.draft(&session, window, cx);
                        // With the cursor after them, where fixing them goes on.
                        let end = text.len();
                        draft.update(cx, |input, cx| {
                            input.set_value(text, window, cx);
                            input.set_selected_range(end..end, cx);
                        });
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
        let holds = self.cockpit.state.hold.as_ref().map(|hold| hold.due);
        if holds.is_some() && holds != held {
            self.cockpit.hold_reveal = Reveal::Frames(REVEAL_FRAMES);
        }
        if holds.is_none() {
            // Sent or given up: there is nothing left to put back.
            self.cockpit.held_mode = None;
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
            // Each box says again what it says on every other page.
            self.cockpit_box_words_back(window, cx);
        }
        self.cockpit.shown = on;
        if !on {
            // A session started from here opens as from anywhere else now.
            self.cockpit.starting = None;
            self.cockpit.line_keyboard = LineKeyboard::Theirs;
            return;
        }
        // The keyboard the Cockpit put in the line went elsewhere: the next
        // time it is there, the person put it there.
        if self.cockpit.line_keyboard == LineKeyboard::Given && !self.cockpit_in_line(window, cx) {
            self.cockpit.line_keyboard = LineKeyboard::Theirs;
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
}

/// The strong colour of a state, for its edge. A shape always says the same.
fn tone(need: Option<Need>, state: AgentState, cx: &App) -> gpui_kit::Hsla {
    design::Standing::of(need, state).tone(cx).line
}

#[cfg(test)]
mod below_tests;
#[cfg(test)]
mod card_tests;
#[cfg(test)]
mod keys_tests;
#[cfg(test)]
mod laptop_tests;
#[cfg(test)]
mod message_tests;
#[cfg(test)]
mod ready_tests;
#[cfg(test)]
mod start_tests;
#[cfg(test)]
mod tests;
