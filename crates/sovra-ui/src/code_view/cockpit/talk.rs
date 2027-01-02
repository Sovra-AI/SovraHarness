//! The conversation under the card, as the drawing's chat: every session of
//! the project in time order, or the one in front alone.
//!
//! The session in front is read in full: what it wrote under its mark and its
//! name, what the person told it as a bubble at the far side, a run of steps
//! as one row that opens. Every other session is one line that shows it when
//! pressed. The request the card shows is not repeated here; what a command
//! printed is never drawn; a time stands only where one was recorded.
//!
//! The rows are `sovra_core::code::cockpit::timeline`, made again only when a
//! conversation moved. Each session in front has its own reading place:
//! someone who scrolled up is left there, someone at the end sees new lines.
//! The rows themselves are drawn in `talk_rows.rs`.

use std::hash::{DefaultHasher, Hash as _, Hasher as _};
use std::rc::Rc;

use super::*;
use crate::code_view::agents::caption;
use crate::code_view::panes::{TailLine, keep_place};
use gpui_kit::component::button::ButtonVariants;
use sovra_core::code::cockpit::{Row as Told, TalkRow, steps_words, talk as texts};
use sovra_core::code::tail::{LiveTail, StepState, TailEntry, TailKind, pane_markdown};

#[path = "talk_rows.rs"]
mod draw;

/// Rows of the session in front the Cockpit draws; the rest are in its full
/// conversation.
const MAX_ROWS: usize = 60;
/// Lines of other sessions among them, the newest.
const MAX_OTHERS: usize = 60;

/// Whose conversation is shown: every session's, or the one in front alone.
/// It is kept for the project it was chosen in.
#[derive(Default)]
pub(super) struct Chosen {
    only: bool,
    project: Option<String>,
}

/// What a session's rows were made from; they are made again when it differs.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Stamp {
    only: bool,
    /// Every conversation that is shown, as one number that moves when any of
    /// them does.
    revisions: u64,
    tails: usize,
    /// How the sessions are named.
    seats: u64,
    /// The conversation of the session in front, if it has one: it moves the
    /// rows even where that session is not among the seats.
    own: Option<u64>,
    /// The person's clock is known, so a recorded time can be written.
    clock: bool,
}

/// One session's conversation as the Cockpit keeps it between frames.
pub(super) struct Talk {
    scroll: ScrollHandle,
    /// The newest row is kept in view. Off while the reader has scrolled up.
    pub(super) follow: bool,
    /// Where it was scrolled to on the last frame.
    last_offset: gpui_kit::Pixels,
    /// The runs of steps that are open, by the number of their first step.
    open: BTreeSet<usize>,
    /// What these rows were made from.
    stamp: Option<Stamp>,
    rows: Rc<[Row]>,
    /// Older entries are not drawn here.
    earlier: bool,
    /// The saved conversation was asked for and has not arrived.
    loading: bool,
    problem: Option<String>,
    /// The saved conversation was asked for again after it could not be read,
    /// and how many answers the session had then: the next one ends the wait.
    again: Option<u32>,
    /// The newest row in plain words, for a screen reader and for tests.
    latest: SharedString,
}

impl Default for Talk {
    fn default() -> Self {
        Self {
            scroll: ScrollHandle::new(),
            follow: true,
            last_offset: gpui_kit::Pixels::ZERO,
            open: BTreeSet::new(),
            stamp: None,
            rows: Rc::from(Vec::new()),
            earlier: false,
            loading: false,
            problem: None,
            again: None,
            latest: SharedString::default(),
        }
    }
}

