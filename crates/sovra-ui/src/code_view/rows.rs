//! Keeps a long coding conversation cheap to redraw.
//!
//! A redraw used to lay out and paint every row, seen or not: 150 ms for 300
//! replies. Leaving rows out is not an option, because a paired phone reads the whole
//! conversation, rows out of sight included (`docs/remote-control.md`, "Code on a
//! phone"). So a row far from what is on screen is put away: an empty box as tall as
//! the row was. In a frame that a phone or a testing tool reads, the box also holds what
//! the row told them when it was last drawn. That is taken from the drawn row itself,
//! never described a second time, so the two cannot drift apart.

use std::cell::RefCell;
use std::collections::HashMap;
use std::hash::{Hash as _, Hasher as _};
use std::ops::Range;
use std::rc::Rc;

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::component::text::TextViewState;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::test::{ElementSnapshot, TestQueryExt as _};
use gpui_kit::{
    AnyElement, App, AppContext as _, Bounds, Context, ElementId, Entity, InteractiveElement as _,
    IntoElement as _, ParentElement as _, Pixels, Point, Rems, Role, ScrollHandle, SharedString,
    StatefulInteractiveElement, Styled as _, Subscription, TestSupportExt as _, Toggled, Window,
    div,
};

use super::CodeView;
use crate::design;

/// The conversation's own element: a row's parts are found below it.
pub(super) const CONVERSATION: &str = "code-transcript";

/// Rows drawn again in one frame only because the pane's width or the text size
/// changed. The rest follow in the next frames, so dragging a window's edge stays
/// smooth however long the conversation is.
const REDRAWN_AT_ONCE: usize = 24;

/// The room between two rows: the 5 of the chosen drawing. A message has 5 more
/// above and below it inside its own row, so its measured height holds them.
pub(super) fn space_between(cx: &App) -> Rems {
    design::chat_measures(cx).row_gap
}

/// Which row: an entry by its lasting position, or a run of the helper's housekeeping.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(super) enum RowId {
    Entry(usize),
    Ready(String),
}

/// What the page knows of the rows it has drawn.
#[derive(Clone, Default)]
pub(super) struct Rows(Rc<RefCell<Kept>>);

#[derive(Default)]
struct Kept {
    /// Tests compare what is put away with what is drawn.
    #[cfg(test)]
    everything: bool,
    /// Rows of the last frame that were in sight, and how many of them were blank.
    #[cfg(test)]
    in_sight: (usize, usize),
    /// The text size and font the rows were drawn with.
    type_shape: Option<(Pixels, SharedString)>,
    width: Pixels,
    /// Goes up whenever the width, text size or font changes: a height measured
    /// before that is only a guess.
    shape: u64,
    rows: HashMap<RowId, Row>,
    /// The replies' formatted text, by lasting position. Kept while the conversation
    /// is open, so a row that comes back near is not formatted again.
    texts: HashMap<usize, Text>,
    /// The children of the conversation in this frame, in order.
    slots: Vec<Slot>,
    /// From the top of what scrolls to the first row.
    lead: Pixels,
}

struct Row {
    /// Everything the row's looks depend on besides the pane.
    looks: u64,
    shape: u64,
    height: Pixels,
    /// What it told a phone. Absent until it was drawn out of sight once.
    parts: Option<Rc<[Part]>>,
    /// Whether the last frame drew it in full.
    full: bool,
}

struct Text {
    state: Entity<TextViewState>,
    /// Whether its formatting has arrived: until then the text is empty.
    ready: bool,
    _changed: Subscription,
}

enum Slot {
    /// A child that is not a row: a notice, the plan, the status.
    Other,
    Full {
        id: RowId,
        looks: u64,
        /// Whether it may be put away once it is far from what is on screen.
        settled: bool,
    },
    PutAway {
        id: RowId,
        /// Its height was measured before the pane changed.
        guessed: bool,
    },
}

/// How a row is drawn in this frame.
pub(super) enum Draw {
    Full,
    PutAway(AnyElement),
}

/// One frame's walk down the conversation.
pub(super) struct Pass {
    kept: Rows,
    /// The part of the conversation to draw in full, from the top of what scrolls.
    near: Range<Pixels>,
    /// The end of the conversation, when the newest line is kept in view.
    end: Option<Pixels>,
    top: Pixels,
    gap: Pixels,
    /// Everything in full: a screen reader is on and reads the page itself.
    everything: bool,
    /// A phone or a testing tool reads this frame.
    read: bool,
    /// Words are selected: a drawn row stays, or its part of them would be lost.
    selecting: bool,
    budget: usize,
}

