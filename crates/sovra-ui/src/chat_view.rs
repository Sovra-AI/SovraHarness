//! The standard chat: bare assistant replies beside the Sovra
//! avatar, neutral user bubbles, a "Thinking…" pill with an elapsed timer and a
//! collapsible view of the model's reasoning. Rendering stays cheap while streaming:
//! rows are virtualized, Markdown is fed only appended bytes (parsed off the UI
//! thread), collapsed reasoning is never built, and the only continuous animation is
//! the shimmer shown while waiting for an answer.

use std::collections::{HashMap, HashSet};
use std::time::Instant;

use gpui_kit::assets::IconName;
use gpui_kit::component::{
    ActiveTheme as _, Icon, Sizable as _,
    button::ButtonVariants as _,
    h_flex,
    shimmer::ShimmerText,
    text::{TextView, TextViewState},
    tooltip::Tooltip,
    v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AppContext as _, ClipboardItem, Context, Entity, FollowMode, FontWeight,
    InteractiveElement as _, IntoElement, ListOffset, ListState, ParentElement as _, Rems, Render,
    Role, StatefulInteractiveElement as _, StyleRefinement, Styled as _, Subscription,
    TestSupportExt as _, WeakEntity, Window, div, list, px,
};
use sovra_core::workflow_chat::{RunByName, are_of_two_runs, is_workflow_line, own_answer_in};
use sovra_core::workflows::OwnAnswer;
use sovra_core::{AgUiWidget, ChatMessage, MessageRole, ResponseModel, WorkspaceState};

use crate::agui_widgets::render_agui_widget;
use crate::composer::render_composer;
use crate::design::{self, ScrollEnd, SovraStyled as _, Surface, TextRole};
use crate::markdown_segments::Segmenter;
use crate::shell::Shell;

/// What is still to be done to bring the card of a plan into sight. A row has a
/// height once it was drawn, so this takes a few frames.
#[derive(Clone, Copy)]
enum PlanInSight {
    /// The end of the chat is drawn first: the card may be in sight there.
    AtTheEnd,
    /// The card was put at the top. Its buttons are at its end.
    AtTheCard,
}

/// How many frames that may take before it is let go.
const FRAMES_TO_SHOW_A_PLAN: u8 = 8;

/// One rendered slice of a reply (see `markdown_segments`).
struct Segment {
    /// Where this segment begins in `ChatMessage::text`.
    start: usize,
    /// End of the bytes already handed to `state`. Replies only grow while
    /// streaming, so new bytes are appended without copying or comparing old ones.
    fed: usize,
    state: Entity<TextViewState>,
    /// Continues a paragraph split between sentences: drawn without a gap.
    soft: bool,
    _changed: Subscription,
}

/// Streamed Markdown split into segments (see `markdown_segments`). Never empty
/// once fed; earlier segments are frozen and only the last one grows.
struct SegmentedText {
    segmenter: Segmenter,
    segments: Vec<Segment>,
    /// The last bytes already fed. Text that no longer ends with them at the same
    /// place was replaced, not extended, and is rendered again from the start.
    tail: Vec<u8>,
}

/// How many fed bytes are remembered to notice a replaced text.
const FED_TAIL_BYTES: usize = 16;

struct MarkdownMessage {
    /// The message this state was built for; a different message at the same
    /// position rebuilds it.
    id: String,
    answer: SegmentedText,
    widgets: Vec<AgUiWidget>,
    model: Option<ResponseModel>,
    thinking: Option<ThinkingView>,
    seen: Seen,
}

struct ThinkingView {
    text: SegmentedText,
    /// Keeps the capped reasoning panel pinned to its newest line while it streams.
    scroll: crate::follow_end::EndScroll,
}

/// How many saved messages an open conversation builds at once.
///
/// Moving near the first loaded row loads the next earlier page. Messages
/// outside that page are not turned into rows or Markdown. The list uses
/// `design::list_state`, which measures past the viewport so those rows have
/// height and can be scrolled.
const MESSAGE_WINDOW: usize = 16;

/// Begin loading the next earlier page when the reader comes within this many
/// rows of the top of the currently loaded window.
const PREFETCH_ROWS: usize = 4;

/// One virtualized list row: a user message, one segment of a reply, or the
/// waiting row shown before the first output.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Row {
    Message {
        message: usize,
        segment: usize,
    },
    Waiting,
    Outbound {
        index: usize,
    },
    /// A terminal command card (index into `TerminalState::calls`).
    Terminal {
        index: usize,
    },
    /// The apps the person's message needs, under everything that was said.
    Apps,
    /// What a workflow asks the person, as the next thing that is said.
    Questions,
}

pub(crate) struct ChatPresentation {
    pub(crate) pi: crate::raspberry_pi_gpio_view::PiChatPresentation,
    pub(crate) maps: std::rc::Rc<std::cell::RefCell<crate::map_view::MapState>>,
    pub(crate) list: ListState,
    /// By the button that goes to the latest message.
    covered: design::Covered,
    /// Keyed by position: a conversation only grows, and saved history can hold
    /// duplicate message ids from older builds.
    markdown: HashMap<usize, MarkdownMessage>,
    rows: Vec<Row>,
    /// First `state.messages` index included in rows and markdown.
    loaded_from: usize,
    /// Id of `messages[loaded_from]` after the last sync, to detect a replaced transcript.
    loaded_anchor: Option<String>,
    seen_len: usize,
    /// Reasoning disclosures the reader opened or closed by hand. The choice is
    /// kept as it was made, so it does not flip when the reply finishes.
    pub(crate) thinking_open: HashMap<usize, bool>,
    /// Work logs whose steps the reader opened or folded by hand.
    pub(crate) work_open: HashMap<usize, bool>,
    /// Source page of each open disclosure by widget and step. None is all sources.
    pub(crate) research_pages: HashMap<(usize, Option<usize>), usize>,
    /// Per-run UI state for deep-research cards (customize drawer, draft options, view mode).
    pub(crate) research_ui: HashMap<String, crate::research_view::ResearchUiState>,
    /// Choices pressed on a screen's question form: widget, question, choice.
    pub(crate) screen_answers: HashSet<(usize, usize, usize)>,
    /// What the person changed on the plan for a workflow and has not answered
    /// yet. By plan and not by place, so another chat does not lose it.
    /// The message whose plan is to come into sight, and the frames left for it.
    plan_to_show: Option<(usize, PlanInSight, u8)>,
    pub(crate) plan_edits:
        HashMap<sovra_core::workflow_builder::PlanId, crate::workflow_plan_card::PlanEdits>,
    /// How far the apps are that this chat needs.
    pub(crate) apps: crate::workflow_needs::AppsOnScreen,
    /// Whose questions stand at its end.
    asks: Option<crate::workflow_panel::questions::AsksInChat>,
    /// Terminal cards showing all their output, by call id.
    pub(crate) terminal_expanded: HashSet<String>,
    /// Commands that are over whose line the reader opened (`true`) or folded.
    pub(crate) terminal_open: HashMap<String, bool>,
    /// Where each expanded card's output is scrolled to, so a running command
    /// can keep its newest lines in view.
    pub(crate) terminal_scroll: HashMap<String, crate::follow_end::EndScroll>,
    session_id: String,
    /// When each conversation's running turn started, for the "Thinking… 12s"
    /// timer. By conversation: a turn keeps running while another chat is open.
    pub(crate) turn_started: HashMap<String, Instant>,
    /// Last rendered (generating, reconnecting) pair for the live row's height.
    last_status: (bool, bool, bool),
    pub(crate) composer_focused: bool,
    pub(crate) composer_options_open: bool,
    /// How wide the message box's column is, in whole rems; 0 until it was
    /// drawn once. The chip that says who answers stands in the box while
    /// there is room for it, and above it otherwise.
    pub(crate) composer_room: u16,
    /// "Share" with group" on messages.
    pub(crate) share: crate::chat_share::ChatShare,
}

fn markdown_view(
    text: &str,
    message: usize,
    segment: usize,
    cx: &mut Context<Shell>,
) -> (Entity<TextViewState>, Subscription) {
    let view = cx.new(|cx| TextViewState::markdown(text, cx));
    // Parsing runs on a background executor and can finish after the network chunk.
    // Let ListState preserve the reading position or follow the newly measured tail.
    let changed = cx.observe(&view, move |shell, _, cx| {
        if let Some(row) = shell.chat.row_index(message, segment) {
            shell.chat.list.remeasure_items(row..row + 1);
        }
        shell.refresh_transcript(cx);
    });
    (view, changed)
}

fn new_segment(start: usize, message: usize, segment: usize, cx: &mut Context<Shell>) -> Segment {
    let (state, changed) = markdown_view("", message, segment, cx);
    Segment {
        start,
        fed: start,
        state,
        soft: false,
        _changed: changed,
    }
}

impl SegmentedText {
    fn new() -> Self {
        Self {
            segmenter: Segmenter::default(),
            segments: Vec::new(),
            tail: Vec::new(),
        }
    }

    /// Appends new bytes, opening a new segment at each safe split. `row_segment`
    /// maps a segment to the list row its parse results must re-measure.
    /// Returns whether anything changed.
    fn feed(
        &mut self,
        text: &str,
        message: usize,
        row_segment: fn(usize) -> usize,
        cx: &mut Context<Shell>,
    ) -> bool {
        let fed = self.segments.last().map_or(0, |segment| segment.fed);
        let replaced = text.len() < fed
            || !text.is_char_boundary(fed)
            || !text.as_bytes()[..fed].ends_with(&self.tail);
        if !self.segments.is_empty() && text.len() == fed && !replaced {
            return false;
        }
        if replaced {
            // Replaced rather than streamed: start over.
            self.segmenter = Segmenter::default();
            self.segments.clear();
        }
        let was_whole = self.segmenter.keep_whole();
        self.segmenter.advance(text);
        if self.segmenter.keep_whole() && !was_whole && self.segments.len() > 1 {
            // A link definition appeared: links may point across segments, so
            // render this text as one block from here on.
            self.segments.clear();
        }
        if self.segments.is_empty() {
            self.segments
                .push(new_segment(0, message, row_segment(0), cx));
        }
        while self.segments.len() <= self.segmenter.boundaries().len() {
            let boundary = self.segmenter.boundaries()[self.segments.len() - 1];
            if boundary < self.segments.last().map_or(0, |segment| segment.fed) {
                // Defensive: never slice backwards. Render the text as one block.
                tracing::warn!(boundary, "segment split behind rendered text");
                self.segmenter = Segmenter::whole();
                self.segments.clear();
                self.segments
                    .push(new_segment(0, message, row_segment(0), cx));
                break;
            }
            let last = self.segments.last_mut().expect("segments are never empty");
            push(&last.state, &text[last.fed..boundary], cx);
            last.fed = boundary;
            let mut next = new_segment(boundary, message, row_segment(self.segments.len()), cx);
            next.soft = self.segmenter.is_soft(self.segments.len() - 1);
            self.segments.push(next);
        }
        let last = self.segments.last_mut().expect("segments are never empty");
        push(&last.state, &text[last.fed..], cx);
        last.fed = text.len();
        let bytes = text.as_bytes();
        self.tail.clear();
        self.tail
            .extend_from_slice(&bytes[bytes.len().saturating_sub(FED_TAIL_BYTES)..]);
        true
    }
}

/// Answer segments each have their own row.
fn own_row(segment: usize) -> usize {
    segment
}

/// Reasoning lives in the reply's first row.
fn first_row(_: usize) -> usize {
    0
}

impl ThinkingView {
    fn new() -> Self {
        Self {
            text: SegmentedText::new(),
            scroll: crate::follow_end::EndScroll::default(),
        }
    }
}

/// What a reply looked like when it was last fed. Every draw offers every reply of the
/// conversation again, and nearly all of them are as they were.
#[derive(Default)]
struct Seen {
    text: usize,
    /// The last bytes, as [`SegmentedText`] tells replaced text from streamed text.
    end: Vec<u8>,
    thinking: usize,
    streaming: bool,
}

impl Seen {
    fn of(message: &ChatMessage, streaming: bool) -> Self {
        let bytes = message.text.as_bytes();
        Self {
            text: bytes.len(),
            end: bytes[bytes.len().saturating_sub(FED_TAIL_BYTES)..].to_vec(),
            thinking: message.thinking.len(),
            streaming,
        }
    }

    fn is(&self, message: &ChatMessage, streaming: bool) -> bool {
        self.text > 0
            && self.text == message.text.len()
            && self.thinking == message.thinking.len()
            && self.streaming == streaming
            && message.text.as_bytes().ends_with(&self.end)
    }
}

impl MarkdownMessage {
    fn new(message: &ChatMessage, index: usize, streaming: bool, cx: &mut Context<Shell>) -> Self {
        let mut markdown = Self {
            id: message.id.clone(),
            answer: SegmentedText::new(),
            widgets: message.widgets.clone(),
            model: message.model.clone(),
            thinking: None,
            seen: Seen::default(),
        };
        markdown.feed(message, index, streaming, cx);
        markdown
    }

    /// Feeds new answer and reasoning bytes; returns whether either changed.
    /// While the reply is still `streaming`, the start of a reference token that
    /// has not fully arrived is held back, so the text on screen only ever grows.
    fn feed(
        &mut self,
        message: &ChatMessage,
        index: usize,
        streaming: bool,
        cx: &mut Context<Shell>,
    ) -> bool {
        if self.seen.is(message, streaming) {
            return false;
        }
        self.seen = Seen::of(message, streaming);
        let visible = sovra_core::hide_memory_citation_tokens(&message.text);
        let visible = if streaming {
            crate::markdown_segments::hold_back_partial_citation(&visible)
        } else {
            &visible
        };
        let mut changed = self.answer.feed(visible, index, own_row, cx);
        if !message.thinking.is_empty() {
            changed |= self
                .thinking
                .get_or_insert_with(ThinkingView::new)
                .text
                .feed(&message.thinking, index, first_row, cx);
        }
        changed
    }
}

fn push(view: &Entity<TextViewState>, delta: &str, cx: &mut Context<Shell>) {
    if !delta.is_empty() {
        view.update(cx, |view, cx| view.push_str(delta, cx));
    }
}

impl ChatPresentation {
    pub(crate) fn new(window: &Window, cx: &mut Context<Shell>) -> Self {
        // Rows carry their own spacing so segments of one reply sit flush.
        let list = design::list_state(0, window, cx);
        list.set_follow_mode(FollowMode::Tail);
        // Only the conversation depends on the scroll position.
        list.set_scroll_handler(cx.listener(|shell, _, _, cx| shell.refresh_transcript(cx)));
        Self {
            list,
            covered: design::Covered::default(),
            markdown: HashMap::new(),
            rows: Vec::new(),
            loaded_from: 0,
            loaded_anchor: None,
            seen_len: 0,
            thinking_open: HashMap::new(),
            work_open: HashMap::new(),
            research_pages: HashMap::new(),
            research_ui: HashMap::new(),
            screen_answers: HashSet::new(),
            plan_to_show: None,
            plan_edits: HashMap::new(),
            apps: crate::workflow_needs::AppsOnScreen::new(cx),
            asks: None,
            terminal_expanded: HashSet::new(),
            terminal_open: HashMap::new(),
            terminal_scroll: HashMap::new(),
            pi: crate::raspberry_pi_gpio_view::PiChatPresentation::default(),
            maps: std::rc::Rc::default(),
            session_id: String::new(),
            turn_started: HashMap::new(),
            last_status: (false, false, false),
            composer_focused: false,
            composer_options_open: false,
            composer_room: 0,
            share: crate::chat_share::ChatShare::default(),
        }
    }

    fn row_index(&self, message: usize, segment: usize) -> Option<usize> {
        self.rows
            .iter()
            .rposition(|row| *row == Row::Message { message, segment })
    }

    /// A reply's first row (reasoning, work log) changed height.
    pub(crate) fn remeasure_message(&self, message: usize) {
        self.remeasure(message, 0);
    }

    /// Research is below the answer, which can occupy multiple list rows.
    pub(crate) fn set_research_page(
        &mut self,
        message: usize,
        key: (usize, Option<usize>),
        page: Option<usize>,
    ) {
        if let Some(page) = page {
            self.research_pages.insert(key, page);
            // Opening a long source list should leave its first link in view.
            self.list.pause_following_tail();
        } else {
            self.research_pages.remove(&key);
        }
        if let Some(markdown) = self.markdown.get(&message) {
            self.remeasure(message, markdown.answer.segments.len().saturating_sub(1));
        }
    }

    /// A card on a reply changed height. Cards are drawn in its last row.
    pub(crate) fn remeasure_cards(&self, message: usize) {
        if let Some(row) = self.cards_row(message) {
            self.list.remeasure_items(row..row + 1);
        }
    }

    fn cards_row(&self, message: usize) -> Option<usize> {
        self.rows
            .iter()
            .rposition(|row| matches!(row, Row::Message { message: of, .. } if *of == message))
    }
    fn remeasure(&self, message: usize, segment: usize) {
        if let Some(row) = self.row_index(message, segment) {
            self.list.remeasure_items(row..row + 1);
        }
    }

