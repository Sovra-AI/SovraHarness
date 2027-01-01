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

mod presence;
mod title;

use std::collections::HashSet;
use std::time::Duration;

use super::*;
use gpui_kit::{FocusHandle, ScrollHandle, Task};
use sovra_core::Timestamp;
use sovra_core::code::board::{AgentAsk, AgentCard, AgentState};
use sovra_core::code::cockpit::{
    self as rules, Busy, Cockpit, Effect, Input, Item, Need, Seat, Waiting,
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
    /// How the project's sessions stood at the last frame, to tell the reducer
    /// only when something it decides by changed.
    marks: Vec<Mark>,
    /// How wide the page itself is: it folds by its own room, not the window's.
    width: design::WidthClass,
    /// Where the row of seats is scrolled to.
    presence: ScrollHandle,
    /// The seat the row last brought into view, so it moves only for a new one.
    revealed: Option<Item>,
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
            marks: Vec::new(),
            width: design::WidthClass::Compact,
            presence: ScrollHandle::new(),
            revealed: None,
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
        self.cockpit_feed(Input::Show(session_id.map(Item::Session)), window, cx);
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
        self.cockpit_feed(input, window, cx);
    }

    /// Esc with nothing left to close: a held decision is cancelled, else the
    /// keyboard goes back to the card.
    pub(super) fn cockpit_step_back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.cockpit.state.hold.is_some() {
            self.cockpit_feed(Input::Cancel, window, cx);
        } else if !self.cockpit.card_focus.is_focused(window) {
            self.cockpit.card_focus.focus(window, cx);
        }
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
        let busy = Busy {
            typing: self.cockpit_typing(cx),
            ..Busy::default()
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
                Effect::FocusCard => self.cockpit.card_focus.focus(window, cx),
                Effect::FocusBox => {
                    if let Some(draft) = self.cockpit_front().and_then(|id| self.drafts.get(&id)) {
                        draft.input.read(cx).focus_handle(cx).focus(window, cx);
                    }
                }
                Effect::RestoreDraft { session_id, text } => {
                    if let Some(session) = self.session_summary(&session_id, cx) {
                        let draft = self.draft(&session, window, cx);
                        draft.update(cx, |input, cx| input.set_value(text, window, cx));
                    }
                }
                Effect::Say(words) => self.cockpit.said = Some(words),
            }
        }
        self.keep_cockpit_time(window, cx);
        cx.notify();
    }

    /// Runs the ticker while time matters to the reducer, and only then. It is
    /// not tied to the page being drawn: a held decision is sent when it is due
    /// even with another tab in front.
    fn keep_cockpit_time(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.cockpit.state.ticking() {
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
                    view.cockpit_feed(Input::Tick, window, cx);
                    view.cockpit.state.ticking()
                });
                if !matches!(going, Ok(true)) {
                    break;
                }
            }
        }));
    }

    /// Keeps the Cockpit in step with the page and the project in front. Called
    /// on every frame of Code.
    pub(super) fn sync_cockpit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let on = self.page == Page::Cockpit;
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
        let (project, now) = {
            let code = &shell.read(cx).state.code;
            (
                code.current_project().filter(|_| !code.all_projects()),
                marks(&here(code)),
            )
        };
        if project != self.cockpit.project {
            self.cockpit_feed_among(Input::Leave, Among::Everywhere, window, cx);
            self.cockpit.state = Cockpit::default();
            self.cockpit.project = project;
            self.cockpit.revealed = None;
            self.cockpit.said = None;
            self.cockpit.arriving = true;
        }
        if std::mem::take(&mut self.cockpit.arriving) {
            if self.cockpit.state.front.is_none() {
                self.cockpit_feed(Input::Head, window, cx);
            }
        } else if now != self.cockpit.marks {
            self.cockpit_feed(Input::Changed, window, cx);
        }
        self.cockpit.marks = now;
        self.cockpit_look_into_front(cx);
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
            queue,
        })
    }

    /// The Cockpit page.
    pub(super) fn cockpit_page(
        &mut self,
        snapshot: &Snapshot,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let shown = self.cockpit_shown(snapshot, cx);
        let Some(shown) = shown.filter(|shown| !shown.seats.is_empty() || snapshot.here.is_some())
        else {
            // No project yet: the first step is the same as everywhere in Code.
            return self.welcome(snapshot, cx);
        };
        let t = design::tokens(cx);
        let said = self.cockpit.said.clone().unwrap_or_default();
        v_flex()
            .id("code-cockpit")
            .test_support()
            .role(Role::Group)
            .aria_label("Cockpit")
            .key_context("CodeCockpit")
            // Until the decision card is drawn the page itself takes its keys.
            .track_focus(&self.cockpit.card_focus)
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
                // What moved and what was sent, for a screen reader. The bands
                // show the same to the eye.
                div()
                    .id("code-cockpit-said")
                    .test_support()
                    .role(Role::Status)
                    .aria_label(said)
                    .flex_1()
                    .min_h_0()
                    .p(t.space.small),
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
mod tests;