impl Rows {
    /// The conversation is no longer the one shown. Its heights stay for the next
    /// time; the formatted text goes, as it would with the rows themselves.
    pub(super) fn set_aside(&self) {
        self.0.borrow_mut().texts.clear();
    }

    #[cfg(test)]
    pub(super) fn draw_everything(&self, everything: bool) {
        self.0.borrow_mut().everything = everything;
    }

    /// How many rows the last frame drew in full.
    #[cfg(test)]
    pub(super) fn drawn_in_full(&self) -> usize {
        self.0.borrow().rows.values().filter(|row| row.full).count()
    }

    /// Starts a frame.
    pub(super) fn pass(
        &self,
        scroll: &ScrollHandle,
        pinned: bool,
        selecting: bool,
        window: &Window,
        cx: &App,
    ) -> Pass {
        let mut kept = self.0.borrow_mut();
        let type_shape = Some((window.rem_size(), cx.theme().font_family.clone()));
        if kept.type_shape != type_shape {
            kept.type_shape = type_shape;
            kept.shape += 1;
        }
        kept.slots.clear();
        // One pane of rows above and below is drawn in full as well, so an ordinary
        // scroll meets rows that are ready.
        let pane = scroll.bounds().size.height;
        let top = -scroll.offset().y;
        Pass {
            kept: self.clone(),
            near: top - pane..top + pane + pane,
            end: pinned.then(|| scroll.max_offset().y - pane),
            top: kept.lead,
            gap: space_between(cx).to_pixels(window.rem_size()),
            #[cfg(test)]
            everything: kept.everything || window.is_a11y_active(),
            #[cfg(not(test))]
            everything: window.is_a11y_active(),
            read: crate::development_view::page_is_read(cx),
            selecting,
            budget: REDRAWN_AT_ONCE,
        }
    }

    /// Forgets rows and texts that are no longer in the conversation.
    pub(super) fn keep_entries(&self, entries: Range<usize>) {
        let mut kept = self.0.borrow_mut();
        if kept.rows.len() + kept.texts.len() <= 2 * entries.len() + 8 {
            return;
        }
        kept.rows.retain(|id, _| match id {
            RowId::Entry(index) => entries.contains(index),
            RowId::Ready(_) => true,
        });
        kept.texts.retain(|index, _| entries.contains(index));
    }

    /// A reply's formatted text, brought up to date with `words`. The second value is
    /// the height the row had, while the formatting is not there yet: the row keeps
    /// that much room, so what is around it does not move.
    pub(super) fn text(
        &self,
        index: usize,
        words: &str,
        cx: &mut Context<CodeView>,
    ) -> (Entity<TextViewState>, Option<Pixels>) {
        let known = self
            .0
            .borrow()
            .texts
            .get(&index)
            .map(|text| (text.state.clone(), text.ready));
        let (state, ready) = if let Some(known) = known {
            known.0.update(cx, |state, cx| state.set_text(words, cx));
            known
        } else {
            let state = cx.new(|cx| TextViewState::markdown(words, cx));
            let changed = cx.observe(&state, move |view, _, cx| {
                view.rows.text_changed(index);
                cx.notify();
            });
            self.0.borrow_mut().texts.insert(
                index,
                Text {
                    state: state.clone(),
                    ready: false,
                    _changed: changed,
                },
            );
            (state, false)
        };
        let room = (!ready)
            .then(|| {
                let kept = self.0.borrow();
                let row = kept.rows.get(&RowId::Entry(index))?;
                (row.shape == kept.shape).then_some(row.height)
            })
            .flatten();
        (state, room)
    }

    /// Formatting arrived, or a selection changed: what was measured may be wrong.
    fn text_changed(&self, index: usize) {
        let mut kept = self.0.borrow_mut();
        if let Some(text) = kept.texts.get_mut(&index) {
            text.ready = true;
        }
        if let Some(row) = kept.rows.get_mut(&RowId::Entry(index)) {
            row.parts = None;
        }
    }