    pub(crate) fn sync(&mut self, state: &WorkspaceState, cx: &mut Context<Shell>) {
        if self.session_id != state.session_id {
            self.session_id.clone_from(&state.session_id);
            self.markdown.clear();
            self.pi = crate::raspberry_pi_gpio_view::PiChatPresentation::default();
            self.rows.clear();
            self.thinking_open.clear();
            self.work_open.clear();
            self.research_pages.clear();
            self.research_ui.clear();
            self.screen_answers.clear();
            self.terminal_scroll.clear();
            self.terminal_expanded.clear();
            self.terminal_open.clear();
            self.list.reset(0);
            self.plan_to_show = None;
            self.follow_latest();
            self.loaded_from = state.messages.len().saturating_sub(MESSAGE_WINDOW);
            self.loaded_anchor = None;
            self.seen_len = state.messages.len();
        }
        let len = state.messages.len();
        // A replaced transcript (the anchor id moved or disappeared) opens on a
        // fresh recent page. So does history arriving into a chat that was empty.
        let replaced = self.loaded_anchor.as_ref().is_some_and(|id| {
            state
                .messages
                .get(self.loaded_from)
                .is_none_or(|message| message.id != *id)
        });
        if replaced || (self.seen_len == 0 && !state.messages.is_empty()) {
            self.loaded_from = len.saturating_sub(MESSAGE_WINDOW);
        } else if !self.list.is_following_tail()
            && self.list.logical_scroll_top().item_ix <= PREFETCH_ROWS
            && self.loaded_from > 0
        {
            // One earlier page per sync. A fresh tail page must not also walk
            // backward in the same pass, or the first paint would keep loading.
            self.loaded_from = self.loaded_from.saturating_sub(MESSAGE_WINDOW);
        }
        if let Some((message, _, _)) = self.plan_to_show {
            self.loaded_from = self.loaded_from.min(message);
        }
        self.markdown.retain(|index, markdown| {
            *index >= self.loaded_from
                && state
                    .messages
                    .get(*index)
                    .is_some_and(|message| message.id == markdown.id)
        });
        if state.is_generating {
            self.turn_started
                .entry(state.session_id.clone())
                .or_insert_with(Instant::now);
        } else {
            self.turn_started.remove(&state.session_id);
        }
        let status = (
            state.is_generating,
            state.is_reconnecting,
            state.is_trying_again(),
        );
        let status_changed = status != self.last_status;
        if status_changed {
            self.last_status = status;
            // The streaming row gains/loses its live line and action row.
            let last = self.list.item_count();
            self.list.remeasure_items(last.saturating_sub(1)..last);
        }
        let mut changed = Vec::new();
        let last_message = state.messages.len().saturating_sub(1);
        for (index, message) in state.messages.iter().enumerate().skip(self.loaded_from) {
            if message.role != MessageRole::Assistant {
                continue;
            }
            let streaming = state.is_generating && index == last_message;
            if let Some(markdown) = self
                .markdown
                .get_mut(&index)
                .filter(|markdown| markdown.id == message.id)
            {
                let dirty = markdown.feed(message, index, streaming, cx);
                if dirty || markdown.widgets != message.widgets || markdown.model != message.model {
                    markdown.model.clone_from(&message.model);
                    markdown.widgets.clone_from(&message.widgets);
                    changed.push((index, markdown.answer.segments.len()));
                }
            } else {
                let markdown = MarkdownMessage::new(message, index, streaming, cx);
                changed.push((index, markdown.answer.segments.len()));
                self.markdown.insert(index, markdown);
            }
        }
        // What a person does on a plan that can be answered has somewhere to be
        // kept from its first frame.
        for widget in state.messages.iter().flat_map(|message| &message.widgets) {
            if let AgUiWidget::WorkflowPlan(card) = widget
                && state.workflow_plans.standing(&card.plan)
                    == Some(&sovra_core::workflow_builder::PlanStanding::Waiting)
                && !self.plan_edits.contains_key(&card.plan)
            {
                let edits = crate::workflow_plan_card::PlanEdits::new(card, cx);
                self.plan_edits.insert(card.plan.clone(), edits);
            }
        }
        let mut rows = Vec::with_capacity(self.rows.len() + 1);
        // Command cards sit in the turn that ran them: right after the person's
        // message, before the reply that reports on them.
        let terminal: Vec<_> = state
            .terminal
            .calls()
            .filter(|(_, view)| view.call.session_id == state.session_id)
            .collect();
        let mut placed = vec![false; terminal.len()];
        // Reviews are stored separately in creation order. Anchor each one
        // before the next user turn so later replies remain at the bottom.
        let mut outbound = state
            .connections
            .outbound_messages
            .iter()
            .enumerate()
            .filter(|(_, draft)| draft.session_id == state.session_id)
            .peekable();
        for (index, message) in state.messages.iter().enumerate() {
            let in_window = index >= self.loaded_from;
            if message.role == MessageRole::User
                && let Some(at) = message.occurred_at
            {
                while let Some((card, _)) = outbound.next_if(|(_, draft)| draft.created_at.0 < at.0)
                {
                    // A review belongs to the next person-message. One above the
                    // window stays out of this page instead of falling to the bottom.
                    if in_window {
                        rows.push(Row::Outbound { index: card });
                    }
                }
            }
            if !in_window {
                if message.role == MessageRole::User {
                    for (slot, (_, view)) in terminal.iter().enumerate() {
                        if view.after_message.as_deref() == Some(message.id.as_str()) {
                            placed[slot] = true;
                        }
                    }
                }
                continue;
            }
            let segments = match message.role {
                MessageRole::User => 1,
                MessageRole::Assistant if own_answer_in(message).is_some() => 1,
                MessageRole::Assistant if RunByName::of(message).is_some() => 1,
                // It stands at the end of the chat, with its answers.
                MessageRole::Assistant if is_being_asked(state, message) => 0,
                MessageRole::Assistant => self
                    .markdown
                    .get(&index)
                    .map_or(1, |markdown| markdown.answer.segments.len()),
            };
            rows.extend((0..segments).map(|segment| Row::Message {
                message: index,
                segment,
            }));
            if message.role == MessageRole::User {
                for (slot, (call, view)) in terminal.iter().enumerate() {
                    if view.after_message.as_deref() == Some(message.id.as_str()) {
                        placed[slot] = true;
                        rows.push(Row::Terminal { index: *call });
                    }
                }
            }
        }
        rows.extend(outbound.map(|(index, _)| Row::Outbound { index }));
        // Cards whose turn is not in this conversation's messages keep the old place.
        rows.extend(
            terminal
                .iter()
                .zip(&placed)
                .filter(|(_, placed)| !**placed)
                .map(|((index, _), _)| Row::Terminal { index: *index }),
        );
        if awaiting_first_output(state) {
            rows.push(Row::Waiting);
        }
        if self.apps.shown.is_some() {
            rows.push(Row::Apps);
        }
        if self.asks.is_some() {
            rows.push(Row::Questions);
        }
        if rows != self.rows {
            // Prepending older rows splices at the start so GPUI shifts the
            // scroll anchor and the reader stays on the same line. Tail growth
            // still replaces only the suffix. Do not follow the tail here.
            apply_row_splice(&self.list, &self.rows, &rows);
            self.rows = rows;
        }
        // Approval, receipt and streamed terminal output change a row's height
        // without changing its id.
        for (index, row) in self.rows.iter().enumerate() {
            if matches!(row, Row::Outbound { .. }) {
                self.list.remeasure_items(index..index + 1);
            }
        }
        self.remeasure_terminal();
        // Only the first row (thinking, widgets above) and the growing last segment
        // of a changed reply need measuring again — not every segment.
        for (message, segments) in changed {
            self.remeasure(message, 0);
            self.remeasure(message, segments.saturating_sub(1));
        }
        // A plan for a workflow says whether the helper is at work on it.
        if status_changed {
            for (index, message) in state.messages.iter().enumerate().skip(self.loaded_from) {
                if message
                    .widgets
                    .iter()
                    .any(|widget| matches!(widget, AgUiWidget::WorkflowPlan(_)))
                {
                    self.remeasure_cards(index);
                }
            }
        }
        self.seen_len = state.messages.len();
        self.loaded_anchor = state
            .messages
            .get(self.loaded_from)
            .map(|message| message.id.clone());
    }

    /// Terminal cards grow as output streams in and when expanded.
    pub(crate) fn remeasure_terminal(&self) {
        for (index, row) in self.rows.iter().enumerate() {
            if matches!(row, Row::Terminal { .. }) {
                self.list.remeasure_items(index..index + 1);
            }
        }
    }

    /// The apps a chat needs changed: their row is as high as they now need, and so is
    /// the card of a plan that waits for them.
    pub(crate) fn remeasure_apps(&self, state: &WorkspaceState) {
        if let Some(row) = self.rows.iter().rposition(|row| *row == Row::Apps) {
            self.list.remeasure_items(row..row + 1);
        }
        for (index, message) in state.messages.iter().enumerate() {
            let waits = message.widgets.iter().any(|widget| {
                matches!(widget, AgUiWidget::WorkflowPlan(card)
                    if state.workflow_plans.standing(&card.plan)
                        == Some(&sovra_core::workflow_builder::PlanStanding::Waiting))
            });
            if waits {
                self.remeasure_cards(index);
            }
        }
    }

    /// Brings the plan that waits for an answer into sight, with its buttons.
    pub(crate) fn show_waiting_plan(&mut self, state: &WorkspaceState) {
        let waits = |widget: &AgUiWidget| {
            matches!(widget, AgUiWidget::WorkflowPlan(card)
                if state.workflow_plans.standing(&card.plan)
                    == Some(&sovra_core::workflow_builder::PlanStanding::Waiting))
        };
        self.plan_to_show = state
            .messages
            .iter()
            .rposition(|message| message.widgets.iter().any(waits))
            .map(|message| (message, PlanInSight::AtTheEnd, FRAMES_TO_SHOW_A_PLAN));
    }

    /// The next move of that. Returns whether another frame is needed for it.
    fn move_to_the_plan(&mut self) -> bool {
        let Some((message, at, frames)) = self.plan_to_show.take() else {
            return false;
        };
        let Some(row) = self.cards_row(message) else {
            return false;
        };
        let view = self.list.viewport_bounds();
        let card = self.list.bounds_for_item(row);
        let at = match at {
            PlanInSight::AtTheEnd => {
                let end = self.list.item_count().saturating_sub(1);
                if self.list.bounds_for_item(end).is_none() {
                    at
                } else if card.is_some_and(|card| {
                    card.top() >= view.top() || card.bottom() - view.top() >= view.size.height * 0.5
                }) {
                    return false;
                } else {
                    self.list.scroll_to(ListOffset {
                        item_ix: row,
                        offset_in_item: px(0.),
                    });
                    PlanInSight::AtTheCard
                }
            }
            PlanInSight::AtTheCard => match card {
                None => at,
                Some(card) => {
                    let below = card.bottom() - view.bottom();
                    if below > px(0.) {
                        self.list.scroll_by(below);
                    }
                    return false;
                }
            },
        };
        self.plan_to_show = frames.checked_sub(1).map(|left| (message, at, left));
        self.plan_to_show.is_some()
    }

    pub(crate) fn follow_latest(&self) {
        self.list.set_follow_mode(FollowMode::Tail);
    }

    fn ensure_loaded(&mut self, from: usize, state: &WorkspaceState, cx: &mut Context<Shell>) {
        if from < self.loaded_from {
            self.loaded_from = from;
            // Keep the anchor aligned with the new window start so `sync` does
            // not mistake a deliberate backward jump for a replaced transcript.
            self.loaded_anchor = state
                .messages
                .get(self.loaded_from)
                .map(|message| message.id.clone());
            self.sync(state, cx);
        }
    }

    pub(crate) fn jump_to_top(&mut self, state: &WorkspaceState, cx: &mut Context<Shell>) {
        self.plan_to_show = None;
        self.list.pause_following_tail();
        self.ensure_loaded(0, state, cx);
        self.list.scroll_to(ListOffset {
            item_ix: 0,
            offset_in_item: px(0.),
        });
    }

    pub(crate) fn jump_to_message(
        &mut self,
        message: usize,
        state: &WorkspaceState,
        cx: &mut Context<Shell>,
    ) {
        self.plan_to_show = None;
        self.list.pause_following_tail();
        self.ensure_loaded(message, state, cx);
        let target_row = self.row_index(message, 0).or_else(|| {
            self.rows
                .iter()
                .position(|row| matches!(row, Row::Message { message: of, .. } if *of == message))
        });
        if let Some(row) = target_row {
            self.list.scroll_to(ListOffset {
                item_ix: row,
                offset_in_item: px(0.),
            });
        }
    }

    pub(crate) fn jump_to_prev_message(
        &mut self,
        state: &WorkspaceState,
        window: &Window,
        cx: &mut Context<Shell>,
    ) -> bool {
        let nav = self.nav_state(state, window, cx);
        if let Some(target) = nav.prev_message {
            self.jump_to_message(target, state, cx);
            true
        } else {
            false
        }
    }

    pub(crate) fn jump_to_next_message(
        &mut self,
        state: &WorkspaceState,
        window: &Window,
        cx: &mut Context<Shell>,
    ) -> bool {
        let nav = self.nav_state(state, window, cx);
        if let Some(target) = nav.next_message {
            self.jump_to_message(target, state, cx);
            true
        } else if nav.can_scroll_down {
            self.follow_latest();
            true
        } else {
            false
        }
    }

    pub(crate) fn scroll_page(&mut self, up: bool, window: &Window, cx: &Context<Shell>) -> bool {
        let height = self.list.viewport_bounds().size.height;
        if height <= px(0.) {
            return false;
        }
        let overlap = design::tokens(cx).space.extra.to_pixels(window.rem_size());
        let step = (height - overlap).max(overlap);
        if up {
            let top = self.list.logical_scroll_top();
            if self.loaded_from == 0 && top.item_ix == 0 && top.offset_in_item <= px(0.) {
                return false;
            }
            self.list.pause_following_tail();
            self.list.scroll_by(-step);
            true
        } else {
            if self.list.is_following_tail() || self.list.is_scrolled_to_end() == Some(true) {
                return false;
            }
            self.list.scroll_by(step);
            true
        }
    }

    fn nav_state(
        &self,
        state: &WorkspaceState,
        window: &Window,
        cx: &gpui_kit::App,
    ) -> navigation::NavState {
        let slack = design::tokens(cx).space.hair.to_pixels(window.rem_size());
        let following_tail = self.list.is_following_tail();
        let top = self.list.logical_scroll_top();
        let can_scroll_up = self.loaded_from > 0 || top.item_ix > 0 || top.offset_in_item > slack;
        let can_scroll_down = !following_tail && self.list.is_scrolled_to_end() != Some(true);
        let scrollable =
            can_scroll_up || can_scroll_down || self.list.max_offset_for_scrollbar().y > slack;
        let navigable =
            navigation::navigable_messages(&state.messages, |msg| is_being_asked(state, msg));
        let (current_msg, at_message_top) = match self.rows.get(top.item_ix).copied() {
            Some(Row::Message { message, segment })
                if navigable.binary_search(&message).is_ok() =>
            {
                (Some(message), segment == 0 && top.offset_in_item <= slack)
            }
            _ => {
                let prev = self
                    .rows
                    .iter()
                    .take(top.item_ix.min(self.rows.len()))
                    .rev()
                    .find_map(|row| match *row {
                        Row::Message { message, .. }
                            if navigable.binary_search(&message).is_ok() =>
                        {
                            Some(message)
                        }
                        _ => None,
                    });
                (prev, false)
            }
        };
        let prev_message = if can_scroll_up {
            navigation::prev_target(&navigable, current_msg, at_message_top, following_tail)
        } else {
            None
        };
        let next_message = navigation::next_target(&navigable, current_msg, following_tail);
        let current_position = navigation::position_of(&navigable, current_msg);
        navigation::NavState {
            scrollable,
            can_scroll_up,
            can_scroll_down,
            prev_message,
            next_message,
            current_position,
        }
    }

    /// All rendered answer text of a reply, across its segments.
    #[cfg(test)]
    fn rendered_answer(&self, message: usize, cx: &gpui_kit::App) -> String {
        self.markdown[&message]
            .answer
            .segments
            .iter()
            .map(|segment| segment.state.read(cx).rendered_text().as_str().to_owned())
            .collect()
    }

    #[cfg(test)]
    fn segment_count(&self, message: usize) -> usize {
        self.markdown[&message].answer.segments.len()
    }
}

/// Where a prefix of `old` sits inside `new`: `(start in new, matched length)`.
fn align_loaded_rows(old: &[Row], new: &[Row]) -> (usize, usize) {
    if old.is_empty() {
        return (0, 0);
    }
    let mut best_start = 0;
    let mut best_len = 0;
    for start in 0..=new.len() {
        let max = old.len().min(new.len().saturating_sub(start));
        if max <= best_len {
            break;
        }
        let mut len = 0;
        while len < max && old[len] == new[start + len] {
            len += 1;
        }
        if len > best_len {
            best_len = len;
            best_start = start;
        }
    }
    (best_start, best_len)
}

/// Splice the list so a shared run of rows keeps its scroll anchor.
fn apply_row_splice(list: &ListState, old: &[Row], new: &[Row]) {
    let (start, matched) = align_loaded_rows(old, new);
    if matched == 0 {
        list.splice(0..old.len(), new.len());
        list.remeasure_items(0..new.len());
        return;
    }
    if start > 0 {
        list.splice(0..0, start);
    }
    let old_tail = &old[matched..];
    let new_tail = &new[start + matched..];
    if old_tail != new_tail {
        let at = start + matched;
        list.splice(at..at + old_tail.len(), new_tail.len());
        // The previous last stable row may lose its live line or actions.
        list.remeasure_items(at.saturating_sub(1)..new.len());
    }
}

/// The turn is running but no assistant message exists yet: show a waiting row.
fn awaiting_first_output(state: &WorkspaceState) -> bool {
    state.is_generating && state.last_reply().is_none()
}

/// `SovraSRX`'s elapsed format: `42s`, `3m`, `3m 12s`.
pub(crate) fn elapsed_label(ms: u64) -> String {
    let seconds = ms / 1000;
    match (seconds / 60, seconds % 60) {
        (0, s) => format!("{s}s"),
        (m, 0) => format!("{m}m"),
        (m, s) => format!("{m}m {s}s"),
    }
}

/// The frame of the conversation: it fills a narrow pane and stops at the
/// drawing's 860 on a wide one, for rows, bubbles, cards and the message box.
/// The paragraphs of a reply keep the narrower reading measure inside it
/// (`design::chat_prose`). In rems, so it follows the text size.
fn column(cx: &Context<Shell>) -> gpui_kit::Div {
    design::chat_frame(cx)
}

/// The conversation list, rendered by its own entity so `Shell` can embed it with
/// [`Entity::cached`]: GPUI then reuses its last layout and paint unless
/// `Shell::refresh_transcript` notifies it, instead of re-laying-out every visible
/// message whenever the composer cursor blinks or the sidebar changes.
pub(crate) struct Transcript {
    shell: WeakEntity<Shell>,
    #[cfg(test)]
    renders: usize,
}

impl Transcript {
    pub(crate) fn new(shell: WeakEntity<Shell>) -> Self {
        Self {
            shell,
            #[cfg(test)]
            renders: 0,
        }
    }
}

impl Render for Transcript {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        #[cfg(test)]
        {
            self.renders += 1;
        }
        let Some(shell) = self.shell.upgrade() else {
            return div().into_any_element();
        };
        let (transcript, again) = shell.update(cx, |shell, cx| {
            shell.follow_apps_in_chat(cx);
            shell.chat.asks = shell.asks_in_chat(cx);
            let Shell { chat, state, .. } = shell;
            chat.sync(state, cx);
            let again = chat.move_to_the_plan();
            (
                render_transcript(&shell.chat, &shell.state, shell.short_window, window, cx)
                    .into_any_element(),
                again,
            )
        });
        if again {
            cx.on_next_frame(window, |_, _, cx| cx.notify());
        }
        transcript
    }
}