/// One row, ready to draw.
#[derive(Clone)]
enum Row {
    /// Of the session in front: a message, a reply, a note or a step that
    /// stands alone.
    Line {
        line: TailLine,
        /// The person wrote it, not another session.
        you: bool,
        /// Only part of it is kept here.
        clipped: bool,
        /// When, on the person's clock, if that was recorded.
        at: Option<SharedString>,
    },
    /// Of the session in front: a run of steps that are over.
    Steps {
        first: usize,
        /// "Took 11 steps · last: Ran npm test".
        words: String,
        /// One line per step while the run is open: its words, and whether it
        /// did not work.
        steps: Option<Vec<(SharedString, bool)>>,
    },
    /// The step or question the card shows.
    Above,
    /// Another session's entry, or run of steps, in one line.
    Other {
        session: String,
        /// Its number among every entry, which names the row.
        seq: u64,
        engine: Option<String>,
        /// "#5 dark-mode", or "You to #5 dark-mode".
        who: SharedString,
        /// "#5 Claude": who a press shows.
        name: SharedString,
        line: SharedString,
        at: Option<SharedString>,
    },
    /// Words over the rows whose time was not recorded.
    Divider(&'static str),
}

fn line_of(key: usize, entry: &TailEntry) -> TailLine {
    TailLine {
        key,
        kind: entry.kind,
        text: pane_markdown(entry.kind, &entry.words()).into(),
    }
}

/// How the sessions are named, as one number: a row of another session says
/// its name, so the rows are made again when one changes.
fn named(seats: &[Seat]) -> u64 {
    let mut hasher = DefaultHasher::new();
    for seat in seats {
        (&seat.id, &seat.who, &seat.title, &seat.engine).hash(&mut hasher);
    }
    hasher.finish()
}

impl CodeView {
    /// Whether the person reads something on the Cockpit that is not at its
    /// end: the conversation of the session in front, scrolled up, or a request
    /// on its card with more of it below.
    pub(super) fn cockpit_reading(&self, window: &Window, cx: &App) -> bool {
        let Some(front) = self.cockpit_front() else {
            return false;
        };
        let line = design::tokens(cx)
            .layout
            .control_height
            .to_pixels(window.rem_size());
        self.cockpit
            .talks
            .get(&front)
            .is_some_and(|talk| !talk.follow)
            || self
                .cockpit
                .request
                .as_ref()
                .is_some_and(|room| waiting::more_below(&room.scroll, line))
    }

    /// Whether the conversation shows the session in front alone. Every
    /// session is what a project starts with.
    fn cockpit_only(&mut self) -> bool {
        let chosen = &mut self.cockpit.chosen;
        if chosen.project != self.cockpit.project {
            *chosen = Chosen {
                only: false,
                project: self.cockpit.project.clone(),
            };
        }
        chosen.only
    }

    /// Shows every session's conversation, or the one in front alone. Either
    /// way the reader is at its end, where the newest row is.
    fn cockpit_choose_only(&mut self, only: bool, cx: &mut Context<Self>) {
        if self.cockpit_only() == only {
            return;
        }
        self.cockpit.chosen.only = only;
        if let Some(talk) = self
            .cockpit_front()
            .and_then(|front| self.cockpit.talks.get_mut(&front))
        {
            talk.follow = true;
            talk.scroll.scroll_to_bottom();
        }
        cx.notify();
    }

