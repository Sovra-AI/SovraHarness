//! The **Agents** page: a live pane for every agent, side by side in the order of
//! their own numbers, so nothing moves when one of them starts needing the person.
//!
//! A pane shows what its agent writes and does as it happens, the whole of what it
//! waits for with the buttons that answer it, and its own message box. As many
//! columns show as fit the page; a narrow page folds the panes into a list with one
//! of them open.
//!
//! The words come from `sovra_core::code::tail`, the cards from
//! `sovra_core::code::board`. This file only draws them and keeps what belongs to
//! the screen: where each pane is scrolled to and which one has the keyboard.

mod overview;

use std::rc::Rc;

use super::agents::{OwnCopy, SessionRow, caption, state_icon, summary};
use super::talk_rows::{self, Room};
use super::waiting::{MORE, more_below, note, scroll_by};
use super::*;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{FocusHandle, ScrollHandle, SharedString};
use sovra_core::code::board::{AgentAsk, AgentState};
use sovra_core::code::cockpit::{TalkRow, steps_words, talk::fold};
use sovra_core::code::plain;
use sovra_core::code::tail::{StepState, TailEntry, TailKind, pane_markdown};
use sovra_core::code::visible::visible;

/// Panes side by side at most, however wide the page: more would be too narrow to
/// read on any screen people have.
const MAX_COLUMNS: usize = 4;
/// The agents that always have a pane: the first nine by number, the ones the
/// number keys reach. A later one joins while something is happening to it or it
/// has the keyboard; the list at the left has them all.
const ALWAYS_PANED: usize = 9;
/// Lines of a waiting change a pane draws, over all its files. The first file is always
/// drawn; files past this are counted, with a button to the conversation that has them.
const MAX_CHANGE_LINES: usize = 400;
/// Entries of an agent's tail a pane draws; the rest are in its conversation.
const MAX_LINES: usize = 40;
/// Said over a message the session has not read yet.
const QUEUED: &str = "Waiting: it reads this when it finishes";

/// What the Agents page keeps between frames.
pub(super) struct Panes {
    /// Columns that fit the page, as last measured.
    pub(super) columns: usize,
    /// The agent whose pane the person attends to: the one with the keyboard, and
    /// the one that is open where the panes fold into a list.
    pub(super) focus: Option<String>,
    /// The agent opened from its pane; Esc there comes back to that pane.
    pub(super) back: Option<String>,
    /// The page was asked for and has not been drawn since: its next frame picks
    /// the pane to attend to. Holds whether the person came from an open agent.
    /// Picked while drawing, not when asked: chat asks while it holds the app's
    /// state, which the choice reads.
    pub(super) arriving: Option<bool>,
    /// The pane to bring into view on the next frame.
    reveal: Option<String>,
    /// Where the page itself is scrolled to.
    scroll: ScrollHandle,
    views: BTreeMap<String, PaneView>,
    /// Agents whose saved conversation was asked for in this run of Sovra.
    peeked: BTreeSet<String>,
}

impl Default for Panes {
    fn default() -> Self {
        Self {
            columns: 1,
            focus: None,
            back: None,
            arriving: None,
            reveal: None,
            scroll: ScrollHandle::new(),
            views: BTreeMap::new(),
            peeked: BTreeSet::new(),
        }
    }
}

/// One pane's own screen state.
struct PaneView {
    handle: FocusHandle,
    scroll: ScrollHandle,
    /// Where what the agent waits for is scrolled to, when it is long.
    request: ScrollHandle,
    /// The request last drawn. A new one is measured on the frame after, so the
    /// pane can say there is more of it than shows.
    asked: Option<String>,
    /// The tail these lines were made from; they are made again only when it moves.
    revision: Option<u64>,
    /// What the request area shows, so these lines leave it out.
    below: Option<String>,
    rows: Rc<[PaneRow]>,
    /// The runs of steps that are open, by the number of their first step.
    open: BTreeSet<usize>,
    /// The newest line as plain words, for a screen reader and for tests.
    latest: SharedString,
    /// Entries of the tail that are not drawn.
    older: usize,
    /// The newest line is kept in view. Off while the reader has scrolled up.
    follow: bool,
    /// Where the tail was scrolled to on the last frame.
    last_offset: gpui_kit::Pixels,
    /// The saved conversation has been asked for and has not arrived.
    loading: bool,
    problem: Option<String>,
    /// A person's choice takes precedence over the initial, responsive layout.
    details: Option<bool>,
}

/// One entry of a tail, ready to draw.
#[derive(Clone)]
pub(super) struct TailLine {
    /// Its place among everything the tail has seen, so its element keeps its
    /// identity (and a selection in it) while older entries leave.
    pub(super) key: usize,
    pub(super) kind: TailKind,
    /// Written so the text view shows it exactly as it is.
    pub(super) text: SharedString,
}

/// One row of a pane's tail, ready to draw.
#[derive(Clone)]
enum PaneRow {
    /// A message, a reply, a note, or a step that is not over.
    Line {
        line: TailLine,
        /// The person wrote it, not another session.
        you: bool,
        /// The first of a run of replies: it shows the mark and who wrote it.
        lead: bool,
    },
    /// A run of steps that are over, in one line that opens.
    Steps {
        first: usize,
        /// "Took 11 steps · last: Ran npm test · 2 failed".
        words: String,
        failed: usize,
        /// One line per step while the run is open: its words, and whether it
        /// did not work.
        steps: Option<Vec<(SharedString, bool)>>,
    },
}

/// Keeps a reader's place in a log that grows at its end, for a pane's tail and
/// the Cockpit's conversation alike. Someone who scrolled up to read is left
/// where they are; back within `slack` of the end, the newest line is followed
/// again. Called on every frame: text is laid out a frame after it arrives, so
/// the end moves without the log changing.
pub(super) fn keep_place(
    scroll: &ScrollHandle,
    follow: &mut bool,
    last_offset: &mut gpui_kit::Pixels,
    slack: gpui_kit::Pixels,
) {
    let offset = scroll.offset().y;
    *follow = follows(*follow, offset, *last_offset, scroll.max_offset().y, slack);
    *last_offset = offset;
    if *follow {
        scroll.scroll_to_bottom();
    }
}

/// Whether the end of a log is still followed. `offset` is where it is
/// scrolled to now and `last` where it was a frame ago (nothing at its start,
/// less than nothing further down); `max` is how far down it goes.
///
/// A move up lets go of the end however small it is: a wheel or a trackpad
/// sends a few points at a time, and a reader who was pulled back to the end
/// after each of them could never leave it. Only a move up that is still at
/// the very end is not the reader's: the log got shorter, or its room taller.
/// The end is followed again once the reader is back within `slack` of it
/// without having just moved away.
fn follows(
    follow: bool,
    offset: gpui_kit::Pixels,
    last: gpui_kit::Pixels,
    max: gpui_kit::Pixels,
    slack: gpui_kit::Pixels,
) -> bool {
    let end = -max;
    if offset > last && offset > end {
        false
    } else if offset <= end + slack {
        // Someone who stopped a little short of the end stays there: only
        // arriving at it, or being at it, takes the end up again.
        follow || offset < last || offset <= end
    } else {
        follow
    }
}

/// How a pane is drawn.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Shape {
    /// A single agent with no terminals to stand beside it.
    Single,
    /// One of several side by side: it shares its row's height.
    Column,
    /// The open one where the panes fold into a list.
    Open,
}

impl Shape {
    /// Whether the pane has a column for the round marks. One among several
    /// is too narrow to give every line up to a hanging mark.
    const fn room(self) -> Room {
        match self {
            Self::Single | Self::Open => Room::Wide,
            Self::Column => Room::Narrow,
        }
    }
}

/// How a session stands, for the ring and badge of its round mark. The words
/// beside it say the same.
const fn standing(state: AgentState) -> design::Standing {
    match state {
        AgentState::NeedsYou => design::Standing::Needs,
        AgentState::Stuck => design::Standing::Stuck,
        AgentState::Finished => design::Standing::Ready,
        AgentState::Working => design::Standing::Working,
        AgentState::Quiet => design::Standing::Idle,
    }
}

/// `#3 Fix the login page`: what a line about a session calls it, on its
/// message box and over what the person told it.
fn tag(row: &SessionRow) -> String {
    match row.number {
        Some(number) => format!("#{number} {}", row.title),
        None => row.title.clone(),
    }
}

impl CodeView {
    /// The keyboard focus of the pane being attended to, if it has been drawn.
    pub(super) fn attended_pane(&self) -> Option<FocusHandle> {
        if !self.overview.panes {
            return None;
        }
        let id = self.panes.focus.as_ref()?;
        self.panes.views.get(id).map(|view| view.handle.clone())
    }