fn nav_icon_btn(
    id: &'static str,
    icon: IconName,
    label: &'static str,
    disabled: bool,
    cx: &gpui_kit::App,
) -> gpui_kit::component::button::Button {
    let t = design::tokens(cx);
    design::resting(
        gpui_kit::Styled::rounded(
            design::quiet_icon_button(id, icon, label, cx),
            t.radius.pill,
        )
        .text_color(cx.theme().foreground),
        disabled,
        cx,
    )
}

fn render_nav_pill(
    nav: &navigation::NavState,
    short_window: bool,
    cx: &mut Context<Shell>,
) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    let position = (!short_window)
        .then_some(nav.current_position)
        .flatten()
        .filter(|&(_, total)| total >= 2);
    h_flex()
        .id("chat-nav-pill")
        .block_mouse_except_scroll()
        .test_support()
        .role(Role::Toolbar)
        .aria_label("Conversation navigation")
        .items_center()
        .gap(t.space.hair)
        .px(t.space.compact)
        .py(t.space.hair)
        .sovra_surface(Surface::Glass, cx)
        .rounded(t.radius.pill)
        .child(
            nav_icon_btn(
                "chat-jump-top",
                IconName::ArrowUpToLine,
                "Jump to top (Alt+Home)",
                !nav.can_scroll_up,
                cx,
            )
            .on_click(cx.listener(|shell, _, _, cx| {
                let Shell { chat, state, .. } = shell;
                chat.jump_to_top(state, cx);
                shell.refresh_transcript(cx);
            })),
        )
        .child(
            nav_icon_btn(
                "chat-prev-message",
                IconName::ChevronUp,
                "Previous message (Alt+Up)",
                nav.prev_message.is_none(),
                cx,
            )
            .on_click(cx.listener(|shell, _, window, cx| {
                let Shell { chat, state, .. } = shell;
                if chat.jump_to_prev_message(state, window, cx) {
                    shell.refresh_transcript(cx);
                }
            })),
        )
        .children(position.map(|(cur, total)| {
            div()
                .id("chat-nav-position")
                .test_support()
                .aria_label(format!("Message {cur} of {total}"))
                .px(t.space.compact)
                .sovra_text(TextRole::Detail, cx)
                .text_color(t.text_secondary)
                .whitespace_nowrap()
                .child(format!("{cur} / {total}"))
        }))
        .child(
            nav_icon_btn(
                "chat-next-message",
                IconName::ChevronDown,
                "Next message (Alt+Down)",
                nav.next_message.is_none() && !nav.can_scroll_down,
                cx,
            )
            .on_click(cx.listener(|shell, _, window, cx| {
                let Shell { chat, state, .. } = shell;
                if chat.jump_to_next_message(state, window, cx) {
                    shell.refresh_transcript(cx);
                }
            })),
        )
}

fn render_transcript(
    chat: &ChatPresentation,
    state: &WorkspaceState,
    short_window: bool,
    window: &Window,
    cx: &mut Context<Shell>,
) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    let nav = chat.nav_state(state, window, cx);
    let following_tail = chat.list.is_following_tail();
    // A pending delivery can fill the pane even when there is no chat to step through.
    let show_navigation = !state.messages.is_empty() && nav.scrollable;
    // The project heading can leave less than two buttons of height at large text
    // sizes. Leave that space to the message and keep the scrollbar and shortcuts.
    let height = chat.list.viewport_bounds().size.height;
    let room = (t.board.action + t.board.action + t.space.small).to_pixels(window.rem_size());
    let show_controls =
        (show_navigation || !following_tail) && (height == px(0.) || height >= room);
    let compact = design::WidthClass::of(chat.list.viewport_bounds().size.width, window)
        == design::WidthClass::Compact;
    let is_rtl = design::is_rtl(cx);
    div()
        .id("chat-scroll-area")
        .role(Role::Log)
        .aria_label("Conversation")
        .test_support()
        .relative()
        .size_full()
        .overflow_hidden()
        .child(
            list(
                chat.list.clone(),
                cx.processor(|shell, index, _, cx| render_row(shell, index, cx).into_any_element()),
            )
            .size_full(),
        )
        .child(
            gpui_kit::component::scroll::Scrollbar::vertical(&chat.list)
                .id("chat-scrollbar")
                .mode(gpui_kit::component::scroll::ScrollbarMode::Always),
        )
        .child(design::scroll_edge(ScrollEnd::Top, &chat.list, cx))
        .child(design::scroll_edge(ScrollEnd::Bottom, &chat.list, cx))
        .children(show_controls.then(|| {
            h_flex()
                .absolute()
                .bottom(if short_window {
                    t.space.hair
                } else {
                    t.space.small
                })
                .when(is_rtl, |el| el.left(t.space.large).flex_row_reverse())
                .when(!is_rtl, |el| el.right(t.space.large))
                .items_center()
                .gap(t.space.small)
                .child(chat.covered.probe(&chat.list))
                .children((!following_tail).then(|| {
                    let latest = if compact && show_navigation {
                        design::quiet_icon_button(
                            "chat-jump-latest",
                            IconName::ArrowDownToLine,
                            "Jump to latest",
                            cx,
                        )
                        .bg(t.elevated)
                    } else {
                        design::floating_button("chat-jump-latest", "Jump to latest", cx)
                            .icon(IconName::ArrowDownToLine)
                            .small()
                    };
                    latest
                        .accessibility_label("Jump to latest")
                        .tooltip("Jump to latest (Alt+End)")
                        .on_click(cx.listener(|shell, _, _, cx| {
                            shell.chat.follow_latest();
                            shell.refresh(cx);
                        }))
                }))
                .children(show_navigation.then(|| render_nav_pill(&nav, short_window, cx)))
        }))
}

pub(crate) fn render_chat_column(
    shell: &Shell,
    cx: &mut Context<Shell>,
) -> impl IntoElement + use<> {
    if let Some(setup) = shell.render_phone_install_chat(cx) {
        return setup;
    }
    let Shell {
        state, transcript, ..
    } = shell;
    // It also changes with what stands beside the chat, which the conversation is not
    // told of.
    let asks = shell.asks_in_chat(cx);
    let asks_anew = asks != shell.chat.asks;
    let t = design::tokens(cx);
    let help = shell
        .skill_menu
        .help
        .as_deref()
        .and_then(|name| shell.skills.find(name));
    let welcome = help.is_none()
        && !state
            .connections
            .outbound_messages
            .iter()
            .any(|m| m.session_id == state.session_id)
        && state.terminal.calls_for(&state.session_id).next().is_none()
        && state.messages.is_empty()
        && asks.is_none()
        && shell.composer_input.read(cx).value().is_empty()
        && !state.is_generating
        && state
            .file_drafts
            .get(&state.session_id)
            .is_none_or(|draft| draft.files.is_empty());
    let mut area = StyleRefinement::default().w_full().min_h_0();
    // The empty list yields its height to the welcome block.
    area.flex_grow = Some(if welcome { 0. } else { 1. });
    area.flex_basis = Some(px(0.).into());
    let drop_highlight = cx.theme().accent;
    v_flex()
        .id("sovra-chat-main")
        .test_support()
        .flex_1()
        .min_w_0()
        .min_h_0()
        .h_full()
        .px(t.cockpit.gutter)
        .pb(t.space.medium)
        .overflow_hidden()
        .drag_over::<gpui_kit::ExternalPaths>(move |style, _, _, _| style.bg(drop_highlight))
        .capture_key_down(
            cx.listener(|shell, event: &gpui_kit::KeyDownEvent, window, cx| {
                if shell.chat_model_picker.is_some() || shell.skill_menu.help.is_some() {
                    return;
                }
                let m = &event.keystroke.modifiers;
                let alt_only = m.alt && !m.control && !m.shift && !m.platform && !m.function;
                let shift_only = m.shift && !m.alt && !m.control && !m.platform && !m.function;
                let handled = if alt_only {
                    match event.keystroke.key.as_str() {
                        "up" => {
                            let Shell { chat, state, .. } = shell;
                            chat.jump_to_prev_message(state, window, cx)
                        }
                        "down" => {
                            let Shell { chat, state, .. } = shell;
                            chat.jump_to_next_message(state, window, cx)
                        }
                        "home" | "pageup" if !shell.state.messages.is_empty() => {
                            let Shell { chat, state, .. } = shell;
                            chat.jump_to_top(state, cx);
                            true
                        }
                        "end" | "pagedown" if !shell.chat.list.is_following_tail() => {
                            shell.chat.follow_latest();
                            true
                        }
                        _ => false,
                    }
                } else if shift_only {
                    match event.keystroke.key.as_str() {
                        "pageup" => shell.chat.scroll_page(true, window, cx),
                        "pagedown" => shell.chat.scroll_page(false, window, cx),
                        _ => false,
                    }
                } else {
                    false
                };
                if handled {
                    shell.refresh_transcript(cx);
                    cx.stop_propagation();
                }
            }),
        )
        .on_key_down(
            cx.listener(|shell, event: &gpui_kit::KeyDownEvent, window, cx| {
                if shell.chat_model_picker.is_some()
                    || shell.skill_menu.help.is_some()
                    || shell.chat.composer_focused
                    || event.keystroke.modifiers.modified()
                {
                    return;
                }
                let handled = match event.keystroke.key.as_str() {
                    "pageup" => shell.chat.scroll_page(true, window, cx),
                    "pagedown" => shell.chat.scroll_page(false, window, cx),
                    "home" if !shell.state.messages.is_empty() => {
                        let Shell { chat, state, .. } = shell;
                        chat.jump_to_top(state, cx);
                        true
                    }
                    "end" if !shell.chat.list.is_following_tail() => {
                        shell.chat.follow_latest();
                        true
                    }
                    _ => false,
                };
                if handled {
                    shell.refresh_transcript(cx);
                    cx.stop_propagation();
                }
            }),
        )
        .on_drop(
            cx.listener(|shell, paths: &gpui_kit::ExternalPaths, _, cx| {
                shell.drop_on_chat(paths.paths().to_vec(), cx);
            }),
        )
        .children(welcome.then(|| crate::welcome::render(shell, cx)))
        .children(help.is_none().then(|| {
            let anew = shell.read_aloud || asks_anew;
            crate::shell::drawn_when_told(transcript, area, anew)
        }))
        .children(crate::project_prep::render(shell, cx).map(|card| {
            h_flex()
                .w_full()
                .justify_center()
                .child(column(cx).child(card))
        }))
        .children(help.map(|skill| crate::skill_help::render(shell, skill, cx)))
        .children(crate::skill_menu::render(shell, cx).map(|menu| {
            // The menu yields to the message box. A fixed menu plus the thinking
            // row pushed the box below a short window at large text size. One row
            // stays clickable; the rest scrolls.
            h_flex()
                .w_full()
                .flex_shrink_1()
                .min_h(t.layout.compact_control_height)
                .max_h(t.layout.command_menu_height)
                .overflow_hidden()
                .justify_center()
                .child(column(cx).min_h_0().h_full().child(menu))
        }))
        .child(
            h_flex()
                .w_full()
                .flex_shrink_0()
                .justify_center()
                .child(column(cx).child(render_composer(shell, cx))),
        )
        .into_any_element()
}

/// Whether a new person still has to connect an AI before Sovra can answer.
pub(crate) fn needs_setup(state: &WorkspaceState) -> bool {
    state.models_loaded && !state.has_active_llm && !state.group_can_answer
}

/// The one thing to do next, in place of the starter chips, until an AI is ready.
pub(crate) fn render_first_step(
    state: &WorkspaceState,
    cx: &mut Context<Shell>,
) -> Option<gpui_kit::AnyElement> {
    use sovra_core::models::{FirstRunKey, SetupStage, first_run_text};
    if !needs_setup(state) {
        return None;
    }
    let t = design::tokens(cx);
    let language = design::ui_language(cx);
    let text = |key| first_run_text(&language, key);
    let (step, title, body, action, target) = match &state.setup_stage {
        SetupStage::NeedsModelSelection {
            connected_service, ..
        } => (
            text(FirstRunKey::StepTwo),
            text(FirstRunKey::PickTitle),
            text(FirstRunKey::PickBody).replace("{service}", connected_service),
            text(FirstRunKey::PickAction),
            "recommended-models",
        ),
        SetupStage::NeedsModelKey {
            connection_name, ..
        } => (
            text(FirstRunKey::StepTwo),
            text(FirstRunKey::KeyTitle),
            text(FirstRunKey::KeyBody).replace("{service}", connection_name),
            text(FirstRunKey::KeyAction),
            "selected-key",
        ),
        SetupStage::Loading | SetupStage::NeedsConnection | SetupStage::Ready { .. } => (
            text(FirstRunKey::StepOne),
            text(FirstRunKey::ConnectTitle),
            text(FirstRunKey::ConnectBody).to_owned(),
            text(FirstRunKey::ConnectAction),
            "openrouter-key",
        ),
    };
    let first = matches!(
        state.setup_stage,
        SetupStage::Loading | SetupStage::NeedsConnection | SetupStage::Ready { .. }
    );
    let local = text(FirstRunKey::LocalAction);
    Some(
        // The card that asks, with the edge of something that waits for the
        // person: the step as its label, what to do, then why.
        design::ask_card("chat-first-step", design::Standing::Needs, cx)
            .child(design::ask_label(step, design::Standing::Needs, cx))
            .child(
                div()
                    .id("chat-first-step-title")
                    .test_support()
                    .aria_label(title)
                    .sovra_text(TextRole::Body, cx)
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(title),
            )
            .child(design::ask_why(body, cx))
            .child(
                h_flex()
                    .flex_wrap()
                    .gap(t.space.small)
                    .pt(t.space.compact)
                    .child(
                        design::primary_button("chat-first-step-action", action, cx).on_click(
                            cx.listener(move |shell, _, window, cx| {
                                shell.handle_llm_setup_action(target, window, cx);
                            }),
                        ),
                    )
                    .children(first.then(|| {
                        design::button("chat-first-step-local", local, cx)
                            .ghost()
                            .on_click(cx.listener(|shell, _, window, cx| {
                                shell.handle_llm_setup_action("ollama", window, cx);
                            }))
                    }))
                    .child(
                        design::button("chat-first-step-group", "Borrow an AI from a group", cx)
                            .ghost()
                            .accessibility_label(
                                "Open Groups to borrow an AI from your family or team",
                            )
                            .on_click(cx.listener(|shell, _, _, cx| {
                                shell.select_tab(sovra_core::NavTab::Groups, cx);
                            })),
                    ),
            )
            .into_any_element(),
    )
}

fn render_row(shell: &Shell, index: usize, cx: &mut Context<Shell>) -> impl IntoElement + use<> {
    let Shell { state, chat, .. } = shell;
    // Two messages are 15 apart, as in the drawing; segments of one reply
    // continue at paragraph spacing. The person's own bubble brings 5 of its
    // own above and below, so its row adds only the rest.
    let t = design::tokens(cx);
    let (message_gap, paragraph_gap) = (t.cockpit.gap_small * 1.5, t.space.medium);
    let bubble_gap = t.cockpit.gap_small * 0.5;
    let (row, top, bottom) = match chat.rows.get(index).copied() {
        Some(Row::Message { message, segment }) => match state.messages.get(message) {
            Some(msg) if msg.role == MessageRole::User => (
                render_user_message(shell, msg, message, cx).into_any_element(),
                bubble_gap,
                bubble_gap,
            ),
            Some(msg) if let Some(about) = RunByName::of(msg) => (
                crate::workflow_shortcuts::line_about_a_run(msg, about, message, cx),
                message_gap,
                message_gap,
            ),
            Some(msg) if let Some(answer) = own_answer_in(msg) => (
                render_own_answer(&answer, message, cx).into_any_element(),
                bubble_gap,
                bubble_gap,
            ),
            Some(msg) => {
                let streaming = state.is_generating && message + 1 == state.messages.len();
                let answer = chat.markdown.get(&message).map(|markdown| &markdown.answer);
                let segments = answer.map_or(1, |answer| answer.segments.len());
                let soft = answer
                    .and_then(|answer| answer.segments.get(segment))
                    .is_some_and(|part| part.soft);
                (
                    render_assistant_segment(shell, msg, message, segment, streaming, cx)
                        .into_any_element(),
                    // A paragraph continued between sentences gets no gap.
                    match (segment, soft) {
                        (0, _) => message_gap,
                        (_, true) => Rems::ZERO,
                        (_, false) => paragraph_gap,
                    },
                    if segment + 1 == segments {
                        message_gap
                    } else {
                        Rems::ZERO
                    },
                )
            }
            None => (div().into_any_element(), Rems::ZERO, Rems::ZERO),
        },
        Some(Row::Outbound { index }) => {
            // The gap under a review card is part of what tail-follow keeps on
            // screen. A short window cannot spend it and still show Send.
            let gap = if shell.short_window {
                t.space.compact
            } else {
                message_gap
            };
            (
                {
                    let message = &state.connections.outbound_messages[index];
                    let trusted = state
                        .connections
                        .is_trusted(message.channel, &message.recipient);
                    crate::message_review::render(message, index, trusted, shell.short_window, cx)
                        .into_any_element()
                },
                gap,
                gap,
            )
        }
        Some(Row::Terminal { index }) => match state.terminal.call_at(index) {
            Some(view) => (
                crate::terminal_card::render(
                    view,
                    index,
                    chat.terminal_expanded.contains(&view.call.call_id),
                    chat.terminal_open.get(&view.call.call_id).copied(),
                    chat.terminal_scroll.get(&view.call.call_id),
                    cx,
                )
                .into_any_element(),
                message_gap,
                message_gap,
            ),
            None => (div().into_any_element(), Rems::ZERO, Rems::ZERO),
        },
        Some(Row::Apps) => (
            crate::workflow_needs::render_in_chat(shell, cx)
                .unwrap_or_else(|| div().into_any_element()),
            message_gap,
            message_gap,
        ),
        Some(Row::Questions) => (
            div()
                .id("chat-workflow-questions")
                .test_support()
                .role(Role::Group)
                .aria_label("Questions from this workflow")
                .w_full()
                .min_w_0()
                .child(shell.workflow_questions.clone())
                .into_any_element(),
            message_gap,
            message_gap,
        ),
        Some(Row::Waiting) | None => (
            h_flex()
                .w_full()
                .min_w_0()
                .items_start()
                .gap(t.cockpit.inset)
                .when(design::is_rtl(cx), gpui_kit::Styled::flex_row_reverse)
                .child(sovra_mark(true, cx))
                .child(waiting_pill(state, chat, cx))
                .into_any_element(),
            message_gap,
            message_gap,
        ),
    };
    // At the end there's no more scrolling to uncover a button behind the toolbar.
    // Keep the final row's actions above it even while following a new reply.
    let bottom = if index + 1 == chat.rows.len() && !state.messages.is_empty() {
        t.board.action + t.space.hair + t.space.hair + t.space.small
    } else {
        bottom
    };
    h_flex()
        .w_full()
        .justify_center()
        .relative()
        .child(column(cx).pt(top).pb(bottom).child(row))
        .child(design::row_follows_keyboard(
            &chat.list,
            index,
            &chat.covered,
        ))
}

