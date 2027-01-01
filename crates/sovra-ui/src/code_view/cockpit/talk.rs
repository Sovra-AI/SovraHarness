//! The conversation under the card: what the session in front was told and what
//! it wrote, as compact rows. A run of steps is one row that opens; the request
//! the card shows is not repeated here; what a command printed is never drawn.
//!
//! It is drawn from the session's live tail, which Sovra keeps for every
//! session without opening it. Each session has its own reading place: someone
//! who scrolled up is left there, someone at the end sees new lines.

use std::rc::Rc;

use super::*;
use crate::code_view::agents::caption;
use crate::code_view::panes::{TailLine, keep_place};
use gpui_kit::component::button::ButtonVariants;
use sovra_core::code::cockpit::{TalkRow, fold, steps_words, talk as texts};
use sovra_core::code::tail::{StepState, TailEntry, TailKind, pane_markdown};

/// Rows of a conversation the Cockpit draws; the rest are in the full one.
const MAX_ROWS: usize = 60;

/// One session's conversation as the Cockpit keeps it between frames.
pub(super) struct Talk {
    scroll: ScrollHandle,
    /// The newest row is kept in view. Off while the reader has scrolled up.
    pub(super) follow: bool,
    /// Where it was scrolled to on the last frame.
    last_offset: gpui_kit::Pixels,
    /// The runs of steps that are open, by the number of their first step.
    open: BTreeSet<usize>,
    /// The tail these rows were made from; they are made again when it moves.
    revision: Option<u64>,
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
            revision: None,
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
    /// A message, a reply, a note or a step that stands alone.
    Line {
        line: TailLine,
        /// The person wrote it, not another session.
        you: bool,
        /// Only part of it is kept here.
        clipped: bool,
    },
    /// A run of steps that are over.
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
}