    fn pane_view(&mut self, id: &str, cx: &mut Context<Self>) -> &mut PaneView {
        self.panes
            .views
            .entry(id.to_owned())
            .or_insert_with(|| PaneView {
                handle: cx.focus_handle(),
                scroll: ScrollHandle::new(),
                request: ScrollHandle::new(),
                asked: None,
                revision: None,
                below: None,
                rows: Rc::from(Vec::new()),
                open: BTreeSet::new(),
                latest: SharedString::default(),
                older: 0,
                follow: true,
                last_offset: gpui_kit::Pixels::ZERO,
                loading: false,
                problem: None,
                details: None,
            })
    }

    /// Picks the pane the page attends to as it opens: one that needs the person
    /// first, then the agent they came from, then the one attended to before.
    fn choose_pane(&mut self, from_agent: bool, cx: &App) {
        let Some(shell) = self.shell.upgrade() else {
            return;
        };
        let state = &shell.read(cx).state.code;
        // Only this project's agents: the others are not on the page.
        let board = &state.project_board();
        let shown = |id: &String| board.get(id).is_some_and(|card| !card.archived);
        let needs = |id: &String| {
            board
                .get(id)
                .is_some_and(|card| card.state == AgentState::NeedsYou)
        };
        let current = self.panes.focus.clone().filter(shown);
        let came_from = state.active.clone().filter(|_| from_agent).filter(shown);
        self.panes.focus = current
            .clone()
            .filter(needs)
            .or_else(|| board.next_needing_you(None).map(|card| card.id.clone()))
            .or(came_from)
            .or(current)
            .or_else(|| board.by_number().first().map(|card| card.id.clone()));
    }

    /// Gives one agent's pane the keyboard and brings it into view, opening the
    /// Agents page when another page is in front.
    pub(super) fn focus_pane(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.page != Page::Agents {
            self.enter_agents(cx);
        }
        self.overview.panes = true;
        self.close_terminal_agent(cx);
        self.panes.focus = Some(id.to_owned());
        self.panes.reveal = Some(id.to_owned());
        self.info = None;
        let handle = self.pane_view(id, cx).handle.clone();
        handle.focus(window, cx);
        cx.notify();
    }

    /// The agent the keys start from: the pane attended to, or the open agent.
    fn current_agent(&self, cx: &App) -> Option<String> {
        match self.page {
            Page::Agents => self.panes.focus.clone(),
            Page::Session => self.active(cx).map(|session| session.id),
            Page::Cockpit => self.cockpit_front(),
            Page::Start | Page::New | Page::Git | Page::Terminal => None,
        }
    }

    /// The Agents page of a project with no agents yet: what to press. **New agent**
    /// beside the title is the one first step, so it is not offered twice.
    fn no_agents_here(project: Option<&str>, cx: &mut Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        let words = project.map_or_else(
            || "No projects yet. Press New session and say what you want made; it asks which folder to work in.".to_owned(),
            |name| format!("No sessions in {name} yet. Press New session and say what you want done; it starts working here."),
        );
        div()
            .id("code-agents-empty-words")
            .test_support()
            .role(Role::Note)
            .aria_label(words.clone())
            .w_full()
            .max_w(t.layout.reading_width)
            .min_w_0()
            .p(t.space.medium)
            .rounded(t.radius.card)
            .border_1()
            .border_color(cx.theme().border)
            .whitespace_normal()
            .sovra_text(TextRole::Body, cx)
            .child(words)
            .into_any_element()
    }

    /// Looks something up on the board.
    fn on_board<T>(
        &self,
        cx: &App,
        find: impl FnOnce(&sovra_core::code::board::AgentBoard) -> Option<T>,
    ) -> Option<T> {
        // The project in front only: the keys, counts and buttons act on what the
        // page shows.
        find(&self.shell.upgrade()?.read(cx).state.code.project_board())
    }

    /// Says something plain above the page, such as "Nobody needs you."
    pub(super) fn say(&mut self, words: String, cx: &mut Context<Self>) {
        self.notice = None;
        self.info = Some(words);
        cx.notify();
    }

    /// Agent numbers and the bell are global. If the requested pane is outside
    /// the current project, use the same navigation as opening a notification.
    fn visit_agent(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self
            .shell
            .upgrade()
            .is_some_and(|shell| shell.read(cx).state.code.is_here(id))
        {
            self.focus_pane(id, window, cx);
        } else {
            self.open_agent(id, cx);
        }
    }

    /// Ctrl/Cmd+1..9: the agent with that number, wherever its pane is.
    pub(super) fn go_to_agent(&mut self, number: u32, window: &mut Window, cx: &mut Context<Self>) {
        let target = self.shell.upgrade().and_then(|shell| {
            shell
                .read(cx)
                .state
                .code
                .board
                .numbered(number)
                .map(|card| card.id.clone())
        });
        match target {
            // On the Cockpit a session of this project comes in front there.
            Some(id) if self.page == Page::Cockpit && self.cockpit_seats(&id, cx) => {
                self.cockpit_show(Some(id), window, cx);
            }
            Some(id) => self.visit_agent(&id, window, cx),
            None => self.say(format!("There is no session {number}."), cx),
        }
    }

    /// The next agent in number order, or the one before; round at the ends.
    pub(super) fn step_agent(
        &mut self,
        forward: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.page == Page::Cockpit {
            // The Cockpit steps through what waits, not through every session.
            self.cockpit_step(forward, window, cx);
            return;
        }
        let from = self.current_agent(cx);
        let next = self.on_board(cx, |board| {
            board
                .neighbour(from.as_deref(), forward)
                .map(|card| card.id.clone())
        });
        match next {
            Some(id) => self.focus_pane(&id, window, cx),
            None => self.say("There are no sessions yet.".to_owned(), cx),
        }
    }

    /// The next agent that waits for the person, after the one attended to.
    pub(super) fn go_to_needing(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.page == Page::Cockpit {
            // Sessions run outside Sovra are not seats: the title row names them.
            self.cockpit_step(true, window, cx);
            return;
        }
        let from = if self.page == Page::Agents && self.terminals.open.is_some() {
            self.terminals.open.clone()
        } else {
            self.current_agent(cx)
        };
        let next = self.shell.upgrade().and_then(|shell| {
            let code = &shell.read(cx).state.code;
            let board = &code.board;
            // Keep the existing number order, then visit every terminal with a request.
            let managed = board.by_number();
            let terminals = &board.terminal.agents;
            let all = managed
                .iter()
                .map(|card| {
                    (
                        &card.id,
                        None,
                        card.state == AgentState::NeedsYou || card.unfinished.is_some(),
                    )
                })
                .chain(terminals.iter().map(|agent| {
                    (
                        &agent.id,
                        Some(&agent.project),
                        terminal_agents::needs_input(agent),
                    )
                }));
            let start = all
                .clone()
                .position(|(id, _, _)| Some(id) == from.as_ref())
                .map_or(0, |at| at + 1);
            all.cycle()
                .skip(start)
                .take(managed.len() + terminals.len())
                .find(|(_, _, waiting)| *waiting)
                .map(|(id, project, _)| {
                    let target = project.filter(|p| {
                        !code.all_projects()
                            && code.current_project().is_none_or(|current| {
                                !sovra_core::code::projects::same(&current, p)
                            })
                    });
                    (id.clone(), project.is_some(), target.cloned())
                })
        });
        match next {
            Some((id, true, target)) => {
                if let Some(project) = target {
                    self.choose_project(&project, window, cx);
                }
                self.open_terminal_agent(&id, cx);
            }
            Some((id, false, _)) => {
                self.close_terminal_agent(cx);
                self.visit_agent(&id, window, cx);
            }
            None => self.say("Nobody needs you.".to_owned(), cx),
        }
    }

    /// The button for [`Self::go_to_needing`], shown while anyone waits: the count
    /// in the heading and the window title says how many, this goes to them.
    fn go_to_needing_button(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let waiting = waiting_for_you(&self.shell.upgrade()?.read(cx).state.code.board);
        let (label, says) = match waiting {
            0 => return None,
            1 => (
                "Go to the one that needs you".to_owned(),
                "Go to the session that needs you".to_owned(),
            ),
            count => (
                "Go to the next that needs you".to_owned(),
                format!("Go to the next of {count} sessions that need you"),
            ),
        };
        Some(
            design::button(
                "code-agents-needing",
                if self.width_class == design::WidthClass::Compact {
                    "Next request".to_owned()
                } else {
                    label
                },
                cx,
            )
            .icon(IconName::Bell)
            .accessibility_label(says)
            .on_click(cx.listener(|view, _, window, cx| {
                view.go_to_needing(window, cx);
            }))
            .into_any_element(),
        )
    }

    /// Puts the cursor in the message box of the pane attended to (or of the open
    /// agent), so a message can be typed without the mouse.
    pub(super) fn write_to_agent(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.current_agent(cx) else {
            return;
        };
        if let Some(draft) = self.drafts.get(&id) {
            draft.input.read(cx).focus_handle(cx).focus(window, cx);
        }
    }