    /// Brings the rows under the session in front up to date with every
    /// conversation they are made from and keeps its reader's place.
    fn cockpit_sync_talk(
        &mut self,
        id: &str,
        seats: &[Seat],
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let slack = design::tokens(cx)
            .layout
            .control_height
            .to_pixels(window.rem_size());
        let Some(shell) = self.shell.upgrade() else {
            return;
        };
        let only = self.cockpit_only();
        let app = &shell.read(cx).state;
        let state = &app.code;
        let talk = self.cockpit.talks.entry(id.to_owned()).or_default();
        let tail = state.tails.get(id);
        let answers = tail.map_or(0, |tail| tail.peeks);
        talk.again.take_if(|asked| *asked != answers);
        talk.loading = state.wants_peek(id) || talk.again.is_some();
        talk.problem = tail.and_then(|tail| tail.problem.clone());
        keep_place(&talk.scroll, &mut talk.follow, &mut talk.last_offset, slack);
        // Alone, only its own conversation moves its rows; with every session
        // any of them does.
        let shown = |seat: &&Seat| !only || seat.id == id;
        let moving = || {
            seats
                .iter()
                .filter(shown)
                .filter_map(|seat| state.tails.get(&seat.id))
        };
        let zone = app.local_zone.as_ref();
        // Made for a session with no conversation of its own too: with every
        // session shown its rows are the others' lines, and those are not
        // made again on every frame either.
        let stamp = Some(Stamp {
            only,
            revisions: moving().fold(0, |sum, tail| sum.wrapping_add(tail.revision())),
            tails: moving().count(),
            seats: named(seats),
            own: tail.map(LiveTail::revision),
            clock: zone.is_some(),
        });
        if talk.stamp == stamp {
            return;
        }
        talk.stamp = stamp;
        let (told, left_out) = match (only, tail) {
            (true, Some(tail)) => (rules::only(tail), 0),
            (true, None) => (Vec::new(), 0),
            (false, _) => {
                let all = rules::timeline(&state.tails, seats, Some(id), MAX_OTHERS);
                (all.rows, all.left_out)
            }
        };
        let dropped = tail.map_or(0, LiveTail::dropped);
        let entries: Vec<&TailEntry> = tail
            .map(|tail| tail.entries().collect())
            .unwrap_or_default();
        let time = |at: Option<Timestamp>| {
            at.zip(zone)
                .map(|(at, zone)| SharedString::from(rules::clock(at, zone)))
        };
        let own = told
            .iter()
            .filter(|row| matches!(row, Told::Own { .. }))
            .count();
        let skip = own.saturating_sub(MAX_ROWS);
        // How many rows of the session in front were passed, and where the
        // next one's first entry stands among what its tail keeps.
        let (mut passed, mut here) = (0, 0);
        // Said once, over the first row that has no time, if one is drawn.
        let mut untimed = None;
        let mut latest = None;
        let mut rows = Vec::with_capacity(told.len().saturating_sub(skip));
        for row in &told {
            let (row, timed) = match row {
                Told::Divider(words) => {
                    untimed = Some(*words);
                    continue;
                }
                Told::Other(other) => {
                    // What came before the rows that are left out is left out
                    // with them.
                    if passed < skip {
                        continue;
                    }
                    let tag = other.seat.tag();
                    let row = Row::Other {
                        session: other.seat.id.clone(),
                        seq: other.seq,
                        engine: other.seat.engine.clone(),
                        who: if other.from_you {
                            format!("You to {tag}").into()
                        } else {
                            tag.into()
                        },
                        name: other.seat.name.clone().into(),
                        line: other.line.clone().into(),
                        at: time(other.at),
                    };
                    (row, other.at.is_some())
                }
                Told::Own { row, at } => {
                    let start = here;
                    here += match row {
                        TalkRow::Entry(_) | TalkRow::WaitingAbove(_) => 1,
                        TalkRow::Steps { count, .. } => *count,
                    };
                    passed += 1;
                    match row {
                        TalkRow::Entry(entry) => latest = Some(entry.words()),
                        TalkRow::Steps {
                            count,
                            last,
                            failed,
                            ..
                        } => latest = Some(steps_words(*count, last, *failed)),
                        TalkRow::WaitingAbove(_) => {}
                    }
                    if passed <= skip {
                        continue;
                    }
                    let row = match row {
                        TalkRow::Entry(entry) => Row::Line {
                            line: line_of(dropped + start, entry),
                            you: entry.kind == TailKind::Message
                                && !state.board.is_from_an_agent(&entry.text),
                            clipped: entry.clipped,
                            at: time(*at),
                        },
                        TalkRow::Steps {
                            first,
                            count,
                            last,
                            failed,
                        } => Row::Steps {
                            first: *first,
                            words: steps_words(*count, last, *failed),
                            steps: talk.open.contains(first).then(|| {
                                entries
                                    .iter()
                                    .skip(start)
                                    .take(*count)
                                    .map(|step| {
                                        (
                                            step.words().into(),
                                            step.kind == TailKind::Step(StepState::Failed),
                                        )
                                    })
                                    .collect()
                            }),
                        },
                        TalkRow::WaitingAbove(_) => Row::Above,
                    };
                    (row, at.is_some())
                }
            };
            if timed {
                // From here on the rows are in time order.
                untimed = None;
            } else if let Some(words) = untimed.take() {
                rows.push(Row::Divider(words));
            }
            rows.push(row);
        }
        talk.latest = latest.unwrap_or_default().into();
        talk.earlier = skip > 0 || dropped > 0 || left_out > 0;
        talk.rows = Rc::from(rows);
    }