    /// Takes the measure of the frame that was just laid out. True when another frame
    /// is needed: a row that was put away is in sight after all, or rows still wait to
    /// be measured for the pane's new width.
    pub(super) fn measured(
        &self,
        children: &[Bounds<Pixels>],
        scroll: &ScrollHandle,
        window: &Window,
    ) -> bool {
        let mut kept = self.0.borrow_mut();
        let kept = &mut *kept;
        let slots = std::mem::take(&mut kept.slots);
        if slots.is_empty() {
            // The greeting of a new conversation: no rows yet.
            return false;
        }
        // Were a child not announced, nothing would be learned and every row drawn.
        debug_assert_eq!(slots.len(), children.len(), "every child has a slot");
        if slots.len() != children.len() {
            return false;
        }
        let mut again = false;
        let width = slots
            .iter()
            .zip(children)
            .find_map(|(slot, bounds)| (!matches!(slot, Slot::Other)).then_some(bounds.size.width));
        if let Some(width) = width
            && width != kept.width
        {
            kept.width = width;
            kept.shape += 1;
            again = slots
                .iter()
                .any(|slot| matches!(slot, Slot::PutAway { .. }));
        }
        if let Some((_, first)) = slots
            .iter()
            .zip(children)
            .find(|(slot, _)| !matches!(slot, Slot::Other))
        {
            kept.lead = first.top() - scroll.bounds().top() - scroll.offset().y;
        }
        let in_sight = window.content_mask().bounds;
        let pane = in_sight.size.height;
        let seen_within = |bounds: &Bounds<Pixels>, margin: Pixels| {
            bounds.top() < in_sight.bottom() + margin && bounds.bottom() > in_sight.top() - margin
        };
        #[cfg(test)]
        {
            kept.in_sight = (0, 0);
            for (slot, bounds) in slots.iter().zip(children) {
                if !matches!(slot, Slot::Other) && seen_within(bounds, Pixels::ZERO) {
                    kept.in_sight.0 += 1;
                    kept.in_sight.1 += usize::from(matches!(slot, Slot::PutAway { .. }));
                }
            }
        }
        let mut to_remember = Vec::new();
        for (slot, bounds) in slots.into_iter().zip(children) {
            match slot {
                Slot::Other => {}
                Slot::Full { id, looks, settled } => {
                    let row = kept.rows.entry(id.clone()).or_insert(Row {
                        looks,
                        shape: kept.shape,
                        height: bounds.size.height,
                        parts: None,
                        full: true,
                    });
                    if (row.looks, row.shape, row.height) != (looks, kept.shape, bounds.size.height)
                    {
                        row.parts = None;
                    }
                    row.looks = looks;
                    row.shape = kept.shape;
                    row.height = bounds.size.height;
                    row.full = true;
                    if settled && row.parts.is_none() && !seen_within(bounds, pane) {
                        to_remember.push((id, *bounds));
                    }
                }
                Slot::PutAway { id, guessed } => {
                    again |= guessed;
                    if let Some(row) = kept.rows.get_mut(&id) {
                        row.full = false;
                        if seen_within(bounds, Pixels::ZERO) {
                            // Drawn in full next, wherever the page thinks it is.
                            row.parts = None;
                            again = true;
                        }
                    }
                }
            }
        }
        if !to_remember.is_empty() {
            let told = window.elements();
            for (id, bounds) in to_remember {
                if let Some(row) = kept.rows.get_mut(&id) {
                    row.parts = Part::within(&told, bounds);
                }
            }
        }
        again
    }
}

impl Pass {
    /// A child of the conversation that is not a row.
    pub(super) fn other(&self) {
        self.kept.0.borrow_mut().slots.push(Slot::Other);
    }

    /// How to draw the next row. `looks` is everything its looks depend on besides the
    /// pane; `always` is for a row that works, asks or is open.
    pub(super) fn row(&mut self, id: RowId, looks: u64, always: bool) -> Draw {
        let mut kept = self.kept.0.borrow_mut();
        let kept = &mut *kept;
        let row = kept.rows.get(&id);
        let height = row.map_or(Pixels::ZERO, |row| row.height);
        let (top, bottom) = (self.top, self.top + height);
        self.top = bottom + self.gap;
        let near = bottom >= self.near.start && top <= self.near.end
            || self.end.is_some_and(|end| bottom >= end);
        let settled = !always && !self.everything;
        if settled
            && !near
            && let Some(row) = row
            && row.looks == looks
            && !(self.selecting && row.full)
            && let Some(parts) = &row.parts
        {
            let guessed = row.shape != kept.shape;
            if !guessed || self.budget == 0 {
                let element = put_away(height, if self.read { parts } else { &[] });
                kept.slots.push(Slot::PutAway { id, guessed });
                return Draw::PutAway(element);
            }
            self.budget -= 1;
        }
        kept.slots.push(Slot::Full { id, looks, settled });
        Draw::Full
    }
}