    /// Esc with nothing left to close. From an agent opened out of its pane it goes
    /// back to that pane; from inside a pane (its message box, a button) it gives
    /// the keyboard back to the pane. A draft is never cleared.
    pub(super) fn step_back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.page {
            Page::Session => {
                let open = self.active(cx).map(|session| session.id);
                if let Some(id) = self
                    .panes
                    .back
                    .clone()
                    .filter(|id| Some(id) == open.as_ref())
                {
                    if self.overview.panes {
                        self.focus_pane(&id, window, cx);
                    } else {
                        self.enter_agents(cx);
                    }
                }
            }
            Page::Agents => {
                if self.terminals.open.is_some() {
                    self.close_terminal_agent(cx);
                    return;
                }
                if !self.overview.panes && self.overview.back_to_providers(window, cx) {
                    self.focus.focus(window, cx);
                    return;
                }
                if let Some(pane) = self.attended_pane()
                    && !pane.is_focused(window)
                {
                    pane.focus(window, cx);
                }
            }
            Page::Git => self.git_back(window, cx),
            Page::Cockpit => self.cockpit_step_back(window, cx),
            Page::Start | Page::New | Page::Terminal => {}
        }
    }

    /// The control that had the keyboard has left the page: the button of a request
    /// that was answered, Stop when the turn ended, a pane that was archived. The
    /// keyboard goes to the pane being attended to, so the keys that move between
    /// agents keep working without a click; in an open conversation to the page, so Tab
    /// still reaches what is asked next.
    pub(super) fn keyboard_lost(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let on_code = self
            .shell
            .upgrade()
            .is_some_and(|shell| shell.read(cx).state.active_tab == NavTab::Code);
        if !on_code {
            return;
        }
        let pane = match self.page {
            Page::Agents => self.attended_pane(),
            Page::Session => None,
            // The card: what is asked next is there.
            Page::Cockpit => Some(self.cockpit_keyboard()),
            Page::Start | Page::New | Page::Git | Page::Terminal => return,
        };
        match pane {
            Some(pane) => pane.focus(window, cx),
            None => self.focus.focus(window, cx),
        }
    }

    /// Up, Down, Page Up and Page Down in a pane: they move what the agent waits
    /// for when that is longer than its room, so the whole of a step can be read
    /// before it is allowed without a mouse; otherwise what the agent wrote.
    fn scroll_pane(
        &mut self,
        id: &str,
        down: bool,
        page: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let line = design::tokens(cx)
            .layout
            .control_height
            .to_pixels(window.rem_size());
        let Some(view) = self.panes.views.get(id) else {
            return;
        };
        let nothing = gpui_kit::Pixels::ZERO;
        let scroll = if view.asked.is_some() && view.request.max_offset().y > nothing {
            &view.request
        } else {
            &view.scroll
        };
        scroll_by(scroll, down, page, line);
        cx.notify();
    }

    /// Brings one pane's lines up to date with its agent's tail, keeps the newest
    /// line in view for a reader who is at the end, and asks once for a
    /// conversation saved before Sovra last closed.
    fn sync_pane(&mut self, id: &str, window: &Window, cx: &mut Context<Self>) {
        let slack = design::tokens(cx)
            .layout
            .control_height
            .to_pixels(window.rem_size());
        // Made first: the state below is borrowed from the same context.
        self.pane_view(id, cx);
        let Some(shell) = self.shell.upgrade() else {
            return;
        };
        let state = &shell.read(cx).state.code;
        let wanted = state.wants_peek(id);
        let below = state
            .board
            .get(id)
            .and_then(|card| card.asks.first())
            .map(|ask| ask.call_id().to_owned());
        let Some(view) = self.panes.views.get_mut(id) else {
            return;
        };
        let tail = state.tails.get(id);
        view.loading = wanted;
        view.problem = tail.and_then(|tail| tail.problem.clone());
        let revision = tail.map(sovra_core::code::tail::LiveTail::revision);
        keep_place(&view.scroll, &mut view.follow, &mut view.last_offset, slack);
        if view.revision != revision || view.below != below {
            view.revision = revision;
            // The request area is the one place that says what the agent waits for.
            let shown = |entry: &TailEntry| below.is_none() || entry.call_id() != below.as_deref();
            let (rows, older) = tail.map_or_else(
                || (Vec::new(), 0),
                |tail| {
                    // Counted in entries, so the words about the earlier ones stay true.
                    let older = tail.len().saturating_sub(MAX_LINES);
                    let entries: Vec<&TailEntry> = tail.entries().collect();
                    let mut rows = Vec::new();
                    // Where the next row's first entry stands among what the tail keeps.
                    let mut here = 0;
                    // A reply straight after a reply needs no second mark and name.
                    let mut after_reply = false;
                    for row in fold(tail) {
                        let start = here;
                        here += match &row {
                            TalkRow::Entry(_) | TalkRow::WaitingAbove(_) => 1,
                            TalkRow::Steps { count, .. } => *count,
                        };
                        if here <= older {
                            continue;
                        }
                        match row {
                            // A step that waits and is not the one the request area
                            // shows stands alone here, in the waiting colour.
                            TalkRow::Entry(entry) | TalkRow::WaitingAbove(entry) => {
                                if !shown(entry) {
                                    continue;
                                }
                                let reply = matches!(
                                    entry.kind,
                                    TailKind::Reply | TailKind::Question { .. }
                                );
                                rows.push(PaneRow::Line {
                                    line: TailLine {
                                        key: tail.dropped() + start,
                                        kind: entry.kind,
                                        text: pane_markdown(entry.kind, &entry.words()).into(),
                                    },
                                    you: entry.kind == TailKind::Message
                                        && !state.board.is_from_an_agent(&entry.text),
                                    lead: reply && !after_reply,
                                });
                                after_reply = reply;
                            }
                            TalkRow::Steps { first, count, .. } => {
                                // Only the steps among the newest entries: the ones
                                // before them are counted as earlier.
                                let from = start.max(older);
                                let run: Vec<&TailEntry> = entries
                                    .iter()
                                    .skip(from)
                                    .take((start + count).saturating_sub(from))
                                    .copied()
                                    .collect();
                                let Some(last) = run.last() else {
                                    continue;
                                };
                                let bad = |step: &TailEntry| {
                                    step.kind == TailKind::Step(StepState::Failed)
                                };
                                let failed = run.iter().filter(|step| bad(step)).count();
                                rows.push(PaneRow::Steps {
                                    first,
                                    words: steps_words(run.len(), &last.words(), failed),
                                    failed,
                                    steps: view.open.contains(&first).then(|| {
                                        run.iter()
                                            .map(|step| (step.words().into(), bad(step)))
                                            .collect()
                                    }),
                                });
                                after_reply = false;
                            }
                        }
                    }
                    (rows, older + tail.dropped())
                },
            );
            view.latest = tail
                .and_then(|tail| tail.entries().rev().find(|entry| shown(entry)))
                .map(|entry| entry.words().into())
                .unwrap_or_default();
            view.rows = Rc::from(rows);
            view.older = older;
            view.below = below;
        }
        if wanted && self.panes.peeked.insert(id.to_owned()) {
            // Not through `dispatch`: a frame is being drawn, and nothing it shows
            // changes until the answer arrives.
            if let Err(error) =
                cx.global::<RuntimeClient>()
                    .0
                    .send(Command::Code(CodeCommand::Peek {
                        session_id: id.to_owned(),
                    }))
            {
                tracing::warn!(%error, "could not ask for a saved conversation");
            }
        }
    }

    /// Opens a run of steps in a pane, or closes it again. A reader who
    /// scrolled up stays where they are: only the run's own lines appear.
    fn toggle_pane_steps(&mut self, id: &str, first: usize, cx: &mut Context<Self>) {
        let Some(view) = self.panes.views.get_mut(id) else {
            return;
        };
        if !view.open.remove(&first) {
            view.open.insert(first);
        }
        // Its rows are made again on the next frame.
        view.revision = None;
        cx.notify();
    }

    /// The **Agents** page.
    pub(super) fn agents_page(
        &mut self,
        snapshot: &Snapshot,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        // Number order, which never changes while agents work.
        let (order, sessions): (Vec<String>, Vec<CodeSessionSummary>) = self
            .shell
            .upgrade()
            .map(|shell| {
                let state = &shell.read(cx).state.code;
                (
                    state
                        .project_board()
                        .by_number()
                        .into_iter()
                        .map(|card| card.id.clone())
                        .collect(),
                    state.sessions.clone(),
                )
            })
            .unwrap_or_default();
        let arriving = self.panes.arriving.take();
        if arriving.is_some()
            || !self
                .panes
                .focus
                .as_ref()
                .is_some_and(|id| order.contains(id))
        {
            self.choose_pane(arriving.unwrap_or(false), cx);
        }
        // A pane clicked or tabbed into is the one attended to from then on.
        let held = self
            .panes
            .views
            .iter()
            .find(|(_, view)| view.handle.contains_focused(window, cx))
            .map(|(id, _)| id.clone());
        if let Some(id) = held.filter(|id| order.contains(id)) {
            self.panes.focus = Some(id);
        }
        self.panes.views.retain(|id, _| order.contains(id));
        let focus = self.panes.focus.clone();
        let all: Vec<&SessionRow> = order
            .iter()
            .filter_map(|id| snapshot.rows.iter().find(|row| row.id == *id))
            .collect();
        // Which agents have a pane depends on their numbers, not on what the others
        // are doing: the board decides.
        let paned: Vec<String> = self
            .on_board(cx, |board| {
                Some(
                    board
                        .paned(focus.as_deref(), ALWAYS_PANED)
                        .into_iter()
                        .map(|card| card.id.clone())
                        .collect(),
                )
            })
            .unwrap_or_default();
        let shown: Vec<&SessionRow> = paned
            .iter()
            .filter_map(|id| all.iter().copied().find(|row| row.id == *id))
            .collect();
        let more = all.len() - shown.len();
        // Agents that share a goal stand together under it.
        let sections = self.goal_sections(&shown, cx);
        let shown: Vec<&SessionRow> = several::goal_firsts(&sections)
            .into_iter()
            .map(|(_, row)| row)
            .collect();
        let single = all.len() == 1 && self.terminal_panes(&all[0].id, cx).is_empty();
        let folded = self.width_class == design::WidthClass::Compact;
        let columns = self.panes.columns.clamp(1, MAX_COLUMNS);
        let here = snapshot.here.as_ref().map(|project| match project {
            agents::Here::One(name) => name.clone(),
            agents::Here::All => "All projects".to_owned(),
        });
        let overview = !self.overview.panes || all.is_empty();
        let heading = summary(snapshot).unwrap_or_else(|| {
            if overview {
                session_list::project_totals(snapshot)
            } else if all.len() == 1 {
                "1 session · Idle".to_owned()
            } else {
                format!("{} sessions · All idle", all.len())
            }
        });
        // Which project this is, and the way to another, at every width: the list
        // of projects may be folded away.
        let project_chip = here.as_ref().map(|name| {
            design::button("code-agents-project", "", cx)
                .min_w_0()
                .max_w_full()
                .child(div().min_w_0().truncate().child(name.clone()))
                .ghost()
                .small()
                .icon(IconName::FolderOpen)
                .accessibility_label(if matches!(snapshot.here, Some(agents::Here::All)) {
                    "Showing all projects. Choose a project".to_owned()
                } else {
                    format!("Showing project {name}. Choose another project")
                })
                .tooltip("Switch projects. Other sessions keep working.")
                .on_click(cx.listener(|view, _, _, cx| {
                    view.rail_open = Some(true);
                    cx.notify();
                }))
        });
        // At large text sizes the project and view controls wrap. Keep a
        // waiting request reachable above those controls on compact screens.
        let mut next_request = self.go_to_needing_button(cx);
        let header = h_flex()
            .w_full()
            .when(single && !overview, |header| {
                header.max_w(t.cockpit.column_width).mx_auto()
            })
            .min_w_0()
            .flex_shrink_0()
            .flex_wrap()
            .items_center()
            .gap(t.space.small)
            .when(folded, |header| header.children(next_request.take()))
            .child(
                v_flex()
                    .flex_1()
                    .flex_basis(t.layout.card_min_width)
                    .min_w_0()
                    .child(
                        // The project shares the title's line where it fits.
                        h_flex()
                            .w_full()
                            .min_w_0()
                            .flex_wrap()
                            .items_center()
                            .gap(t.space.small)
                            .child(
                                div()
                                    .id("code-agents-title")
                                    .test_support()
                                    .role(Role::Heading)
                                    .aria_label("Sessions")
                                    .sovra_text(TextRole::PageTitle, cx)
                                    .child("Sessions"),
                            )
                            .children(project_chip)
                            .children((!all.is_empty()).then(|| {
                                let label = if overview { "Live panes" } else { "Overview" };
                                design::button(
                                    if overview {
                                        "code-show-panes"
                                    } else {
                                        "code-show-overview"
                                    },
                                    if self.width_class == design::WidthClass::Compact {
                                        ""
                                    } else {
                                        label
                                    },
                                    cx,
                                )
                                .small()
                                .ghost()
                                .icon(IconName::LayoutGrid)
                                .accessibility_label(label)
                                .tooltip(if overview {
                                    "Live panes · Work with sessions side by side"
                                } else {
                                    "Overview · See all sessions in one list"
                                })
                                .on_click(cx.listener(
                                    move |view, _, window, cx| {
                                        view.overview.panes = overview;
                                        view.close_terminal_agent(cx);
                                        view.overview.reset();
                                        view.panes.scroll.scroll_to_item(0);
                                        view.focus.focus(window, cx);
                                        cx.notify();
                                    },
                                ))
                            })),
                    )
                    .child(
                        div()
                            .id("code-agents-summary")
                            .test_support()
                            .role(Role::Status)
                            .aria_label(heading.clone())
                            .whitespace_normal()
                            .sovra_text(TextRole::Body, cx)
                            .text_color(t.text_secondary)
                            .child(heading),
                    ),
            )
            .children(self.carry_on_all(cx))
            .children(next_request)
            .children(overview.then(|| self.terminal_tools(&snapshot.terminal, cx)))
            .children(self.tell_several_button(all.len(), cx))
            .child(
                design::primary_button("code-agents-new", "New session", cx)
                    .icon(IconName::Plus)
                    .on_click(cx.listener(|view, _, window, cx| {
                        view.show_new_agent(window, cx);
                    })),
            );
        if overview && (!snapshot.rows.is_empty() || !snapshot.terminal.agents.is_empty()) {
            return self.session_list(snapshot, header.into_any_element(), window, cx);
        }
        let mut page = v_flex()
            .id("code-agents")
            .test_support()
            .role(Role::Group)
            .aria_label("All sessions")
            .relative()
            .size_full()
            .min_w_0()
            .min_h_0()
            .gap(t.space.medium)
            .p(t.space.medium)
            .overflow_y_scroll()
            .track_scroll(&self.panes.scroll)
            .child(header);
        let mut children = 1;
        if overview && let Some(settings) = self.terminal_settings(&snapshot.terminal, cx) {
            page = page.child(settings);
            children += 1;
        }
        if all.is_empty() && snapshot.terminal.agents.is_empty() {
            page = page.child(Self::no_agents_here(here.as_deref(), cx));
            children += 1;
        }
        if let Some(panel) = self.tell_several_panel(window, cx) {
            page = page.child(panel);
            children += 1;
        }
        if shown.len() > 1 {
            let jump = if cfg!(target_os = "macos") {
                "Cmd"
            } else {
                "Ctrl"
            };
            let keys = format!(
                "{jump}+1 to 9 goes to a session by its number. {jump}+Shift+U goes to the next one that needs you. Enter opens it, Esc comes back."
            );
            page = page.child(
                caption(keys.clone(), cx)
                    .id("code-agents-keys")
                    .test_support()
                    .role(Role::Note)
                    .aria_label(keys)
                    .flex_shrink_0(),
            );
            children += 1;
        }
        let reveal = self.panes.reveal.take();
        if single && let Some((goal, row)) = several::goal_firsts(&sections).into_iter().next() {
            // No empty columns. Keep the controls together until there is
            // actual output that can use a tall window.
            if let Some(goal) = goal {
                page = page.child(
                    div()
                        .w_full()
                        .min_w_0()
                        .max_w(t.cockpit.column_width)
                        .mx_auto()
                        .flex_shrink_0()
                        .child(several::goal_heading("agents", goal, cx)),
                );
                children += 1;
            }
            if reveal.as_ref() == Some(&row.id) {
                self.panes.scroll.scroll_to_item(children);
            }
            self.sync_pane(&row.id, window, cx);
            page = page.child(self.agent_pane(row, &sessions, Shape::Single, window, cx));
        } else if folded {
            // One pane open, the others a line each: nothing is left out, only folded.
            for (goal, row) in several::goal_firsts(&sections) {
                if let Some(goal) = goal {
                    page = page.child(several::goal_heading("agents", goal, cx));
                    children += 1;
                }
                let open = focus.as_ref() == Some(&row.id);
                if reveal.as_ref() == Some(&row.id) {
                    self.panes.scroll.scroll_to_item(children);
                }
                page = page.child(if open {
                    self.sync_pane(&row.id, window, cx);
                    self.agent_pane(row, &sessions, Shape::Open, window, cx)
                } else {
                    Self::folded_row(row, cx)
                });
                children += 1;
                // The open agent's own terminals come straight under it.
                if open {
                    let terminals = self.terminal_panes(&row.id, cx);
                    for &console in &terminals {
                        if Self::terminal_arriving(&row.id, console, cx) {
                            self.panes.scroll.scroll_to_item(children);
                        }
                        page = page.child(h_flex().w_full().min_w_0().flex_shrink_0().child(
                            self.terminal_pane(row, console, terminals.len() > 1, window, cx),
                        ));
                        children += 1;
                    }
                }
            }
        } else {
            // Each agent's pane, then a pane for each terminal the person opened
            // in its folder: their own shells sit beside the agents at work.
            let mut cells: Vec<(&SessionRow, Option<(u32, bool)>)> = Vec::new();
            for row in &shown {
                cells.push((row, None));
                let terminals = self.terminal_panes(&row.id, cx);
                let several = terminals.len() > 1;
                cells.extend(
                    terminals
                        .into_iter()
                        .map(|console| (*row, Some((console, several)))),
                );
            }
            for (goal, group) in several::goal_rows(&cells, columns, &sections) {
                if let Some(goal) = goal {
                    page = page.child(several::goal_heading("agents", goal, cx));
                    children += 1;
                }
                // The row of the pane asked for, or of a terminal just opened.
                if group.iter().any(|(row, terminal)| match terminal {
                    None => reveal.as_ref() == Some(&row.id),
                    Some((console, _)) => Self::terminal_arriving(&row.id, *console, cx),
                }) {
                    self.panes.scroll.scroll_to_item(children);
                }
                let mut line = h_flex()
                    .w_full()
                    .min_w_0()
                    // A row takes the height there is; the page scrolls once the
                    // rows no longer fit at their least height.
                    .flex_1()
                    .items_stretch()
                    .gap(t.space.medium);
                for (row, terminal) in group {
                    line = line.child(if let Some((console, several)) = terminal {
                        self.terminal_pane(row, *console, *several, window, cx)
                    } else {
                        self.sync_pane(&row.id, window, cx);
                        self.agent_pane(row, &sessions, Shape::Column, window, cx)
                    });
                }
                // A last row that is not full keeps its panes as wide as the others.
                for _ in group.len()..columns {
                    line = line.child(div().flex_1().min_w_0());
                }
                page = page.child(line);
                children += 1;
            }
        }
        if more > 0 {
            page = page.child(
                design::button(
                    "code-agents-earlier",
                    format!("Show the other {more} in the list"),
                    cx,
                )
                .ghost()
                .flex_shrink_0()
                .on_click(cx.listener(|view, _, _, cx| {
                    view.overview.panes = false;
                    view.overview.reset();
                    cx.notify();
                })),
            );
        }
        page.child(design::columns_probe(
            cx,
            design::ColumnFit {
                min: t.layout.content_min_width,
                gap: t.space.medium,
                inset: t.space.medium + t.space.medium,
                most: MAX_COLUMNS,
            },
            |view: &mut Self| &mut view.panes.columns,
        ))
        .into_any_element()
    }

    /// `Agent 3, Claude, Fix the login page: Needs you`: what a screen reader says
    /// for a pane. It changes with the agent's state, not with every word it writes.
    fn pane_name(row: &SessionRow) -> String {
        let number = row.number.map_or_else(
            || "Session".to_owned(),
            |number| format!("Session {number}"),
        );
        format!(
            "{number}, {}, {}: {}",
            row.helper_spoken,
            row.title,
            if row.state == AgentState::Quiet {
                "Idle"
            } else {
                row.state.label()
            }
        )
    }

    /// An agent's number, as its pane and its row show it.
    fn number_mark(row: &SessionRow, cx: &App) -> Option<gpui_kit::Div> {
        let t = design::tokens(cx);
        row.number.map(|number| {
            div()
                .flex_shrink_0()
                .sovra_text(TextRole::SectionTitle, cx)
                .text_color(t.text_secondary)
                .child(number.to_string())
        })
    }

    /// Who does the work: the program's round mark and its name, never a colour
    /// alone.
    fn helper_badge(row: &SessionRow, cx: &App) -> AnyElement {
        let t = design::tokens(cx);
        h_flex()
            .id(SharedString::from(format!("code-agent-helper-{}", row.id)))
            .test_support()
            .role(Role::Note)
            .aria_label(format!("Done by {}", row.helper_spoken))
            .flex_shrink_0()
            .max_w(t.layout.card_min_width)
            .min_w_0()
            .items_center()
            .gap(t.space.compact)
            .child(design::avatar(
                SharedString::from(format!("code-agent-helper-mark-{}", row.id)),
                row.engine.as_deref(),
                design::AvatarSize::Line,
            ))
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .sovra_text(TextRole::Small, cx)
                    .text_color(t.text_secondary)
                    .child(row.helper.clone()),
            )
            .into_any_element()
    }

    /// One agent as a single line, where the panes fold into a list: its round
    /// mark with the ring of its state, its number and name, what it does in
    /// words, and when it last did something. Pressing it opens its pane in
    /// place. Where it works is the line under it.
    fn folded_row(row: &SessionRow, cx: &mut Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        let id = row.id.clone();
        let words = match row.state {
            AgentState::Quiet => "Idle".to_owned(),
            AgentState::NeedsYou
            | AgentState::Stuck
            | AgentState::Finished
            | AgentState::Working => format!("{} · {}", row.state.label(), row.doing),
        };
        // Only a time that was recorded is said.
        let when = row.last_active.map(|at| {
            SharedString::from(sovra_core::notifications::when(
                crate::notifications_view::now(),
                at,
            ))
        });
        let mark = design::avatar(
            SharedString::from(format!("code-agent-row-mark-{}", row.id)),
            row.engine.as_deref(),
            design::AvatarSize::Line,
        )
        .standing(standing(row.state));
        let line = design::compact_row(
            format!("code-agent-row-{}", row.id),
            mark,
            tag(row),
            words,
            when,
            cx,
        )
        .flex_shrink_0()
        .accessibility_label(format!("{}. Show it here", Self::pane_name(row)))
        .tooltip("Show this session here")
        .on_click(cx.listener(move |view, _, window, cx| {
            view.focus_pane(&id, window, cx);
        }));
        v_flex()
            .w_full()
            .min_w_0()
            .flex_shrink_0()
            .child(line)
            .child(
                // Under the name, past the mark.
                h_flex()
                    .w_full()
                    .min_w_0()
                    .pl(t.cockpit.avatar_small)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .pl(t.cockpit.inset)
                            .child(row.workspace_line("folded", cx)),
                    ),
            )
            .into_any_element()
    }

    /// One agent's live pane.
    fn agent_pane(
        &mut self,
        row: &SessionRow,
        sessions: &[CodeSessionSummary],
        shape: Shape,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let needs_you = row.state == AgentState::NeedsYou;
        let draft = sessions
            .iter()
            .find(|session| session.id == row.id)
            .map(|session| self.draft(session, window, cx));
        let expanded = shape == Shape::Single && self.width_class != design::WidthClass::Compact;
        // A helper that runs in its own screen shows that screen, not a conversation.
        let own_screen = sessions.iter().any(|session| {
            session.id == row.id && session.surface == sovra_core::code::Surface::Terminal
        });
        let pane = self.pane_view(&row.id, cx);
        let handle = pane.handle.clone();
        let details = pane.details.unwrap_or(expanded && !needs_you);
        let starting = shape == Shape::Single
            && row.state == AgentState::Quiet
            && !row.running
            && pane.rows.is_empty()
            && pane.problem.is_none()
            && !pane.loading
            && draft.is_some();
        let open_id = row.id.clone();
        let enter_id = row.id.clone();
        let enter_handle = handle.clone();
        let ring = cx.theme().ring;
        let within = handle.contains_focused(window, cx);
        let header = h_flex()
            .w_full()
            .min_w_0()
            .flex_shrink_0()
            .items_center()
            .gap(t.space.small)
            .children(Self::number_mark(row, cx))
            .child(
                design::button(format!("code-agent-open-{}", row.id), "", cx)
                    .ghost()
                    .flex_1()
                    .min_w_0()
                    .justify_start()
                    .px(t.space.small)
                    .accessibility_label(format!("Open {}", row.title))
                    .tooltip("Open this session's whole conversation")
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .truncate()
                            .sovra_text(TextRole::SectionTitle, cx)
                            .child(row.title.clone()),
                    )
                    .on_click(cx.listener(move |view, _, _, cx| view.open_agent(&open_id, cx))),
            )
            .child(Self::helper_badge(row, cx));
        // The state in words beside its mark: colour is never the only sign.
        let state_words = match row.state {
            // What it waits for is below, whole; the line only says that it waits.
            AgentState::Quiet if starting => "Ready for a task".to_owned(),
            AgentState::Quiet => "Idle".to_owned(),
            AgentState::NeedsYou => row.state.label().to_owned(),
            AgentState::Stuck | AgentState::Finished | AgentState::Working => {
                format!("{} · {}", row.state.label(), row.doing)
            }
        };
        let status = h_flex()
            .id(SharedString::from(format!("code-agent-state-{}", row.id)))
            .test_support()
            .role(Role::Status)
            .aria_label(state_words.clone())
            .w_full()
            .min_w_0()
            .flex_shrink_0()
            .items_center()
            .gap(t.space.small)
            .child(state_icon(row.state, cx))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .sovra_text(TextRole::Body, cx)
                    .child(state_words),
            )
            .child(Self::details_button(row, details, cx));
        let shared = self.shared_files(&row.id, cx);
        let mut card = v_flex()
            .w_full()
            .when(!starting, gpui_kit::Styled::h_full)
            .min_w_0()
            .gap(t.space.compact)
            .p(if expanded {
                t.space.medium
            } else {
                t.space.small
            })
            .rounded(t.radius.card)
            .border_color(if needs_you {
                cx.theme().warning
            } else {
                design::unseen()
            })
            .sovra_surface(Surface::Subtle, cx)
            .child(header)
            .child(row.workspace_line("pane", cx))
            .child(status)
            .when(details, |card| card.child(self.agent_details(row, cx)))
            .children(self.unfinished_note("card", &row.id, cx))
            .child(if own_screen {
                self.program_pane(row, cx)
            } else if let Some(input) = draft.as_ref().filter(|_| starting) {
                Self::agent_starters(row, input, cx)
            } else {
                self.pane_tail(row, shape.room(), cx)
            })
            .children(self.changing_note(&row.id, cx))
            .children(shared.map(|shared| {
                div()
                    .id(SharedString::from(format!("code-agent-shared-{}", row.id)))
                    .test_support()
                    .role(Role::Note)
                    .aria_label(shared.clone())
                    .w_full()
                    .min_w_0()
                    .flex_shrink_0()
                    .whitespace_normal()
                    .sovra_text(TextRole::Caption, cx)
                    .text_color(cx.theme().warning)
                    .child(shared)
            }));
        // A second, heavier ring says it waits, with the words and the bell.
        card = if needs_you {
            card.border_2()
        } else {
            card.border_1()
        };
        if let Some(ask) = row.asks.first() {
            let view = self.pane_view(&row.id, cx);
            if view.asked.as_deref() != Some(ask.call_id()) {
                // Measured when this frame is laid out; the next one can say so if
                // there is more of it than shows.
                view.asked = Some(ask.call_id().to_owned());
                view.request = ScrollHandle::new();
                let page = cx.entity().downgrade();
                window.on_next_frame(move |_, cx| {
                    page.update(cx, |_, cx| cx.notify()).ok();
                });
            }
            card = card.child(self.pane_request(row, ask, shape, window, cx));
        } else {
            self.pane_view(&row.id, cx).asked = None;
        }
        if let Some(draft) = draft {
            // A goal typed here and accepted leaves the box, as in the conversation.
            self.settle_goal_draft(&row.id, &draft, window, cx);
            card = card.child(self.pane_box(row, &draft, shape, window, cx));
        }
        // Why its work could not be brought in, beside the button that was pressed.
        let problem = (row.copy == OwnCopy::ToBringIn)
            .then(|| self.copy_problem("card", &row.id, cx))
            .flatten();
        // What to do about its copy: fit its work, save the project's changes first,
        // or catch up with the project.
        let actions = self.copy_actions("card", row, cx);
        card = card
            .children(
                problem.map(|problem| div().w_full().min_w_0().flex_shrink_0().child(problem)),
            )
            .children(
                actions.map(|actions| div().w_full().min_w_0().flex_shrink_0().child(actions)),
            )
            .child(self.pane_foot(row, own_screen, cx));
        let mut pane = div()
            .id(SharedString::from(format!("code-agent-card-{}", row.id)))
            .test_support()
            .track_focus(&handle)
            .key_context("CodeAgentPane")
            .role(Role::Group)
            .aria_label(Self::pane_name(row))
            .min_w_0()
            .p(t.space.hair)
            .rounded(t.radius.card)
            // The keyboard's ring: around the pane when it has the keys, and when
            // something in it has them (its message box, one of its buttons).
            .border_2()
            .focus(|style| style.border_color(ring))
            .on_action(cx.listener(move |view, _: &OpenPane, window, cx| {
                // Enter in its message box or on one of its buttons is theirs.
                if enter_handle.is_focused(window) {
                    view.open_agent(&enter_id, cx);
                } else {
                    cx.propagate();
                }
            }))
            .on_action(cx.listener({
                let id = row.id.clone();
                move |view, _: &PaneLineUp, window, cx| {
                    view.scroll_pane(&id, false, false, window, cx);
                }
            }))
            .on_action(cx.listener({
                let id = row.id.clone();
                move |view, _: &PaneLineDown, window, cx| {
                    view.scroll_pane(&id, true, false, window, cx);
                }
            }))
            .on_action(cx.listener({
                let id = row.id.clone();
                move |view, _: &PanePageUp, window, cx| {
                    view.scroll_pane(&id, false, true, window, cx);
                }
            }))
            .on_action(cx.listener({
                let id = row.id.clone();
                move |view, _: &PanePageDown, window, cx| {
                    view.scroll_pane(&id, true, true, window, cx);
                }
            }))
            .child(card);
        if within {
            pane = pane.border_color(ring);
        }
        pane = match shape {
            // The drawing's column: 860, with prose in it no wider than it is read at.
            Shape::Single => pane
                .w_full()
                .max_w(t.cockpit.column_width)
                .mx_auto()
                .flex_shrink_0()
                .when(!starting, |pane| pane.flex_grow(1.)),
            Shape::Column => pane.flex_1().min_h(t.layout.pane_min_height),
            // Never shorter than its parts need, and as tall as the page has room
            // for: in a narrow, tall pane its agent can be watched at work.
            Shape::Open => pane.w_full().flex_grow(1.).flex_shrink_0(),
        };
        pane.into_any_element()
    }

    /// What the agent wrote and did, newest last, as the drawing's chat: a
    /// reply under its round mark and name, what the person told it as a
    /// bubble at the far side, a run of steps as one line that opens, and what
    /// Sovra says happened with a mark before it. All of it can be scrolled
    /// and selected.
    fn pane_tail(&mut self, row: &SessionRow, room: Room, cx: &mut Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        let view = self.pane_view(&row.id, cx);
        let (rows, scroll) = (view.rows.clone(), view.scroll.clone());
        let (older, loading) = (view.older, view.loading);
        let (latest, problem) = (view.latest.clone(), view.problem.clone());
        // What the person wrote while it works, which it has not read yet.
        let queued: Vec<(u64, SharedString)> = self
            .shell
            .upgrade()
            .and_then(|shell| {
                shell.read(cx).state.code.inbox.get(&row.id).map(|waiting| {
                    waiting
                        .iter()
                        .map(|message| (message.id, visible(&message.text).into_owned().into()))
                        .collect()
                })
            })
            .unwrap_or_default();
        let label = if latest.is_empty() {
            format!("Nothing from {} yet", row.title)
        } else {
            format!("Latest from {}: {latest}", row.title)
        };
        let mut body = v_flex().w_full().min_w_0().gap(t.cockpit.gap_small);
        if older > 0 {
            let words = if older == 1 {
                "1 earlier line is in its conversation. Open it to read it.".to_owned()
            } else {
                format!("{older} earlier lines are in its conversation. Open it to read them.")
            };
            body = body.child(talk_rows::quiet(
                room,
                talk_rows::quiet_words(words.clone(), cx)
                    .id(SharedString::from(format!(
                        "code-agent-tail-earlier-{}",
                        row.id
                    )))
                    .test_support()
                    .role(Role::Note)
                    .aria_label(words),
                cx,
            ));
        }
        if let Some(problem) = problem {
            body = body.child(talk_rows::quiet(
                room,
                talk_rows::quiet_words(problem.clone(), cx)
                    .id(SharedString::from(format!(
                        "code-agent-tail-problem-{}",
                        row.id
                    )))
                    .test_support()
                    .role(Role::Alert)
                    .aria_label(problem)
                    .text_color(cx.theme().danger),
                cx,
            ));
        } else if rows.is_empty() {
            let words = if loading {
                "Loading the conversation…"
            } else if !row.asks.is_empty() {
                "What it waits for is below."
            } else if row.state == AgentState::Working {
                "Nothing written yet."
            } else {
                "Nothing here yet. Send it a message below to start it."
            };
            body = body.child(talk_rows::quiet(
                room,
                talk_rows::quiet_words(words, cx)
                    .id(SharedString::from(format!(
                        "code-agent-tail-empty-{}",
                        row.id
                    )))
                    .test_support()
                    .role(Role::Status)
                    .aria_label(words),
                cx,
            ));
        }
        for line in rows.iter() {
            body = body.child(Self::pane_row(row, room, line, cx));
        }
        // After everything it has read: the edge says they wait, and so do the
        // words over them.
        for (id, text) in queued {
            body = body.child(talk_rows::own(
                format!("code-agent-queued-{}-{id}", row.id),
                QUEUED,
                talk_rows::plain_words(
                    SharedString::from(format!("code-agent-queued-{}-{id}-words", row.id)),
                    text,
                ),
                true,
                cx,
            ));
        }
        // The lines stand in a layer over the tail's room, so however many there
        // are they scroll inside it and never make the pane, or its row, taller.
        let lines = div()
            .id(SharedString::from(format!("code-agent-tail-{}", row.id)))
            .test_support()
            .role(Role::Log)
            .aria_label(label)
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&scroll)
            .child(body);
        // The room takes what its pane has left, in a row of panes and in the open
        // one of a folded page alike.
        div()
            .relative()
            .w_full()
            .min_w_0()
            .flex_1()
            .min_h(t.layout.pane_tail_min_height)
            .child(lines)
            .into_any_element()
    }

    /// One row of a pane's tail, drawn from the chat kit's pieces.
    fn pane_row(
        row: &SessionRow,
        room: Room,
        line: &PaneRow,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        match line {
            PaneRow::Line { line, you, lead } => {
                let words = ("code-agent-line", line.key);
                match (line.kind, *you) {
                    (TailKind::Message, true) => talk_rows::own(
                        format!("code-agent-own-{}-{}", row.id, line.key),
                        format!("You to {}", tag(row)),
                        talk_rows::plain_words(words, line.text.clone()),
                        false,
                        cx,
                    ),
                    // What another session wrote to this one says who wrote it
                    // in its own first words: it stays at the near side.
                    (TailKind::Message, false) => talk_rows::reply(
                        room,
                        None,
                        talk_rows::reply_words(words, line.text.clone(), cx),
                        cx,
                    ),
                    (TailKind::Reply | TailKind::Question { .. }, _) => {
                        let caption = lead.then(|| {
                            let who = match &row.model {
                                Some(model) => format!("{} · {model}", row.who),
                                None => row.who.clone(),
                            };
                            talk_rows::Caption {
                                key: format!("code-agent-said-{}-{}", row.id, line.key).into(),
                                engine: row.engine.clone(),
                                lead: match row.number {
                                    Some(number) => format!("#{number} {who}"),
                                    None => who,
                                }
                                .into(),
                                // No time: a tail's entry has none.
                                rest: row.title.clone().into(),
                            }
                        });
                        talk_rows::reply(
                            room,
                            caption,
                            talk_rows::reply_words(words, line.text.clone(), cx),
                            cx,
                        )
                    }
                    (TailKind::Note { error }, _) => talk_rows::event(
                        room,
                        SharedString::from(format!("code-agent-event-{}-{}", row.id, line.key)),
                        error,
                        talk_rows::plain_words(words, line.text.clone()),
                        cx,
                    )
                    .into_any_element(),
                    // A step that is not over stands alone on the rail. One that
                    // waits has the waiting colour, and its words say it waits.
                    (TailKind::Step(state), _) => {
                        let step = design::step_row(
                            None,
                            talk_rows::plain_words(words, line.text.clone()),
                            None,
                            false,
                            cx,
                        );
                        let step = match state {
                            StepState::Failed => step.text_color(cx.theme().danger),
                            StepState::Waiting => step.text_color(cx.theme().warning),
                            StepState::Running | StepState::Done | StepState::NotRun => step,
                        };
                        talk_rows::steps(room, [step.into_any_element()], cx)
                    }
                }
            }
            PaneRow::Steps {
                first,
                words,
                failed,
                steps,
            } => {
                let (id, first) = (row.id.clone(), *first);
                let fold = talk_rows::steps_fold(
                    format!("code-agent-steps-{}-{first}", row.id),
                    steps.is_some(),
                    words,
                    *failed,
                    cx,
                )
                .on_click(cx.listener(move |view, _, _, cx| {
                    view.toggle_pane_steps(&id, first, cx);
                }));
                let list = steps.as_deref().map(|steps| {
                    talk_rows::steps_list(
                        SharedString::from(format!("code-agent-steps-open-{}-{first}", row.id)),
                        steps,
                        cx,
                    )
                });
                talk_rows::steps(
                    room,
                    std::iter::once(fold.into_any_element()).chain(list),
                    cx,
                )
            }
        }
    }

    /// Everything the agent waits for, whole: it wraps, and scrolls in its own
    /// room when it is long, so a step is never allowed on its first words alone.
    fn pane_request(
        &mut self,
        row: &SessionRow,
        ask: &AgentAsk,
        shape: Shape,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let whole = ask.whole();
        let (changes, rest) = self.waiting_change(row, ask, cx).unzip();
        let scroll = self.pane_view(&row.id, cx).request.clone();
        // Some of it is below what shows: said in words, with how to read it.
        let more = more_below(
            &scroll,
            t.layout.control_height.to_pixels(window.rem_size()),
        );
        // A step's own words look like what they are, and Sovra's note on why it asks
        // is apart from them: neither passes for the other.
        let step = matches!(ask, AgentAsk::Step { .. });
        // A step leads with one plain sentence; the exact step is behind Show details,
        // and opens by itself when something in it is hidden.
        let details_key = format!("details:{}:{}", row.id, ask.call_id());
        let warns = changes.is_some()
            || whole.len() > 80
            || whole.contains('\n')
            || sovra_core::code::visible::hides_something(&whole);
        let details = !step || warns != self.expanded.contains(&details_key);
        let mut request = v_flex()
            .w_full()
            .min_w_0()
            .flex_shrink_0()
            .gap(t.space.compact)
            .pt(t.space.compact)
            .border_t_1()
            .border_color(t.material_border)
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .items_center()
                    .gap(t.space.small)
                    .child(
                        Icon::new(IconName::BellRing)
                            .small()
                            .flex_shrink_0()
                            .text_color(cx.theme().warning),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .sovra_text(TextRole::SectionTitle, cx)
                            .whitespace_normal()
                            .child(match ask {
                                AgentAsk::Step { .. } => format!("Needs you: {}", ask.headline()),
                                AgentAsk::Question { .. } => {
                                    "Needs you: it has a question".to_owned()
                                }
                            }),
                    ),
            )
            .children(
                ask.why()
                    .map(|why| note(format!("code-agent-why-{}", row.id), why.to_owned(), cx)),
            )
            .children(step.then(|| {
                let key = details_key.clone();
                h_flex().w_full().min_w_0().child(
                    design::button(
                        SharedString::from(format!("code-agent-details-{}", row.id)),
                        if details {
                            plain::HIDE_DETAILS
                        } else {
                            plain::SHOW_DETAILS
                        },
                        cx,
                    )
                    .ghost()
                    .small()
                    .icon(if details {
                        IconName::ChevronDown
                    } else {
                        IconName::ChevronRight
                    })
                    .accessibility_label(format!(
                        "{} of what {} asks",
                        if details {
                            plain::HIDE_DETAILS
                        } else {
                            plain::SHOW_DETAILS
                        },
                        row.title
                    ))
                    .on_click(cx.listener(move |view, _, _, cx| {
                        if !view.expanded.remove(&key) {
                            view.expanded.insert(key.clone());
                        }
                        cx.notify();
                    })),
                )
            }))
            .when(details, |request| {
                request.child(
                    div()
                        .id(SharedString::from(format!("code-agent-request-{}", row.id)))
                        .test_support()
                        .role(Role::Note)
                        .aria_label(whole.clone())
                        .w_full()
                        .min_w_0()
                        .max_h(match shape {
                            Shape::Column => t.layout.pane_request_column_max_height,
                            Shape::Open | Shape::Single => t.layout.pane_request_max_height,
                        })
                        .overflow_y_scroll()
                        .track_scroll(&scroll)
                        .whitespace_normal()
                        .map(|room| {
                            if step {
                                room.rounded(t.radius.small)
                                    .bg(t.code_background)
                                    .p(t.space.compact)
                                    .font_family(cx.theme().mono_font_family.clone())
                                    .sovra_text(TextRole::Caption, cx)
                            } else {
                                room.sovra_text(TextRole::Body, cx)
                            }
                        })
                        .child(whole)
                        .children(changes),
                )
            })
            .children((details && more).then(|| {
                note(
                    format!("code-agent-request-more-{}", row.id),
                    MORE.to_owned(),
                    cx,
                )
            }))
            .children(rest.flatten())
            .child(self.ask_actions("card", row, ask, cx));
        if row.asks.len() > 1 {
            request = request.child(caption(
                format!("{} more after this", row.asks.len() - 1),
                cx,
            ));
        }
        request.into_any_element()
    }

    /// What a waiting step would change, file by file, as the conversation shows it. It
    /// scrolls with the words above it, so one set of keys reads all of it. The second
    /// part says which files were left out and stays in view beside the answers.
    pub(super) fn waiting_change(
        &self,
        row: &SessionRow,
        ask: &AgentAsk,
        cx: &mut Context<Self>,
    ) -> Option<(AnyElement, Option<AnyElement>)> {
        let t = design::tokens(cx);
        let transcript = self
            .shell
            .upgrade()?
            .read(cx)
            .state
            .code
            .transcripts
            .shared(&row.id)?;
        let call = transcript
            .asking()
            .find(|call| call.call_id == ask.call_id())?;
        call.change.as_ref()?;
        let mut files = v_flex()
            .w_full()
            .min_w_0()
            .pt(t.space.small)
            .gap(t.space.small);
        let (mut lines, mut left_out) = (0, 0);
        for (index, change) in call.changes().enumerate() {
            lines += change.lines.len();
            if index > 0 && lines > MAX_CHANGE_LINES {
                left_out += 1;
                continue;
            }
            files = files.child(
                v_flex()
                    .id(SharedString::from(format!(
                        "code-agent-change-{}-{index}",
                        row.id
                    )))
                    .test_support()
                    .role(Role::Figure)
                    .aria_label(readout::change_text(change))
                    .w_full()
                    .min_w_0()
                    .gap(t.space.compact)
                    .child(caption(
                        format!(
                            "{} · +{} −{}",
                            visible(&change.path),
                            change.added,
                            change.removed
                        ),
                        cx,
                    ))
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .rounded(t.radius.small)
                            .bg(t.code_background)
                            .py(t.space.compact)
                            .font_family(cx.theme().mono_font_family.clone())
                            .text_size(cx.theme().mono_font_size)
                            .child(transcript::diff_rows(change, cx)),
                    ),
            );
        }
        let notes = call.change_notes();
        let notes = (!notes.is_empty()).then(|| {
            note(
                format!("code-agent-change-notes-{}", row.id),
                notes.join(" "),
                cx,
            )
        });
        let more_files = (left_out > 0).then(|| {
            let words = if left_out == 1 {
                "1 more file changes. Open it to see them all.".to_owned()
            } else {
                format!("{left_out} more files change. Open it to see them all.")
            };
            let id = row.id.clone();
            h_flex()
                .w_full()
                .min_w_0()
                .flex_wrap()
                .items_center()
                .gap(t.space.small)
                .child(
                    caption(words.clone(), cx)
                        .id(SharedString::from(format!(
                            "code-agent-change-rest-{}",
                            row.id
                        )))
                        .test_support()
                        .role(Role::Note)
                        .aria_label(words),
                )
                .child(
                    design::button(
                        format!("code-agent-change-open-{}", row.id),
                        "See every file",
                        cx,
                    )
                    .small()
                    .accessibility_label(format!("Open {} to see every file", row.title))
                    .on_click(cx.listener(move |view, _, _, cx| view.open_agent(&id, cx))),
                )
                .into_any_element()
        });
        let rest = (notes.is_some() || more_files.is_some()).then(|| {
            v_flex()
                .w_full()
                .min_w_0()
                .gap(t.space.compact)
                .children(notes)
                .children(more_files)
                .into_any_element()
        });
        Some((files.into_any_element(), rest))
    }

    /// The pane's own message box: the glass pill with who the words are for,
    /// the words, and the round arrow. It holds the same draft as the agent's
    /// conversation does, so nothing typed here is lost by opening it.
    fn pane_box(
        &self,
        row: &SessionRow,
        draft: &Entity<TextareaState>,
        shape: Shape,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let id = row.id.clone();
        let input = draft.clone();
        let waiting = self
            .shell
            .upgrade()
            .and_then(|shell| shell.read(cx).state.code.inbox.get(&row.id).map(Vec::len))
            .unwrap_or_default();
        let note = match (waiting, row.running) {
            (0, false) => None,
            (0, true) => Some("It reads a message when its current step ends.".to_owned()),
            (1, _) => Some("1 message is waiting for it.".to_owned()),
            (waiting, _) => Some(format!("{waiting} messages are waiting for it.")),
        };
        let focused = draft.read(cx).focus_handle(cx).is_focused(window);
        let blank = draft.read(cx).value().trim().is_empty();
        // Among several panes the number alone: a whole name would leave no
        // room to type in a pane that narrow.
        let name = match (shape, row.number) {
            (Shape::Column, Some(number)) => format!("#{number}"),
            (Shape::Column, None) | (Shape::Single | Shape::Open, _) => tag(row),
        };
        let chip = design::message_chip(
            SharedString::from(format!("code-agent-to-{}", row.id)),
            design::ChipKind::To,
            Some("To"),
            name,
            cx,
        );
        let field = div()
            .id(SharedString::from(format!("code-agent-draft-{}", row.id)))
            .test_support()
            .w_full()
            .min_w_0()
            .child(
                Textarea::new(draft)
                    .aria_label(format!("Message for {}", row.title))
                    // The pill is the box: the words have no edge of their own.
                    .appearance(false)
                    .bordered(false)
                    .w_full(),
            );
        // It can be pressed with nothing written, as before: the page then says
        // what is missing.
        let send = design::send_button_pressable(format!("code-agent-send-{}", row.id), !blank, cx)
            .accessibility_label(format!("Send to {}", row.title))
            .tooltip("Send this message to the session (Enter)")
            .on_click(cx.listener(move |view, _, window, cx| {
                let prompt = input.read(cx).value().to_string();
                view.submit(&id, prompt, window, cx);
            }));
        v_flex()
            .w_full()
            .min_w_0()
            .flex_shrink_0()
            .gap(t.space.hair)
            .child(talk_rows::pill(
                SharedString::from(format!("code-agent-box-{}", row.id)),
                focused,
                chip,
                field,
                Some(send),
                cx,
            ))
            .children(self.goal_choice_panel("card", &row.id, cx))
            .children(note.map(|note| {
                talk_rows::quiet_words(note.clone(), cx)
                    .flex_none()
                    .w_full()
                    .id(SharedString::from(format!("code-agent-waiting-{}", row.id)))
                    .test_support()
                    .role(Role::Status)
                    .aria_label(note)
            }))
            .into_any_element()
    }

    /// The facts in a line, and what can be done with the agent besides opening it.
    fn pane_foot(&self, row: &SessionRow, own_screen: bool, cx: &mut Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        let mut facts = Vec::new();
        if let Some((done, total)) = row.plan {
            facts.push(format!("{done} of {total} steps done"));
        }
        match row.files {
            0 => {}
            1 => facts.push("1 file changed".to_owned()),
            files => facts.push(format!("{files} files changed")),
        }
        // How much it asks, the same words as under its message box and in More.
        // Asking first is how every agent starts, so only another mode is said.
        // A program in its own screen asks in its own way: Sovra's mode is not its.
        if let Some(mode) = row
            .mode
            .filter(|mode| !own_screen && *mode != PermissionMode::Manual)
        {
            facts.push(mode.label().to_owned());
        }
        facts.extend(
            row.last_active
                .map(|at| sovra_core::notifications::when(crate::notifications_view::now(), at)),
        );
        let mut foot = h_flex()
            .w_full()
            .min_w_0()
            .flex_shrink_0()
            .flex_wrap()
            .items_center()
            .gap(t.space.compact)
            .child(
                div()
                    .flex_1()
                    .flex_basis(t.layout.card_min_width)
                    .min_w_0()
                    .children((!facts.is_empty()).then(|| {
                        let facts = facts.join(" · ");
                        caption(facts.clone(), cx)
                            .id(SharedString::from(format!("code-agent-facts-{}", row.id)))
                            .test_support()
                            .role(Role::Note)
                            .aria_label(facts)
                    })),
            );
        if self.may_add_terminal(&row.id, cx) {
            let id = row.id.clone();
            foot = foot.child(
                design::button(format!("code-agent-terminal-{}", row.id), "Terminal", cx)
                    .small()
                    .ghost()
                    .icon(IconName::SquareTerminal)
                    .accessibility_label(format!("Open a terminal beside {}", row.title))
                    .tooltip("Your own command line in this session's folder, beside it.")
                    .on_click(cx.listener(move |view, _, _, cx| {
                        view.open_terminal_pane(&id, cx);
                    })),
            );
        }
        match row.state {
            // An agent that waits is still at work: it can be stopped too.
            AgentState::Working | AgentState::NeedsYou => {
                let id = row.id.clone();
                foot = foot.child(
                    design::button(format!("code-agent-stop-{}", row.id), "Stop", cx)
                        .small()
                        .ghost()
                        .icon(IconName::Square)
                        .accessibility_label(format!("Stop {}", row.title))
                        .on_click(cx.listener(move |view, _, _, cx| {
                            view.dispatch(
                                CodeCommand::Stop {
                                    session_id: id.clone(),
                                },
                                cx,
                            );
                        })),
                );
            }
            AgentState::Finished | AgentState::Stuck | AgentState::Quiet => {
                let id = row.id.clone();
                let bring = (row.copy == OwnCopy::ToBringIn)
                    .then(|| Self::bring_in_button("card", &row.id, &row.title, cx));
                foot = foot.children(bring).child(
                    design::button(format!("code-agent-archive-{}", row.id), "Archive", cx)
                        .small()
                        .ghost()
                        .accessibility_label(format!("Archive {}", row.title))
                        .tooltip("Put it away. Its work and conversation stay.")
                        .disabled(self.pending.is_some())
                        .on_click(cx.listener(move |view, _, _, cx| {
                            view.send(
                                CodeCommand::Archive {
                                    session_id: id.clone(),
                                },
                                cx,
                            );
                        })),
                );
            }
        }
        foot.into_any_element()
    }
}

#[cfg(test)]
#[path = "panes_follow_tests.rs"]
mod follow_tests;