fn line_of(key: usize, entry: &TailEntry) -> TailLine {
    TailLine {
        key,
        kind: entry.kind,
        text: pane_markdown(entry.kind, &entry.words()).into(),
    }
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

    /// Brings the rows of `id`'s conversation up to date with its tail and
    /// keeps its reader's place.
    fn cockpit_sync_talk(&mut self, id: &str, window: &Window, cx: &mut Context<Self>) {
        let slack = design::tokens(cx)
            .layout
            .control_height
            .to_pixels(window.rem_size());
        let Some(shell) = self.shell.upgrade() else {
            return;
        };
        let state = &shell.read(cx).state.code;
        let talk = self.cockpit.talks.entry(id.to_owned()).or_default();
        let tail = state.tails.get(id);
        let answers = tail.map_or(0, |tail| tail.peeks);
        talk.again.take_if(|asked| *asked != answers);
        talk.loading = state.wants_peek(id) || talk.again.is_some();
        talk.problem = tail.and_then(|tail| tail.problem.clone());
        keep_place(&talk.scroll, &mut talk.follow, &mut talk.last_offset, slack);
        let revision = tail.map(sovra_core::code::tail::LiveTail::revision);
        if talk.revision == revision && revision.is_some() {
            return;
        }
        talk.revision = revision;
        let Some(tail) = tail else {
            talk.rows = Rc::from(Vec::new());
            talk.earlier = false;
            talk.latest = SharedString::default();
            return;
        };
        let dropped = tail.dropped();
        let entries: Vec<&TailEntry> = tail.entries().collect();
        let folded = fold(tail);
        let skip = folded.len().saturating_sub(MAX_ROWS);
        // Where each row's first entry stands among what the tail keeps.
        let mut at = 0;
        let mut rows = Vec::with_capacity(folded.len() - skip);
        for (index, row) in folded.iter().enumerate() {
            let here = at;
            at += match row {
                TalkRow::Entry(_) | TalkRow::WaitingAbove(_) => 1,
                TalkRow::Steps { count, .. } => *count,
            };
            if index < skip {
                continue;
            }
            rows.push(match row {
                TalkRow::Entry(entry) => Row::Line {
                    line: line_of(dropped + here, entry),
                    you: entry.kind == TailKind::Message
                        && !state.board.is_from_an_agent(&entry.text),
                    clipped: entry.clipped,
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
                            .skip(here)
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
            });
        }
        talk.latest = folded
            .iter()
            .rev()
            .find_map(|row| match row {
                TalkRow::Entry(entry) => Some(entry.words()),
                TalkRow::Steps {
                    count,
                    last,
                    failed,
                    ..
                } => Some(steps_words(*count, last, *failed)),
                TalkRow::WaitingAbove(_) => None,
            })
            .unwrap_or_default()
            .into();
        talk.earlier = skip > 0 || dropped > 0;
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
        talk.revision = None;
        cx.notify();
    }

    /// The conversation of the session in front, under its heading.
    ///
    /// Where the page has room the rows scroll in a room of their own, so the
    /// message box under them stays in reach. In a `low` room nothing is
    /// pinned: the rows are as tall as they are and the page is the one scroll.
    pub(super) fn cockpit_talk(
        &mut self,
        front: &Front,
        low: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        self.cockpit_sync_talk(&front.id, window, cx);
        let talk = self.cockpit.talks.entry(front.id.clone()).or_default();
        let (rows, scroll) = (talk.rows.clone(), talk.scroll.clone());
        let (earlier, loading) = (talk.earlier, talk.loading);
        let (latest, problem) = (talk.latest.clone(), talk.problem.clone());
        let heading = format!("Conversation · only {}", front.name);
        let head = h_flex()
            .id("code-cockpit-talk")
            .test_support()
            .role(Role::Heading)
            .aria_label(heading)
            .w_full()
            .min_w_0()
            .flex_shrink_0()
            .items_center()
            .gap(t.space.small)
            .sovra_text(TextRole::Caption, cx)
            .child(
                div()
                    .flex_shrink_0()
                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                    .child("Conversation"),
            )
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_color(t.text_secondary)
                    .child(format!("only {}", front.name)),
            );
        let mut body = v_flex().w_full().min_w_0().gap(t.space.compact);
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
        if loading && (rows.is_empty() || problem.is_some()) {
            body = body.child(
                caption(texts::LOADING, cx)
                    .id("code-cockpit-talk-empty")
                    .test_support()
                    .role(Role::Status)
                    .aria_label(texts::LOADING),
            );
        } else if let Some(problem) = problem {
            body = body.child(Self::cockpit_talk_problem(front, &problem, cx));
        } else if rows.is_empty() {
            body = body.child(
                caption(texts::NOTHING_SAID, cx)
                    .id("code-cockpit-talk-empty")
                    .test_support()
                    .role(Role::Status)
                    .aria_label(texts::NOTHING_SAID),
            );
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
                // Rows of one session never take the place of another's.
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
                .min_h(t.cockpit.talk_min_height)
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
            .gap(t.space.compact)
            .child(head)
            .child(room)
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
            .w_full()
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

    fn cockpit_talk_row(front: &Front, row: &Row, cx: &mut Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        let session_id = front.id.as_str();
        match row {
            Row::Line { line, you, clipped } => v_flex()
                .w_full()
                .min_w_0()
                // What is said is prose: on a wide page a line of it is no
                // longer than one is read at, though the column is wider.
                .max_w(t.chat.column_width)
                .gap(t.space.hair)
                .children(you.then(|| {
                    div()
                        .sovra_text(TextRole::Caption, cx)
                        .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                        .text_color(t.text_secondary)
                        .child("You")
                }))
                .child(Self::tail_line(line, cx))
                .items_start()
                .children(clipped.then(|| {
                    // What names a way on is the way on: the rest of a long
                    // reply is one press from the line that says it is cut.
                    let id = session_id.to_owned();
                    design::button(
                        format!("code-cockpit-clipped-{}", line.key),
                        texts::CLIPPED,
                        cx,
                    )
                    .small()
                    .ghost()
                    .accessibility_label(format!(
                        "{}. It opens the full conversation of {}",
                        texts::CLIPPED,
                        front.name
                    ))
                    .on_click(cx.listener(move |view, _, _, cx| {
                        view.open_agent(&id, cx);
                    }))
                }))
                .into_any_element(),
            Row::Steps {
                first,
                words,
                steps,
            } => {
                let open = steps.is_some();
                let (id, first) = (session_id.to_owned(), *first);
                let fold = design::button(format!("code-cockpit-steps-{first}"), "", cx)
                    .small()
                    .ghost()
                    .h_auto()
                    .max_w_full()
                    .icon(if open {
                        IconName::ChevronDown
                    } else {
                        IconName::ChevronRight
                    })
                    .accessibility_label(format!(
                        "{words}. {}",
                        if open {
                            "Hide the steps"
                        } else {
                            "Show the steps"
                        }
                    ))
                    .toggled(open)
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .sovra_text(TextRole::Caption, cx)
                            .text_color(t.text_secondary)
                            .child(words.clone()),
                    )
                    .on_click(cx.listener(move |view, _, _, cx| {
                        view.cockpit_toggle_steps(&id, first, cx);
                    }));
                v_flex()
                    .w_full()
                    .min_w_0()
                    .items_start()
                    .gap(t.space.hair)
                    .child(fold)
                    .children(steps.as_ref().map(|steps| {
                        v_flex()
                            .id(SharedString::from(format!(
                                "code-cockpit-steps-open-{first}"
                            )))
                            .test_support()
                            .role(Role::List)
                            .aria_label(format!("The steps: {}", steps.len()))
                            .w_full()
                            .min_w_0()
                            .pl(t.space.medium)
                            .gap(t.space.hair)
                            .children(steps.iter().map(|(step, failed)| {
                                caption(step.clone(), cx)
                                    .when(*failed, |line| line.text_color(cx.theme().danger))
                            }))
                    }))
                    .into_any_element()
            }
            Row::Above => caption(texts::WAITING_ABOVE, cx)
                .id("code-cockpit-talk-above")
                .test_support()
                .role(Role::Note)
                .aria_label(texts::WAITING_ABOVE)
                .into_any_element(),
        }
    }
}

#[cfg(test)]
#[path = "talk_tests.rs"]
mod tests;