fn render_user_message(
    shell: &Shell,
    msg: &ChatMessage,
    index: usize,
    cx: &Context<Shell>,
) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    let chat = &t.chat;
    let copy_id = msg.id.clone();
    let shortcut = crate::widgets::skill_pill::leading_skill(&shell.skills, &msg.text);
    let body = shortcut.as_ref().map_or(msg.text.as_str(), |(_, range)| {
        crate::widgets::skill_pill::remainder(&msg.text, range)
    });
    // Under the bubble, at its side: always there, and reached with Tab.
    let actions = design::action_row(cx)
        .id(("user-actions", index))
        .children(
            shell
                .chat
                .share
                .control(&msg.id, !msg.text.trim().is_empty(), index, cx),
        )
        .child(crate::voice_view::read_button(shell, &msg.id, index, cx))
        .children(crate::voice_view::message_transport(
            &shell.voice.state,
            &msg.id,
            index,
            (
                "voice-pause-message",
                "voice-resume-message",
                "voice-stop-message",
            ),
            cx,
        ))
        .child(
            design::button(("copy-user-message", index), "", cx)
                .ghost()
                .xsmall()
                .child(
                    Icon::new(IconName::Copy)
                        .xsmall()
                        .text_color(t.text_secondary),
                )
                .px(t.space.compact)
                .accessibility_label("Copy message")
                .opacity(chat.action_idle_opacity)
                // The words are read when the button is pressed, so drawing
                // the row copies nothing.
                .on_click(cx.listener(move |shell, _, _, cx| {
                    if let Some(text) = message_words(&shell.state, &copy_id) {
                        cx.write_to_clipboard(ClipboardItem::new_string(text));
                    }
                }))
                .map(design::in_sight),
        );
    let words = v_flex()
        .min_w_0()
        .max_w_full()
        .gap(t.space.small)
        .children((!msg.attachments.is_empty()).then(|| {
            v_flex().min_w_0().max_w_full().gap(t.space.small).children(
                msg.attachments.iter().enumerate().map(|(att_idx, file)| {
                    let item = crate::widgets::media_card::item_from_attachment(
                        &shell.state.session_id,
                        file,
                    );
                    v_flex()
                        .gap(t.space.compact)
                        .child(
                            design::button(
                                (
                                    gpui_kit::SharedString::from(format!(
                                        "user-attachment-open-{index}"
                                    )),
                                    att_idx,
                                ),
                                "",
                                cx,
                            )
                            .ghost()
                            .w_full()
                            .min_w_0()
                            .h_auto()
                            .justify_start()
                            .p(t.space.hair)
                            .accessibility_label(format!("Preview {}", file.name))
                            .child(crate::widgets::attachments::file_card(file, cx))
                            .on_click(cx.listener(
                                move |shell, _, window, cx| {
                                    shell.open_media_lightbox(item.clone(), window, cx);
                                },
                            )),
                        )
                        .children(file.note.as_ref().map(|note| {
                            div()
                                .sovra_text(TextRole::Small, cx)
                                .text_color(t.text_secondary)
                                .child(note.clone())
                        }))
                }),
            )
        }))
        .child(
            div()
                .id(("user-text", index))
                .test_support()
                // Phones and screen readers read the conversation through these.
                .role(Role::Comment)
                .aria_label(msg.text.clone())
                .min_w_0()
                .max_w_full()
                .flex()
                .flex_col()
                .gap(t.space.compact)
                .children(shortcut.as_ref().map(|(skill, _)| {
                    crate::widgets::skill_pill::pill(
                        ("message-skill-pill", index),
                        &skill.title,
                        crate::skill_library::skill_icon(skill),
                        cx,
                    )
                }))
                .children((!body.is_empty()).then(|| {
                    // Stretch the view to the bubble's *inner* width. A
                    // start-aligned flex child uses its intrinsic width
                    // for long Markdown paragraphs and paints past it.
                    div()
                        .id(("user-text-body", index))
                        .test_support()
                        .when(shortcut.is_some(), |body_view| {
                            body_view.aria_label(body.to_owned())
                        })
                        .min_w_0()
                        .max_w_full()
                        .overflow_hidden()
                        .child(
                            TextView::markdown(("user-text-md", index), body.to_owned())
                                .min_w_0()
                                .w_full()
                                .style(design::markdown_style(cx))
                                .selectable(true)
                                .scrollable(false),
                        )
                })),
        );
    div().id(("user-msg", index)).w_full().min_w_0().child(
        design::own_bubble(("user-bubble", index), words)
            .caption(design::caption(
                ("user-caption", index),
                "",
                own_caption(&shell.state, msg),
                cx,
            ))
            .under(actions),
    )
}

/// The line over the person's own message: who it went to where that is a
/// helper or a team, and the time where the message has one.
fn own_caption(state: &WorkspaceState, msg: &ChatMessage) -> String {
    let who = recipient(state).map_or_else(|| "You".to_owned(), |name| format!("You to {name}"));
    match time_of(state, msg) {
        Some(time) => format!("{who} · {time}"),
        None => who,
    }
}

/// Who answers the open chat other than Sovra alone: the helper of a direct
/// chat, or the helpers of a team chat by name.
pub(crate) fn recipient(state: &WorkspaceState) -> Option<String> {
    use sovra_core::teams::{TeamRoom, chat_members, room_title};
    match &state.room {
        TeamRoom::Ordinary => None,
        TeamRoom::Direct { .. } => chat_members(&state.team.members, &state.room)
            .first()
            .map(|helper| helper.name.clone()),
        TeamRoom::Group { .. } => room_title(&state.room, &state.team.members),
    }
}

/// When a message was written, on the person's own clock: "09:05". Only for a
/// message that recorded its time, and only once the person's clock is known;
/// the words "Now" and "Earlier" a message carries are no time.
fn time_of(state: &WorkspaceState, msg: &ChatMessage) -> Option<String> {
    let zone = state.local_zone.as_ref()?;
    Some(sovra_core::code::cockpit::talk::clock(
        msg.occurred_at?,
        zone,
    ))
}

/// What the person answered a workflow, as their own words. It is plain text: nothing
/// they typed there is taken for Markdown, and it is no message to an AI.
fn render_own_answer(
    answer: &OwnAnswer,
    index: usize,
    cx: &Context<Shell>,
) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    let from = answer
        .from
        .as_ref()
        .map_or_else(String::new, |from| format!(" {from}"));
    let read_out = format!("You answered{from}: {}", answer.words);
    let words = v_flex()
        .id(("user-text", index))
        .test_support()
        .role(Role::Comment)
        .aria_label(crate::workflow_panel::words::visible(&read_out).into_owned())
        .min_w_0()
        .max_w_full()
        .children(
            sovra_core::shown_words::visible_lines(&answer.words)
                .into_iter()
                .map(|line| {
                    div()
                        .min_w_0()
                        .min_h(t.space.medium)
                        .whitespace_normal()
                        .child(line)
                }),
        );
    div().id(("user-msg", index)).w_full().min_w_0().child(
        design::own_bubble(("user-bubble", index), words).caption(design::caption(
            ("user-caption", index),
            "",
            crate::workflow_panel::words::visible(&format!("You answered{from}")).into_owned(),
            cx,
        )),
    )
}

/// A team member's face: their emoji in a soft circle, sized like the Sovra avatar.
pub(crate) fn member_avatar<V>(
    icon: &str,
    size: Rems,
    cx: &Context<V>,
) -> impl IntoElement + use<V> {
    let t = design::tokens(cx);
    div()
        .size(size)
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .rounded_full()
        .bg(t.subtle)
        .border_1()
        .border_color(t.material_border)
        .text_size(size * 0.55)
        .child(icon.to_owned())
}

/// Sovra's own mark beside what it says: the logo in the round 28 shape every
/// helper's mark has. A thin ring stands round it while the reply is written;
/// it is still on purpose, since a turning one would redraw the window every
/// frame of a long answer.
fn sovra_mark(active: bool, cx: &gpui_kit::App) -> gpui_kit::Div {
    design::logo_mark(
        "assistant-avatar",
        design::AvatarSize::Reply,
        active.then(|| "assistant-ring".into()),
        cx,
    )
}

fn turn_elapsed(chat: &ChatPresentation) -> String {
    let ms = chat
        .turn_started
        .get(&chat.session_id)
        .map_or(0, |started| {
            u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX)
        });
    elapsed_label(ms)
}

/// Before the answer: one plain line, its words shimmering, and a once-a-second
/// timer. It stands where the first line of the steps will.
fn waiting_pill(
    state: &WorkspaceState,
    chat: &ChatPresentation,
    cx: &Context<Shell>,
) -> impl IntoElement + use<> {
    let label = if state.is_reconnecting {
        "Reconnecting…"
    } else if state.is_trying_again() {
        "No answer yet. Trying again…"
    } else {
        "Sovra is thinking…"
    };
    let t = design::tokens(cx);
    h_flex()
        .id("chat-response-status")
        .test_support()
        .role(Role::Status)
        .aria_label(label)
        .min_h(t.cockpit.fold_height)
        .gap(t.space.compact)
        .items_center()
        .sovra_text(TextRole::Small, cx)
        .text_color(t.text_secondary)
        .child(ShimmerText::new(label))
        .child(
            div()
                .text_color(cx.theme().muted_foreground)
                .child(format!("· {}", turn_elapsed(chat))),
        )
}

/// While the answer streams: a static dot, what Sovra is doing and the elapsed time.
fn live_line(chat: &ChatPresentation, cx: &Context<Shell>) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    h_flex()
        .id("chat-response-status")
        .test_support()
        .role(Role::Status)
        .aria_label("Sovra is writing")
        .min_h(t.cockpit.pill_height)
        .gap(t.space.compact)
        .items_center()
        .sovra_text(TextRole::Small, cx)
        .text_color(t.text_secondary)
        .child(div().size(t.space.small).rounded_full().bg(t.accent.violet))
        .child("Writing…")
        .child(format!("· {}", turn_elapsed(chat)))
}

fn render_thinking(
    msg: &ChatMessage,
    thinking: &ThinkingView,
    index: usize,
    live: bool,
    chat: &ChatPresentation,
    cx: &mut Context<Shell>,
) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    // Open while the model is reasoning, folded once the answer starts — unless the
    // reader chose otherwise.
    let open = chat.thinking_open.get(&index).copied().unwrap_or(live);
    let label = if live {
        format!("Thinking… {}", turn_elapsed(chat))
    } else {
        msg.thinking_ms.map_or_else(
            || "Thought for a moment".to_owned(),
            |ms| format!("Thought for {}", elapsed_label(ms.max(1000))),
        )
    };
    // The same line the steps fold to, on the same rail.
    let header = if live {
        design::steps_header_live(("thinking-toggle", index), open, label, None, None, cx)
    } else {
        design::steps_header(("thinking-toggle", index), open, label, None, None, cx)
    };
    let mut block = v_flex().id(("thinking", index)).w_full().min_w_0().child(
        header
            .accessibility_label(if open {
                "Hide reasoning"
            } else {
                "Show reasoning"
            })
            .on_click(cx.listener(move |shell, _, _, cx| {
                shell.chat.thinking_open.insert(index, !open);
                // The list is indexed by row, not by message.
                shell.chat.remeasure_message(index);
                shell.refresh_transcript(cx);
            }))
            .map(design::in_sight),
    );
    if open {
        // Stays on the newest thought while it is being written, unless the
        // reader scrolled up in the box; the wheel moves the box, not the chat.
        block = block.child(
            thinking
                .scroll
                .attach(div().id(("thinking-body", index)).test_support(), cx)
                .max_h(t.chat.thinking_max_height)
                .overflow_y_scroll()
                .px(t.space.compact)
                // Long reasoning is read at 13, a size over the steps beside it.
                .sovra_text(TextRole::Note, cx)
                .text_color(t.text_secondary)
                // While reasoning streams, the pinned panel shows only its end, so
                // only the last segments are built; opened later, all of them are.
                .children(
                    thinking
                        .text
                        .segments
                        .iter()
                        .skip(if live {
                            thinking.text.segments.len().saturating_sub(2)
                        } else {
                            0
                        })
                        // No explicit style: the view inherits this muted text colour.
                        .map(|part| {
                            div()
                                .pt(if part.start > 0 && !part.soft {
                                    t.space.small + t.space.compact
                                } else {
                                    Rems::ZERO
                                })
                                .child(
                                    TextView::new(&part.state)
                                        .selectable(true)
                                        .scrollable(false),
                                )
                        }),
                ),
        );
    }
    block
}