/// One thing a row told a phone: its name, role and state, and where it was.
struct Part {
    /// Its id, after those of anything between it and the part it is in.
    ids: Vec<ElementId>,
    /// Within the part it is in, or within the row.
    bounds: Bounds<Pixels>,
    role: Option<Role>,
    label: Option<SharedString>,
    description: Option<SharedString>,
    value: Option<SharedString>,
    expanded: Option<bool>,
    selected: Option<bool>,
    checked: Option<bool>,
    inside: Vec<Self>,
}

impl Part {
    /// What the row at `row` told. `None` when it told something that cannot be kept
    /// here; such a row goes on being drawn.
    fn within(told: &[ElementSnapshot], row: Bounds<Pixels>) -> Option<Rc<[Self]>> {
        let mut found = Vec::new();
        for element in told {
            let top = element.bounds().top();
            if top < row.top() || top >= row.bottom() {
                continue;
            }
            let Some(at) = element.path().iter().position(
                |id| matches!(id, ElementId::Name(name) if name.as_ref() == CONVERSATION),
            ) else {
                continue;
            };
            let path = &element.path()[at + 1..];
            if path.is_empty() {
                continue;
            }
            if element.disabled().is_some()
                || element.indeterminate() == Some(true)
                || element.placeholder().is_some()
            {
                return None;
            }
            found.push((path, element));
        }
        // What holds other parts comes before them.
        found.sort_by_key(|(path, _)| path.len());
        let mut parts = Vec::new();
        for (path, element) in found {
            Self::add(&mut parts, path, row.origin, element);
        }
        Some(parts.into())
    }

    fn add(
        parts: &mut Vec<Self>,
        path: &[ElementId],
        origin: Point<Pixels>,
        element: &ElementSnapshot,
    ) {
        if let Some(holder) = parts
            .iter_mut()
            .find(|part| path.len() > part.ids.len() && path.starts_with(&part.ids))
        {
            let depth = holder.ids.len();
            let origin = origin + holder.bounds.origin;
            return Self::add(&mut holder.inside, &path[depth..], origin, element);
        }
        let owned = |text: Option<&str>| text.map(|text| SharedString::from(text.to_owned()));
        parts.push(Self {
            ids: path.to_vec(),
            bounds: Bounds::new(element.bounds().origin - origin, element.bounds().size),
            role: element.role(),
            label: owned(element.label()),
            description: owned(element.description()),
            value: owned(element.value()),
            expanded: element.expanded(),
            selected: element.selected(),
            checked: element.checked(),
            inside: Vec::new(),
        });
    }

    fn element(&self) -> AnyElement {
        let mut ids = self.ids.iter().rev();
        let id = ids.next().cloned().unwrap_or_else(|| CONVERSATION.into());
        let part = div()
            .id(id)
            .absolute()
            .left(self.bounds.left())
            .top(self.bounds.top())
            .w(self.bounds.size.width)
            .h(self.bounds.size.height)
            .when_some(self.role, StatefulInteractiveElement::role)
            .when_some(self.label.clone(), StatefulInteractiveElement::aria_label)
            .when_some(self.description.clone(), |part, words| {
                part.aria_description(words)
            })
            .when_some(self.value.clone(), StatefulInteractiveElement::aria_value)
            .when_some(self.expanded, StatefulInteractiveElement::aria_expanded)
            .when_some(self.selected, StatefulInteractiveElement::aria_selected)
            .when_some(self.checked, |part, checked| {
                part.aria_toggled(if checked {
                    Toggled::True
                } else {
                    Toggled::False
                })
            })
            .test_support()
            .children(self.inside.iter().map(Self::element))
            .into_any_element();
        // Ids that belong to elements without a name of their own.
        ids.fold(part, |part, id| {
            div()
                .id(id.clone())
                .absolute()
                .left_0()
                .top_0()
                .child(part)
                .into_any_element()
        })
    }
}