    /// Asks once more for a saved conversation that could not be read. Nothing
    /// is started and nothing on disk changes: it is the same look as before.
    fn cockpit_ask_again(&mut self, session_id: &str, cx: &mut Context<Self>) {
        let answers = self.shell.upgrade().map_or(0, |shell| {
            let tails = &shell.read(cx).state.code.tails;
            tails.get(session_id).map_or(0, |tail| tail.peeks)
        });
        if let Some(talk) = self.cockpit.talks.get_mut(session_id) {
            talk.again = Some(answers);
        }
        self.dispatch(
            CodeCommand::Peek {
                session_id: session_id.to_owned(),
            },
            cx,
        );
        cx.notify();
    }

    /// Opens a run of steps, or closes it again.
    fn cockpit_toggle_steps(&mut self, session_id: &str, first: usize, cx: &mut Context<Self>) {
        let Some(talk) = self.cockpit.talks.get_mut(session_id) else {
            return;
        };
        if !talk.open.remove(&first) {
            talk.open.insert(first);
        }
        // Its rows are made again on the next frame.
        talk.stamp = None;
        cx.notify();
    }

    /// The conversation under the card: its heading with the switch between
    /// every session and the one in front, the rows, and who is next.
    ///
    /// Where the page has room the rows scroll in a room of their own, so the
    /// message box under them stays in reach. In a `low` room nothing is
    /// pinned: the rows are as tall as they are and the page is the one scroll.
    pub(super) fn cockpit_talk(
        &mut self,
        front: &Front,
        shown: &Shown,
        low: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        self.cockpit_sync_talk(&front.id, &shown.seats, window, cx);
        let only = self.cockpit_only();
        let talk = self.cockpit.talks.entry(front.id.clone()).or_default();
        let (rows, scroll) = (talk.rows.clone(), talk.scroll.clone());
        let (earlier, loading) = (talk.earlier, talk.loading);
        let (latest, problem) = (talk.latest.clone(), talk.problem.clone());
        let head = Self::cockpit_talk_head(front, only, cx);
        let mut body = v_flex().w_full().min_w_0().gap(t.cockpit.gap_small);
        if earlier {
            let id = front.id.clone();
            body = body.child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .flex_wrap()
                    .items_center()
                    .gap(t.space.small)
                    .child(
                        caption(texts::EARLIER, cx)
                            .id("code-cockpit-talk-earlier")
                            .test_support()
                            .role(Role::Note)
                            .aria_label(texts::EARLIER)
                            .w_auto()
                            .max_w_full(),
                    )
                    .child(
                        design::button("code-cockpit-talk-open", "Open full conversation", cx)
                            .small()
                            .ghost()
                            .accessibility_label(format!(
                                "Open the full conversation of {}",
                                front.name
                            ))
                            .on_click(cx.listener(move |view, _, _, cx| {
                                view.open_agent(&id, cx);
                            })),
                    ),
            );
        }
        // Said of the session in front; lines of the others may stand under it.
        let nothing = !rows.iter().any(|row| match row {
            Row::Line { .. } | Row::Steps { .. } | Row::Above => true,
            Row::Other { .. } | Row::Divider(_) => false,
        });
        // What is said of the session in front starts where its words do, as
        // every quiet row of it does.
        if loading && (nothing || problem.is_some()) {
            body = body.child(Self::cockpit_talk_inset(
                caption(texts::LOADING, cx)
                    .id("code-cockpit-talk-empty")
                    .test_support()
                    .role(Role::Status)
                    .aria_label(texts::LOADING)
                    .flex_1(),
                cx,
            ));
        } else if let Some(problem) = problem {
            body = body.child(Self::cockpit_talk_inset(
                Self::cockpit_talk_problem(front, &problem, cx),
                cx,
            ));
        } else if nothing {
            body = body.child(Self::cockpit_talk_inset(
                caption(texts::NOTHING_SAID, cx)
                    .id("code-cockpit-talk-empty")
                    .test_support()
                    .role(Role::Status)
                    .aria_label(texts::NOTHING_SAID)
                    .flex_1(),
                cx,
            ));
        }
        for row in rows.iter() {
            body = body.child(Self::cockpit_talk_row(front, row, cx));
        }
        let label = if latest.is_empty() {
            format!("Nothing from {} yet", front.name)
        } else {
            format!("Latest from {}: {latest}", front.name)
        };
        let log = div()
            .id("code-cockpit-conversation")
            .test_support()
            .role(Role::Log)
            .aria_label(label)
            .child(
                // Rows of one session in front never take the place of
                // another's.
                div()
                    .id(SharedString::from(format!(
                        "code-cockpit-talk-of-{}",
                        front.id
                    )))
                    .w_full()
                    .min_w_0()
                    .child(body),
            );
        let room = if low {
            // One scroll for the whole page: a second one inside it, in a room
            // a few lines tall, would be two places to scroll in one glance.
            // Still never less than the room a few rows are read in.
            log.w_full()
                .min_w_0()
                .min_h(t.cockpit.talk_min_height)
                .into_any_element()
        } else {
            // The rows stand in a layer over the conversation's room, so
            // however many there are they scroll inside it and never make the
            // page taller.
            div()
                .relative()
                .w_full()
                .min_w_0()
                .flex_1()
                // All the room left under the card is its own. Only a page
                // with less than a few rows left for it scrolls as a whole.
                .min_h(t.cockpit.talk_floor)
                .child(
                    log.absolute()
                        .top_0()
                        .left_0()
                        .size_full()
                        .overflow_y_scroll()
                        .track_scroll(&scroll),
                )
                .into_any_element()
        };
        v_flex()
            .w_full()
            .min_w_0()
            .when(!low, gpui_kit::Styled::flex_1)
            .gap(t.space.small)
            .child(head)
            .child(room)
            // Who is next leads the row over the message box (`page.rs`).
            .into_any_element()
    }