fn render_assistant_segment(
    shell: &Shell,
    msg: &ChatMessage,
    index: usize,
    segment: usize,
    streaming: bool,
    cx: &mut Context<Shell>,
) -> impl IntoElement + use<> {
    let Shell {
        state,
        chat,
        media_playback,
        media_preview_cache,
        media_inline_images,
        ..
    } = shell;
    let media_ctx = crate::agui_widgets::MediaRenderContext {
        playback: media_playback,
        preview_cache: media_preview_cache,
        inline_images: media_inline_images,
    };
    let t = design::tokens(cx);
    let markdown = chat
        .markdown
        .get(&index)
        .expect("assistant Markdown is synchronized before rendering");
    let first = segment == 0;
    let last = segment + 1 == markdown.answer.segments.len();
    let answering = !msg.text.is_empty();
    // Replies before the person's latest message belong to turns that are over.
    let earlier_turns = state
        .messages
        .iter()
        .rposition(|message| message.role == MessageRole::User)
        .unwrap_or(0);
    let mut content = v_flex().w_full().min_w_0().gap(t.space.small);
    if first && answering && msg.text.len() >= 800 {
        content = content.child(h_flex().w_full().child(crate::voice_view::read_button_at(
            shell,
            &msg.id,
            index,
            "voice-read-message-top",
            cx,
        )));
    }
    let by_a_workflow = is_workflow_line(msg);
    // Several lines of one run are one thing it says, and the next run starts anew.
    let goes_on = by_a_workflow
        && index
            .checked_sub(1)
            .and_then(|before| state.messages.get(before))
            .is_some_and(|before| writer(before) == writer(msg) && !are_of_two_runs(before, msg));
    if first {
        // The reasoning and the steps fold on one rail.
        let mut steps: Vec<gpui_kit::AnyElement> = Vec::new();
        if let Some(thinking) = &markdown.thinking {
            steps.push(
                render_thinking(
                    msg,
                    thinking,
                    index,
                    streaming && !answering && !state.is_reconnecting,
                    chat,
                    cx,
                )
                .into_any_element(),
            );
        }
        // The work log replaces the initial thinking pill.
        for widget in &msg.widgets {
            if let AgUiWidget::WorkLog(work) = widget
                && !work.only_about_a_workflow()
            {
                let chosen = chat.work_open.get(&index).copied();
                steps.push(crate::work_log::block(work, index, chosen, cx).into_any_element());
            }
        }
        if !steps.is_empty() {
            content = content.child(crate::work_log::on_rail(steps, cx));
        }
        // Put the requested visual before the full, saveable pin reference text.
        content = content.children(
            msg.widgets
                .iter()
                .enumerate()
                .filter(|(_, widget)| matches!(widget, AgUiWidget::GpioDiagram { .. }))
                .map(|(widget_index, widget)| {
                    render_agui_widget(
                        widget,
                        index,
                        widget_index,
                        &state.artifacts,
                        &media_ctx,
                        chat,
                        cx,
                    )
                }),
        );
    }
    let raw = msg
        .speaker
        .as_ref()
        .is_some_and(|speaker| speaker.member_id.starts_with("service:") && is_raw_data(&msg.text));
    let raw_open = chat.work_open.get(&index).copied().unwrap_or(false);
    if raw && first {
        content = content.child(
            h_flex().child(
                design::button(
                    ("service-data", index),
                    if raw_open {
                        "Hide the information"
                    } else {
                        "See the information it sent"
                    },
                    cx,
                )
                .ghost()
                .xsmall()
                .on_click(cx.listener(move |shell, _, _, cx| {
                    shell.chat.work_open.insert(index, !raw_open);
                    shell.chat.remeasure_message(index);
                    shell.refresh_transcript(cx);
                }))
                .map(design::in_sight),
            ),
        );
    }
    let part = markdown
        .answer
        .segments
        .get(segment)
        .filter(|part| (!raw || raw_open) && part.fed > part.start);
    if let Some(part) = part {
        let source = sovra_core::artifacts::ArtifactSource {
            session_id: state.session_id.clone(),
            message_id: msg.id.clone(),
            author: msg
                .speaker
                .as_ref()
                .map_or_else(|| "Sovra".to_owned(), |speaker| speaker.name.clone()),
            shared_from: String::new(),
            from_group: state.from_group_at(index).map(Box::new),
        };
        let view = TextView::new(&part.state)
            .selectable(true)
            .scrollable(false)
            .style(design::chat_markdown_style(cx))
            .code_block_actions(move |code, _, cx| {
                let text = code.code().to_string();
                let language = code.lang().map(|lang| lang.to_string()).unwrap_or_default();
                let save = sovra_core::artifacts::draft_from_piece(
                    &language,
                    &text,
                    source.clone(),
                    "Saved snippet",
                );
                h_flex()
                    .gap(design::tokens(cx).space.hair)
                    .child(
                        design::button("copy-code", "Copy", cx)
                            .ghost()
                            .xsmall()
                            .icon(IconName::Copy)
                            .on_click(move |_, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
                            })
                            .map(design::in_sight),
                    )
                    .child(
                        design::button("save-code", "Save", cx)
                            .ghost()
                            .xsmall()
                            .icon(IconName::Bookmark)
                            .accessibility_label("Save this to Artifacts")
                            .on_click(move |_, _, cx| {
                                let _ = cx.global::<crate::RuntimeClient>().0.send(
                                    sovra_core::Command::Artifacts(
                                        sovra_core::artifacts::ArtifactCommand::Save(save.clone()),
                                    ),
                                );
                            })
                            .map(design::in_sight),
                    )
            });
        // The paragraphs keep the reading measure; cards and boards beside
        // them take the whole frame.
        let body = design::chat_prose(cx)
            .sovra_text(TextRole::Reply, cx)
            .child(view);
        content = content.child(if first {
            body.id(("assistant-answer", index))
                .test_support()
                .role(Role::Article)
                .aria_label(sovra_core::hide_memory_citation_tokens(&msg.text).into_owned())
                .into_any_element()
        } else {
            body.id(("assistant-segment", index * 100_000 + segment))
                .test_support()
                .into_any_element()
        });
    }
    if last {
        if !msg.attachments.is_empty() {
            content =
                content.children(msg.attachments.iter().enumerate().map(|(att_idx, file)| {
                    let item =
                        crate::widgets::media_card::item_from_attachment(&state.session_id, file);
                    let thumb = crate::widgets::attachments::cached_thumbnail(file);
                    crate::widgets::media_card::render_media_card(
                        &item,
                        index * 100 + 50 + att_idx,
                        media_playback,
                        media_preview_cache.get(&item.id),
                        thumb,
                        cx,
                    )
                }));
        }
        content = content.children(
            msg.widgets
                .iter()
                .enumerate()
                .filter(|(_, widget)| {
                    !matches!(
                        widget,
                        AgUiWidget::WorkLog(_) | AgUiWidget::GpioDiagram { .. }
                    )
                })
                .map(|(widget_index, widget)| {
                    if let AgUiWidget::ScreenQuestions(form) = widget {
                        return crate::screen_questions::render(
                            form,
                            index * 10 + widget_index,
                            index,
                            index < earlier_turns,
                            &chat.screen_answers,
                            cx,
                        );
                    }
                    if let AgUiWidget::WorkflowPlan(card) = widget {
                        let place = crate::workflow_plan_card::Place {
                            widget: index * 10 + widget_index,
                            message: index,
                        };
                        return crate::workflow_plan_card::render(card, place, shell, cx);
                    }
                    // A board whose turn failed or was stopped never got its last
                    // update; once the turn is over it must not read "in progress".
                    // Only for earlier turns (the person has written since): the
                    // newest reply may belong to a turn that is still being set up.
                    let stopped = (index < earlier_turns)
                        .then(|| crate::agui_widgets::stopped_board(widget))
                        .flatten();
                    render_agui_widget(
                        stopped.as_ref().unwrap_or(widget),
                        index,
                        widget_index,
                        &state.artifacts,
                        &media_ctx,
                        chat,
                        cx,
                    )
                    .into_any_element()
                }),
        );
        if streaming {
            let empty = !answering
                && markdown.thinking.is_none()
                && msg.widgets.iter().all(|widget| {
                    matches!(widget, AgUiWidget::WorkLog(work) if work.only_about_a_workflow())
                })
                && msg.speaker.is_none();
            if state.is_reconnecting || empty {
                content = content.child(waiting_pill(state, chat, cx));
            } else if answering {
                content = content.child(live_line(chat, cx));
            }
        }
        // What a workflow says in a few words is read, and there is nothing to
        // do with it.
        let brief = by_a_workflow && msg.text.lines().count() <= 1 && msg.text.len() <= 160;
        if !streaming && !brief && (answering || msg.model.is_some()) {
            let citations = sovra_core::memory_citation_refs(&msg.text);
            if !citations.is_empty() {
                content = content.child(crate::agui_widgets::render_memory_recall_card(
                    &citations, index, cx,
                ));
            }
            // Every button below holds only the reply's id and reads its
            // words when pressed, so drawing the row copies nothing.
            let has_words = !sovra_core::hide_memory_citation_tokens(&msg.text)
                .trim()
                .is_empty();
            let (copy_id, save_id, decision_id) = (msg.id.clone(), msg.id.clone(), msg.id.clone());
            let saved = state
                .artifacts
                .artifacts
                .iter()
                .any(|artifact| artifact.source.message_id == msg.id);
            let decision_reference = format!("Chat {} / reply {}", state.session_id, msg.id);
            // A pack that shows the working names the model that wrote the reply.
            let decision_model = msg
                .model
                .as_ref()
                .map(|model| format!("{} ({})", model.name, model.provider));
            let source = sovra_core::artifacts::ArtifactSource {
                session_id: state.session_id.clone(),
                message_id: msg.id.clone(),
                author: msg
                    .speaker
                    .as_ref()
                    .map_or_else(|| "Sovra".to_owned(), |speaker| speaker.name.clone()),
                shared_from: String::new(),
                from_group: state.from_group_at(index).map(Box::new),
            };
            content = content.child(
                design::action_row(cx)
                    .id(("message-actions", index))
                    .child(crate::voice_view::read_button(shell, &msg.id, index, cx))
                    .children(crate::voice_view::message_transport(
                        &shell.voice.state,
                        &msg.id,
                        index,
                        (
                            "voice-pause-message",
                            "voice-resume-message",
                            "voice-stop-message",
                        ),
                        cx,
                    ))
                    .w_full()
                    .opacity(t.chat.action_idle_opacity)
                    .hover(|style| style.opacity(1.))
                    .children(answering.then(|| {
                        design::button(("copy-message", index), "", cx)
                            .ghost()
                            .xsmall()
                            .child(
                                Icon::new(IconName::Copy)
                                    .xsmall()
                                    .text_color(t.text_secondary),
                            )
                            .px(t.space.compact)
                            .accessibility_label("Copy response")
                            .on_click(cx.listener(move |shell, _, _, cx| {
                                if let Some(text) = message_words(&shell.state, &copy_id) {
                                    cx.write_to_clipboard(ClipboardItem::new_string(text));
                                }
                            }))
                            .map(design::in_sight)
                    }))
                    .children(answering.then(|| {
                        design::button(
                            ("save-message", index),
                            if saved { "Saved" } else { "Save" },
                            cx,
                        )
                        .ghost()
                        .xsmall()
                        .icon(Icon::new(if saved {
                            IconName::Check
                        } else {
                            IconName::Bookmark
                        }))
                        .px(t.space.compact)
                        .accessibility_label(if saved {
                            "Saved to Artifacts"
                        } else {
                            "Save this answer to Artifacts"
                        })
                        .tooltip("Keep this in Artifacts")
                        .on_click(cx.listener(move |shell, _, _, cx| {
                            let Some(save_text) = message_words(&shell.state, &save_id) else {
                                return;
                            };
                            let draft = sovra_core::artifacts::draft_from_reply(
                                &save_text,
                                source.clone(),
                                "Saved answer",
                            );
                            let _ = cx.global::<crate::RuntimeClient>().0.send(
                                sovra_core::Command::Artifacts(
                                    sovra_core::artifacts::ArtifactCommand::Save(draft),
                                ),
                            );
                        }))
                        .map(design::in_sight)
                    }))
                    .children(
                        answering
                            .then(|| chat.share.control(&msg.id, has_words, index, cx))
                            .flatten(),
                    )
                    .children(
                        // The model is named over the reply; which connection
                        // and why it was chosen stay in sight here.
                        msg.model
                            .as_ref()
                            .and_then(|model| render_route_pill(model, index, cx)),
                    )
                    .children((answering && !by_a_workflow).then(|| {
                        design::button(("record-decision", index), "Record a decision", cx)
                            .ghost()
                            .xsmall()
                            .on_click(cx.listener(move |shell, _, window, cx| {
                                // Built when asked for, not on every frame.
                                let Some(decision_text) = message_words(&shell.state, &decision_id)
                                else {
                                    return;
                                };
                                let draft = sovra_core::decisions::DecisionDraft {
                                    decision: decision_text.clone(),
                                    chat: Some(sovra_core::decisions::DecisionEvidence {
                                        reference: decision_reference.clone(),
                                        passage: decision_text,
                                    }),
                                    chat_model: decision_model.clone(),
                                    ..Default::default()
                                };
                                shell.record_decision(draft, window, cx);
                            }))
                            .map(design::in_sight)
                    })),
            );
        }
    }
    let content = if first && part.is_none() && !msg.widgets.is_empty() {
        content
            .id(("assistant-answer", index))
            .test_support()
            .role(Role::Article)
            .aria_label(sovra_core::hide_memory_citation_tokens(&msg.text).into_owned())
            .into_any_element()
    } else {
        content.into_any_element()
    };
    // The first part of what someone says has their mark and the line that
    // names them; what follows stands at the edge their words start at.
    let row = if first && !goes_on {
        let mark = if by_a_workflow {
            crate::workflow_panel::look::speaker(cx).into_any_element()
        } else if let Some(speaker) = &msg.speaker {
            design::emoji_mark(
                ("reply-mark", index),
                speaker.icon.clone(),
                design::AvatarSize::Reply,
                speaker.name.clone(),
                cx,
            )
            .into_any_element()
        } else {
            sovra_mark(streaming, cx).into_any_element()
        };
        design::reply_row(
            mark,
            reply_caption(state, msg, index, by_a_workflow, cx),
            content,
            cx,
        )
    } else {
        design::reply_row_continued(content, cx)
    };
    // The list owns the room between rows, so that a paragraph that goes on
    // in the next row follows without a gap.
    row.my_0().id(("assistant-msg", index * 100_000 + segment))
}

/// The line over a reply: who wrote it in semibold, then the project the chat
/// is in and the time, each only where the chat has one. Sovra's own line
/// names the model that wrote the reply once that is known.
fn reply_caption(
    state: &WorkspaceState,
    msg: &ChatMessage,
    index: usize,
    by_a_workflow: bool,
    cx: &Context<Shell>,
) -> gpui_kit::AnyElement {
    let rest = state
        .chat_project()
        .map(|project| project.name.clone())
        .into_iter()
        .chain(time_of(state, msg))
        .collect::<Vec<_>>()
        .join(" · ");
    if let Some(speaker) = &msg.speaker {
        let who = if by_a_workflow {
            crate::workflow_shortcuts::called(state, speaker)
        } else {
            signature(speaker)
        };
        return design::caption(("team-speaker", index), who, rest, cx).into_any_element();
    }
    let said = design::caption_words(
        &msg.model.as_ref().map_or_else(
            || "Sovra".to_owned(),
            |model| format!("Sovra · {}", model_name(model)),
        ),
        &rest,
    );
    design::caption_line(cx)
        .id(("reply-caption", index))
        .test_support()
        .role(Role::Note)
        .aria_label(said)
        .child(design::caption_lead("Sovra", cx))
        .children(
            msg.model
                .as_ref()
                .map(|model| render_model_name(model, index, cx)),
        )
        .children((!rest.is_empty()).then(|| design::caption_rest(format!("· {rest}"))))
        .into_any_element()
}

/// Which workflow says a line. What the person answered it, they say themselves.
fn writer(message: &ChatMessage) -> Option<&str> {
    message
        .speaker
        .as_ref()
        .filter(|_| is_workflow_line(message) && own_answer_in(message).is_none())
        .map(|speaker| speaker.member_id.as_str())
}

/// Whether `message` is a question of a workflow that is not answered yet.
fn is_being_asked(state: &WorkspaceState, message: &ChatMessage) -> bool {
    is_workflow_line(message)
        && state.workflow_runs.questions.iter().any(|question| {
            question.chat.as_deref() == Some(state.session_id.as_str())
                && question.line_id() == message.id
        })
}

/// Data written for a program, not a person: folded away until asked for.
fn is_raw_data(text: &str) -> bool {
    let text = text.trim();
    text.starts_with(['{', '[']) && serde_json::from_str::<serde_json::Value>(text).is_ok()
}

/// The words of chat message `id` as the reader sees them: a reply without
/// its hidden memory references, something the person wrote as written.
/// Looked up when a button is pressed, so drawing a row copies no text.
pub(crate) fn message_words(state: &WorkspaceState, id: &str) -> Option<String> {
    let message = state
        .messages
        .iter()
        .rev()
        .find(|message| message.id == id)?;
    Some(if message.role == MessageRole::User {
        message.text.clone()
    } else {
        sovra_core::hide_memory_citation_tokens(&message.text).into_owned()
    })
}

/// Who wrote a reply, over it: the name and what the helper does. A workflow is named after
/// what it does, and says it once.
fn signature(speaker: &sovra_core::Speaker) -> String {
    let (name, role) = (speaker.name.trim(), speaker.role.trim());
    if role.is_empty() || role.eq_ignore_ascii_case(name) {
        name.to_owned()
    } else {
        format!("{name} · {role}")
    }
}

/// What a model is called: its name, or its id where it has none.
fn model_name(model: &ResponseModel) -> &str {
    if model.name.is_empty() {
        &model.model_id
    } else {
        &model.name
    }
}

/// The model's part of the line over a reply. Its whole story (the id, the
/// connection, why it was chosen) is what it says to a screen reader and a
/// phone, and what shows when the pointer rests on it.
fn render_model_name(
    model: &ResponseModel,
    index: usize,
    cx: &Context<Shell>,
) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    let name = model_name(model);
    let details = format!(
        "Response model: {name}\nModel ID: {}{}{}",
        model.model_id,
        if model.provider.is_empty() {
            String::new()
        } else {
            format!("\nConnection: {}", model.provider)
        },
        model
            .route
            .as_ref()
            .map_or_else(String::new, |route| format!("\nChosen for: {route}"))
    );
    div()
        .id(("response-model", index))
        .aria_label(details.clone())
        .test_support()
        .min_w_0()
        .truncate()
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(t.text_secondary)
        .tooltip(move |window, cx| Tooltip::new(details.clone()).build(window, cx))
        .child(format!("· {name}"))
}

/// The connection a reply came through and why its model was chosen, in the
/// row under the reply. A reply that has neither shows nothing here.
fn render_route_pill(
    model: &ResponseModel,
    index: usize,
    cx: &Context<Shell>,
) -> Option<impl IntoElement + use<>> {
    let t = design::tokens(cx);
    let label = match (model.provider.is_empty(), &model.route) {
        (true, None) => return None,
        (true, Some(route)) => route.clone(),
        (false, None) => model.provider.clone(),
        (false, Some(route)) => format!("{} · {route}", model.provider),
    };
    Some(
        h_flex()
            .id(("response-route", index))
            .role(Role::Note)
            .aria_label(format!("Answered through {label}"))
            .test_support()
            .max_w_full()
            .min_w_0()
            .gap(t.space.compact)
            .px(t.space.small)
            .py(t.space.hair)
            .sovra_surface(Surface::Subtle, cx)
            .rounded(t.radius.pill)
            .sovra_text(TextRole::Small, cx)
            .child(
                Icon::new(IconName::Cpu)
                    .xsmall()
                    .flex_shrink_0()
                    .text_color(cx.theme().link),
            )
            .child(div().min_w_0().truncate().child(label)),
    )
}

mod navigation;