/// A row that is far out of sight.
fn put_away(height: Pixels, parts: &[Part]) -> AnyElement {
    div()
        .relative()
        .w_full()
        .h(height)
        .flex_shrink_0()
        .children(parts.iter().map(Part::element))
        .into_any_element()
}

/// Notes what a row's looks depend on. Long text goes in by its length and both ends:
/// it grows at the end, and is never changed only in its middle.
#[derive(Default)]
pub(super) struct Looks(std::collections::hash_map::DefaultHasher);

impl Looks {
    pub(super) fn with(mut self, value: impl std::hash::Hash) -> Self {
        value.hash(&mut self.0);
        self
    }

    pub(super) fn text(mut self, text: &str) -> Self {
        const END: usize = 64;
        let bytes = text.as_bytes();
        bytes.len().hash(&mut self.0);
        bytes[..bytes.len().min(END)].hash(&mut self.0);
        bytes[bytes.len().saturating_sub(END)..].hash(&mut self.0);
        self
    }

    pub(super) fn done(self) -> u64 {
        self.0.finish()
    }
}

/// Asks for one more frame of the page.
pub(super) fn another_frame(page: gpui_kit::WeakEntity<CodeView>, window: &Window) {
    window.on_next_frame(move |_, cx| {
        page.update(cx, |_, cx| cx.notify()).ok();
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::component::Root;
    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{AnyWindowHandle, TestAppContext, point, px, size};
    use sovra_core::code::{
        CallKind, CallState, CodeCall, CodeEntry, CodeEvent, CodeSessionSummary, DiffLine,
        DiffLineKind, FileChange, PermissionMode,
    };
    use sovra_runtime::Client;

    use crate::Shell;

    /// The Code page with one conversation open in it.
    struct Page {
        window: AnyWindowHandle,
        shell: Entity<Shell>,
        _commands: async_channel::Receiver<sovra_core::Command>,
        _events: async_channel::Sender<sovra_core::Event>,
    }

    fn session() -> CodeSessionSummary {
        CodeSessionSummary {
            feature: None,
            last_active: None,
            number: None,
            thinking: sovra_core::ai_tiers::ThinkingLevel::ModelDefault,
            engine: None,
            agent: None,
            id: "s1".into(),
            title: "Garden website".into(),
            folder: "/projects/garden".into(),
            mode: PermissionMode::Manual,
            model: None,
            draft: String::new(),
            archived: false,
            device: None,
            language: None,
            worktree_root: None,
            project: None,
            surface: sovra_core::code::Surface::Transcript,
        }
    }

    impl Page {
        fn open(cx: &mut TestAppContext, entries: Vec<CodeEntry>) -> Self {
            let (client, commands, events) = Client::loopback();
            cx.update(|cx| crate::init(client, cx));
            let mut shell = None;
            let window = cx.open_window(size(px(1280.), px(820.)), |window, cx| {
                let view = cx.new(|cx| Shell::new(0, window, cx));
                shell = Some(view.clone());
                Root::new(view, window, cx)
            });
            let shell = shell.expect("the shell was built");
            shell.update(cx, |shell, cx| {
                shell.select_tab(sovra_core::NavTab::Code, cx);
            });
            for event in [
                CodeEvent::Loaded {
                    sessions: vec![session()],
                    sandboxed: false,
                },
                CodeEvent::Opened(session()),
            ] {
                events
                    .send_blocking(sovra_core::Event::Code(event))
                    .expect("the shell receives events");
                cx.run_until_parked();
            }
            let page = Self {
                window: window.into(),
                shell,
                _commands: commands,
                _events: events,
            };
            page.shell.update(cx, |shell, cx| {
                shell
                    .code_view
                    .update(cx, |code, _| code.release_transcript());
                let transcript = shell.state.code.transcripts.entry_mut("s1");
                transcript.request_starts = entries
                    .iter()
                    .enumerate()
                    .filter(|(_, entry)| matches!(entry, CodeEntry::Prompt(_)))
                    .map(|(index, _)| index)
                    .collect();
                transcript.entries = entries;
            });
            page.settle(cx);
            page
        }

        fn code<R>(
            &self,
            cx: &mut TestAppContext,
            act: impl FnOnce(&mut CodeView, &mut Context<CodeView>) -> R,
        ) -> R {
            let code = self.shell.read_with(cx, |shell, _| shell.code_view.clone());
            code.update(cx, act)
        }

        /// Draws until nothing asks for another frame.
        fn settle(&self, cx: &mut TestAppContext) {
            for _ in 0..40 {
                self.code(cx, |_, cx| cx.notify());
                cx.run_until_parked();
                cx.update_window(self.window, |_, window, cx| window.draw(cx).clear(cx))
                    .expect("the window is open");
            }
        }

        fn everything(&self, cx: &mut TestAppContext, everything: bool) {
            self.code(cx, |code, _| code.rows.draw_everything(everything));
            self.settle(cx);
        }

        /// What a paired phone reads.
        fn read(&self, cx: &mut TestAppContext) -> Vec<serde_json::Value> {
            let output = cx
                .update_window(self.window, |_, window, cx| {
                    crate::development_view::execute(
                        sovra_core::development::UiRequest::Inspect {},
                        "phone",
                        Bounds::new(Point::default(), window.viewport_size()),
                        window,
                        cx,
                    )
                })
                .expect("the window is open")
                .expect("the page can be read");
            let crate::development_view::Output::Data(mut page) = output else {
                panic!("reading the page gives data");
            };
            assert_eq!(page["truncated"], false, "the whole page is compared");
            let elements = page["elements"].as_array_mut().expect("the elements");
            for element in elements.iter_mut() {
                for side in ["x", "y", "width", "height"] {
                    let at = element["bounds"][side].as_f64().expect("a place");
                    // Half a pixel is not a difference anyone sees.
                    element["bounds"][side] = serde_json::json!(((at * 2.).round() / 2.));
                }
            }
            std::mem::take(elements)
        }

        fn height(&self, cx: &mut TestAppContext) -> Pixels {
            cx.update_window(self.window, |_, window, _| {
                window.find(CONVERSATION).bounds().size.height
            })
            .expect("the window is open")
        }

        fn drawn_in_full(&self, cx: &mut TestAppContext) -> usize {
            self.code(cx, |code, _| code.rows.drawn_in_full())
        }
    }

    fn call(id: usize, kind: CallKind, summary: &str, output: &str) -> CodeCall {
        CodeCall {
            call_id: format!("c{id}"),
            kind,
            summary: summary.into(),
            state: CallState::Done,
            note: None,
            output: output.into(),
            change: None,
            more_changes: Vec::new(),
            request: None,
        }
    }

    /// Every kind of row, `rounds` times over.
    fn conversation(rounds: usize) -> Vec<CodeEntry> {
        let change = FileChange {
            path: "src/page.rs".into(),
            created: false,
            added: 1,
            removed: 1,
            lines: vec![
                DiffLine {
                    kind: DiffLineKind::Removed,
                    text: "old".into(),
                },
                DiffLine {
                    kind: DiffLineKind::Added,
                    text: "new".into(),
                },
            ],
            truncated: false,
            cut: 0,
            hidden: false,
        };
        (0..rounds)
            .flat_map(|n| {
                let mut edit = call(n * 10, CallKind::Change, "Edit src/page.rs", "");
                edit.change = Some(change.clone());
                let mut refused = call(n * 10 + 1, CallKind::Command, "Run rm -r build", "");
                refused.state = CallState::Refused;
                refused.note = Some("Sovra never deletes a folder by itself.".into());
                [
                    CodeEntry::Prompt(format!("Please change page {n} so it reads better")),
                    CodeEntry::Call(call(
                        n * 10 + 2,
                        CallKind::Look,
                        "Search memory for the style",
                        "short sentences",
                    )),
                    CodeEntry::Call(call(
                        n * 10 + 3,
                        CallKind::Look,
                        "Read src/page.rs",
                        "one\ntwo\nthree",
                    )),
                    CodeEntry::Call(edit),
                    CodeEntry::Call(refused),
                    CodeEntry::Reply {
                        text: format!("Page {n} is **shorter** now.\n\n- One\n- Two"),
                        thinking: "It was long.".into(),
                    },
                    CodeEntry::Reply {
                        text: format!("Page {n}, at length. {}", "More words. ".repeat(80)),
                        thinking: String::new(),
                    },
                    CodeEntry::Notice {
                        text: "The helper stopped early.".into(),
                        error: n % 2 == 0,
                    },
                ]
            })
            .collect()
    }

    /// A phone, or a testing tool, reads every row with the same name, role, state and
    /// place, whether far rows are put away or drawn.
    #[gpui_kit::test]
    fn a_phone_reads_rows_that_are_put_away_as_if_they_were_drawn(cx: &mut TestAppContext) {
        let page = Page::open(cx, conversation(14));
        // Some steps are open, and one run of housekeeping.
        page.code(cx, |code, _| {
            for open in ["c10", "c13", "c30", "ready:c42"] {
                code.expanded.insert(open.into());
            }
        });
        page.everything(cx, true);
        let drawn = page.read(cx);
        page.everything(cx, false);
        let rows = page.code(cx, |code, _| code.rows.0.borrow().rows.len());
        let full = page.drawn_in_full(cx);
        assert!(full * 3 < rows, "{full} of {rows} rows were drawn in full");
        let put_away = page.read(cx);
        for (drawn, put_away) in drawn.iter().zip(&put_away) {
            assert_eq!(drawn, put_away);
        }
        assert_eq!(drawn.len(), put_away.len());
    }

    /// A conversation ten times as long draws no more rows.
    #[gpui_kit::test]
    fn only_rows_near_what_is_on_screen_are_drawn(cx: &mut TestAppContext) {
        let page = Page::open(cx, conversation(60));
        let rows = page.code(cx, |code, _| code.rows.0.borrow().rows.len());
        assert!(rows >= 480);
        let full = page.drawn_in_full(cx);
        assert!((1..=60).contains(&full), "{full} rows were drawn in full");
        let height = page.height(cx);
        page.everything(cx, true);
        assert!(
            (page.height(cx) - height).abs() < px(1.),
            "rows that are put away keep their room"
        );
    }

    /// Going straight to a far place, as with the scroll bar, shows its rows.
    #[gpui_kit::test]
    fn a_jump_shows_the_rows_it_lands_on(cx: &mut TestAppContext) {
        let page = Page::open(cx, conversation(60));
        let height = page.height(cx);
        for part in [0., 0.5, 0.25, 0.8] {
            page.code(cx, |code, cx| {
                code.pin.on = false;
                code.scroll.set_offset(point(px(0.), -height * part));
                cx.notify();
            });
            // At once, not a frame later: a blank row would be seen as a flash.
            cx.update_window(page.window, |_, window, cx| window.draw(cx).clear(cx))
                .expect("the window is open");
            let in_sight = page.code(cx, |code, _| code.rows.0.borrow().in_sight);
            assert!(in_sight.0 > 0, "nothing was in sight at {part}");
            assert_eq!(in_sight.1, 0, "a row in sight stayed blank at {part}");
        }
    }

    /// After the window becomes narrower every row is measured again, a few a frame.
    #[gpui_kit::test]
    fn a_new_width_measures_every_row_again(cx: &mut TestAppContext) {
        let page = Page::open(cx, conversation(20));
        let wide = page.height(cx);
        cx.simulate_window_resize(page.window, size(px(700.), px(820.)));
        page.settle(cx);
        let narrow = page.height(cx);
        assert!(narrow > wide, "narrower rows are taller");
        page.everything(cx, true);
        assert!((page.height(cx) - narrow).abs() < px(1.));
    }

    /// The oldest entries of a very long conversation are let go. The rows that stay
    /// keep their names and what is known of them.
    #[gpui_kit::test]
    fn rows_keep_their_place_when_the_oldest_are_let_go(cx: &mut TestAppContext) {
        let page = Page::open(cx, conversation(20));
        let formatted = |page: &Page, cx: &mut TestAppContext| {
            page.code(cx, |code, _| {
                let kept = code.rows.0.borrow();
                let text = kept.texts.get(&(19 * 8 + 5)).expect("the last round");
                text.state.entity_id()
            })
        };
        let before = formatted(&page, cx);
        page.shell.update(cx, |shell, cx| {
            shell
                .code_view
                .update(cx, |code, _| code.release_transcript());
            let transcript = shell.state.code.transcripts.entry_mut("s1");
            transcript.entries.drain(..8);
            transcript.removed_entries = 8;
        });
        page.settle(cx);
        assert_eq!(
            before,
            formatted(&page, cx),
            "the reply was formatted again"
        );
    }
}