    /// The saved conversation could not be read: that it could not, why, and
    /// the two ways on. The session itself is untouched, so its card above
    /// still answers it.
    fn cockpit_talk_problem(front: &Front, problem: &str, cx: &mut Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        let (again, open) = (front.id.clone(), front.id.clone());
        v_flex()
            .id("code-cockpit-talk-problem")
            .test_support()
            .role(Role::Alert)
            .aria_label(format!("{} {problem}", texts::NOT_LOADED))
            .flex_1()
            .min_w_0()
            .items_start()
            .gap(t.space.hair)
            .child(caption(texts::NOT_LOADED, cx).text_color(cx.theme().danger))
            .child(caption(problem.to_owned(), cx))
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .flex_wrap()
                    .gap(t.space.small)
                    .pt(t.space.hair)
                    .child(
                        design::button("code-cockpit-talk-retry", "Try again", cx)
                            .small()
                            .icon(IconName::RefreshCw)
                            .accessibility_label(format!(
                                "Try again to load the conversation of {}",
                                front.name
                            ))
                            .tooltip("Read the saved conversation again")
                            .on_click(cx.listener(move |view, _, _, cx| {
                                view.cockpit_ask_again(&again, cx);
                            })),
                    )
                    .child(
                        design::button(
                            "code-cockpit-talk-problem-open",
                            "Open full conversation",
                            cx,
                        )
                        .small()
                        .ghost()
                        .accessibility_label(format!(
                            "Open the full conversation of {}",
                            front.name
                        ))
                        .on_click(cx.listener(move |view, _, _, cx| {
                            view.open_agent(&open, cx);
                        })),
                    ),
            )
            .into_any_element()
    }
}

#[cfg(test)]
#[path = "talk_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "talk_look_tests.rs"]
mod look_tests;

#[cfg(test)]
#[path = "talk_review_tests.rs"]
mod review_tests;