#[cfg(test)]
mod long_chats;

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::component::{Root, Theme, ThemeMode};
    use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
    use gpui_kit::{ScrollDelta, TestAppContext, point, px, size};
    use sovra_core::Event;
    use sovra_core::models::{ChromeKey, UiLanguage, chrome};
    use sovra_runtime::Client;

    #[test]
    fn a_writer_named_after_what_it_does_is_named_once() {
        let signed = |name: &str, role: &str| {
            signature(&sovra_core::Speaker {
                member_id: String::new(),
                name: name.into(),
                icon: String::new(),
                role: role.into(),
            })
        };
        assert_eq!(signed("Priya", "Plans trips"), "Priya · Plans trips");
        assert_eq!(signed("Workflow", "Workflow"), "Workflow");
        assert_eq!(signed("Research", "research "), "Research");
        assert_eq!(signed("Priya", ""), "Priya");
    }

    #[gpui_kit::test]
    fn old_reviews_do_not_cover_the_next_report(cx: &mut TestAppContext) {
        use sovra_core::communications::{MessageDelivery, OutboundMessage};
        let (client, _commands, _events) = Client::loopback();
        cx.update(|cx| crate::init(client, cx));
        let mut shell = None;
        let window = cx.open_window(size(px(640.), px(420.)), |window, cx| {
            let view = cx.new(|cx| Shell::new(0, window, cx));
            shell = Some(view.clone());
            Root::new(view, window, cx)
        });
        let shell = shell.unwrap();
        cx.update_window(window.into(), |_, _, cx| {
            shell.update(cx, |shell, cx| {
                let state = &mut shell.state;
                state.connections.outbound_messages.push(OutboundMessage {
                    id: "old".into(),
                    session_id: state.session_id.clone(),
                    channel: sovra_core::connections::ChannelKind::WhatsApp,
                    sender: "Me".into(),
                    recipient: "123".into(),
                    recipient_label: "Test".into(),
                    text: "Earlier draft".into(),
                    delivery: MessageDelivery::Expired,
                    created_at: sovra_core::Timestamp(1),
                    expires_at: sovra_core::Timestamp(2),
                });
                let mut question = ChatMessage::user("ask", "Research", "Now");
                question.occurred_at = Some(sovra_core::Timestamp(3));
                state.messages = vec![
                    question,
                    ChatMessage::assistant("report", "Findings", "Now", vec![]),
                ];
                shell.chat.sync(state, cx);
                assert_eq!(shell.chat.rows.first(), Some(&Row::Outbound { index: 0 }));
                assert!(matches!(
                    shell.chat.rows.last(),
                    Some(Row::Message { message: 1, .. })
                ));
            });
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn empty_chat_welcomes_and_starters_only_fill_the_composer(cx: &mut TestAppContext) {
        let (client, commands, _events) = Client::loopback();
        cx.update(|cx| crate::init(client, cx));
        let mut shell = None;
        let window = cx.open_window(size(px(1100.), px(720.)), |window, cx| {
            let view = cx.new(|cx| Shell::new(0, window, cx));
            shell = Some(view.clone());
            Root::new(view, window, cx)
        });
        let shell = shell.unwrap();
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            assert!(window.find("chat-welcome").visible());
            assert!(window.find("chat-welcome-tip").visible());
            // The time zone is not known here, so the time of day is not guessed.
            assert!(
                window
                    .find("chat-welcome-title")
                    .label()
                    .unwrap()
                    .starts_with("Hello")
            );
            assert_eq!(
                window.find("chat-welcome-help-hint").label(),
                Some(chrome(
                    &UiLanguage::default(),
                    ChromeKey::ChatWelcomeHelpHint
                ))
            );
            window.click(("chat-starter", 1usize), cx);
            window.render_frame(cx);
            assert!(
                shell.read(cx).state.messages.is_empty(),
                "starters never send"
            );
            assert_ne!(window.find("composer-send-btn").disabled(), Some(true));
            window.click("composer-send-btn", cx);
            window.render_frame(cx);
            assert!(window.try_find("chat-welcome").is_none());
        })
        .unwrap();
        let expected_draft = chrome(&UiLanguage::default(), ChromeKey::ChatStarterEmailDraft);
        assert!(std::iter::from_fn(|| commands.try_recv().ok()).any(
            |command| matches!(command, sovra_core::Command::RunPrompt { prompt, .. } if prompt.starts_with(expected_draft.trim()))
        ));
    }

    #[gpui_kit::test]
    fn sending_in_a_restored_conversation_keeps_earlier_answers_visible(cx: &mut TestAppContext) {
        let (client, _commands, events) = Client::loopback();
        cx.update(|cx| crate::init(client, cx));
        let mut shell = None;
        let window = cx.open_window(size(px(1100.), px(720.)), |window, cx| {
            let view = cx.new(|cx| Shell::new(0, window, cx));
            shell = Some(view.clone());
            Root::new(view, window, cx)
        });
        let shell = shell.unwrap();
        let mut thread = sovra_core::ChatThread::new("restored", sovra_core::Timestamp(1));
        thread
            .messages
            .push(ChatMessage::user("msg-user-1", "Hi", "Earlier"));
        let mut reply = ChatMessage::assistant(
            "msg-assistant-2",
            "An earlier **answer** that must stay visible.",
            "Earlier",
            Vec::new(),
        );
        reply.thinking = "Earlier reasoning.".into();
        reply.thinking_ms = Some(5_000);
        thread.messages.push(reply);
        // Older builds could save two replies under one id.
        thread
            .messages
            .push(ChatMessage::user("msg-user-3", "And?", "Earlier"));
        thread.messages.push(ChatMessage::assistant(
            "msg-assistant-2",
            "A different second answer.",
            "Earlier",
            Vec::new(),
        ));
        events
            .send_blocking(Event::ChatHistoryLoaded {
                threads: vec![thread],
            })
            .unwrap();
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(16));
        cx.run_until_parked();
        cx.update_window(window.into(), |_, window, cx| {
            shell.update(cx, |shell, cx| shell.select_thread("restored", cx));
            window.render_frame(cx);
        })
        .unwrap();
        cx.run_until_parked();
        let before = cx
            .update_window(window.into(), |_, window, cx| {
                window.render_frame(cx);
                window
                    .find(("assistant-answer", 1usize))
                    .bounds()
                    .size
                    .height
            })
            .unwrap();
        assert!(before > px(10.), "restored answer renders: {before:?}");
        shell.read_with(cx, |shell, cx| {
            let text = |index: usize| shell.chat.rendered_answer(index, cx);
            assert!(text(1).contains("earlier answer"));
            assert!(text(3).contains("different second answer"));
        });
        cx.update_window(window.into(), |_, window, cx| {
            shell.update(cx, |shell, cx| shell.send_prompt_text("Again", window, cx));
            window.render_frame(cx);
        })
        .unwrap();
        events
            .send_blocking(Event::AgentThinkingChunk {
                session_id: "restored".into(),
                text: "New reasoning".into(),
                elapsed_ms: 300,
            })
            .unwrap();
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(16));
        cx.run_until_parked();
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            let after = window
                .find(("assistant-answer", 1usize))
                .bounds()
                .size
                .height;
            assert_eq!(after, before, "earlier answer collapsed after sending");
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn typing_does_not_rerender_the_conversation_but_new_output_does(cx: &mut TestAppContext) {
        let (client, _commands, events) = Client::loopback();
        cx.update(|cx| crate::init(client, cx));
        let mut shell = None;
        let window = cx.open_window(size(px(1100.), px(720.)), |window, cx| {
            let view = cx.new(|cx| Shell::new(0, window, cx));
            shell = Some(view.clone());
            Root::new(view, window, cx)
        });
        let shell = shell.unwrap();
        let session = shell.read_with(cx, |shell, _| shell.state.session_id.clone());
        let renders = |cx: &mut TestAppContext| {
            shell.read_with(cx, |shell, cx| shell.transcript.read(cx).renders)
        };
        cx.update_window(window.into(), |_, window, cx| {
            shell.update(cx, |shell, cx| shell.send_prompt_text("Hi", window, cx));
            window.render_frame(cx);
        })
        .unwrap();
        events
            .send_blocking(Event::AgentChunk {
                session_id: session.clone(),
                text: "Hello there.".into(),
            })
            .unwrap();
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(16));
        cx.run_until_parked();
        cx.update_window(window.into(), |_, window, cx| window.render_frame(cx))
            .unwrap();
        // `render_frame` forces a full refresh, which bypasses view caches; real
        // frames (`draw`) only redraw what was notified.
        cx.update_window(window.into(), |_, window, cx| {
            window.draw(cx).clear(cx);
        })
        .unwrap();
        let settled = renders(cx);
        cx.update_window(window.into(), |_, window, cx| {
            for draft in ["t", "ty", "typing a draft"] {
                let input = shell.read(cx).composer_input.clone();
                input.update(cx, |input, cx| input.set_value(draft, window, cx));
                window.draw(cx).clear(cx);
            }
        })
        .unwrap();
        assert_eq!(
            renders(cx),
            settled,
            "composer typing reused the cached conversation"
        );
        events
            .send_blocking(Event::AgentChunk {
                session_id: session,
                text: " More.".into(),
            })
            .unwrap();
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(16));
        cx.run_until_parked();
        cx.update_window(window.into(), |_, window, cx| window.render_frame(cx))
            .unwrap();
        assert!(
            renders(cx) > settled,
            "new output re-renders the conversation"
        );
    }

    #[gpui_kit::test]
    fn selection_spans_the_segments_of_a_long_reply(cx: &mut TestAppContext) {
        use gpui_kit::{Modifiers, MouseButton, base::TextSelection};

        let (client, _commands, events) = Client::loopback();
        cx.update(|cx| crate::init(client, cx));
        let mut shell = None;
        let (_, cx) = cx.add_window_view(|window, cx| {
            let view = cx.new(|cx| Shell::new(0, window, cx));
            shell = Some(view.clone());
            Root::new(view, window, cx)
        });
        let shell = shell.unwrap();
        let session = shell.read_with(cx, |shell, _| shell.state.session_id.clone());
        cx.update(|window, cx| {
            shell.update(cx, |shell, cx| shell.send_prompt_text("Hi", window, cx));
        });
        let filler = "words ".repeat(270);
        for event in [
            Event::AgentChunk {
                session_id: session.clone(),
                text: format!("Alphamarker {filler}\n\nOmegamarker closes the reply.\n"),
            },
            Event::AgentCompleted {
                session_id: session,
            },
        ] {
            events.send_blocking(event).unwrap();
        }
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(16));
        cx.run_until_parked();
        let draw = |cx: &mut gpui_kit::VisualTestContext| {
            cx.update(|window, cx| {
                let _ = window.draw(cx);
            });
        };
        draw(cx);
        let (from, to) = cx.update(|window, cx| {
            window.render_frame(cx);
            assert_eq!(shell.read(cx).chat.segment_count(1), 2);
            let first = window.find(("assistant-answer", 1usize)).bounds();
            let second = window.find(("assistant-segment", 100_001usize)).bounds();
            (
                first.origin + point(px(1.), px(8.)),
                second.bottom_right() - point(px(4.), px(8.)),
            )
        });
        cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::default());
        draw(cx);
        cx.simulate_mouse_move(to, Some(MouseButton::Left), Modifiers::default());
        draw(cx);
        cx.simulate_mouse_up(to, MouseButton::Left, Modifiers::default());
        draw(cx);
        let selected = cx.update(TextSelection::selected_text);
        assert!(selected.contains("Alphamarker"), "got: {selected:?}");
        assert!(selected.contains("Omegamarker"), "got: {selected:?}");
    }

    #[gpui_kit::test]
    fn pasted_user_markdown_reflows_inside_its_bubble(cx: &mut TestAppContext) {
        use sovra_core::models::InterfaceScale;

        struct Sample(Entity<Shell>, ChatMessage);

        impl Render for Sample {
            fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
                self.0.update(cx, |shell, cx| {
                    column(cx).child(render_user_message(shell, &self.1, 0, cx))
                })
            }
        }

        let (client, _commands, _events) = Client::loopback();
        cx.update(|cx| crate::init(client, cx));
        for (width, height, scale) in [(640., 420., 100), (2560., 1440., 100), (640., 420., 200)] {
            let window = cx.open_window(size(px(width), px(height)), |window, cx| {
                let shell = cx.new(|cx| Shell::new(0, window, cx));
                let note = format!(
                    "## 1. msg-user-3\n\n{}\n\n{}",
                    "project notes ".repeat(60),
                    "x".repeat(100)
                );
                let sample =
                    cx.new(|_| Sample(shell, ChatMessage::user("msg-user-1", note, "Now")));
                Root::new(sample, window, cx)
            });
            cx.run_until_parked();
            cx.update_window(window.into(), |_, window, cx| {
                design::set_interface_scale(InterfaceScale::from_percent(scale), cx);
                for mode in [ThemeMode::Dark, ThemeMode::Light] {
                    Theme::change(mode, Some(window), cx);
                    window.render_frame(cx);
                    let bubble = window.find(("user-bubble", 0usize)).bounds();
                    let body = window.find(("user-text-body", 0usize)).bounds();
                    assert!(
                        body.left() >= bubble.left() && body.right() <= bubble.right(),
                        "{body:?} inside {bubble:?} at {width} {scale}%"
                    );
                    // The drawing's bubble: at the far side, no wider than 560
                    // or than its pane, under its line and over its buttons.
                    let widest = design::tokens(cx)
                        .cockpit
                        .bubble_width
                        .to_pixels(window.rem_size());
                    let widest = if widest > px(width) {
                        px(width)
                    } else {
                        widest
                    };
                    assert!(
                        bubble.size.width <= widest + px(1.),
                        "{bubble:?} within {widest:?} at {width} {scale}%"
                    );
                    assert!(
                        bubble.left() >= px(0.) && bubble.right() <= px(width) + px(1.),
                        "{bubble:?} in the pane at {width} {scale}%"
                    );
                    let caption = window.find(("user-caption", 0usize));
                    assert_eq!(caption.label(), Some("You"));
                    let caption = caption.bounds();
                    assert!(
                        caption.bottom() <= bubble.top() + px(1.),
                        "{caption:?} over {bubble:?}"
                    );
                    assert!(
                        (caption.right() - bubble.right()).abs() <= px(1.),
                        "{caption:?} ends where {bubble:?} does"
                    );
                    let copy = window.find(("copy-user-message", 0usize)).bounds();
                    assert!(
                        copy.top() >= bubble.bottom() - px(1.)
                            && copy.right() <= px(width) + px(1.),
                        "{copy:?} under {bubble:?}"
                    );
                }
            })
            .unwrap();
        }
    }

    #[gpui_kit::test]
    fn drag_select_spans_a_user_bubble_and_the_assistant_reply(cx: &mut TestAppContext) {
        use gpui_kit::{Modifiers, MouseButton, base::TextSelection};

        let (client, _commands, events) = Client::loopback();
        cx.update(|cx| crate::init(client, cx));
        let mut shell = None;
        let (_, cx) = cx.add_window_view(|window, cx| {
            let view = cx.new(|cx| Shell::new(0, window, cx));
            shell = Some(view.clone());
            Root::new(view, window, cx)
        });
        let shell = shell.unwrap();
        let session = shell.read_with(cx, |shell, _| shell.state.session_id.clone());
        cx.update(|window, cx| {
            shell.update(cx, |shell, cx| {
                shell.send_prompt_text("WakeRyanPlease take this down", window, cx);
            });
        });
        for event in [
            Event::AgentChunk {
                session_id: session.clone(),
                text: "WakeAckMarker I heard you.\n".into(),
            },
            Event::AgentCompleted {
                session_id: session,
            },
        ] {
            events.send_blocking(event).unwrap();
        }
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(16));
        cx.run_until_parked();
        let draw = |cx: &mut gpui_kit::VisualTestContext| {
            cx.update(|window, cx| {
                let _ = window.draw(cx);
            });
        };
        draw(cx);
        let (from, to) = cx.update(|window, cx| {
            window.render_frame(cx);
            let user = window.find(("user-text", 0usize)).bounds();
            let assistant = window.find(("assistant-answer", 1usize)).bounds();
            (
                user.origin + point(px(1.), px(8.)),
                assistant.bottom_right() - point(px(4.), px(8.)),
            )
        });
        cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::default());
        draw(cx);
        cx.simulate_mouse_move(to, Some(MouseButton::Left), Modifiers::default());
        draw(cx);
        cx.simulate_mouse_up(to, MouseButton::Left, Modifiers::default());
        draw(cx);
        let selected = cx.update(TextSelection::selected_text);
        assert!(
            selected.contains("WakeRyanPlease"),
            "user text missing from selection: {selected:?}"
        );
        assert!(
            selected.contains("WakeAckMarker"),
            "assistant text missing from selection: {selected:?}"
        );
    }

    #[gpui_kit::test]
    fn code_heavy_replies_stream_in_mid_line_chunks_without_slicing_backwards(
        cx: &mut TestAppContext,
    ) {
        let (client, _commands, events) = Client::loopback();
        cx.update(|cx| crate::init(client, cx));
        let mut shell = None;
        let window = cx.open_window(size(px(1100.), px(720.)), |window, cx| {
            let view = cx.new(|cx| Shell::new(0, window, cx));
            shell = Some(view.clone());
            Root::new(view, window, cx)
        });
        let shell = shell.unwrap();
        let session = shell.read_with(cx, |shell, _| shell.state.session_id.clone());
        cx.update_window(window.into(), |_, window, cx| {
            shell.update(cx, |shell, cx| shell.send_prompt_text("Code", window, cx));
        })
        .unwrap();
        let block = "```rust\nfn step(input: &str) -> usize {\n    input.len()\n}\n```\n\nExplanation words. ";
        let reply = block.repeat(40);
        let bytes = reply.as_bytes();
        for chunk in bytes.chunks(7) {
            events
                .send_blocking(Event::AgentChunk {
                    session_id: session.clone(),
                    text: String::from_utf8(chunk.to_vec()).unwrap(),
                })
                .unwrap();
            // A frame between chunks, as in the app, so partial lines get rendered.
            cx.executor()
                .advance_clock(std::time::Duration::from_millis(16));
            cx.run_until_parked();
            cx.update_window(window.into(), |_, window, cx| {
                let _ = window.draw(cx);
            })
            .unwrap();
        }
        shell.read_with(cx, |shell, cx| {
            assert!(shell.chat.segment_count(1) > 1);
            let rendered = shell.chat.rendered_answer(1, cx);
            assert_eq!(rendered.matches("input.len()").count(), 40);
        });
    }

    /// Streams `chunks` as one reply, drawing a frame after each, and returns the
    /// text the transcript ended up showing.
    fn streamed_reply(chunks: &[&str], finish: bool, cx: &mut TestAppContext) -> String {
        let (client, _commands, events) = Client::loopback();
        cx.update(|cx| crate::init(client, cx));
        let mut shell = None;
        let window = cx.open_window(size(px(1100.), px(720.)), |window, cx| {
            let view = cx.new(|cx| Shell::new(0, window, cx));
            shell = Some(view.clone());
            Root::new(view, window, cx)
        });
        let shell = shell.unwrap();
        let session = shell.read_with(cx, |shell, _| shell.state.session_id.clone());
        cx.update_window(window.into(), |_, window, cx| {
            shell.update(cx, |shell, cx| shell.send_prompt_text("Recall", window, cx));
        })
        .unwrap();
        let frame = |cx: &mut TestAppContext| {
            cx.executor()
                .advance_clock(std::time::Duration::from_millis(16));
            cx.run_until_parked();
            cx.update_window(window.into(), |_, window, cx| {
                let _ = window.draw(cx);
            })
            .unwrap();
            cx.run_until_parked();
        };
        for chunk in chunks {
            events
                .send_blocking(Event::AgentChunk {
                    session_id: session.clone(),
                    text: (*chunk).to_owned(),
                })
                .unwrap();
            frame(cx);
        }
        if finish {
            events
                .send_blocking(Event::AgentCompleted {
                    session_id: session,
                })
                .unwrap();
            frame(cx);
        }
        shell.read_with(cx, |shell, cx| shell.chat.rendered_answer(1, cx))
    }

    #[gpui_kit::test]
    fn a_memory_reference_split_across_chunks_streams_without_panic_or_scramble(
        cx: &mut TestAppContext,
    ) {
        // The batch boundary falls inside `[memory:`; the next batch brings the rest
        // of the token and a newline that lands before the bytes already scanned.
        let shown = streamed_reply(
            &["As you said [memo", "ry:m1].\n\nNext paragraph here."],
            false,
            cx,
        );
        assert!(!shown.contains('['), "{shown:?}");
        assert!(shown.starts_with("As you said ."), "{shown:?}");
        assert!(
            shown.trim_end().ends_with("Next paragraph here."),
            "{shown:?}"
        );
    }

    #[gpui_kit::test]
    fn a_memory_reference_before_non_english_text_streams_cleanly(cx: &mut TestAppContext) {
        let shown = streamed_reply(
            &["Tu as dit [memory", ":m1] é\n\nÀ bientôt, très chère amie."],
            false,
            cx,
        );
        assert!(!shown.contains('['), "{shown:?}");
        assert!(
            shown.trim_end().ends_with("À bientôt, très chère amie."),
            "{shown:?}"
        );
    }

    #[gpui_kit::test]
    fn a_bracket_that_is_not_a_reference_is_shown_once_the_reply_ends(cx: &mut TestAppContext) {
        let shown = streamed_reply(&["See the list [", "a] and then ["], true, cx);
        assert_eq!(shown.trim_end(), "See the list [a] and then [");
    }

    #[gpui_kit::test]
    fn text_replaced_under_the_feeder_is_rendered_again_from_the_start(cx: &mut TestAppContext) {
        let (client, _commands, _events) = Client::loopback();
        cx.update(|cx| crate::init(client, cx));
        let mut shell = None;
        let _window = cx.open_window(size(px(1100.), px(720.)), |window, cx| {
            let view = cx.new(|cx| Shell::new(0, window, cx));
            shell = Some(view.clone());
            Root::new(view, window, cx)
        });
        let shell = shell.unwrap();
        // The exact sequence that sliced backwards: earlier bytes vanish and the new
        // text is longer than what was fed, with a newline before the old end.
        let mut text = SegmentedText::new();
        shell.update(cx, |_, cx| {
            assert!(text.feed("As you said [memo", 0, own_row, cx));
            assert!(text.feed("As you said .\n\nNext paragraph here.", 0, own_row, cx));
        });
        cx.run_until_parked();
        let rendered: String = shell.read_with(cx, |_, cx| {
            text.segments
                .iter()
                .map(|segment| segment.state.read(cx).rendered_text().as_str().to_owned())
                .collect()
        });
        assert!(!rendered.contains("[memo"), "{rendered:?}");
        assert!(
            rendered.trim_end().ends_with("Next paragraph here."),
            "{rendered:?}"
        );
    }

    #[gpui_kit::test]
    fn the_idle_welcome_hint_does_not_ask_for_every_display_frame(cx: &mut TestAppContext) {
        let (client, _commands, _events) = Client::loopback();
        cx.update(|cx| crate::init(client, cx));
        let window = cx.open_window(size(px(1100.), px(720.)), |window, cx| {
            let view = cx.new(|cx| Shell::new(0, window, cx));
            Root::new(view, window, cx)
        });
        cx.update_window(window.into(), |_, window, cx| {
            // Let first-frame work (measuring, focus) finish.
            for _ in 0..4 {
                window.render_frame(cx);
                window.simulate_next_frame(cx);
            }
            window.render_frame(cx);
            assert!(window.find("chat-welcome-help-hint").visible());
            // Every draw of the whole window redraws the shell, so the resting
            // screen must not ask for a new frame each time it is drawn. With no
            // time passing, the hint's throttled animation asks for none.
            let mut asked = 0;
            for _ in 0..10 {
                asked += window.simulate_next_frame(cx);
                let _ = window.draw(cx);
            }
            assert_eq!(
                asked, 0,
                "the idle chat asked for {asked} frames in 10 draws"
            );
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn thinking_changes_to_reconnecting_only_after_a_work_step(cx: &mut TestAppContext) {
        let (client, _commands, events) = Client::loopback();
        cx.update(|cx| crate::init(client, cx));
        let mut shell = None;
        let window = cx.open_window(size(px(1100.), px(720.)), |window, cx| {
            let view = cx.new(|cx| Shell::new(0, window, cx));
            shell = Some(view.clone());
            Root::new(view, window, cx)
        });
        let shell = shell.unwrap();
        let session = shell.read_with(cx, |shell, _| shell.state.session_id.clone());
        cx.update_window(window.into(), |_, window, cx| {
            shell.update(cx, |shell, cx| {
                shell.send_prompt_text("Check this", window, cx);
            });
        })
        .unwrap();
        let retry = || Event::AgentReconnecting {
            session_id: session.clone(),
        };
        let step = Event::AgUi {
            session_id: session.clone(),
            event: sovra_core::AgUiEvent::ActivitySnapshot {
                message_id: "work".into(),
                activity: sovra_core::LiveActivity::Work(sovra_core::work::WorkActivity {
                    status: "Checked the file".into(),
                    ..Default::default()
                }),
            },
        };
        let answer = Event::AgentChunk {
            session_id: session.clone(),
            text: "All good.".into(),
        };
        for (event, expected) in [
            (retry(), Some("Sovra is thinking…")),
            (retry(), Some("No answer yet. Trying again…")),
            (retry(), Some("No answer yet. Trying again…")),
            (step, None),
            (retry(), Some("Reconnecting…")),
            (answer, Some("Sovra is writing")),
            (
                Event::AgentCompleted {
                    session_id: session,
                },
                None,
            ),
        ] {
            events.send_blocking(event).unwrap();
            cx.executor()
                .advance_clock(std::time::Duration::from_millis(16));
            cx.run_until_parked();
            cx.update_window(window.into(), |_, window, cx| {
                window.render_frame(cx);
                if let Some(label) = expected {
                    let status = window.find("chat-response-status");
                    assert!(status.visible());
                    assert_eq!(status.label(), Some(label));
                } else {
                    assert!(window.try_find("chat-response-status").is_none());
                }
            })
            .unwrap();
        }
    }

    #[gpui_kit::test]
    fn long_reasoning_is_segmented_like_answers(cx: &mut TestAppContext) {
        let (client, _commands, events) = Client::loopback();
        cx.update(|cx| crate::init(client, cx));
        let mut shell = None;
        let window = cx.open_window(size(px(1100.), px(720.)), |window, cx| {
            let view = cx.new(|cx| Shell::new(0, window, cx));
            shell = Some(view.clone());
            Root::new(view, window, cx)
        });
        let shell = shell.unwrap();
        let session = shell.read_with(cx, |shell, _| shell.state.session_id.clone());
        cx.update_window(window.into(), |_, window, cx| {
            shell.update(cx, |shell, cx| shell.send_prompt_text("Why?", window, cx));
        })
        .unwrap();
        let reasoning = format!("{}\n\n", "considering options ".repeat(30)).repeat(12);
        events
            .send_blocking(Event::AgentThinkingChunk {
                session_id: session,
                text: reasoning.clone(),
                elapsed_ms: 900,
            })
            .unwrap();
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(16));
        cx.run_until_parked();
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            assert!(window.find(("thinking-body", 1usize)).visible());
            let chat = &shell.read(cx).chat;
            let thinking = chat.markdown[&1].thinking.as_ref().unwrap();
            assert!(thinking.text.segments.len() > 1);
            let fed: usize = thinking
                .text
                .segments
                .iter()
                .map(|part| part.fed - part.start)
                .sum();
            assert_eq!(
                fed,
                reasoning.len(),
                "every reasoning byte is rendered once"
            );
        })
        .unwrap();
    }

    #[test]
    fn elapsed_label_matches_sovrasrx_format() {
        assert_eq!(elapsed_label(0), "0s");
        assert_eq!(elapsed_label(42_900), "42s");
        assert_eq!(elapsed_label(180_000), "3m");
        assert_eq!(elapsed_label(192_000), "3m 12s");
    }

    #[gpui_kit::test]
    fn reasoning_streams_open_then_folds_when_the_answer_starts(cx: &mut TestAppContext) {
        let (client, _commands, events) = Client::loopback();
        cx.update(|cx| crate::init(client, cx));
        let mut shell = None;
        let window = cx.open_window(size(px(1100.), px(720.)), |window, cx| {
            let view = cx.new(|cx| Shell::new(0, window, cx));
            shell = Some(view.clone());
            Root::new(view, window, cx)
        });
        let shell = shell.unwrap();
        let session = shell.read_with(cx, |shell, _| shell.state.session_id.clone());
        cx.update_window(window.into(), |_, window, cx| {
            shell.update(cx, |shell, cx| shell.send_prompt_text("Why?", window, cx));
            window.render_frame(cx);
            assert!(
                window.find("chat-response-status").visible(),
                "a waiting pill shows before any output"
            );
        })
        .unwrap();
        events
            .send_blocking(Event::AgentThinkingChunk {
                session_id: session.clone(),
                text: "Weighing **two** options.".into(),
                elapsed_ms: 2_400,
            })
            .unwrap();
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(16));
        cx.run_until_parked();
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            assert!(window.find(("thinking-body", 1usize)).visible());
        })
        .unwrap();
        for event in [
            Event::AgentChunk {
                session_id: session.clone(),
                text: "Option one.".into(),
            },
            Event::AgentCompleted {
                session_id: session,
            },
        ] {
            events.send_blocking(event).unwrap();
        }
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(16));
        cx.run_until_parked();
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            assert!(
                window.try_find(("thinking-body", 1usize)).is_none(),
                "reasoning folds once the answer arrives"
            );
            assert_eq!(
                window.find(("thinking-toggle", 1usize)).label(),
                Some("Show reasoning")
            );
            window.click(("thinking-toggle", 1usize), cx);
            window.render_frame(cx);
            assert!(window.find(("thinking-body", 1usize)).visible());
            let message = &shell.read(cx).state.messages[1];
            assert_eq!(message.thinking, "Weighing **two** options.");
            assert_eq!(message.thinking_ms, Some(2_400));
            assert!(window.try_find("chat-response-status").is_none());
        })
        .unwrap();
    }

    /// The drawing's frame: the message box is at most 860 wide and centred, one
    /// glass pill that is 52 high with one line, and the chip that says who
    /// answers stands in it while there is room and above it otherwise.
    #[gpui_kit::test]
    fn the_message_box_is_the_pill_of_the_drawing(cx: &mut TestAppContext) {
        use sovra_core::models::InterfaceScale;

        for mode in [ThemeMode::Dark, ThemeMode::Light] {
            for (width, height, scale) in
                [(640., 420., 100), (2560., 1440., 100), (640., 420., 200)]
            {
                let (client, _commands, _events) = Client::loopback();
                cx.update(|cx| {
                    crate::init(client, cx);
                    Theme::change(mode, None, cx);
                    design::set_interface_scale(InterfaceScale::from_percent(scale), cx);
                });
                let mut shell = None;
                let window = cx.open_window(size(px(width), px(height)), |window, cx| {
                    let view = cx.new(|cx| Shell::new(0, window, cx));
                    shell = Some(view.clone());
                    Root::new(view, window, cx)
                });
                let shell = shell.unwrap();
                cx.run_until_parked();
                cx.update_window(window.into(), |_, window, cx| {
                    // The column is measured on the first frame, and the chip
                    // takes its place on the next.
                    for _ in 0..4 {
                        window.render_frame(cx);
                    }
                    let at = format!("{width}x{height} at {scale}%");
                    let t = design::tokens(cx);
                    let rem = window.rem_size();
                    let main = window.find("sovra-chat-main").bounds();
                    let bar = window.find("sovra-composer-bar").bounds();
                    let send = window.find("composer-send-btn").bounds();
                    assert!(
                        bar.size.width <= t.cockpit.column_width.to_pixels(rem) + px(1.),
                        "{at}: {bar:?} is at most the frame"
                    );
                    assert!(
                        bar.left() >= main.left() && bar.right() <= main.right(),
                        "{at}: {bar:?} in {main:?}"
                    );
                    assert!(
                        ((bar.left() - main.left()) - (main.right() - bar.right())).abs() <= px(2.),
                        "{at}: {bar:?} is centred in {main:?}"
                    );
                    assert!(
                        send.left() >= bar.left()
                            && send.right() <= bar.right()
                            && send.top() >= bar.top()
                            && send.bottom() <= bar.bottom(),
                        "{at}: {send:?} in {bar:?}"
                    );
                    let chip = window.find("chat-model-chip").bounds();
                    let inside = chip.top() >= bar.top() && chip.bottom() <= bar.bottom();
                    let above = chip.bottom() <= bar.top() + px(1.);
                    assert!(
                        chip.left() >= main.left() && chip.right() <= main.right(),
                        "{at}: {chip:?} in {main:?}"
                    );
                    if width > 2000. {
                        assert!(inside, "{at}: the chip is in the box: {chip:?} {bar:?}");
                        assert!(
                            chip.left() >= bar.left() && chip.right() <= send.left(),
                            "{at}: {chip:?} before the words in {bar:?}"
                        );
                        let one_line = t.cockpit.box_min_height.to_pixels(rem);
                        assert!(
                            (bar.size.height - one_line).abs() <= px(1.),
                            "{at}: {bar:?} is {one_line:?} high with one line"
                        );
                    } else if scale == 200 {
                        assert!(above, "{at}: the chip is above the box: {chip:?} {bar:?}");
                    } else {
                        assert!(inside || above, "{at}: {chip:?} in or above {bar:?}");
                    }

                    // The box grows with what is written, and the arrow stays
                    // on its last line, on screen.
                    let before = bar.size.height;
                    shell.update(cx, |shell, cx| {
                        shell.fill_composer_draft("one\ntwo\nthree\nfour\nfive", window, cx);
                    });
                    for _ in 0..4 {
                        window.render_frame(cx);
                    }
                    let bar = window.find("sovra-composer-bar").bounds();
                    let send = window.find("composer-send-btn").bounds();
                    assert!(
                        bar.size.height > before,
                        "{at}: {bar:?} grew from {before:?}"
                    );
                    assert!(
                        send.bottom() <= bar.bottom()
                            && bar.bottom() - send.bottom() <= t.space.medium.to_pixels(rem),
                        "{at}: {send:?} on the last line of {bar:?}"
                    );
                    assert!(
                        send.top() >= px(0.)
                            && send.bottom() <= px(height)
                            && send.right() <= px(width),
                        "{at}: {send:?} on screen"
                    );
                    window.remove_window();
                })
                .unwrap();
            }
        }
    }

    #[gpui_kit::test]
    fn response_model_pill_fits_both_themes_and_preserves_copy(cx: &mut TestAppContext) {
        let (client, _commands, events) = Client::loopback();
        cx.update(|cx| crate::init(client, cx));
        let mut shell = None;
        let window = cx.open_window(size(px(640.), px(420.)), |window, cx| {
            let view = cx.new(|cx| Shell::new(0, window, cx));
            shell = Some(view.clone());
            Root::new(view, window, cx)
        });
        let shell = shell.unwrap();
        let session = shell.read_with(cx, |shell, _| shell.state.session_id.clone());
        cx.update_window(window.into(), |_, window, cx| {
            shell.update(cx, |shell, cx| shell.send_prompt_text("Hi", window, cx));
        })
        .unwrap();
        let model = ResponseModel {
            route: None,
            model_id: "organization/model-version-2026".into(),
            name: "A model with a deliberately long catalog display name".into(),
            provider: "My OpenRouter connection".into(),
        };
        for event in [
            Event::AgentResponseStarted {
                session_id: session.clone(),
                model: model.clone(),
            },
            Event::AgentChunk {
                session_id: session.clone(),
                text: "**Hello** from this model.".into(),
            },
            Event::AgentCompleted {
                session_id: session,
            },
        ] {
            events.send_blocking(event).unwrap();
        }
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(16));
        cx.run_until_parked();
        cx.update_window(window.into(), |_, window, cx| {
            for mode in [ThemeMode::Dark, ThemeMode::Light] {
                Theme::change(mode, Some(window), cx);
                window.render_frame(cx);
                let pill = window.find(("response-model", 1usize));
                assert!(pill.visible());
                assert!(pill.label().unwrap().contains(&model.model_id));
                assert!(pill.label().unwrap().contains(&model.provider));
                let bounds = pill.bounds();
                let chat = window.find("chat-scroll-area").bounds();
                assert!(bounds.left() >= chat.left());
                assert!(bounds.right() <= chat.right());
                // The model is named in the line over the reply, which stays
                // on one line inside the chat; the mark stands beside the words.
                let caption = window.find(("reply-caption", 1usize));
                assert!(caption.label().unwrap().starts_with("Sovra · "));
                let caption = caption.bounds();
                assert!(
                    bounds.left() >= caption.left() && bounds.right() <= caption.right() + px(1.),
                    "{bounds:?} in {caption:?}"
                );
                assert!(caption.right() <= chat.right(), "{caption:?} in {chat:?}");
                let answer = window.find(("assistant-answer", 1usize)).bounds();
                assert!(
                    caption.bottom() <= answer.top() + px(1.),
                    "{caption:?} over {answer:?}"
                );
                let mark = window.find("assistant-avatar").bounds();
                assert!(
                    mark.right() <= answer.left() && mark.top() >= caption.top(),
                    "{mark:?} beside {answer:?}, under the line of {caption:?}"
                );
                // The connection stays in sight under the reply.
                let route = window.find(("response-route", 1usize));
                assert!(route.label().unwrap().contains(&model.provider));
                window.click(("copy-message", 1usize), cx);
                assert_eq!(
                    cx.read_from_clipboard().unwrap().text().unwrap(),
                    "**Hello** from this model."
                );
            }
            assert_eq!(
                shell.read(cx).state.messages[1].model.as_ref(),
                Some(&model)
            );
        })
        .unwrap();
    }

    /// The chat ends right beside Sovra's sign, and cuts off what is beyond its edge.
    #[gpui_kit::test]
    fn the_ring_round_the_sign_that_thinks_is_whole(cx: &mut TestAppContext) {
        for width in [640., 1500.] {
            let (client, _commands, _events) = Client::loopback();
            cx.update(|cx| crate::init(client, cx));
            let mut shell = None;
            let window = cx.open_window(size(px(width), px(700.)), |window, cx| {
                let view = cx.new(|cx| Shell::new(0, window, cx));
                shell = Some(view.clone());
                Root::new(view, window, cx)
            });
            let shell = shell.unwrap();
            cx.update_window(window.into(), |_, window, cx| {
                shell.update(cx, |shell, cx| {
                    shell.send_prompt_text("What is due today?", window, cx);
                });
                window.render_frame(cx);
                let ring = window.find("assistant-ring").bounds();
                let chat = window.find("chat-scroll-area").bounds();
                assert!(
                    ring.left() >= chat.left() && ring.right() <= chat.right(),
                    "{ring:?} in {chat:?}"
                );
            })
            .unwrap();
        }
    }

    /// Opening a chat asks for its end before the list is laid out, and the first line of
    /// one that fits whole was faded as if there were more above it.
    #[gpui_kit::test]
    fn a_chat_that_fits_whole_is_faded_at_neither_end(cx: &mut TestAppContext) {
        let (client, _commands, events) = Client::loopback();
        cx.update(|cx| crate::init(client, cx));
        let mut shell = None;
        let window = cx.open_window(size(px(1100.), px(720.)), |window, cx| {
            let view = cx.new(|cx| Shell::new(0, window, cx));
            shell = Some(view.clone());
            Root::new(view, window, cx)
        });
        let shell = shell.unwrap();
        let session = shell.read_with(cx, |shell, _| shell.state.session_id.clone());
        cx.update_window(window.into(), |_, window, cx| {
            shell.update(cx, |shell, cx| shell.send_prompt_text("Hello", window, cx));
        })
        .unwrap();
        for event in [
            Event::AgentChunk {
                session_id: session.clone(),
                text: "Hello to you.".into(),
            },
            Event::AgentCompleted {
                session_id: session,
            },
        ] {
            events.send_blocking(event).unwrap();
        }
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(16));
        cx.run_until_parked();
        cx.update_window(window.into(), |_, window, cx| {
            shell.update(cx, |shell, cx| {
                shell.chat.follow_latest();
                shell.refresh(cx);
            });
            window.render_frame(cx);
            let list = &shell.read(cx).chat.list;
            assert!(list.item_count() > 0);
            assert!(!design::Scrolls::goes_on(list, ScrollEnd::Top));
            assert!(!design::Scrolls::goes_on(list, ScrollEnd::Bottom));
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn streamed_markdown_follows_tail_without_stealing_the_reading_position(
        cx: &mut TestAppContext,
    ) {
        let (client, _commands, events) = Client::loopback();
        cx.update(|cx| crate::init(client, cx));
        let mut shell = None;
        let window = cx.open_window(size(px(640.), px(420.)), |window, cx| {
            let view = cx.new(|cx| Shell::new(0, window, cx));
            shell = Some(view.clone());
            Root::new(view, window, cx)
        });
        let shell = shell.unwrap();
        let session = shell.read_with(cx, |shell, _| shell.state.session_id.clone());
        cx.update_window(window.into(), |_, window, cx| {
            shell.update(cx, |shell, cx| {
                shell.send_prompt_text("Explain Markdown", window, cx);
            });
            window.render_frame(cx);
            assert!(window.find("chat-history-rail-collapsed").visible());
            window.click("chat-history-expand-btn", cx);
            window.render_frame(cx);
            // The compact drawer scrolls navigation and history together.
            // Conversations remain reachable below the page links.
            for _ in 0..40 {
                if window.find("chat-history-rail").visible() {
                    break;
                }
                window.scroll(
                    "sidebar-nav-scroll",
                    ScrollDelta::Pixels(point(px(0.), px(-40.))),
                    cx,
                );
                window.render_frame(cx);
            }
            assert!(window.find("chat-history-rail").visible());
            window.scroll(
                "sidebar-nav-scroll",
                ScrollDelta::Pixels(point(px(0.), px(10000.))),
                cx,
            );
            window.render_frame(cx);
            window.click("chat-history-collapse-btn", cx);
            window.render_frame(cx);
            assert!(window.try_find("chat-history-rail").is_none());
        })
        .unwrap();
        let markdown = "# Heading\n\n**Bold** and [link](https://example.com).\n\n- One\n- Two\n\n```rust\nlet answer = 42;\n```\n\n| Name | Value |\n| --- | --- |\n| Answer | 42 |\n\n";
        events
            .send_blocking(Event::AgentChunk {
                session_id: session.clone(),
                text: markdown.repeat(12),
            })
            .unwrap();
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(16));
        cx.run_until_parked();
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
        })
        .unwrap();
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(16));
        cx.run_until_parked();
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            let view = shell.read(cx);
            assert!(view.chat.list.is_following_tail());
            let last = view.state.messages.len() - 1;
            assert!(
                view.chat.segment_count(last) >= 2,
                "a long reply renders as several virtualized rows"
            );
            let rendered = view.chat.rendered_answer(last, cx);
            assert!(rendered.as_str().contains("Heading"));
            assert!(rendered.as_str().contains("Bold"));
            assert!(rendered.as_str().contains("let answer = 42;"));
            assert!(!rendered.as_str().contains("**Bold**"));
            assert!(!rendered.as_str().contains("```"));
            assert!(!rendered.as_str().contains("https://example.com"));
            assert!(window.find("chat-composer-input").bounds().size.width >= px(160.));
            assert!(window.find("composer-send-btn").bounds().right() <= px(640.));
            assert!(window.find("chat-response-status").visible());
            window.scroll(
                "chat-scroll-area",
                ScrollDelta::Pixels(point(px(0.), px(400.))),
                cx,
            );
            window.render_frame(cx);
            let list = &shell.read(cx).chat.list;
            assert!(!list.is_following_tail());
            assert!(window.find("chat-jump-latest").visible());
            // In the middle it goes on at both ends, and fades out there.
            assert!(design::Scrolls::goes_on(list, ScrollEnd::Top));
            assert!(design::Scrolls::goes_on(list, ScrollEnd::Bottom));
        })
        .unwrap();
        let position = shell.read_with(cx, |shell, _| shell.chat.list.logical_scroll_top());
        events
            .send_blocking(Event::AgentChunk {
                session_id: session.clone(),
                text: "\n\nLatest text".repeat(20),
            })
            .unwrap();
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(16));
        cx.run_until_parked();
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
        })
        .unwrap();
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(16));
        cx.run_until_parked();
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            let after = shell.read(cx).chat.list.logical_scroll_top();
            assert_eq!(after.item_ix, position.item_ix);
            assert_eq!(after.offset_in_item, position.offset_in_item);
            window.click("chat-jump-latest", cx);
            window.render_frame(cx);
            assert!(shell.read(cx).chat.list.is_following_tail());
            assert!(window.find("chat-response-status").visible());
            Theme::change(ThemeMode::Light, Some(window), cx);
            window.render_frame(cx);
            assert!(window.find("sovra-composer-container").visible());
        })
        .unwrap();
        events
            .send_blocking(Event::AgentCompleted {
                session_id: session,
            })
            .unwrap();
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(16));
        cx.run_until_parked();
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            assert!(window.try_find("chat-response-status").is_none());
            assert!(shell.read(cx).chat.list.is_following_tail());
            window.click(("copy-message", 1usize), cx);
            assert_eq!(
                cx.read_from_clipboard().unwrap().text().unwrap(),
                shell.read(cx).state.messages[1].text
            );
        })
        .unwrap();
    }

    fn message_indexes(rows: &[Row]) -> Vec<usize> {
        rows.iter()
            .filter_map(|row| match row {
                Row::Message { message, .. } => Some(*message),
                _ => None,
            })
            .collect()
    }

    fn frame_text(window: &Window) -> String {
        let mut text = window.debug_a11y_tree_json().unwrap_or_default();
        for element in window.elements() {
            for part in [
                element.label(),
                element.value(),
                element.description(),
                element.placeholder(),
            ]
            .into_iter()
            .flatten()
            {
                text.push('\n');
                text.push_str(part);
            }
        }
        text
    }

    #[test]
    fn align_loaded_rows_finds_prepended_and_appended_runs() {
        let msg = |message| Row::Message {
            message,
            segment: 0,
        };
        assert_eq!(align_loaded_rows(&[], &[msg(0)]), (0, 0));
        assert_eq!(
            align_loaded_rows(&[msg(2), msg(3)], &[msg(0), msg(1), msg(2), msg(3)]),
            (2, 2)
        );
        assert_eq!(
            align_loaded_rows(&[msg(0), msg(1)], &[msg(0), msg(1), msg(2)]),
            (0, 2)
        );
        assert_eq!(
            align_loaded_rows(
                &[msg(2), msg(3), Row::Waiting],
                &[msg(0), msg(1), msg(2), msg(3), msg(4)]
            ),
            (2, 2)
        );
        assert_eq!(
            align_loaded_rows(&[msg(10), msg(11)], &[msg(0), msg(1)]),
            (0, 0)
        );
    }

    #[gpui_kit::test]
    fn restored_conversation_loads_earlier_messages_in_windows(cx: &mut TestAppContext) {
        let (client, _commands, events) = Client::loopback();
        cx.update(|cx| crate::init(client, cx));
        let mut shell = None;
        let window = cx.open_window(size(px(900.), px(700.)), |window, cx| {
            let view = cx.new(|cx| Shell::new(0, window, cx));
            shell = Some(view.clone());
            Root::new(view, window, cx)
        });
        let shell = shell.unwrap();
        let session = shell.read_with(cx, |shell, _| shell.state.session_id.clone());
        let mut thread = sovra_core::ChatThread::new(session, sovra_core::Timestamp(1));
        for i in 0..40 {
            // A few hundred characters so one page overflows a 700px pane, without
            // blank lines that would split a reply into several rows.
            let text = format!("alpha-{i} {}", "word ".repeat(80));
            thread.messages.push(if i % 2 == 0 {
                ChatMessage::user(format!("u{i}"), text, "")
            } else {
                ChatMessage::assistant(format!("a{i}"), text, "", Vec::new())
            });
        }
        let mut other = sovra_core::ChatThread::new("other-chat", sovra_core::Timestamp(2));
        other
            .messages
            .push(ChatMessage::user("other", "beta-only", ""));
        events
            .send_blocking(Event::ChatHistoryLoaded {
                threads: vec![thread, other],
            })
            .unwrap();
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(16));
        cx.run_until_parked();
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            let view = shell.read(cx);
            assert_eq!(view.state.messages.len(), 40);
            assert_eq!(view.chat.loaded_from, 40 - 16);
            let indexes = message_indexes(&view.chat.rows);
            assert!(indexes.contains(&24) && indexes.contains(&39));
            assert!(!indexes.contains(&0) && !indexes.contains(&23));
            assert!(view.chat.markdown.contains_key(&39));
            assert!(view.chat.markdown.contains_key(&25));
            assert!(!view.chat.markdown.contains_key(&1));
            assert!(!frame_text(window).contains("beta-only"));
        })
        .unwrap();
        cx.update_window(window.into(), |_, window, cx| {
            for _ in 0..30 {
                if shell.read(cx).chat.loaded_from == 0 {
                    break;
                }
                window.scroll(
                    "chat-scroll-area",
                    ScrollDelta::Pixels(point(px(0.), px(4_000.))),
                    cx,
                );
                window.render_frame(cx);
            }
            let view = shell.read(cx);
            let top = view.chat.list.logical_scroll_top();
            assert_eq!(
                view.chat.loaded_from,
                0,
                "scrolling up reaches the first message (scroll item {} offset {:?}, following {})",
                top.item_ix,
                top.offset_in_item,
                view.chat.list.is_following_tail()
            );
            let indexes = message_indexes(&view.chat.rows);
            assert!(
                indexes.windows(2).all(|pair| pair[0] <= pair[1]),
                "message order broke: {indexes:?}"
            );
            let mut once = indexes.clone();
            once.dedup();
            assert_eq!(once, (0..40).collect::<Vec<_>>(), "{indexes:?}");
            assert!(indexes.contains(&0) && indexes.contains(&39));
            assert!(!frame_text(window).contains("beta-only"));
            shell.update(cx, |shell, cx| {
                shell.send_prompt_text("alpha-tail", window, cx);
            });
            window.render_frame(cx);
            let view = shell.read(cx);
            assert_eq!(view.chat.loaded_from, 0);
            assert!(message_indexes(&view.chat.rows).contains(&0));
        })
        .unwrap();
    }

    fn seed_long_thread(
        cx: &mut TestAppContext,
        count: usize,
        words_per_msg: usize,
    ) -> (gpui_kit::WindowHandle<Root>, Entity<Shell>) {
        let (client, _commands, events) = Client::loopback();
        cx.update(|cx| crate::init(client, cx));
        let mut shell = None;
        let window = cx.open_window(size(px(900.), px(700.)), |window, cx| {
            let view = cx.new(|cx| Shell::new(0, window, cx));
            shell = Some(view.clone());
            Root::new(view, window, cx)
        });
        let shell = shell.unwrap();
        let session = shell.read_with(cx, |shell, _| shell.state.session_id.clone());
        let mut thread = sovra_core::ChatThread::new(session, sovra_core::Timestamp(1));
        for i in 0..count {
            let text = format!("msg-marker-{i} {}", "word ".repeat(words_per_msg));
            thread.messages.push(if i % 2 == 0 {
                ChatMessage::user(format!("u{i}"), text, "")
            } else {
                ChatMessage::assistant(format!("a{i}"), text, "", Vec::new())
            });
        }
        events
            .send_blocking(Event::ChatHistoryLoaded {
                threads: vec![thread],
            })
            .unwrap();
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(16));
        cx.run_until_parked();
        (window, shell)
    }

    #[gpui_kit::test]
    fn jump_to_top_loads_all_earlier_messages_and_returns_to_first_message(
        cx: &mut TestAppContext,
    ) {
        let (window, shell) = seed_long_thread(cx, 40, 80);
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            assert!(window.find("chat-nav-pill").visible());
            assert_eq!(shell.read(cx).chat.loaded_from, 40 - MESSAGE_WINDOW);
            assert!(window.try_find("chat-jump-latest").is_none());

            window.click("chat-jump-top", cx);
            window.render_frame(cx);
            let view = shell.read(cx);
            assert_eq!(view.chat.loaded_from, 0);
            assert_eq!(view.chat.list.logical_scroll_top().item_ix, 0);
            assert_eq!(view.chat.list.logical_scroll_top().offset_in_item, px(0.));
            assert!(!view.chat.list.is_following_tail());
            assert!(window.find("chat-jump-latest").visible());
            assert_eq!(window.find("chat-jump-top").disabled(), Some(true));
            assert_eq!(window.find("chat-prev-message").disabled(), Some(true));
            assert_eq!(
                window.find("chat-nav-position").label(),
                Some("Message 1 of 40")
            );
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn prev_and_next_message_buttons_step_through_turns_and_segments(cx: &mut TestAppContext) {
        let (client, _commands, events) = Client::loopback();
        cx.update(|cx| crate::init(client, cx));
        let mut shell = None;
        let window = cx.open_window(size(px(900.), px(480.)), |window, cx| {
            let view = cx.new(|cx| Shell::new(0, window, cx));
            shell = Some(view.clone());
            Root::new(view, window, cx)
        });
        let shell = shell.unwrap();
        let session = shell.read_with(cx, |shell, _| shell.state.session_id.clone());
        let mut thread = sovra_core::ChatThread::new(session, sovra_core::Timestamp(1));
        thread.messages.push(ChatMessage::user(
            "u0",
            format!("First question {}", "alpha ".repeat(80)),
            "",
        ));
        let seg_text = format!(
            "First part {}\n\nSecond part {}",
            "beta ".repeat(350),
            "gamma ".repeat(260)
        );
        thread
            .messages
            .push(ChatMessage::assistant("a1", seg_text, "", Vec::new()));
        thread.messages.push(ChatMessage::user(
            "u2",
            format!("Follow-up {}", "delta ".repeat(320)),
            "",
        ));
        events
            .send_blocking(Event::ChatHistoryLoaded {
                threads: vec![thread],
            })
            .unwrap();
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(16));
        cx.run_until_parked();

        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            assert!(window.find("chat-nav-pill").visible());
            assert!(shell.read(cx).chat.segment_count(1) >= 2);

            window.click("chat-jump-top", cx);
            window.render_frame(cx);
            let msg_at = |shell: &Shell| match shell
                .chat
                .rows
                .get(shell.chat.list.logical_scroll_top().item_ix)
            {
                Some(Row::Message { message, segment }) => Some((*message, *segment)),
                _ => None,
            };
            assert_eq!(msg_at(shell.read(cx)), Some((0, 0)));

            // Next steps from message 0 to segment 0 of message 1.
            window.click("chat-next-message", cx);
            window.render_frame(cx);
            assert_eq!(msg_at(shell.read(cx)), Some((1, 0)));

            // Next skips remaining segments of message 1 straight to message 2.
            window.click("chat-next-message", cx);
            window.render_frame(cx);
            assert_eq!(msg_at(shell.read(cx)), Some((2, 0)));

            // Prev returns to segment 0 of message 1, then message 0.
            window.click("chat-prev-message", cx);
            window.render_frame(cx);
            assert_eq!(msg_at(shell.read(cx)), Some((1, 0)));

            window.click("chat-prev-message", cx);
            window.render_frame(cx);
            assert_eq!(msg_at(shell.read(cx)), Some((0, 0)));
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn chat_keyboard_shortcuts_navigate_without_breaking_composer_typing(cx: &mut TestAppContext) {
        let (client, _commands, events) = Client::loopback();
        cx.update(|cx| crate::init(client, cx));
        let mut shell = None;
        let (_, cx) = cx.add_window_view(|window, cx| {
            let view = cx.new(|cx| Shell::new(0, window, cx));
            shell = Some(view.clone());
            Root::new(view, window, cx)
        });
        let shell = shell.unwrap();
        let session = shell.read_with(cx, |shell, _| shell.state.session_id.clone());
        let mut thread = sovra_core::ChatThread::new(session, sovra_core::Timestamp(1));
        for i in 0..24 {
            let text = format!("key-msg-{i} {}", "word ".repeat(80));
            thread.messages.push(if i % 2 == 0 {
                ChatMessage::user(format!("ku{i}"), text, "")
            } else {
                ChatMessage::assistant(format!("ka{i}"), text, "", Vec::new())
            });
        }
        events
            .send_blocking(Event::ChatHistoryLoaded {
                threads: vec![thread],
            })
            .unwrap();
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(16));
        cx.run_until_parked();
        cx.update(|window, cx| {
            let input = shell.read(cx).composer_input.clone();
            input.update(cx, |input, cx| input.focus(window, cx));
            window.render_frame(cx);
        });
        // Regular typing in the focused composer still appends text.
        cx.simulate_keystrokes("h e l l o");
        cx.update(|window, cx| {
            window.render_frame(cx);
            assert_eq!(shell.read(cx).composer_input.read(cx).value(), "hello");
        });
        // Alt+Home jumps to top even while composer is focused.
        cx.simulate_keystrokes("alt-home");
        cx.update(|window, cx| {
            window.render_frame(cx);
            let view = shell.read(cx);
            assert_eq!(view.chat.loaded_from, 0);
            assert_eq!(view.chat.list.logical_scroll_top().item_ix, 0);
            assert!(!view.chat.list.is_following_tail());
        });
        // Alt+Down steps to the next message.
        cx.simulate_keystrokes("alt-down");
        cx.update(|window, cx| {
            window.render_frame(cx);
            let row = shell
                .read(cx)
                .chat
                .rows
                .get(shell.read(cx).chat.list.logical_scroll_top().item_ix)
                .copied();
            assert_eq!(
                row,
                Some(Row::Message {
                    message: 1,
                    segment: 0
                })
            );
        });
        // Alt+End returns to following the latest message.
        cx.simulate_keystrokes("alt-end");
        cx.update(|window, cx| {
            window.render_frame(cx);
            assert!(shell.read(cx).chat.list.is_following_tail());
        });
    }

    #[gpui_kit::test]
    fn short_chat_hides_navigation_pill(cx: &mut TestAppContext) {
        let (window, _shell) = seed_long_thread(cx, 2, 3);
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            assert!(window.try_find("chat-nav-pill").is_none());
            assert!(window.try_find("chat-jump-latest").is_none());
        })
        .unwrap();
    }
}
